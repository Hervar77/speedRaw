//! Keywords and search by content.
//!
//! A model turns photos and texts into fingerprints that are similar if both mean the same. It runs
//! in a program of its own, `raw-developer-ai`: the only part of the project that uses the network,
//! and only to download the model once. A faulty graphics driver cannot take the editor down either.

mod client;
pub mod files;
mod protocol;
mod store;
mod words;

pub use client::Helper;
pub use files::DOWNLOAD;
pub use protocol::{Event, Request, from_text, to_text};
pub use store::Store;
pub use words::{Words, probability};

use half::f16;

/// Numbers per fingerprint.
pub const LENGTH: usize = 768;
/// Fingerprints of different models cannot be compared.
pub const MODEL: &str = "siglip2-base-patch16-384";

/// Direction in the space of meanings, with length 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Fingerprint(pub Box<[f16]>);

impl Fingerprint {
    /// `None` if the numbers are unusable.
    pub fn new(values: &[f32]) -> Option<Self> {
        let length = values.iter().map(|v| v * v).sum::<f32>().sqrt();
        (values.len() == LENGTH && length.is_finite() && length > 1e-6)
            .then(|| Self(values.iter().map(|v| f16::from_f32(v / length)).collect()))
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (pairs, rest) = bytes.as_chunks::<2>();
        (pairs.len() == LENGTH && rest.is_empty())
            .then(|| Self(pairs.iter().map(|b| f16::from_le_bytes(*b)).collect()))
    }

    /// From -1 to 1. Photos and fitting texts reach about 0.1 to 0.2.
    pub fn similarity(&self, other: &Self) -> f32 {
        self.0.iter().zip(&other.0).map(|(a, b)| a.to_f32() * b.to_f32()).sum()
    }
}
