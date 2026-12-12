#!/bin/sh
# Install CopyWiz (copywiz + cwz) into ~/.local/bin on macOS or Linux.
#   curl -fsSL https://linkek.github.io/CopyWiz/install.sh | sh
#   sh install.sh [--version v0.2.1]
set -eu

fail() {
    printf 'CopyWiz install: %s\n' "$*" >&2
    exit 1
}

base=https://github.com/Linkek/CopyWiz/releases
source=$base/latest/download
case "$#" in
    0) ;;
    2)
        [ "$1" = --version ] || fail 'Usage: sh install.sh [--version v0.2.0]'
        printf '%s\n' "$2" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$' || fail 'Use a release tag such as v0.2.0.'
        source=$base/download/$2
        ;;
    *) fail 'Usage: sh install.sh [--version v0.2.0]' ;;
esac

case "$(uname -s):$(uname -m)" in
    Linux:x86_64) asset=copywiz-linux-x64.tar.gz ;;
    Linux:aarch64 | Linux:arm64) asset=copywiz-linux-arm64.tar.gz ;;
    Darwin:*) asset=copywiz-macos-universal.tar.gz ;;
    *) fail 'Supported platforms are Linux x64/arm64 and macOS (Intel or Apple Silicon).' ;;
esac

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
trap 'exit 1' HUP INT TERM

download() {
    curl --proto '=https' --proto-redir '=https' --retry 3 -fLsS "$source/$1" -o "$scratch/$1"
}
download SHA256SUMS
download "$asset"
expected=$(awk -v asset="$asset" '$2 == asset || $2 == "*" asset { print tolower($1) }' "$scratch/SHA256SUMS")
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$scratch/$asset")
else
    actual=$(shasum -a 256 "$scratch/$asset")
fi
[ -n "$expected" ] && [ "$expected" = "${actual%% *}" ] || fail 'The download failed SHA-256 verification.'

mkdir "$scratch/pkg"
tar -xzf "$scratch/$asset" -C "$scratch/pkg"
bin=$HOME/.local/bin
install -d "$bin"
for cmd in copywiz cwz; do
    # Never replace an unrelated program that happens to have the same name.
    if [ -e "$bin/$cmd" ] && ! "$bin/$cmd" --version 2>/dev/null | grep -q '^copywiz '; then
        fail "An unrelated command already exists at $bin/$cmd."
    fi
done
install -m 755 "$scratch/pkg/copywiz" "$scratch/pkg/cwz" "$bin/"
printf 'CopyWiz %s is installed: %s/copywiz (and %s/cwz).\n' "$("$bin/copywiz" --version | cut -d' ' -f2)" "$bin" "$bin"
case ":$PATH:" in
    *":$bin:"*) printf '%s\n' 'Try: cwz --help' ;;
    *) printf 'Add %s to PATH, then try: cwz --help\n' "$bin" ;;
esac
