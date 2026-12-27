#!/usr/bin/env python3
"""Turn the output of a failed cargo step into GitHub annotations, so that the reason is readable
from the check run (the job log may not be). Reads the log file, prints `::error ...` lines.

    annotate.py KIND LOGFILE      KIND: test | clippy | build | package | screenshots

 * a failing test: its name and the first lines of its panic message (at the file and line the
   panic names; the screenshot check says which pictures are stale in its message)
 * a compiler or clippy error: its message at its file and line
 * anything else (a linker error, a failed download, a killed process): the last lines of the log

At most 30 annotations per step, each under 1000 characters. Pure standard library.
"""
import re
import sys

MAX_ANNOTATIONS = 30
MAX_LEN = 1000

ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
# thread 'gui_tests::name' (1234) panicked at crates/x/src/y.rs:12:5:
PANIC = re.compile(r"^thread '(?P<test>.+?)'(?: \(\d+\))? panicked at (?P<file>[^\n]+?):(?P<line>\d+):(?P<col>\d+):\s*$")
# error[E0599]: message   /   error: message
DIAG = re.compile(r"^(?P<level>error|warning)(?:\[(?P<code>[A-Za-z0-9]+)\])?: (?P<msg>.+)$")
WHERE = re.compile(r"^\s*--> (?P<file>.+?):(?P<line>\d+):(?P<col>\d+)\s*$")
TEST_FAILED = re.compile(r"^test (?P<test>\S+) \.\.\. FAILED$")


def clean_path(p):
    """A path as the repository knows it (forward slashes, relative)."""
    p = p.strip().replace("\\", "/")
    for marker in ("/crates/", "/scripts/", "/security/", "/docs/"):
        if marker in p and not p.startswith(("crates/", "scripts/", "security/", "docs/")):
            return p[p.index(marker) + 1 :]
    return p.lstrip("./") if p.startswith("./") else p


def esc_data(s):
    return s.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def esc_prop(s):
    return esc_data(s).replace(":", "%3A").replace(",", "%2C")


def annotation(level, title, message, file=None, line=None):
    props = []
    if file:
        props.append("file=" + esc_prop(file))
        if line:
            props.append("line=" + str(int(line)))
    props.append("title=" + esc_prop(title[:200]))
    text = message.strip()
    room = MAX_LEN - len(title) - len(file or "") - 80
    if len(text) > room:
        text = text[: max(room - 3, 0)] + "..."
    return "::%s %s::%s" % (level, ",".join(props), esc_data(text))


def test_failures(lines):
    """[(test, file, line, message)] for each panicking test, in the order of the log."""
    found = []
    i = 0
    while i < len(lines):
        m = PANIC.match(lines[i])
        if m:
            msg = []
            j = i + 1
            while j < len(lines) and len(msg) < 8:
                l = lines[j]
                if l.startswith(("note: run with", "stack backtrace", "---- ", "failures:")) or (not l.strip() and msg):
                    break
                if l.strip():
                    msg.append(l.rstrip())
                j += 1
            found.append((m.group("test"), clean_path(m.group("file")), m.group("line"), "\n".join(msg)))
            i = j
        else:
            i += 1
    return found


def diagnostics(lines):
    """[(level, code, message, file, line)] for each compiler or clippy diagnostic with a place."""
    found = []
    for i, l in enumerate(lines):
        m = DIAG.match(l)
        if not m or m.group("level") != "error":
            continue
        msg = m.group("msg")
        if msg.startswith(("could not compile", "aborting due to", "test failed", "linking with")):
            continue
        for l2 in lines[i + 1 : i + 6]:
            w = WHERE.match(l2)
            if w:
                found.append((m.group("code") or "", msg, clean_path(w.group("file")), w.group("line")))
                break
    return found


def annotations_for(kind, text):
    lines = [ANSI.sub("", l) for l in text.splitlines()]
    out = []
    if kind in ("test", "screenshots"):
        for test, file, line, msg in test_failures(lines):
            out.append(annotation("error", "test failed: " + test, msg or "(no message)", file, line))
        names = {t for t, _, _, _ in test_failures(lines)}
        for l in lines:
            m = TEST_FAILED.match(l)
            if m and m.group("test") not in names and not any(m.group("test").endswith(n) or n.endswith(m.group("test")) for n in names):
                out.append(annotation("error", "test failed: " + m.group("test"), "failed (no panic message in the log)"))
                names.add(m.group("test"))
    seen = set()
    for code, msg, file, line in diagnostics(lines):
        key = (msg, file, line)
        if key in seen:
            continue
        seen.add(key)
        out.append(annotation("error", ("rustc " + code) if code else "rustc", msg, file, line))
    if not out:
        tail = [l for l in lines if l.strip()][-15:]
        out.append(annotation("error", kind + " step failed", "\n".join(tail) or "(no output)"))
    if len(out) > MAX_ANNOTATIONS:
        extra = len(out) - (MAX_ANNOTATIONS - 1)
        out = out[: MAX_ANNOTATIONS - 1] + [annotation("error", "more failures", "%d more not shown" % extra)]
    return out


def main(argv):
    if len(argv) != 3:
        print(__doc__)
        return 2
    try:
        text = open(argv[2], encoding="utf-8", errors="replace").read()
    except OSError as e:
        text = "cannot read the log: %s" % e
    for a in annotations_for(argv[1], text):
        print(a)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
