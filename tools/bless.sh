#!/bin/sh
# Rewrites every insta snapshot, running only the test targets that use
# insta: the rest of the suite has nothing to rewrite, and the generated
# sweeps alone cost minutes. The targets are found from the source each
# time, so a new snapshot test is picked up without editing this file.
set -e
cd "$(dirname "$0")/.."

uses_insta='insta::|assert_snapshot|assert_debug_snapshot|assert_yaml_snapshot'
# Cargo applies `--lib` and each `--test` to every package named, so
# the packages and the targets are listed once each; a package without
# a named target just has nothing to run for it.
packages=""
targets=""
for file in $(grep -rlE "$uses_insta" crates/*/tests/*.rs); do
    packages="$packages $(basename "$(dirname "$(dirname "$file")")")"
    targets="$targets --test $(basename "$file" .rs)"
done
lib=""
for crate in $(grep -rlE "$uses_insta" crates/*/src | cut -d/ -f2); do
    packages="$packages $crate"
    lib="--lib"
done
args="$(printf -- '-p %s\n' $packages | sort -u | tr '\n' ' ') $lib $(printf '%s\n' $targets | paste -d' ' - - | sort -u | tr '\n' ' ')"

# shellcheck disable=SC2086 # the arguments are meant to split
INSTA_UPDATE=always cargo test $args
find corpus crates -name '*.snap.new' -delete
