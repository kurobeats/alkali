#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

run_gate() {
  local label=$1
  shift
  printf '\n==> %s\n' "$label"
  if ! "$@"; then
    printf '\nFAILED: %s\n' "$label" >&2
    exit 1
  fi
}

run_gate "cargo fmt --check" cargo fmt --check
run_gate "cargo clippy --workspace --all-targets -- -D warnings" \
  cargo clippy --workspace --all-targets -- -D warnings
run_gate "cargo test --workspace" cargo test --workspace

printf '\nPASS: fmt, clippy (-D warnings), workspace tests\n'
