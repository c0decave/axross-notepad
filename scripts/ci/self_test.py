#!/usr/bin/env python3
"""A packaged program says it runs here: python3 -I scripts/ci/self_test.py PROGRAM VERSION

Runs `PROGRAM --self-test` with pipes (a Windows GUI program writes to them as to a console) and wants exactly
"axross-notepad VERSION ok" and exit status 0. The program answers so only when syntax highlighting works from
this very file: it starts itself as the highlighting helper and looks at the colours.
"""
import os
import subprocess
import sys


def main(argv):
    if len(argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    program, version = os.path.abspath(argv[1]), argv[2]
    env = {k: v for k, v in os.environ.items() if k != "AXN_HIGHLIGHT_HELPER"}
    try:
        out = subprocess.run([program, "--self-test"], capture_output=True, timeout=120, env=env, check=False)
    except (OSError, subprocess.TimeoutExpired) as e:
        print(f"::error::{program}: {e}")
        return 1
    said = out.stdout.decode("utf-8", "replace").strip()
    want = f"axross-notepad {version} ok"
    if out.returncode != 0 or said != want:
        print(f"::error::{program}: exit {out.returncode}, said {said!r}, wanted {want!r}; "
              f"{out.stderr.decode('utf-8', 'replace')[-500:]}")
        return 1
    print(f"{program}: {said}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
