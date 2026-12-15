#!/usr/bin/env bash
# Merge the Apple Silicon and Intel archives and build a universal Installer package.
#   bash packaging/universal.sh <version> <dist-dir>
set -euo pipefail
version=$1
dist=$(cd "$2" && pwd)
root=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/arm" "$work/intel" "$work/uni"
tar -xzf "$dist/copywiz-macos-apple-silicon.tar.gz" -C "$work/arm"
tar -xzf "$dist/copywiz-macos-intel.tar.gz" -C "$work/intel"
cp -R "$work/arm/." "$work/uni/"
for f in copywiz cwz copywiz-desktop lib/libcopywiz.dylib lib/libcopywiz.a; do
    lipo -create "$work/arm/$f" "$work/intel/$f" -output "$work/uni/$f"
    lipo "$work/uni/$f" -verify_arch arm64 x86_64
done
codesign --force --sign - "$work/uni/copywiz" "$work/uni/cwz" "$work/uni/copywiz-desktop" "$work/uni/lib/libcopywiz.dylib"
tar -C "$work/uni" -czf "$dist/copywiz-macos-universal.tar.gz" .
bash "$root/macos-pkg.sh" "$version" macos-universal "$work/uni" "$dist"
