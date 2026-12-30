# Licensing

BlackWind is [MIT](LICENSE), except the libraries that replace GTK and Qt, and the driver for Wine. Those may
contain or derive from the originals, so they keep the originals' licences.

| Part | Licence |
|---|---|
| Everything not listed below, including the libknight engine, `libknight.so` and `libknight_wayland.so` | MIT |
| GTK4 and libadwaita replacements (`knight/layers/gtk4`) | LGPL-2.1-or-later |
| Qt6 replacements (QtGui, QtWidgets) | LGPL-3.0-only OR GPL-2.0-only OR GPL-3.0-only |
| Driver for Wine (`compat/wine`) | LGPL-2.1-or-later |

Full texts are in [`LICENSES/`](LICENSES). Keep Qt's three-way choice: some apps are GPL-2.0-only, which
is not compatible with LGPL-3.0-only alone.

The replacements are rewrites, not forks. Their authors may read and reuse the LGPL source of GTK and Qt
**in those libraries**. Engine code must be designed on its own: if something was worked out from GTK or Qt
source, it belongs in the replacement library.

The same goes for Wine. Its driver uses Wine's internal headers, and those that systems don't install are
copied into `compat/wine/include`, unchanged, a folder per version of Wine. `vulkan.h` there is our own stand-in
for Wine's, with the one type that is needed. The layer it talks to, `layers/win32`, and the protocol between them,
`libs/bw32`, are MIT, use the terms of the win32 API, and contain nothing from Wine.

## Rules that keep the split intact

1. **No GTK, Qt or Wine code in MIT parts.** That covers copied, translated or closely paraphrased code, and
   GTK's own theme CSS. The engine matters most, because the compositor links it.
2. **The replacements and the driver stay separate shared libraries.** They may link MIT parts. MIT components
   must not link them statically.
3. **No Qt code in the GTK library,** and none the other way round. Their licences differ.
4. **Keep upstream copyright notices** in any file taken from GTK, Qt or Wine, and note that it was changed.
5. **Ship the source** of the LGPL libraries with every binary release, with the licence texts.
6. **Users must be able to swap in their own build** of those libraries. This matters for the custom OS:
   on consumer devices, LGPLv3 rules out locking the Qt library with signature checks unless users can
   install their own version.
7. **No GPL-only Qt modules,** neither used nor reimplemented from their source. Core, Gui and Widgets are
   LGPL. Check the licence in the source of any other module before touching it.
8. Every source file starts with an `SPDX-License-Identifier` line.

This is an engineering summary, not legal advice.

## stabby

Our own libraries use [stabby](https://github.com/ZettaScaleLabs/stabby) between each other, under Apache-2.0. The
FSF considers that incompatible with GPL-2.0-only, so the GTK and Qt replacements, which apps link to, don't use it.
Neither does the driver for Wine. What they load, `libknight.so` and `libbw32.so`, does.

## The built-in font

`layers/x11/src/fixed.bin` is the 6x13 `fixed` font that X servers have always had, for apps that let the server draw text.
It is in the public domain. Text falls back to the same font on systems without any, in
`libs/bwtext/shared/src/fallback.rs`. [`libs/bwtext/psf2rust.py`](libs/bwtext/psf2rust.py) can put another one there,
which brings its own license. [CREDITS.md](CREDITS.md) says who made the fonts.

## Fonts for tests

`testing/fonts` holds fonts under their own free licenses, which are next to them. Tests use them so that
text looks the same on every machine. They are not part of what gets installed.
