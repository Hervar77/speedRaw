//! Image processing with two equivalent backends.
//!
//! Every step exists as a shader (`shaders/`) and in Rust (`cpu.rs`). `tests/backends.rs` verifies
//! that both deliver the same picture.

mod auto;
mod cpu;
mod detail;
pub mod fill;
mod gpu;
mod local;
mod mask;
mod noise;
mod params;
mod retouch;
mod stroke;
mod tone;

use std::sync::Arc;

use rd_core::{
    ColorInfo, EditState, Geometry, Lut, NoiseProfile, Point, REC2020_TO_SRGB, Rect, SourceError,
    SourceImage, Spot,
};

use cpu::CpuImage;
use detail::DetailParams;
use gpu::GpuImage;
use local::LocalMap;
use mask::{MaskParams, Masks, Weights};
use params::DevelopParams;
use retouch::{Applied, Canvas};

pub use auto::Light;
pub use gpu::{GpuContext, device_descriptor};
pub use params::HUES;
pub use wgpu;

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error("{}", rd_i18n::tr!("No usable GPU: {0}", .0))]
    NoGpu(String),
    #[error("{}", rd_i18n::tr!("GPU error: {0}", .0))]
    Gpu(String),
    #[error("{}", rd_i18n::tr!("Picture is invalid: {0}", .0))]
    Invalid(#[from] SourceError),
}

/// Finished picture, sRGB, 8 bits per channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba8Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendChoice {
    /// GPU if present, otherwise CPU. Also switches when the GPU fails.
    #[default]
    Auto,
    /// Only GPU, a software driver if need be. Errors are reported.
    Gpu,
    Cpu,
}

/// The selected backend.
#[derive(Clone)]
pub struct Engine {
    gpu: Option<Arc<GpuContext>>,
    fall_back: bool,
}

/// White-balanced camera RGB for every pixel of the sensor. 1 is where the sensor is saturated.
pub fn full_color(image: &SourceImage) -> Vec<[f32; 3]> {
    cpu::full_color(image)
}

/// Like [`full_color`], but upright and without lens errors, in full size.
pub fn aligned(image: &SourceImage, geometry: &Geometry) -> ([u32; 2], Vec<[f32; 3]>) {
    let full = cpu::full_color(image);
    let aligned = CpuImage::align(image, &full, geometry, geometry.output_size(None));
    (aligned.size, aligned.pixels)
}

impl Engine {
    pub fn new(choice: BackendChoice) -> Result<Self, PipelineError> {
        Ok(match choice {
            BackendChoice::Cpu => Self::cpu(),
            BackendChoice::Gpu => Self { gpu: Some(Arc::new(GpuContext::new(true)?)), fall_back: false },
            BackendChoice::Auto => Self { gpu: GpuContext::new(false).ok().map(Arc::new), fall_back: true },
        })
    }

    pub fn cpu() -> Self {
        Self { gpu: None, fall_back: true }
    }

    pub fn from_gpu(context: GpuContext) -> Self {
        Self { gpu: Some(Arc::new(context)), fall_back: true }
    }

    pub fn is_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    pub fn name(&self) -> String {
        match &self.gpu {
            Some(gpu) => gpu.name().to_owned(),
            None => rd_i18n::tr!("CPU ({} threads)", rayon::current_num_threads()),
        }
    }

    /// First step: full color per pixel. Depends only on the photo.
    pub fn load(&self, image: &SourceImage) -> Result<Base, PipelineError> {
        image.validate()?;
        if let Some(gpu) = &self.gpu {
            match gpu::full_color(gpu, image) {
                Ok(texture) => return Ok(Base::new(Full::Gpu(gpu.clone(), texture))),
                Err(e) if !self.fall_back => return Err(e),
                Err(_) => {}
            }
        }
        Ok(Base::new(Full::Cpu(cpu::full_color(image))))
    }

    /// Everything that does not depend on color and light sliders in one call. `max_edge` limits
    /// the long edge.
    pub fn prepare(
        &self,
        image: &SourceImage,
        geometry: &Geometry,
        spots: &[Spot],
        max_edge: Option<u32>,
    ) -> Result<Prepared, PipelineError> {
        let run = |engine: &Self| {
            let mut base = engine.load(image)?;
            let on_gpu = base.is_gpu();
            let done = base.retouch(image, spots).and_then(|()| base.align(image, geometry, max_edge));
            Ok::<_, PipelineError>((on_gpu, done))
        };
        match run(self)? {
            (true, Err(_)) if self.fall_back => run(&Self::cpu())?.1,
            (_, result) => result,
        }
    }
}

/// Photo in full color and resolution, not aligned yet.
pub struct Base {
    full: Full,
    applied: Applied,
}

enum Full {
    Gpu(Arc<GpuContext>, wgpu::Texture),
    Cpu(Vec<[f32; 3]>),
}

struct CpuCanvas<'a> {
    size: [usize; 2],
    pixels: &'a mut [[f32; 3]],
}

impl Canvas for CpuCanvas<'_> {
    fn size(&self) -> [usize; 2] {
        self.size
    }

    fn read(&self, area: Rect) -> Result<Vec<[f32; 3]>, PipelineError> {
        let rows = self.pixels.chunks(self.size[0]).skip(area.y).take(area.height);
        Ok(rows.flat_map(|row| &row[area.x..area.x + area.width]).copied().collect())
    }

    fn write(&mut self, area: Rect, pixels: &[[f32; 3]]) -> Result<(), PipelineError> {
        let rows = self.pixels.chunks_mut(self.size[0]).skip(area.y);
        for (row, new) in rows.zip(pixels.chunks(area.width)) {
            row[area.x..area.x + area.width].copy_from_slice(new);
        }
        Ok(())
    }
}

impl Base {
    fn new(full: Full) -> Self {
        Self { full, applied: Applied::default() }
    }

    pub fn is_gpu(&self) -> bool {
        matches!(self.full, Full::Gpu(..))
    }

    /// Brings the repairs to the state `spots`. Aligning has to follow.
    pub fn retouch(&mut self, image: &SourceImage, spots: &[Spot]) -> Result<(), PipelineError> {
        let size = [image.width, image.height];
        match &mut self.full {
            Full::Gpu(context, texture) => {
                self.applied.update(&mut gpu::GpuCanvas { context, texture }, image.crop, spots)
            }
            Full::Cpu(pixels) => self.applied.update(&mut CpuCanvas { size, pixels }, image.crop, spots),
        }
    }

    /// Displacement to a position suitable as the source of a repair.
    pub fn find_source(&mut self, image: &SourceImage, spot: &Spot) -> Result<Point, PipelineError> {
        let size = [image.width, image.height];
        match &mut self.full {
            Full::Gpu(context, texture) => {
                retouch::find_source(&gpu::GpuCanvas { context, texture }, image.crop, spot)
            }
            Full::Cpu(pixels) => retouch::find_source(&CpuCanvas { size, pixels }, image.crop, spot),
        }
    }

    /// Prepares a spot for the model that fills it, see [`fill`].
    pub fn question(
        &mut self,
        image: &SourceImage,
        spot: &Spot,
    ) -> Result<Option<fill::Question>, PipelineError> {
        let size = [image.width, image.height];
        match &mut self.full {
            Full::Gpu(context, texture) => {
                fill::question(&gpu::GpuCanvas { context, texture }, image.crop, spot)
            }
            Full::Cpu(pixels) => fill::question(&CpuCanvas { size, pixels }, image.crop, spot),
        }
    }

    /// Second step: crop, rotation, perspective, lens correction and shrinking. `image` must be the
    /// photo `self` was made from.
    pub fn align(
        &self,
        image: &SourceImage,
        geometry: &Geometry,
        max_edge: Option<u32>,
    ) -> Result<Prepared, PipelineError> {
        let output = geometry.output_size(max_edge);
        let aligned = match &self.full {
            Full::Gpu(gpu, full) => {
                Backend::Gpu(GpuImage::align(gpu.clone(), image, full, geometry, output)?)
            }
            Full::Cpu(full) => Backend::Cpu(CpuImage::align(image, full, geometry, output)),
        };
        let long = |size: [u32; 2]| size[0].max(size[1]) as f32;
        Prepared::new(image, aligned, geometry, long(geometry.full_size()) / long(output))
    }
}

/// What is only added for the screen and never for export.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overlay {
    /// Mask laid on top in color.
    pub mask: Option<usize>,
    /// Converts to the colors of the monitor.
    pub monitor: Option<Arc<Lut>>,
    /// Shows the photo as it will be printed. Takes the place of `monitor`, which it includes.
    pub proof: Option<Proof>,
    pub clipping: Clipping,
}

/// How a print looks on this monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct Proof {
    /// From Rec.2020 with the curve of sRGB, which has room for all colors. The fourth value is how far
    /// the print is from the color that was wanted, as a multiple of what is tolerated.
    pub table: Arc<Lut>,
    /// Mark colors that cannot be printed.
    pub mark: bool,
}

impl Proof {
    /// `color` is encoded as sRGB, but may lie outside of it.
    fn show(&self, color: [f32; 3]) -> [f32; 3] {
        let linear = rd_core::mat_vec(&rd_core::SRGB_TO_REC2020, color.map(cpu::srgb_decode_wide));
        let [r, g, b, distance] = self.table.look_up(linear.map(|v| cpu::srgb_encode(v.clamp(0.0, 1.0))));
        if self.mark && distance > 1.0 { params::UNPRINTABLE } else { [r, g, b] }
    }

    fn bits(&self) -> u32 {
        4 | u32::from(self.mark) << 3
    }
}

/// Which areas without detail are marked in color.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Clipping {
    /// Blue where everything is black.
    pub shadows: bool,
    /// Red where at least one channel is at its limit.
    pub highlights: bool,
}

impl Clipping {
    fn bits(self) -> u32 {
        u32::from(self.shadows) | u32::from(self.highlights) << 1
    }

    /// Color to show instead of `color`, 0 to 1.
    pub fn mark(self, color: [f32; 3]) -> [f32; 3] {
        params::mark_clipping(self.bits(), color)
    }
}

enum Backend {
    Gpu(GpuImage),
    Cpu(CpuImage),
}

/// Developed picture, depending on the backend still on the graphics card.
pub enum Picture {
    Gpu(wgpu::Texture),
    Cpu(Rgba8Image),
}

/// Number of pixels per brightness level for red, green, blue and luminance.
pub type Histogram = [[u32; 256]; 4];

/// Aligned picture that can be developed quickly with any slider values.
pub struct Prepared {
    color: ColorInfo,
    image: Backend,
    /// Small version for histogram, thumbnail and eyedropper.
    small: CpuImage,
    map: LocalMap,
    noise: NoiseProfile,
    geometry: Geometry,
    /// Pixels of the full picture per pixel here.
    scale: f32,
}

impl Prepared {
    fn new(
        source: &SourceImage,
        mut image: Backend,
        geometry: &Geometry,
        scale: f32,
    ) -> Result<Self, PipelineError> {
        let color = ColorInfo::new(source);
        let size = match &image {
            Backend::Gpu(p) => p.size(),
            Backend::Cpu(p) => p.size,
        };
        let long = size[0].max(size[1]);
        let edge = local::EDGE.min(long);
        let small = size.map(|v| (v * edge).div_ceil(long).max(1));
        let small = match &image {
            Backend::Gpu(p) => p.shrink(small)?,
            Backend::Cpu(p) => p.shrink(small),
        };
        let map = LocalMap::new(small.size, &small.pixels, params::luma_camera(&color));
        if let Backend::Gpu(p) = &mut image {
            p.set_map(&map)?;
        }
        let noise = *source.noise.get_or_init(|| noise::measure(source));
        Ok(Self { color, image, small, map, noise, geometry: geometry.clone(), scale })
    }

    pub fn is_gpu(&self) -> bool {
        matches!(self.image, Backend::Gpu(_))
    }

    pub fn color(&self) -> &ColorInfo {
        &self.color
    }

    pub fn size(&self) -> [u32; 2] {
        match &self.image {
            Backend::Gpu(p) => p.size(),
            Backend::Cpu(p) => p.size,
        }
    }

    /// The whole picture as a region.
    pub fn full(&self) -> Rect {
        let [width, height] = self.size().map(|v| v as usize);
        Rect { x: 0, y: 0, width, height }
    }

    pub fn render(&self, edit: &EditState) -> Result<Rgba8Image, PipelineError> {
        self.render_region(edit, self.full())
    }

    pub fn render_region(&self, edit: &EditState, region: Rect) -> Result<Rgba8Image, PipelineError> {
        self.check(region)?;
        let Backend::Gpu(gpu) = &self.image else {
            return Ok(self
                .develop_cpu::<_, false>(edit, region, None, Clipping::default(), to_rgba8)
                .into_image(region));
        };
        // Large pictures in strips, so that the intermediate pictures fit into graphics memory.
        let capacity = gpu.detail_capacity() / (region.width + 2 * detail::MARGIN);
        let rows = capacity.saturating_sub(2 * detail::MARGIN).max(64);
        let mut data = Vec::with_capacity(region.width * region.height * 4);
        for y in (0..region.height).step_by(rows) {
            let strip = Rect { y: region.y + y, height: rows.min(region.height - y), ..region };
            data.extend(gpu.read(&self.develop_gpu(gpu, edit, strip, None, None, 0)?)?.data);
        }
        Ok(Rgba8Image { width: region.width as u32, height: region.height as u32, data })
    }

    /// Develops a region without reading it back from the graphics card. `shown` is a mask laid on
    /// top in color.
    pub fn picture(
        &self,
        edit: &EditState,
        region: Rect,
        overlay: &Overlay,
    ) -> Result<Picture, PipelineError> {
        self.check(region)?;
        let Overlay { mask, monitor, proof, clipping } = overlay;
        Ok(match &self.image {
            Backend::Gpu(p) => {
                let (table, bits) = match proof {
                    Some(proof) => (Some(&*proof.table), proof.bits()),
                    None => (monitor.as_deref(), 0),
                };
                Picture::Gpu(self.develop_gpu(p, edit, region, *mask, table, clipping.bits() | bits)?)
            }
            Backend::Cpu(_) if proof.is_some() => {
                let show = |p| to_rgba8(proof.as_ref().map_or(p, |proof| proof.show(p)));
                let pixels = self.develop_cpu::<_, true>(edit, region, *mask, *clipping, show);
                Picture::Cpu(pixels.into_image(region))
            }
            Backend::Cpu(_) => {
                let mut image =
                    self.develop_cpu::<_, false>(edit, region, *mask, *clipping, to_rgba8).into_image(region);
                if let Some(monitor) = monitor {
                    monitor.apply_rgba8(&mut image.data);
                }
                Picture::Cpu(image)
            }
        })
    }

    /// Numbers for all stages of a region.
    fn plan(&self, edit: &EditState, region: Rect, shown: Option<usize>) -> Plan {
        let mut develop = DevelopParams::new(&self.color, edit, region, self.size(), &self.map, self.scale);
        let masks = Masks::new(edit, &self.geometry, shown);
        let padded = detail::padded(region, self.size());
        let raw = self.color.needs_base_curve;
        let detail = DetailParams::new(&self.noise, edit, raw, self.scale, padded, masks.as_ref());
        let area = if detail.is_some() { padded } else { region };
        if detail.is_some() {
            develop.offset = [(region.x - area.x) as u32, (region.y - area.y) as u32];
        }
        let masks = masks.map(|m| {
            let params = m.params(&self.color, &self.geometry, self.size(), area);
            develop_masks(&mut develop, &m, area, region, shown);
            (m, params)
        });
        Plan { develop, detail, masks }
    }

    fn develop_gpu(
        &self,
        gpu: &GpuImage,
        edit: &EditState,
        region: Rect,
        shown: Option<usize>,
        table: Option<&Lut>,
        bits: u32,
    ) -> Result<wgpu::Texture, PipelineError> {
        let mut plan = self.plan(edit, region, shown);
        plan.develop.mask_offset[2] = table.map_or(0, |t| t.size() as u32);
        plan.develop.mask_offset[3] = bits;
        let masks = plan.masks.as_ref().map(|(m, p)| (m, p));
        gpu.develop(&plan.develop, plan.detail.as_ref(), masks, table, region)
    }

    fn develop_cpu<T: Send + Clone + Default, const WIDE: bool>(
        &self,
        edit: &EditState,
        region: Rect,
        shown: Option<usize>,
        clipping: Clipping,
        write: impl Fn([f32; 3]) -> T + Sync,
    ) -> Vec<T> {
        let Backend::Cpu(image) = &self.image else { return Vec::new() };
        let Plan { mut develop, detail, masks } = self.plan(edit, region, shown);
        develop.mask_offset[3] = clipping.bits();
        let mut out = vec![T::default(); region.width * region.height];
        let width = image.size[0] as usize;
        let weights = masks.as_ref().map(|(m, p)| weights(m, p, image));
        let refined =
            detail.map(|d| (detail::run(&image.pixels, width, &d, weights.as_ref()), d.size[0] as usize));
        let (pixels, width) = refined.as_ref().map_or((&image.pixels, width), |(p, w)| (p, *w));
        let map = &self.map;
        cpu::develop_region::<_, WIDE>(
            (pixels, width),
            &develop,
            map,
            weights.as_ref(),
            region.width,
            &mut out,
            write,
        );
        out
    }

    /// Reads a texture from [`Self::picture`] back from the graphics card, for tests.
    pub fn read_back(&self, texture: &wgpu::Texture) -> Result<Rgba8Image, PipelineError> {
        match &self.image {
            Backend::Gpu(gpu) => gpu.read(texture),
            Backend::Cpu(_) => Err(PipelineError::Gpu(rd_i18n::tr("no graphics card found").into())),
        }
    }

    /// 16 bits per channel, sRGB. `None` on the GPU, whose result only has 8 bits.
    pub fn render_rgb16(&self, edit: &EditState) -> Option<Vec<[u16; 3]>> {
        (!self.is_gpu()).then(|| {
            self.develop_cpu::<_, false>(edit, self.full(), None, Clipping::default(), |p| {
                p.map(|v| (v * 65535.0 + 0.5) as u16)
            })
        })
    }

    /// For color spaces larger than sRGB: `write` gets linear sRGB, where colors outside of it have
    /// values below 0 or above 1. `None` on the GPU.
    pub fn render_wide<T: Send + Clone + Default>(
        &self,
        edit: &EditState,
        write: impl Fn([f32; 3]) -> T + Sync,
    ) -> Option<Vec<T>> {
        (!self.is_gpu()).then(|| {
            self.develop_cpu::<_, true>(edit, self.full(), None, Clipping::default(), |p| {
                write(p.map(cpu::srgb_decode_wide))
            })
        })
    }

    /// Small picture, long edge at most 512 pixels. Without the detail stage, which is invisible at
    /// this size.
    pub fn thumbnail(&self, edit: &EditState) -> Rgba8Image {
        let size = self.small.size;
        let region = Rect { x: 0, y: 0, width: size[0] as usize, height: size[1] as usize };
        let scale = self.scale * self.size()[0].max(self.size()[1]) as f32 / size[0].max(size[1]) as f32;
        let mut params = DevelopParams::new(&self.color, edit, region, size, &self.map, scale);
        let masks = Masks::new(edit, &self.geometry, None);
        let weights = masks.as_ref().map(|m| {
            develop_masks(&mut params, m, region, region, None);
            weights(m, &m.params(&self.color, &self.geometry, size, region), &self.small)
        });
        let mut out = vec![[0; 4]; region.width * region.height];
        cpu::develop_region::<_, false>(
            (&self.small.pixels, region.width),
            &params,
            &self.map,
            weights.as_ref(),
            region.width,
            &mut out,
            to_rgba8,
        );
        out.into_image(region)
    }

    /// Every mask as a small gray picture, white is full effect. Includes masks that are turned
    /// off.
    pub fn mask_previews(&self, edit: &EditState, edge: usize) -> Vec<Rgba8Image> {
        let [w, h] = self.small.size.map(|v| v as usize);
        let area = Rect { x: 0, y: 0, width: w, height: h };
        let step = w.max(h).div_ceil(edge.max(1)).max(1);
        let (width, height) = (w.div_ceil(step), h.div_ceil(step));
        let preview = |mask: &rd_core::Mask| {
            let single = EditState { masks: vec![mask.clone()], ..Default::default() };
            let masks = Masks::new(&single, &self.geometry, Some(0));
            let weights = masks.as_ref().map(|m| {
                let params = m.params(&self.color, &self.geometry, self.small.size, area);
                weights(m, &params, &self.small)
            });
            let gray = |i: usize| {
                let pixel = (i / width * step) * w + i % width * step;
                let v = weights.as_ref().map_or(0, |w| (w.values[pixel * w.stride] >> 8) as u8);
                [v, v, v, 255]
            };
            let data = (0..width * height).flat_map(gray).collect();
            Rgba8Image { width: width as u32, height: height as u32, data }
        };
        edit.masks.iter().map(preview).collect()
    }

    /// How strongly a mask acts on each pixel of the full picture, 0 to 255. `None` on the GPU, only
    /// exports need this.
    pub fn opacity(&self, mask: &rd_core::Mask) -> Option<Vec<u8>> {
        let Backend::Cpu(image) = &self.image else { return None };
        let single = EditState { masks: vec![mask.clone()], ..Default::default() };
        let Some(masks) = Masks::new(&single, &self.geometry, Some(0)) else {
            return Some(vec![0; image.pixels.len()]);
        };
        let weights =
            weights(&masks, &masks.params(&self.color, &self.geometry, image.size, self.full()), image);
        Some(weights.values.iter().step_by(weights.stride).map(|v| (v >> 8) as u8).collect())
    }

    /// Camera RGB at a position (0 to 1), averaged over a small area.
    pub fn camera_color(&self, x: f32, y: f32) -> [f32; 3] {
        let [w, h] = self.small.size.map(|v| v as i32);
        let (cx, cy) = ((x * w as f32) as i32, (y * h as f32) as i32);
        let mut sum = [0.0; 3];
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = ((cx + dx).clamp(0, w - 1), (cy + dy).clamp(0, h - 1));
                let p = self.small.pixels[(y * w + x) as usize];
                (0..3).for_each(|c| sum[c] += p[c].max(0.0) / 9.0);
            }
        }
        sum
    }

    /// Color at a position as input for [`rd_core::Shape::Color`].
    pub fn color_sample(&self, x: f32, y: f32) -> [f32; 2] {
        let m = rd_core::mat_mul(&REC2020_TO_SRGB, &self.color.to_working);
        mask::chroma(rd_core::mat_vec(&m, self.camera_color(x, y)))
    }

    fn check(&self, region: Rect) -> Result<(), PipelineError> {
        let full = self.full();
        let fits = |start: usize, len: usize, max: usize| {
            len > 0 && start.checked_add(len).is_some_and(|end| end <= max)
        };
        if fits(region.x, region.width, full.width) && fits(region.y, region.height, full.height) {
            Ok(())
        } else {
            Err(SourceError("Region lies outside the picture").into())
        }
    }
}

struct Plan {
    develop: DevelopParams,
    detail: Option<DetailParams>,
    masks: Option<(Masks, MaskParams)>,
}

/// Records where development finds the masks. `area` is the region of the masks.
fn develop_masks(params: &mut DevelopParams, masks: &Masks, area: Rect, region: Rect, shown: Option<usize>) {
    let shown = shown.and_then(|s| masks.places.iter().position(|p| *p == s)).map_or(0, |i| i as u32 + 1);
    params.masks = [masks.places.len() as u32, area.width as u32, masks.stride() as u32, shown];
    params.mask_offset = [(region.x - area.x) as u32, (region.y - area.y) as u32, 0, 0];
}

fn weights<'a>(masks: &'a Masks, params: &MaskParams, image: &CpuImage) -> Weights<'a> {
    let values = mask::evaluate(masks, params, &image.pixels, image.size[0] as usize);
    Weights { adjust: &masks.adjust, values, stride: masks.stride() }
}

fn to_rgba8(p: [f32; 3]) -> [u8; 4] {
    let [r, g, b] = p.map(|v| (v * 255.0 + 0.5) as u8);
    [r, g, b, 255]
}

trait IntoImage {
    fn into_image(self, region: Rect) -> Rgba8Image;
}

impl IntoImage for Vec<[u8; 4]> {
    fn into_image(self, region: Rect) -> Rgba8Image {
        Rgba8Image { width: region.width as u32, height: region.height as u32, data: self.into_flattened() }
    }
}

pub fn histogram(image: &Rgba8Image) -> Histogram {
    let mut histogram = [[0; 256]; 4];
    for p in image.data.as_chunks::<4>().0 {
        (0..3).for_each(|c| histogram[c][p[c] as usize] += 1);
        let [r, g, b] = [p[0], p[1], p[2]].map(u32::from);
        histogram[3][((54 * r + 183 * g + 19 * b) >> 8) as usize] += 1;
    }
    histogram
}
