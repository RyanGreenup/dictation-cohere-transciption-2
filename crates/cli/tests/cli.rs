//! End-to-end tests that run the compiled `cohere-dictation` binary.

use std::process::{Command, Output};

/// Name of the binary under test.
const NAME: &str = "cohere-dictation";

/// Path to the binary, which cargo builds before integration tests run.
const BIN: &str = env!("CARGO_BIN_EXE_cohere-dictation");

fn cli(arguments: &[&str]) -> Output {
    Command::new(BIN).args(arguments).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn add_prints_the_sum() {
    let output = cli(&["add", "2", "3"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "5\n");
}

#[test]
fn add_prints_the_sum_as_json() {
    let output = cli(&["add", "2", "3", "--format", "json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let sum: cohere_dictation::Sum = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(sum, cohere_dictation::add(2, 3));
}

#[test]
fn add_rejects_a_non_number() {
    let output = cli(&["add", "2", "three"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("invalid value 'three'"));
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
