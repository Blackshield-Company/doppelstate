use std::fs;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use doppelstate::capture::{
    Capture, CaptureError, MAX_CAPTURE_BYTES, convert_capture, write_capture, write_converted_trace,
};
use doppelstate::compare::compare;
use doppelstate::har::import_har;
use doppelstate::replay::{ReplayError, replay};
use doppelstate::server::{MAX_SERVER_WORKERS, Server};
use doppelstate::spec::{SimulatorSpec, SpecError};
use doppelstate::trace::{Trace, TraceError};
use serde_json::json;
use thiserror::Error;

const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;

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
    /// Report spec lint issues with actionable JSON pointers.
    Lint { spec: PathBuf },
    /// Convert a bounded offline capture into a candidate trace.
    ConvertCapture {
        capture: PathBuf,
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Import the documented HAR 1.2 subset into a redacted capture file.
    ImportHar {
        har: PathBuf,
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
    /// Serve a simulator over loopback HTTP, sequentially by default.
    Serve {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long, default_value_t = 8080)]
        port: u16,
        /// Opt in to a fixed worker pool with a bounded connection queue.
        #[arg(long, value_parser = parse_worker_count)]
        workers: Option<usize>,
    },
    /// Replay and compare expected responses and final resource state.
    Compare { spec: PathBuf, trace: PathBuf },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ReportFormat {
    Json,
}

fn parse_worker_count(input: &str) -> Result<usize, String> {
    let count = input
        .parse::<usize>()
        .map_err(|_| format!("workers must be an integer from 1 to {MAX_SERVER_WORKERS}"))?;
    if (1..=MAX_SERVER_WORKERS).contains(&count) {
        Ok(count)
    } else {
        Err(format!(
            "workers must be an integer from 1 to {MAX_SERVER_WORKERS}"
        ))
    }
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
    #[error("input `{path}` exceeds {maximum} bytes")]
    InputTooLarge { path: PathBuf, maximum: usize },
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
        Command::Lint { spec } => {
            let issues = doppelstate::lint::lint_json(&read(&spec)?);
            let valid = issues.is_empty();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"valid": valid, "issues": issues}))?
            );
            Ok(valid)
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
        Command::ImportHar { har, output } => {
            let import = import_har(&read_capture_bytes(&har)?)?;
            write_capture(&output, &import.capture)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "imported": true,
                    "redactions": import.redactions,
                    "loss_report": import.report,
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
        Command::Serve {
            spec,
            port,
            workers,
        } => {
            let spec = SimulatorSpec::from_json_str(&read(&spec)?)?;
            let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
            let server = Server::bind(spec, address)?;
            eprintln!("doppelstate: listening on http://{}", server.local_addr()?);
            if let Some(workers) = workers {
                server.run_with_workers(workers)?;
            } else {
                server.run()?;
            }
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
    let file = fs::File::open(path).map_err(|source| CliError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let mut input = Vec::new();
    file.take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut input)
        .map_err(|source| CliError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    if input.len() > MAX_INPUT_BYTES {
        return Err(CliError::InputTooLarge {
            path: path.to_path_buf(),
            maximum: MAX_INPUT_BYTES,
        });
    }
    String::from_utf8(input).map_err(|error| CliError::Read {
        path: path.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidData, error),
    })
}

fn read_capture(path: &Path) -> Result<Capture, CliError> {
    let input = read_capture_bytes(path)?;
    let input = String::from_utf8(input).map_err(|error| CliError::Read {
        path: path.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidData, error),
    })?;
    Ok(Capture::from_json_str(&input)?)
}

fn read_capture_bytes(path: &Path) -> Result<Vec<u8>, CliError> {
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
    Ok(input)
}
