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


def shares(window):
    """Whether CopyWiz sees the clipboard. Under Wayland, only some desktops show it to all of X11."""
    desktops = os.environ.get("XDG_CURRENT_DESKTOP", "").split(":")
    wayland = "Wayland" in window.get_display().__gtype__.name
    return not wayland or "GNOME" in desktops or "X-Cinnamon" in desktops


def takes(data):
    """Whether CopyWiz can paste this: only files of this computer, and not too many."""
    # "copy" or "cut", then one address on each line.
    uris = [line for line in data.rstrip(b"\0").splitlines()[1:] if line]
    return 0 < len(uris) <= 16384 and all(uri.startswith(b"file://") for uri in uris)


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
        if not shown or not shares(window) or not os.access(COPYWIZ, os.X_OK):
            return False
        here = min(shown, key=lambda place: steps_to(place, focus))
        uri = self.places[window][here]
        # A folder on a server can have a path here too.
        folder = Gio.File.new_for_uri(uri).get_path() if uri.startswith("file://") else None
        files = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).wait_for_contents(FILES)
        # Everything else stays with Nemo, which can also paste from a phone or a server.
        if not folder or files is None or not takes(files.get_data()):
            return False
        subprocess.Popen([COPYWIZ, "--paste", folder], start_new_session=True)
        return True
