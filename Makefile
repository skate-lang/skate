# Build and install the skate programs side by side, so the skate
# dispatcher finds the official skate-<command> programs next to itself.
#
#   make                             builds the programs (as you)
#   sudo make install                installs them into /usr/local/bin
#   make install PREFIX=~/.local     installs them into ~/.local/bin
#
# `install` only copies what `make` built, so it never runs cargo as root.
#   make uninstall [PREFIX=...]      removes exactly those programs
#   make hooks                       runs fmt/clippy on commit, tests on push
#   make bless                       rewrites every snapshot, then read the diff
#   make grammar                     checks the tree-sitter grammar and queries
#   make retired                     refuses a cut name offered as a live one
#   make zed-dev                     builds a Zed dev extension in target/zed-extension
#   make bench [STACKS=php] [DURATION=10s] ...
#                                    runs the web benchmarks (see bench/README.md)
#   make bench-checker [FILES=300]   times skate check on a generated project
#   make bench-vm                    runs the VM benchmarks (crates/skate-program/benches)

PREFIX ?= /usr/local
# Expand a leading ~ here: shells don't always expand it in PREFIX=~/...
BINDIR := $(patsubst ~%,$(HOME)%,$(PREFIX))/bin

# Every crate with a src/main.rs is a program to install.
PROGRAMS := $(patsubst crates/%/src/main.rs,%,$(wildcard crates/*/src/main.rs))

.PHONY: build install uninstall test bless lint hooks grammar retired zed-dev bench bench-checker bench-vm

build:
	cargo build --release

install:
	@for program in $(PROGRAMS); do \
	    if [ ! -x "target/release/$$program" ]; then \
	        echo "target/release/$$program is missing: run \`make\` first." >&2; \
	        exit 1; \
	    fi; \
	done
	install -d "$(BINDIR)"
	install -m 755 $(addprefix target/release/,$(PROGRAMS)) "$(BINDIR)"

uninstall:
	rm -f $(addprefix "$(BINDIR)"/,$(PROGRAMS))

# The suite as the hooks run it: `--all-targets` leaves out doc tests,
# which no crate has and which cost more than every test put together.
test:
	cargo test --workspace --all-targets

# Rewrites every snapshot in one pass and clears the `.snap.new` files
# insta leaves beside them, because the harnesses stop at the first
# failing case and a plain run reveals one stage's worth at a time.
#
# This writes the snapshots; it does not check them. `git diff` is the
# review, and CLAUDE.md's rule still holds: a blessed snapshot of a bug
# looks exactly like a correct one, so read what this produced before
# committing it.
bless:
	INSTA_UPDATE=always cargo test --workspace --all-targets
	find corpus crates -name '*.snap.new' -delete

# Clippy in its own target directory, so it doesn't fight `cargo test`
# over the same fingerprints.
lint:
	CARGO_TARGET_DIR=target/clippy cargo clippy --workspace --all-targets -- -D warnings

# The tree-sitter grammar as a second witness over the same feature
# corpus the compiler's own stages read: every case parses with no ERROR
# or MISSING node, every leaf is highlighted, and every query still
# matches the grammar. It regenerates the parser first, so a change to
# grammar.js shows up as a change to src/ that wants committing.
#
# Needs `npm install` in editors/tree-sitter-skate.
grammar:
	cd editors/tree-sitter-skate && npm run --silent check-corpus

# `docs/language.md` has an oracle -- the documentation conformance test
# runs every block and refuses a type that doesn't exist -- and so does
# the diagnostic catalogue. The decisions log, which is the source of
# truth, has none, because it isn't committed and no test can read it.
# This is its oracle: a cut or renamed name has to say that it was cut,
# near enough to the mention to be about it. See tools/retired-names.py.
retired:
	python3 -I tools/retired-names.py

hooks:
	git config core.hooksPath .githooks
	@echo "Git hooks enabled: fmt and clippy on commit, tests on push."

# The grammar is fetched from this checkout at its current commit, so
# commit grammar changes before running this.
zed-dev:
	editors/zed/assemble.sh target/zed-extension "file://$(CURDIR)" "$$(git rev-parse HEAD)"
	@echo "In Zed, run \`zed: install dev extension\` and pick target/zed-extension."

# The runner reads STACKS, SCENARIOS, DURATION, REQUESTS, CONCURRENCY,
# WARMUP and WORKERS from the environment, and make exports variables set
# on its command line, so `make bench STACKS=php` works.
bench:
	python3 bench/run.py

# Reads FILES and RUNS from the environment (see bench/checker.py).
bench-checker:
	python3 bench/checker.py

bench-vm:
	cargo bench -p skate-program --bench vm
