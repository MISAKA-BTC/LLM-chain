#!/usr/bin/env bash
# T12 native dependency and verifier guard. See docs/maintenance/t12-pq-crypto-inventory.md.
# Run from a complete source checkout. An incomplete check is a failure.
# Usage: scripts/ci/pq-ci-guard.sh
set -uo pipefail
cd "$(dirname "$0")/../.." || exit 1

fail=0

echo "== [1/6] dependency advisory audit =="
if command -v cargo-deny >/dev/null 2>&1; then
  cargo deny check advisories || fail=1
elif command -v cargo-audit >/dev/null 2>&1; then
  cargo audit || fail=1
else
  echo "neither cargo-deny nor cargo-audit installed; cannot run the advisory audit."
  echo "  install: cargo install cargo-deny  (or cargo-audit)"
  fail=1
fi

echo "== [2/6] native dependency isolation (normal dependencies, host target) =="
# The distributed T12 node includes EVM and its classical dependencies.
# Test native isolation separately, without enabling kaspad/evm or misaka-cli/evm-send.
for crate in kaspa-consensus kaspad kaspa-pq-cli kaspa-wallet kaspa-cli kaspa-daemon misaminer \
             kaspa-pq-miner kaspa-pq-validator kaspa-pq-signer misaka-cli misaka-palw-tb1-channel misaka-pq-auth; do
  tree_args=(--locked -p "$crate" -e normal --prefix none --color never)
  if [ "$crate" = "kaspad" ]; then
    tree_args+=(--no-default-features)
  fi
  # Read the command to completion. A pipeline with grep -q and pipefail
  # can misclassify an early match as a clean tree when cargo gets SIGPIPE.
  if ! tree=$(cargo tree "${tree_args[@]}") || [[ $tree != "$crate v"* ]]; then
    echo "  -> FAIL: cannot inspect the dependency tree for $crate."
    fail=1
  elif grep -Ei '^(secp256k1(-sys)?|k256) v' <<< "$tree"; then
    echo "  -> FAIL: secp256k1/k256 in native dependency tree for $crate."
    fail=1
  elif [ "$?" -ne 1 ]; then
    echo "  -> FAIL: dependency scan failed for $crate."
    fail=1
  else
    echo "OK: no secp256k1/k256 in the $crate dependency tree."
  fi
done

echo "== [3/6] ML-DSA-87 FIPS-204 KAT + official NIST ACVP + verifier gate (audit H-10/H-04) =="
# The deterministic keygen/sign regression pins (kat_mldsa87_deterministic_regression),
# the OFFICIAL NIST ACVP FIPS-204 differential (acvp_mldsa87_official_nist_vectors — audit
# H-04: keygen/sign/verify cross-checked against usnistgov/ACVP-Server vectors, the
# independent-source check), the portable-vs-SIMD backend differential
# (mldsa87_portable_matches_multiplexed_verify), and the verify/roundtrip/rejection tests
# must pass before any release: a libcrux-ml-dsa version bump that changes the primitive (or
# a CPU-backend divergence, or a drift from the standard) is caught here. The `mldsa87`
# filter matches all of the above (incl. the `acvp_mldsa87_*` differential).
if results=$(cargo test --locked --color never -p kaspa-txscript --lib mldsa87 -- --format pretty); then
  for required in kat_mldsa87_deterministic_regression acvp_mldsa87_official_nist_vectors \
                  mldsa87_portable_matches_multiplexed_verify test_mldsa87_p2pkh_spend_roundtrip test_verify_mldsa87_with_context; do
    if ! grep -Eq "^test (.*::)?${required} [.][.][.] ok$" <<< "$results"; then
      echo "  -> FAIL: missing passing test $required."
      fail=1
    fi
  done
else
  printf '%s\n' "$results"
  echo "  -> FAIL: ML-DSA-87 KAT / verifier tests did not pass."
  fail=1
fi

echo "== [4/6] normative spec must not carry stale ML-DSA-65 copy-paste hazards (audit M-03) =="
# The current scheme is ML-DSA-87. Forbid the concrete WRONG values an external implementer could
# copy from docs/spec/pq/kaspa-pq-spec.md (sizes / opcode / fn / struct / keygen-context). Generic historical
# "ML-DSA-65" prose (clearly flagged in the spec header + the ADR-0002/0015 historical banners) is allowed.
if grep -nE "3309|1952|OP_CHECKSIG_MLDSA65|OP_BLAKE2B_256|OP_DATA32|calc_mldsa65|Mldsa65SigCacheKey|mldsa65/keygen" docs/spec/pq/kaspa-pq-spec.md; then
  echo "  -> FAIL: docs/spec/pq/kaspa-pq-spec.md contains a stale ML-DSA-65 concrete value (see matches above)."
  fail=1
elif [ "$?" -ne 1 ]; then
  echo "  -> FAIL: cannot scan the PQ spec."
  fail=1
else
  echo "OK: spec is free of stale ML-DSA-65 sizes/opcodes/fns."
fi

echo "== [5/6] ML-DSA-87 multisig helper must not be exposed outside txscript (audit L-03) =="
# multisig_redeem_script_mldsa87 is #[doc(hidden)] and P2SH is consensus-disabled in PQ-only, so
# surfacing it from wallet / CLI / RPC would let a user lock funds. It may only appear inside
# crypto/txscript (its def + re-export + tests).
roots=(wallet cli rpc misaka/apps misaka/pq)
for root in "${roots[@]}"; do
  if [[ ! -d "$root" || ! -r "$root" || ! -x "$root" ]]; then
    echo "  -> FAIL: cannot scan the wallet/CLI/RPC/PQ sources at $root."
    fail=1
  fi
done
if grep -rn --include="*.rs" "multisig_redeem_script_mldsa87" "${roots[@]}"; then
  echo "  -> FAIL: the ML-DSA-87 multisig helper is referenced outside crypto/txscript (see above)."
  fail=1
elif [ "$?" -ne 1 ]; then
  echo "  -> FAIL: cannot scan the wallet/CLI/RPC/PQ sources."
  fail=1
else
  echo "OK: multisig helper not exposed by wallet/CLI/RPC."
fi

echo "== [6/6] EVM spec id must stay pinned at SHANGHAI (EVM audit C1) =="
# EVM_SPEC_ID is load-bearing beyond opcode gating: the F002 SELFDESTRUCT
# residual analysis (pre-EIP-6780) and the class-2/4 skip boundary were audited
# AT SHANGHAI. A bump is a hard fork AND requires re-running the supply +
# skip-class suites and re-deciding the F002 residual policy (see
# misaka/evm/core/src/lib.rs). This grep (with the const assert next to the const)
# makes a silent bump impossible.
if grep -q "pub const EVM_SPEC_ID: SpecId = SpecId::SHANGHAI;" misaka/evm/core/src/lib.rs; then
  echo "OK: EVM_SPEC_ID pinned at SHANGHAI."
else
  echo "  -> FAIL: EVM_SPEC_ID is no longer SHANGHAI — follow the spec-bump checklist in misaka/evm/core/src/lib.rs before changing this gate."
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  echo "PQ CI guard: FAIL"
else
  echo "PQ CI guard: OK"
fi
exit "$fail"
