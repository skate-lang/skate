#!/bin/sh
# Packs the programs in target/release/ into a Debian package.
#
#   tools/build-deb.sh dist                  writes dist/skate-lang_X.Y.Z_<arch>.deb,
#                                            X.Y.Z from Cargo.toml
#   tools/build-deb.sh dist 0.4.0~1a2b3c4    the same, under that version
#
# It runs on Debian, after `cargo build --release --locked --bins`, and
# needs dpkg-dev. The package is for the machine's own architecture, and
# for a glibc at least as new as the one the programs use here, so build
# on the oldest release it's for.
#
# The package is called skate-lang, as another program has the name
# skate; the command is `skate`. It installs programs and nothing that
# runs by itself: docs/<minor>/tools/serve.md has a systemd unit.
set -eu

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
    echo "usage: tools/build-deb.sh OUTPUT_DIR [VERSION]" >&2
    exit 2
fi
mkdir -p "$1"
out=$(cd "$1" && pwd)

cd "$(dirname "$0")/.."
version=${2:-$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml)}
arch=$(dpkg --print-architecture)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root="$work/root"
# mktemp's folder is private, and the package's own folders aren't.
umask 022
mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/doc/skate-lang"

# Every crate with a src/main.rs is a program, as the Makefile's
# PROGRAMS. They go side by side: `skate` looks beside itself first.
for main in crates/*/src/main.rs; do
    program=$(basename "$(dirname "$(dirname "$main")")")
    if [ ! -x "target/release/$program" ]; then
        echo "build-deb: target/release/$program is missing: run \`cargo build --release --locked --bins\` first" >&2
        exit 1
    fi
    install -m 755 "target/release/$program" "$root/usr/bin/$program"
done

{
    echo "Skate is licensed under either of the two licenses below, at your option."
    echo
    cat LICENSE-MIT
    echo
    cat LICENSE-APACHE
} >"$root/usr/share/doc/skate-lang/copyright"

# The libraries the programs load, each with the oldest version that has
# what they use. dpkg-shlibdeps reads a source package's debian/control,
# so it gets one that says nothing.
mkdir -p "$work/source/debian"
printf 'Source: skate-lang\n\nPackage: skate-lang\nArchitecture: any\n' >"$work/source/debian/control"
depends=$(cd "$work/source" && dpkg-shlibdeps -O "$root"/usr/bin/* | sed -n 's/^shlibs:Depends=//p')
if [ -z "$depends" ]; then
    echo "build-deb: dpkg-shlibdeps found no libraries the programs need, and they need libc6" >&2
    exit 1
fi

# ca-certificates: what an outgoing HTTPS connection is checked against.
cat >"$root/DEBIAN/control" <<CONTROL
Package: skate-lang
Version: $version
Architecture: $arch
Maintainer: Skate <security@skate-lang.dev>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $depends
Recommends: ca-certificates
Conflicts: skate
Section: devel
Priority: optional
Homepage: https://www.skate-lang.dev
Description: programming language for web pages and JSON APIs
 Skate is a strictly typed language for server-rendered pages and JSON
 APIs. This package has the skate command and the programs it runs: the
 checker, the web server, the test runner, and the editor support.
CONTROL

deb="$out/skate-lang_${version}_${arch}.deb"
dpkg-deb --build --root-owner-group "$root" "$deb" >&2
printf '%s\n' "$deb"
