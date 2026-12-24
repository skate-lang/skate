#!/bin/sh
# Packs the programs in target/release/ into an RPM package.
#
#   tools/build-rpm.sh dist                  writes dist/skate-lang-X.Y.Z-1.<arch>.rpm,
#                                            X.Y.Z from Cargo.toml
#   tools/build-rpm.sh dist 0.4.0~1a2b3c4    the same, under that version
#
# It runs on RHEL 10 or a rebuild of it, after `cargo build --release
# --locked --bins`, and needs rpm-build. The package is for the
# machine's own architecture, and for a glibc at least as new as the one
# the programs use here, so build on the oldest release it's for.
#
# The package is called skate-lang, as the .deb is; the command is
# `skate`. It installs programs and nothing that runs by itself:
# docs/<minor>/tools/serve.md has a systemd unit.
set -eu

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
    echo "usage: tools/build-rpm.sh OUTPUT_DIR [VERSION]" >&2
    exit 2
fi
mkdir -p "$1"
out=$(cd "$1" && pwd)

cd "$(dirname "$0")/.."
version=${2:-$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml)}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# mktemp's folder is private, and the package's own folders aren't.
umask 022
files="$work/files"
mkdir -p "$files"

# Every crate with a src/main.rs is a program, as the Makefile's
# PROGRAMS. They go side by side: `skate` looks beside itself first.
programs=
for main in crates/*/src/main.rs; do
    program=$(basename "$(dirname "$(dirname "$main")")")
    if [ ! -x "target/release/$program" ]; then
        echo "build-rpm: target/release/$program is missing: run \`cargo build --release --locked --bins\` first" >&2
        exit 1
    fi
    install -m 755 "target/release/$program" "$files/$program"
    programs="$programs $program"
done
cp LICENSE-MIT LICENSE-APACHE "$files/"

# The libraries the programs load are found by rpmbuild itself, from
# the programs: `libc.so.6(GLIBC_2.34)(64bit)` and the like.
# ca-certificates: what an outgoing HTTPS connection is checked against.
{
    cat <<SPEC
Name:           skate-lang
Version:        $version
Release:        1
Summary:        Programming language for web pages and JSON APIs
License:        MIT OR Apache-2.0
URL:            https://www.skate-lang.dev
Recommends:     ca-certificates
Conflicts:      skate

# The programs are built already, by cargo: rpmbuild packs them as they
# are, with no debuginfo package and no stripping.
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none

%description
Skate is a strictly typed language for server-rendered pages and JSON
APIs. This package has the skate command and the programs it runs: the
checker, the web server, the test runner, and the editor support.

%install
install -d %{buildroot}%{_bindir}
SPEC
    for program in $programs; do
        echo "install -m 755 $files/$program %{buildroot}%{_bindir}/$program"
    done
    echo "install -d %{buildroot}%{_licensedir}/skate-lang"
    echo "install -m 644 $files/LICENSE-MIT $files/LICENSE-APACHE %{buildroot}%{_licensedir}/skate-lang/"
    echo
    echo "%files"
    for program in $programs; do
        echo "%{_bindir}/$program"
    done
    echo "%license %{_licensedir}/skate-lang/LICENSE-MIT"
    echo "%license %{_licensedir}/skate-lang/LICENSE-APACHE"
} >"$work/skate-lang.spec"

rpmbuild --quiet -bb \
    --define "_topdir $work/rpmbuild" \
    --define "_rpmdir $out" \
    --define '_build_name_fmt %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm' \
    "$work/skate-lang.spec" >&2
ls "$out"/skate-lang-"$version"-1.*.rpm
