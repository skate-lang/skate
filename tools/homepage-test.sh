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
#      examples app with one snippet broken is refused, naming its file;
#   4. the refused card's code, homepage/examples/refused/, is refused
#      with exactly the codes its comments name: each file, checked as
#      a project of its own that grants nothing, gives one diagnostic
#      for each `// E<code>:` comment, of that code, in the lines from
#      the comment to the next blank line, and no other.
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

# The witness: the total's match losing its `AmountOff` arm, which a
# match over a `Coupon` can't do without. The copy passes before it's
# broken, so the refusal is the snippet's.
copy="$root/target/homepage-test/examples"
rm -rf "$copy"
mkdir -p "$(dirname "$copy")"
cp -R homepage/examples "$copy"
skate check "$copy/skate.toml" >/dev/null || fail "the examples app's copy in $copy doesn't pass before it's broken"
arm='        AmountOff => total - coupon.amount,'
grep -qxF "$arm" "$copy/src/index.sk8" ||
    fail "homepage/examples/src/index.sk8 no longer has \`$arm\`: point this witness at another snippet line"
grep -vxF "$arm" "$copy/src/index.sk8" >"$copy/src/index.sk8.new"
mv "$copy/src/index.sk8.new" "$copy/src/index.sk8"
if grep -qxF "$arm" "$copy/src/index.sk8"; then
    fail "the witness didn't break the snippet"
fi
if report=$(skate check "$copy/skate.toml" 2>&1); then
    fail "a broken snippet passed \`skate check\`: the homepage could show code that doesn't compile"
fi
case "$report" in
    *E0506*src/index.sk8*) ;;
    *) fail "the broken snippet's refusal isn't the missing arm's, E0506, in its file:
$report" ;;
esac
rm -rf "$copy"

# The refused card. Each file is checked in a project of its own whose
# skate.toml grants nothing, and each diagnostic is written as the
# line of the comment whose lines it's in and its code, for comparing
# with each comment's line and the code it names.
refused="$root/target/homepage-test/refused"
count=0
for file in homepage/examples/refused/*.sk8; do
    rm -rf "$refused"
    mkdir -p "$refused/src"
    printf "[project]\nskate = '%s'\n" "$minor" >"$refused/skate.toml"
    cp "$file" "$refused/src/index.sk8"
    # The lines from each `// E0719: …` to the next blank line, each
    # with its comment's: `<line> <comment's line>`.
    awk '
        /^[[:space:]]*\/\/ E[0-9][0-9][0-9][0-9]:/ {
            block = NR
            next
        }
        /^[[:space:]]*$/ { block = "" }
        block != "" { print NR, block }
    ' "$file" >"$refused/blocks"
    expected=$(awk '
        /^[[:space:]]*\/\/ E[0-9][0-9][0-9][0-9]:/ {
            code = $0
            sub(/^[[:space:]]*\/\/ /, "", code)
            sub(/:.*/, "", code)
            print NR, code
        }
    ' "$file" | sort)
    [ -n "$expected" ] || fail "$file has no \`// E<code>:\` comment: say which code each line is refused with"
    if json=$(skate check --format json "$refused/skate.toml"); then
        fail "$file passed \`skate check\`: each of its lines should be refused"
    fi
    # Each diagnostic's code and its primary label's file and line, from
    # the JSON diagnostics (a public interface).
    found=$(printf '%s\n' "$json" | awk '
        NR == FNR {
            block[$1] = $2
            next
        }
        /^[[:space:]]*"code": / {
            code = $2
            gsub(/[",]/, "", code)
        }
        /"primary": true/ { primary = 1 }
        /"primary": false/ { primary = 0 }
        primary && /"file": / {
            file = $2
            gsub(/[",]/, "", file)
        }
        primary && /"startLine": / {
            line = $2
            gsub(/,/, "", line)
            where = (file == "src/index.sk8" && (line in block)) ? block[line] : "outside-" file ":" line
            print where, code
            primary = 0
        }
    ' "$refused/blocks" - | sort)
    [ "$found" = "$expected" ] || fail "$file isn't refused as its comments say. Each comment's line and code:
$expected
and each diagnostic's comment line (or where it is, outside one) and code:
$found
$(skate check "$refused/skate.toml" 2>&1)"
    count=$((count + $(printf '%s\n' "$expected" | wc -l)))
done
rm -rf "$refused"
echo "homepage-test: $release checks and tests the homepage and its examples, refuses a broken snippet, and refuses the refused card's $count lines with the codes they name"
