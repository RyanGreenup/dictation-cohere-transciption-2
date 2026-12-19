//! Asserts the workspace rules that Cargo does not enforce on its own.
//!
//! Each test here turns a mistake that passes `cargo build` into a failure of
//! `just test`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use walkdir::WalkDir;

/// The tables of a manifest that hold dependencies.
const DEPENDENCY_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

fn metadata() -> serde_json::Value {
    let run = |directory: &Path| -> serde_json::Value {
        let output = Command::new(env!("CARGO"))
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .current_dir(directory)
            .output()
            .expect("run cargo metadata");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    // Cargo reports the default members of the directory it runs in, so find
    // the workspace root from this crate and ask again from there.
    let root = run(Path::new(env!("CARGO_MANIFEST_DIR")))["workspace_root"]
        .as_str()
        .map(PathBuf::from)
        .unwrap();
    run(&root)
}

/// Manifest paths of every workspace member, as cargo resolves them.
fn members() -> Vec<PathBuf> {
    metadata()["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| PathBuf::from(package["manifest_path"].as_str().unwrap()))
        .collect()
}

fn manifest(path: &Path) -> toml::Table {
    fs::read_to_string(path).unwrap().parse().unwrap()
}

/// Every dependency of a member manifest, with its value.
fn dependencies(manifest: &toml::Table) -> Vec<(&String, &toml::Value)> {
    DEPENDENCY_TABLES
        .iter()
        .filter_map(|table| manifest.get(*table)?.as_table())
        .flatten()
        .collect()
}

/// The Rust source of a member: every `.rs` file next to its manifest.
fn source_of(manifest: &Path) -> String {
    WalkDir::new(manifest.parent().unwrap())
        .into_iter()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "rs"))
        .map(|entry| fs::read_to_string(entry.path()).unwrap())
        .collect()
}

fn id_set(ids: &serde_json::Value) -> BTreeSet<&str> {
    ids.as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect()
}

#[test]
fn plain_cargo_commands_cover_every_member() {
    let metadata = metadata();
    assert_eq!(
        id_set(&metadata["workspace_default_members"]),
        id_set(&metadata["workspace_members"]),
        "remove `default-members` from the root Cargo.toml: with it, a plain \
         `cargo test` or `cargo clippy` skips the other members and still passes"
    );
}

#[test]
fn every_member_inherits_workspace_lints() {
    let missing: Vec<_> = members()
        .into_iter()
        .filter(|path| {
            manifest(path)
                .get("lints")
                .and_then(|lints| lints.get("workspace"))
                .and_then(toml::Value::as_bool)
                != Some(true)
        })
        .collect();
    assert!(
        missing.is_empty(),
        "add `[lints]\\nworkspace = true` to:\n{missing:#?}"
    );
}

#[test]
fn every_member_checks_its_layers() {
    let missing: Vec<_> = members()
        .into_iter()
        .map(|manifest| manifest.with_file_name("tests/architecture.rs"))
        .filter(|test| {
            !fs::read_to_string(test)
                .is_ok_and(|source| source.contains("assert_layers_point_down"))
        })
        .collect();
    assert!(
        missing.is_empty(),
        "call `workspace_checks::assert_layers_point_down` from:\n{missing:#?}"
    );
}

#[test]
fn every_dependency_comes_from_the_workspace() {
    let mut local = vec![];
    for path in members() {
        let manifest = manifest(&path);
        for (name, value) in dependencies(&manifest) {
            if value.get("workspace").and_then(toml::Value::as_bool) != Some(true) {
                local.push(format!("{}: {name}", path.display()));
            }
        }
    }
    assert!(
        local.is_empty(),
        "move the version to `[workspace.dependencies]` and use `workspace = true`:\n{local:#?}"
    );
}

#[test]
fn every_workspace_dependency_is_used() {
    let root = PathBuf::from(metadata()["workspace_root"].as_str().unwrap()).join("Cargo.toml");
    let root = manifest(&root);
    let mut unused: BTreeSet<&String> = root["workspace"]["dependencies"]
        .as_table()
        .unwrap()
        .keys()
        .collect();
    let manifests: Vec<_> = members().iter().map(|path| manifest(path)).collect();
    for manifest in &manifests {
        for (name, _) in dependencies(manifest) {
            unused.remove(name);
        }
    }
    assert!(
        unused.is_empty(),
        "no member uses these `[workspace.dependencies]` entries, remove them:\n{unused:#?}"
    );
}

#[test]
fn every_declared_dependency_is_named_in_the_code() {
    let mut unused = vec![];
    for path in members() {
        let manifest = manifest(&path);
        let source = source_of(&path);
        for (name, _) in dependencies(&manifest) {
            if !source.contains(&name.replace('-', "_")) {
                unused.push(format!("{}: {name}", path.display()));
            }
        }
    }
    assert!(
        unused.is_empty(),
        "no source file of the member names these dependencies, remove them:\n{unused:#?}"
    );
}
