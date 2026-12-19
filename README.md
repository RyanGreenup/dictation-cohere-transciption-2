# Cohere Dictation

Record audio and transcribe speech locally on Linux. Python is not required.

## Usage

> [!NOTE]
> **TODO** Asciinema to show it.

```sh
cargo run -- --help
cargo run -- list-microphones
cargo run -- record speech.wav --duration 5
cargo run -- dictate --language en --transcript-style clean
```

`record` writes mono, 16 kHz, signed 16-bit PCM in a WAV file.
To choose a microphone, pass a key from `list-microphones` to `--microphone`.
Without a duration, press Ctrl-C to save the recording.

The first `dictate` run uses a model from the Hugging Face cache if available.
Otherwise, it downloads and caches Cohere Transcribe 2 Nano Q8_0.
Rustls verifies HTTPS certificates against the system certificate store.
To use a local GGUF model, pass `--model /path/to/model.gguf`. Transcripts go to
standard output.

Install the binary with `cargo install --path crates/cli`. Shell completions:

```sh
cohere-dictation completions bash > ~/.local/share/bash-completion/completions/cohere-dictation
```

## Nix builds

```sh
nix build .#cpu
nix build .#cuda
./result/bin/cohere-dictation --help
```

`nix build` defaults to the CPU build. The CUDA build targets compute capability
8.9 (for example, an RTX 4090) and uses the host NVIDIA driver. It does not
require the CUDA Toolkit on the host. For other GPU targets or to build a binary
that does not need Nix, use the release recipe below.

Run `nix develop` for the Rust development shell.

## Release build

Run `just build` to produce `dist/cohere-dictation`. The recipe builds with CUDA
if `nvidia-smi` reports an NVIDIA GPU. If the local build tools or CUDA Toolkit
are missing, it uses Docker Buildx to export the binary to the same path.
The container does not need access to the GPU.
Linux release binaries require the ALSA runtime library (`libasound.so.2`).

```sh
just build cpu          # Build without CUDA
just build cuda docker  # Force a CUDA build in Docker
```

The CUDA binary selects a usable GPU at startup and uses the CPU if none is
available. It needs a compatible NVIDIA driver to use CUDA, not the CUDA Toolkit.
For a different GPU, set `CUDA_ARCHITECTURES` to its compute capability without
the decimal point, such as `89` for an RTX 4090. Separate multiple values with
semicolons. If no GPU is visible when you request CUDA, the build defaults to
`75-virtual` for Turing and newer GPUs.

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

Building locally requires a C and C++ toolchain and CMake. On Linux, it also
requires `pkg-config` and the ALSA development files. OpenSSL is not required.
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
