//! Saves the embedded camera JPEG as a reference: `cargo run -p lrc-raw --example extract_preview
//! -- photo.arw preview.jpg`

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("Usage: extract_preview <raw> <target.jpg>");
        std::process::exit(2);
    };
    let start = std::time::Instant::now();
    match lrc_raw::load_preview(input.as_ref()).expect("read preview") {
        Some(image) => {
            println!("Preview {} x {} in {} ms", image.width(), image.height(), start.elapsed().as_millis());
            image.thumbnail(1600, 1600).to_rgb8().save(output).expect("save preview");
        }
        None => println!("Contains no preview"),
    }
    let source = lrc_raw::load(input.as_ref()).expect("load raw");
    println!("{:?} WB {:?} crop {:?}", source.info, source.white_balance, source.crop);
}
