# Made by CopyWiz. "copywiz-desktop --take-over off" removes this file.
"""Lets CopyWiz do the copying when files are pasted with Ctrl+V in Nemo."""
import os
import subprocess

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gio, GObject, Gtk, Nemo

COPYWIZ = "@COPYWIZ@"
FILES = Gdk.Atom.intern("x-special/gnome-copied-files", False)


def steps_to(place, focus):
    """How far up from `place` the part of the window begins that holds `focus`."""
    steps = 0
    while place is not None and not focus.is_ancestor(place):
        place = place.get_parent()
        steps += 1
    return steps


class CopyWizPaste(GObject.GObject, Nemo.LocationWidgetProvider):
    def __init__(self):
        super().__init__()
        # An empty widget in every tab and pane tells where that one is.
        self.places = {}

    def get_widget(self, uri, window):
        if window not in self.places:
            self.places[window] = {}
            window.connect("key-press-event", self.key)
            window.connect("destroy", lambda gone: self.places.pop(gone, None))
        place = Gtk.Box()
        self.places[window][place] = uri
        place.connect("destroy", lambda gone: self.places.get(window, {}).pop(gone, None))
        place.show()
        return place

    def key(self, window, event):
        held = event.state & Gtk.accelerator_get_default_mod_mask()
        if Gdk.keyval_to_lower(event.keyval) != Gdk.KEY_v or held != Gdk.ModifierType.CONTROL_MASK:
            return False
        focus = window.get_focus()
        if focus is None or isinstance(focus, (Gtk.Editable, Gtk.TextView)):
            return False
        shown = [place for place in self.places[window] if place.get_mapped()]
        if not shown or not os.access(COPYWIZ, os.X_OK):
            return False
        here = min(shown, key=lambda place: steps_to(place, focus))
        folder = Gio.File.new_for_uri(self.places[window][here]).get_path()
        clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
        if not folder or not clipboard.wait_is_target_available(FILES):
            return False
        subprocess.Popen([COPYWIZ, "--paste", folder], start_new_session=True)
        return True
