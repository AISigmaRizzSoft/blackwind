# Licensing

BlackWind is [MIT](LICENSE), except the libraries that replace GTK and Qt. Those may contain or derive
from the originals, so they keep the originals' licences.

| Part | Licence |
|---|---|
| Everything not listed below, including the libknight engine | MIT |
| GTK4 and libadwaita replacements | LGPL-2.1-or-later |
| Qt6 replacements (QtGui, QtWidgets) | LGPL-3.0-only OR GPL-2.0-only OR GPL-3.0-only |

Full texts are in [`LICENSES/`](LICENSES). Keep Qt's three-way choice: some apps are GPL-2.0-only, which
is not compatible with LGPL-3.0-only alone.

The replacements are rewrites, not forks. Their authors may read and reuse the LGPL source of GTK and Qt
**in those libraries**. Engine code must be designed on its own: if something was worked out from GTK or Qt
source, it belongs in the replacement library.

## Rules that keep the split intact

1. **No GTK or Qt code in MIT parts.** That covers copied, translated or closely paraphrased code, and
   GTK's own theme CSS. The engine matters most, because the compositor links it.
2. **The replacements stay separate shared libraries.** They may link the MIT engine. MIT components
   must not link them statically.
3. **No Qt code in the GTK library,** and none the other way round. Their licences differ.
4. **Keep upstream copyright notices** in any file taken from GTK or Qt, and note that it was changed.
5. **Ship the source** of the LGPL libraries with every binary release, with the licence texts.
6. **Users must be able to swap in their own build** of those libraries. This matters for the custom OS:
   on consumer devices, LGPLv3 rules out locking the Qt library with signature checks unless users can
   install their own version.
7. **No GPL-only Qt modules,** neither used nor reimplemented from their source. Core, Gui and Widgets are
   LGPL. Check the licence in the source of any other module before touching it.
8. Every source file starts with an `SPDX-License-Identifier` line.

This is an engineering summary, not legal advice.

## The X11 layer's font

`layers/x11/src/fixed.bin` is the 6x13 `fixed` font that X servers have always had. It is in the public domain.

## Fonts for tests

`testing/fonts` holds fonts under their own free licenses, which are next to them. Tests use them so that
text looks the same on every machine. They are not part of what gets installed.
