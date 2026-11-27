use std::process::ExitCode;

use clap::Parser;
use corex::cli::Cli;

fn main() -> ExitCode {
    let _cli = Cli::parse();
    eprintln!("corex: reviewing is not implemented yet");
    ExitCode::FAILURE
}
