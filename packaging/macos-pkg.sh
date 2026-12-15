#!/usr/bin/env bash
# Build the native CLI and SDK installer from a matching portable payload.
set -euo pipefail
version=$1 platform=$2 package=$3 out=$4

case "$platform" in
    macos-apple-silicon) architectures=arm64 ;;
    macos-intel) architectures=x86_64 ;;
    macos-universal) architectures=arm64,x86_64 ;;
    *) printf 'Unknown macOS package platform: %s\n' "$platform" >&2; exit 1 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
payload="$work/payload"
mkdir -p "$payload/bin" "$payload/lib" "$payload/include" "$payload/share/doc/copywiz"
install -m 755 "$package/copywiz" "$package/cwz" "$package/copywiz-desktop" "$payload/bin/"
install -m 644 "$package/lib/libcopywiz.dylib" "$package/lib/libcopywiz.a" "$payload/lib/"
install -m 644 "$package/include/copywiz.h" "$payload/include/"
install -m 644 "$package/README.md" "$package/LICENSE-MIT" "$package/LICENSE-APACHE" "$payload/share/doc/copywiz/"
install -d "$payload/share/doc/copywiz/notices"
install -m 644 "$package"/notices/*.txt "$payload/share/doc/copywiz/notices/"

pkgbuild --root "$payload" --identifier com.batchrouter.copywiz --version "$version" \
    --install-location /usr/local "$work/payload.pkg"
cat > "$work/Distribution" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>CopyWiz</title>
    <options customize="never" hostArchitectures="$architectures"/>
    <domains enable_anywhere="false" enable_currentUserHome="false" enable_localSystem="true"/>
    <volume-check><allowed-os-versions><os-version min="11.0"/></allowed-os-versions></volume-check>
    <choices-outline><line choice="copywiz"/></choices-outline>
    <choice id="copywiz" visible="false"><pkg-ref id="com.batchrouter.copywiz"/></choice>
    <pkg-ref id="com.batchrouter.copywiz">payload.pkg</pkg-ref>
</installer-gui-script>
EOF
productbuild --distribution "$work/Distribution" --package-path "$work" "$out/copywiz-$platform.pkg"
mkdir "$work/image"
cp "$out/copywiz-$platform.pkg" "$work/image/CopyWiz.pkg"
hdiutil create -quiet -ov -format UDZO -volname CopyWiz -srcfolder "$work/image" "$out/copywiz-$platform.dmg"
