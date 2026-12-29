//! Technology test: does a typical mask model run on the graphics card with ONNX Runtime, and does
//! the result match the CPU? The network is small but uses the building blocks of real mask models
//! (MobileNet-like encoder, decoder with skip connections). The weights are random numbers: this
//! checks technology and speed, not the quality of a mask.

mod onnx;

use std::time::Instant;

use onnx::Graph;
use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::value::TensorRef;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SIZE: usize = 1024;
/// Some drivers compute wrong results only occasionally, so a single run says little.
const RUNS: usize = 25;

fn model() -> Vec<u8> {
    let mut g = Graph::new("image", [1, 3, SIZE as i64, SIZE as i64]);
    let mut skips = Vec::new();
    let mut x = g.conv("image", 3, 24, 3, 2, 1);
    x = g.node("HardSwish", &[&x], &[]);
    let mut channels = 24;
    for next in [32, 64, 128, 192] {
        skips.push((x.clone(), channels));
        x = g.conv(&x, channels, channels, 3, 2, channels);
        x = g.node("Relu", &[&x], &[]);
        x = g.conv(&x, channels, next, 1, 1, 1);
        x = g.node("HardSwish", &[&x], &[]);
        let own = x.clone();
        x = g.conv(&x, next, next, 3, 1, next);
        x = g.conv(&x, next, next, 1, 1, 1);
        x = g.node("Add", &[&x, &own], &[]);
        channels = next;
    }
    // Weights for the channels from the whole picture.
    let mut weight = g.node("GlobalAveragePool", &[&x], &[]);
    weight = g.conv(&weight, channels, channels, 1, 1, 1);
    weight = g.node("Sigmoid", &[&weight], &[]);
    x = g.node("Mul", &[&x, &weight], &[]);
    for (skip, more) in skips.into_iter().rev() {
        x = g.double(&x);
        x = g.concat(&x, &skip);
        x = g.conv(&x, channels + more, more, 3, 1, 1);
        x = g.node("Relu", &[&x], &[]);
        channels = more;
    }
    x = g.conv(&x, channels, 1, 1, 1, 1);
    x = g.double(&x);
    x = g.node("Sigmoid", &[&x], &[]);
    g.finish(&x, [1, 1, SIZE as i64, SIZE as i64])
}

fn run(
    environment: &Environment,
    name: &str,
    model: &[u8],
    input: &[f32],
    provider: ep::ExecutionProviderDispatch,
) -> Result<Vec<Vec<f32>>> {
    let start = Instant::now();
    let mut session = Session::builder(environment)?
        .with_execution_providers([provider.error_on_failure()])
        .map_err(|e| e.to_string())?
        .commit_from_memory(model)?;
    let loaded = start.elapsed();
    let mut masks = Vec::new();
    let mut times = Vec::new();
    for _ in 0..RUNS {
        let start = Instant::now();
        let tensor = TensorRef::from_array_view(([1usize, 3, SIZE, SIZE], input))?;
        let outputs = session.run(ort::inputs![tensor])?;
        masks.push(outputs[0].try_extract_tensor::<f32>()?.1.to_vec());
        times.push(start.elapsed().as_secs_f32() * 1e3);
    }
    let first = times[0];
    times.sort_by(f32::total_cmp);
    println!("{name}: loading {loaded:.0?}, first run {first:.0} ms, then {:.1} ms", times[times.len() / 2]);
    Ok(masks)
}

fn main() -> Result<()> {
    println!("{} {}, model with {SIZE} x {SIZE} pixels", std::env::consts::OS, std::env::consts::ARCH);
    let environment = ort::init().build()?;
    let model = model();
    let input: Vec<f32> = (0..3 * SIZE * SIZE)
        .map(|i| {
            let (c, y, x) = (i / (SIZE * SIZE), i / SIZE % SIZE, i % SIZE);
            ((x as f32 * 0.021 + c as f32).sin() * (y as f32 * 0.017).cos()) * 0.5
        })
        .collect();
    let cpu = run(&environment, "CPU", &model, &input, ep::CPU::default().build())?.remove(0);
    let (low, high) = cpu.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    println!("values from {low:.3} to {high:.3}");

    let mut failed = false;
    let mut compare = |name: &str, provider| match run(&environment, name, &model, &input, provider) {
        Ok(masks) => {
            let worst = |mask: &Vec<f32>| {
                mask.iter().zip(&cpu).map(|(a, b)| (a - b).abs()).fold(0.0, |m, v| if v <= m { m } else { v })
            };
            let worst: Vec<f32> = masks.iter().map(worst).collect();
            let wrong = worst.iter().filter(|w| w.is_nan() || **w > 0.001).count();
            let most = worst.iter().copied().fold(0.0, f32::max);
            println!("{name}: {wrong} of {RUNS} runs wrong, largest deviation from the CPU {most:.5}");
            failed |= wrong > 0;
        }
        Err(e) => {
            println!("{name} does not run: {e}");
            failed = true;
        }
    };
    compare("WebGPU", ep::WebGPU::default().build());
    let layout = ep::webgpu::PreferredLayout::NCHW;
    compare("WebGPU, other layout", ep::WebGPU::default().with_preferred_layout(layout).build());
    #[cfg(target_os = "macos")]
    compare("CoreML", ep::CoreML::default().build());
    println!("{}", if failed { "FAILED" } else { "PASSED" });
    std::process::exit(failed.into());
}
