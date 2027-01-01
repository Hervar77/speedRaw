//! Finished pictures of all formats, still in their own color space.

use rd_i18n::tr;
use std::path::Path;

use image::{DynamicImage, ImageDecoder, ImageReader};
use rd_core::Orientation;
use re_rav1d::dav1d::{self, PixelLayout, PlanarImageComponent};

use crate::{LoadError, bmff, extension, tiff_exif};

/// Larger pictures are more likely an attack than a photo.
const MAX_PIXELS: usize = 400_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Color {
    Icc(Vec<u8>),
    /// Primaries and transfer function as numbers from ITU-T H.273.
    Cicp(u16, u16),
}

impl Color {
    pub const SRGB: Self = Self::Cicp(1, 13);
}

pub struct Decoded {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u16; 3]>,
    pub color: Color,
    pub orientation: Orientation,
    pub exif: Option<Vec<u8>>,
}

fn format_error(e: impl std::fmt::Display) -> LoadError {
    LoadError::Format(e.to_string())
}

pub fn decode(path: &Path) -> Result<Decoded, LoadError> {
    let decoded = match extension(path).as_str() {
        "heic" | "heif" | "hif" => heic(&std::fs::read(path)?)?,
        "avif" => avif(&std::fs::read(path)?)?,
        "jxl" => jxl(path)?,
        _ => common(path)?,
    };
    if decoded.width * decoded.height != decoded.pixels.len() || decoded.pixels.is_empty() {
        return Err(format_error(tr("unexpected picture size")));
    }
    Ok(decoded)
}

type Block = Option<Vec<u8>>;

/// EXIF and XMP block.
pub fn metadata(path: &Path) -> Result<(Block, Block), LoadError> {
    Ok(match extension(path).as_str() {
        "heic" | "heif" | "hif" => {
            let found = heic_decoder::read_metadata(&std::fs::read(path)?).map_err(format_error)?;
            (found.exif, found.xmp)
        }
        "avif" | "jxl" => (exif(path)?, None),
        _ => {
            let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
            let exif = decoder.exif_metadata()?.or_else(|| tiff_exif::read(path));
            (exif, decoder.xmp_metadata()?)
        }
    })
}

pub fn exif(path: &Path) -> Result<Option<Vec<u8>>, LoadError> {
    Ok(match extension(path).as_str() {
        "heic" | "heif" | "hif" => {
            heic_decoder::read_metadata(&std::fs::read(path)?).map_err(format_error)?.exif
        }
        "avif" => bmff::read(&std::fs::read(path)?).exif,
        "jxl" => jxl_exif(&jxl_oxide::JxlImage::builder().open(path).map_err(format_error)?),
        // The library does not find it in TIFF files.
        "tif" | "tiff" => tiff_exif::read(path),
        _ => ImageReader::open(path)?.with_guessed_format()?.into_decoder()?.exif_metadata()?,
    })
}

/// Width and height as stored.
pub fn size(path: &Path) -> Result<[u32; 2], LoadError> {
    Ok(match extension(path).as_str() {
        "heic" | "heif" | "hif" => {
            let info = heic_decoder::probe(&std::fs::read(path)?).map_err(format_error)?;
            [info.width as u32, info.height as u32]
        }
        "avif" => {
            let data = avif_parse::read_avif(&mut &*std::fs::read(path)?).map_err(format_error)?;
            let info = data.primary_item_metadata().map_err(format_error)?;
            [info.max_frame_width.get(), info.max_frame_height.get()]
        }
        "jxl" => {
            let image = jxl_oxide::JxlImage::builder().open(path).map_err(format_error)?;
            [image.width(), image.height()]
        }
        _ => ImageReader::open(path)?.with_guessed_format()?.into_dimensions()?.into(),
    })
}

/// JPEG, PNG and TIFF.
fn common(path: &Path) -> Result<Decoded, LoadError> {
    let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    let orientation = Orientation::from_exif(decoder.orientation()?.to_exif().into());
    let exif = decoder.exif_metadata()?.or_else(|| tiff_exif::read(path));
    let icc = decoder.icc_profile()?;
    let rgb = DynamicImage::from_decoder(decoder)?.into_rgb16();
    Ok(Decoded {
        width: rgb.width() as usize,
        height: rgb.height() as usize,
        pixels: rgb.into_raw().as_chunks::<3>().0.to_vec(),
        color: icc.map_or(Color::SRGB, Color::Icc),
        orientation,
        exif,
    })
}

fn heic(file: &[u8]) -> Result<Decoded, LoadError> {
    let image = heic_decoder::decode(file).map_err(format_error)?;
    let rgb = image.to_rgb16().map_err(format_error)?;
    let cicp = image.color_info.map(|c| Color::Cicp(c.color_primaries, c.transfer_characteristics));
    Ok(Decoded {
        width: rgb.width,
        height: rgb.height,
        pixels: rgb.data.as_chunks::<3>().0.to_vec(),
        color: image.metadata.icc_profile.map(Color::Icc).or(cicp).unwrap_or(Color::SRGB),
        // The rotation is already applied to the picture, the EXIF entry does not count here.
        orientation: Orientation::default(),
        exif: image.metadata.exif,
    })
}

fn jxl_exif(image: &jxl_oxide::JxlImage) -> Option<Vec<u8>> {
    match image.aux_boxes().first_exif().ok()? {
        jxl_oxide::AuxBoxData::Data(exif) => Some(exif.payload().to_vec()),
        _ => None,
    }
}

fn jxl(path: &Path) -> Result<Decoded, LoadError> {
    let mut image = jxl_oxide::JxlImage::builder().open(path).map_err(format_error)?;
    if image.width() as usize * image.height() as usize > MAX_PIXELS {
        return Err(format_error(tr("picture is too large")));
    }
    image.set_cms(jxl_oxide::Moxcms);
    // The decoder itself converts to a fixed color space, from HDR too.
    let p3 = jxl_oxide::EnumColourEncoding::display_p3(jxl_oxide::RenderingIntent::Relative);
    image.request_color_encoding(p3);
    let render = image.render_frame(0).map_err(format_error)?;
    let mut stream = render.stream_no_alpha();
    let (width, height) = (stream.width() as usize, stream.height() as usize);
    let channels = stream.channels() as usize;
    let mut data = vec![0u16; width * height * channels];
    stream.write_to_buffer(&mut data);
    let pixels = match channels {
        1 => data.iter().map(|v| [*v; 3]).collect(),
        3 => data.as_chunks::<3>().0.to_vec(),
        n => return Err(format_error(tr!("{n} color channels are not supported", n))),
    };
    let color = Color::Cicp(12, 13);
    Ok(Decoded { width, height, pixels, color, orientation: Orientation::default(), exif: jxl_exif(&image) })
}

fn avif(file: &[u8]) -> Result<Decoded, LoadError> {
    let extras = bmff::read(file);
    let data = avif_parse::read_avif(&mut &*file).map_err(format_error)?;
    if data.primary_item.is_empty() {
        return Err(format_error(tr("picture data is missing")));
    }
    let mut settings = dav1d::Settings::new();
    settings.set_max_frame_delay(1);
    settings.set_frame_size_limit(MAX_PIXELS as u32);
    let mut decoder = dav1d::Decoder::with_settings(&settings).map_err(format_error)?;
    match decoder.send_data(data.primary_item.to_vec(), None, None, None) {
        Err(e) if !e.is_again() => return Err(format_error(e)),
        _ => {}
    }
    let mut tries = 0;
    let picture = loop {
        match decoder.get_picture() {
            Ok(picture) => break picture,
            Err(e) if e.is_again() && tries < 8 => {
                tries += 1;
                match decoder.send_pending_data() {
                    Err(e) if !e.is_again() => return Err(format_error(e)),
                    _ => {}
                }
            }
            Err(e) => return Err(format_error(e)),
        }
    };
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let pixels = av1_to_rgb(&picture)?;
    let coded = Color::Cicp(picture.color_primaries() as u16, picture.transfer_characteristic() as u16);
    let cicp = extras.cicp.map_or(coded, |(p, t)| Color::Cicp(p, t));
    // Rotate first, then mirror. Expressed as an EXIF orientation:
    let orientation = match (extras.turns, extras.mirror) {
        (0, None) => 1,
        (1, None) => 8,
        (2, None) => 3,
        (_, None) => 6,
        (0, Some(0)) | (2, Some(1)) => 4,
        (0, Some(_)) | (2, Some(_)) => 2,
        (1, Some(1)) | (3, Some(0)) => 5,
        (_, Some(_)) => 7,
    };
    Ok(Decoded {
        width,
        height,
        pixels,
        color: extras.icc.map_or(cicp, Color::Icc),
        orientation: Orientation::from_exif(orientation),
        exif: extras.exif,
    })
}

/// Brightness and color differences to RGB.
fn av1_to_rgb(picture: &dav1d::Picture) -> Result<Vec<[u16; 3]>, LoadError> {
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let depth = picture.bit_depth();
    let (sub_x, sub_y) = match picture.pixel_layout() {
        PixelLayout::I400 => (0, 0),
        PixelLayout::I420 => (1, 1),
        PixelLayout::I422 => (1, 0),
        PixelLayout::I444 => (0, 0),
    };
    let gray = picture.pixel_layout() == PixelLayout::I400;
    let plane = |c: PlanarImageComponent, w: usize, h: usize| -> Result<Vec<f32>, LoadError> {
        let (data, stride) = (picture.plane(c), picture.stride(c) as usize);
        let bytes = if depth > 8 { 2 } else { 1 };
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = data
                .get(y * stride..y * stride + w * bytes)
                .ok_or_else(|| format_error(tr("picture data is missing")))?;
            if bytes == 1 {
                out.extend(row.iter().map(|v| f32::from(*v)));
            } else {
                out.extend(row.as_chunks::<2>().0.iter().map(|v| f32::from(u16::from_ne_bytes(*v))));
            }
        }
        Ok(out)
    };
    let (cw, ch) = ((width + sub_x) >> sub_x, (height + sub_y) >> sub_y);
    let luma = plane(PlanarImageComponent::Y, width, height)?;
    let chroma = if gray {
        None
    } else {
        Some([plane(PlanarImageComponent::U, cw, ch)?, plane(PlanarImageComponent::V, cw, ch)?])
    };

    let unit = (1u32 << (depth - 8)) as f32;
    let top = ((1u32 << depth) - 1) as f32;
    let full = picture.color_range() == dav1d::pixel::YUVRange::Full;
    let (black, y_span, c_span) =
        if full { (0.0, top, top) } else { (16.0 * unit, 219.0 * unit, 224.0 * unit) };
    let middle = 128.0 * unit;
    let matrix = picture.matrix_coefficients() as u16;
    let (kr, kb) = match matrix {
        1 => (0.2126, 0.0722),
        4 => (0.30, 0.11),
        7 => (0.212, 0.087),
        9 | 10 => (0.2627, 0.0593),
        // Without a declaration AVIF uses BT.601.
        _ => (0.299, 0.114),
    };
    // Color is stored at half resolution and interpolated in between.
    let sample = |data: &[f32], x: usize, y: usize| {
        let axis = |v: usize, sub: usize, n: usize| {
            let p = ((v as f32 + 0.5) / (1 << sub) as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (p as usize, (p as usize + 1).min(n - 1), p.fract())
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (axis(x, sub_x, cw), axis(y, sub_y, ch));
        let line = |y: usize| data[y * cw + x0] + (data[y * cw + x1] - data[y * cw + x0]) * fx;
        line(y0) + (line(y1) - line(y0)) * fy
    };
    let to_u16 = |v: f32| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
    Ok((0..width * height)
        .map(|i| {
            let y = (luma[i] - black) / y_span;
            let Some([u, v]) = &chroma else { return [to_u16(y); 3] };
            let (u, v) = (sample(u, i % width, i / width), sample(v, i % width, i / width));
            if matrix == 0 {
                // Stored without conversion: green, blue, red.
                return [(v - black) / y_span, y, (u - black) / y_span].map(to_u16);
            }
            let (u, v) = ((u - middle) / c_span, (v - middle) / c_span);
            let (r, b) = (y + 2.0 * (1.0 - kr) * v, y + 2.0 * (1.0 - kb) * u);
            [r, (y - kr * r - kb * b) / (1.0 - kr - kb), b].map(to_u16)
        })
        .collect())
}
