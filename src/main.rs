use std::fs;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use doppelstate::capture::{
    Capture, CaptureError, MAX_CAPTURE_BYTES, convert_capture, write_converted_trace,
};
use doppelstate::compare::compare;
use doppelstate::replay::{ReplayError, replay};
use doppelstate::server::Server;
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
    /// Convert a bounded offline capture into a candidate trace.
    ConvertCapture {
        capture: PathBuf,
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Replay a request/response trace against a fresh simulator.
    Replay {
        spec: PathBuf,
        trace: PathBuf,
        #[arg(long, value_enum, default_value_t = ReportFormat::Json)]
        report: ReportFormat,
    },
    /// Serve a simulator over sequential loopback HTTP.
    Serve {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long, default_value_t = 8080)]
        port: u16,
    },
    /// Replay and compare expected responses and final resource state.
    Compare { spec: PathBuf, trace: PathBuf },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ReportFormat {
    Json,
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
    Capture(#[from] CaptureError),
    #[error(transparent)]
    Trace(#[from] TraceError),
    #[error(transparent)]
    Replay(#[from] ReplayError),
    #[error("local HTTP server failed: {0}")]
    Server(#[from] io::Error),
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
        Command::ConvertCapture {
            capture,
            spec,
            output,
        } => {
            let capture = read_capture(&capture)?;
            let spec = SimulatorSpec::from_json_str(&read(&spec)?)?;
            let conversion = convert_capture(&capture, &spec)?;
            write_converted_trace(&output, &conversion.trace)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "converted": true,
                    "requests": conversion.trace.requests.len(),
                    "redactions": conversion.redactions,
                }))?
            );
            Ok(true)
        }
        Command::Replay {
            spec,
            trace,
            report,
        } => {
            let spec = SimulatorSpec::from_json_str(&read(&spec)?)?;
            let trace = Trace::from_json_str(&read(&trace)?)?;
            let report_data = replay(&spec, &trace)?;
            let matches = report_data.response_differences.is_empty();
            match report {
                ReportFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&report_data)?);
                }
            }
            Ok(matches)
        }
        Command::Serve { spec, port } => {
            let spec = SimulatorSpec::from_json_str(&read(&spec)?)?;
            let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
            let server = Server::bind(spec, address)?;
            eprintln!("doppelstate: listening on http://{}", server.local_addr()?);
            server.run()?;
            Ok(true)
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

fn read_capture(path: &Path) -> Result<Capture, CliError> {
    let file = fs::File::open(path).map_err(|source| CliError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let mut input = Vec::new();
    file.take(MAX_CAPTURE_BYTES as u64 + 1)
        .read_to_end(&mut input)
        .map_err(|source| CliError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    if input.len() > MAX_CAPTURE_BYTES {
        return Err(CaptureError::InputTooLarge.into());
    }
    let input = String::from_utf8(input).map_err(|error| CliError::Read {
        path: path.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidData, error),
    })?;
    Ok(Capture::from_json_str(&input)?)
}
