#!/usr/bin/env python3
"""Writes the compiler's Unicode tables, so it needs no crate for them.

With a folder of the Unicode Character Database, it writes the lexer's
table of characters that show as nothing; with `emoji` and a folder of
Unicode's emoji files, the table of emoji a name may be made of.

The lexer refuses an invisible character in code (E0018) and names it by
code point and Unicode name, since printing it would show nothing. That
needs two facts from the Unicode Character Database, and this script
turns them into `crates/skate-syntax/src/lexer/unicode.rs`, so the
compiler needs no crate for them:

- which characters are invisible: `Default_Ignorable_Code_Point`
  (DerivedCoreProperties.txt) together with general category `Cf`
  (DerivedGeneralCategory.txt);
- the name of each one, and of each control character, which has no name
  of its own, only aliases (UnicodeData.txt, NameAliases.txt).

Download the four files from https://www.unicode.org/Public/<version>/ucd/
(DerivedGeneralCategory.txt is under `extracted/`) into one folder, then:

    python3 tools/unicode-tables.py <folder> > crates/skate-syntax/src/lexer/unicode.rs

A name may be made of emoji (`🚀`, `👍🏽`, `🇫🇷`), each one of Unicode's
recommended (RGI) emoji sequences, UTS #51. The table lists them, from
emoji-sequences.txt and emoji-zwj-sequences.txt, without two kinds:

- the twelve keycaps (`1️⃣`), which begin with a digit, `#` or `*`;
- the five skin-tone modifiers on their own (`🏽`), which Unicode lists
  as emoji but which only colour the emoji before them.

It also maps each short form emoji-test.txt lists (an emoji written
without one of its U+FE0F variation selectors, `❤` for `❤️`) to the
full form, which is how a name is compared and written. `ℹ` without
U+FE0F stays out: it's a letter, and a compatibility one (E0019).

Download the three files from https://www.unicode.org/Public/<version>/emoji/
into one folder, then:

    python3 tools/unicode-tables.py emoji <folder> > crates/skate-syntax/src/names/emoji.rs

Use the same Unicode version for both tables.
"""

import re
import sys
from pathlib import Path


def lines(path):
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.split("#")[0].strip()
        if line:
            yield [field.strip() for field in line.split(";")]


def code_points(field):
    first, _, last = field.partition("..")
    return range(int(first, 16), int(last or first, 16) + 1)


def with_property(path, value):
    found = set()
    for fields in lines(path):
        if fields[1] == value:
            found.update(code_points(fields[0]))
    return found


def ranges(points):
    out = []
    for point in sorted(points):
        if out and out[-1][1] == point - 1:
            out[-1][1] = point
        else:
            out.append([point, point])
    return out


def sequence(field):
    return "".join(chr(int(point, 16)) for point in field.split())


def rust(text):
    return '"' + "".join(f"\\u{{{ord(c):X}}}" for c in text) + '"'


def utf8(text):
    return text.encode("utf-8")


SKIN_TONES = {chr(point) for point in range(0x1F3FB, 0x1F400)}


def emoji(folder):
    header = (folder / "emoji-sequences.txt").read_text(encoding="utf-8")
    version = re.search(r"# Version: (\d+\.\d+)", header).group(1)

    full = set()
    for name in ["emoji-sequences.txt", "emoji-zwj-sequences.txt"]:
        for fields in lines(folder / name):
            if fields[1] == "Emoji_Keycap_Sequence":
                continue
            if ".." in fields[0]:
                full.update(chr(point) for point in code_points(fields[0]))
            else:
                full.add(sequence(fields[0]))
    full -= SKIN_TONES

    # emoji-test.txt lists each emoji fully qualified, then its short
    # forms, with the same name after the `#`.
    short = {}
    latest = {}
    for line in (folder / "emoji-test.txt").read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        fields, _, comment = line.partition("#")
        points, status = [field.strip() for field in fields.split(";")]
        name = re.sub(r"^\S+ E\d+\.\d+ ", "", comment.strip())
        written = sequence(points)
        if status in ("fully-qualified", "component"):
            latest[name] = written
        elif status in ("minimally-qualified", "unqualified"):
            # A keycap, and `ℹ`, which is a letter without its U+FE0F.
            if "\u20E3" in written or ("a" + written).isidentifier():
                continue
            target = latest[name]
            if written.replace("\uFE0F", "") != target.replace("\uFE0F", ""):
                sys.exit(f"{points}: not a short form of {target!r}")
            short[written] = target
    keycaps = {text for text in latest.values() if "\u20E3" in text}
    tested = set(latest.values()) - keycaps - SKIN_TONES
    if tested != full:
        sys.exit(f"emoji-test.txt and the sequence files disagree: {sorted(tested ^ full)}")

    longest = max(len(text) for text in full | short.keys())
    out = [
        f"//! Generated by `tools/unicode-tables.py emoji` from Unicode {version}'s",
        "//! emoji files. Don't edit it: run the script again.",
        "",
        f'pub(super) const VERSION: &str = "{version}.0";',
        "",
        "/// The most characters one emoji in either table is written with.",
        f"pub(super) const LONGEST: usize = {longest};",
        "",
        "/// Every recommended (RGI) emoji but the keycaps and the lone",
        "/// skin-tone modifiers, fully qualified. Sorted by their UTF-8 bytes.",
        "pub(super) const EMOJI: &[&str] = &[",
    ]
    out += [f"    {rust(text)}," for text in sorted(full, key=utf8)]
    out += [
        "];",
        "",
        "/// Each short form of an emoji, written without a U+FE0F its full",
        "/// form has, and the full form. Sorted by the short form's bytes.",
        "pub(super) const SHORT_FORMS: &[(&str, &str)] = &[",
    ]
    out += [f"    ({rust(text)}, {rust(short[text])})," for text in sorted(short, key=utf8)]
    out += ["];"]
    print("\n".join(out))


def main():
    if sys.argv[1] == "emoji":
        emoji(Path(sys.argv[2]))
        return
    ucd = Path(sys.argv[1])
    header = (ucd / "DerivedCoreProperties.txt").read_text(encoding="utf-8").splitlines()[0]
    version = re.search(r"-(\d+\.\d+\.\d+)\.txt", header).group(1)

    invisible = with_property(ucd / "DerivedCoreProperties.txt", "Default_Ignorable_Code_Point")
    invisible |= with_property(ucd / "DerivedGeneralCategory.txt", "Cf")
    controls = set(range(0x00, 0x20)) | set(range(0x7F, 0xA0))

    names = {}
    for fields in lines(ucd / "UnicodeData.txt"):
        point = int(fields[0], 16)
        if point in invisible and not fields[1].startswith("<"):
            names[point] = fields[1]
    # A control's name is its alias: `control` first, else `figment` (a
    # name used in a standard but never adopted), else `abbreviation`.
    rank = {"control": 0, "figment": 1, "abbreviation": 2}
    aliases = {}
    for point_field, alias, kind in lines(ucd / "NameAliases.txt"):
        point = int(point_field, 16)
        if point in controls and kind in rank:
            best = aliases.get(point)
            if best is None or rank[kind] < best[0]:
                aliases[point] = (rank[kind], alias)
    for point, (_, alias) in aliases.items():
        names[point] = alias
    missing = controls - names.keys()
    if missing:
        sys.exit(f"no name for the controls {sorted(hex(p) for p in missing)}")

    out = [
        f"//! Generated by `tools/unicode-tables.py` from Unicode {version}. Don't",
        "//! edit it: run the script again.",
        "",
        "/// `Default_Ignorable_Code_Point` and general category `Cf`: the",
        "/// characters that show as nothing. Sorted, inclusive ranges.",
        "pub(super) const INVISIBLE: &[(u32, u32)] = &[",
    ]
    out += [f"    (0x{first:04X}, 0x{last:04X})," for first, last in ranges(invisible)]
    out += [
        "];",
        "",
        "/// The name of each assigned character in `INVISIBLE` and of each",
        "/// control character, sorted by code point. A control's is its alias.",
        "pub(super) const NAMES: &[(u32, &str)] = &[",
    ]
    out += [f'    (0x{point:04X}, "{name}"),' for point, name in sorted(names.items())]
    out += ["];"]
    print("\n".join(out))


main()
