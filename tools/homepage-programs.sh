#!/bin/sh
# Prints the folder holding the skate programs the homepage is checked,
# tested and served with, building them if they aren't yet:
#
#   tools/homepage-programs.sh skate-check skate-test
#
# The homepage is pinned to the release homepage/release.toml names.
# Once it's tagged, that's the tag's programs, built once into
# target/toolchain/v<version>/bin/ (tools/toolchain.sh), all of them.
# Before it's tagged (`tagged = false`), it's this checkout's, which
# carries that version: the programs named, with `skate`, built into
# target/debug/, as `make site` builds the docs site's.
#
# Cargo's output goes to standard error, the path alone to standard
# output, so `PATH="$(tools/homepage-programs.sh skate-serve):$PATH"`
# works.
set -eu

# A hook, or a tool run from one, may have pointed git elsewhere.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

root=$(git rev-parse --show-toplevel)
cd "$root"

version=$(sed -n "s/^version = '\([0-9.]*\)'$/\1/p" homepage/release.toml)
tagged=$(sed -n 's/^tagged = \(.*\)$/\1/p' homepage/release.toml)
case "$tagged" in
    '')
        exec tools/toolchain.sh "v$version"
        ;;
    false) ;;
    *)
        echo "homepage-programs: homepage/release.toml has \`tagged = $tagged\`: write \`tagged = false\` before $version is tagged, and no \`tagged\` line after" >&2
        exit 1
        ;;
esac

workspace=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -n 1)
if [ "$version" != "$workspace" ]; then
    echo "homepage-programs: homepage/release.toml names $version, not tagged yet, but this checkout carries $workspace: an untagged release is the one main carries" >&2
    exit 1
fi

set -- skate "$@"
bins=
for program in "$@"; do
    bins="$bins --bin $program"
done
# Word splitting is what's wanted: program names hold no spaces.
# shellcheck disable=SC2086
cargo build --quiet $bins >&2
printf '%s\n' "$root/target/debug"
