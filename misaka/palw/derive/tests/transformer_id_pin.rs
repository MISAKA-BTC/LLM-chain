//! **The nine `transformer_id`s, pinned — because otherwise they move in silence.**
//!
//! ADR-0078 Decision 3 makes a transformer's manifest carry "the build's source-tree hash", so
//! that `transformer_id` names the code. `build.rs` computes that hash over **every non-dot file
//! under `src/`, bytes and all** — `#[cfg(test)]` modules, doc comments and message strings
//! included (see `src/source_tree.rs`, which is the one spelling of the walk). Every manifest
//! quotes it. So:
//!
//! > **A single byte changed anywhere under `misaka/palw/derive/src/` moves ALL NINE
//! > `transformer_id`s at once.**
//!
//! That is correct and deliberate — Decision 3's whole point is that the id names the code — but
//! before this file the move was *invisible*. Measured on this branch, adding one doc comment and
//! rewording one error string moved every id:
//!
//! ```text
//!   source_tree  50ffcd18…  →  d2419027…
//!   scene/glb/v1 11ee2900…  →  17f041cd…        music/smf/v1 9067320c…  →  24be3094…
//!   cad/stl/v1   ccbbc7e5…  →  cde32f30…        …and the other five, likewise
//! ```
//!
//! …and **not one test went red, and no golden moved.** The corpus goldens pin `dsl_hash` and
//! `artifact_hash`, and neither is a function of `transformer_id`; all 43 reproduced exactly. A
//! grep of the tree for any of the eight id hexes finds nothing — they are computed at build time
//! and stored nowhere.
//!
//! # Why silence is the problem
//!
//! A derivation on chain carries `transformer_id`, and ADR-0078 Decision 5's promise is that a
//! consumer can re-run the named transformer and check `artifact_hash`. A consumer does that
//! through `registry::transformer_by_id`. So once a derivation exists on a public chain, a routine
//! comment fix in this crate makes every published derivation resolve to nothing — a
//! `DeriveError::UnknownTransformer` for every verifier holding the new build — while the whole
//! test suite stays green. The failure would appear as "verification is broken" long after the
//! commit that caused it, which is the shape of defect this repository keeps re-recording.
//!
//! # What this file does, and what it does NOT
//!
//! It makes the move LOUD. It does not forbid it: an id move is legitimate, and before the first
//! relaunch that publishes a derivation it is nearly free. Re-pinning is a normal act — it just
//! has to be a decided one.
//!
//! **When this test fails**, the id set moved. Decide which case you are in:
//!
//!   * *You changed the transformer's behaviour, its bounds, or its manifest.* The move is the
//!     rule working. Re-pin, and say in the commit message which ids moved.
//!   * *You changed a comment, a test, or a message.* The move is a side effect. It is still
//!     harmless **only while no derivation naming an old id exists on a chain you care about**.
//!     Before a relaunch: re-pin and move on. After one: the old build's ids must stay resolvable,
//!     or you are stranding published derivations — that is a deploy-order decision, not an edit.
//!
//! Re-pin by running `cargo run -p misaka-palw-derive --bin palw-derive -- drill --report r.json`
//! and copying `transformers[].transformer_id` and `source_tree_sha256` from it, or by reading the
//! values out of this test's own failure message. This pin is local to this crate; it is unrelated
//! to the consensus fingerprint pins and must not be re-pinned together with them.

#![allow(warnings)]
use misaka_palw_derive::{SOURCE_TREE_SHA256_HEX, ids::transformer_id, registry};

/// The source-tree hash every manifest quotes.
///
/// **Moved 2026-09-24, from `fa80f768…` (ea2fd48e) — twice, and only the second was decided.**
/// 7681c203 added the fifth family's arm to `rendered_output_hash_for_family` in `src/derive.rs`
/// (`Qwen36V6` renders as `Qwen36`) and one assertion beside it, which moved the tree to
/// `7025691a…` and every id with it, and re-pinned nothing: this test has been red since. The
/// testnet-12 regenesis then moved `derive.rs`, `lib.rs`, `registry.rs` and `bin/palw-derive.rs`
/// again, on purpose (ADR-0152 v3.1 post-edit 4: `output_root` under the network's rule, core's
/// `CoreV1` on testnet-12; `--network` refusals for an unshipped suffix and for a network the job
/// context contradicts), and the pin below is that tree. No manifest field but the tree moved in
/// either step, so no transformer's behaviour or bounds did. `7025691a…` is not kept resolvable:
/// the only chain that ran it is the testnet-12 the regenesis replaces. `fa80f768…` is, because
/// testnet-11's 13520042 release shipped it — see `transformer_id_prior_tree.rs`.
///
/// **Moved 2026-10-28, from `4ada6cd1…`.** rustfmt of `src/` moved the source-tree hash and
/// therefore every transformer id. The corpus goldens (`dsl_hash`, `artifact_hash`) did not move,
/// and no manifest field but the tree did.
///
/// The isolated runner still executes the same Shanghai bytecode. Splitting
/// its dependencies from the client changed the source hash for all nine
/// manifests. RC7 ids are checked separately in transformer_id_prior_tree.
const SOURCE_TREE: &str = "847ed7dd65d7783b34e125652b75f204c01dc8aec1f67188a2a82eb663aa86d3";

/// `(transformer name, transformer_id)` for every transformer this build registers.
const PINNED: &[(&str, &str)] = &[
    (
        "cad/stl/v1",
        "ddb62c0490c54dc0572d6462b3fc15b6a20fe320dff62a4b70426805cc9ff62b9b7bcde29ded84dbb1b04ac023704d6b1dd7f07121583cf53557adfce1ed24b3",
    ),
    (
        "code/evm/v1",
        "62dee5d758915e0bc9980dd3433b96aa54c68ed914c8933d66e8229f877adecd5f8ea8c4b8f752a78673ee5f193b162d9215c84905cc53c23e86f4627afe5f32",
    ),
    (
        "contract/evm/v1",
        "b56ac4ba7509b6ae7570c29833beebaf4c84961384672717d695cee8789176f3e71a6d6ffa7c4dd1d82e58d1225c0216117d0b04c75b603dceeb631a868c3f43",
    ),
    (
        "image/png/v1",
        "3480461350a15363cd182ba05a66ce5b2b6fcc5744570178d0d37c9e7164ed098ff1771197cd2aa5c91bd6e061985113f374b3c76175163c6b8e91c8a9d2ff00",
    ),
    (
        "json/canonical/v1",
        "a0fec3bcb04a30f3595e3e9893d114435c1da2bd762e7b262101f7f3d761ef4f64fc053f9008e85ae51d13a51dbe2f74ca18ef06e90da6ad4726f8ff9b624b1f",
    ),
    (
        "map/mmap/v1",
        "003587fa05985c09dfe42e3e26d37c3395dbb756559ef4a28043d1e2c9c9cf1c72fc25e84946f59da8e4346b843d422b8dab0960a7bade4da1d64910de615e23",
    ),
    (
        "music/smf/v1",
        "274332739669277e66696301b37e048fdf58489267905ee0a7d519c2038209b365ccfdb935c824f8aa5e4acb7b964d190a0c7b20210a2bd61b526146c7c52b8b",
    ),
    (
        "scene/glb/v1",
        "0d4e2545754df5b283034ccb01750f2973cb13f4a662061d00dfdbc9ef9e7163e159e24a199e244a7970d41f2f9b96daeac2eab0280d42cc974458596a004429",
    ),
    (
        "simulation/trace/v1",
        "0ff6b665685a59fafda884dd00237922e48ce1f4d0b053a2cec571f00baabe3f38082928887276e544cbdb18fe475a6e6c273ea8b3b31360b9258dbc87faba87",
    ),
];

fn actual() -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = registry::transformer_names()
        .into_iter()
        .map(|(name, _, _)| {
            let m = registry::transformer_by_name(name).expect("just enumerated").manifest();
            (name.to_string(), faster_hex::hex_string(transformer_id(&m).as_byte_slice()))
        })
        .collect();
    rows.sort();
    rows
}

/// **The pin.** Every registered transformer's id is the one this build was reviewed with.
#[test]
fn the_transformer_ids_are_the_ones_this_build_was_pinned_with() {
    let got = actual();
    let want: Vec<(String, String)> = PINNED.iter().map(|(n, i)| (n.to_string(), i.to_string())).collect();
    if got != want {
        let mut report = String::new();
        report.push_str(&format!("\n  source_tree_sha256\n    pinned {SOURCE_TREE}\n    actual {SOURCE_TREE_SHA256_HEX}\n"));
        report.push_str("\n  the pin, as it should now read:\n");
        for (name, id) in &got {
            report.push_str(&format!("    (\"{name}\", \"{id}\"),\n"));
        }
        panic!(
            "ADR-0078 Decision 3: the transformer id set moved.\n\
             Every id is a function of `source_tree_sha256`, which covers EVERY byte under `misaka/palw/derive/src/` \
             — a comment or a test is enough. Nothing else in the tree pins these, and the corpus goldens do NOT \
             catch the move (they pin dsl_hash and artifact_hash, neither of which depends on transformer_id).\n\n\
             Decide before you re-pin: a derivation already published on a chain names an OLD id, and a build that \
             cannot resolve it cannot verify it (ADR-0078 Decision 5). Before a relaunch this is nearly free; after \
             one it is a deploy-order decision. See this file's header.{report}"
        );
    }
    assert_eq!(SOURCE_TREE_SHA256_HEX, SOURCE_TREE, "the source-tree hash moved but every id matched: that cannot happen");
}

/// The pin covers the whole registry — a tenth transformer must be pinned, not merely appear.
#[test]
fn the_pin_covers_every_registered_transformer() {
    assert_eq!(
        actual().len(),
        PINNED.len(),
        "this build registers {} transformers and the pin lists {}: a transformer that is not pinned is one whose id \
         can move without anybody noticing, which is the whole thing this file exists to prevent",
        actual().len(),
        PINNED.len()
    );
}

/// The manifest bounds SA-2 declares are in the id's preimage, so a loosened bound cannot keep the
/// pinned id. Stated here as well as in `ids.rs` because this is the file a reader lands on when
/// the pin fires, and "did somebody widen a ceiling?" is the first question worth asking.
#[test]
fn every_pinned_transformer_still_declares_the_three_sa2_ceilings() {
    for (name, _) in PINNED {
        let m = registry::transformer_by_name(name).unwrap_or_else(|| panic!("{name} is pinned but not registered")).manifest();
        assert!(misaka_palw_derive::check_declared_bounds(&m).is_ok(), "{name} ships a zero ceiling (ADR-0078 SA-2)");
    }
}
