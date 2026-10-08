#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo build --locked --release --bin skipmap_leak
mkdir -p results/local
for lab_case in default clear; do
    lab_args=()
    if [[ ${lab_case} == clear ]]; then lab_args=(--clear); fi
    set +e
    cargo run --locked --release --bin skipmap_leak -- "${lab_args[@]}" >"results/local/skipmap-${lab_case}.log" 2>&1
    lab_exit=$?
    set -e
    if [[ ${lab_exit} -eq 0 ]] || ! grep -Eq 'missing=\[[0-9]' "results/local/skipmap-${lab_case}.log"; then
        cat "results/local/skipmap-${lab_case}.log"
        echo 'Expected destructor omission was not observed; investigate this environment.' >&2
        exit 1
    fi
    grep 'missing=' "results/local/skipmap-${lab_case}.log"
done
cargo run --locked --release --bin skipmap_leak -- --clear --cleanup
