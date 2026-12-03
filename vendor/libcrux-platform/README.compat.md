# Rust 1.93 compatibility patch

This is the complete published `libcrux-platform` **0.0.4** crate, with a local
source compatibility patch for the workspace's pinned Rust 1.93.0 compiler.

## Upstream provenance and license

- Repository: <https://github.com/cryspen/libcrux>
- Upstream commit: `42d68bd49b244b09bd02626c6ffa95e54dc64f91`
- Upstream path: `crates/sys/platform`
- Crates.io archive: `libcrux-platform-0.0.4.crate`
- Archive SHA-256 (also the original workspace lockfile checksum):
  `8bf8bee8c35d34867a3762d6ee7b74e8523a882855c3cfce30484e9554342206`

The upstream manifests, README, changelog, lockfile, source files, and VCS
metadata are retained. Upstream declares `Apache-2.0` in `Cargo.toml` but the
published crate does not include a license file. `LICENSE-APACHE` supplies the
standard Apache License 2.0 text. This note and that license copy are additions.

## Patch scope

Only three upstream source expressions in `src/x86.rs` change: `__cpuid(0)`,
`__cpuid(1)`, and `__cpuid_count(7, 0)` are enclosed in explicit `unsafe` blocks,
with `SAFETY` comments. Rust 1.93.0 declares these intrinsics unsafe and otherwise
rejects the unmodified calls with E0133.

These calls read CPU identification registers on the existing x86/x86_64 path.
The existing `init` guard excludes SGX; the existing maximum-leaf checks guard
leaves 1 and 7. CPU feature decisions, atomic publication, and the OSXSAVE guard
around XGETBV remain unchanged. The patch does not alter any cryptographic
algorithm, key derivation, address format, or serialized data.

Keeping version 0.0.4 retains its upstream fixes for concurrent feature
detection and AVX OS-state checks (see `CHANGELOG.md`). Downgrading a cryptographic
dependency or changing the workspace compiler would expand the change beyond
this compile error. The root `[patch.crates-io]` selects this local 0.0.4 source;
dependencies that require the separate 0.0.3 version are unaffected.
