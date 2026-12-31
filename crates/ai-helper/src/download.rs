//! Downloads the model once, from a fixed version and with checksums.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use rd_ai::files::{File as Item, HOST, Package, unfinished};
use sha2::{Digest, Sha256};

fn checksum(path: &Path) -> std::io::Result<String> {
    let (mut file, mut hash, mut buffer) = (File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => hash.update(&buffer[..n]),
        }
    }
}

pub fn run(package: Package, models: &Path, progress: &dyn Fn(u64, u64)) -> anyhow::Result<()> {
    let folder = package.folder(models);
    std::fs::create_dir_all(&folder).with_context(|| folder.display().to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .https_only(true)
        .user_agent("speedraw")
        .build()
        .into();
    if let Some(archive) = package.archive() {
        let target = folder.join(archive.name);
        fetch(&agent, archive, &target, &|done| progress(done, archive.size))?;
        let result = unpack(&target, &folder, package.files());
        std::fs::remove_file(&target)?;
        return result;
    }
    let mut before = 0;
    for file in package.files() {
        let target = folder.join(file.name);
        if !std::fs::metadata(&target).is_ok_and(|m| m.len() == file.size) {
            fetch(&agent, file, &target, &|done| progress(before + done, package.size()))?;
        }
        before += file.size;
        progress(before, package.size());
    }
    Ok(())
}

/// Takes the models out of an archive, wherever they are in there. Each one is checked as well.
fn unpack(archive: &Path, folder: &Path, files: &[Item]) -> anyhow::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(archive)?)?;
    for item in files {
        let names = archive.file_names().map(|n| Ok(n?.into_owned())).collect::<anyhow::Result<Vec<_>>>()?;
        let name = names.iter().find(|n| n.rsplit('/').next() == Some(item.name));
        let mut packed = archive.by_name(name.with_context(|| item.name)?)?.take(item.size + 1);
        let target = folder.join(item.name);
        let part = unfinished(&target);
        let mut file = File::create(&part)?;
        std::io::copy(&mut packed, &mut file)?;
        file.sync_all()?;
        if checksum(&part)? != item.sha256 {
            std::fs::remove_file(&part)?;
            bail!("{} arrived damaged, please try again", item.name);
        }
        std::fs::rename(&part, target)?;
    }
    Ok(())
}

/// Continues an unfinished download. The file only gets its name if the checksum is right.
fn fetch(agent: &ureq::Agent, item: &Item, target: &Path, progress: &dyn Fn(u64)) -> anyhow::Result<()> {
    let part = unfinished(target);
    let mut done = std::fs::metadata(&part).map_or(0, |m| m.len());
    if done > item.size {
        std::fs::remove_file(&part)?;
        done = 0;
    }
    if done < item.size {
        let address = match item.source.contains("://") {
            true => item.source.to_owned(),
            false => format!("{HOST}/{}", item.source),
        };
        let mut request = agent.get(&address);
        if done > 0 {
            request = request.header("Range", format!("bytes={done}-"));
        }
        let mut answer =
            request.call().with_context(|| address.split('/').nth(2).unwrap_or_default().to_owned())?;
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
        let item = |source: &str, sha256| Item {
            name: "model.onnx",
            size: DATA.len() as u64,
            source: format!("{source}/some/model.onnx").leak(),
            sha256,
        };
        let (target, part) = (dir.path().join("model.onnx"), dir.path().join("model.onnx.part"));
        let agent = ureq::Agent::new_with_defaults();
        for ranges in [true, false] {
            let source = serve(ranges);
            for start in [&DATA[..0], &DATA[..9]] {
                std::fs::write(&part, start).unwrap();
                fetch(&agent, &item(&source, good), &target, &|_| ()).unwrap();
                assert_eq!(std::fs::read(&target).unwrap(), DATA, "{ranges} {}", start.len());
                std::fs::remove_file(&target).unwrap();
            }
        }
        // Something else than expected is thrown away.
        assert!(fetch(&agent, &item(&serve(true), "00"), &target, &|_| ()).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        // The same from an archive.
        let packed = dir.path().join("models.zip");
        let mut zip = zip::ZipWriter::new(File::create(&packed).unwrap());
        zip.start_file("folder/model.onnx", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(DATA).unwrap();
        zip.finish().unwrap();
        assert!(unpack(&packed, dir.path(), &[item("", "00")]).is_err() && !target.exists());
        unpack(&packed, dir.path(), &[item("", good)]).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), DATA);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
