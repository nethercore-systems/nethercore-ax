#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

usage() { echo "Usage: tools/check.sh {fmt|check|test|ci}" >&2; exit 2; }
[[ $# == 1 ]] || usage

case "$1" in
  fmt) cargo fmt --all ;;
  check)
    cargo fmt --all -- --check
    cargo clippy --locked --workspace --all-targets -- -D warnings
    ;;
  test)
    cargo test --locked --workspace
    python -m unittest discover -s tools
    ;;
  ci)
    export CARGO_PROFILE_DEV_DEBUG=0
    "$0" check
    "$0" test
    ;;
  *) usage ;;
esac
