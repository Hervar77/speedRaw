//! Creates a synthetic DNG: `cargo run -p lrc-raw --example make_test_dng -- target.dng 6000 4000`

#[path = "../tests/support/mod.rs"]
mod support;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, width, height] = args.as_slice() else {
        eprintln!("Usage: make_test_dng <target.dng> <width> <height>");
        std::process::exit(2);
    };
    let (w, h): (u32, u32) = (width.parse().expect("width"), height.parse().expect("height"));
    let dng = support::dng(w, h, 1, |x, y| scene(x as f32 / w as f32, y as f32 / h as f32));
    std::fs::write(path, dng).expect("write file");
}

/// Color patches at the top, a gray wedge in the middle, fine circles for demosaicing at the
/// bottom.
fn scene(u: f32, v: f32) -> [f32; 3] {
    const PATCHES: [[f32; 3]; 8] = [
        [0.35, 0.08, 0.05],
        [0.45, 0.25, 0.06],
        [0.40, 0.38, 0.08],
        [0.08, 0.25, 0.08],
        [0.06, 0.25, 0.30],
        [0.05, 0.10, 0.35],
        [0.28, 0.08, 0.30],
        [0.38, 0.26, 0.20],
    ];
    if v < 0.45 {
        let shade = 1.3 - v * 1.6;
        PATCHES[((u * 8.0) as usize).min(7)].map(|c| c * shade)
    } else if v < 0.6 {
        [u * u; 3]
    } else {
        let r2 = (u - 0.5).powi(2) * 2.25 + (v - 0.8).powi(2);
        [0.25 + 0.2 * (r2 * 1500.0).sin(); 3]
    }
}
