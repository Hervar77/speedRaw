//! One JSON object per line, in both directions.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

use crate::Fingerprint;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// Answered with [`Event::Status`].
    Status,
    /// Downloads the model, then answers with [`Event::Status`].
    Download,
    /// Each one is answered with [`Event::Photo`] or [`Event::PhotoFailed`].
    Photos { photos: Vec<PathBuf> },
    /// Forgets photos that have not been started yet.
    Stop,
    /// Goes before waiting photos.
    Texts { id: u64, texts: Vec<String> },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// `ready`: the model is there and complete.
    Status {
        ready: bool,
    },
    /// Bytes of the download.
    Progress {
        done: u64,
        total: u64,
    },
    Photo {
        photo: PathBuf,
        fingerprint: String,
    },
    PhotoFailed {
        photo: PathBuf,
        error: String,
    },
    Texts {
        id: u64,
        fingerprints: Vec<String>,
    },
    /// What the model runs on.
    Device {
        name: String,
        gpu: bool,
    },
    Failed {
        error: String,
    },
    /// The program has ended. Not sent, but reported by [`crate::Helper`].
    Ended,
}

pub fn to_text(fingerprint: &Fingerprint) -> String {
    STANDARD.encode(fingerprint.bytes())
}

pub fn from_text(text: &str) -> Option<Fingerprint> {
    Fingerprint::from_bytes(&STANDARD.decode(text).ok()?)
}
