//! Download the public default model or reuse a cached copy.

use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

use ureq::http::StatusCode;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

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
    let mut file = tempfile::NamedTempFile::new_in(dir)
        .map_err(|err| Error::context("could not create temporary model file", err))?;
    let endpoint = env::var("HF_ENDPOINT").unwrap_or_else(|_| "https://huggingface.co".into());
    let url = format!(
        "{}/{REPO}/resolve/main/{FILE}",
        endpoint.trim_end_matches('/')
    );
    let agent = ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent();
    let mut response = agent
        .get(&url)
        .call()
        .map_err(|err| Error::context("could not download the default model", err))?;
    if response.status() != StatusCode::OK {
        return Err(Error::context(
            "could not download the default model",
            response.status(),
        ));
    }
    io::copy(&mut response.body_mut().as_reader(), file.as_file_mut())
        .map_err(|err| Error::context("could not download the default model", err))?;
    file.persist(&path)
        .map_err(|err| Error::context("could not save the model", err))?;
    Ok(path)
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
