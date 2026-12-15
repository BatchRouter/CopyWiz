#!/bin/sh
# Install the CopyWiz desktop and commands into ~/.local/bin on macOS or Linux.
#   curl -fsSL https://batchrouter.github.io/CopyWiz/install.sh | sh
#   sh install.sh [--version vX.Y.Z]
set -eu

fail() {
    printf 'CopyWiz install: %s\n' "$*" >&2
    exit 1
}

base=https://github.com/BatchRouter/CopyWiz/releases
source=$base/latest/download
usage='Usage: sh install.sh [--version vX.Y.Z]'
case "$#" in
    0) ;;
    1)
        [ "$1" = --help ] || fail "$usage"
        printf '%s\n' "$usage"
        exit 0
        ;;
    2)
        [ "$1" = --version ] || fail "$usage"
        case "$2" in *[!v0-9.]*) fail 'Use a release tag in vX.Y.Z format.' ;; esac
        printf '%s\n' "$2" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$' || fail 'Use a release tag in vX.Y.Z format.'
        source=$base/download/$2
        ;;
    *) fail "$usage" ;;
esac

case "$(uname -s):$(uname -m)" in
    Linux:x86_64) asset=copywiz-linux-x64.tar.gz ;;
    Linux:aarch64 | Linux:arm64) asset=copywiz-linux-arm64.tar.gz ;;
    Darwin:arm64 | Darwin:x86_64) asset=copywiz-macos-universal.tar.gz ;;
    *) fail 'Supported platforms are Linux x64/arm64 and macOS (Intel or Apple Silicon).' ;;
esac

case "${HOME:-}" in /*) ;; *) fail 'Set HOME to an absolute path.' ;; esac
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' 0
trap 'exit 1' HUP INT TERM

download() {
    curl --disable --proto '=https' --proto-redir '=https' --retry 3 -fLsS "$source/$1" -o "$scratch/$1"
}
download SHA256SUMS
download "$asset"
expected=$(awk -v asset="$asset" '$2 == asset || $2 == "*" asset { print tolower($1) }' "$scratch/SHA256SUMS")
if [ "${#expected}" -ne 64 ]; then fail 'The release must provide one SHA-256 checksum for this package.'; fi
case "$expected" in *[!0-9a-f]*) fail 'The release contains an invalid SHA-256 checksum.' ;; esac
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum < "$scratch/$asset")
else
    actual=$(shasum -a 256 < "$scratch/$asset")
fi
[ "$expected" = "${actual%% *}" ] || fail 'The download failed SHA-256 verification.'

mkdir "$scratch/pkg"
tar -xzf "$scratch/$asset" -C "$scratch/pkg"
bin=$HOME/.local/bin
install -d "$bin"
set -- copywiz cwz
if [ -f "$scratch/pkg/copywiz-desktop" ]; then set -- "$@" copywiz-desktop; fi
for cmd do
    expected='^copywiz '
    if [ "$cmd" = copywiz-desktop ]; then expected='^copywiz-desktop '; fi
    # Never replace an unrelated program that happens to have the same name.
    if [ -L "$bin/$cmd" ] || { [ -e "$bin/$cmd" ] && ! "$bin/$cmd" --version 2>/dev/null | grep -q "$expected"; }; then
        fail "An unrelated command already exists at $bin/$cmd."
    fi
done
for cmd do install -m 755 "$scratch/pkg/$cmd" "$bin/$cmd"; done
doc=$HOME/.local/share/doc/copywiz
install -d "$doc"
install -m 644 "$scratch/pkg/LICENSE-APACHE" "$scratch/pkg/LICENSE-MIT" "$doc/"
if [ -d "$scratch/pkg/notices" ]; then
    install -d "$doc/notices"
    install -m 644 "$scratch"/pkg/notices/*.txt "$doc/notices/"
fi
printf 'CopyWiz %s is installed: %s/copywiz (and %s/cwz).\n' "$("$bin/copywiz" --version | cut -d' ' -f2)" "$bin" "$bin"
case ":$PATH:" in
    *":$bin:"*) printf '%s\n' 'Try: cwz --help' ;;
    *) printf 'Add %s to PATH, then try: cwz --help\n' "$bin" ;;
esac
if [ -f "$scratch/pkg/copywiz-desktop" ]; then
    printf 'Open the desktop with %s/cwz desktop.\n' "$bin"
fi
