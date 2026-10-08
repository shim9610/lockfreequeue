#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo fmt --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
cargo run --locked --bin list_walkthrough
cargo run --locked --bin lost_update
cargo run --locked --bin delivery_check -- 10000 4
