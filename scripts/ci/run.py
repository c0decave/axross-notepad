#!/usr/bin/env python3
"""Run a step's command, keep its output in a file, and on failure print annotations for it.

    run.py KIND [--advisory] -- COMMAND [ARGS...]

With --advisory a failure is reported as a warning annotation and the step still succeeds (for a
check that cannot be exact on every machine, like pictures rendered by software).

The output is shown as it comes (the job log is unchanged); the exit status is the command's.
The log of KIND is written to $RUNNER_TEMP (or the temp folder) as ci-KIND.log.
"""
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import annotate  # noqa: E402


def main(argv):
    # (a Windows runner's console would otherwise choke on the characters of rustc's messages)
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    args = argv[2:]
    advisory = bool(args) and args[0] == "--advisory"
    if advisory:
        args = args[1:]
    if len(argv) < 4 or not args or args[0] != "--" or len(args) < 2:
        print(__doc__)
        return 2
    kind, cmd = argv[1], args[1:]
    log = os.path.join(os.environ.get("RUNNER_TEMP") or tempfile.gettempdir(), "ci-%s.log" % kind)
    with open(log, "w", encoding="utf-8", errors="replace") as f:
        try:
            p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", bufsize=1)
        except OSError as e:
            f.write("cannot start %s: %s\n" % (cmd[0], e))
            print("cannot start %s: %s" % (cmd[0], e))
            code = 127
        else:
            for line in p.stdout:
                sys.stdout.write(line)
                f.write(line)
            code = p.wait()
    if code != 0:
        print("\n%s failed with status %d; annotations:" % (kind, code))
        sys.stdout.flush()
        for a in annotate.annotations_for(kind, open(log, encoding="utf-8", errors="replace").read()):
            print(a.replace("::error ", "::warning ", 1) if advisory else a)
        sys.stdout.flush()
        if advisory:
            print("(advisory: the step does not fail)")
            return 0
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv))
