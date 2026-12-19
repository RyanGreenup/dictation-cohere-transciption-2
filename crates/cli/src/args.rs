//! Command line definition.
//!
//! Boilerplate example: use the shape, keep the completions, overhaul for
//! correctness in the application.

use std::path::PathBuf;

use clap::{ArgAction, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;

/// Environment variable that supplies `--token` when the flag is absent.
const TOKEN_ENV: &str = "COHERE_DICTATION_TOKEN";

#[derive(Debug, Parser)]
#[command(version, about, arg_required_else_help = true)]
pub(crate) struct Cli {
    /// Example boolean flag shared by all subcommands
    #[arg(short = 'C', long = "git-dir", global = true)]
    pub(crate) git_dir: bool,

    /// Increase verbosity (-v, -vv, -vvv)
    #[arg(short, long, action = ArgAction::Count, global = true)]
    pub(crate) verbose: u8,

    /// API token, falls back to the environment when the flag is absent
    #[arg(long, env = TOKEN_ENV, hide_env_values = true, global = true)]
    pub(crate) token: Option<String>,

    /// Output format
    #[arg(long, value_enum, default_value_t = Format::Text, global = true)]
    pub(crate) format: Format,

    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Format {
    Text,
    Json,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Add two numbers
    Add {
        /// First number
        a: u64,
        /// Second number
        b: u64,
    },
    /// Push to a remote
    Push {
        /// Directory to push
        dir: PathBuf,

        /// Suppress output
        #[arg(short, long)]
        quiet: bool,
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
