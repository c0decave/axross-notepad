# Releasing axross-notepad

Back to the [README](../README.md).

A release is built by CI and signed by the maintainer: the signing key never goes to CI, into a repository or into a
package. The program's update takes no release without a valid signature of its `SHA256SUMS` by the key pinned in the
program.

## The key (to be made before the first release)

`UPDATE_PUBLIC_KEY` in `crates/axross-notepad-update/src/lib.rs` is **still the all-zero placeholder** and
`release.toml` holds `REPLACE_WITH_THE_BASE64_PUBLIC_KEY`. Until both name the same real key, the program asks GitHub
nothing and `release.yml` stops at its first job (`scripts/ci/check_release_key.py`); `scripts/sign_release.py`
refuses as well.

1. On the maintainer's machine (Python 3.11+ with `cryptography`), outside every checkout, in a folder of mode 0700:

   ```sh
   python3 -I scripts/sign_release.py keygen --key PATH/axross-notepad-signing.pem --encrypt
   python3 -I scripts/sign_release.py pubkey --key PATH/axross-notepad-signing.pem
   ```

2. Put the printed Rust bytes into `UPDATE_PUBLIC_KEY`, the base64 into `release.toml` (`[keys] field_keys`); correct
   the two doc comments that say "placeholder" and this section. Back the private key up offline.
3. Rotating: pin the new key beside the old one in `TRUSTED_KEYS` and `field_keys`, release still signed with the old
   one, sign with the new one from the release after. A leaked key: say so in the notes and tell users to update by
   hand.

## Steps

1. On `main`: the version in `Cargo.toml` and `Cargo.lock`; in `CHANGELOG.md` the heading `## Unreleased (X.Y.Z)`
   becomes `## X.Y.Z - DATE`; the `<release>` date in the metainfo file; the READMEs' status line;
   `THIRD_PARTY_LICENSES.md` (`python3 -I scripts/third_party_licenses.py generate`) if the lock changed.
2. Gates: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings` (also
   `--target x86_64-pc-windows-gnu` and `aarch64-apple-darwin`); `cargo test --workspace`; `scripts/kit/kit_sync.py
   check`, `check_catalogs.py --strict`, `check_pins.py`, `no_telemetry.py`; the supply-chain gate and a look at the
   lock's diff against the last tag. CI green on `main`.
3. Tag `vX.Y.Z` and push the tag. `release.yml` checks tag, version, CHANGELOG, key and pins, runs ci.yml, builds
   Linux (AlmaLinux 9, glibc 2.34 floor; tar.gz and AppImage), macOS (universal; tar.gz and DMG) and Windows x64
   (GUI subsystem; zip), runs `--self-test` from every packaged file, writes `SHA256SUMS`, attests provenance and
   makes a **draft** release. Protect `v*` tags with a ruleset.
4. `python3 -I scripts/sign_release.py release vX.Y.Z --key PATH/axross-notepad-signing.pem` downloads the draft's
   sums, checks every file and its provenance, signs and uploads `SHA256SUMS.sig`. Look at the draft, then publish it
   (`--publish`, or `gh release edit vX.Y.Z --draft=false --latest`).
5. crates.io is the owner's decision (core, update, then the program).

Before the first real release, try by hand what only CI's machines or none have run: the window on Windows and macOS,
the DMG, the AppImage, and an update from a lower test version.

## Reproducibility

Pinned: the actions (by commit), the Rust toolchain, `rustup-init` and the AppImage tools (by SHA-256), every crate
(`Cargo.lock`, gated), the Linux build image (by digest; to move it, read the index digest with
`docker buildx imagetools inspect almalinux:9` and change `container:` in `release.yml`). Not pinned: the `dnf`
packages in that image, and archive timestamps; a rebuild is not bit-for-bit the same. The trust anchor is the signed
`SHA256SUMS` and the build provenance. The macOS programs are not signed by Apple and not notarised.
