# Build and install the skate programs side by side, so the skate
# dispatcher finds the official skate-<command> programs next to itself.
#
#   make                             builds the programs (as you)
#   sudo make install                installs them into /usr/local/bin
#   make install PREFIX=~/.local     installs them into ~/.local/bin
#
# `install` only copies what `make` built, so it never runs cargo as root.
#   make uninstall [PREFIX=...]      removes exactly those programs
#   make docs                        writes the std pages `skate doc` writes
#                                    and the `skate.toml` reference
#   make book                        writes the docs as one Markdown file
#   make site                        serves the docs site at http://127.0.0.1:8901
#   make homepage                    serves the homepage at http://127.0.0.1:8900
#   make homepage-test               checks and tests the homepage with its release
#   make hooks                       runs fmt/clippy on commit, tests on push
#   make release [DRY_RUN=1]         releases the version main carries
#                                    (see tools/release.sh)
#   make bless                       rewrites every snapshot, then read the diff
#   make grammar                     checks the tree-sitter grammar and queries
#   make prism                       checks the Prism grammar
#   make prism-site                  rewrites the Prism the docs site and homepage serve
#   make retired                     refuses a cut name offered as a live one
#   make zed-dev                     builds a Zed dev extension in target/zed-extension
#   make bench [STACKS=php] [DURATION=10s] ...
#                                    runs the web benchmarks (see bench/README.md)
#   make bench-checker [FILES=300]   times skate check on a generated project
#   make bench-vm                    runs the VM benchmarks (crates/skate-program/benches)
#   make fuzz [FUZZ=decompress] [FUZZ_TIME=600]
#                                    fuzzes the compression natives, the
#                                    RESP3 codec, HTML and XML templates,
#                                    the parser, formatter, and checker,
#                                    and the readers of what a client
#                                    sends (fuzz/)

PREFIX ?= /usr/local
# Expand a leading ~ here: shells don't always expand it in PREFIX=~/...
BINDIR := $(patsubst ~%,$(HOME)%,$(PREFIX))/bin

# Every crate with a src/main.rs is a program to install.
PROGRAMS := $(patsubst crates/%/src/main.rs,%,$(wildcard crates/*/src/main.rs))

.PHONY: build install uninstall test bless lint docs book site homepage homepage-test hooks release grammar prism prism-site retired zed-dev bench bench-checker bench-vm fuzz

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

# The suite as the pre-push hook runs it. cargo-nextest runs each test
# in its own process, many at once, where `cargo test` runs one test
# binary at a time; it doesn't run doc tests, so `cargo test --doc`
# runs those after it. Install it once with
# `cargo install --locked cargo-nextest`; .config/nextest.toml names the
# oldest version it works with. Every target but the benchmarks, which
# `make bench-vm` runs and `make lint` still compiles: run as tests they
# only load their programs, about 20 seconds of it, and what they check
# is a test of its own (skate-program's `programs.rs`).
test:
	@command -v cargo-nextest >/dev/null || { \
	    echo "cargo-nextest is missing: install it with \`cargo install --locked cargo-nextest\`." >&2; \
	    exit 1; \
	}
	cargo nextest run --workspace --lib --bins --tests --examples
	cargo test --workspace --doc

# Rewrites every snapshot in one pass and clears the `.snap.new` files
# insta leaves beside them, because the harnesses stop at the first
# failing case and a plain run reveals one stage's worth at a time.
#
# This writes the snapshots; it does not check them. `git diff` is the
# review, and CLAUDE.md's rule still holds: a blessed snapshot of a bug
# looks exactly like a correct one, so read what this produced before
# committing it.
bless:
	tools/bless.sh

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

# The Prism grammar over the same corpus and the examples: nothing but
# names left untokenized, every keyword from the lexer's table a
# keyword, every string, template and comment ending where it should,
# and every html, sql and regex template in its language; then the
# hand-written expectations, the minified build against the source, and
# docs/site/prism.js and homepage/assets/prism.js against what
# prism-site writes.
#
# Needs `npm install` in editors/prism.
prism:
	cd editors/prism && npm test --silent

# Rewrites docs/site/prism.js, the Prism core and languages the docs site
# serves, from the prismjs editors/prism pins, and the homepage's copy
# of it, homepage/assets/prism.js. They're committed, so the sites
# build with no npm; `make prism` fails when one is out of date.
# The site serves the Skate grammar from editors/prism itself to the
# unreleased version's pages, and each released version's from its folder.
#
# Needs `npm install` in editors/prism.
prism-site:
	cd editors/prism && npm run --silent site

# The current version's minor, `0.4` for 0.4.0: the folder of its docs,
# docs/<minor>/, which the scripts below read.
DOCS_MINOR := $(shell sed -n 's/^version = "\([0-9]*\.[0-9]*\)\.[0-9]*"$$/\1/p' Cargo.toml | head -n 1)

# The docs in `docs/<minor>/` have an oracle -- the documentation test
# runs every block and refuses a type that doesn't exist -- and so does
# the diagnostic catalogue. The decisions log, which is the source of
# truth, has none, because it isn't committed and no test can read it.
# This is its oracle: a cut or renamed name has to say that it was cut,
# near enough to the mention to be about it. It's tools/retired.sk8
# (`retired` in the root skate.toml), run as `docs` runs its script;
# tools/retired-names.py is the Python it was ported from, kept beside it
# to compare, and gives the same report: `python3 -I tools/retired-names.py`.
retired:
	cargo build --quiet --bin skate --bin skate-run
	PATH="$(CURDIR)/target/debug:$$PATH" skate-run retired $(DOCS_MINOR)

# Writes the standard library's pages that `skate doc` writes: one for
# each file of packages/skate/ with a `//!` comment, in the current
# version's folder, docs/<minor>/std/. It's a Skate script,
# tools/docs/generate.sk8 (`pages` in the root skate.toml), run from
# here with the programs just built: `skate` first on its PATH, with
# `skate-doc` beside it. A test checks the committed pages against
# `skate doc` (crates/skate-conformance/tests/std_pages.rs), and the
# pre-commit hook runs it when a std file changes.
#
# It also writes the `skate.toml` reference, docs/<minor>/tools/skate-toml/,
# from the schema `skate explain config` prints
# (crates/skate-config/src/schema.rs): the test that checks the
# committed pages against it, crates/skate-conformance/tests/config_pages.rs,
# writes them instead with UPDATE_GENERATED set.
docs:
	cargo build --quiet --bin skate --bin skate-run --bin skate-doc
	PATH="$(CURDIR)/target/debug:$$PATH" skate-run pages $(DOCS_MINOR)
	UPDATE_GENERATED=1 cargo test --quiet -p skate-conformance --test config_pages \
	    every_generated_page_is_current

# Writes the documentation as one Markdown file, target/book/skate-<minor>.md:
# the current version's pages in contents.toml's order, each part a
# chapter, with every diagnostic code as an appendix. Links between pages
# become links inside the file. It's tools/docs/book.sk8, run as `docs`
# runs its script. pandoc makes an EPUB or a PDF of it:
#
#   pandoc -f markdown-tex_math_dollars target/book/skate-0.3.md --toc --toc-depth=2 --split-level=2 \
#       -o skate-0.3.epub
#   pandoc -f markdown-tex_math_dollars target/book/skate-0.3.md --toc --toc-depth=2 --pdf-engine=xelatex \
#       -V geometry:margin=2.5cm -V mainfont=Palatino -V monofont=Menlo \
#       -V monofontoptions=Scale=0.85 -o skate-0.3.pdf
#
# `-tex_math_dollars` keeps pandoc from reading `$Item` as TeX math.
# The PDF's fonts lack the emoji and full-width letters a few examples
# hold; an e-reader shows them, in its own fonts.
book:
	cargo build --quiet --bin skate --bin skate-run --bin skate-explain
	PATH="$(CURDIR)/target/debug:$$PATH" skate-run book $(DOCS_MINOR)

# Serves the documentation site, docs/skate.toml, under the development
# profile: every version's folder in docs/, rebuilt as a page, a
# contents.toml or the site's code in docs/site/ changes.
site:
	cargo build --quiet --bin skate --bin skate-serve
	PATH="$(CURDIR)/target/debug:$$PATH" skate serve --profile development docs/skate.toml

# The homepage, homepage/skate.toml, is pinned to the latest release,
# the one homepage/release.toml names, not to the version main carries:
# both targets build that release's programs from its tag the first
# time, into target/toolchain/v<version>/ (tools/toolchain.sh), and use
# them. Before the release is tagged (`tagged = false` there), they use
# this checkout's programs instead, built into target/debug/
# (tools/homepage-programs.sh). `homepage` serves it under the
# development profile, rebuilding as a file changes; `homepage-test`
# checks and tests it and the examples app whose code it shows
# (tools/homepage-test.sh).
homepage:
	PATH="$$(tools/homepage-programs.sh skate-serve):$$PATH" skate serve --profile development homepage/skate.toml

homepage-test:
	tools/homepage-test.sh

hooks:
	git config core.hooksPath .githooks
	@echo "Git hooks enabled: fmt and clippy on commit, tests on push."

# Dates the changelog's entry for the version main carries, tags it
# `vX.Y.0`, and moves main to the next minor version, tested. It pushes
# nothing: it prints the command. DRY_RUN=1 does it all in a temporary
# worktree and reports, leaving this checkout untouched.
release:
	tools/release.sh $(if $(DRY_RUN),--dry-run)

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

# Runs each fuzz target in fuzz/ for FUZZ_TIME seconds, one after
# another, keeping what it learns in fuzz/corpus/ and anything that
# fails in fuzz/artifacts/ (both ignored by git). A target with seeds in
# fuzz/seeds/<target> (committed, written by a script beside it:
# fuzz/seeds/<target>.py, or readers.py for the readers of what a client
# sends) starts from them too. A failure stops the run: minimise it with
# `cargo +nightly fuzz tmin`, fix it, and pin the input as a fixture in
# the crate's own tests, or as a corpus case at the stage that missed it.
#
# Needs nightly Rust and cargo-fuzz, and clang as the C compiler:
#   rustup toolchain install nightly && cargo install cargo-fuzz
#
# libzstd is C, built by `cc`: CFLAGS gives it the fuzzer's coverage and
# AddressSanitizer, or the fuzzer would be blind inside it. Apple's clang
# is older than nightly's LLVM, hence the version check turned off.
# `malloc_limit_mb` is the bomb catcher: nothing here allocates near
# 64 MiB (zstd's window is at most 8 MiB, a RESP3 reply at most 64 KiB
# in its targets), so a block that size means a limit was escaped. The
# image decoders have their own target, run from crates/skate-std (see
# its fuzz/Cargo.toml).
FUZZ ?= decompress round_trip resp_decode resp_split resp_round_trip html_render xml_render parse format check \
	json_parse multipart form toml_build url_parse host websocket_handshake
# The targets that read `.sk8` text start from every file in corpus/.
FUZZ_SK8 := parse format check
FUZZ_TIME ?= 600
FUZZ_CFLAGS := -fsanitize=fuzzer-no-link,address
ifeq ($(shell uname),Darwin)
FUZZ_CFLAGS += -mllvm -asan-guard-against-version-mismatch=0
endif

fuzz:
	@for target in $(FUZZ); do \
	    echo "fuzzing $$target for $(FUZZ_TIME)s"; \
	    seeds=""; \
	    if [ -d fuzz/seeds/$$target ]; then seeds="corpus/$$target seeds/$$target"; \
	        mkdir -p fuzz/corpus/$$target; fi; \
	    case " $(FUZZ_SK8) " in *" $$target "*) seeds="corpus/$$target"; \
	        fuzz/seed-sk8 $$target || exit 1;; esac; \
	    (cd fuzz && CFLAGS="$(FUZZ_CFLAGS)" cargo +nightly fuzz run $$target $$seeds -- \
	        -max_total_time=$(FUZZ_TIME) -timeout=30 \
	        -rss_limit_mb=2048 -malloc_limit_mb=64 \
	        -max_len=131072 -print_final_stats=1) || exit 1; \
	done
