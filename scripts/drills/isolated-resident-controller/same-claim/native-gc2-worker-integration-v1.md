# Existing-P2 GC2 funded-worker integration (preparation only)

Source commit: `a614342e3e1f9f6b894407ab6ae8c76de5f4040a`. No runtime, native CLI, RPC, signing, submission, key reading or protocol change was performed for this artifact. The module remains subject to independent review and a separately reviewed controller/scope extension.

## Immutable deliverable

- Module: `native_gc2_worker_packets_v1.py`, SHA256 `f8a89a71574140d29c269c32cebf31dfb320e694a49a9a5b0951843e6203008a`, 410 lines.
- Native source pins: `native-gc2-worker-source-pins-v2.json`, SHA256 `f649bf5a1b240e0578271cf0bc27efa94c23e56c02d144d022e89d10fb31f398`, 39 files checked against immutable Git blobs and the frozen source.
- Offline review: `native-gc2-worker-offline-review-v2.json`, SHA256 `ae96c75a312853b76d2734e6a4ddb1eb9036578005dab4694c8a420dea4a5eb4`, 67 checks passed. Public synthetic signatures are not cryptographic proofs.
- Final static review: `native-gc2-worker-final-static-review-v1.json`, SHA256 `a38c7f3def5cc94c4439cd4c68ce1bee5c1b944431b9162f4ebbd9d1208e3b7b`. The only change after the 67 checks was the immutable source-pin path/hash, adding the exact native template/relay/acceptance call sites.

All paths in this note are relative to `/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`, except Rust paths, which are relative to the frozen integration source.

## Scope and public inputs

Extend a new scope with `gc2Contracts = {slot: source_contract(authenticated_rows, reservation)}`. Preserve the existing TB1 scope and its exact 61 routes; do not mutate an already pinned scope. Each GC2 contract is an actual funded PLAN6/DEAL2 reservation. The contract decoder requires its pending funding, PLAN authorization, DEAL authorization and original conditional booking rows. It checks the grant/policy hashes, all seven original stage windows and sponsor binding. The proof header commits its parent state; it does not prove current-tip poststate. The selected-turn native status supplies the latter current context.

The prepared operational route is one sponsor on node 2. `same_claim_role_preparation.py::stage_workers` appends exactly 165 entries to `node-2/journal/common-fees-next.json`, with `assignment = slot`, `outpoint = gc2-reservation`, and the retained maximum fee. The separately funded `gc2-panel-c1.packet` uses an ordinary explicit input and is outside this module. The actual install-review, complete fee-plan bytes, sponsor address/script, worker output paths and runtime ancestry must be pinned by the new scope. None existed for an actual attempt during this preparation.

An entry has `assignment`, `packet`, `outpoint`, `maximumFeeSompi`. A group supplies `journal`, `payerAddress`, `payerScriptPublicKey` and the exact installed route authority. `verify_journal` requires the fresh native UTXO entries in the transaction's original input order. It checks each source owner, one change output, the native effective fee cap, original input intent, funded-action intent/signature checksum, legacy signature record and per-input packet digest. It never regenerates or resigns a transaction.

The caller supplies the existing observation shape: checkpoint with block/parent/blue/DAA/genesis/params/schedule/PALW commitment, four actual template clocks, four raw native templates, selectedTransactions, mempool fee records, and exact public protected-file inventory. The module computes native IDs when raw templates omit cached IDs and rejects inconsistent provided IDs.

## APIs and controller sequencing

1. `validate_source(candidateValue, wire)` binds the module's native owners to the candidate manifest.
2. `source_contract(rows, reservation)` derives immutable public contract JSON. `packet_names()` returns the exact 165 route names.
3. For each known pending transaction, resolve its exact installed slot/name route; call `inspect(tx, entry, scope, candidateClock)`, then `payer_coins(...)` and `verify_journal(...)`. Unknown routes or changed/missing retained records hold the operation. Deferred packets retain their original bytes; they need not yet satisfy the current selected stage.
4. Only for a carrier selected by all four identical actual templates, call `verify(c, observed, tx, entry, group, packet, wire, callbacks)`. It repeats exact source/contract/journal checks, matches the actual current-tip conditional status and candidate coordinates, and requires exact native-template body membership on all four nodes.
5. Pace through the existing ordinary bounded controller. Match the actual selected child body and clock to the reviewed template and retain the usual unique ordinary acceptance proof.
6. After a later authenticated parent-state proof exposes the result, call `accepted_payment(rows, tx, packet, contract, sourceBlock, wire)`. Then independently bind its source and acceptance blocks to all four selected histories, compare both header clocks, compare exact source signed transaction bytes and the returned fee with the pre-source journal fee, and require ordinary transaction acceptance at the reported acceptance block.

The accepted-payment result alone is not proof of Final, award, maturity, MOE3 or POSITION. Those remain separate same-Claim goals.

## Callback contract

`native_four(c, head, method, args)` returns four identical raw replies for the exact current source. Existing permitted methods used by this module are `getUtxosByAddresses` and `getPalwFenceSchedule` with view `gc2-conditional-status-v6` and key `TIP/RESERVATION/ACTUAL_NEXT_BLUE/ACTUAL_NEXT_DAA`.

`public_rows(c, head)` returns `{rows, fourProofs, checkpoint, committedState, proofReference?}`. It must use the pinned native state-preimage and canonical auxiliary-root decoder independently on all four raw proofs. `committedState` must be exactly `{point: head.parent, root: head.palwCommitment, committedBy: head.block}`. Comparing headers alone is insufficient.

The module does not need an invented public packet-preview RPC. Internal native `palw_gc2_stage_funding_v1` and publication payload methods are not public RPCs. `gc2-selected-funding-v6` is a pre-DEAL review and is deliberately not used after funding.

## Why actual templates are required

`consensus/src/pipeline/virtual_processor/private_tb1_close.rs::set_tb1_heartbeat_marker` constructs the GC2 marker from `prepare_candidate_gc2_stage(..., require_marker=false)` when ordinary template extraData is empty. The controller must preserve `extraData=[]`. `processor/template.rs` selects a single native conditional GC2 service according to actual stage ownership; known deferred carriers remain pending. `processor.rs::check_gc2_relay_lock` calls native `relay_funded_stage` for reserved fee sources. `processor/palw_candidate_v3.rs` repeats the full candidate check with the required marker and validates the stage transfer. Thus conditional status alone is never treated as payload admission.

Actual paid progress is committed in `gc2/dealer-stage-payment/v3/{txid}` plus its `gc2/dealer-publication-event/v1/{event}` and applicable milestone row. The helper matches native TransactionHash64, profile, slot, reservation, budget, source/acceptance contexts, stage/unit/fee, original round and exact event identity. Body inclusion without these native rows is not paid progress.

## Framing and routing

| Native family | Route | Stage |
|---|---|---:|
| `TB1VSP01` complaint/reveal/consistent | `gc2-vss-{dealer}-{sender}-{phase}-{destination}.packet` | 0/1/2 |
| `TB1RDY01` | `gc2-ready-{dealer}-{sender}.packet` | 3 |
| `GC2PREP1` | `gc2-preparation.packet` | 4 |
| `GC2CLS01` | `gc2-close.packet` | 4 |
| `GC2FRZ01` | `gc2-consent.packet` | 4 |
| `TB1REL01` | `gc2-batch.packet` | 5 |
| `GC2CRT01` | `gc2-certificate.packet` | 6 |

The fixed reference slot is bytes 8..72. VSS round is 8..72, dealer 136..140 BE, sender 140..144 BE, phase 144, destination 145..149 BE for phases 0/1 (zero for phase 2). Ready round is 12..76, dealer 76..80 BE, sender 80..84 BE. Consent round is 138..202. Release-batch first round is 20..84; full exact parsing still follows. Resolve the round uniquely against scoped contract roundRef, then use the exact installed slot/name entry. These offsets are routing hints only; `inspect` performs the complete bounded framing validation.

The native wire owners are the pinned `palw_tb1` ready/VSS/release/GC2-consent modules; state and paid owners are the pinned `gc2_dealer_*` modules. Journal authority is `kaspad/src/palw_tb1_holder/successor_exchange/funding.rs` and `funding/action_journal.rs`. Native release/consent files, including the native hashed long filename convention, must match the current protected public inventory exactly.
