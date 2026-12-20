#!/bin/sh
# Installs a Skate package and serves an app with it, on a system that
# has never had Skate: a fresh container, as root. It installs packages,
# so don't run it on a machine you keep.
#
#   tools/check-deb.sh dist/skate-lang_0.4.0_arm64.deb
set -eu

if [ $# -ne 1 ]; then
    echo "usage: tools/check-deb.sh PACKAGE.deb" >&2
    exit 2
fi
# apt takes a path only when it has a `/` in it.
deb=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install --yes "$deb"
# For this check, after the package, so the package is shown to install
# without it.
apt-get install --yes --no-install-recommends curl

# A program whose libraries are missing can't say its version.
for program in $(dpkg-query --listfiles skate-lang | sed -n 's|^/usr/bin/||p'); do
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

# Served as the sites are: from the .sk8r alone, without the source.
skate build ./app -o "$work/app.sk8r"
rm -r app
skate-serve "$work/app.sk8r" 2>"$work/log" &
server=$!
tries=0
until curl --fail --silent --output page.html http://127.0.0.1:8080/; do
    tries=$((tries + 1))
    if [ "$tries" -gt 150 ] || ! kill -0 "$server" 2>/dev/null; then
        echo "check-deb: the server didn't answer; its log:" >&2
        cat "$work/log" >&2
        exit 1
    fi
    sleep 0.2
done
grep -qi '<!doctype html>' page.html
kill "$server"
wait "$server"
server=

apt-get remove --yes skate-lang
if [ -e /usr/bin/skate ]; then
    echo "check-deb: skate is still there after the package was removed" >&2
    exit 1
fi
echo "check-deb: installed, served a page, and removed"
