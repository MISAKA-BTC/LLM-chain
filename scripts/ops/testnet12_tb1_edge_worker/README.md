# Isolated paid workers

## Existing two-Job contract

This package is an adapter for the ordinary SmolLM2 G5/G6 path on a private
eight-node network. It has no standalone launcher. The two JSON files are
unsigned test inputs for a fresh devnet only. They are ineligible for public
G1 recovery. Never reuse a diagnostic genesis, a spent authorization or a
previous parent start time.

* Use the private node's edge preview and recompute the service commitments
  and the plan ID. Screen recorded selected paths with calendar_check.timing.
  It projects earliest placement only. It grants no launch or signing authority.
* job_plan.derive checks the model geometry and fee limits. The latest possible
  Final in this projection uses the latest permissible EXEC close. The actual
  registration and its original deadline control each live Claim.
* Reconcile 49 receipts on the same selected history. The original protected
  set contains 128 ROLE and 46 sponsor outpoints. Track the rolling ROLE set
  independently. Recheck sponsor exclusions with the active SponsorAudit.
* worker_connection.connection builds the bridge and owner from verified
  inputs. paid_runtime.Runtime must be owned by the original parent with its
  independent single-use scope, request counter, fee monitor and shutdown guard.
  A simulated runtime constructor is insufficient evidence of a running worker.
* The parent still needs live strict source producer custody and fee exclusion,
  the setup wallet and model stages, deployment of the 12 workers, and receipt
  reconciliation through shutdown. A heartbeat-only topology cannot satisfy
  the producer check. Never edit recorded argv to claim a running producer.

Run the offline checks from the repository root with
`PYTHONPATH=scripts/ops:scripts/drills python3 -B -m unittest test_testnet12_tb1_edge_calendar test_testnet12_tb1_edge_worker`.

### Claim / G14 development checks before G5

Run from the repository root, without starting a chain or loading keys.

```sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B -m unittest \
  test_testnet12_tb1_edge_calendar \
  test_testnet12_tb1_edge_drive \
  test_testnet12_tb1_trial_pair \
  test_testnet12_tb1_trial_pass \
  test_testnet12_tb1_edge_worker
```

The synthetic G1/G2 and G5/G6 pairs use the same permit, transaction grouping,
delayed G14 and Final receipt checks. They exercise transport with synthetic
worker responses. They cannot demonstrate paid admission, LLM execution,
selected-seat replay, approval, or Final on a ledger.

For a fresh integrated trial, run `calendar_check.first_paid_window` with the
native job geometry, submission DAA and ordered service windows. Epoch zero
in the 316 DAA profile promotes at 12 + 2 × 720 = 1452. Preparation starts
at or after 1454. G4 closes by 1244 and G5 closes by 1560. G5 is the first
candidate in this schedule. The tool cannot authorize an earlier booking.
Keep the accepting child and every selected state until bind, including
empty children. The live checks re-read the actual allocation, assignment,
funding and committee before starting workers. Do not reuse an old grant.

### Checks before another long run

1. Run the fleet, permit, sponsor and paid worker tests together from the
   repository root. The mocked transport checks exercise a late sponsor,
   a disappearing journal, the original parent and a lost import epoch.
   Use the command below for the complete isolated Python regression set.
2. Before signing, check the actual producer volume with
   `testnet12_tb1_edge_source.check_retention`. The private build reserves
   the larger of 8 GiB and 50 times the number of full 1,000-byte units on
   the volume. Its observed SmolLM2 attempt requested 9,770,922 bytes.
   Keep the native per-attempt checks, concurrent holds and 12 GiB runtime
   stop. The launcher checks the producer directory again before restart.
3. Run `calendar_check.wall_projection` on a continuous series from one
   stopped trial. Budget for worker preparation, inference and G14 as
   additional work. Keep the original monotonic start through restarts.
4. On the accepting child of the new generation, distinguish a mandate,
   a consent, an atomic fee reservation, a signed funding transaction,
   relay, and selected acceptance. A ROLE-only sponsor has five entries.
   Both paid generations require thirteen. For a reviewed sponsor the
   isolated progress driver allows up to 80 seconds for preparation on
   the same parent and 10 seconds for relay from the first observation
   of the signed original. The outer session deadline remains binding.
   The normal ROLE freeze deadline takes precedence if cuts coincide.
   Each observed phase is diagnostic only. Never advance the private
   clock, issue an empty permit, replace an intent, or sign on timeout.
   Require the full original, the reviewed template, and the eight
   selected receipts before accounting for a payment.
5. Report the capital promotion, actual paid admission, selected replay,
   approval, Final, and generation 7 independently. Retain any partial
   journal. Start any approved retry on a fresh isolated genesis.

```sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B -m unittest \
  $(cd scripts/ops && ls test_testnet12_tb1_edge_*.py test_testnet12_tb1_trial_*.py | sed 's/\.py$//')
```

Before handing the funding plan to the worker, check both dedicated fee ceilings
independently. Unused model binding fees cannot increase the certificate ceiling.
Use the same six bootstrap caps and two close fees as the provider. An MSKPDV09
plan must state the shared three-request limit and the exact split fee ceiling
of its verified funding chain. Older MSKPDV02 inputs may omit those fields.
These checks precede consumption of the session approval. The live supervisor
still reconciles the journal, protected inputs and current UTXOs.

## Single Job on the private initial window

The explicit isolated-first-final-v1 plan is derived from one source. Its
approval binds one nonce, one quote, one miner, three eligible replayers,
one Final worker, one award worker and one provider. Only the selected
non-producer seat may approve. The parent checks the other six processes
before starting the miner. The original 3,000 s setup and 7,200 s total
limits and shared limit of three reward requests still apply.

The existing setup treasury still has 49 original outputs. Only 20 worker
outputs and one provider output are in the active set. Keep the remaining
21 non-bootstrap outputs protected. Fees and the selected Job reservation
are different checks. FeeGuard re-reads the active set twice at the same
parent. Neither read releases or consumes a coin. A changed parent, an
ambiguous owner, or a partial set seals the handoff before dispatch.
The private supervisor does not replace atomic validator admission.

SingleJobSession follows only the original assignment. Save a receipt after
each reconciled child. Match each receipt against the original approval and
the rechecked selected branch. Replaying the receipt does not authorize a
restart. Inspect the independent native replay and public nodes separately.
The existing pair plan and its approvals cannot start this session.

### Recheck a single accepted prefix

Use the absolute, canonical session path and an observer checkpoint whose
SHA256 was retained independently. For a G14 change, select the PANEL
checkpoint. Supply the original isolated Python environment.

```sh
python3 -B scripts/ops/testnet12_tb1_first_checkpoint.py "$SESSION" \
  --recheck "$PANEL_CHECKPOINT" --sha256 "$PANEL_SHA256" --check-worker
```

The command checks the observer inputs before reconciling the corresponding
worker record against the same plan, duty, signed group, Claim and accepting
children. It recomputes the acceptance batches from the retained bodies.
It reads no later stage. A successful check emits the original checkpoint
unchanged. Use the observer-only mode for Joint Ready. A receipt check does
not perform inference or establish payment.

### Preserve one stage for a targeted regression

For a private single Job, identify the actual accepting child from the selected
view and the worker's child hash. Use that child's observed Blue as a file index.
Do not add one to the inclusion score. Keep the destination outside the session.

```sh
python3 -B scripts/ops/testnet12_tb1_first_checkpoint.py "$SESSION" \
  --stage PANEL --child-blue "$ACCEPTING_BLUE" --save "$PANEL_BUNDLE"
python3 -B scripts/ops/testnet12_tb1_first_checkpoint.py "$SESSION" \
  --recheck "$PANEL_BUNDLE" --expect-stage PANEL --sha256 "$TRUSTED_BUNDLE_SHA256"
```

Retain the SHA256 printed by the first command independently. The bundle
binds the observer inputs and the exact worker record. JointReady omits
`--child-blue` and has no paid worker record. Select the last accepted stage
before the fault. Recheck the affected stage once its own receipt exists.
If the worker did not finish, replaying its predecessor only confirms the
inputs. Do not count a stored receipt as a fresh run, a current canonical
block, an approval to sign again, or a public result. Use the separate
continuity trial for handover evidence.
