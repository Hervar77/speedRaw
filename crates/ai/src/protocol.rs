//! One JSON object per line, in both directions.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

use rd_core::DenoiseModel;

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
    /// Loads the model for [`Request::Fill`] in advance, which takes a few seconds. No answer.
    PrepareFill,
    /// Imagines what is behind the white area of the mask. PNGs in Base64, 512 x 512 pixels. Answered
    /// with [`Event::Filled`] or [`Event::FillFailed`].
    Fill { id: u64, picture: String, mask: String },
    /// Writes the photo without noise to `target`, see [`crate::denoise::MARK`]. Answered with
    /// [`Event::Denoised`] or [`Event::DenoiseFailed`].
    Denoise { photo: PathBuf, model: DenoiseModel, target: PathBuf },
    /// Goes before waiting photos.
    Texts { id: u64, texts: Vec<String> },
    /// Goes before everything else. `picture` is an upright JPEG in Base64, `key` is the same for the
    /// same picture. Answered with [`Event::Mask`] or [`Event::MaskFailed`].
    Mask { id: u64, key: u64, picture: String, wanted: Wanted },
}

/// What a mask should contain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wanted {
    /// Whatever stands out from the background.
    Subject,
    Sky,
    /// Points as fractions of the picture, and whether they belong to the object.
    Object {
        points: Vec<([f32; 2], bool)>,
    },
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
    /// Gray PNG in Base64 with the size of the picture.
    Mask {
        id: u64,
        mask: String,
    },
    /// For example because there is no sky.
    MaskFailed {
        id: u64,
        error: String,
    },
    /// PNG in Base64.
    Filled {
        id: u64,
        picture: String,
    },
    FillFailed {
        id: u64,
        error: String,
    },
    Denoised,
    DenoiseFailed {
        error: String,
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
