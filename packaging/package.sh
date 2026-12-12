#!/usr/bin/env bash
# Package CopyWiz for macOS or Linux.
#   bash packaging/package.sh <version> <platform> <target> <outdir>
# platform: linux-x64 | linux-arm64 | macos-apple-silicon | macos-intel
# Produces a portable tar archive plus native DEB/RPM or macOS Installer packages.
set -euo pipefail
version=$1 platform=$2 target=$3 out=$4
root=$(cd "$(dirname "$0")/.." && pwd)
cli="${CARGO_TARGET_DIR:-$root/target}/$target/dist-small"
lib="${CARGO_TARGET_DIR:-$root/target}/$target/release"
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

case "$platform" in macos-*) dylib=libcopywiz.dylib ;; *) dylib=libcopywiz.so ;; esac

# Archive layout: the two commands at the top (what install.sh expects), the library aside.
mkdir -p "$stage/pkg/lib" "$stage/pkg/include"
install -m 755 "$cli/copywiz" "$cli/cwz" "$stage/pkg/"
install -m 644 "$lib/$dylib" "$lib/libcopywiz.a" "$stage/pkg/lib/"
install -m 644 "$root/crates/copywiz-ffi/include/copywiz.h" "$stage/pkg/include/"
install -m 644 "$root/README.md" "$root/LICENSE-MIT" "$root/LICENSE-APACHE" "$stage/pkg/"
if [[ "$platform" == macos-* ]]; then
    # Ad-hoc signatures (Apple Silicon refuses unsigned code); no notarization.
    codesign --force --sign - "$stage/pkg/copywiz" "$stage/pkg/cwz" "$stage/pkg/lib/$dylib"
fi
tar -C "$stage/pkg" -czf "$out/copywiz-$platform.tar.gz" .

if [[ "$platform" == macos-* ]]; then
    bash "$root/packaging/macos-pkg.sh" "$version" "$platform" "$stage/pkg" "$out"
else
    case "$platform" in linux-x64) deb_arch=amd64 rpm_arch=x86_64 ;; linux-arm64) deb_arch=arm64 rpm_arch=aarch64 ;; esac
    deb="$stage/deb"
    mkdir -p "$deb/DEBIAN" "$deb/usr/bin" "$deb/usr/lib" "$deb/usr/include" "$deb/usr/share/doc/copywiz"
    install -m 755 "$cli/copywiz" "$cli/cwz" "$deb/usr/bin/"
    install -m 644 "$lib/libcopywiz.so" "$lib/libcopywiz.a" "$deb/usr/lib/"
    install -m 644 "$root/crates/copywiz-ffi/include/copywiz.h" "$deb/usr/include/"
    install -m 644 "$root/README.md" "$root/LICENSE-MIT" "$root/LICENSE-APACHE" "$deb/usr/share/doc/copywiz/"
    cat > "$deb/DEBIAN/control" <<EOF
Package: copywiz
Version: $version
Architecture: $deb_arch
Maintainer: BatchRouter <hello@batchrouter.com>
Homepage: https://batchrouter.github.io/CopyWiz/
Section: utils
Priority: optional
Depends: libc6
Description: Fast, honest file copier (copywiz, or cwz for short)
 Picks the quickest way to move every file, checks every byte with BLAKE3 on
 request, and reports exactly what could not be preserved.
EOF
    dpkg-deb --root-owner-group --build "$deb" "$out/copywiz-$platform.deb"

    top="$stage/rpm"
    mkdir -p "$top/SPECS" "$top/BUILDROOT"
    cat > "$top/SPECS/copywiz.spec" <<EOF
Name: copywiz
Version: $version
Release: 1
Summary: Fast, honest file copier (copywiz, or cwz for short)
License: MIT OR Apache-2.0
URL: https://batchrouter.github.io/CopyWiz/
Vendor: BatchRouter
BuildArch: $rpm_arch
%description
Picks the quickest way to move every file, checks every byte with BLAKE3 on
request, and reports exactly what could not be preserved.
%install
mkdir -p %{buildroot}/usr/bin %{buildroot}/usr/lib64 %{buildroot}/usr/include %{buildroot}/usr/share/doc/copywiz
install -m 755 "$cli/copywiz" "$cli/cwz" %{buildroot}/usr/bin/
install -m 644 "$lib/libcopywiz.so" "$lib/libcopywiz.a" %{buildroot}/usr/lib64/
install -m 644 "$root/crates/copywiz-ffi/include/copywiz.h" %{buildroot}/usr/include/
install -m 644 "$root/README.md" "$root/LICENSE-MIT" "$root/LICENSE-APACHE" %{buildroot}/usr/share/doc/copywiz/
%files
/usr/bin/copywiz
/usr/bin/cwz
/usr/lib64/libcopywiz.so
/usr/lib64/libcopywiz.a
/usr/include/copywiz.h
/usr/share/doc/copywiz
EOF
    rpmbuild --define "_topdir $top" --define "_build_id_links none" -bb "$top/SPECS/copywiz.spec"
    cp "$top"/RPMS/*/copywiz-*.rpm "$out/copywiz-$platform.rpm"
fi
ls -l "$out"
