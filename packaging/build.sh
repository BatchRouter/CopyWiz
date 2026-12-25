#!/usr/bin/env bash
# Test and build CopyWiz for one system, then make its packages and check them. BuildWiz runs this.
#   bash packaging/build.sh <system> <Rust target> <version>
set -euo pipefail
system=$1 target=$2 version=$3
cd "$(dirname "$0")/.."

rustup component add clippy
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --release --target "$target"
cargo test --locked -p copywiz-desktop --profile desktop-dist --target "$target"
cargo build --locked -p copywiz-desktop --profile desktop-dist --target "$target"
cargo build --locked --profile dist-small -p copywiz-cli --target "$target"
cargo build --locked --release -p copywiz-ffi --target "$target"

bash packaging/package.sh "$version" "$system" "$target" dist
bash packaging/test-unix.sh "$version" "$system" dist --native
