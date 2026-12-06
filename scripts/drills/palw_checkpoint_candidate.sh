#!/usr/bin/env bash
# Replay a sealed BMR1 parent on an independent, disposable copy using the supplied new binary.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "usage: $0 HISTORICAL_BMR1_ROOT CANDIDATE EXPECTED_SHA256 EXPECTED_GIT_COMMIT SCRATCH_PARENT" >&2
    exit 2
fi
archive=$(realpath -e "$1")
binary=$(realpath -e "$2")
digest=$3
commit=$4
scratch=$(realpath -e "$5")
umask 077
export PYTHONDONTWRITEBYTECODE=1
[[ $commit =~ ^[0-9a-f]{40}$ && $digest =~ ^[0-9a-f]{64}$ ]]
[[ -x $binary && -d $scratch ]]
[[ $(awk -F: 'NR>2 {gsub(/ /,"",$1);print $1}' /proc/net/dev) == lo ]]
[[ $(sha256sum "$binary" | cut -d' ' -f1) == "$digest" ]]
grep -aqF -- "$commit" "$binary"
base=$archive/replay/wal-image/misaka-testnet-12/datadir
wsrpc=${PALW_REPLAY_WSRPC:-/root/wsrpc.py}
wsrpc=$(realpath -e "$wsrpc")
export PYTHONPATH="$(dirname "$wsrpc")${PYTHONPATH:+:$PYTHONPATH}"
expected=$archive/evidence
manifest=$expected/checkpoint-files.sha256
[[ $(sha256sum "$manifest" | cut -d' ' -f1) == c1b37dfabe1eef9a73cd4382bd6d52c800616608e78f4f34f584577c17ab8de6 ]]
[[ ! $scratch/ == "$archive/"* && ! -L $base && -z $(find "$base" -type l -print -quit) ]]
mapfile -d '' locks < <(find "$base" -name LOCK -print0)
[[ ${#locks[@]} -gt 0 ]]
command -v fuser >/dev/null
if fuser -s "${locks[@]}"; then echo "checkpoint open by another process" >&2; exit 1; fi
size=$(du --apparent-size -sB1 "$base" | cut -f1)
free=$(df -B1 --output=avail "$scratch" | tail -1)
# Full independent copy, 2 GiB for compaction and logs, plus the project's 12 GiB free-space floor.
(( free > size + 14 * 1024 ** 3 ))
(cd "$base" && sha256sum --quiet -c "$manifest")
stage=$(mktemp -d "$scratch/palw-candidate.XXXXXXXX")
echo "Evidence and stopped appdir: $stage"
cd "$stage"
app=$stage/replay/candidate
out=$stage/evidence
dest=$app/misaka-testnet-12/datadir
mkdir -p "$dest" "$out"
cp -a --reflink=auto "$base/." "$dest/"
(cd "$dest" && sha256sum --quiet -c "$manifest")
# The reference scripts read one historical public template address and the baseline rows here.
template=repair/contrib/t12-drill-kit/legacy-005e5c5f/build-ship.sh
mkdir -p "$(dirname "$template")"
cp "$archive/$template" "$template"
cp "$expected"/{parent,heartbeat,claim}.json "$out/"
cp "$expected"/{candidate-tip.record,candidate-delta.record,child-utxo-recompute.log} "$out/"
for helper in verify_matching_child.sh read-row scan-utxos check-utxos; do cp "$archive/replay/$helper" replay/; done
model=$archive/replay/model-assets/qwen25-1.5b-a16-8k.palwart
(cd "$archive/replay/model-assets" && sha256sum --quiet -c "$expected/hf-qwen-verified.sha256")
pid=
stop_node() {
    if [[ -n $pid ]]; then kill -TERM "$pid"; wait "$pid"; pid=; fi
}
trap 'if [[ -n $pid ]]; then kill -TERM "$pid" 2>/dev/null || true; wait "$pid" || true; fi' EXIT
start_node() {
    env -i PATH="$PATH" HOME="$stage" TMPDIR="$stage" "$binary" --testnet --netsuffix=12 "--appdir=$app" "--palw-class-artifact=$model" --utxoindex --nogrpc --nodnsseed \
        --disable-upnp --outpeers=0 --listen=127.0.0.1:42211 --rpclisten-json=127.0.0.1:42212 \
        --palw-host-memory-share=3221225472 --ram-scale=0.1 --async-threads=2 --enable-unsynced-mining >"$1" 2>&1 &
    pid=$!
    for _ in {1..180}; do
        kill -0 "$pid"
        if grep -q 'Consensus startup: block processors started' "$1" &&
            python3 "$wsrpc" 127.0.0.1 42212 getBlockDagInfo >/dev/null 2>&1; then return; fi
        sleep 2
    done
    return 1
}
start_node "$out/node.log"
python3 "$archive/replay/compare_heartbeat.py" candidate 42212 "$out" > "$out/result.log"
cmp "$out/result.log" "$expected/compare-candidate-result.log"
stop_node
start_node "$out/restart-node.log"
python3 "$archive/replay/verify_restart.py" "$out" 42212 > "$out/restart-result.log"
stop_node
for log in "$out/heartbeat-run-candidate.jsonl" "$out/candidate-restart.jsonl"; do
    jq -es '[.[]|select(.method=="submitBlock")]|length==1 and .[0].error==null and .[0].params.report.type=="success"' "$log" >/dev/null
done
python3 - "$expected/heartbeat-run-candidate.jsonl" "$out/heartbeat-run-candidate.jsonl" <<'PY'
import json, sys
def account_rows(path):
    with open(path) as src:
        return [(r["method"], json.loads(r["params"]["viewJson"])) for r in map(json.loads, src)
                if r.get("method") in ("getPalwClaimDetail", "getPalwBondDetail")]
baseline, candidate = map(account_rows, sys.argv[1:])
assert len(baseline) == len(candidate) == 4
for (method, old), (current_method, new) in zip(baseline, candidate):
    assert method == current_method
    if method == "getPalwClaimDetail" and old != new:
        # This sealed replay crosses receipt_licensed -> final. The new RPC
        # exposes the relevant deadline already committed in each original row.
        phase = old["claim"]["phase"]
        expected_sweep = {"receipt_licensed": old["claim"]["phaseDeadlineDaa"],
                          "final": old["courtClocks"]["traceRetentionDaa"]}[phase]
        assert new["scheduledSweepDaas"] == [expected_sweep]
        assert new["awaitsCapacityAudit"] is False
        assert old["notes"][-1] == "Final is not SecurityCertified: only a certified claim carries consensus credit (RFC-0018 Gate C)"
        old = dict(old, scheduledSweepDaas=[expected_sweep], awaitsCapacityAudit=False,
                   notes=old["notes"][:-1] + [
                       "scheduledSweepDaas lists indexed sweep entries on this branch. At each entry the fold evaluates the claim under its acceptance rules.",
                       "For historical claims governed by Gate C, certification and Final are distinct.",
                   ])
    assert old == new, f"{method} differs from the sealed replay"
PY
bash replay/verify_matching_child.sh "$app" "$out/durable"
(cd "$base" && sha256sum --quiet -c "$manifest")
echo "$digest  $binary" >"$out/candidate.sha256"
echo "$commit" >"$out/candidate.commit"
echo "PASS: real 22919->22920 replay, restart, duplicate submission, claim/bond accounting and durable UTXO recomputation"
