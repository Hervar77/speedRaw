//! One JSON object per line, in both directions.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

use crate::{Package, Print};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// Downloads models, then answers with [`Event::Ready`].
    Download { package: Package },
    /// Each one is answered with [`Event::Photo`] or [`Event::PhotoFailed`].
    Photos { photos: Vec<PathBuf> },
    /// Looks for faces. Each photo is answered with [`Event::Faces`] or [`Event::FacesFailed`].
    Faces { photos: Vec<PathBuf> },
    /// Forgets photos that have not been started yet.
    Stop,
    /// Goes before waiting photos.
    Texts { id: u64, texts: Vec<String> },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The download is complete.
    Ready {
        package: Package,
    },
    /// Bytes of the download.
    Progress {
        package: Package,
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
    Faces {
        photo: PathBuf,
        faces: Vec<Face>,
    },
    FacesFailed {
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

/// Face in a photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Face {
    /// Left, top, width and height as fractions of the upright photo.
    pub area: [f32; 4],
    /// See [`crate::FacePrint`].
    pub print: String,
    /// Small picture of the face, JPEG in Base64.
    pub picture: String,
}

pub fn to_text<const N: usize>(print: &Print<N>) -> String {
    STANDARD.encode(print.bytes())
}

pub fn from_text<const N: usize>(text: &str) -> Option<Print<N>> {
    Print::from_bytes(&STANDARD.decode(text).ok()?)
}
