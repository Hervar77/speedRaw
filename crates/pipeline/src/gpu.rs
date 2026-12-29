//! GPU backend on wgpu (Vulkan, DirectX 12, Metal).

use lrc_i18n::tr;
use std::sync::{Arc, Mutex};

use half::f16;
use lrc_core::{Geometry, Lut, Pixels, Rect, SourceImage};
use rayon::prelude::*;

use crate::cpu::{self, CpuImage};
use crate::detail::DetailParams;
use crate::local::LocalMap;
use crate::mask::{MaskParams, Masks};
use crate::params::{DevelopParams, GeometryParams};
use crate::retouch::Canvas;
use crate::{PipelineError, Rgba8Image};

const FLOAT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DISPLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Vendor id in Vulkan.
const INTEL: u32 = 0x8086;
/// Upper limit per readback buffer, so that very large pictures fit into device limits too.
const READBACK_BYTES: u64 = 64 * 1024 * 1024;

/// Layout as `Params` in `demosaic.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DemosaicParams {
    size: [i32; 2],
    cfa_size: u32,
    _pad: u32,
    white_balance: [f32; 4],
    colors: [u32; 36],
}

pub struct GpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    name: String,
    demosaic: wgpu::ComputePipeline,
    geometry: wgpu::ComputePipeline,
    develop: wgpu::ComputePipeline,
    mask: wgpu::ComputePipeline,
    /// Begin, rows, columns, accumulate and finish of the detail stage.
    detail: [wgpu::ComputePipeline; 5],
    /// On Intel cards with Vulkan only one job may run at a time: if several overlap, the driver
    /// (Mesa 26.3 with `xe`, December 2026) occasionally puts foreign data into the picture.
    turn: Option<Mutex<()>>,
}

/// Name of the graphics interface as its makers write it.
fn interface(backend: wgpu::Backend) -> &'static str {
    match backend {
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Dx12 => "DirectX 12",
        wgpu::Backend::Gl => "OpenGL",
        _ => "wgpu",
    }
}

impl GpuContext {
    /// Finds the fastest graphics card. Software drivers only with `allow_software`, because the
    /// CPU backend is faster than an emulated GPU.
    pub fn new(allow_software: bool) -> Result<Self, PipelineError> {
        pollster::block_on(async {
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
            let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
            let adapter = instance
                .enumerate_adapters(backends)
                .await
                .into_iter()
                .filter(|a| allow_software || a.get_info().device_type != wgpu::DeviceType::Cpu)
                .min_by_key(|a| match a.get_info().device_type {
                    wgpu::DeviceType::DiscreteGpu => 0,
                    wgpu::DeviceType::IntegratedGpu => 1,
                    wgpu::DeviceType::VirtualGpu => 2,
                    wgpu::DeviceType::Other => 3,
                    wgpu::DeviceType::Cpu => 4,
                })
                .ok_or_else(|| PipelineError::NoGpu(tr("no graphics card found").into()))?;
            let (device, queue) = adapter
                .request_device(&device_descriptor(&adapter))
                .await
                .map_err(|e| PipelineError::NoGpu(e.to_string()))?;
            Self::from_device(&adapter, device, queue)
        })
    }

    /// Uses an existing device, so that the window can show textures directly.
    pub fn from_device(
        adapter: &wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Result<Self, PipelineError> {
        if !adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) {
            return Err(PipelineError::NoGpu(tr("graphics card does not support compute shaders").into()));
        }
        let info = adapter.get_info();
        let module = |label: &str, code: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(code.into()),
            })
        };
        let pipeline = |module: &wgpu::ShaderModule, entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (demosaic, geometry, develop, mask, detail) = checked(&device, || {
            let steps = module("detail", include_str!("shaders/detail.wgsl"));
            Ok((
                pipeline(&module("demosaic", include_str!("shaders/demosaic.wgsl")), "main"),
                pipeline(&module("geometry", include_str!("shaders/geometry.wgsl")), "main"),
                pipeline(&module("develop", include_str!("shaders/develop.wgsl")), "main"),
                pipeline(&module("mask", include_str!("shaders/mask.wgsl")), "main"),
                ["begin", "blur_rows", "blur_columns", "accumulate", "finish"].map(|e| pipeline(&steps, e)),
            ))
        })?;
        Ok(Self {
            demosaic,
            geometry,
            develop,
            mask,
            detail,
            name: format!("{} ({})", info.name, interface(info.backend)),
            turn: (info.vendor == INTEL && info.backend == wgpu::Backend::Vulkan).then(Mutex::default),
            device,
            queue,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Runs work on the card. `f` has to wait for the result at the end, otherwise it may overlap
    /// with the next one.
    fn checked<T>(&self, f: impl FnOnce() -> Result<T, PipelineError>) -> Result<T, PipelineError> {
        let _turn = self.turn.as_ref().map(|t| t.lock().unwrap_or_else(|e| e.into_inner()));
        checked(&self.device, f)
    }

    fn check_size(&self, size: [u32; 2]) -> Result<(), PipelineError> {
        let limit = self.device.limits().max_texture_dimension_2d;
        if size.iter().any(|v| *v > limit) {
            return Err(PipelineError::Gpu(tr!("picture is larger than {limit} pixels per edge", limit)));
        }
        Ok(())
    }

    fn texture(
        &self,
        label: &str,
        size: [u32; 2],
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    fn upload(&self, size: [u32; 2], format: wgpu::TextureFormat, bytes: &[u8]) -> wgpu::Texture {
        let texture = self.texture(
            "source",
            size,
            format,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        );
        self.queue.write_texture(
            texture.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((bytes.len() / size[1] as usize) as u32),
                rows_per_image: None,
            },
            texture.size(),
        );
        texture
    }

    fn buffer(&self, label: &str, usage: wgpu::BufferUsages, bytes: &[u8]) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    fn run(
        &self,
        pipeline: &wgpu::ComputePipeline,
        params: &[u8],
        source: &wgpu::Texture,
        target: &wgpu::Texture,
        extra: &[&wgpu::Buffer],
    ) {
        let uniform = self.buffer("params", wgpu::BufferUsages::UNIFORM, params);
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (source, target_view) = (view(source), view(target));
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&source) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&target_view) },
        ];
        entries.extend(
            (3..).zip(extra).map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }),
        );
        let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(target.width().div_ceil(8), target.height().div_ceil(8), 1);
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Geometry step into a new texture.
    fn align(&self, params: &GeometryParams, nodes: &[[f32; 8]], source: &wgpu::Texture) -> wgpu::Texture {
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let target = self.texture("aligned", params.output, FLOAT_FORMAT, usage);
        let grid = self.buffer("grid", wgpu::BufferUsages::STORAGE, bytemuck::cast_slice(nodes));
        self.run(&self.geometry, bytemuck::bytes_of(params), source, &target, &[&grid]);
        target
    }

    /// Computes the opacity of all masks for a region.
    fn weigh(&self, masks: &Masks, params: &MaskParams, source: &wgpu::Texture) -> GpuWeights {
        let [width, height] = params.size;
        let storage = wgpu::BufferUsages::STORAGE;
        let weights = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("weights"),
            size: u64::from(width) * u64::from(height) * masks.stride() as u64 * 2,
            usage: storage,
            mapped_at_creation: false,
        });
        let raster = if masks.raster.is_empty() { &[0, 0] } else { &masks.raster[..] };
        let source = source.create_view(&Default::default());
        let buffers = [
            (0, self.buffer("mask", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(params))),
            (2, self.buffer("shapes", storage, bytemuck::cast_slice(&masks.shapes))),
            (3, self.buffer("ranges", storage, bytemuck::cast_slice(&masks.ranges))),
            (4, self.buffer("strokes", storage, bytemuck::cast_slice(raster))),
        ];
        let mut entries: Vec<_> = buffers
            .iter()
            .map(|(binding, b)| wgpu::BindGroupEntry { binding: *binding, resource: b.as_entire_binding() })
            .collect();
        entries
            .push(wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&source) });
        entries.push(wgpu::BindGroupEntry { binding: 5, resource: weights.as_entire_binding() });
        let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.mask.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.mask);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        self.queue.submit([encoder.finish()]);
        GpuWeights { adjust: self.buffer("adjust", storage, bytemuck::cast_slice(&masks.adjust)), weights }
    }

    fn refine(&self, params: &DetailParams, source: &wgpu::Texture, local: &GpuWeights) -> wgpu::Texture {
        let [width, height] = params.size;
        let target = self.texture("refined", params.size, FLOAT_FORMAT, wgpu::TextureUsages::STORAGE_BINDING);
        let uniform = self.buffer("detail", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(params));
        let planes: [wgpu::Buffer; 4] = ["current", "next", "rows", "sum"].map(|label| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(width) * u64::from(height) * 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        });
        let [a, b, rows, sum] = &planes;
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (source, target_view) = (view(source), view(&target));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut step = |step: usize, entries: &[(u32, wgpu::BindingResource)]| {
            let pipeline = &self.detail[step];
            let entries: Vec<_> = entries
                .iter()
                .map(|(binding, resource)| wgpu::BindGroupEntry {
                    binding: *binding,
                    resource: resource.clone(),
                })
                .collect();
            let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            });
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        };
        let all = uniform.as_entire_binding();
        fn buffer(b: &wgpu::Buffer) -> wgpu::BindingResource<'_> {
            b.as_entire_binding()
        }
        let texture = wgpu::BindingResource::TextureView;
        step(0, &[(0, all.clone()), (1, texture(&source)), (2, buffer(a)), (5, buffer(sum))]);
        let (mut current, mut next) = (a, b);
        for level in 0..params.levels.len() as u32 {
            let index =
                self.buffer("level", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(&[level, 0, 0, 0]));
            let index = index.as_entire_binding();
            let index = || index.clone();
            step(1, &[(0, all.clone()), (2, buffer(current)), (4, buffer(rows)), (7, index())]);
            step(2, &[(0, all.clone()), (3, buffer(next)), (4, buffer(rows)), (7, index())]);
            let planes = [(2, buffer(current)), (3, buffer(next)), (5, buffer(sum))];
            let [c, n, s] = planes;
            let local = [(8, buffer(&local.adjust)), (9, buffer(&local.weights))];
            let [adjust, weights] = local;
            step(3, &[(0, all.clone()), c, n, s, (7, index()), adjust, weights]);
            (current, next) = (next, current);
        }
        step(4, &[(0, all.clone()), (2, buffer(current)), (5, buffer(sum)), (6, texture(&target_view))]);
        self.queue.submit([encoder.finish()]);
        target
    }

    fn wait(&self) -> Result<(), PipelineError> {
        self.device
            .poll(wgpu::PollType::Wait { submission_index: None, timeout: None })
            .map(drop)
            .map_err(|e| PipelineError::Gpu(e.to_string()))
    }

    /// Reads a texture with `texel` bytes per pixel back, without row padding.
    fn read(&self, texture: &wgpu::Texture, texel: u64) -> Result<Vec<u8>, PipelineError> {
        let (width, height) = (texture.width() as usize, texture.height() as usize);
        self.read_area(texture, texel, Rect { x: 0, y: 0, width, height })
    }

    fn read_area(&self, texture: &wgpu::Texture, texel: u64, area: Rect) -> Result<Vec<u8>, PipelineError> {
        let (width, height) = (area.width as u32, area.height as u32);
        let row = u64::from(width) * texel;
        let stride = row.next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
        let rows = (READBACK_BYTES / stride).clamp(1, height.into()) as u32;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: stride * u64::from(rows),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut data = Vec::with_capacity((row * u64::from(height)) as usize);
        for y in (0..height).step_by(rows as usize) {
            let count = rows.min(height - y);
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let mut from = texture.as_image_copy();
            from.origin = wgpu::Origin3d { x: area.x as u32, y: area.y as u32 + y, z: 0 };
            encoder.copy_texture_to_buffer(
                from,
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride as u32),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d { width, height: count, depth_or_array_layers: 1 },
            );
            self.queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.map_async(wgpu::MapMode::Read, .., move |r| drop(tx.send(r)));
            self.wait()?;
            let gpu_error = |e: &dyn std::fmt::Display| PipelineError::Gpu(e.to_string());
            rx.recv().map_err(|e| gpu_error(&e))?.map_err(|e| gpu_error(&e))?;
            {
                let mapped = buffer.get_mapped_range(..).map_err(|e| gpu_error(&e))?;
                for line in mapped.chunks_exact(stride as usize).take(count as usize) {
                    data.extend_from_slice(&line[..row as usize]);
                }
            }
            buffer.unmap();
        }
        Ok(data)
    }
}

/// Opacity and sliders of the masks on the card.
struct GpuWeights {
    adjust: wgpu::Buffer,
    weights: wgpu::Buffer,
}

/// Device description with the full limits of the card, needed for large sensors.
pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor { label: Some("lrc"), required_limits: adapter.limits(), ..Default::default() }
}

/// Catches errors that wgpu otherwise reports as a panic, mostly missing graphics memory.
fn checked<T>(
    device: &wgpu::Device,
    f: impl FnOnce() -> Result<T, PipelineError>,
) -> Result<T, PipelineError> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = f();
    let validation = pollster::block_on(validation.pop());
    let memory = pollster::block_on(memory.pop());
    match memory.or(validation) {
        Some(e) => Err(PipelineError::Gpu(e.to_string())),
        None => result,
    }
}

/// All three colors per pixel, with the white balance of the shot.
pub fn full_color(context: &GpuContext, image: &SourceImage) -> Result<wgpu::Texture, PipelineError> {
    let size = [image.width as u32, image.height as u32];
    context.check_size(size)?;
    context.checked(|| {
        let full = match &image.pixels {
            Pixels::Mosaic { cfa, data } => {
                let raw = context.upload(size, wgpu::TextureFormat::R32Float, bytemuck::cast_slice(data));
                let n = cfa.size();
                let [r, g, b] = image.white_balance;
                let params = DemosaicParams {
                    size: size.map(|v| v as i32),
                    cfa_size: n as u32,
                    _pad: 0,
                    white_balance: [r, g, b, 0.0],
                    colors: std::array::from_fn(|i| cfa.color(i % n, i / n) as u32),
                };
                let usage = wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST;
                let full = context.texture("demosaiced", size, FLOAT_FORMAT, usage);
                context.run(&context.demosaic, bytemuck::bytes_of(&params), &raw, &full, &[]);
                full
            }
            Pixels::Rgb(data) => {
                let texels: Vec<[f16; 4]> = cpu::balance(data, image.white_balance)
                    .par_iter()
                    .map(|p| [p[0], p[1], p[2], 1.0].map(f16::from_f32))
                    .collect();
                context.upload(size, FLOAT_FORMAT, bytemuck::cast_slice(&texels))
            }
        };
        // Only afterwards does wgpu release the uploaded sensor data.
        context.wait()?;
        Ok(full)
    })
}

/// Photo on the card, for repairing individual spots.
pub struct GpuCanvas<'a> {
    pub context: &'a GpuContext,
    pub texture: &'a wgpu::Texture,
}

impl Canvas for GpuCanvas<'_> {
    fn size(&self) -> [usize; 2] {
        [self.texture.width() as usize, self.texture.height() as usize]
    }

    fn read(&self, area: Rect) -> Result<Vec<[f32; 3]>, PipelineError> {
        let bytes = self.context.checked(|| self.context.read_area(self.texture, 8, area))?;
        Ok(floats(&bytes))
    }

    fn write(&mut self, area: Rect, pixels: &[[f32; 3]]) -> Result<(), PipelineError> {
        let texels: Vec<[f16; 4]> =
            pixels.iter().map(|p| [p[0], p[1], p[2], 1.0].map(f16::from_f32)).collect();
        self.context.checked(|| {
            let mut target = self.texture.as_image_copy();
            target.origin = wgpu::Origin3d { x: area.x as u32, y: area.y as u32, z: 0 };
            self.context.queue.write_texture(
                target,
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(area.width as u32 * 8),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: area.width as u32,
                    height: area.height as u32,
                    depth_or_array_layers: 1,
                },
            );
            Ok(())
        })
    }
}

fn floats(bytes: &[u8]) -> Vec<[f32; 3]> {
    let value = |t: &[u8; 8], c: usize| f16::from_le_bytes([t[c * 2], t[c * 2 + 1]]).to_f32();
    bytes.as_chunks::<8>().0.iter().map(|t| std::array::from_fn(|c| value(t, c))).collect()
}

/// Aligned picture on the graphics card, ready for fast recomputation.
pub struct GpuImage {
    context: Arc<GpuContext>,
    image: wgpu::Texture,
    /// Filled by [`Self::set_map`].
    map: Option<wgpu::Buffer>,
}

impl GpuImage {
    /// Aligns a picture from [`full_color`].
    pub fn align(
        context: Arc<GpuContext>,
        image: &SourceImage,
        full: &wgpu::Texture,
        geometry: &Geometry,
        output: [u32; 2],
    ) -> Result<Self, PipelineError> {
        context.check_size(output)?;
        let output = context.checked(|| {
            let params = cpu::geometry_params(image, geometry, output);
            let nodes = geometry.warp.as_ref().map_or(&[[0.0; 8]][..], |w| &w.nodes);
            let aligned = context.align(&params, nodes, full);
            context.wait()?;
            Ok(aligned)
        })?;
        Ok(Self { context, image: output, map: None })
    }

    pub fn size(&self) -> [u32; 2] {
        [self.image.width(), self.image.height()]
    }

    /// Shrinks on the card and reads the result back.
    pub fn shrink(&self, output: [u32; 2]) -> Result<CpuImage, PipelineError> {
        let context = &self.context;
        let bytes = context.checked(|| {
            let params = GeometryParams::shrink(self.size(), output);
            context.read(&context.align(&params, &[[0.0; 8]], &self.image), 8)
        })?;
        let pixels = floats(&bytes);
        Ok(CpuImage { size: output, pixels })
    }

    pub fn set_map(&mut self, map: &LocalMap) -> Result<(), PipelineError> {
        let bytes = bytemuck::cast_slice(&map.coefficients);
        let usage = wgpu::BufferUsages::STORAGE;
        self.map = Some(self.context.checked(|| Ok(self.context.buffer("map", usage, bytes)))?);
        Ok(())
    }

    /// Develops into a new texture (sRGB-encoded, `Rgba8Unorm`). With `detail` the detail stage
    /// runs first, `params.offset` then refers to its working area.
    pub fn develop(
        &self,
        params: &DevelopParams,
        detail: Option<&DetailParams>,
        masks: Option<(&Masks, &MaskParams)>,
        monitor: Option<&Lut>,
        region: Rect,
    ) -> Result<wgpu::Texture, PipelineError> {
        self.context.checked(|| {
            let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
            let size = [region.width as u32, region.height as u32];
            let target = self.context.texture("display", size, DISPLAY_FORMAT, usage);
            let local = match masks {
                Some((masks, params)) => self.context.weigh(masks, params, &self.image),
                // Without masks the shaders still demand something to bind.
                None => {
                    let empty = |size: usize| {
                        self.context.buffer("empty", wgpu::BufferUsages::STORAGE, &vec![0; size])
                    };
                    GpuWeights { adjust: empty(80), weights: empty(16) }
                }
            };
            let refined = detail.map(|d| self.context.refine(d, &self.image, &local));
            let source = refined.as_ref().unwrap_or(&self.image);
            let develop = &self.context.develop;
            let map = self
                .map
                .as_ref()
                .ok_or_else(|| PipelineError::Gpu(tr("brightness map is missing").into()))?;
            let table = monitor.map_or(&[[0.0; 4]][..], |m| m.values());
            let table =
                self.context.buffer("monitor", wgpu::BufferUsages::STORAGE, bytemuck::cast_slice(table));
            let extra = [map, &local.adjust, &local.weights, &table];
            self.context.run(develop, bytemuck::bytes_of(params), source, &target, &extra);
            // Slows fast slider movements down to the pace of the card and reports failures.
            self.context.wait()?;
            Ok(target)
        })
    }

    /// How many pixels the detail stage can handle at once.
    pub fn detail_capacity(&self) -> usize {
        let limits = self.context.device.limits();
        let bytes = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        // Four buffers of 16 bytes each, together at most about 700 MB.
        (bytes / 16).min(11_000_000) as usize
    }

    pub fn read(&self, texture: &wgpu::Texture) -> Result<Rgba8Image, PipelineError> {
        let data = self.context.checked(|| self.context.read(texture, 4))?;
        Ok(Rgba8Image { width: texture.width(), height: texture.height(), data })
    }
}
