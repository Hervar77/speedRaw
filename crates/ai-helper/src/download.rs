//! Downloads the model once, from a fixed version and with checksums.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use rd_ai::files::FILES;
use sha2::{Digest, Sha256};

const SOURCE: &str = "https://huggingface.co/onnx-community/siglip2-base-patch16-384-ONNX/resolve/99f5d40afb5331b81eecee4bb02c360fbb9cdf8a";

struct Item {
    name: &'static str,
    size: u64,
    folder: &'static str,
    sha256: &'static str,
}

const ITEMS: [Item; 3] = [
    Item {
        name: FILES[0].0,
        size: FILES[0].1,
        folder: "",
        sha256: "cb9140fae3ac5122c972d37adf83e1248471a38147ad76f8215c8872c6fd8322",
    },
    Item {
        name: FILES[1].0,
        size: FILES[1].1,
        folder: "onnx/",
        sha256: "49ae4958b1098ca995e929d646f7be05a69c65e6344beae07d58c6598ffc5210",
    },
    Item {
        name: FILES[2].0,
        size: FILES[2].1,
        folder: "onnx/",
        sha256: "70fc4406fb2972672aacfc9e32855ff676fda25c031b9c99429746d53a438cfa",
    },
];

fn checksum(path: &Path) -> std::io::Result<String> {
    let (mut file, mut hash, mut buffer) = (File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => hash.update(&buffer[..n]),
        }
    }
}

pub fn run(models: &Path, progress: &dyn Fn(u64, u64)) -> anyhow::Result<()> {
    std::fs::create_dir_all(models).with_context(|| models.display().to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .https_only(true)
        .user_agent("raw-developer")
        .build()
        .into();
    let mut before = 0;
    for item in &ITEMS {
        let target = models.join(item.name);
        if !std::fs::metadata(&target).is_ok_and(|m| m.len() == item.size) {
            fetch(&agent, SOURCE, item, &target, &|done| progress(before + done, rd_ai::DOWNLOAD))?;
        }
        before += item.size;
        progress(before, rd_ai::DOWNLOAD);
    }
    Ok(())
}

/// Continues an unfinished download. The file only gets its name if the checksum is right.
fn fetch(
    agent: &ureq::Agent,
    source: &str,
    item: &Item,
    target: &Path,
    progress: &dyn Fn(u64),
) -> anyhow::Result<()> {
    let part: PathBuf = target.with_extension("part");
    let mut done = std::fs::metadata(&part).map_or(0, |m| m.len());
    if done > item.size {
        std::fs::remove_file(&part)?;
        done = 0;
    }
    if done < item.size {
        let mut request = agent.get(format!("{source}/{}{}", item.folder, item.name));
        if done > 0 {
            request = request.header("Range", format!("bytes={done}-"));
        }
        let mut answer = request.call().context("huggingface.co")?;
        // Without support for continuing, everything comes again.
        if answer.status() != 206 {
            done = 0;
        }
        let mut file =
            OpenOptions::new().create(true).append(done > 0).write(true).truncate(done == 0).open(&part)?;
        let mut reader = answer.body_mut().with_config().limit(item.size + 1).reader();
        let (mut buffer, mut last) = (vec![0; 1 << 17], Instant::now());
        loop {
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n])?;
            done += n as u64;
            if last.elapsed() > Duration::from_millis(200) {
                last = Instant::now();
                progress(done);
            }
        }
        file.sync_all()?;
    }
    if done != item.size || checksum(&part)? != item.sha256 {
        let _ = std::fs::remove_file(&part);
        bail!("{} arrived damaged, please try again", item.name);
    }
    std::fs::rename(&part, target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    use super::*;

    const DATA: &[u8] = b"weights of a very small model";

    /// Answers like the real server, with or without support for continuing. Returns its address.
    fn serve(ranges: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let from = lines.take_while(|l| !l.is_empty()).find_map(|l| {
                    l.to_lowercase().strip_prefix("range: bytes=")?.trim_end_matches('-').parse().ok()
                });
                let (code, data) = match from.filter(|_| ranges) {
                    Some(from) => ("206 Partial Content", &DATA[from..]),
                    None => ("200 OK", DATA),
                };
                let head =
                    format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len());
                stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(data)).unwrap();
            }
        });
        address
    }

    #[test]
    fn continues_and_checks_what_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let good = Sha256::digest(DATA).iter().map(|b| format!("{b:02x}")).collect::<String>().leak();
        let item = |sha256| Item { name: "model.onnx", size: DATA.len() as u64, folder: "onnx/", sha256 };
        let (target, part) = (dir.path().join("model.onnx"), dir.path().join("model.part"));
        let agent = ureq::Agent::new_with_defaults();
        for ranges in [true, false] {
            let source = serve(ranges);
            for start in [&DATA[..0], &DATA[..9]] {
                std::fs::write(&part, start).unwrap();
                fetch(&agent, &source, &item(good), &target, &|_| ()).unwrap();
                assert_eq!(std::fs::read(&target).unwrap(), DATA, "{ranges} {}", start.len());
                std::fs::remove_file(&target).unwrap();
            }
        }
        // Something else than expected is thrown away.
        assert!(fetch(&agent, &serve(true), &item("00"), &target, &|_| ()).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
