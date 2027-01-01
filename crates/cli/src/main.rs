//! Develops a file without an interface: `rd-cli photo.cr3 photo.jpg --exposure 0.5`

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use rd_core::{AiNoise, DenoiseModel, ToneMap};
use rd_export::{Color, Credits, Format, Options, OwnProfile, export, focus, hdr, panorama};
use rd_pipeline::{BackendChoice, Engine};
use rd_sidecar::{Record, Store};

#[derive(Clone, Copy, ValueEnum)]
enum Backend {
    Auto,
    Gpu,
    Cpu,
}

#[derive(Clone, Copy, ValueEnum)]
enum Tones {
    Standard,
    Linear,
    Aces,
    Agx,
}

#[derive(Clone, Copy, ValueEnum)]
enum Noise {
    Rawnind,
    Okeinla,
}

#[derive(Parser)]
#[command(about = "Develops raw files and pictures to JPEG or TIFF, or converts raw files to DNG")]
struct Args {
    /// Raw file, JPEG, PNG, TIFF, HEIC, AVIF or JPEG XL
    input: PathBuf,
    /// Target, the extension selects the format: .jpg, .png, .tif (16 bit) or .dng (raw only, unedited)
    output: PathBuf,
    /// What to compute on. TIFF is always created on the CPU.
    #[arg(long, value_enum, default_value = "auto")]
    backend: Backend,
    /// Further raw photos of the same scene with other exposures. All of them are merged into a DNG
    #[arg(long, num_args = 1.., value_name = "PHOTO")]
    hdr: Vec<PathBuf>,
    /// Further overlapping raw photos. All of them are joined into a panorama, a DNG
    #[arg(long, num_args = 1.., value_name = "PHOTO", conflicts_with = "hdr")]
    panorama: Vec<PathBuf>,
    /// Further raw photos of the same scene with the focus elsewhere. All of them are joined into a DNG
    /// that is sharp all over
    #[arg(long, num_args = 1.., value_name = "PHOTO", conflicts_with_all = ["hdr", "panorama"])]
    focus: Vec<PathBuf>,
    /// Overwrite an existing target file
    #[arg(long)]
    overwrite: bool,
    /// Ignore the edit stored next to the photo (.xmp)
    #[arg(long)]
    ignore_sidecar: bool,
    /// Turn off lens correction
    #[arg(long)]
    no_lens: bool,
    /// Longest edge in pixels
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    max_edge: Option<u32>,
    /// JPEG quality
    #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u8).range(1..=100))]
    quality: u8,
    /// Color space: srgb, display-p3, adobe-rgb, prophoto (only for TIFF and PNG), or an ICC profile
    #[arg(long, default_value = "srgb", value_name = "NAME OR FILE")]
    color: String,
    /// PNG with only the subject on a transparent background. Needs a mask made in the program.
    #[arg(long)]
    cut_out: bool,
    /// How the light of the scene becomes brightness on the screen
    #[arg(long, value_enum)]
    tone_mapping: Option<Tones>,
    /// Remove noise with a model that was downloaded in the program
    #[arg(long, value_enum)]
    ai_denoise: Option<Noise>,
    /// How much of the noise goes, 0 to 100
    #[arg(long, default_value_t = 100.0, requires = "ai_denoise")]
    ai_strength: f32,
    /// Exposure in stops, -5 to 5
    #[arg(long, allow_negative_numbers = true)]
    exposure: Option<f32>,
    /// -100 to 100, like the following ones
    #[arg(long, allow_negative_numbers = true)]
    contrast: Option<f32>,
    #[arg(long, allow_negative_numbers = true)]
    highlights: Option<f32>,
    #[arg(long, allow_negative_numbers = true)]
    shadows: Option<f32>,
    #[arg(long, allow_negative_numbers = true)]
    vibrance: Option<f32>,
    #[arg(long, allow_negative_numbers = true)]
    saturation: Option<f32>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let extension = args.output.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let format = match extension.as_str() {
        "jpg" | "jpeg" => Format::Jpeg { quality: args.quality },
        "png" => Format::Png { cut_out: args.cut_out },
        "tif" | "tiff" => Format::Tiff,
        "dng" => Format::Dng,
        _ => bail!("The target has to end in .jpg, .png, .tif or .dng: {}", args.output.display()),
    };
    if let (Ok(a), Ok(b)) = (args.input.canonicalize(), args.output.canonicalize())
        && a == b
    {
        bail!("Target and original are the same file. Originals are never overwritten.");
    }

    if !args.hdr.is_empty() || !args.panorama.is_empty() || !args.focus.is_empty() {
        if format != Format::Dng || args.overwrite {
            bail!("Merged photos are written as a new DNG, without --overwrite");
        }
        let others = args.hdr.iter().chain(&args.panorama).chain(&args.focus);
        let photos: Vec<PathBuf> = std::iter::once(&args.input).chain(others).cloned().collect();
        let edit = if !args.focus.is_empty() {
            focus::stack(&photos, &args.output, &|_, _| ())?;
            Default::default()
        } else if args.hdr.is_empty() {
            panorama::join(&photos, &args.output, panorama::Projection::Automatic)?
        } else {
            hdr::merge(&photos, &args.output)?;
            hdr::look()
        };
        // Without lens correction for panoramas, and with a suitable tone mapping for HDR.
        Store::for_user().save(&args.output, &Record { edit, ..Default::default() })?;
        return Ok(());
    }

    if format == Format::Dng {
        if args.overwrite {
            bail!("--overwrite is not available for DNG");
        }
        return Ok(rd_export::export_dng(&args.input, &args.output)?);
    }

    let engine = Engine::new(match args.backend {
        Backend::Auto => BackendChoice::Auto,
        Backend::Gpu => BackendChoice::Gpu,
        Backend::Cpu => BackendChoice::Cpu,
    })?;

    let start = Instant::now();
    let mut source = rd_raw::load(&args.input).with_context(|| args.input.display().to_string())?;
    let loaded = start.elapsed();

    let mut edit = match args.ignore_sidecar {
        true => Default::default(),
        false => Store::for_user().load(&args.input)?.unwrap_or_default().edit,
    };
    for (value, target) in [
        (args.exposure, &mut edit.exposure),
        (args.contrast, &mut edit.contrast),
        (args.highlights, &mut edit.highlights),
        (args.shadows, &mut edit.shadows),
        (args.vibrance, &mut edit.vibrance),
        (args.saturation, &mut edit.saturation),
    ] {
        *target = value.unwrap_or(*target);
    }
    if let Some(tones) = args.tone_mapping {
        edit.tone_map = match tones {
            Tones::Standard => ToneMap::Standard,
            Tones::Linear => ToneMap::Linear,
            Tones::Aces => ToneMap::Aces,
            Tones::Agx => ToneMap::Agx,
        };
    }
    if let Some(noise) = args.ai_denoise {
        let model = match noise {
            Noise::Rawnind => DenoiseModel::Rawnind,
            Noise::Okeinla => DenoiseModel::Okeinla,
        };
        edit.noise.ai = Some(AiNoise { model, strength: args.ai_strength });
    }
    let denoiser = rd_ai::Denoiser::for_user(engine.is_gpu());
    denoiser.apply(&mut source, &args.input, edit.noise.ai).map_err(anyhow::Error::msg)?;
    if args.no_lens {
        edit.lens.enabled = Some(false);
    }

    let start = Instant::now();
    let color = match args.color.as_str() {
        "srgb" => Color::Srgb,
        "display-p3" => Color::DisplayP3,
        "adobe-rgb" => Color::AdobeRgb,
        "prophoto" => Color::ProPhoto,
        file => {
            let profile =
                OwnProfile::for_export(Path::new(file)).map_err(|e| anyhow::anyhow!("{file}: {e}"))?;
            Color::Own(profile.into(), Default::default())
        }
    };
    if color.needs_16_bits() && matches!(format, Format::Jpeg { .. }) {
        bail!("ProPhoto RGB needs 16 bits, choose .tif or .png");
    }
    let credits = Credits::default().for_photo(&args.input, source.info.taken.as_deref());
    let options = Options { color, credits, max_edge: args.max_edge, ..Options::new(format) };
    let written = export(&engine, &source, &edit, &options, &args.output, args.overwrite)?;
    let for_cpu =
        options.color != Color::Srgb || matches!(format, Format::Tiff | Format::Png { cut_out: true });
    if engine.is_gpu() && !written.on_gpu && !for_cpu {
        eprintln!("Note: the GPU could not process the picture, the CPU took over.");
    }
    println!(
        "{} {} -> {} x {}, loaded in {} ms, developed and saved in {} ms on {}",
        source.info.make,
        source.info.model,
        written.size[0],
        written.size[1],
        loaded.as_millis(),
        start.elapsed().as_millis(),
        if written.on_gpu { engine.name() } else { Engine::cpu().name() },
    );
    Ok(())
}
