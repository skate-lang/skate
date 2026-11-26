# skate-diagnostics

Diagnostic type shared by every stage and tool, with human and JSON rendering.

Every code has a page in `codes/`, which `skate explain` shows. A code
that's no longer given is never given again: its page goes, and it's
listed in `codes/retired.toml` with the date and why. A new code takes
the next number in its series that neither a page nor that list holds.
