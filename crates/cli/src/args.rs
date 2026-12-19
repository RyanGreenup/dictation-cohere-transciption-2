//! Command line definition

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use clap_complete::Shell;

/// Record and transcribe speech from a microphone.
#[derive(Debug, Parser)]
#[command(version, about, arg_required_else_help = true)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Style {
    Clean,
    Verbatim,
    Default,
}

impl From<Style> for cohere_dictation::TranscriptStyle {
    fn from(style: Style) -> Self {
        match style {
            Style::Clean => Self::Clean,
            Style::Verbatim => Self::Verbatim,
            Style::Default => Self::Default,
        }
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// List microphone sources as JSON
    ListMicrophones,
    /// Record audio from a microphone to a file
    Record {
        /// Output file, format is inferred from extension (e.g. `.wav,` `.flac,` or `.oga`).
        output: PathBuf,
        /// Source name from list-microphones. Defaults to the system input.
        #[arg(short, long)]
        microphone: Option<String>,
        /// Duration to record for (minimum 0.1). Otherwise, stop on Ctrl-C.
        #[arg(short, long, allow_negative_numbers = true)]
        duration: Option<f64>,
    },
    /// Listen to the microphone and print each speach section as it ends.
    Dictate {
        /// Language code to pass to the model. Defaults to English
        #[arg(short, long, default_value = "en")]
        language: String,
        /// Keep or remove fillers and repetitions.
        #[arg(long, value_enum, default_value = "clean")]
        transcript_style: Style,
        /// Path to a GGUF model. Defaults to the Cohere Transcribe 2 Nano `Q8_0` download.
        #[arg(long)]
        model: Option<PathBuf>,
    },
    /// Print shell completions to stdout
    #[command(hide = true)]
    Completions {
        /// Shell to generate completions for
        shell: Shell,
    },
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn verify_cli() {
        Cli::command().debug_assert();
    }
}
