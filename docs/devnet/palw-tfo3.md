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

Put the executables printed by `doctor` on PATH or in `--bin-dir`. Build
`misaka-rfc12-private-node` with the `private-integration-clock` feature.
Build the first-assignment signer with
`cargo build --release -p misaka-palw-gateway --example protected_capital_assignment`.
The doctor also looks for it under `--bin-dir/examples`.
Full mode also uses a compatible Studio daemon and the native receipt observer
from `scripts/drills/protected_receipt_observe.rs`. Keep test keys, bootstrap
logs, DBs and inference material inside the private working directory.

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

In a second terminal:

```sh
./scripts/palw-devnet doctor --online
./scripts/palw-devnet test award --mode full
./scripts/palw-devnet diagnose --claim "$CLAIM"
./scripts/palw-devnet down
```

On a new network, the owner signs the first executor assignment to the registered
model using independent carrier funds. It retains the signed transaction,
submits it to the heartbeat builder, and advances normal blocks until three peers
report an effective assignment at the same tip. An existing allocation to another
model requires operator review. Full award requests require completed registration. The owner checks admission
prerequisites before invoking the Studio workflow and stores the readback in
`before-inference.json`. Online doctor reads the native fence schedule,
model allocation, executor assignment, bond status and fee outputs at one tip.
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

The snapshot ID is printed as JSON. Snapshot data lives in a private sibling
directory named `.<home-name>.snapshots`. Restore uses the original absolute
home so bootstrap paths, clock, evidence links and DB lineage continue to resolve.
It checks the copied tree, profile, genesis, consensus identity, signing domain,
external model inputs and executable hashes. It retains the previous home under
the reported `previousHome` path. Snapshots include local test signing keys.
Full-claim reorg and a fresh Full award are still pending verification.

## Fast fixtures

```sh
./scripts/palw-devnet test award --mode fast
./scripts/palw-devnet test double-spend --mode fast
./scripts/palw-devnet test reorg --mode fast
```

These run the native `kaspa-consensus-core` receipt admission fixtures. To use
a previously built libtest executable, pass `--fast-binary PATH`. Results record
the scenario, command, test count, log and exit code under `HOME/fast/`.
A filter that executes zero tests fails. The fast reorg case covers rollback of
the receipt pause row. Peer partition/reconnection is a separate Full test.

Offline or online prerequisite failures return 2. Native read or process
failures return 1. A Full run that records an elapsed unspent receipt window
returns 3. Full receipt success requires the existing native receipt audit and
settlement observation. A cooperative stop returns 0 to the down command.
