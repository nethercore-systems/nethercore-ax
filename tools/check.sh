#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

usage() { echo "Usage: tools/check.sh {fmt|check|test|ci|cadence}" >&2; exit 2; }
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
  cadence)
    # An empty libtest filter can exit successfully. Require the full exercise.
    result=$(cargo test --locked --release -p ax-core --lib game::draw_tests::pickup_cadence_stress -- --ignored --exact --nocapture 2>&1) || {
      printf '%s\n' "$result" >&2
      exit 1
    }
    printf '%s\n' "$result"
    grep -Fq 'test result: ok. 1 passed; 0 failed;' <<< "$result"
    test "$(grep -c '^paced: 4 ticks,' <<< "$result")" -eq 6
    test "$(grep -c '^fake clock:' <<< "$result")" -eq 6
    test "$(grep -Ec '^fake clock: 720 ticks, 365 dispatches, 5 frames, catch-up dispatches=359, max update burst [0-9]+([.][0-9]+)?(ns|µs|ms|s)[[:space:]]*$' <<< "$result")" -eq 6
    ;;
  ci)
    export CARGO_PROFILE_DEV_DEBUG=0
    "$0" check
    "$0" test
    ;;
  *) usage ;;
esac
