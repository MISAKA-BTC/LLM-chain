# PALW-TIR runtime residency — an IR class's weights are read within a budget, in tiers read off its program

> **Design record and implementation (lane M2, branch `tir/residency`, 2026-10-01).** 旧ADR-0112 for
> every IR class: the generic executor (`misaka-palw-tir-exec`) gains a runtime residency, the SDK's
> IR lineage takes the node's residency policy, and `kaspad` reports and prices IR classes the way it
> reports and prices the Qwen3.6 mapping. **Node software throughout: no object, rule, fence,
> parameter or fingerprint moves.** A node holds an IR class's weights differently; it computes the
> same bytes (§6). Linked from RFC-0002 §7.

## 0. The sentence

**An IR class's weights are the same bytes on every machine that holds them; which of them are in
memory is the runtime's decision, made under a budget the operator states, never the kernel's. The
tiers are read off the class's PROGRAM — never off tensor names or model families: params every
forward reads whole are pinned, read once through the file descriptor and held; params a route
selects rows of (a mixture's experts) are held as rows under what the budget leaves, a route's rows
read together the moment its index is computed; params an input selects rows of (embeddings,
per-layer embeddings, n-gram and position tables) are read a row at a time and never held whole.
Nothing a kernel reads arrives through a page fault, because under a residency nothing is mapped.
The default budget is a fifth of the weights within what the host can spare; the floor — the pinned
set, one token's routed rows and one admission in flight — is the least it may be. A stated budget
below the floor is refused by name with its terms; a default below it leaves the class on the page
cache and says why.**

## 1. Why

旧ADR-0112 §1 measured the fleet: weights read through mapping faults arrive at 6–11 MB/s on the
fleet's virtio disks, against 845 MB/s for reads sized to a tensor — 12.8 GiB and three million major
faults a draw, twenty-minute draws — and even fully page-cached, owned buffers prefilled four times
faster. 旧ADR-0112 fixed it for the hand-written Qwen3.6 runtime (`Qwen36ResidencyV1`). The generic path
did not have it: `TirArtifactV1` bound every param instance IN PLACE from a read-only mapping
(`node/mapped.rs`), `ParamData` borrowed slices of it, and RFC-0004's composites bound the parent's
params from the parent's mapping. That is fine for today's small IR classes and fatal for the
mixtures, per-layer embeddings and n-gram tables the generic frontend now expresses: Qwen4-Exp
(Level B on `tir/generic`) is 125 B params, 6 B active, plus a 51 B n-gram table — about 210 GiB
converted. Through faults one replay would read ~116 GiB at 11 MB/s, about three hours; through
reads sized to rows, about two and a half minutes (§7).

**A second, separate fix found on the way:** every `TirExecutor::new` recomputed `[min, max]` of every
param instance (`TirParams::range`, for the refined plan) — a pass over the whole artifact per job,
through faults on a mapping. The ranges are now memoised per instance in `TirParams` (and a residency
supplies them from its open pass), so a node reads its weights' ranges once per artifact, not once
per run.

## 2. The tiers, read off the dataflow (`misaka/palw/tir/exec/src/tiers.rs`)

`TirTiersV1::of(program, rules)` is a pure function of the program and the node's
`TirTierRulesV1 { pin_below_bytes }` (default 1 MiB). Per param:

* **Row-addressed** when every use a forward makes of it is a `Gather { axis: 0, batch_dims: 0 }` of
  the param itself, or of an uncommitted, uncarried `Reshape` chain of it (`tir_row_sites_v1`). Such a
  gather reads whole rows of the gathered view `[rows, …]`, and a row of a row-major view of a
  contiguous tensor is a contiguous run of the param's elements — `unit` elements at `row × unit`, one
  positional read. This is how the lowerer writes a mixture's expert stacks (`[E, out, in]`, gathered
  by the route) and their per-(expert, row) scales (a flat `[E·rows]` reshaped to `[E, rows]` and
  gathered by the same route).
* **Routed** when some gather's index is computed from the weights — tainted by a param through the
  dataflow (`weight_taint_v1`: a fixpoint over nodes, the carries between occurrences, and states; a
  param taints, the token, the position, a const and an `Iota` do not). A `TopK` over router logits is
  the case.
* **Gathered** when every index is a function of the inputs alone — the token, the position, a
  history of tokens (an n-gram id kept in a `Hist` state of tokens is not tainted).
* **Pinned** otherwise, with the reason (`TirPinnedWhyV1`): a dense use (a `MatMul` or elementwise
  operand, an index, a committed, carried or logits view, any view but a row-major reshape); an
  instance under `pin_below_bytes` (an activation table of 65,536 `i16` codes, a per-token scale
  vector: rows not worth a read each, and a budget cannot notice them); a forward that reads at least
  as many rows as there are; views of different row shapes.

What the corpus says (`misaka/palw/tir/lower/tests/residency_tiers.rs` over every Hugging Face
fixture's lowered program, `tests/residency.rs`, `misaka/palw/sdk/tests/tir_residency.rs`): every
mixture routes its expert stacks and the scales gathered with them, and no dense model routes a stack;
every lowered model gathers its token embedding; Gemma-4's per-layer input table is gathered by the
token at every layer; the two-level RoPE tables are gathered by the position's
high and low bits; dense decoders and the recurrences route nothing; a tied unembedding makes the
embedding dense.

**The tiers move bytes, never values.** A served row is exactly the mapping's elements, and the
executor answers any read of a row-served instance that the tiers did not plan (a sink that asks
for every node's value) with the whole instance, read once and counted (`TirRowCountsV1::whole_reads`)
— so no committed byte depends on the classification being right. The tests assert the count stays
zero on every path the typed executor and the court take. (RFC-0004's evaluation executor runs the
reference interpreter, whose `ParamSource` asks for whole tensors: under a residency those are whole
reads, counted, of the instances the store serves by rows — §8.)

## 3. The budget and the floor

`TirResidencyArithmeticV1` (from the tiers alone, so a preflight prints it before a byte is
converted):

| term | definition |
| --- | --- |
| weights | every instance's bytes |
| pinned | every pinned instance |
| routed / token | Σ over routed instances of `min(rows, rows a forward reads) × row bytes` |
| in flight | the largest single admission — one route group's rows at one occurrence |
| **floor** | **pinned + routed / token + in flight** |
| fifth | ⌈weights / 5⌉ |
| routed capacity at budget `B` | `B − pinned − in flight` |

The policy is 旧ADR-0112's (`TirResidencyPolicyV1`, mapped one-to-one from the SDK's
`PalwWeightResidencyV1`): `PageCache` (`--palw-class-resident-bytes 0`: mapped, as before, kept for
comparison), `Bytes(b)` (stated), `FifthOfTheWeights` (the default where the host cannot be read),
`FifthWithin(spare)` (the default where it can). **A stated budget below the floor is refused** with
the floor and its three terms in the message; **a default below the floor declines** to the page cache
with `TirResidencyDeclinedV1 { budget, floor, fifth, weights, routed }` — nobody asked for a number
that cannot run. A class that routes nothing has a floor near its size, so its fifth is always under
it and it stays on the page cache by default, exactly as before (`kaspad` says so in an info line); a
class that routes and is declined is the case 旧ADR-0112 was written for, and `kaspad` warns. At the floor the routed cache holds exactly one token's routed rows, so a
forward never re-reads what it read earlier in the same forward; the in-flight term keeps a row a
gather is copying alive past an eviction inside the budget.

## 4. The store (`misaka/palw/tir/exec/src/node/residency.rs`)

* **Opening is one pass.** `TirWeightStoreV1::open` reads the pinned set in parallel (8 MiB reads at
  the device's queue depth) and then every byte of the file once, in inventory order, in chunks of
  whole leaves (32 MiB; the next chunk read while the last is hashed, a chunk's leaves hashed in
  parallel): the inventory root through the consensus leaf and frontier (equal to
  `palw_tir_inventory_root_v1`, tested), and each instance's `[min, max]`. `bytes_read` after open
  equals the weights' bytes exactly.
* **Routed rows** are an LRU keyed by `(param, layer, row)`, stamp-ordered (`O(log n)` a touch), under
  the routed capacity; an admission reads every missing row of a route group in parallel, off the lock.
  A row not held when its gather runs — evicted by another duty's forward — is read then ("late") and
  counted as a miss.
* **Gathered rows** use positional reads on a miss. Under streamed weight
  placement each authenticated store keeps up to 64 recently used rows,
  keyed by parameter, layer instance and row, in the space left after
  projection staging, projection cache, routed weights and composite pins.
  Its charge includes aligned row storage, row ownership and the index.
  New private composite weights can reclaim this space before allocation.
  The file generation is checked on reuse. The CLI reports cache charge,
  bytes served on hits and bytes actually read for gathers.
  [Repeated-token QF1 producer and verifier measurements](../../../evidence/palw/pgm1-qf1-runtime/gathered-row-cache.json)
  cover three identical input IDs under a 64 MiB weight budget.
* **Openings and trees** read pieces and chunks through the descriptor (`TirByteSourceV1`;
  `TirInventoryTreeV1::{open_with, operands_with, multiproof_with, from_leaves}`) — a court close never
  materialises an instance to open a 32 KiB leaf.
* **Nothing is mapped** under a residency (`TirArtifactV1::is_mapped() == false`): 旧ADR-0112 I-4 holds
  by construction.
* **Composites** (RFC-0004): one store per parent root in a process (`tir_weight_store_for_root_v1`),
  shared by every candidate of that parent — `TirArtifactV1::open_composite_over(parent, …)` takes the
  held parent's store, `open_composite` finds it by root. A candidate's adapter is pinned; a parent
  param the candidate's own program reads whole (or in another row shape) that the store serves by
  rows is pinned for that candidate alone (`own_pinned_bytes`), so no candidate read ever falls back.

## 5. The executor and the node

* **Executor** (`params.rs`, `rows.rs`, `exec.rs`): `TirParams::serve_rows` installs a `TirRowSourceV1`
  for the unbound instances; the `Gather` arm takes the row path when its data is a row-served
  param's view at the site `TirPlan::rows` recorded (`tir_row_sites_v1`, structural, so a plan holds it
  for every artifact); the first gather of a route group admits the whole group (旧ADR-0112 Decision 4).
  Indices are checked exactly as the whole-instance kernel checks them, before anything is read. A
  fused region that would read a row-served param whole runs on the generic kernels.
* **SDK** (`lineages/tir.rs`): `load` passes the node's policy; the summary line names the budget,
  its terms and how many tokens of routed rows it holds (or why the page cache decides);
  `tir_residency_stats_of`, `tir_residency_owner_stats_of`, `tir_residency_spent_of`.
* **kaspad** (`palw_backends.rs`): a default measured once is spent across IR holdings too; the load
  line prints an IR class's arithmetic (a declined default: a warning for a class that routes, an info
line for one that routes nothing); a resident IR holding
  prices its replays at its budget and takes nothing more from `MemAvailable` (`holding_replay_bytes_v1`,
  `incremental_replay_bytes_v1`); the draw's storage line and a new per-replay line (panel seats) print
  each held residency's bytes read, misses of lookups, gathered rows, evictions and holdings.
  `--palw-class-resident-bytes` and `palw_class_residency_v1` apply to IR classes unchanged.

## 6. Invariants and where they are held

| | invariant | tests |
| --- | --- | --- |
| I-1 | identity: a budgeted store computes the mapped one's committed rows, outputs, inventory root, leaves, openings, readiness material and court closes — at the floor, at a fifth, holding everything; and the reference evaluator's values on 6,000 random programs, the corpus and the goldens with every row-addressed param served | `residency_node.rs::a_budgeted_artifact_computes_what_the_mapped_one_does_at_the_floor_at_a_fifth_and_whole`, `residency.rs::the_row_path_computes_the_reference_on_*`, SDK `tir_residency.rs`, `improve_composite_node.rs` |
| I-2 | the routed rows held never pass the capacity between admissions; at the floor, one token's | `…evicts_reads_again_and_never_holds_more_than_it_leaves` |
| I-3 | a stated budget below the floor is refused with the floor and its terms; the floor opens | `a_stated_budget_below_the_floor_is_refused_by_name` |
| I-4 | nothing mapped under a residency; no served instance read whole on a node path | `is_mapped()`, `whole_reads == 0` in every identity test |
| I-5 | the policy's arithmetic: a fifth rounds up, `0` is the page cache | `the_residency_policy_arithmetic` |
| I-6 | the seam: the lineage takes the policy; composites share one store per parent root | `a_composite_candidate_shares_its_parents_store_*`, SDK composite test |
| I-7 | a default takes a fifth within what is spare and declines below the floor, never refused | `a_default_budget_is_a_fifth_within_what_is_spare_*` |

## 7. Numbers

**Measured (debug build, the 64-expert test mixture: 4 layers, 2 of 64 experts a token, 448 bytes an
expert across its four stacks; a 15-position job):**

| budget | routed capacity | lookups | hits | misses | evictions | routed bytes read |
| --- | --- | --- | --- | --- | --- | --- |
| the floor (14,976 B) | 3,584 B = one token | 480 | 32 | 448 | 416 | 50,176 |
| a fifth (25,191 B) | 13,799 B ≈ 3.9 tokens | 480 | 116 | 364 | 241 | 40,768 |
| everything | all experts | second run: all hits | | 0 new | 0 | 0 new |

Every run's capture, roots and leaves equal the mapped artifact's; `bytes_read − open = routed bytes
read + gathered bytes` on every run (every read is counted). The fleet measurement's tool is
`tir-exec-bench --container <path> --resident-bytes <n>` (the mapping's run without the flag); this
lane runs nothing on a fleet host.

**Real checkpoints, from their configs alone** (`misaka/palw/tir/lower/tests/residency_tiers.rs`:
each program lowered at its real shapes, no weight read; the node's rule; GiB; "replay" is a
4,097-forward canonical job — a 4,096-position context — at the cold expected union of its routes
plus its gathered rows, ESTIMATED at 845 MB/s):

| config | weights | pinned | routed (a token) | floor | a fifth | replay |
| --- | --- | --- | --- | --- | --- | --- |
| qwen3-30b-a3b | 28.96 | 1.28 | 27.09 (1.69) | 3.01 | 5.79, holds it | 27.1 GiB, 34 s |
| qwen3-next-80b-a3b | 75.20 | 2.01 | 72.61 (1.42) | 3.45 | 15.04, holds it | 72.6 GiB, 92 s |
| gpt-oss-20b | 20.15 | 1.28 | 17.80 (2.23) | 3.59 | 4.03, holds it | 17.8 GiB, 23 s |
| deepseek-v2-lite | 14.93 | 1.10 | 13.43 (1.26) | 2.41 | 2.99, holds it | 13.4 GiB, 17 s |
| qwen1.5-moe-a2.7b | 13.72 | 1.54 | 11.60 (0.77) | 2.35 | 2.74, holds it | 11.6 GiB, 15 s |
| olmoe-1b-7b | 6.59 | 0.38 | 6.02 (0.75) | 1.18 | 1.32, holds it | 6.0 GiB, 8 s |
| mixtral-8x7b | 43.72 | 1.48 | 42.00 (10.50) | 12.30 | 8.74, SHORT | 42.0 GiB, 53 s |
| granite-3.1-3b-a800m | 3.19 | 0.37 | 2.81 (0.56) | 0.95 | 0.64, SHORT | 2.8 GiB, 4 s |
| qwen2.5-7b (dense) | 7.72 | 6.70 | 0 | 6.70 | 1.54, SHORT | 0.03 GiB |

The ratio is a property of the mixture (旧ADR-0112 §8): routing few of many experts (8 of 128, 10 of
512) holds the floor inside a fifth; routing two of eight (Mixtral) or eight of forty (Granite) does
not, and those stay on the page cache by default unless a budget at least the floor is stated; a
dense model's floor is its size. At a long canonical job a replay touches nearly every expert once,
so it reads about the routed stacks: 34 s for Qwen3-30B-A3B at 845 MB/s, against about 44 minutes
at the fault rate (11 MB/s). Qwen4-Exp (Level B on `tir/generic`, ~210 GiB converted) is the same
arithmetic at its size: ~116 GiB a replay is ~2.5 min at 845 MB/s, ~4.1 min at 500 MB/s, against ~3 h
through faults. The registration preflight (`tir/residency-preflight`) prints these terms for any
model from its headers.

## 8. Candidates of one parent, weight-stationary (`misaka/palw/tir/exec/src/lockstep.rs`)

**The API.** `TirLockstepV1` steps several executors — a parent's composite candidates, over the one
store they share — a position at a time and an OCCURRENCE at a time: every member's layer `L`
before any member's layer `L + 1`. A layer's parent weights then serve the whole batch while they
are at hand: its pinned weights pass through the CPU's caches once instead of once per candidate, and
its routed rows are admitted once — the first member's admission reads them, the rest find them
held. Activations, states and adapters stay each member's own. The executor's step is cut at
occurrence boundaries (`begin_step`, `run_occurrences`, `end_step`: `step_opt` is exactly the three in
sequence), so each member computes what it computes stepped alone; `tir_lockstep_batch_v1` bounds a
batch by the routed capacity over one admission (every member's admission of a layer held at once)
and by each member's working memory within what the host spares.

**Measured** (debug, `residency_node.rs`): three candidates of the 64-expert test mixture over the
parent's store at its floor, ten positions on the same tokens — every member's commits and logits
equal to the member run alone; **102,144 bytes of routed rows read one candidate after another,
34,048 in lockstep**: a third, the batch size (one after another re-reads every token's experts once
per candidate; the batch reads them once). The candidates share the store's rows because a
candidate's tiers are read under its parent store's rules; each pins only its adapter and the
embedding its tied head reads whole.

**Why the RFC-0004 duty does not call it yet** (measured against the code, not guessed):

* the evaluation executor runs the **reference interpreter** (`palw_eval_run_v1` →
  `palw_gen_execute_v1` → `InterpreterV2`, params through `ParamSource` as whole `i128` tensors), whose
  cost is the interpreter's arithmetic, not the weights' reads — batching it would not move it;
* evaluation duties do not co-occur **in time**: the loop runs one job at a time
  (`PALW_IMPROVE_MAX_RUNNING_V1 = 1`); they do co-occur in the **plan** — `palw_improve_duties_v1`
  orders an epoch's tasks item first, subject second, so one item's jobs over every held candidate of
  a parent are adjacent and share their inputs. When the evaluation executor moves to the typed
  executor (byte-identical to the reference, held by the differential gates), those adjacent tasks
  are a lockstep batch as they stand: same parent store, same prompt, one step per position.

So the executor API and its identity tests ship; the duty keeps its executor.

## 9. Not done here

* **Reading and computing a layer overlapped** (旧ADR-0112 §8's last bullet): an admission reads a
  group, then the gathers compute it.
* **Promotion**: a row hot enough to be worth pinning is still an LRU entry.
* **The evaluation executor on the typed backend**, which would make RFC-0004's adjacent same-item
  tasks a lockstep batch (§8).

## 10. Standalone host reservations across processes

On Linux and macOS, cooperating QF1 processes can share a host budget. Give every
process the same existing writable directory on a local filesystem and the same
byte limit. For example, pass `--host-pool-dir /srv/palw/pools --host-budget-bytes
2147483648` to `qf1-8b-artifact replay` or `trace`. For `palw-tir-fp-worker`,
set `MISAKA_PALW_TIR_HOST_POOL_DIR` and `MISAKA_PALW_TIR_HOST_BUDGET_BYTES`.
A confined worker needs write access to the directory.

The first process sets the capacity in a private `pgm1-host-pool-v1` subdirectory.
Keep that directory in place for the lifetime of every participating worker.
Artifact placement and execution each acquire a reservation before allocation.
A live file lock owns each reservation. After a process exits, the next admission
can reclaim its records. The per-process peak counter reports that process's
reservations. System page cache and other programs' memory use are outside this pool.

The supervisor can set aside host bytes for previously accepted work, Panel
replay and Court material supply. With `--host-pool-dir`, the option
`--host-pool-admission <new|ongoing|panel|court> <ongoing-bytes> <panel-bytes> <court-bytes>`
sets the worker's priority and the three incremental reserves. The first
worker fixes those reserves for that pool. Subsequent workers may supply
matching values or omit the option to join at `new` priority. Pools
initialized without reserves retain their original configuration format.
Older workers refuse to enter a pool with protected capacity.

New jobs collectively may use capacity minus all three reserves. Ongoing
work and new jobs together may also use the ongoing reserve. Panel workers
may use the remaining capacity up to the Court reserve. Court workers may
use the full pool. Every allocation checks these limits against live leases
under the directory lock. No existing lease is revoked. Priority applies
only to host allocation by cooperating processes launched by the local
supervisor. Native claim authentication and duty selection remain with the node.
[Concurrent 8B replay and new-job admissions](../../../evidence/palw/pgm1-qf1-runtime/shared-host-budget.json)

Workers launched from a native EXEC can share the same ledger through their
operator's runtime TOML. For example, a 4096 MiB `host_budget_mib` can use these
incremental reserves. The directory must exist and a relative path resolves
from the configuration file.

```toml
[host_pool]
directory = "."
ongoing_reserve_mib = 128
panel_reserve_mib = 256
court_reserve_mib = 512
```

A bound producer retaining an Original enters at `ongoing` priority. A worker
replaying the complete Original for a Panel enters at `panel` priority.
Ordinary CLI jobs enter at `new` priority. For this example the empty-pool
ceilings are 3328 MiB for the bound producer, 3584 MiB for the Panel and
3200 MiB for new jobs. The `plan` command reports these ceilings in bytes.
At execution, live reservations also count against each priority band.

The retained-material commands `open-original`, `open-trace`, `export-tokens`,
`export-terminal` and `check-terminal` also accept `--runtime-config <file>`.
They reserve 256 KiB for disclosure scratch at Court priority before opening
the archive and release it after writing the result. The reservation covers
up to sixteen bounded authentication paths or a complete QF1 token sequence.
A disclosure needs the saved generation and claim fields. It opens no model
or GPU device. The optional `--timeout-ms` also applies while waiting for
the pool lock. [Four concurrent readers of a sealed 8B Original](../../../evidence/palw/pgm1-qf1-runtime/shared-host-budget.json)

## 11. Batched QF1 prefill

The `replay`, `trace` and `replay-tiles` commands stream the JSON array of
prompt token IDs before opening the model. A 4 KiB input buffer feeds the
decoder. It checks the vocabulary and generation-dependent context limit as
IDs arrive. For an 8,192-position context, a one-token generation limit allows
8,192 input IDs, and a 1,024-token limit allows 7,169. A 33-token run with
four eight-position prefill batches and two decisions reproduced the same
output, readout, four roots and ticket under independent serial CPU replay.
[33-token Original and verifier results](../../../evidence/palw/pgm1-qf1-runtime/33-token-original.json)

For local replay, Original production and Original verification,
`--prefill-batch 4` with KV spill budgets evaluates
up to four prompt positions per layer. The pager loads that layer's previous
history once, appends rows in position order, and publishes the batch after the
last layer succeeds. A failed tile restores its starting position and visible
histories. The decision that predicts the first output still runs separately.

Within a prefill batch, the pager writes contiguous new KV rows directly from
each active window. Each write fits the window and the existing page limit
(128 rows or 256 KiB, with a single oversized row kept whole). The final
position flushes a partial page. Each row keeps its own checksum. The
`written_pages` counter counts these logical file writes.
[QF1 8B page-write measurements](../../../evidence/palw/pgm1-qf1-runtime/batched-kv-writes.json)

The pager checks BLAKE2b-256 row tags concurrently on read pages of at least
64 KiB with eight or more rows when its Rayon pool has multiple threads.
Workers borrow the loaded page and expected tags. Corruption counts only
the valid prefix before the first mismatching row. Page-level deadline
checks run on the executor thread.
[KV page checksum timings and 8B replay](../../../evidence/palw/pgm1-qf1-runtime/kv-page-checks.json)

Successive layer occurrences can reuse host window allocations of the same
dtype and length. The pager reloads and verifies the receiving layer's rows
and clears unused lanes. It releases incompatible windows before allocating
replacements and drops the buffers at the end of each step or prefill batch.
`kv_io.reused_host_windows` counts transferred buffers.

The progress stream includes `kv_io` from pager initialization through the
terminal event. Byte and page counts include tentative operations performed
before a retry. The committed position advances only after successful
execution. Runs without a pager report null. The CLI also reports
`output_tokens_committed` from the first decision through sealing, alongside
the requested `decode_limit`. The final report includes the execution
context’s `prompt_token_ids_root` so results can be matched by input.
[CPU replay progress and final counters](../../../evidence/palw/pgm1-qf1-runtime/live-kv-io.json)

With a stated weight budget and at least two positions in the effective batch,
the runtime allocates a reusable projection cache from the remaining weight
budget after pinned weights, routed weights, in-flight work and the streaming
tile. Its size is capped by the largest set of rows that can share the cache
at one time (one layer, or the global projections). The
first position fills it with complete rows and later positions in that layer
read them from memory. Set `--projection-cache-bytes` to a smaller byte limit
to cap this allocation, or to zero to disable it. The same policy is used by
`plan`, `replay` and `trace`. Carry buffers for the
batched positions enter the host reservation before execution. The default
batch size is one.

For the nine-token 8B verification run with a 64 MiB weight budget, automatic
placement cut logical projection reads from 63.13 GB to 52.86 GB at the same
peak host reservation. [Measured reads and invocation arguments](../../../evidence/palw/pgm1-qf1-runtime/automatic-layer-cache.json)

Original production and verification stage committed records in one buffer per
position within the current batch. The runtime derives the sizes from the
registered schedule and history windows. Once the batch succeeds, it passes
records to the existing trace writer in absolute position order. A failed batch
discards its staged records. The `plan` field `trace_prefill_batch_host_bytes`
includes both the carry buffers and the position records in the retained host
reservation.

On the nine-token QF1 8B input, two four-position batches produced the CPU
reference ticket and all four roots. All 23 retained files matched the serial
run byte for byte. A separate process reproduced the ticket using the batched
verifier. The 8K entries in the same report are capacity estimates.
[Batch conformance results](../../../evidence/palw/pgm1-qf1-runtime/batched-original.json)

For a streamed dense projection on Metal, the executor keeps the activation
buffer across successive weight reads. Each device command completes before
the next reuses the weight and result buffers. The shared heap can be evicted
by another projection or a tighter device budget. A resumed projection reloads
its activation after eviction. Returning from the row visitor releases the
heap, including on cancellation. Metal reports the GEMV weight and activation
bytes copied into shared buffers as subsets of the host-to-shared total.
Weight bytes served from the host cache still count when copied to Metal.
Progress also reports shared-to-host readback. These process counters include
the startup kernel checks. [Streamed projection measurements](../../../evidence/palw/pgm1-qf1-runtime/metal-streamed-activation.json)

On unified-memory Metal, `--metal-shared-weights` opts into shared staging
for streamed projection tiles, the reusable layer cache and fixed projection prefixes authenticated during model open. With a runtime configuration, use
`metal_shared_weights = true` and select `metal`, `metal-gqa` or
`gpu-required`. The host weight budget covers the staging mapping.
The device cap covers the pages visible to the current command and its
activation/output heap. The runtime lends complete pages until the command
finishes. A tail starting at a page boundary can borrow its final partial
page when the full page fits both the staging mapping and the device cap.
The layer cache lends a range only after its fill completes and keeps the
slab locked until the command finishes. Slabs whose size is not a page
multiple and unaligned slices use the copying path. `gemv_aliased_weight_bytes` counts logical weights read through shared
pages across dispatches. The device reservation includes any page padding.
During a QF1 job, Metal retains whole dedicated mappings under a shared
budget. Later commands can bind offsets into any retained mapping after the
previous command finishes. Fixed projection prefixes keep their authenticated
contents across positions. An incoming command that needs more space evicts
the retained registrations before allocating its buffers. Each refill
updates the same shared host pages. The runtime counts the combined registered extents
against the process device cap and releases it on eviction, budget reduction,
mapping destruction, CPU retry or job exit. `weight_registration_hits`
counts dispatches reusing the native buffer. `retained_weight_registration_bytes`
reports the live registered extent. These measure a device-visible mapping;
the model payload in a streamed tile changes as new weights arrive.
The option is off by default; transfer savings and elapsed time depend on
the heap size and workload.

With a Metal heap budget, QF1 GQA can keep packed i16 K and V tiles in
device buffers across positions. The job, occurrence, K/V kind and start
position identify a tile. Each use compares the retained prefix with the
canonical host window before copying appended bytes. A differing prefix
triggers a rewrite, including after a failed position or a sliding-window
shift. The host window remains available for CPU replay and canonical
observations. Weight registrations, KV heaps and command scratch share the
same cap. Admission can evict cached tiles and use a transient command buffer.
The progress stream reports live KV heap bytes. Final metrics include KV bytes
copied, verified prefix bytes reused and the largest explicit result copy from
one completed Metal command. [QF1 8B resident attention replay](../../../evidence/palw/pgm1-qf1-runtime/resident-metal-kv.json)

CPU MatMul checks the execution control between batches of at most
4,194,304 multiply-accumulates on the fast 64-bit path and 65,536 on the
wide or checked path. A single longer dot product is split across checks;
the partial sum and the checked positive and negative subtotals carry
across those boundaries. These bounds describe arithmetic work between
checks. Scheduling and allocation can affect elapsed cancellation latency.

## 12. Trace finalization timings

When the generation limit is one, Stop always follows the first decision.
The producer sends Init and the canonical records directly to the final tree
and optional retained writer. It checks the encoded body length at Stop. A
device retry rewinds the records, offsets and digest levels to the last
committed position before CPU re-execution.

In `plan`, `body_spool_bytes` gives the logical encoded body size used for
the optional explicit admission cap. `spool_file_bytes` gives the additional
temporary-file reservation for a retained Original. For a producer without
retention, use `unretained_spool_file_bytes`. Both are zero for a single
decision.
[Single-decision capacity and retained file comparison](../../../evidence/palw/pgm1-qf1-runtime/single-decision-direct-original.json)

For longer generations on Linux and macOS, a file-backed spool uses the
prefix of the preallocated retained `records` file. After Stop, the producer
rereads the written prefix, checks its digest, builds the tree and writes its
offsets and index levels. It appends the terminal records at the verified end
of the body. Progress events report the most recently observed spool under
`trace_spool`, including its logical reservation, committed writes, storage
type and additional filesystem allocation observed at reservation. The final
event keeps this snapshot after the temporary handle closes. Direct trace
construction has no spool and reports null. The result reports `spool_shares_retained_records` and charges
the file's allocation once under retention. An incomplete generation is
discarded if the checksum fails. [Retained body storage comparison](../../../evidence/palw/pgm1-qf1-runtime/retained-body-spool.json)

Each retained digest level stores the prefix covering real leaves and the final
right sibling when needed. The root is retained as well. The tree builder hashes
all canonical padding to derive the same root. Level names and digest offsets
stay readable by existing model-free opening tools.
[Padding storage and reader compatibility](../../../evidence/palw/pgm1-qf1-runtime/retained-padding.json)

The `trace` command reports three monotonic wall-clock measurements in its
result. They can be collected with progress logging disabled.

| JSON field | Work measured |
| --- | --- |
| `trace.body_replay_us` | Read the producer spool after Stop and feed its records to the final trace tree and any retained writer. Single-decision Originals and known-length replay return null. |
| `trace.merkle_seal_us` | Finish the trace tree, obtain its opening paths and derive the ticket. Hashing performed earlier as records arrived is outside this interval. |
| `trace.publish_us` | Seal the retained files and publish the durable manifest. Runs without retention return null. |

During `merkle_seal`, `trace_seal_padding` reports how many canonical padding
leaves have been hashed and how many the actual TRACE count requires. The
executor updates the count at entry, every 65,536 leaves and on the last
padding leaf. The CLI samples those events at its configured progress interval.
The root becomes available after the parent hashes and Ticket are complete.
The final progress row retains the completed count. A nine-token QF1 8B
Original produced 158,614 real records and 103,530 padding leaves. Its
Ticket matched the prior run. [Seal timing and observed counts](../../../evidence/palw/pgm1-qf1-runtime/trace-finalization-times.json)

The values describe one local execution and use microseconds. [QF1 8B producer and verifier measurements](../../../evidence/palw/pgm1-qf1-runtime/trace-finalization-times.json)

Both `trace` and `replay` report `generation_timing` using the monotonic
clock. Time to first token starts at invocation preflight and ends when the
first selection and its decision record (when requested) have committed.
`open_ms` separately measures opening and binding the artifact. Prefill rate
counts only newly evaluated prefix positions, excluding any imported prefix
and the final prompt token used for prediction. Decode rate divides the
remaining output count by elapsed time from the first to the last commitment.
A one-token answer has null decode duration and rate. Retries are included in
the elapsed intervals. Progress logging is optional.
[QF1 8B CPU replay timing](../../../evidence/palw/pgm1-qf1-runtime/generation-timing.json)

## 13. Standalone runtime configuration

The QF1 artifact tool accepts one TOML resource policy for planning and
execution. All `_mib` values use 1,048,576 bytes per MiB. The sample runs a
short job on unified-memory Metal and charges its device heap to the host
budget. The initial `auto` policy selects CPU, including when a positive
device allowance is present. Promotion requires measurements for the
applicable device, profile, memory limits, performance and duty deadline.
Use `metal-gqa` to request the measured GPU path explicitly. The planner,
executor and TIR FP worker use the same policy.
[Automatic and explicit execution on the same 8B input](../../../evidence/palw/pgm1-qf1-runtime/automatic-backend.json)
[Sample pgm1-runtime.toml](examples/pgm1-runtime.toml)

```sh
qf1-8b-artifact plan "$model" 9 1 --runtime-config pgm1-runtime.toml --storage "$archive"
qf1-8b-artifact trace "$model" "$ids" 1 163143 --runtime-config pgm1-runtime.toml --retain "$archive" 134217728
```

In the plan, `configured_retention` reports the host reservation for the
selected KV policy and any capacity shortfalls. `storage_volumes` gives
available space when a storage directory is supplied. The run enforces the
budgets during placement and execution. A projection cache of zero selects
streamed projections. For the FP worker, set
`MISAKA_PALW_TIR_STREAMED_WEIGHT_BYTES` to a positive weight budget and
`MISAKA_PALW_TIR_PROJECTION_CACHE_BYTES=0` to stream every projection.
A positive cache allowance enables reuse within the weight budget. The
worker rejects a weight budget above its host cap before reading the model.
[Zero-cache worker startup and full 8B trace](../../../evidence/palw/pgm1-qf1-runtime/worker-zero-cache.json)
KV spill defaults to off; enabling it takes both KV
budgets. A prefill batch larger than one requires KV spill. Job-specific
options such as the archive directory, timeout and external ticket remain
available on the command line. Unknown keys, duplicate fields and overlapping
resource flags produce an error.

For the nine-token sample, both the retained plan and the running host pool
reported 1,576,992,548 bytes reserved at peak.
[Configuration and replay measurements](../../../evidence/palw/pgm1-qf1-runtime/runtime-config.json)

A standalone producer or verifier can use the same conformance context across
processes with `trace --trace-context JOB ATTEMPT CONTEXT` after its positional
arguments. Supply a 64-byte job ID, a 32-byte attempt seed, and a 64-byte
context digest as hex. The result includes `trace.job`, `trace.attempt` and
`trace.context_digest`. Omitting this option uses the historical private job
and context with a zero seed. This local interface runs under
`fow1-conformance`; the caller supplies the provenance of the external values.

To size a verifier, pass `--verify-answer-length N` to `plan`, using the
answer count from the external Original. The `verification` object gives the
execution reservation, total host reservation including weight placement, and
scratch-file bytes. KV placement and Readout capacity still use the original
generation limit. For the supplied answer length, `verification.trace_leaves`
is the expected count in the Original. It includes `body_tiles`, one decision
record per answer token, `readout_chunks`, and three framing records. Pass the
count from the Original with `--verify-original N TICKET --verify-trace-count D`
to check it against the bound layout before numerical execution. A complete
replay streams that tree without producing an archive or temporary body spool.
[Verifier reservation boundary](../../../evidence/palw/pgm1-qf1-runtime/verifier-capacity.json)

The `root_only_producer` plan reports the host reservation and temporary
file bytes needed to compute all four roots without retaining the Original.
A single prediction streams its body directly. Multiple predictions need a
body spool sized at the registered limit. Check `fits_default_body_spool_limit`
before using the default 1 GiB cap. Pass `--check-scratch` to check the local
temporary volume for root-only production, numerical replay and verification.
Each mode reports its own shortfall in bytes. The `--storage DIR` option
includes this check and counts the retained archive on its destination volume.
These disk figures use logical file lengths and the free space observed at planning time.

Both the native Metal path and the external projection worker reserve a TRACE
rollback checkpoint before execution. The size depends on tree depth and
covers the frontier and up to four openings.
[8B worker reservation boundaries](../../../evidence/palw/pgm1-qf1-runtime/worker-trace-capacity.json)

Progress events sample OS memory after interval filtering. The result also
reports `process_memory.after_open` and `process_memory.after_execution`.
macOS supplies resident size, current physical footprint and lifetime peak
physical footprint in bytes. Linux supplies resident size and its lifetime
high-water mark from procfs. The OS measurements include process overhead.
The host pool reports runtime reservations independently.
[Measured process footprint](../../../evidence/palw/pgm1-qf1-runtime/process-memory.json)

On Darwin each process sample also reads the kernel's current
`kern.memorystatus_vm_pressure_level`. On Linux with a resolvable cgroup v2
mount, `cgroup_v2.current_bytes` reports the leaf charge and the visible
limit and headroom fields report the minima across the mounted ancestry.
Ancestor headroom includes sibling charges. A hierarchy with unlimited
visible ancestors reports null for its limit and headroom. An unavailable
observation reports null. These values are sampled independently of the
managed host lease.
[Darwin pressure during an 8B replay](../../../evidence/palw/pgm1-qf1-runtime/darwin-memory-pressure.json)

## 14. Metal numerical checks

A QF1 invocation checks its selected Metal kernels after resource admission and
before evaluating positions. The three unit-row variants check a mixed-sign
row spanning the 128-thread reduction boundary and an all-zero row. The
projection check covers a wide integer sum and a short final lane group.
`metal-gqa` also checks grouped scores, grouped values and integer exponential.
A numerical mismatch disables that variant for the process. A refused heap
allocation leaves the probe eligible for retry. A device command error during
startup goes through the same attempt-local CPU recovery as an execution
command failure. The final JSON reports `metal_kernel_checks`.

To inspect the selected kernels in a fresh process without a model, run
`qf1-8b-artifact check-backend metal-gqa 1048576`. The second argument is the
heap budget in bytes. The command prints each kernel's check result and exits
with an error if any selected check fails.
[Metal checks and full QF1 replays](../../../evidence/palw/pgm1-qf1-runtime/metal-kernel-checks.json)

`check-backend`, `trace` and `replay` identify the active Metal device in
`metal_environment`. The report includes its name, registry ID for this boot,
unified-memory flag, macOS build, the SIMD compiler option and the SHA-256 of
the source passed to the Metal compiler. CPU runs return null. Kernel checks
are cached only in the running process.
[Device and shader comparison across separate processes](../../../evidence/palw/pgm1-qf1-runtime/metal-environment.json)

Set `backend = "gpu-required"` in the TOML policy to select the Metal GQA
route and require numerical GPU participation. For a positional Metal run,
`--require-gpu` applies the same requirement. The runtime checks device
availability and kernel usability, then counts complete GPU kernel calls
inside successful positions or prefill batches. Startup probes, abandoned
tiles and a failed position replayed on CPU earn zero calls. The result
reports `committed_gpu_kernels`. Mixed CPU/GPU execution is valid when at
least one successful numerical position used the GPU. A run with no such
position refuses the answer before publishing its Original.
[Required-GPU success and refusal](../../../evidence/palw/pgm1-qf1-runtime/gpu-required.json)

With row-served weights, setting `kv_ssd_spill = false` keeps KV history in
host RAM. Admission reserves the ordinary history and attention window
buffers plus the streamed weight operand bound. The standalone planner
uses this placement for replay, Original production and verification. The
nine-position verification below compares all roots, the Ticket and output
IDs with the paged execution and records the planned and acquired leases.
[Resident KV verification](../../../evidence/palw/pgm1-qf1-runtime/resident-kv-verification.json)

For the native Metal backend, `metal_device_memory` reports the device's
current allocation charge for this process, its sampled peak, the sample
count and the recommended working set. The runtime samples at progress and
final reports and on the first completed command and every 256 commands
thereafter. The reported peak can miss brief allocations between samples.
The per-heap reservation and allocation counters remain available in
`metal_buffer_heap`. The GPU timing report includes the longest observed
command in nanoseconds, alongside cumulative time and the p95 bucket.
[Metal device and heap measurements from an 8B execution](../../../evidence/palw/pgm1-qf1-runtime/metal-device-memory.json)

### wgpu cell worker startup

The separate wgpu cell worker exercises its signed 64-bit division and
integer exponential kernels and greedy token selection before replying to its first handshake. It
checks device status and compares downloaded values with the TIR arithmetic
on signed rails, half ties, wide divisors, exponential bucket edges and
equal maximum logits held by different GPU lanes. For `TopK(k=1)`, one
workgroup scans each row, then reduces 64 candidate indices in shared
memory. It selects the smallest index among equal maxima. A single
151,936-logit QF1 row requires one dispatch and one output index.
The normal worker protocol then serves the cell steps. Reproduce the
cross-process comparison with
`cargo test --locked --manifest-path experiments/palw-tir-gpu/Cargo.toml --test helper -- --nocapture`.
On an Apple M1 Max the Metal adapter served 14 cells and 68 positions in
the mirrored comparison with the CPU.

A caller linking the isolated wgpu crate can install its `ProjectionProvider`
on one ordinary `TirExecutor` with `set_projection_kernel`. The refined
fast-i64 MatMul path accepts contiguous i8 weight rows and an i16 input
column. Both resident operands and streamed weight tiles use this dispatch.
The provider splits complete rows at its weight-upload limit, polls
execution control between submissions, and exposes the completed tile count.
If a single row exceeds the limit the executor computes the dot on the CPU.
Other activations, result checks and observed nodes retain their normal TIR
execution paths. The provider's tile limit counts weight bytes alone.

`LocalInstance::with_gpu_projection` applies that provider to QF1 generation
and independent replay. The host quote includes the provider's transfer and
tile workspace before its startup check. Each run counts GPU kernels returned
by successful positions and batches on that run's executor thread. Following
device loss, QF1 rewinds the pending position and runs it again on CPU.
A GPU-required run must still have a committed GPU kernel. The adapter's
driver, compiler and cache have additional memory costs outside the tile
workspace estimate.

The cell worker reads the selected adapter's memory topology during startup.
A Metal adapter with unified memory advertises a shared host pool. A discrete
Metal adapter quotes its recommended working set minus already allocated
device bytes. On discrete Vulkan adapters the worker uses the largest
device-local heap. With Vulkan 1.1 and `VK_EXT_memory_budget` it subtracts
that heap's current usage from the smaller of its budget and physical size.
Without the extension the quote describes physical heap size. On discrete
hardware, set e.g. `MISAKA_TIR_GPU_POOL_BYTES=1073741824` in the worker
environment to cap the capacity advertised to the host broker at 1 GiB.
This is a startup observation. Driver usage can change after admission.
A separate-pool setting on unified hardware fails before the handshake.

The wgpu worker retains at most 128 compiled pipelines and 4 MiB of WGSL
source keys per device. On a miss it evicts least-recently-used entries
until both limits fit. An oversized shader can run without entering the
cache. Each device compiles one pipeline at a time, and commands already
recorded keep their wgpu references through submission. The limits cover
cache ownership. Driver allocations, pending commands and compiler scratch
also contribute to process or device usage.

Build the integer Metal/Vulkan worker from the repository root with
`cargo pgm1-build-gpu`. The executable is `target/pgm1-gpu/debug/palw-tir-gpu-helper`.
The kernel sources and worker entry point live in `misaka/palw/tir/gpu`.
Its separate Cargo lock resolves wgpu 30 and its WebAssembly dependencies.
The wallet pins an earlier js-sys version in the main workspace. The SDK
starts the helper as a separate process. The experimental conformance harness
continues to exercise the same kernel sources.

On Unix, the standalone QF1 trace and replay commands accept
`cpu --wgpu-projection-helper <executable> <weight-tile-bytes>` after the
weight budget (place optional positional KV budgets immediately after
`cpu`). The ordinary executor sends signed projection rows and activations
to the local `palw-tir-gpu-helper` process. Other operators use the selected
CPU base backend. Set `--require-gpu` to require a completed position with
GPU work. A fresh helper runs its integer checks before serving any tile.

The local socket protocol caps each tile at 8 MiB of weights. The QF1
host quote includes 96 times the configured tile limit plus 1 MiB for
transfer and execution workspaces. A row wider than the configured tile
runs on CPU. Each socket operation has a 30-second inactivity timeout.
The CLI's process-memory samples describe the parent. Helper RSS, graphics
driver allocations and shader compilation are outside those samples.

The [one-position QF1 worker runs](../../../evidence/palw/pgm1-qf1-runtime/wgpu-projection-process.json)
record separate producer and verifier executions against the CPU reference.
The CLI also reports completed socket requests, frame bytes sent and
received, and total and maximum round-trip time. Those times include
worker execution, queueing and readback. Completed exchanges can include
tiles from a position that subsequently retried.

Set `backend = "scalar-cpu"` in the QF1 runtime policy to use unfused TIR
and scalar integer projections for Miner production or Panel replay. This
uses the CPU host and weight budgets. The trace or replay report includes
`scalar_projection_calls` so operators can check the work performed.

For both `plan` and execution, the TOML policy accepts
`backend = "wgpu-projections"`, a `projection_helper` path relative to the
configuration file (or absolute), and a positive `projection_tile_bytes`
up to 8388608. This backend requires committed GPU work. Set the host
and weight budgets as usual. The header-only plan computes the worker
workspace without starting the helper and includes it in the retained
producer, numerical replay and independent verifier host requirements.
With `plan --authenticate` (after the plan arguments), the runtime opens the weights under the selected placement policy and binds the inventory to the fixed-scale QF1 instance. A successful plan includes the descriptor, class, tokenizer, inventory root and leaf count under `authenticated_instance`. A modified payload is rejected even when its header and capacity quote match. A header-only plan sets `payload_authenticated` to false. Both modes report local planning eligibility as `mining_eligible: false`. [QF1 8B inventory and altered-payload checks](../../../evidence/palw/pgm1-qf1-runtime/capacity.json)

The positional planner also accepts `cpu --wgpu-projection-tile-bytes N`.

The projection worker reports its adapter's binding sizes, storage offset
alignment, binding counts, workgroup dimensions, invocations, shared storage,
subgroup range and integer feature state in `wgpu_worker_device.adapter_limits`.
Older workers can omit this observation. Current kernels bind entire buffers
at offset zero. Subgroup support is recorded for diagnostics. The integer
kernels use ordinary compute workgroups and their startup arithmetic probes.

Before requesting a device, the worker checks the 256-lane pointwise geometry,
the 64-entry argmax workgroup array and the binding widths and counts needed
by the startup probes. Kernel selection then uses the adapter's limits.
For example, vectorized packed GEMV needs 8192 bytes of
workgroup storage, the smaller GEMV needs 2048 bytes, and tiled GEMM needs
16384 bytes and a 16-by-16 workgroup. Smaller limits can select the general
integer matrix product. Dispatch validates the actual bound buffers and grid.
On M1 Max the QF1 verifier reported 32768 bytes of workgroup storage and
32-byte storage offsets. With 1 MiB projection tiles its independent run
matched the reference token, Readout, Stop, 19862 TRACE records, four roots
and Ticket. Kernel tests separately lowered the reported limits to exercise
both matrix multiplication paths and both reduction paths on the same GPU.
[Worker capabilities and QF1 replay](../../../evidence/palw/pgm1-qf1-runtime/wgpu-projection-process.json)

During generic TIR replay, parameters and constants larger than a device
binding borrow the original typed storage for the lifetime of the executor.
A CPU fallback consumes host operands with their original strides. For batched operands it reads the current position and its
valid history window. Shared operands are downloaded once for that fallback
node. The padded output uses the node's planned storage dtype. These buffers
still consume host memory in proportion to the logical operands and output.

Fixed state larger than one GPU binding lives in a typed host buffer. A step
writes the next state and publishes it only after all observations succeed.
Cell openings read the requested host lanes and sign-extend them to the same
little-endian i32 representation used by the device.

Generic TIR history placement uses the declared row width, window and position
bound. When that window fits in one GPU binding, growth and compaction stay
within the adapter limit. A larger window starts in host storage and grows as
rows arrive. Appending a GPU result to a host window reads back the new row.
A rejected step leaves the committed row count and its cell openings intact.
The QF1 packed-KV pager has its own placement and disk accounting.

At a TIR segment checkpoint the CPU cell stepper restores the numerical
window and retained opening rows together. Before publishing the new state
it checks the tail's instance, row count, width, lane values and agreement
with the overlapping numerical rows. A rejected tail preserves the previous
position and openings. Narrow and wide cell steppers share this path. The
V1 GPU cell adapter delegates later segments to the CPU.

Tensor downloads return rows in logical order. Each staging submission is
limited to the smaller of 256 KiB and the adapter's allocation limit, rounded
down to a multiple of 16 bytes. Dense views that fit use one aligned copy.
Larger or sparse views group up to 256 copy regions per submission. Packed
i8/i16 edges include the alignment bytes required by the GPU. Broadcast runs
can expand on the host from a single lane. This bound applies to staging each
tensor download. The size of the returned host tensor depends on its shape.

At projection worker startup, a discrete adapter must have space in its
observed separate pool for the provider quote (64 times the weight tile
plus 1 MiB). `MISAKA_TIR_GPU_POOL_BYTES` can reduce that pool. A separate
pool option on a unified adapter is refused. Startup errors reach the
caller over a bounded diagnostic frame. For cooperating workers on the same discrete adapter, configure the same
existing local directory in `device_pool_directory` and the same
`device_budget_mib`. Relative paths resolve against the runtime TOML.
The helper reserves the provider quote in a private device ledger before
opening the adapter and holds the locked reservation for its lifetime.
The host ledger uses a separate namespace. The device ledger accounts for
cooperating workers. Adapter observations also constrain admission when
other programs occupy the device. Without a directory, admission uses the
startup observation alone.

A QF1 job with a monotonic deadline passes it to each projection dispatch.
The wgpu process transport probes one full dot-product row when the
activation width changes or no prior measurement is available. For subsequent
tiles it estimates the rows that fit in half the remaining time using the
previous exchange's elapsed round trip and row count. The count stays within
the configured weight tile and the remaining output rows. Untimed jobs use
the configured tile size. `deadline_limited_requests` counts completed
exchanges whose row count was reduced. Scheduling estimates include transfer
and queue time, which can vary between commands. The runtime still polls the
deadline while waiting for replies and before returning completed work.

While a tile is being sent or its reply is pending, the parent checks the
job's cancellation or deadline between socket operations and on 50 ms
socket timeouts. Cancellation discards the connection, reaps the helper
and propagates the job-control error. A disconnected helper during active
computation causes a retry of the pending position under the normal QF1
retry policy. GPU tiles from that abandoned position remain visible in
the transfer totals and contribute zero committed kernels.

The same job control covers waiting for a shared projection connection,
the initial handshake and the startup diagnostic frame. Cancelling a
partial handshake reaps the child process. The terminal QF1 observation
retains the deadline or cancellation reason and releases the execution lease.

For projection workers, progress and final reports include socket-frame
transfer totals and a separate OS memory sample for the live helper.
Darwin reports its footprint, lifetime peak and RSS. Linux reports its
RSS, high-water mark and visible cgroup v2 charge. A cgroup can include
several processes. The observer samples the child while its connection
holds the process identity, skips a busy connection, and returns null
when the process is unavailable.

A separate process can check both local terminal relations with
`qf1-8b-artifact check-terminal <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <decode-limit>`.
Supply the trace identity, ticket and generation limit from the external
Original and job. The command opens authenticated retained records and
runs the existing Stop and End checkers without loading weights. It
reports each relation's outcome separately. An archive or opening that
fails authentication produces an error before any outcome is printed.

To pass one authenticated disclosure to a separate checker, run
`qf1-8b-artifact export-terminal <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <stop|end>`.
Stdout carries the binary disclosure bytes and can be redirected to a file.
Stop emits the last token, Stop record, Answer siblings and TRACE siblings.
End emits the last ReadoutChunk and End record, each followed by its TRACE
siblings. The consumer supplies the Original counts, roots and registered
generation limit. Archive authentication and the optional `--timeout-ms`
check complete before the command writes the payload.
[Single-decision, retried and 1,024-decision exports checked in another process](../../../evidence/palw/pgm1-qf1-runtime/terminal-disclosure-export.json)

The local projection helper retains its request weights, activation and result
buffers across tiles on a connection. Each frame checks its shape against the
negotiated tile cap before growing any buffer. It fully reads new operands,
initializes all active result rows and sends the signed little-endian result
payload in one write operation. The buffers are released with the connection.
For 512 equal 1 MiB tiles, allocator requests in the transport loop fell from
1,536 to 3. Cumulative requested bytes fell from 542,113,792 to 1,058,816.
The parent also reuses its receive buffer and submits each eight-byte tile
header in one write. It copies rows into the executor output only after a
complete reply. Across 512 requests with 256 result rows each, parent
allocation requests fell from 513 to 2.
[Transport allocation measurements and 8B independent replay](../../../evidence/palw/pgm1-qf1-runtime/worker-frame-storage.json)

The projection worker reports its adapter name, backend, device type, IDs,
driver strings and memory topology at startup. The runtime exposes that
snapshot as `wgpu_worker_device` in progress and final reports. The
separate-pool size includes the configured cap. A unified-memory adapter
reports a null separate-pool size. Before startup, or with a helper using
the original handshake, the whole observation is null. Driver strings can
be empty when the backend does not supply them.

For compatible helpers, `wgpu_projection_transfers.gpu_pass_time` samples
the first tile request and every 64th request thereafter. A single-dispatch
tile on a timestamp-capable adapter resolves the beginning and end of its
compute pass alongside the result in the existing submission. The report
gives the number of positive samples, mean nanoseconds, an upper bound for
the 95th percentile using power-of-two buckets, and the observed maximum.
Unavailable or non-increasing timestamps contribute no sample. With zero
samples the duration fields are null. Socket round-trip time also includes
host work, copies and waiting, and is reported separately.

[8B independent replay with sampled wgpu timestamps](../../../evidence/palw/pgm1-qf1-runtime/wgpu-projection-process.json)

Transfer counters cover the lifetime of the projection provider. The
standalone CLI creates one provider per run. It counts worker dispatches
acknowledged by complete tile replies. A position can later roll back, so those dispatches can exceed
`committed_gpu_kernels`. If a tile exchange fails, `interrupted_requests`,
`interrupted_request_bytes` and `interrupted_reply_bytes` record the count
and the bytes actually sent or received by the host before failure.
`last_tile_io_error_kind` records the local I/O error. Startup frames and
checks before entering a tile exchange are excluded. A lost reply leaves
the number of GPU commands executed for that tile unknown.
[8B worker termination during production and independent replay](../../../evidence/palw/pgm1-qf1-runtime/worker-exit-retry.json)

A streamed QF1 8B numerical replay on Apple M1 Max processed one input
position and emitted all 1,024 requested tokens, stopping at the limit.
The run committed 1,958,444 GPU kernel calls with no CPU retry. Peak host
reservation was 1,771,835,264 bytes under a 2 GiB cap. The 1 MiB Metal
heap reported no refusal. With other long runs sharing the machine,
decoding after the first token averaged 0.210 tokens/s. The evidence
retains all token IDs, their little-endian u32 digest and the final Readout.

[Maximum-generation numerical replay](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)

The final replay and trace reports record the operating system, architecture,
available CPU parallelism and actual Rayon pool size. Darwin builds with the
Metal bridge sample host thermal state before opening the artifact and after
execution. The OS page cache is uncontrolled. On Unix the filesystem device
IDs of the artifact, temporary directory and optional archive parent allow
same-volume comparisons within the run. These IDs do not identify physical
drives. [8B thermal and CPU pool observations](../../../evidence/palw/pgm1-qf1-runtime/metal-environment.json)

In a `wgpu-projections` configuration, optional `device_budget_mib`
caps the worker's separate GPU pool. Planning reports this cap and the
worker workspace independently of the host reservation. The helper uses
the smaller of the job cap and an inherited `MISAKA_TIR_GPU_POOL_BYTES`
limit. Before dispatch, the parent checks that the helper reported a
separate pool with sufficient capacity inside that limit. A unified
adapter can run the worker with the separate-pool setting omitted.

[Discrete wgpu configuration](examples/pgm1-discrete-runtime.toml) · [Unified Metal configuration](examples/pgm1-runtime.toml)

QF1 holds a projection worker guard within the admitted numerical workspace.
Overlapping jobs sharing a provider keep the helper alive until the last
guard drops. On return or error the last guard reaps the child before
releasing its execution reservation. The final report preserves the worker
memory sample from Stop/Readout and says whether a helper is still live
after execution. Progress samples describe the live process at that phase.

The separate 1,024-token Original producer matched every token, Stop and
Readout from numerical replay. Its sealed trace contains 20,334,597 records.
The archive's logical length was exactly the planned 6,141,867,874 bytes.
The filesystem charged 6,141,956,096 bytes after sealing. A separate process
opened the first input, last answer, Readout and last two trace records
against the external roots and Ticket. Both local terminal checks returned
`ChallengeNotEstablished`.

A fresh verifier supplied with the producer's answer length and Ticket replayed
all 1,024 decisions on the M1 Max with GPU execution required. The output IDs,
Stop and Readout matched both previous runs. All four roots, 20,334,597 trace
records by count, and the Ticket matched the retained producer. Replay took
4,845.395 seconds after opening and committed 1,958,444 GPU kernels. Its peak
host reservation was 1,783,972,160 bytes and the KV file used 150,994,944 bytes.

[Maximum-generation archive, openings and independent Ticket replay](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)

When a producer replays its buffered body to build the trace index, progress
reports `trace_body_index` with the total and indexed record counts. It
updates at entry, at 65,536-record checkpoints and at the next phase after
replay. Direct trace construction and independent ticket replay have no
buffered-body index and report null. The counts exclude the terminal
records added after the buffered body.
[Four-token producer and independent CPU replay](../../../evidence/palw/pgm1-qf1-runtime/trace-finalization-times.json)

For a fresh verifier that needs the full prompt, run
`qf1-8b-artifact export-tokens <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> input`.
The JSON array on stdout can be used directly as the input file for `trace`
or `replay`. Select `answer` to recover the generated IDs, including any EOS.
The model-free reader visits the selected value tree once and compares its
reconstructed root before emitting any ID. It holds the QF1-bounded token
vector, a buffered file reader and a logarithmic hash frontier. Individual
Merkle paths are available through `open-original`. An optional
`--timeout-ms` applies to the authenticated scan.
[Saved prompts, maximum-length Answer and independent replay](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)

When the Metal bridge explicitly hands an operation back to the CPU,
`metal_fallback_input_bytes` counts the full input slices in their host
representation once per call. If Metal already computed a tile and then
declined the rest, the CPU recomputes the full call. Copy counters measure
actual transfers separately. Calls excluded by shape or the minimum-size
threshold skip Metal dispatch. Device errors that rewind a position are
reported separately in `cpu_retry`. The mean GPU command duration divides
total measured GPU time by the number of timed commands.
[One-decision GPU and CPU handoff measurements](../../../evidence/palw/pgm1-qf1-runtime/metal-buffer-budget.json)

During model loading, `--progress-ms` emits a `model_open` event at the
start of the inventory scan, at the requested interval when a chunk is
visited, and when all payload bytes have been visited. An open error
includes the last observed count and the reason. `inventory_bytes_visited`
counts tensor bytes in canonical inventory order, including visits to memory.
`open_process_storage_io` reports the OS counters separately. The contract
and job fields are null before binding. `job_elapsed_ms` uses one monotonic
clock across model loading and execution.
[Mapped and streamed 8B progress, successful and interrupted](../../../evidence/palw/pgm1-qf1-runtime/run-progress.json)

The standalone `replay` and `trace` commands accept `--job-timeout-ms N`
to start one monotonic deadline at job entry, after CLI backend selection
and before opening the prompt and model. The prompt parser checks the deadline
between 4 KiB reads. On Unix, a timed run opens a FIFO without blocking and
uses the remaining deadline while waiting for the writer, further bytes, or
end-of-file. Budgeted weight loading polls during pinned reads, between inventory chunks and
before returning the authenticated artifact. Mapped loading checks each
parameter binding and polls after at most 4 MiB of hashing within one tensor.
A page fault or read already in progress can finish after the deadline. The same absolute
deadline bounds subsequent numerical execution and Original publication.
The existing `--timeout-ms` starts after model binding. When both are
supplied, execution uses whichever deadline expires first. Shared host pool
initialization and allocation check the active deadline while waiting for the
ledger lock and scanning live reservations. A waiting CLI process can exit
and release its weight lease while another process still holds the ledger lock.
[8B deadline checks during loading and after binding](../../../evidence/palw/pgm1-qf1-runtime/job-deadline.json)

### Shared scratch and retained disk quotas

Cooperating workers can set two local payload quotas in the runtime TOML.
Each directory must already exist. Relative paths resolve from the TOML file.
Workers sharing a quota use the same directory and capacity.

```toml
[scratch_pool]
directory = "/var/lib/misaka/runtime"
capacity_mib = 4096

[retained_pool]
directory = "/var/lib/misaka/originals"
capacity_mib = 65536
```

Scratch admission reserves the KV file and separate TRACE spool together before
either allocation. A producer that spools directly into its retained records
charges those bytes once to retained storage. Scratch reservations end after
the run and sealing, including on error. A killed process releases its lock.

A retained producer reserves the maximum Original payload in full. A hard link
inside the generation holds that charge after publication and after the worker
exits. The retained ledger and generation must reside on the same filesystem.
Early EOS keeps the original quota charge. The run reports actual sealed
payload and allocated blocks separately. Removing the generation releases its
charge at the next admission. Crash recovery first removes the abandoned
generation's payloads and then its quota link. Sealed generations survive
recovery. Quota records are local storage metadata outside the Original.

The quotas cover cooperating jobs and generations created with the policy.
The filesystem headroom check and actual file preallocation also account for
space used by older generations and other applications. The plan reports
per-purpose shortfalls against configured empty-pool capacity. Live admission
also checks reservations held by other workers.

The model-free commands `open-trace`, `open-original` and `check-terminal`
accept an optional `--timeout-ms`. A caller can also open a retained reader
with a shared `RunControl` and cancel subsequent requests on that reader.
The reader checks the control between trace levels, during token-tree
reconstruction and before returning an authenticated result. A filesystem
operation already in progress can finish after the deadline. Expired
requests emit no opening or adjudication outcome.
[Maximum-generation disclosure checks](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)

For disclosures from the same tree, `open-original` accepts up to 16
indices in one request. Input, Answer and Readout share one scan of their
stored leaves across the requested paths. TRACE uses the persisted
offsets and sibling levels. Both `open-original` and `open-trace` read the
offset file, records file and each required level file once per TRACE batch.
Paths that share a sibling reuse its digest within that request. Each
record and path is checked against the externally supplied TRACE root.
One index returns the existing JSON object.
Multiple indices return an array in caller order, including duplicates.
An invalid index or an expired request produces no partial output.
[16 TRACE openings from a 20,334,597-record Original](../../../evidence/palw/pgm1-qf1-runtime/trace-batch-reader.json)

[All 1,024 Answer records and paths checked against an independently built tree](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)

The wgpu projection provider can retain one uploaded activation during an
admitted job. Its cache key compares all signed i16 values in order.
Matching tiles reuse the same immutable device tensor. A changed value
replaces the entry, and the last active job drops it. In-flight submissions
hold their own device handles through readback. Little-endian hosts borrow
the input bytes for the socket write and read directly into the worker's
i16 vector. The wire representation remains little-endian on all hosts.
[Three-position 8B independent replay with activation reuse](../../../evidence/palw/pgm1-qf1-runtime/gathered-row-cache.json)

Workers can negotiate reuse of the preceding activation on their local
socket connection. The sender compares every encoded byte. A match keeps
the width in the tile header and omits the vector payload. The receiver
requires a prior vector of that width on the same connection. A new
connection starts empty. Older peers continue sending the complete vector.
The transport report counts actual request bytes and records skipped
payload bytes as `activation_bytes_omitted`.
[Same-ticket 8B transfer measurements](../../../evidence/palw/pgm1-qf1-runtime/wgpu-projection-process.json)

For the fixed QF1 program, the header plan estimates logical projection
weight reads before opening payloads. `projection_logical_io_at_limit`
assumes the full generation limit. With an externally known answer length,
`verification.projection_logical_io` uses that length. The estimate covers
prefix and prediction positions separately, including the output head only
at predictions. Permanently placed row prefixes serve every matching visit.
A rotating layer slab serves repeated visits within each prefix chunk.
These figures exclude retries, gathered rows, artifact authentication and
KV traffic. Physical storage I/O also depends on the OS page cache.
[Header estimates compared to measured projection reads](../../../evidence/palw/pgm1-qf1-runtime/projection-io-plan.json)

For jobs with paged KV, `kv_spill_logical_io_at_limit` reports the expected
file read/write bytes, page calls and rows checked from an empty history to
the generation limit. `verification.kv_spill_logical_io` uses the supplied
answer length. Resident KV reports null. Each prefix batch loads its initial
window once per history. Decode reloads that window for every decision.
The page counters follow the pager's row-aligned page size and write flushes.
Checkpoint import, retry traffic and filesystem caching can change observed I/O.

At 7,169 input positions and 1,024 decisions on the fixed 8B artifact,
batching 32 prefix positions reduces predicted KV reads from 4,947,198,345,216
to 1,277,417,226,240 bytes. Both schedules write 1,207,959,552 bytes.
For the completed 1,024-decision run with one input position, all five
counters matched, including 77,233,913,856 bytes read.
[Pager traffic estimates and measurements](../../../evidence/palw/pgm1-qf1-runtime/kv-traffic-plan.json)
