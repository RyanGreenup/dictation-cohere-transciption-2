//! Download the public default model or reuse a cached copy.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::domain::Error;

/// Repo for the Cohere Transcribe 2 Model
const REPO: &str = "handy-computer/cohere-transcribe-2.0-nano-gguf";

/// File name of the Cohere Transcribe 2 Model
const FILE: &str = "cohere-transcribe-2.0-nano-Q8_0.gguf";

pub(crate) fn default_model() -> Result<PathBuf, Error> {
    let cache = env_path("XDG_CACHE_HOME")
        .or_else(|| env::home_dir().map(|home| home.join(".cache")))
        .ok_or_else(|| Error::new(1, "could not locate the model cache; pass --model"))?;
    let hub = env_path("HF_HUB_CACHE").unwrap_or_else(|| {
        env_path("HF_HOME")
            .unwrap_or_else(|| cache.join("huggingface"))
            .join("hub")
    });
    let repo_dir = hub.join(format!("models--{}", REPO.replace('/', "--")));
    if let Ok(revision) = fs::read_to_string(repo_dir.join("refs/main")) {
        let revision = revision.trim();
        if revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit()) {
            let path = repo_dir.join("snapshots").join(revision).join(FILE);
            if path.is_file() {
                return Ok(path);
            }
        }
    }

    let dir = cache.join("cohere-dictation");
    let path = dir.join(FILE);
    if path.is_file() {
        return Ok(path);
    }
    fs::create_dir_all(&dir).map_err(|err| Error::context("could not create model cache", err))?;
    let file = tempfile::NamedTempFile::new_in(dir)
        .map_err(|err| Error::context("could not create temporary model file", err))?;
    let output = file
        .reopen()
        .map_err(|err| Error::context("could not open temporary model file", err))?;
    let endpoint = env::var("HF_ENDPOINT").unwrap_or_else(|_| "https://huggingface.co".into());
    let url = format!(
        "{}/{REPO}/resolve/main/{FILE}",
        endpoint.trim_end_matches('/')
    );
    let status = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--location",
            "--proto",
            "=http,https",
            "--",
            &url,
        ])
        .stdout(Stdio::from(output))
        .status()
        .map_err(|err| Error::command("curl", &err))?;
    if !status.success() {
        return Err(Error::new(
            1,
            format!("could not download the default model: {status}"),
        ));
    }
    file.persist(&path)
        .map_err(|err| Error::context("could not save the model", err))?;
    Ok(path)
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
