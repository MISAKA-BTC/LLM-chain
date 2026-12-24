# Isolated two-job worker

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
