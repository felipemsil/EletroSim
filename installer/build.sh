#!/usr/bin/env bash
# Monta o EletroSim.exe (Windows x64) e o instalador EletroSim-setup-x64.exe.
# Precisa de: rustup target add x86_64-pc-windows-gnu, mingw-w64 e nsis (makensis).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
crate="$(dirname "$here")"
version="$(grep -m1 '^version' "$crate/Cargo.toml" | cut -d'"' -f2)"
cargo build --release --target x86_64-pc-windows-gnu --manifest-path "$crate/Cargo.toml"
mkdir -p "$crate/target/instalador"
makensis -V2 -DVERSION="$version" \
  -DEXE="$crate/target/x86_64-pc-windows-gnu/release/eletrosim.exe" \
  -DICONS="$crate/assets" -DEXAMPLES="$crate/exemplos" \
  -DOUTFILE="$crate/target/instalador/EletroSim-setup-x64.exe" \
  "$here/eletrosim.nsi"
sha256sum "$crate/target/instalador/EletroSim-setup-x64.exe"
