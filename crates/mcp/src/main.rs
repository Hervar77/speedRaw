//! Lets AI assistants search, rate, develop and export photos. Speaks the Model Context Protocol
//! over standard input and output, without a window.

mod adjust;
mod photos;
mod server;

use std::path::PathBuf;

use clap::Parser;
use rmcp::ServiceExt;

use crate::photos::{Access, Library};
use crate::server::Server;

/// Lets AI assistants work with your photos over the Model Context Protocol (MCP).
///
/// Started by the assistant, not by hand. Without further options it can only look.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Allow rating, keywords, albums and edits. Originals are never changed.
    #[arg(long)]
    allow_edit: bool,
    /// Allow exporting, only into this folder
    #[arg(long, value_name = "FOLDER")]
    export_folder: Option<PathBuf>,
    /// Folder outside the catalog that may be used, with its subfolders. Can be repeated.
    #[arg(long = "folder", value_name = "FOLDER")]
    folders: Vec<PathBuf>,
    /// Do not use the catalog, only the folders given with --folder
    #[arg(long)]
    no_catalog: bool,
    /// Catalog file. Defaults to your own catalog.
    #[arg(long, conflicts_with = "no_catalog")]
    catalog: Option<PathBuf>,
    /// Also tell where photos were taken
    #[arg(long)]
    share_location: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let config = dirs::config_dir().map(|d| d.join(rd_core::APP_FOLDER));
    rd_i18n::load(config.as_deref());
    let own = || dirs::data_dir().map(|d| d.join(rd_core::APP_FOLDER).join("catalog.sqlite"));
    let catalog = if args.no_catalog { None } else { args.catalog.or_else(own) };
    let access = Access {
        edit: args.allow_edit,
        export_folder: args.export_folder,
        folders: args.folders,
        location: args.share_location,
    };
    let library = Library::open(catalog.as_deref(), config.as_deref(), access)?;
    // Standard output belongs to the protocol.
    eprintln!("raw-developer-mcp: ready");
    Server::new(library).serve(rmcp::transport::stdio()).await?.waiting().await?;
    Ok(())
}
