# Cohere Dictation

Rust workspace. Conventions are in `docs/workspace-checklist.md`; read it before
adding crates, dependencies or lints.

- Logic goes in `crates/cohere_dictation`. `crates/cli` only parses, calls and prints.
- Add dependencies to `[workspace.dependencies]` in the root `Cargo.toml`, then
  `<name>.workspace = true` in the member.
- Prefer `#[expect(..., reason = "...")]` over `#[allow]` when a lint must be silenced.
- Verify with `just check-test`. Do not report work complete until it passes.
