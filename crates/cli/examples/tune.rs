use image::{RgbImage, imageops};
use rayon::prelude::*;
use rd_core::EditState;
use rd_pipeline::{Engine, Prepared};
const N: usize = 19;
const NAMES: [&str; N] = [
    "versatz",
    "belichtung",
    "kontrast",
    "lichter+",
    "lichter-",
    "tiefen+",
    "tiefen-",
    "weiss",
    "schwarz+",
    "schwarz-",
    "klarheit",
    "dynamik",
    "kurve",
    "saettigung",
    "vignette",
    "saett.faktor",
    "dunst",
    "schw.faktor",
    "kontrast.fest",
];
struct Case {
    name: String,
    prepared: Prepared,
    edit: EditState,
    wanted: Vec<f32>,
}
fn small(i: &RgbImage) -> Vec<f32> {
    imageops::resize(i, 48, 48, imageops::FilterType::Triangle)
        .as_raw()
        .iter()
        .map(|v| f32::from(*v))
        .collect()
}
fn rgb(p: &rd_pipeline::Rgba8Image) -> RgbImage {
    RgbImage::from_raw(
        p.width,
        p.height,
        p.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect(),
    )
    .unwrap()
}
fn apply(e: &EditState, k: &[f32; N]) -> EditState {
    let mut e = e.clone();
    let c = |v: f32| v.clamp(-100.0, 100.0);
    e.exposure = e.exposure * k[1] + k[0];
    e.contrast = c(e.contrast * k[2]);
    e.highlights = c(e.highlights * if e.highlights > 0.0 { k[3] } else { k[4] });
    e.shadows = c(e.shadows * if e.shadows > 0.0 { k[5] } else { k[6] });
    e.whites = c(e.whites * k[7]);
    e.blacks = c(e.blacks * if e.blacks > 0.0 { k[8] } else { k[9] });
    e.clarity = c(e.clarity * k[10]);
    e.vibrance = c(e.vibrance * k[11]);
    for p in &mut e.curves.master {
        p[1] = (p[0] + (p[1] - p[0]) * k[12]).clamp(0.0, 1.0);
    }
    e.saturation = c(e.saturation * k[15] + k[13]);
    e.vignette.amount = c(e.vignette.amount * k[14]);
    e.dehaze = c(e.dehaze * k[16]);
    e.contrast = c(e.contrast + k[18] * 10.0);
    e
}
fn error(c: &Case, k: &[f32; N]) -> (f32, f32) {
    let got = small(&rgb(&c.prepared.render(&apply(&c.edit, k)).unwrap()));
    let n = got.len() as f32;
    (
        got.iter().zip(&c.wanted).map(|(a, b)| (a - b).abs()).sum::<f32>() / n,
        got.iter().zip(&c.wanted).map(|(a, b)| a - b).sum::<f32>() / n,
    )
}
fn mean(cs: &[&Case], k: &[f32; N]) -> (f32, f32) {
    let v: Vec<(f32, f32)> = cs.par_iter().map(|c| error(c, k)).collect();
    (v.iter().map(|v| v.0).sum::<f32>() / v.len() as f32, v.iter().map(|v| v.1).sum::<f32>() / v.len() as f32)
}
fn main() {
    let store = rd_sidecar::Store::new(None);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cases: Vec<Case> = args
        .par_iter()
        .filter_map(|a| {
            let (p, w) = a.split_once('=').unwrap_or((a, ""));
            let p = std::path::Path::new(p);
            let d = rd_raw::load_details(p).ok()?;
            let edit = if w.is_empty() {
                EditState::default()
            } else {
                store.foreign_settings(p)?.edit(d.size, d.orientation)
            };
            let image = rd_raw::load(p).ok()?;
            let prepared =
                Engine::cpu().prepare(&image, &rd_lens::geometry(&image, &edit), &[], Some(360)).ok()?;
            let wanted = if w.is_empty() {
                small(&rd_raw::load_preview(p).ok()??.into_rgb8())
            } else {
                small(&image::open(w).ok()?.into_rgb8())
            };
            Some(Case { name: p.file_stem()?.to_string_lossy().into(), prepared, edit, wanted })
        })
        .collect();
    if !args[0].contains('=') {
        let all: Vec<&Case> = cases.iter().collect();
        let mut single: Vec<f32> = Vec::new();
        for c in &all {
            let at = |v: f32| {
                let mut k = [1.0f32; N];
                k[0] = v;
                k[13] = 0.0;
                k[18] = 0.0;
                error(c, &k)
            };
            let best =
                (-10..=16).map(|i| i as f32 * 0.1).min_by(|a, b| at(*a).0.total_cmp(&at(*b).0)).unwrap();
            single.push(best);
        }
        single.sort_by(f32::total_cmp);
        println!(
            "{} Fotos, Mitte {:+.2}, Viertel {:+.2} bis {:+.2}",
            single.len(),
            single[single.len() / 2],
            single[single.len() / 4],
            single[single.len() * 3 / 4]
        );
        for v in [0.0, 0.1, 0.2, 0.3, 0.4, 0.5] {
            let mut k = [1.0f32; N];
            k[0] = v;
            k[13] = 0.0;
            k[18] = 0.0;
            print!("{v}: {:?}  ", mean(&all, &k));
        }
        println!();
        return;
    }
    let fixed = |o, sh, wh| {
        let mut k = [1.0f32; N];
        k[0] = o;
        k[13] = 0.0;
        k[18] = 0.0;
        k[6] = sh;
        k[7] = wh;
        k
    };
    let all: Vec<&Case> = cases.iter().collect();
    for (o, sh, wh) in [
        (0.0, 1.0, 1.0),
        (0.2, 1.0, 1.0),
        (0.3, 1.0, 1.0),
        (0.3, 0.0, 1.0),
        (0.3, 0.3, 0.3),
        (0.3, 0.0, 0.25),
        (0.2, 0.0, 0.25),
    ] {
        println!("{o} {sh} {wh}: {:?}", mean(&all, &fixed(o, sh, wh)));
    }
    if std::env::var("KURZ").is_ok() {
        return;
    }
    let (train, test): (Vec<_>, Vec<_>) = cases.iter().enumerate().partition(|(i, _)| i % 2 == 0);
    let (train, test): (Vec<&Case>, Vec<&Case>) =
        (train.into_iter().map(|c| c.1).collect(), test.into_iter().map(|c| c.1).collect());
    let mut k = [1.0f32; N];
    k[0] = 0.0;
    k[13] = 0.0;
    k[18] = 0.0;
    println!("{} + {}  vorher {:?} {:?}", train.len(), test.len(), mean(&train, &k), mean(&test, &k));
    let mut best = mean(&train, &k).0;
    let mut step = [0.3f32; N];
    step[0] = 0.2;
    step[13] = 8.0;
    for round in 0..7 {
        for i in 0..N {
            for s in [step[i], -step[i]] {
                let mut t = k;
                t[i] += s;
                if i != 0 && i != 13 && i != 18 && !(0.0..=2.5).contains(&t[i]) {
                    continue;
                }
                let e = mean(&train, &t).0;
                // Small gains are not worth a deviation.
                if e < best - 0.01 {
                    best = e;
                    k = t;
                    break;
                }
            }
        }
        if round % 2 == 1 {
            step.iter_mut().for_each(|s| *s *= 0.5);
        }
    }
    println!("nachher {:?} Gegenprobe {:?}", mean(&train, &k), mean(&test, &k));
    for (n, v) in NAMES.iter().zip(k) {
        print!("{n} {v:.2}  ");
    }
    println!();
    for c in &cases {
        let (e, b) = error(c, &k);
        if e > 9.0 {
            print!("{} {e:.0} {b:+.0}; ", c.name);
        }
    }
    println!();
}
