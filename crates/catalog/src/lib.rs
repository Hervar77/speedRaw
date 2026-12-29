//! The catalog: a directory of all photos in an SQLite file.
//!
//! What the sidecars next to the photos say is authoritative. The catalog is index and cache, so
//! that search and filter are fast and photos stay visible without their drive.

mod db;
pub mod import;
pub mod sync;

pub use db::{Album, Catalog, FolderInfo, Row, Scope, Version};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}", lrc_i18n::tr!("Catalog: {0}", .0))]
    Database(#[from] rusqlite::Error),
    #[error("{}", lrc_i18n::tr!("Catalog: {0}", .0))]
    Io(#[from] std::io::Error),
    #[error(
        "{}",
        lrc_i18n::tr("The catalog was created by a newer version of the program and is left unchanged")
    )]
    Newer,
    #[error("{0}")]
    Refused(String),
}

pub type Result<T> = std::result::Result<T, Error>;
