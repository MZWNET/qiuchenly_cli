//! Command-line client for the Qiuchenly App Store.

mod cli;
mod packages;

use anyhow::Result;
use clap::Parser;
use tokio::runtime::Builder;

use self::cli::Cli;

fn main() -> Result<()> {
    Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(Cli::parse().run())
}
