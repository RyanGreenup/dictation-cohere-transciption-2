//! End-to-end tests that run the compiled `cohere-dictation` binary.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

/// Name of the binary being tested.
const NAME: &str = "cohere-dictation";

/// Path to the binary, which cargo builds before integration tests run.
const BIN: &str = env!("CARGO_BIN_EXE_cohere-dictation");

fn cli(arguments: &[&str]) -> Output {
    Command::new(BIN).args(arguments).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn rejects_duration_outside_wav_limits_and_non_finite_values() {
    for duration in ["0.09", "-1", "NaN", "inf", "134218"] {
        let output = cli(&["record", "speech.wav", "--duration", duration]);
        assert_eq!(output.status.code(), Some(2));
        assert!(stderr(&output).contains("duration must be finite and at least 0.1 seconds"));
    }
}

#[test]
fn rejects_non_wav_output_before_opening_the_microphone() {
    let output = cli(&["record", "speech.flac", "--microphone", "not-a-device"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("record writes WAV files; use a .wav output path"));
}

#[test]
fn missing_local_model_fails_before_opening_the_microphone() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(BIN)
        .args(["dictate", "--model"])
        .arg(dir.path().join("absent.gguf"))
        .env("PATH", dir.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("model file not found:"));
}

#[test]
fn truncated_default_model_download_leaves_no_cache_entry() {
    let cache = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = BufReader::new(&mut stream);
        let mut line = String::new();
        while request.read_line(&mut line).unwrap() != 0 && line != "\r\n" {
            line.clear();
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\npartial")
            .unwrap();
    });

    let output = Command::new(BIN)
        .arg("dictate")
        .env_clear()
        .env("PATH", cache.path())
        .env("XDG_CACHE_HOME", cache.path())
        .env("HF_ENDPOINT", endpoint)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("could not download the default model:"),
        "{}",
        stderr(&output)
    );
    assert_eq!(
        fs::read_dir(cache.path().join("cohere-dictation"))
            .unwrap()
            .count(),
        0
    );
    server.join().unwrap();
}

#[test]
fn no_arguments_prints_help_and_fails() {
    let output = cli(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains(&format!("Usage: {NAME}")));
}

#[test]
fn completions_name_the_binary() {
    let output = cli(&["completions", "bash"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(NAME));
}
