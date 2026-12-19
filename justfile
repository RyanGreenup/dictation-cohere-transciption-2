set ignore-comments := true

# list the recipes
default:
  @just --list --unsorted

# Build a release binary in dist/; select CUDA and fall back to Docker when needed.
build backend="auto" builder="auto":
  bash scripts/build-release.sh {{quote(backend)}} {{quote(builder)}}

# fmt, supply chain, lint, docs (cheapest first)
check:
  cargo fmt --all --check
  cargo deny check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps

# unit and integration tests through nextest, then doctests (nextest does not run those)
test *args:
  cargo nextest run --workspace --all-features {{ args }}
  cargo test --workspace --all-features --doc

# `check`, then `test`
check-test:
  just check
  just test

# `check-test`, scoped by cargo-delta to packages changed since `base` (incl. uncommitted)
check-delta base="main":
  #!/usr/bin/env bash
  set -euo pipefail
  impact() { cargo delta -c delta.toml impact --base-ref '{{ base }}' -f cargo-args "$@"; }
  # Modified packages need fmt; their dependents (affected) can break, so lint,
  # document and test those too.
  modified=$(impact --modified)
  affected=$(impact --affected 2>/dev/null)
  # cargo-deny checks the whole graph, not a package, so key it off its inputs.
  merge_base=$(git merge-base '{{ base }}' HEAD)
  if { git diff --name-only "$merge_base"; git ls-files --others --exclude-standard; } \
      | grep -qE '(^|/)(Cargo\.(toml|lock)|deny\.toml|justfile)$'; then
    supply_chain=changed
  fi
  if [ -z "$affected" ] && [ -z "${supply_chain:-}" ]; then
    echo "nothing to check since {{ base }}"
    exit 0
  fi
  echo "modified: ${modified:-none}"
  echo "affected: ${affected:-none}"
  [ -n "$modified" ] && cargo fmt --check $modified
  [ -n "${supply_chain:-}" ] && cargo deny check
  [ -z "$affected" ] && exit 0
  cargo clippy --all-targets --all-features $affected -- -D warnings
  RUSTDOCFLAGS="-D warnings" cargo doc --all-features --no-deps $affected
  cargo nextest run --all-features $affected

# apply rustc and clippy suggestions, then reformat
fix:
  # rustc's own suggestions (unused imports, edition idioms, etc.)
  cargo fix --workspace --all-targets --all-features --allow-dirty --allow-staged
  # clippy's suggestions, the aggressive pass
  cargo clippy --fix --workspace --all-targets --all-features --allow-dirty --allow-staged
  cargo fmt --all

install: build
  cp ./dist/cohere-dictation ~/.local/bin/
