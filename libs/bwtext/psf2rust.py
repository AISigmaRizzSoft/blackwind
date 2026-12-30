#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Make a PSF2 console font the one that BlackWind falls back to if no fonts are installed.

    libs/bwtext/psf2rust.py FONT.psf[.gz] LICENSE [MODULE.rs]

It writes the Rust module libs/bwtext/shared/src/fallback.rs, or another one. The font becomes a part of
libbwtext.so, so its license has to allow that. LICENSE is its SPDX identifier, such as OFL-1.1.

Afterwards, update the pictures of testing/scenarios/no-fonts.yaml, CREDITS.md and LICENSING.md.
"""
import gzip
import re
import struct
import sys
from collections import Counter
from pathlib import Path


def fail(why):
    sys.exit(f"psf2rust.py: {why}")


def read(data):
    """The width and height, the glyphs, and the glyph's number for each character."""
    if data[:2] == b"\x1f\x8b":
        data = gzip.decompress(data)
    if data[:2] == b"\x36\x04":
        fail("this is a PSF1 font, but only PSF2 works")
    if data[:4] != b"\x72\xb5\x4a\x86" or len(data) < 32:
        fail("this isn't a PSF2 font")
    _, start, flags, count, size, height, width = struct.unpack_from("<7I", data, 4)
    if not (0 < width <= 128 and 0 < height <= 128 and size == (width + 7) // 8 * height):
        fail(f"it has a strange size: {width}x{height}, with {size} bytes for each character")
    end = start + count * size
    if not 0 < count < 65535 or len(data) < end:
        fail("it is damaged: there are fewer characters than it says")
    glyphs = [data[start + i * size : start + (i + 1) * size] for i in range(count)]
    if not flags & 1:
        print("psf2rust.py: it doesn't say which characters it has, so only ASCII is used", file=sys.stderr)
        return width, height, glyphs, {c: c for c in range(0x20, min(count, 0x7F))}
    codes = {}
    entries = data[end:].split(b"\xff")
    if len(entries) <= count:
        fail("it is damaged: the list of its characters is too short")
    for glyph, entry in enumerate(entries[:count]):
        # What follows 0xfe are characters made of several others, which are put together when drawing anyway.
        for c in entry.split(b"\xfe")[0].decode("utf-8", "replace"):
            if ord(c) >= 0x20 and not 0x7F <= ord(c) < 0xA0:
                codes.setdefault(ord(c), glyph)
    return width, height, glyphs, codes


def ascent(height, glyphs, codes):
    """How many rows are above the line that letters stand on, which the font doesn't say."""
    row = len(glyphs[0]) // height
    ends = Counter()
    for c in "ABDEFHIKLMNPRTXZhikmnrxz":
        if ord(c) in codes:
            rows = [any(glyphs[codes[ord(c)]][y * row : (y + 1) * row]) for y in range(height)]
            ends[max((y + 1 for y in range(height) if rows[y]), default=0)] += 1
    if not ends or not ends.most_common(1)[0][0]:
        fail("it has no Latin letters")
    return ends.most_common(1)[0][0]


def module(name, license, width, height, glyphs, codes):
    # The first glyph is for characters that aren't there. The others get the order of their characters.
    missing = next((codes[ord(c)] for c in "\ufffd?" if ord(c) in codes), 0)
    order, places, groups = [missing], {}, []
    for code in sorted(codes):
        if codes[code] not in places:
            places[codes[code]] = len(order)
            order.append(codes[code])
        glyph = places[codes[code]]
        if groups and code == groups[-1][1] + 1 and glyph == groups[-1][2] + code - groups[-1][0]:
            groups[-1][1] = code
        else:
            groups.append([code, code, glyph])
    lines = [", ".join(f"[{a:#x}, {b:#x}, {g}]" for a, b, g in groups[i : i + 5]) for i in range(0, len(groups), 5)]
    pixels = ["".join(f"\\x{b:02x}" for b in glyphs[g]) for g in order]
    new = "\n"
    return f'''// SPDX-License-Identifier: {license}
//! The font for systems without any: {name}, with {len(codes)} characters. Made by
//! `libs/bwtext/psf2rust.py`, which can also put another one here.

pub const NAME: &str = "{name}";
/// In pixels, for every character
pub const WIDTH: usize = {width};
pub const HEIGHT: usize = {height};
/// Rows above the line that letters stand on
pub const ASCENT: usize = {ascent(height, glyphs, codes)};

/// Characters in a row: the first one, the last one, and the glyph of the first one.
#[rustfmt::skip]
pub const CHARACTERS: &[[u32; 3]] = &[
{new.join(f"    {line}," for line in lines)}
];

/// The glyphs, beginning with the one for characters that aren't there. Rows are whole bytes, from the top. The highest
/// bit of a byte is its leftmost pixel.
#[rustfmt::skip]
pub const PIXELS: &[u8] = b"\\
{new.join(f"    {p}" + chr(92) for p in pixels)}
";
'''


def main():
    if len(sys.argv) not in (3, 4):
        sys.exit(__doc__.strip())
    font, license = Path(sys.argv[1]), sys.argv[2]
    to = Path(sys.argv[3]) if len(sys.argv) == 4 else Path(__file__).parent / "shared/src/fallback.rs"
    if not re.fullmatch(r"[A-Za-z0-9.+-]+", license):
        fail(f"{license!r} isn't an SPDX identifier")
    name = re.sub(r"\.(psfu?|gz)", "", font.name)
    if not re.fullmatch(r"[A-Za-z0-9 ._-]+", name):
        fail(f"please give the file a simple name, as it becomes the font's. It is {name!r}")
    try:
        width, height, glyphs, codes = read(font.read_bytes())
    except (OSError, EOFError) as e:
        fail(f"{font}: {e}")
    to.write_text(module(name, license, width, height, glyphs, codes))
    print(f"{to}: {name}, {width}x{height}, {len(codes)} characters")


main()
