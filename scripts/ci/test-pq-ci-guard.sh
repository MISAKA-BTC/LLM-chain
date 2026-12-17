#!/usr/bin/env bash
# Exercise the real guard with controlled Cargo output, without network or compilation.
set -euo pipefail
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp"/{bin,scripts/ci,docs/spec/pq,misaka/evm/core/src,misaka/pq/validator,misaka/apps/cli,wallet,cli,rpc}
cp "$(dirname "$0")/pq-ci-guard.sh" "$tmp/scripts/ci/"
cd "$tmp"
export PATH="$tmp/bin:$PATH"
touch docs/spec/pq/kaspa-pq-spec.md bin/cargo-deny
echo 'pub const EVM_SPEC_ID: SpecId = SpecId::SHANGHAI;' > misaka/evm/core/src/lib.rs
cat > bin/cargo <<'CARGO'
#!/usr/bin/env bash
set -eu
case $1 in
  deny) exit 0 ;;
  tree)
    [[ $2 == --locked && $3 == -p ]] || exit 2
    if [[ $4 == kaspad && " $* " != *" --no-default-features "* ]]; then
      echo 'k256 v0.13'
      exit 0
    fi
    [[ "$CASE/$4" != empty/misaka-palw-tb1-channel ]] || exit 0
    echo "$4 v1.1.0 (/fake)"
    case "$CASE/$4" in
      partial/kaspa-pq-signer) exit 42 ;;
      curve/misaka-cli) echo 'k256 v0.13' ;;
      secp/kaspa-consensus) echo 'secp256k1-sys v0.9' ;;
    esac ;;
  test)
    [[ $CASE != zero ]] || exit 0
    for name in kat_mldsa87_deterministic_regression acvp_mldsa87_official_nist_vectors \
                mldsa87_portable_matches_multiplexed_verify test_mldsa87_p2pkh_spend_roundtrip test_verify_mldsa87_with_context; do
      echo "test tests::$name ... ok"
    done ;;
  *) exit 2 ;;
esac
CARGO
chmod +x bin/cargo bin/cargo-deny
check_guard() {
  local status=0
  CASE=$1 bash scripts/ci/pq-ci-guard.sh > log 2>&1 || status=$?
  if [[ $status != "$2" ]] || ! grep -Fq "$3" log; then
    cat log
    echo "Unexpected guard result for $1" >&2
    exit 1
  fi
}
check_guard clean 0 'PQ CI guard: OK'
check_guard partial 1 'cannot inspect the dependency tree for kaspa-pq-signer'
check_guard empty 1 'cannot inspect the dependency tree for misaka-palw-tb1-channel'
check_guard curve 1 'secp256k1/k256 in native dependency tree for misaka-cli'
check_guard secp 1 'secp256k1/k256 in native dependency tree for kaspa-consensus'
check_guard zero 1 'missing passing test acvp_mldsa87_official_nist_vectors'
echo 'multisig_redeem_script_mldsa87' > misaka/pq/validator/fixture.rs
check_guard leak 1 'multisig helper is referenced'
rm misaka/pq/validator/fixture.rs
rmdir misaka/pq/validator misaka/pq
check_guard missing 1 'cannot scan the wallet/CLI/RPC/PQ sources'
rm docs/spec/pq/kaspa-pq-spec.md
check_guard spec 1 'cannot scan the PQ spec'
echo "PQ guard fixtures passed"
