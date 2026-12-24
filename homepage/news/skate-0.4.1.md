Skate 0.4.1 is available. It adds packages for Linux and fixes two bugs
in the server. You do not need to change your code.

## Packages for Linux {#packages}

[The release page](https://github.com/skate-lang/skate/releases/tag/v0.4.1)
has packages for x86_64 and for arm64:

- **A `.deb`** for Debian 13 and Ubuntu 26.04.
- **An `.rpm`** for RHEL 10 and its rebuilds, such as AlmaLinux 10 and
  Rocky Linux 10.

The release notes give the commands to download each package, check it
against `SHA256SUMS`, and install it. On other systems, build Skate from
source, as [Install](/install) shows.

## Fixes {#fixes}

- **Shutdown**: the server now stops as soon as its last connection
  closes. Before, it could wait for the full `shutdown_timeout`.
- **`onOpen`**: the `onOpen` of a WebSocket or an event stream no longer
  sees the values that the request made, such as a `ConnectionGroups` in
  the context. Before, it could find them if it started on another
  worker before the request was done.

## Upgrade {#upgrade}

Install 0.4.1, then build each `.sk8r` file again with `skate build`, so
that the Skate that serves it also built it.

## Everything that changed {#changelog}

[The changelog](https://github.com/skate-lang/skate/blob/v0.4.1/CHANGELOG.md)
lists every change.
