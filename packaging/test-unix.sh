#!/usr/bin/env bash
# Verify the portable build and user installer. Run with --native on a disposable CI runner.
set -euo pipefail
version=$1 platform=$2 dist=$(cd "$3" && pwd)
mode=${4:-}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
mounted=
cleanup() {
    if [[ -n "$mounted" ]] && ! hdiutil detach "$mounted" -quiet; then
        printf 'The CopyWiz image is still mounted at %s.\n' "$mounted" >&2
        return 1
    fi
    rm -rf "$work"
}
trap cleanup EXIT

check_commands() {
    local directory=$1
    [[ $("$directory/copywiz" --version) == "copywiz $version" ]]
    [[ $("$directory/cwz" --version) == "copywiz $version" ]]
    [[ $("$directory/copywiz-desktop" --version) == "copywiz-desktop $version" ]]
    [[ $("$directory/cwz" desktop --version) == "copywiz-desktop $version" ]]
    mkdir -p "$work/source"
    printf 'CopyWiz smoke test\n' > "$work/source/input.txt"
    "$directory/copywiz" copy --verify "$work/source" "$work/dest"
    cmp "$work/source/input.txt" "$work/dest/input.txt"
}

mkdir "$work/portable" "$work/home" "$work/mock" "$work/assets"
archive="copywiz-$platform.tar.gz"
tar -xzf "$dist/$archive" -C "$work/portable"
check_commands "$work/portable"
cmp "$root/LICENSE-APACHE" "$work/portable/LICENSE-APACHE"
cmp "$root/LICENSE-MIT" "$work/portable/LICENSE-MIT"
diff -qr "$root/packaging/notices" "$work/portable/notices"
cmp "$root/crates/copywiz-ffi/include/copywiz.h" "$work/portable/include/copywiz.h"
test -s "$work/portable/lib/libcopywiz.a"

asset=$archive
if [[ "$platform" == macos-* ]]; then
    asset=copywiz-macos-universal.tar.gz
    codesign --verify --strict "$work/portable/copywiz" "$work/portable/cwz" "$work/portable/copywiz-desktop" "$work/portable/lib/libcopywiz.dylib"
else
    test -s "$work/portable/lib/libcopywiz.so"
fi
cp "$dist/$archive" "$work/assets/$asset"
(
    cd "$work/assets"
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$asset"; else shasum -a 256 "$asset"; fi
) > "$work/assets/SHA256SUMS"

# Run the published script against this job's packages, including the pinned-version URL.
installer=${APP_INSTALL_SH:?Set APP_INSTALL_SH to install.sh, made with: python BuildWiz/scripts/app.py scripts target/scripts}
cat > "$work/mock/curl" <<'SH'
#!/bin/sh
set -eu
while [ "$#" -gt 3 ]; do shift; done
[ "$1" = --output ]
case "$3" in
    "https://github.com/BatchRouter/CopyWiz/releases/download/v$COPYWIZ_TEST_VERSION/"*) ;;
    *) exit 1 ;;
esac
cp "$COPYWIZ_TEST_ASSETS/${3##*/}" "$2"
SH
chmod +x "$work/mock/curl"
export COPYWIZ_TEST_ASSETS="$work/assets" COPYWIZ_TEST_VERSION="$version"
HOME="$work/home" PATH="$work/mock:$PATH" sh "$installer" --version "v$version"
check_commands "$work/home/.local/bin"
cmp "$root/LICENSE-APACHE" "$work/home/.local/share/doc/copywiz/LICENSE-APACHE"
diff -qr "$root/packaging/notices" "$work/home/.local/share/doc/copywiz/notices"
printf '\ncorrupt\n' >> "$work/assets/$asset"
if HOME="$work/home" PATH="$work/mock:$PATH" sh "$installer" --version "v$version"; then
    printf 'The shell installer accepted a corrupted archive.\n' >&2
    exit 1
fi
check_commands "$work/home/.local/bin"

if [[ "$mode" != --native ]]; then exit 0; fi

case "$platform" in
    linux-*)
        bash "$BUILDWIZ/linux/test-appimage.sh" "$dist/copywiz-$platform.AppImage" "$version" '^CopyWiz$'
        sudo dpkg -i "$dist/copywiz-$platform.deb"
        check_commands /usr/bin
        diff -qr "$root/packaging/notices" /usr/share/doc/copywiz/notices
        sudo dpkg -r copywiz

        # Ubuntu does not register its system libraries in rpm's package database.
        sudo rpm -i --nodeps "$dist/copywiz-$platform.rpm"
        check_commands /usr/bin
        diff -qr "$root/packaging/notices" /usr/share/doc/copywiz/notices
        sudo rpm -e copywiz
        ;;
    macos-*)
        mkdir "$work/mount"
        # Hosted macOS runners sometimes refuse the first attach with
        # "Resource temporarily unavailable"; retry before failing.
        for attempt in 1 2 3 4 5; do
            if hdiutil attach -nobrowse -readonly -mountpoint "$work/mount" "$dist/copywiz-$platform.dmg"; then
                mounted="$work/mount"
                break
            fi
            if (( attempt == 5 )); then
                printf 'Could not mount the CopyWiz image after %d attempts.\n' "$attempt" >&2
                exit 1
            fi
            sleep $((attempt * 3))
        done
        cmp "$dist/copywiz-$platform.pkg" "$mounted/CopyWiz.pkg"
        sudo installer -pkg "$mounted/CopyWiz.pkg" -target /
        check_commands /usr/local/bin
        pkgutil --pkg-info com.batchrouter.copywiz | grep -Fx "version: $version"
        cmp "$root/LICENSE-APACHE" /usr/local/share/doc/copywiz/LICENSE-APACHE
        diff -qr "$root/packaging/notices" /usr/local/share/doc/copywiz/notices
        ;;
esac
