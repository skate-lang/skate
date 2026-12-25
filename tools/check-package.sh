#!/bin/sh
# Installs a Skate package, a .deb with apt or an .rpm with dnf, and
# serves an app with it, on a system that has never had Skate: a fresh
# container, as root. It installs packages, so don't run it on a machine
# you keep.
#
#   tools/check-package.sh dist/skate-lang_0.4.0_arm64.deb
#   tools/check-package.sh dist/skate-lang-0.4.0-1.aarch64.rpm
set -eu

if [ $# -ne 1 ]; then
    echo "usage: tools/check-package.sh PACKAGE.deb|PACKAGE.rpm" >&2
    exit 2
fi
# apt and dnf take a path only when it has a `/` in it.
package=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")

case "$package" in
    *.deb)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        apt-get install --yes "$package"
        # For this check, after the package, so the package is shown to
        # install without it.
        apt-get install --yes --no-install-recommends curl
        installed=$(dpkg-query --listfiles skate-lang)
        remove() { apt-get remove --yes skate-lang; }
        ;;
    *.rpm)
        dnf install --assumeyes --setopt=install_weak_deps=False "$package"
        # The image's curl-minimal is enough.
        command -v curl >/dev/null || dnf install --assumeyes curl
        installed=$(rpm --query --list skate-lang)
        remove() { dnf remove --assumeyes skate-lang; }
        ;;
    *)
        echo "check-package: $1 is neither a .deb nor an .rpm" >&2
        exit 2
        ;;
esac

# A program whose libraries are missing can't say its version.
for program in $(printf '%s\n' "$installed" | sed -n 's|^/usr/bin/||p'); do
    "$program" --version
done

work=$(mktemp -d)
server=
stop() {
    if [ -n "$server" ]; then
        kill "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    rm -rf "$work"
}
trap stop EXIT

cd "$work"
skate init app
# Production answers only the names a project lists.
printf "\n[http]\nhosts = ['127.0.0.1']\n" >>app/skate.toml
skate check ./app
(cd app && skate test)

# Served as the sites are: from the .sk8r alone, with no other file of the project.
skate build ./app -o "$work/app.sk8r"
rm -r app
skate-serve "$work/app.sk8r" 2>"$work/log" &
server=$!
tries=0
until curl --fail --silent --output page.html http://127.0.0.1:8080/; do
    tries=$((tries + 1))
    if [ "$tries" -gt 150 ] || ! kill -0 "$server" 2>/dev/null; then
        echo "check-package: the server didn't answer; its log:" >&2
        cat "$work/log" >&2
        exit 1
    fi
    sleep 0.2
done
grep -qi '<!doctype html>' page.html
kill "$server"
wait "$server"
server=

remove
if [ -e /usr/bin/skate ]; then
    echo "check-package: skate is still there after the package was removed" >&2
    exit 1
fi
echo "check-package: installed, served a page, and removed"
