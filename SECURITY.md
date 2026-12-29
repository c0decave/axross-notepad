# Security policy

## Supported versions

Only the latest release gets security fixes.

## Reporting a vulnerability

Please use GitHub's private reporting: the repository's **Security** tab, **Report a vulnerability**
(<https://github.com/c0decave/axross-notepad/security/advisories/new>). Do not open a public issue for anything that
can be exploited. Say which version (`axross-notepad --version`) and system, how to reproduce it and what an attacker
gains.

## What the program trusts and does not

- **Files you open** are untrusted data: the syntax grammars (C code) run in a separate helper process (this same
  program) with a memory limit, so a crash there leaves the editor and your text alone.
- **The network** is used only for updates, only after you choose it: https to GitHub, a release is taken only with a
  valid Ed25519 signature of its SHA-256 sums by the key built into the program.
- **Unsaved text** stays on your machine, in the state folder of your user (mode 0700 on Unix).
- The **program's own user** is trusted: someone who can write your files or the program's folder can do anything the
  program can.
