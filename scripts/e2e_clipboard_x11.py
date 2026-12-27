#!/usr/bin/env python3
"""End-to-end clipboard check on a virtual X11 display (Xvfb): the real binary, real key and
mouse events (XTEST), the real X11 clipboard and PRIMARY selection read and written by another
client (the arboard-based clipboard_probe example).

    cargo build -p axross-notepad --example clipboard_probe
    cargo build -p axross-notepad
    python3 scripts/e2e_clipboard_x11.py [path/to/axross-notepad] [path/to/clipboard_probe]

Needs Xvfb, libX11 and libXtst; software GL (Mesa) for the window. Exit status 0: all checks passed.
"""
import ctypes
import os
import shutil
import subprocess
import sys
import tempfile
import time

DISPLAY = ":97"
X = ctypes.CDLL("libX11.so.6")
T = ctypes.CDLL("libXtst.so.6")
X.XOpenDisplay.restype = ctypes.c_void_p
X.XOpenDisplay.argtypes = [ctypes.c_char_p]
X.XStringToKeysym.restype = ctypes.c_ulong
X.XStringToKeysym.argtypes = [ctypes.c_char_p]
X.XKeysymToKeycode.restype = ctypes.c_ubyte
X.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
X.XFlush.argtypes = [ctypes.c_void_p]
X.XDefaultRootWindow.restype = ctypes.c_ulong
T.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
T.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
T.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]


class Attrs(ctypes.Structure):
    _fields_ = [(n, ctypes.c_int) for n in "x y width height border_width depth".split()] + [
        ("visual", ctypes.c_void_p), ("root", ctypes.c_ulong)] + [
        (n, ctypes.c_int) for n in "cls bit_gravity win_gravity backing_store".split()] + [
        ("planes", ctypes.c_ulong), ("pixel", ctypes.c_ulong), ("save_under", ctypes.c_int),
        ("colormap", ctypes.c_ulong), ("map_installed", ctypes.c_int), ("map_state", ctypes.c_int)] + [
        (n, ctypes.c_long) for n in "all_masks your_mask do_not_propagate".split()] + [
        ("override_redirect", ctypes.c_int), ("screen", ctypes.c_void_p)]


class Display:
    def __init__(self):
        self.d = X.XOpenDisplay(DISPLAY.encode())
        if not self.d:
            raise SystemExit("cannot open " + DISPLAY)

    def focus_the_window(self):
        """No window manager here: give the input focus to the editor's window."""
        root = X.XDefaultRootWindow(ctypes.c_void_p(self.d))
        r, p, n = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.c_uint()
        kids = ctypes.POINTER(ctypes.c_ulong)()
        X.XQueryTree(ctypes.c_void_p(self.d), ctypes.c_ulong(root), ctypes.byref(r), ctypes.byref(p), ctypes.byref(kids), ctypes.byref(n))
        for i in range(n.value):
            a = Attrs()
            X.XGetWindowAttributes(ctypes.c_void_p(self.d), ctypes.c_ulong(kids[i]), ctypes.byref(a))
            if a.map_state == 2 and a.width > 300:  # IsViewable
                X.XSetInputFocus(ctypes.c_void_p(self.d), ctypes.c_ulong(kids[i]), 2, 0)
                self.size = (a.width, a.height)
                X.XFlush(ctypes.c_void_p(self.d))
                return True
        return False

    def _flush(self):
        X.XFlush(self.d)
        time.sleep(0.08)

    def key(self, name, mods=()):
        kc = lambda n: X.XKeysymToKeycode(self.d, X.XStringToKeysym(n.encode()))
        for m in mods:
            T.XTestFakeKeyEvent(self.d, kc(m), 1, 0)
        T.XTestFakeKeyEvent(self.d, kc(name), 1, 0)
        T.XTestFakeKeyEvent(self.d, kc(name), 0, 0)
        for m in reversed(mods):
            T.XTestFakeKeyEvent(self.d, kc(m), 0, 0)
        self._flush()

    def type(self, text):
        for ch in text:
            self.key({" ": "space", "-": "minus"}.get(ch, ch))

    def move(self, x, y):
        T.XTestFakeMotionEvent(self.d, -1, x, y, 0)
        self._flush()

    def click(self, x, y, button=1, times=1):
        self.move(x, y)
        for _ in range(times):
            T.XTestFakeButtonEvent(self.d, button, 1, 0)
            T.XTestFakeButtonEvent(self.d, button, 0, 0)
            self._flush()


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    target = os.environ.get("CARGO_TARGET_DIR", os.path.join(here, "..", "target"))
    app = sys.argv[1] if len(sys.argv) > 1 else os.path.join(target, "debug", "axross-notepad")
    probe = sys.argv[2] if len(sys.argv) > 2 else os.path.join(target, "debug", "examples", "clipboard_probe")
    tmp = tempfile.mkdtemp(prefix="axn-e2e-")
    env = dict(
        os.environ,
        DISPLAY=DISPLAY,
        LIBGL_ALWAYS_SOFTWARE="1",
        XDG_CONFIG_HOME=tmp + "/config",
        XDG_DATA_HOME=tmp + "/data",
        XDG_STATE_HOME=tmp + "/state",
        XDG_CACHE_HOME=tmp + "/cache",
        HOME=tmp,
    )
    env.pop("WAYLAND_DISPLAY", None)
    xvfb = subprocess.Popen(["Xvfb", DISPLAY, "-screen", "0", "1280x800x24"], stderr=subprocess.DEVNULL)
    editor = None
    failures = []

    def check(name, got, want):
        ok = got == want
        print(("ok   " if ok else "FAIL ") + name + ("" if ok else f": got {got!r}, want {want!r}"))
        if not ok:
            failures.append(name)

    def probe_get(kind="get"):
        return subprocess.run([probe, kind], env=env, capture_output=True, text=True, timeout=20).stdout

    try:
        time.sleep(1.5)
        f = os.path.join(tmp, "doc.txt")
        open(f, "w").write("alpha beta\n")
        editor = subprocess.Popen([app, "--foreground", f], env=env, stderr=subprocess.DEVNULL)
        time.sleep(7)
        d = Display()
        check("the editor's window is up", d.focus_the_window(), True)
        d.click(500, 300)  # into the text
        d.key("End", ("Control_L",))  # Ctrl+End
        # copy: select all, Ctrl+C -> the clipboard of another client
        d.key("a", ("Control_L",))
        d.key("c", ("Control_L",))
        check("Ctrl+C reaches the system clipboard", probe_get(), "alpha beta\n")
        # cut a word: select it with a double click, Ctrl+X
        d.key("Home", ("Control_L",))
        d.key("Right", ("Control_L", "Shift_L"))
        d.key("x", ("Control_L",))
        got = probe_get()
        check("Ctrl+X puts the selection on the clipboard", got.strip(), "alpha")
        # paste what another program put on the clipboard
        owner = subprocess.Popen([probe, "set", "from-another-app", "25"], env=env)
        time.sleep(1.5)
        d.key("End", ("Control_L",))
        d.key("v", ("Control_L",))
        d.key("s", ("Control_L",))
        time.sleep(1.5)
        saved = open(f).read()
        check("Ctrl+V pastes the clipboard of another program", "from-another-app" in saved, True)
        check("the cut text is gone", saved.startswith("alpha"), False)
        # Shift+Insert pastes too
        d.key("Insert", ("Shift_L",))
        d.key("s", ("Control_L",))
        time.sleep(1.5)
        check("Shift+Insert pastes", open(f).read().count("from-another-app"), 2)
        owner.terminate()
        # PRIMARY: a selection made with the mouse can be read by another client; the position of
        # the first text line is not known exactly (no window manager, own layout): try a few rows
        prim = ""
        for y in range(70, 150, 8):
            d.click(95, y, 1, 2)
            time.sleep(0.4)
            prim = probe_get("get-primary")
            if prim.strip():
                break
        check("a double click selects a word and offers it as the PRIMARY selection", bool(prim.strip()) and " " not in prim.strip(), True)
        # a middle click pastes the PRIMARY selection at the click
        before = open(f).read()
        d.click(300, y, 2)
        d.key("s", ("Control_L",))
        time.sleep(1.5)
        check("a middle click pastes the PRIMARY selection", open(f).read().count(prim.strip()) > before.count(prim.strip()), True)
    finally:
        if editor:
            editor.terminate()
        xvfb.terminate()
        shutil.rmtree(tmp, ignore_errors=True)
    print("FAILED: " + ", ".join(failures) if failures else "all end-to-end checks passed")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
