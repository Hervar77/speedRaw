//! Crash reports and recovery after a failed start. Reports stay on this computer.

use std::backtrace::Backtrace;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const KEPT_REPORTS: usize = 10;
const STARTING: &str = "starting";
const RUNNING: &str = "running";

/// Added to reports, such as the name of the graphics card.
static DETAILS: Mutex<String> = Mutex::new(String::new());

pub fn set_details(text: String) {
    *DETAILS.lock().unwrap_or_else(|e| e.into_inner()) = text;
}

/// How the program ended last time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Last {
    Clean,
    Crashed,
    /// It did not even get as far as showing the window for a while.
    FailedToStart,
}

/// Exists as long as the program runs. What it leaves behind tells the next start how it ended.
pub struct Guard {
    /// Locked, so that a second window does not mistake the first one for a crash. `None` for
    /// that second window.
    marker: Option<File>,
    pub last: Last,
}

impl Guard {
    pub fn new(folder: &Path) -> Self {
        let _ = std::fs::create_dir_all(folder);
        let options = OpenOptions::new().read(true).write(true).create(true).truncate(false).clone();
        let marker = options.open(folder.join("running")).ok().filter(|f| f.try_lock().is_ok());
        let mut guard = Self { marker, last: Last::Clean };
        let mut text = String::new();
        if let Some(file) = &mut guard.marker {
            let _ = file.read_to_string(&mut text);
        }
        guard.last = match text.as_str() {
            "" => Last::Clean,
            STARTING => Last::FailedToStart,
            _ => Last::Crashed,
        };
        guard.write(STARTING);
        guard
    }

    fn write(&mut self, text: &str) {
        if let Some(file) = &mut self.marker {
            let _ =
                file.rewind().and_then(|()| file.set_len(0)).and_then(|()| file.write_all(text.as_bytes()));
        }
    }

    /// The window has been working for a moment.
    pub fn started(&mut self) {
        self.write(RUNNING);
    }

    pub fn ended(mut self) {
        self.write("");
    }
}

pub fn folder() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(crate::settings::FOLDER).join("crashes"))
}

/// Writes a report for every panic, in addition to the usual message.
pub fn write_reports(folder: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        let thread = std::thread::current();
        let details = DETAILS.lock().map(|d| d.clone()).unwrap_or_default();
        let text = format!(
            "{} {}\n{} {}\n{details}\nThread {}\n{info}\n\n{}\n",
            crate::app::TITLE,
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            thread.name().unwrap_or("unnamed"),
            Backtrace::force_capture(),
        );
        let _ = store(&folder, &text);
    }));
}

fn store(folder: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    std::fs::write(folder.join(format!("crash-{time}.txt")), text)?;
    let mut reports = reports(folder);
    // The names sort by time.
    reports.sort();
    let excess = reports.len().saturating_sub(KEPT_REPORTS);
    reports.iter().take(excess).try_for_each(std::fs::remove_file)
}

fn reports(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let ours = |name: &str| name.starts_with("crash-") && name.ends_with(".txt");
    entries.filter(|e| e.file_name().to_str().is_some_and(ours)).map(|e| e.path()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unclean_ends_are_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let first = Guard::new(dir.path());
        assert_eq!(first.last, Last::Clean);
        // A second window at the same time is not a crash, and does not disturb the first.
        let second = Guard::new(dir.path());
        assert_eq!(second.last, Last::Clean);
        second.ended();
        // Dropping without `ended` is what a crash leaves behind.
        drop(first);
        let mut third = Guard::new(dir.path());
        assert_eq!(third.last, Last::FailedToStart);
        third.started();
        drop(third);
        let fourth = Guard::new(dir.path());
        assert_eq!(fourth.last, Last::Crashed);
        fourth.ended();
        assert_eq!(Guard::new(dir.path()).last, Last::Clean);
    }

    #[test]
    fn only_the_latest_reports_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), "mine").unwrap();
        for i in 0..KEPT_REPORTS + 3 {
            std::fs::write(dir.path().join(format!("crash-{i:02}.txt")), "").unwrap();
        }
        store(dir.path(), "latest").unwrap();
        let mut left = reports(dir.path());
        left.sort();
        assert_eq!(left.len(), KEPT_REPORTS);
        assert_eq!(std::fs::read_to_string(left.last().unwrap()).unwrap(), "latest");
        assert!(dir.path().join("notes.txt").exists());
    }
}
