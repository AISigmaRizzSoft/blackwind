#!/usr/bin/python3
# SPDX-License-Identifier: MIT
"""A GTK 3 window with something to drag on its left and a place to drop things on
its right. The title says what arrived, and to the source, how it went."""
import sys
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, GLib, Gtk

name = sys.argv[1]
targets = [Gtk.TargetEntry.new("UTF8_STRING", 0, 0), Gtk.TargetEntry.new("text/plain;charset=utf-8", 0, 0)]
window = Gtk.Window(title=name, default_width=300, default_height=150)
window.connect("destroy", Gtk.main_quit)
row = Gtk.Box(homogeneous=True)
window.add(row)


def say(text):
    window.set_title(f"{name}: {text}")


source = Gtk.EventBox()
source.add(Gtk.Label(label="Drag this"))
source.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, targets, Gdk.DragAction.COPY)
source.connect("drag-data-get", lambda w, c, data, *_: data.set_text(f"grüße from {name}", -1))
source.connect("drag-begin", lambda *_: say("dragging"))
source.connect("drag-end", lambda *_: window.get_title().endswith("failed") or say("done"))
source.connect("drag-failed", lambda *_: say("failed") or True)
row.add(source)

place = Gtk.EventBox()
place.add(Gtk.Label(label="Drop here"))
place.drag_dest_set(Gtk.DestDefaults.ALL, targets, Gdk.DragAction.COPY)


def over(before):
    # Unless something else happened since.
    if window.get_title() == before:
        say("over")


# Once GTK has told the source that it can be dropped here.
place.connect("drag-motion", lambda *_: GLib.idle_add(over, window.get_title()) and False)
place.connect("drag-data-received", lambda w, c, x, y, data, *_: GLib.idle_add(say, data.get_text()))
row.add(place)

window.show_all()
Gtk.main()
