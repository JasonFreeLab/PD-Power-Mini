#!/usr/bin/env bash
# PD Power Mini - Linux / WSL release build
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

echo "============================================================"
echo " PD Power Mini - Linux / WSL release build"
echo "============================================================"

./tools/bootstrap.sh

cargo build --release
cargo test

mkdir -p release
cp target/release/pd-power-mini release/pd-power-mini
cp README.md release/README.md
cp LICENSE release/LICENSE

echo "Done"
echo "  binary : $ROOT/release/pd-power-mini"
echo "  target : $ROOT/target/release/pd-power-mini"
