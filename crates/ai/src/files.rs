//! What the model consists of on disk.

use std::io;
use std::path::Path;

pub const TOKENS: &str = "tokenizer.json";
/// In full precision: with half of it graphics cards compute something else.
pub const PHOTOS: &str = "vision_model.onnx";
pub const TEXTS: &str = "text_model_fp16.onnx";

/// Names and sizes in bytes.
pub const FILES: [(&str, u64); 3] = [(TOKENS, 34_363_039), (PHOTOS, 372_975_112), (TEXTS, 564_862_230)];
/// Size of the whole download.
pub const DOWNLOAD: u64 = FILES[0].1 + FILES[1].1 + FILES[2].1;

/// Files only get their name once they are complete and checked.
pub fn is_ready(models: &Path) -> bool {
    FILES.iter().all(|(name, size)| std::fs::metadata(models.join(name)).is_ok_and(|m| m.len() == *size))
}

/// Deletes the model and what is left of an unfinished download, nothing else.
pub fn remove(models: &Path) -> io::Result<()> {
    for (name, _) in FILES {
        for path in [models.join(name), models.join(name).with_extension("part")] {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    // Only succeeds if nothing else is in there.
    let _ = std::fs::remove_dir(models);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_model_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        remove(&models).unwrap();
        std::fs::create_dir(&models).unwrap();
        for name in [PHOTOS, "text_model_fp16.part", "mine.txt"] {
            std::fs::write(models.join(name), "x").unwrap();
        }
        assert!(!is_ready(&models));
        remove(&models).unwrap();
        let left: Vec<_> = std::fs::read_dir(&models).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["mine.txt"]);
    }
}
