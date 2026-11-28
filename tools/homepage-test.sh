#!/bin/sh
# Checks and tests the homepage with the release it's pinned to
# (`make homepage-test`):
#
#   1. its copies of the release's files are the release's: the Prism
#      grammar frozen into docs/<minor>/, Prism itself and the mark,
#      which the project can't embed from outside its folder;
#   2. `skate check` and `skate test` pass on the homepage and on the
#      examples app whose code it shows, with the release's programs
#      (tools/homepage-programs.sh);
#   3. a snippet that stops compiling fails the check: a copy of the
#      examples app with one snippet broken is refused, naming its file.
#
# Before the release is tagged (`tagged = false` in
# homepage/release.toml), the programs are this checkout's, and the
# grammar is the live one, editors/prism/prism-skate.js, which
# docs/<minor>/ has no copy of until the release.
#
# The repository's own tests check (1) too
# (crates/skate-conformance/tests/contents.rs), since they run on every
# push and this needs the release built.
set -eu

# A hook, or a tool run from one, may have pointed git elsewhere.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

root=$(git rev-parse --show-toplevel)
cd "$root"

version=$(sed -n "s/^version = '\([0-9.]*\)'$/\1/p" homepage/release.toml)
minor=${version%.*}
bin=$(tools/homepage-programs.sh skate-check skate-test)
PATH="$bin:$PATH"
export PATH

fail() {
    printf 'homepage-test: %s\n' "$*" >&2
    exit 1
}

same() {
    cmp -s "$1" "$2" || fail "$1 differs from $2: copy it with \`cp $2 $1\`"
}
if grep -qx 'tagged = false' homepage/release.toml; then
    grammar=editors/prism/prism-skate.js
    release="Skate $version, not tagged yet (this checkout's programs),"
else
    grammar="docs/$minor/prism-skate.js"
    release="Skate $version"
fi
same homepage/assets/prism-skate.js "$grammar"
same homepage/assets/prism.js docs/site/prism.js
same homepage/assets/favicon.svg docs/site/favicon.svg

skate check homepage/skate.toml
skate test homepage/skate.toml
skate check homepage/examples/skate.toml
skate test homepage/examples/skate.toml

# The witness: the page snippet's handler returning the name, a string,
# where an `Html` page belongs. The copy passes before it's broken, so
# the refusal is the snippet's.
copy="$root/target/homepage-test/examples"
rm -rf "$copy"
mkdir -p "$(dirname "$copy")"
cp -R homepage/examples "$copy"
skate check "$copy/skate.toml" >/dev/null || fail "the examples app's copy in $copy doesn't pass before it's broken"
good='return ok(response.setHtml(page));'
bad='return ok(response.setHtml(name));'
grep -qF "$good" "$copy/src/index.sk8" ||
    fail "homepage/examples/src/index.sk8 no longer has \`$good\`: point this witness at another snippet line"
sed "s/setHtml(page)/setHtml(name)/" "$copy/src/index.sk8" >"$copy/src/index.sk8.new"
mv "$copy/src/index.sk8.new" "$copy/src/index.sk8"
grep -qF "$bad" "$copy/src/index.sk8" || fail "the witness didn't break the snippet"
if report=$(skate check "$copy/skate.toml" 2>&1); then
    fail "a broken snippet passed \`skate check\`: the homepage could show code that doesn't compile"
fi
case "$report" in
    *src/index.sk8*) ;;
    *) fail "the broken snippet's refusal doesn't name its file:
$report" ;;
esac
rm -rf "$copy"
echo "homepage-test: $release checks and tests the homepage and its examples, and refuses a broken snippet"
