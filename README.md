# Cohere Dictation

CLI for dictation 

## Usage

```sh
cargo run -- --help
cargo run -- add 2 3
cargo run -- add 2 3 --format json    # {"left":2,"right":3,"total":5}
```

The `add` command is the serde example. The library returns a `Sum` that derives
`Serialize` (`crates/cohere_dictation/src/domain.rs`), and the binary selects the
output format (`crates/cli/src/main.rs`).

Install the binary with `cargo install --path crates/cli`. Shell completions:

```sh
cohere-dictation completions bash > ~/.local/share/bash-completion/completions/cohere-dictation
```

## Layout

| Path | Holds |
|------|-------|
| `crates/cli/` | The `cohere-dictation` binary. Parses arguments, calls the library, prints the result. |
| `crates/cohere_dictation/` | All logic, testable without a process. |
| `crates/workspace_checks/` | Tests that enforce the workspace rules listed below. |
| `.github/workflows/ci.yml` | Runs `just check` and `just test` on each pull request. |
| `docs/workspace-checklist.md` | The conventions this workspace follows. |

Shared versions, dependencies and lint levels live in the root `Cargo.toml`.
Members opt in with `<field>.workspace = true`.

## Development

Requires [just](https://github.com/casey/just), [cargo-nextest](https://nexte.st),
[cargo-deny](https://github.com/EmbarkStudios/cargo-deny) and, for `check-delta`,
[cargo-delta](https://github.com/tekian/cargo-delta). The toolchain is pinned in
`rust-toolchain.toml`; rustup installs it on first use.

```sh
just check        # fmt, cargo deny, clippy -D warnings, rustdoc -D warnings
just test         # nextest, then doctests
just check-test   # both; run this before every merge
just check-delta  # check-test, scoped to crates changed since main
just fix          # apply cargo fix and clippy --fix, then format
```

## Adding a crate

1. Create `crates/<name>/` with a manifest that inherits `version`, `edition`,
   `rust-version` and `publish` from the workspace, and sets `[lints] workspace = true`.
2. Add `tests/architecture.rs` that calls `workspace_checks::assert_layers_point_down`.
3. Register it in `[workspace.dependencies]` if other members depend on it.

`crates/workspace_checks/tests/workspace.rs` fails until steps 1 and 2 are done.

## Rules that the tests enforce

`just test` fails when one of these is false:

- The root manifest has no `default-members`, so a plain `cargo test` covers
  every member.
- Every member has `[lints] workspace = true`.
- Every member dependency has `workspace = true`.
- A member uses every entry in `[workspace.dependencies]`.
- The source of a member names every dependency that its manifest declares.
- Every member has `tests/architecture.rs`, and no module imports a higher layer.

## Layers

Inside a crate, modules named `domain`, `service`, `adapter` and `app` (innermost
to outermost) may only import their own layer or a lower one. Modules with other
names are not checked. The check reads source text: it sees every `crate::` and
`super::` path, but not a re-export through the crate root or a macro.
