#!/bin/bash
# Proves the linked Rust files of wavekv/src as they stand. Needs the release package of Rattle Foundation
# v0.1.0-preview.4 on PATH, and Python 3.11 or newer.
set -euo pipefail
cd "$(dirname "$0")"
python3 link.py
cargo-rattle prove --manifest-path wavekv/Rattle.json "$@"
