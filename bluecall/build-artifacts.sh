#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
source "$HOME/.cargo/env" 2>/dev/null || true
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo build --release
mkdir -p artifacts
install -m 0755 target/release/bluecall artifacts/bluecall-linux-x86_64
cargo generate-rpm
cp target/generate-rpm/bluecall-*.rpm artifacts/
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/BlueCall"
cp -a Cargo.toml Cargo.lock README.md LICENSE install.sh uninstall.sh build-artifacts.sh src docs packaging "$STAGE/BlueCall/"
mkdir -p "$STAGE/BlueCall/bin"
install -m 0755 target/release/bluecall "$STAGE/BlueCall/bin/bluecall"
tar -C "$STAGE" -czf artifacts/BlueCall-portable-linux-x86_64.tar.gz BlueCall
printf '\nArtifacts created:\n'
ls -lh artifacts
