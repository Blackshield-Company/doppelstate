use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use doppelstate::compare::compare;
use doppelstate::replay::{ReplayError, replay};
use doppelstate::spec::{SimulatorSpec, SpecError};
use doppelstate::trace::{Trace, TraceError};
use serde_json::json;
use thiserror::Error;

#[derive(Debug, Parser)]
#[command(
    name = "doppelstate",
    version,
    about = "Replay deterministic local API simulators"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Parse and semantically validate a simulator spec.
    Validate { spec: PathBuf },
    /// Replay a request/response trace against a fresh simulator.
    Replay { spec: PathBuf, trace: PathBuf },
    /// Replay and compare expected responses and final resource state.
    Compare { spec: PathBuf, trace: PathBuf },
}

#[derive(Debug, Error)]
enum CliError {
    #[error("could not read `{path}`: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Spec(#[from] SpecError),
    #[error(transparent)]
    Trace(#[from] TraceError),
    #[error(transparent)]
    Replay(#[from] ReplayError),
    #[error("could not serialize command output: {0}")]
    Output(#[from] serde_json::Error),
}

fn main() -> ExitCode {
    match execute(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("doppelstate: {error}");
            ExitCode::from(2)
        }
    }
}

fn execute(cli: Cli) -> Result<bool, CliError> {
    match cli.command {
        Command::Validate { spec } => {
            let spec = SimulatorSpec::from_json_str(&read(&spec)?)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "valid": true,
                    "format": spec.format,
                    "simulator": spec.name,
                    "operations": spec.operations.len(),
                }))?
            );
            Ok(true)
        }
        Command::Replay { spec, trace } => {
            let spec = SimulatorSpec::from_json_str(&read(&spec)?)?;
            let trace = Trace::from_json_str(&read(&trace)?)?;
            let report = replay(&spec, &trace)?;
            let matches = report.response_differences.is_empty();
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(matches)
        }
        Command::Compare { spec, trace } => {
            let spec = SimulatorSpec::from_json_str(&read(&spec)?)?;
            let trace = Trace::from_json_str(&read(&trace)?)?;
            let report = compare(&spec, &trace)?;
            let matches = report.matches;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(matches)
        }
    }
}

fn read(path: &Path) -> Result<String, CliError> {
    fs::read_to_string(path).map_err(|source| CliError::Read {
        path: path.to_path_buf(),
        source,
    })
}
