//! Prints the keywords for fingerprints from a JSON file `{photo: fingerprint}` (for development).

use std::collections::BTreeMap;

fn main() {
    let path = std::env::args().nth(1).expect("file");
    let all: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let words = rd_ai::Words::load().expect("keywords.bin is outdated");
    for (photo, text) in all {
        let found = words.recognize(&rd_ai::from_text(&text).unwrap());
        let found: Vec<String> =
            found.iter().map(|(w, p)| format!("{} {:.0}", words.name(*w, "de"), p * 100.0)).collect();
        println!("{:16} {}", photo.rsplit('/').next().unwrap(), found.join(", "));
    }
}
