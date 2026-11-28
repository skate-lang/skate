#!/bin/sh
# Releases the version main carries, then starts the next one.
#
#   tools/release.sh             releases X.Y.0 from main, here
#   tools/release.sh --dry-run   does the same in a temporary worktree
#                                of HEAD and reports, leaving this one,
#                                its branches and its tags untouched
#
# main always carries the next, unreleased version: the workspace's
# `X.Y.0`, with a `## X.Y (unreleased)` entry at the top of
# CHANGELOG.md. A release
#
#   1. dates that entry, writes the same day into the version's docs as
#      `released = 'YYYY-MM-DD'` in docs/X.Y/contents.toml, freezes the
#      Prism grammar its pages load by copying editors/prism/prism-skate.js
#      to docs/X.Y/prism-skate.js, and commits them ("Release Skate
#      X.Y.0"),
#   2. tags that commit `vX.Y.0` (annotated),
#   3. moves main to `X.(Y+1).0`: copies docs/X.Y/ to docs/X.(Y+1)/,
#      without the `released` line or the frozen grammar (its pages load
#      the live one) and with its own version where the pages name one,
#      leaving docs/X.Y/ as released; then
#      the workspace version and Cargo.lock, the editor packages that
#      carry it (`versioned_packages`, and the Zed extension), every `skate = 'X.Y'`,
#      `Skate X.Y.0` and `docs/X.Y/` in the tracked files outside the
#      released docs folders and the homepage (the examples, the corpus,
#      the new docs: what names the running version), and a new
#      `## X.(Y+1) (unreleased)` entry; moves the homepage, which is
#      pinned to the latest release, to X.Y.0 instead; then refuses
#      any tracked file outside those that still names X.Y as the
#      running version (`check_leftovers`), runs the tests and commits
#      ("Start Skate X.(Y+1)"). Little names the running version: corpus
#      cases have no `skate.toml` unless they're about its settings,
#      code names doc pages by id, tests ask skate-config, and the
#      diagnostic pages fill it in when shown.
#
# It doesn't push: it prints the command that does.
#
# It refuses unless main is checked out, clean (untracked files aside)
# and level with origin/main, the changelog's top entry is this
# version's and says something, the version's docs folder has its
# `skate` line and no `released` one or grammar, editors/prism has the
# grammar to copy, the next version's docs folder
# doesn't exist yet, and the tag doesn't exist yet. A dry
# run reports each refusal and carries on, so it can be tried from any
# branch.
#
# Patch releases (X.Y.Z from a release branch) aren't built yet: this
# refuses a workspace version whose patch isn't 0.
set -eu

# A hook, or a tool run from one, may have pointed git elsewhere.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

placeholder='Nothing yet.'

# The npm packages whose version is the Skate they describe, published
# from the release's tag: the Prism grammar and the VS Code extension.
versioned_packages='editors/prism editors/vscode'

dry_run=false
case "${1-}" in
    '') ;;
    --dry-run) dry_run=true ;;
    *)
        echo "usage: tools/release.sh [--dry-run]" >&2
        exit 2
        ;;
esac

root=$(git rev-parse --show-toplevel)
cd "$root"

say() { printf '%s\n' "$*"; }
refusals=0
refuse() {
    if $dry_run; then
        say "would refuse: $*"
        refusals=$((refusals + 1))
    else
        printf 'release: %s\n' "$*" >&2
        exit 1
    fi
}

# The workspace version, `X.Y.Z`, from [workspace.package].
workspace_version() {
    awk '
        /^\[/ { section = $0 }
        section == "[workspace.package]" && /^version = "/ {
            gsub(/^version = "|"$/, ""); print; exit
        }
    ' Cargo.toml
}

# The first `## ` heading of the changelog, and the lines under it up to
# the next one.
top_heading() { grep -m1 '^## ' CHANGELOG.md || true; }
top_body() {
    awk '/^## / { n++; next } n == 1' CHANGELOG.md
}

version=$(workspace_version)
case "$version" in
    *.*.*) ;;
    *)
        printf 'release: the workspace version `%s` is not MAJOR.MINOR.PATCH\n' "$version" >&2
        exit 1
        ;;
esac
major=${version%%.*}
rest=${version#*.}
minor=${rest%%.*}
patch=${rest#*.}
current="$major.$minor"
next="$major.$((minor + 1))"
tag="v$version"

say "Releasing Skate $version (tag $tag), then starting Skate $next.0."

# ---- the checks, against this checkout ----

[ "$patch" = 0 ] ||
    refuse "the workspace version is $version: this script releases X.Y.0 from main, and patch releases aren't supported yet"

branch=$(git symbolic-ref --quiet --short HEAD || echo "a detached HEAD")
[ "$branch" = main ] ||
    refuse "on $branch: release from main"

[ -z "$(git status --porcelain --untracked-files=no)" ] ||
    refuse "the working tree has uncommitted changes: commit or set them aside first"

if git fetch --quiet --tags origin; then
    if git rev-parse --quiet --verify refs/remotes/origin/main >/dev/null; then
        set -- $(git rev-list --left-right --count HEAD...origin/main)
        [ "$1" = 0 ] ||
            refuse "$1 commit(s) here aren't on origin/main: push them (the pre-push hook tests them) and run this again"
        [ "$2" = 0 ] ||
            refuse "origin/main has $2 commit(s) this doesn't: pull them first"
    else
        refuse "there's no origin/main to compare with"
    fi
else
    refuse "couldn't fetch from origin to check this is up to date"
fi

heading=$(top_heading)
[ "$heading" = "## $current (unreleased)" ] ||
    refuse "CHANGELOG.md's top entry is \`${heading:-nothing}\`, not \`## $current (unreleased)\`"

if ! top_body | grep -v '^[[:space:]]*$' | grep -qvxF "$placeholder"; then
    refuse "CHANGELOG.md's entry for $current says nothing yet: write what $current changed first"
fi

! git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null ||
    refuse "the tag $tag already exists"

# The version's docs, which the release marks as released and the move
# copies forward.
contents="docs/$current/contents.toml"
skate_line="^skate = [\"']$major\\.$minor[\"']\$"
if [ ! -f "$contents" ]; then
    refuse "there's no $contents, the manifest of $current's documentation, to mark as released"
else
    grep -qE "$skate_line" "$contents" ||
        refuse "$contents has no \`skate = \"$current\"\` line, which the \`released\` line goes below"
    ! grep -q '^released = ' "$contents" ||
        refuse "$contents already has a \`released\` line, but $current isn't released: take it out"
fi
# The grammar the version's pages load once it's released, frozen into
# its folder.
grammar=editors/prism/prism-skate.js
frozen="docs/$current/prism-skate.js"
[ -f "$grammar" ] ||
    refuse "there's no $grammar, the Prism grammar to freeze into docs/$current/ for its pages"
[ ! -e "$frozen" ] ||
    refuse "$frozen already exists, but $current isn't released, so its pages load the live grammar: take it out, and the release copies $grammar there"
[ ! -e "docs/$next" ] ||
    refuse "docs/$next/ already exists: the move to $next.0 makes it, as a copy of docs/$current/, so take it out"

# ---- the steps, run where `work` says ----

# Dates the top entry and commits it.
release_commit() {
    today=$(date +%Y-%m-%d)
    CURRENT="$current" TODAY="$today" perl -pi -e '
        if (!$seen && /^## /) {
            s/^## \Q$ENV{CURRENT}\E \(unreleased\)$/## $ENV{CURRENT} ($ENV{TODAY})/;
            $seen = 1;
        }
    ' CHANGELOG.md
    # The same day, below the `skate` line, for the site and the book:
    # quoted, since `@skate.toml` reads no TOML dates.
    CURRENT="$current" TODAY="$today" perl -pi -e '
        $_ .= "released = \x27$ENV{TODAY}\x27\n" if /^skate = (["\x27])\Q$ENV{CURRENT}\E\1$/;
    ' "$contents"
    # The grammar as it is today, which the released pages keep loading
    # whatever editors/prism becomes.
    cp "$grammar" "$frozen"
    git add CHANGELOG.md "$contents" "$frozen"
    git commit --quiet $verify -m "Release Skate $version"
    # The commit the tag goes on holds the copy, byte for byte.
    if ! git show HEAD:"$frozen" | cmp -s - "$grammar"; then
        printf 'release: the release commit has no copy of %s at %s\n' "$grammar" "$frozen" >&2
        exit 1
    fi
    say "committed: Release Skate $version (CHANGELOG.md and $contents dated $today, $grammar frozen as $frozen)"
}

# Moves the tree to the next minor version, leaving it uncommitted.
bump() {
    # The released docs stay as they were released; the next version's
    # start as a copy of them, its own from here on. Only the files git
    # tracks, as committed, without the `released` line or the frozen
    # grammar: the next version's pages load the live one. (The site
    # refuses a released folder with no grammar and an unreleased one
    # with a grammar, and so does `released_versions_freeze_their_grammar`
    # in skate-conformance, which the tests below run.)
    mkdir "docs/$next"
    git archive HEAD:"docs/$current" | tar -x -C "docs/$next"
    perl -ni -e 'print unless /^released = /' "docs/$next/contents.toml"
    rm "docs/$next/prism-skate.js"
    # The ways only the docs name their version, besides the whole
    # tree's below: `skate X.Y.0` as `skate --version` prints it,
    # `"skate": "X.Y"` in a lock, `version X.Y` in the introduction, and
    # `skate-X.Y.0.vsix`, the VS Code extension, which carries Skate's.
    # The docs check (`the_docs_name_only_their_own_version`, in
    # skate-conformance) refuses a page naming another version in any
    # of these forms or the tree's, so a new one can't slip past this.
    find "docs/$next" -type f -print0 |
        CURRENT="$current" NEXT="$next" xargs -0 perl -pi -e '
            s/(?<![\w.\@-])skate \Q$ENV{CURRENT}\E\.0(?!\.?[0-9])/skate $ENV{NEXT}.0/g;
            s/"skate": "\Q$ENV{CURRENT}\E"/"skate": "$ENV{NEXT}"/g;
            s/(?<![\w.\@-])skate-\Q$ENV{CURRENT}\E\.0\.vsix/skate-$ENV{NEXT}.0.vsix/g;
            s/(?<![\w.\@-])version \Q$ENV{CURRENT}\E(?!\.?[0-9])/version $ENV{NEXT}/g;
        '
    git add "docs/$next"
    say "copied docs/$current/ to docs/$next/"

    NEXT="$next.0" perl -pi -e '
        $section = $1 if /^\[(.*)\]/;
        s/^version = "[^"]*"$/version = "$ENV{NEXT}"/ if $section eq "workspace.package";
    ' Cargo.toml
    # Moves only the workspace's own packages in the lock, offline.
    cargo update --quiet --offline --workspace

    # The editor packages published as the Skate they describe carry its
    # version: the manifest's own `version`, and in the lock the root's
    # and its `""` package's, each the first at its indentation.
    # (`editor_versions.rs`, in skate-conformance, checks them.)
    for package in $versioned_packages; do
        NEXT="$next.0" perl -pi -e '
            s/^(  "version": )"[^"]*"/$1"$ENV{NEXT}"/ if /^  "version": / && !$seen++;
        ' "$package/package.json"
        if [ -f "$package/package-lock.json" ]; then
            NEXT="$next.0" perl -pi -e '
                s/^(  "version": )"[^"]*"/$1"$ENV{NEXT}"/ if /^  "version": / && !$top++;
                $root = 1 if /^    "": \{$/;
                $root = 0 if $root && s/^(      "version": )"[^"]*"/$1"$ENV{NEXT}"/;
            ' "$package/package-lock.json"
        fi
        say "moved $package to $next.0"
    done
    # The Zed extension, a Rust crate: its manifest, its crate and the
    # crate's entry in its own lock.
    for manifest in editors/zed/extension.toml editors/zed/Cargo.toml; do
        NEXT="$next.0" perl -pi -e 's/^version = "[^"]*"/version = "$ENV{NEXT}"/ if /^version = / && !$seen++' \
            "$manifest"
    done
    NEXT="$next.0" perl -pi -e '
        $zed = /^name = "zed-skate"$/ if /^name = /;
        s/^version = "[^"]*"/version = "$ENV{NEXT}"/ if $zed && /^version = /;
    ' editors/zed/Cargo.lock
    say "moved editors/zed to $next.0"

    # `skate = 'X.Y'` names the running version in a skate.toml,
    # `Skate X.Y.0` in prose, and `docs/X.Y/` the running version's
    # docs. CHANGELOG.md keeps its history, all but the example in its
    # introduction, and each released version's docs folder keeps its
    # own.
    # (A superset: perl makes the exact replacements.)
    # The homepage is left out: it's pinned to the latest release, below.
    pattern="skate = ['\"]$major\\.$minor['\"]|Skate $major\\.$minor\\.0|docs/$major\\.$minor/"
    set -- . ':!CHANGELOG.md' ':!homepage/'
    for folder in docs/[0-9]*.[0-9]*; do
        [ "$folder" = "docs/$next" ] || set -- "$@" ":!$folder/"
    done
    git grep -lzIE "$pattern" -- "$@" |
        CURRENT="$current" NEXT="$next" xargs -0 perl -pi -e '
            s/skate = ([\x27"])\Q$ENV{CURRENT}\E\1/skate = $1$ENV{NEXT}$1/g;
            s/Skate \Q$ENV{CURRENT}\E\.0(?![0-9])/Skate $ENV{NEXT}.0/g;
            s{docs/\Q$ENV{CURRENT}\E/}{docs/$ENV{NEXT}/}g;
        '
    CURRENT="$current" NEXT="$next" PLACEHOLDER="$placeholder" perl -pi -e '
        if (!$seen && /^## /) {
            print "## $ENV{NEXT} (unreleased)\n\n$ENV{PLACEHOLDER}\n\n";
            $seen = 1;
        }
        s/skate = ([\x27"])\Q$ENV{CURRENT}\E\1/skate = $1$ENV{NEXT}$1/g if !$seen;
    ' CHANGELOG.md

    # The homepage, pinned to the latest release, moves to the one just
    # made rather than the next: its `release.toml` (which names the tag
    # `make homepage` builds, and the version and install command it
    # shows), the `skate` line of it and of its examples app, and its
    # copy of the grammar frozen above. (`the_homepage_serves_its_release_s_files`,
    # in skate-conformance, checks they agree.) Whether its code still
    # compiles under the new release is `make homepage-test`'s, which
    # needs the tag. A homepage moved ahead of the release says it
    # isn't tagged yet, `tagged = false`, which goes: it now is.
    untagged=
    if grep -q '^tagged = ' homepage/release.toml; then
        untagged=", taking out its \`tagged = false\`"
    fi
    VERSION="$version" perl -ni -e '
        s/^version = \x27[^\x27]*\x27$/version = \x27$ENV{VERSION}\x27/;
        print unless /^tagged = /;
    ' homepage/release.toml
    CURRENT="$current" perl -pi -e 's/^skate = ([\x27"])[0-9]+\.[0-9]+\1$/skate = $1$ENV{CURRENT}$1/' \
        homepage/skate.toml homepage/examples/skate.toml
    cp "$frozen" homepage/assets/prism-skate.js
    say "moved homepage/ to $version$untagged"
}

# Refuses a tracked file that still names the version just released as
# the running one, after the replacements above: a sed that half-applied
# (a line it rewrote one way and not another), or a new form of naming
# the version none of them knows. The places that keep it on purpose
# are the released docs folders, CHANGELOG.md's history and the
# homepage, pinned to the release just made. Corpus cases carry no
# `skate.toml` unless they're about its settings, code names a doc page
# by its id rather than `docs/X.Y/` (`doc_paths.rs`, in
# skate-conformance), and tests take the version from
# `skate_config::read_current_minor()`, so this finds little to refuse.
check_leftovers() {
    left="skate = ['\"]$major\\.$minor['\"]|docs/$major\\.$minor/|Skate $major\\.$minor\\."
    set -- . ':!CHANGELOG.md' ':!homepage/'
    for folder in docs/[0-9]*.[0-9]*; do
        [ "$folder" = "docs/$next" ] || set -- "$@" ":!$folder/"
    done
    if found=$(git grep -nIE "$left" -- "$@"); then
        printf '%s\n' "$found" >&2
        printf 'release: the lines above still name Skate %s after the move to %s.0. Name the version from one place instead (`skate_config::read_current_minor()` in Rust, a page id for a doc page, no `skate.toml` for a corpus case that needs no settings), or teach `bump` the form it missed.\n' \
            "$current" "$next" >&2
        return 1
    fi
    say "checked: nothing outside the released docs, CHANGELOG.md and the homepage names $current any more"
}

# The suite as the pre-push hook runs it, before anything is committed.
test_bump() {
    say "running the tests at $next.0 (log: $log)"
    # Every failure, not only the first test binary's.
    if { cargo nextest run --workspace --lib --bins --tests --examples --no-fail-fast &&
        cargo test --workspace --doc; } >"$log" 2>&1; then
        say "tests passed at $next.0"
    else
        grep -E '^ +(FAIL|TIMEOUT|SIG[A-Z]+|ABORT|LEAK-FAIL) |^ *thread .* panicked at |^test result: FAILED|^error' "$log" |
            awk '!seen[$0]++' | head -40 >&2 || true
        say "tests failed at $next.0: see $log" >&2
        return 1
    fi
}

start_commit() {
    git add --update
    git commit --quiet $verify -m "Start Skate $next"
    say "committed: Start Skate $next"
}

mkdir -p "$root/target"
log="$root/target/release-test.log"

if ! $dry_run; then
    verify=
    release_commit
    git tag -a "$tag" -m "Skate $version"
    say "tagged: $tag"
    bump
    if ! check_leftovers; then
        cat >&2 <<EOF

$tag is tagged, and the move to $next.0 is in the working tree,
uncommitted. Move what the lines above name, run the tests and commit
it as "Start Skate $next", or undo the release with:
    git tag -d $tag && git reset --hard HEAD~1
EOF
        exit 1
    fi
    if ! test_bump; then
        cat >&2 <<EOF

$tag is tagged, and the move to $next.0 is in the working tree,
uncommitted. Fix what failed and commit it as "Start Skate $next", or
undo the release with:
    git tag -d $tag && git reset --hard HEAD~1
EOF
        exit 1
    fi
    start_commit
    say ""
    say "Done. Nothing is pushed yet. The homepage now names $version:"
    say "\`make homepage-test\` builds $tag's programs and checks it with them,"
    say "so run it, and fix what it reports, before pushing:"
    say "    git push origin main $tag"
    exit 0
fi

# ---- the dry run: the same steps in a temporary worktree of HEAD ----

scratch=$(mktemp -d "${TMPDIR:-/tmp}/skate-release.XXXXXX")
work="$scratch/skate"
cleanup() {
    git -C "$root" worktree remove --force "$work" 2>/dev/null || true
    rm -rf "$scratch"
}
trap cleanup EXIT INT TERM

say ""
say "Dry run in a temporary worktree of HEAD ($(git rev-parse --short HEAD)); uncommitted changes aren't in it."
git worktree add --quiet --detach "$work" HEAD
cd "$work"
# Its own build directory, cloned from the main checkout's where the
# filesystem allows, so only the workspace's crates rebuild.
[ -e target ] || .githooks/seed-target
# The commits stay in the temporary worktree, detached, and the hooks'
# fmt and clippy aren't what's being tried: the tests are.
verify=--no-verify
release_commit
say "would tag: $tag (\"Skate $version\")"
bump
check_leftovers || refuse "some files still name $current after the move (above)"
changed=$(git status --porcelain --untracked-files=no | wc -l | tr -d ' ')
say "the move to $next.0 changes $changed tracked file(s):"
git diff HEAD --stat | tail -n 1
git diff HEAD --name-only | sed -E 's,^([^/]+/[^/]+)/.*,\1/,' | sort | uniq -c | sort -rn
tested=true
test_bump || tested=false
if $tested; then
    start_commit
fi
say ""
if [ "$refusals" -gt 0 ] || ! $tested; then
    why="$refusals refusal(s) above"
    $tested || why="$why, and the tests failed"
    say "Dry run done: a real release would stop here ($why)."
    exit 1
fi
say "Dry run done: a real release would succeed, and print"
say "    git push origin main $tag"
