//! Prints how similar photos of folders are to texts, for choosing limits (for development):
//! `search <helper> <models> <fingerprints.sqlite> <folder>... -- <text>...`

use rd_library::{FolderSource, PhotoSource};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let split = args.iter().position(|a| a == "--").expect("--");
    let (folders, texts) = (&args[3..split], args[split + 1..].to_vec());
    let mut helper = rd_ai::Helper::start(args[0].as_ref(), args[1].as_ref(), false, || ()).unwrap();
    helper.send(&rd_ai::Request::Texts { id: 1, texts: texts.clone() });
    let prints = loop {
        match helper.poll() {
            Some(rd_ai::Event::Texts { fingerprints, .. }) => break fingerprints,
            Some(rd_ai::Event::Failed { error }) => panic!("{error}"),
            _ => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    let store = rd_ai::Store::open(Some(args[2].as_ref())).unwrap();
    let folders: Vec<_> = folders
        .iter()
        .map(|f| {
            let photos = FolderSource::new(f).photos().unwrap();
            let found = store.load(&photos).unwrap();
            let name = f.trim_end_matches('/').rsplit('/').next().unwrap().to_owned();
            (name, photos.into_iter().zip(found).filter_map(|(p, f)| Some((p.name, f?))).collect::<Vec<_>>())
        })
        .collect();
    for (text, print) in texts.iter().zip(&prints) {
        let print = rd_ai::from_text(print).unwrap();
        println!("{text}");
        for (name, photos) in &folders {
            let mut all: Vec<(f32, &str)> =
                photos.iter().map(|(n, p)| (p.similarity(&print), n.as_str())).collect();
            all.sort_by(|a, b| b.0.total_cmp(&a.0));
            let best: Vec<String> = all.iter().take(4).map(|(s, n)| format!("{n} {s:.3}")).collect();
            let middle = all.get(all.len() / 2).map_or(0.0, |a| a.0);
            println!("  {name:12} {:3} photos, middle {middle:.3}, best {}", all.len(), best.join(", "));
        }
    }
}
