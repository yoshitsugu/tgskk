#!/usr/bin/env bash
set -euo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$project_root"
# The CMake projects look for these outputs under <root>/target.
export CARGO_TARGET_DIR="$project_root/target"

cargo build --locked -p tgskk-ffi "$@"
cargo build --locked --manifest-path third_party/gskkserv/Cargo.toml "$@"
