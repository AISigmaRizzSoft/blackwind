#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""Write our look as a theme for the real GTK 4, to compare the two.

    stock-theme.py FOLDER      then: XDG_DATA_HOME=FOLDER GTK_THEME=BlackWind app

The look is the same two style sheets that the stand-in uses. Only what the real one
does in another way, or has other names for, is changed here."""
import pathlib
import re
import sys

here = pathlib.Path(__file__).resolve().parent.parent
base = (here / "../../core/src/base.css").resolve().read_text()
own = (here / "gtk.css").read_text()

# What the real one leaves to themes, and ours does by itself.
FIRST = """
* { padding: 0; -gtk-icon-size: 16px; outline-width: 0; caret-color: currentColor }
window { font-family: "DejaVu Sans"; font-size: 15px }
check:checked {
    -gtk-icon-source: -gtk-icontheme("object-select-symbolic") }
check:indeterminate, radio:indeterminate {
    -gtk-icon-source: -gtk-icontheme("list-remove-symbolic"); -gtk-icon-transform: scale(0.75) }
radio:checked { -gtk-icon-source: -gtk-icontheme("media-record-symbolic"); -gtk-icon-transform: scale(0.5) }
arrow { -gtk-icon-source: -gtk-icontheme("pan-down-symbolic") }
arrow.up { -gtk-icon-source: -gtk-icontheme("pan-up-symbolic") }
arrow.left { -gtk-icon-source: -gtk-icontheme("pan-start-symbolic") }
arrow.right, modelbutton arrow { -gtk-icon-source: -gtk-icontheme("pan-end-symbolic") }
arrow.none { -gtk-icon-source: none }
expander { -gtk-icon-source: -gtk-icontheme("pan-end-symbolic") }
treeview.view.expander { -gtk-icon-source: -gtk-icontheme("pan-end-symbolic"); min-width: 16px; min-height: 16px }
treeview.view.expander:checked { -gtk-icon-source: -gtk-icontheme("pan-down-symbolic") }
expander:checked { -gtk-icon-source: -gtk-icontheme("pan-down-symbolic") }
spinner { -gtk-icon-source: -gtk-icontheme("process-working-symbolic") }
spinner:not(:checked) { opacity: 0 }
"""
RENAMED = {"icon-size": "-gtk-icon-size"}


def convert(css):
    # The last value of a rule needs its semicolon.
    css = re.sub(r"([^\s;{}])(\s*)}", r"\1;\2}", css)
    for old, new in RENAMED.items():
        css = re.sub(rf"(?<![\w-]){old}(?=\s*:)", new, css)
    return css


folder = pathlib.Path(sys.argv[1]) / "themes/BlackWind/gtk-4.0"
folder.mkdir(parents=True, exist_ok=True)
(folder / "gtk.css").write_text(convert(base) + convert(FIRST) + convert(own))
