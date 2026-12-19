//! Command line entry point for `cohere-dictation`.
//!
//! This crate stays thin: it parses arguments, calls into the
//! `cohere_dictation` library and prints the result.

mod args;

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{CommandFactory, Parser};

use cohere_dictation::{dictate, list_microphones, record};

use crate::args::{Cli, Command};

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(
                error
                    .downcast_ref::<cohere_dictation::Error>()
                    .map_or(1, cohere_dictation::Error::exit_code),
            )
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Command::ListMicrophones => {
            let microphones = list_microphones()?;
            let mut out = io::stdout().lock();
            serde_json::to_writer_pretty(&mut out, &microphones)?;
            writeln!(out)?;
        }
        Command::Record {
            output,
            microphone,
            duration,
        } => {
            record(&output, microphone.as_deref(), duration)?;
            println!("Saved recording to {}", output.display());
        }
        Command::Dictate {
            language,
            transcript_style,
            model,
        } => {
            let mut out = io::stdout().lock();
            dictate(
                model.as_deref(),
                language,
                transcript_style.into(),
                || eprintln!("Listening... (Ctrl-C to stop)"),
                |text| {
                    writeln!(out, "{text}")?;
                    out.flush()
                },
            )?;
        }
        Command::Completions { shell } => {
            clap_complete::generate(
                shell,
                &mut Cli::command(),
                env!("CARGO_BIN_NAME"),
                &mut io::stdout(),
            );
        }
    }
    Ok(())
}
