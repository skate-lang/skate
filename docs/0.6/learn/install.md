# Install

On Linux, install a package from the release's page on GitHub. Each release has a `.deb` for Debian 13 and Ubuntu 26.04, and an `.rpm` for RHEL 10 and its rebuilds, such as AlmaLinux 10 and Rocky Linux 10. Both are for x86_64 and arm64. On other systems, such as macOS, build Skate from source, as the rest of this page shows. Homebrew, and packages for other package managers, are **(later)**.

## Install a package {#packages}

Download the package for your system and its `SHA256SUMS` from the [release page](https://github.com/skate-lang/skate/releases). The release notes give the commands to run. These check the package against `SHA256SUMS`, then install it with `apt` or `dnf`. The package puts `skate` and the programs it runs in `/usr/bin`. Then go on to [Check it worked](#check).

## What you need {#requirements}

To build Skate from source, you need:

- **Rust 1.89 or newer**, with `cargo`. [rustup](https://rustup.rs) installs it, and `rustc --version` shows the version you have.
- **`make`** and **`git`**.
- **macOS or Linux.** Skate hasn't been tried on other systems yet. `skate serve` can run a server in the background only on a Unix system.

## Get the source {#source}

Clone the Skate repository and go into it. Its `main` branch is the version this documentation describes, which isn't released yet:

```sh
git clone https://github.com/skate-lang/skate.git
cd skate
```

## Build and install {#build}

In the repository's root folder, run:

```sh
make                 # builds the programs, as you
sudo make install    # copies them into /usr/local/bin
```

`make` builds in release mode with `cargo`, which takes a few minutes the first time. `make install` only copies what `make` built, so `cargo` never runs as root. If you haven't run `make` first, `make install` stops.

To install in a folder where you can write without `sudo`, give a `PREFIX`. The programs go into its `bin` folder:

```sh
make install PREFIX=~/.local    # into ~/.local/bin
```

That folder must be on your `PATH`.

Skate is a set of programs: `skate`, and beside it one `skate-<command>` for each command (`skate-init`, `skate-serve`, `skate-check`, and the rest). For `skate init`, `skate` runs `skate-init`. It looks in its own folder first, and then on `PATH`. The programs must stay together in one folder, so don't copy `skate` on its own. (A symbolic link to `skate` works, because `skate` follows it back to its folder.)

## Check it worked {#check}

```sh
skate --version
```

This prints `skate 0.6.0`, and `skate help` lists the commands it found. Then start a web app and run it:

```sh
skate init hello
cd hello
skate serve --profile development    # http://127.0.0.1:8080
```

[`skate init`](../tools/init.md) writes a small app that passes `skate check` and its own tests, and serves a page. [*Your first app*](first-app/hello.md) starts from nothing instead, and builds an app in steps. [*The skate commands*](commands.md) lists the other commands.

## Update {#update}

In your clone, fetch the new source. Then build and install again, with the same `PREFIX` as before:

```sh
git pull
make && sudo make install           # or: make install PREFIX=~/.local
```

The new programs replace the old ones.

## Uninstall {#uninstall}

In your clone, run this with the `PREFIX` you installed with:

```sh
sudo make uninstall                 # from /usr/local/bin
make uninstall PREFIX=~/.local      # from ~/.local/bin
```

`make uninstall` removes exactly the programs this clone builds, and leaves the folder.

## Editor support {#editors}

Skate has extensions for Zed and VS Code, built from the same repository. [Editor support](../tools/editors.md) says how to install them. They run the `skate` you installed here.
