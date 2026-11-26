#!/bin/sh
# Assembles an installable copy of the Zed extension in OUT_DIR: the
# extension's own files plus the tree-sitter queries, with the grammar
# fetched from REPOSITORY at REV.
#
#   editors/zed/assemble.sh OUT_DIR REPOSITORY REV
#
# `make zed-dev` runs it for this checkout's current commit.
set -eu

out=$1
repository=$2
rev=$3
here=$(cd "$(dirname "$0")" && pwd)
queries=$here/../tree-sitter-skate/queries

rm -rf "$out"
mkdir -p "$out/languages/skate"
command cp -R "$here/src" "$here/Cargo.toml" "$here/Cargo.lock" "$here/LICENSE" "$out/"
command cp "$here/languages/skate/config.toml" "$out/languages/skate/"
# The shared highlights, then the Zed-specific queries (including Zed's
# own injections).
command cp "$queries/highlights.scm" "$out/languages/skate/"
command cp "$queries"/zed/*.scm "$out/languages/skate/"

# Point the grammar at REPOSITORY and REV.
sed -e "/^\[grammars.skate\]/,/^\[/ s|^repository = .*|repository = \"$repository\"|" \
    -e "/^\[grammars.skate\]/,/^\[/ s|^rev = .*|rev = \"$rev\"|" \
    "$here/extension.toml" >"$out/extension.toml"
