# Checklist for a Rust workspace

A workspace is a set of crates that share one `Cargo.lock` file. A member is one crate in the workspace. Use this checklist when you create a workspace or review one. Each item is a state that you can see in the files.

## Root manifest

The root `Cargo.toml` holds the facts that all members share. A member states a fact locally only when it differs from the others.

- [ ] Set `resolver = "3"` in `[workspace]`.
- [ ] Set `members = ["crates/*"]`, and put each member in `crates/<name>/`.
- [ ] Do not set `default-members`. With it, a plain `cargo test` or `cargo clippy` skips the other members and still passes. `cargo run` finds the binary without it when the workspace has one binary.
- [ ] Put `version`, `edition`, `rust-version`, and `publish` in `[workspace.package]`.
- [ ] Set `publish = false` if you do not release the crates to a registry.
- [ ] Put each external dependency in `[workspace.dependencies]` with one version.
- [ ] Put each workspace crate in `[workspace.dependencies]` with a `path`.
- [ ] Put the lint levels in `[workspace.lints.rust]` and `[workspace.lints.clippy]`. A lint is a rule that the compiler reports on.
- [ ] Give each lint group, such as `pedantic`, the value `priority = -1`. Single lints then override the group.

## Member manifests

Each member takes its values from the root. The file stays short, and two members cannot use two versions of one dependency.

- [ ] Write `version.workspace = true` and do the same for `edition`, `rust-version`, and `publish`.
- [ ] Write `<name>.workspace = true` for each dependency. Add features locally if only this member uses them.
- [ ] Add `[lints]` with `workspace = true`.
- [ ] Remove each dependency that the code does not use.
- [ ] Put dependencies that only tests use in `[dev-dependencies]`.
- [ ] If a binary has the same name as a library crate, set `doc = false` on the binary. The two names collide in `cargo doc`.

## Crate structure

A crate name says what the crate holds. Names such as `lib`, `core`, and `utils` do not say that, and `core` also hides the standard `core` crate.

- [ ] Give the main library the name of the project.
- [ ] Keep the binary crate thin. It parses arguments, calls the library, and prints the result.
- [ ] Put the argument definitions in a module of their own, away from `main.rs`.
- [ ] Put all logic in library crates. You can then test the logic without a process.
- [ ] Start each crate with a `//!` comment that says what the crate does.
- [ ] Use `pub(crate)` for items that only the crate uses. The `unreachable_pub` lint reports the others.
- [ ] If a crate has layers, make each import point to the same layer or a lower one.

## Tests

Three types of test exist in a crate. A unit test sits in `src/` next to the code. An integration test sits in `tests/` and uses only the public interface. A doctest is a code example in a doc comment that Cargo compiles and runs.

- [ ] Write unit tests in a `#[cfg(test)] mod tests` block in the same file as the code.
- [ ] Write integration tests for the binary in `crates/cli/tests/`. Start the binary with `env!("CARGO_BIN_EXE_<name>")`.
- [ ] Test the exit code and the output for a correct input and for an incorrect input.
- [ ] Call `Cli::command().debug_assert()` in one unit test. clap then reports errors in the argument definitions.
- [ ] Add a doctest to each public function that has an obvious example.
- [ ] Add `tests/architecture.rs` to each member. It calls `workspace_checks::assert_layers_point_down`.
- [ ] Keep one test that reads each member manifest and fails if `[lints] workspace = true` is absent.
- [ ] Keep one test that fails if the root manifest sets `default-members`.
- [ ] Keep tests that fail if a member dependency does not have `workspace = true`, if no member uses an entry in `[workspace.dependencies]`, or if the source of a member does not name a dependency that its manifest declares.

## Tools

Each tool has one configuration file at the root of the repository. The `justfile` gives one command for each task, and a new contributor does not have to learn the flags.

- [ ] Pin the compiler in `rust-toolchain.toml`, and list `clippy` and `rustfmt` as components.
- [ ] Keep `rust-version` in `Cargo.toml` equal to the pinned compiler, or to an older version that you test.
- [ ] Add `.config/nextest.toml` with a `slow-timeout` value and a `ci` profile.
- [ ] Add `deny.toml`. Allow only the licenses that the dependency graph needs.
- [ ] Set `wildcards = "deny"` and `unknown-registry = "deny"` in `deny.toml`.
- [ ] Add a `check` recipe that runs `cargo fmt --check`, `cargo deny check`, `cargo clippy`, and `cargo doc`. Run the fastest command first.
- [ ] Give `-D warnings` to clippy and to rustdoc. A warning then stops the recipe.
- [ ] Add a `test` recipe that runs `cargo nextest run` and then `cargo test --doc`. nextest does not run doctests.
- [ ] Add a `fix` recipe that runs `cargo fix`, `cargo clippy --fix`, and `cargo fmt`.
- [ ] If the workspace is large, add a recipe that uses `cargo delta` to test only the changed crates.

## Repository

These files apply to the repository as a whole and not to one crate.

- [ ] Commit `Cargo.lock`. Each machine then builds the same dependency versions.
- [ ] Add `/target` and the directories of local tools to `.gitignore`.
- [ ] Add a `README.md` that says what the project does and how to run `just check-test`.
- [ ] Run `just check-test` in continuous integration for each pull request.

## Final test

Make sure that these four commands pass before you merge a change:

```sh
cargo fmt --all --check
cargo deny check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo nextest run --workspace --all-features && cargo test --workspace --all-features --doc
```
