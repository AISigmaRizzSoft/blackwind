# Credits

Fonts by others that are in this repository. Thank you!

## In BlackWind

| Font | By | License | Where |
|---|---|---|---|
| [Fixed](https://www.cl.cam.ac.uk/~mgk25/ucs-fonts.html), 6x13 pixels | The X Window System; extended to Unicode by Markus Kuhn and others | Public domain | `libs/bwtext/shared/src/fallback.rs`, for text on systems without any fonts, and `layers/x11/src/fixed.bin`, for X11 apps that let the server draw text |

Its source says: "Public domain font. Share and enjoy."

## Only for tests

These don't get installed.

| Font | By | License | Where |
|---|---|---|---|
| [DejaVu Sans](https://dejavu-fonts.github.io/) 2.37, regular and bold | The DejaVu fonts team, based on Bitstream Vera by Bitstream, Inc., with glyphs of Arev by Tavmjong Bah | [Bitstream Vera and Arev licenses](testing/fonts/DejaVu-LICENSE.txt); DejaVu's changes are in the public domain | `testing/fonts/DejaVuSans.ttf`, `DejaVuSans-Bold.ttf` |
| [Noto Sans CJK JP](https://github.com/notofonts/noto-cjk) 2.004, only kana and a few other characters | Adobe, with Google. Kana by Ryoko Nishizuka, Latin by Paul D. Hunt | [OFL-1.1](testing/fonts/Noto-LICENSE.txt) | `testing/fonts/NotoSansJP-Kana.otf` |

## Keeping this up to date

Whoever adds or replaces a font changes this list in the same commit, also after using
[`psf2rust.py`](libs/bwtext/psf2rust.py). What the licenses mean for BlackWind is in [LICENSING.md](LICENSING.md).
