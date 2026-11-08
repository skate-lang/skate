#!/bin/sh
# Combines each book's numbered chapter files (`01-table-of-contents.md`,
# `02-introduction.md`, ...) into one Markdown file named after the book's
# folder: `skate-bytecode-book/skate-bytecode-book.md`. The combined files
# are build output and ignored by git.
#
# Usage: docs/books/build.sh [book ...]
# With no arguments, builds every book.

set -eu

cd "$(dirname "$0")"

if [ "$#" -eq 0 ]; then
    set -- */
fi

for book in "$@"; do
    book=${book%/}
    if [ ! -d "$book" ]; then
        echo "build.sh: no book named '$book' in docs/books" >&2
        exit 1
    fi
    out="$book/$book.md"
    first=1
    for chapter in "$book"/[0-9][0-9]-*.md; do
        [ -e "$chapter" ] || continue
        if [ "$first" -eq 0 ]; then
            printf '\n'
        fi
        first=0
        cat "$chapter"
    done > "$out"
    echo "wrote docs/books/$out"
done
