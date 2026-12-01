#!/bin/sh
# Builds klistra in a Debian 12 container (glibc 2.36, so it runs on most
# current distributions) and packs a bundle that install.sh installs
# without Rust:  tar xf klistra-*.tar.gz && klistra-*/packaging/install.sh
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
VER=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p "$HOME/.cargo/registry"
docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/cargo \
    -v "$HOME/.cargo/registry:/cargo/registry" -v "$ROOT:/src" -w /src \
    -e CARGO_TARGET_DIR=/src/target/portable rust:1-bookworm cargo build --release
OUT="target/bundle/klistra-$VER"
rm -rf "$OUT"
mkdir -p "$OUT/bin" "$OUT/assets/emoji"
cp target/portable/release/klistra target/portable/release/klistrad "$OUT/bin/"
cp -r assets/emoji/kw "$OUT/assets/emoji/"
cp -r packaging "$OUT/"
cp README.md "$OUT/"
tar -C target/bundle -czf "target/bundle/klistra-$VER-linux-x86_64.tar.gz" "klistra-$VER"
echo "target/bundle/klistra-$VER-linux-x86_64.tar.gz"
