#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
lab_miri_toolchain="${MIRI_TOOLCHAIN:-nightly-2026-10-06}"
export MIRIFLAGS="${MIRIFLAGS:--Zmiri-strict-provenance -Zmiri-symbolic-alignment-check}"
cargo "+${lab_miri_toolchain}" miri test --locked --lib --test correctness
cargo "+${lab_miri_toolchain}" miri run --locked --bin list_walkthrough
mkdir -p results/local
set +e
cargo "+${lab_miri_toolchain}" miri run --locked --features broken-demo --bin broken_spsc >results/local/broken-spsc.log 2>&1
lab_broken_status=$?
set -e
if [[ ${lab_broken_status} -eq 0 ]] || ! grep -Eqi 'data race' results/local/broken-spsc.log; then
    cat results/local/broken-spsc.log
    echo 'Expected a Miri data-race diagnostic; got a different outcome.' >&2
    exit 1
fi
echo 'Expected failure confirmed: broken_spsc has a data race (results/local/broken-spsc.log).'
