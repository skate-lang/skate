# Skate: stylesheet scenario

`src/index.sk8` embeds `assets/site.css` with `embedFile` and serves it
at `/site.css` with `routes.addFile`, which sends the file's `ETag` and
`Cache-Control: no-cache`, and answers `304 Not Modified` to a request
whose `If-None-Match` names the tag (the `stylesheet-revalidated`
scenario). The compiled program contains the file's bytes, so a request
reads nothing from disk.

`python3 ../scenario.py` generated `assets/site.css`. `embedFile`'s path
is relative to the folder that holds `skate.toml`, so `SkateStack` in
`bench/run.py` copies the scenario's files (`create_files` in
`scenario.py`) next to the `skate.toml` it writes in
`bench/.work/<scenario>/skate/`.
