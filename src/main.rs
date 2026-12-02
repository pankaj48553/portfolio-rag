//! Binary entry point: parse CLI and delegate to the shared runner.

use std::process::ExitCode;

use clap::Parser;
use portfolio_intelligence::cli::Cli;

#[tokio::main]
async fn main() -> ExitCode {
    match Cli::parse().run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
