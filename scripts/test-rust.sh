#!/usr/bin/env bash
set -euo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$project_root"
export CARGO_TARGET_DIR="$project_root/target"

cargo test --workspace --locked "$@"
cargo test --manifest-path third_party/gskkserv/Cargo.toml --locked "$@"
# The capi feature compiles cskk's C ABI module; without it, that module's tests are skipped.
cargo test --manifest-path third_party/cskk/Cargo.toml --workspace --features cskk/capi --locked "$@"
