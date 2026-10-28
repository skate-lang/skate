# Build and install the skate programs side by side, so the skate
# dispatcher finds the official skate-<command> programs next to itself.
#
#   make install                     installs into /usr/local/bin
#   make install PREFIX=~/.local     installs into ~/.local/bin
#   make uninstall [PREFIX=...]      removes exactly those programs
#   make hooks                       runs fmt/clippy on commit, tests on push

PREFIX ?= /usr/local
# Expand a leading ~ here: shells don't always expand it in PREFIX=~/...
BINDIR := $(patsubst ~%,$(HOME)%,$(PREFIX))/bin

# Every crate with a src/main.rs is a program to install.
PROGRAMS := $(patsubst crates/%/src/main.rs,%,$(wildcard crates/*/src/main.rs))

.PHONY: build install uninstall hooks

build:
	cargo build --release

install: build
	install -d "$(BINDIR)"
	install -m 755 $(addprefix target/release/,$(PROGRAMS)) "$(BINDIR)"

uninstall:
	rm -f $(addprefix "$(BINDIR)"/,$(PROGRAMS))

hooks:
	git config core.hooksPath .githooks
	@echo "Git hooks enabled: fmt and clippy on commit, tests on push."
