#!/usr/bin/env bash
set -euo pipefail

readonly RUST_BIN=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
readonly SOURCE=rust/src/jobs/revenuecat_webhook_chain_tests.rs
readonly TEMP_DIR=/dev/shm/ferry-revenuecat-webhook-chain-$$

# remove every bounded compiler artifact on exit
cleanup() {
  rm -rf -- "$TEMP_DIR"
}
trap cleanup EXIT
mkdir -p "$TEMP_DIR"

"$RUST_BIN/rustfmt" --edition 2024 --check "$SOURCE"
"$RUST_BIN/clippy-driver" --edition 2024 --test -D warnings "$SOURCE" \
  -o "$TEMP_DIR/revenuecat-webhook-chain-clippy"
"$RUST_BIN/rustc" --edition 2024 --test "$SOURCE" \
  -o "$TEMP_DIR/revenuecat-webhook-chain-tests"
"$TEMP_DIR/revenuecat-webhook-chain-tests"
