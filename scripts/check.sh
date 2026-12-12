#!/usr/bin/env bash
set -euo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$project_root"

bash scripts/lint.sh "$@"
python3 scripts/check-versions.py
python3 -m unittest discover -s scripts/tests
bash scripts/test-rust.sh "$@"
