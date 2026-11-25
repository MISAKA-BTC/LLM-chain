# P200 TFO3 local devnet

Run these commands from the repository root. Full mode uses the P200 private factory,
native PoW, three owned loopback nodes and eight distinct seat keys. The first
node mines heartbeats, the second owns the Studio producer, and the third owns
the registrant. Each node also services verifier seats.

## Inputs

Put the pinned SmolLM2-135M TIR artifact and tokenizer in a directory as
`model.palwtir` and `tokenizer.json`. The reference descriptor, registration
inputs, measured replay budget and P200 policy are in
`scripts/drills/profiles/tfo3/`. The model checksums are in `model-sha256.json`.

Build the repository tools from its root:

```sh
cargo build --locked --release -p kaspad --features private-integration-clock --bin misaka-rfc12-private-node
cargo build --locked --release -p misaka-cli --bin misaka
cargo build --locked --release -p misaka-palw-remote --bin palw-evidence
cargo build --locked --release -p misaka-palw-sdk --bin palw-class --bin palw-protected-material --bin palw-tir-fp-worker
cargo build --locked --release -p misaka-palw-gateway --bin misaka-palw-gateway --bin misaka-palw-fp-rail --example protected_capital_assignment
cargo build --locked --release -p kaspa-consensus-core --example protected-receipt-observe --example protected_studio_draw
```

Use MISAKA-Studio main revision `c9257516b23b14527ef9cef06af143756a422e8f`.
In that checkout run `cargo build --locked --release -p misaka-studio-runtime --bin misaka-studiod`.
Put its executable on PATH or in the same `--bin-dir`. The runner sends the prompt
to the local Studio mining queue. Its gateway starts the pinned TIR worker and its
rail signs and submits the resulting protected carrier. The job, gateway identity,
gateway health, anchor and submission are retained under `studio-queue/`. The doctor looks for both Cargo examples under `--bin-dir/examples`.
Keep test keys, bootstrap logs, DBs and inference material inside the private working directory.

## Fresh start and monitoring

```sh
./scripts/palw-devnet doctor --models ./models --bin-dir ./target/release
./scripts/palw-devnet up --models ./models --bin-dir ./target/release
```

The default home is `.palw-devnet/tfo3`. Set `--home` on all commands to select
another directory. Use `--port-base` when the default loopback ports are busy.
`up` runs in the foreground and creates a fresh salted genesis on first use.
`init` exports the environment without launching services. It accepts an empty home or one containing only Fast test results. Binary and input hashes, seats, genesis, domain and consensus identity
are recorded in `environment.json`. On subsequent starts the owner checks the
inputs and reopens the existing databases. An interrupted signed registration
may require the specific checkpoint options in `protected_private_registration_run.py`.

To mine the pinned Studio model from genesis, create a fresh home with an explicit profile selection.

```sh
./scripts/palw-devnet init --short-award --home .palw-devnet/studio-short --models ./models --bin-dir ./target/release
./scripts/palw-devnet up --home .palw-devnet/studio-short
```

Fresh S3 homes use 16,000,000 times the original base slash price per normalized PWU, charged to the executor’s available bond capital at claim acceptance. The provisional export allowance is 25% of the claim’s own collateral reservation. The separate receipt-rights reserve contributes to the admission hold only. G2 uses the same funding schedule with the original heartbeat, receipt difficulty and periods. Existing S2 and G1 ledgers retain their original prices.

S3 requires a 12-bit native heartbeat PoW and fixes the receipt target at genesis to the ordinary compute-priced target multiplied by 16,384, capped at one quarter of the maximum ticket value. The native draw still uses the claim, beacon and quantum index. Use `--genesis-model` in place of `--short-award` and a separate fresh home for the P200 receipt difficulty. Both profiles commit the SmolLM2 class and tokenizer declaration at DAA 0. They publish its layout and container binding, register the tokenizer inventory and query the native Studio workload price. When all three peers can already price the genesis job, Studio can proceed immediately. If allocation is needed, the executor signs its capital assignment on chain. Each profile has its own genesis salt prefix.

For the S3 run above, use the same home in the second terminal.

```sh
devnet_home=.palw-devnet/studio-short
./scripts/palw-devnet doctor --online --home "$devnet_home"
./scripts/palw-devnet test award --mode full --home "$devnet_home" --prompt 'Continue the sequence: two, three,'
./scripts/palw-devnet diagnose --home "$devnet_home" --claim "$CLAIM"
./scripts/palw-devnet down --home "$devnet_home"
```

After Court participants have submitted their reservations and releases, the following read-only command matches their signed carrier transaction IDs to the selected accepting block and transaction ordinal on each live peer. The report also records the independent re-execution messages for that Studio claim. Supply a new output path. An exit code of 2 means the peers agreed but some submitted carriers were still absent.

```sh
python3 scripts/drills/palw_devnet_court_readback.py --home "$devnet_home" --output ./court-readback.json
```

The private heartbeat builder checks each template against its permitted parent and DAA.
During tokenizer registration it also requires the reserved signed control in that template.
Full requests one Studio job with at most one output token. The owner allows up to
60,000 clock steps per invocation and up to 432,000 seconds of stalled post-admission
progress per stage. Registration and inference use the fee and resource bounds in
the saved environment. A new Full run can end with every quantum unspent.

On a new network, the owner signs the first executor assignment to the registered
model using independent carrier funds. It retains the signed transaction,
submits it to the heartbeat builder, and advances normal blocks until three peers
report an effective assignment at the same tip. An existing allocation to another
model requires operator review. You can queue the Full award test during warmup.
It waits for registration and an effective assignment. The owner checks admission
prerequisites before invoking the Studio workflow and stores the readback in
`before-inference.json`. It also obtains the native price for the archived
17-token Studio workload on all peers. An exhausted per-model block opportunity
waits under the configured clock and time limits. Other pricing refusals end the
run with the native answer in `before-inference-price.json`. The gateway and
rail price the live job using its own token IDs and actual execution. Online doctor reads the native fence schedule,
model allocation, executor assignment, bond status and fee outputs at one tip.
Each required fence includes the observed DAA, native activation DAA and status.
A scheduled future fence reports `waiting-for-activation`.
Use `--databases DIR` to include persisted seat fee change outputs on an existing
run. `diagnose` returns the native claim detail on all peers after checking that
their selected state and applied PALW root agree. It also reads op 210's
versioned diagnostic when available and reports each peer's local failure
separately. Older binaries report `diagnosticAvailable: false`. `--config RUN_JSON` selects an existing P200 environment
for read-only checks.

`current` names the active or last run under the home. Its directory contains
the native node logs under `clock/`, funding transactions, registration and
Studio evidence as each stage completes. `down` requests cooperative shutdown
of the owning process. Re-run `up` with the same home to continue warmup.
Once the original claim has been admitted, `up` follows the saved Studio
job, signed carrier and original admission. If a validated receipt checkpoint
exists, it resumes the payout audit for that receipt.
After a clean stop, capture or restore the private environment:

```sh
./scripts/palw-devnet snapshot
./scripts/palw-devnet restore "$SNAPSHOT_ID"
./scripts/palw-devnet up
```

For a registered starting point, stop after the owner has written
`registration-result.json` and `tokenizer-registration-three-peer-readback.json`,
before the first Studio request. Use `./scripts/palw-devnet snapshot --registered`
and save the returned snapshot ID. This variant checks the three native registration
records and records the registration ID, terminal block and common registration
parent/root. Restore that ID at the same home, then run `up` and queue `test award`.
The owner checks the completed registration on the reopened peers before Studio.
The registration carriers and their fees are incurred only on the original run.

After a recorded ticket loss, keep that run's evidence. Restore the registered
snapshot, start the owner, and submit a distinct input, for example
`./scripts/palw-devnet test award --prompt 'What is basalt?'`. Each live run
queues one inference and records the exact submitted prompt.

To test a node-side fix on the same private protocol, keep both executables and
use `up --resume-node /absolute/path/to/rebuilt-private-node` at a stopped
checkpoint. Each successor records and checks the chosen executable's SHA-256.
For a Gateway pricing fix, restore the registered snapshot, then use
`up --resume-gateway /absolute/path/to/rebuilt-gateway` before queuing the new Studio job.
The run records the gateway path and SHA-256 in `studio-queue/gateway-build.json`.
A failed owner with a recorded exit can be replaced by a verified snapshot; its working directory remains in `previousHome`.
Startup also verifies the original inputs and the three nodes' genesis and
consensus identities. Changes to consensus parameters require a fresh genesis.

The snapshot ID is printed as JSON. Snapshot data lives in a private sibling
directory named `.<home-name>.snapshots`. Restore uses the original absolute
home so bootstrap paths, clock, evidence links and DB lineage continue to resolve.
It checks the copied tree, profile, genesis, consensus identity, signing domain,
external model inputs and executable hashes. It retains the previous home under
the reported `previousHome` path. Snapshots include local test signing keys.
Full-claim reorg and a fresh Full award are still pending verification.

A stopped isolated run with a rooted tokenizer Open can continue its existing reservation.
Run `scripts/palw-devnet up --home "$HOME_DIR"` again. The controller checks the signed
Open bytes, the selected parent, the received Parts and the remaining slots on all
three peers. It records these in `registration/active-open.json`. An outstanding
submission for the next slot must be reconciled with all three mempools first.
For the isolated genesis model the opener signs the registration objects and the
separate devnet treasury funds the transaction fees. Panel change can depend on
an unconfirmed transaction that cannot be selected in a Part's reserved block.

The November 24 S2 run paused at DAA 2575 under a 3.6 GB per-peer storage cap.
It resumed on the same databases with `KASPAD_STORAGE_CAP_BYTES=5500000000`
and `KASPAD_ROCKSDB_PRESET=hdd`. Allow room for all three databases, temporary
compaction files and snapshots.

### Original 24-bit heartbeat on Apple silicon

The private node accepts optional nonce candidates over a local directory.
For a G1 or G2 run, start the bounded Metal worker in another terminal with the same
directory. The node checks each candidate with its normal header verifier.

```sh
export MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR="$(mktemp -d)"
python3 scripts/drills/tfo3-heartbeat-metal/worker.py --dir "$MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR" \
  --seconds 28800 --hash-limit 2199023255552 --batch 1048576 &
scripts/palw-devnet up --home "$HOME_DIR"
```

The worker requires Apple's command-line developer tools and Metal. With no
`--dir` it benchmarks a fixed input. Each batch checks its first full digest
against the Python CPU implementation and checks each published 24-bit winner.
The November 24 fixed-input run checked 134,217,728 nonces in 4.34 seconds on
an M1 Max. A separate native Rust verification reproduced the winning digest
and nonce saved in the evidence directory.

## Reorganize the selected suffix of a settled award

Save a cold snapshot after the native owner reports `receipt-settled`. Run the
following command with unused loopback ports and a fresh output directory.

```sh
cargo build --locked -p kaspad --features private-integration-clock --example tfo3-consumed-receipt
python3 scripts/drills/palw_devnet_reorg.py --home "$HOME_DIR" --snapshot "$SNAPSHOT" \
  --consumed-validator target/debug/examples/tfo3-consumed-receipt \
  --port-base 55720 --output "$OUTPUT_DIR"
```

The drill opens disposable copies of the snapshot. One pair generates six
heartbeat blocks. A separate group of three selects two different heartbeat
blocks from the same parent. Only the first peer in the latter group receives
the competing branch over RPC. All three must report removal of the previous
tip and selection of the competing tip. Their PALW roots must match the root the first pair recorded by directly applying that branch. The first pair releases its temporary databases after recording the branch. The real
award precedes this fork. The reader checks its spent quantum and settled worker
outpoint on both branches, and compares the settlement anchor at the common selected tip. The native audit checks the original signed receipt against the selected spent state and records the exact duplicate-quantum rejection. `--registered-preflight` exercises transport and
fork selection on a registered pre-inference snapshot. The resulting report
has empty claim, spend and payment fields.

For an audited award with a saved three-peer payout checkpoint whose frontier
still precedes acceptance, pass `--pending-award` with the same consumed-receipt
validator. The drill checks the live unspent output against that checkpoint on
each branch, verifies that the frontier still lags acceptance, and checks that
native admission refuses a repeat spend of the same quantum. The report records
`mode: pending-award`. The reorg copies use the RocksDB preset logged by each
source peer when available. An explicit `KASPAD_ROCKSDB_PRESET` overrides it.
Pass `--award-audit "$AUDIT_DIR"` to reuse the original `check_consumed`
report and its `award-parent.borsh` and `award-applied.borsh`. The reader checks
the recorded lengths and SHA-256 values. The native validator reconstructs
the states and checks the receipt and payment child header commitments. Each
peer still supplies its current selected state over RPC.

## Fast fixtures

```sh
./scripts/palw-devnet test award --mode fast
./scripts/palw-devnet test draw --mode fast --bin-dir ./target/release
./scripts/palw-devnet test reject --mode fast
./scripts/palw-devnet test double-spend --mode fast
./scripts/palw-devnet test restart --mode fast
./scripts/palw-devnet test reorg --mode fast
```

The draw command uses `zstd` and the native `protected_studio_draw` reader to replay
the archived P200 Studio claim and compare its entire draw with the saved result.
Its expected result is 21 tickets and zero winners. The other commands run the native
`kaspa-consensus-core` receipt admission fixtures. To use
a previously built libtest executable, pass `--fast-binary PATH`. Results record
the scenario, command, test count, log and exit code under `HOME/fast/`.
A filter that executes zero tests fails. The restart and reorg commands use a shared receipt fixture. It serializes the spent state, reloads it against the committed root, refuses a duplicate spend, and reverts and reapplies the spend. The reorg command also checks rollback of the receipt pause row. Peer partition/reconnection is a separate Full test.

Offline or online prerequisite failures return 2. Native read or process
failures return 1. A Full run that records an elapsed unspent receipt window
returns 3. Full receipt success requires the native receipt audit and settlement observation. The receipt checkpoint links the three applied roots, the selected block observations, and the ordinary RPC responses from resubmitting the same selected body. The latter records resubmission after selection. A cooperative stop returns 0 to the down command.
