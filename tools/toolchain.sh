#!/bin/sh
# Builds the skate programs from a release tag, once, and prints the
# folder that holds them.
#
#   tools/toolchain.sh v0.3.0    builds target/toolchain/v0.3.0/bin/
#                                the first time; prints its path
#
# For a project pinned to a release (the homepage, `make homepage`),
# which is checked, tested and served by that release's programs, not
# by main's. The tag's files are exported with `git archive` into
# target/toolchain/<tag>/src/ and built there with a target folder of
# their own, so nothing touches this checkout's target/ or its git
# worktrees; only the programs are kept, in bin/, since each embeds its
# standard library. Delete target/toolchain/<tag>/ to build it again.
#
# Cargo's output goes to standard error, the path alone to standard
# output, so `PATH="$(tools/toolchain.sh v0.3.0):$PATH"` works.
set -eu

# A hook, or a tool run from one, may have pointed git elsewhere.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

case "${1-}" in
    v[0-9]*.[0-9]*.[0-9]*) tag=$1 ;;
    *)
        echo "usage: tools/toolchain.sh vX.Y.Z" >&2
        exit 2
        ;;
esac

root=$(git rev-parse --show-toplevel)
dir="$root/target/toolchain/$tag"

if [ -x "$dir/bin/skate" ]; then
    printf '%s\n' "$dir/bin"
    exit 0
fi

if ! git -C "$root" rev-parse --quiet --verify "refs/tags/$tag" >/dev/null; then
    echo "toolchain: there's no tag $tag; \`git fetch --tags\` fetches the released ones" >&2
    exit 1
fi

echo "toolchain: building skate $tag into target/toolchain/$tag/ (once)" >&2
rm -rf "$dir/src" "$dir/bin.partial"
mkdir -p "$dir/src"
git -C "$root" archive "$tag" | tar -x -C "$dir/src"
cargo build --release --locked --bins \
    --manifest-path "$dir/src/Cargo.toml" --target-dir "$dir/build" >&2

# Every crate with a src/main.rs is a program, as the Makefile's
# PROGRAMS. bin/ appears only once it's whole.
mkdir "$dir/bin.partial"
for main in "$dir"/src/crates/*/src/main.rs; do
    program=$(basename "$(dirname "$(dirname "$main")")")
    cp "$dir/build/release/$program" "$dir/bin.partial/$program"
done
mv "$dir/bin.partial" "$dir/bin"
rm -rf "$dir/src" "$dir/build"
printf '%s\n' "$dir/bin"
