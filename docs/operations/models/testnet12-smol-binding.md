# testnet-12 SmolLM2 の初回 container binding

対象は有償認可5取引のうち最初の1件。旧観測 DAA 23,078 の未bindingと DAA 23,359 のfee入力を、実行時の選択台帳で照合する。既に同じbindingがある場合はその受付を使用する。異なるrootが確定していれば停止する。登録者が下記rootを採択し、選択台帳の登録bondの所有鍵を確認した段階で署名する。支払は照合済みの登録者coinbaseのうち少額の方を使用する。

署名前と送信直前に、公開ノードから取得した同一親のcarriage・state root・header commitmentと登録委員会manifestを使って市場移行を照合する。以下の関数を同じBashセッションで定義する。JSON RPCは対象ノードのloopbackポートを使用する。

```bash
fee_input=0004533d5d92d418be4c7b6a6af3f67d3be4f5953db704204793b3026f1c2aefb6aaa2a5b1bd0d2c86c53768f31ee3084433c6b9d1e6ee4fa88aae36fd798fc2:2
check_smol_migration() (
  set -euo pipefail
  "${BUILDER:?}" --t12-review-mad2-enrollment "${CONFIG:?}" testnet-12 "${CARRIAGE:?}" \
    "${PARENT:?}" "${STATE_ROOT:?}" "${HEADER_ROOT:?}" "${MANIFEST:?}" \
    f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f35386d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370 |
    PYTHONPATH=scripts/ops python3 -B -c '
import json, sys
from smol_admission_carriers import ROOTS, SCRIPT, WsRpc, check_binding, check_coin_maturity, check_migration, require, snapshot, spendable
parent, header, port, fee_input = sys.argv[1:]
review = json.load(sys.stdin)
check_migration(review, parent)
check_binding(review, "binding")
rpc = WsRpc(port=int(port))
try:
    snapshot(rpc, parent, header)
    txid, index = fee_input.split(":")
    fees = [dict(point=dict(transactionId=txid, index=int(index)))]
    entry = spendable(rpc, fees).get(fee_input)
    require(entry is not None and entry["scriptPublicKey"] == SCRIPT
            and entry["amount"] == ROOTS[fee_input], "binding funding differs from approved registrant coin")
    check_coin_maturity(entry, review["daa"], review["coinbaseSpendMaturityDaa"])
    snapshot(rpc, parent, header)
finally:
    rpc.close()
' "$PARENT" "$HEADER_ROOT" "${JSON_RPC_PORT:-26314}" "$fee_input"
)
```

Bashで実行する。 `ARTIFACT` は登録済み .palwtir、`CONTAINER` は対応の .palwart インデックス、`REGISTRANT_KEY` は登録者の鍵ファイル、`WRPC` は対象ノードのBorsh wRPC接続先、`BUDGET_DB` は5取引共通の既存予算DBを指す。以下は候補rootと公開証跡の署名対象を固定する。

```bash
set -euo pipefail
umask 077
check_smol_migration
# 登録済みclassのartifact、署名対象のindex、G14再実行に配布するsegmentを照合する。
python3 - "${ARTIFACT:?}" "${CONTAINER:?}" <<'PYHASH'
import hashlib
import sys
from pathlib import Path

artifact, index = map(Path, sys.argv[1:])
segment = index.with_suffix(".00000.palwseg")
for path, expected in (
    (artifact, "23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f"),
    (index, "6c312bc26bc3a669071853053a8ef36620845490cf1ae86f65496628ac6dc6f2"),
    (segment, "abc008b8fad3e2cad8f66be89fa81c81257dfa5034faff8f334674abb9211af6"),
):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected:
        raise SystemExit(f"SHA256 mismatch: {path}")
PYHASH
work=$(mktemp -d)
cap=469687
binding=(tir-container-binding --network testnet-12 --artifact "${ARTIFACT:?}" --container "${CONTAINER:?}"
  --expect-class f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f35386d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370 --expect-root d1d5fad69a2b91fab49cbd95539a5a5e93134fc277e70dd6eefb7c7a6b67c685d0f9a51ec36cdaa19f39f8c455a268d69a7e6c060197490b1150b3fd8ad3ca81 --expect-container-root 2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be)
palw-class "${binding[@]}" --out "$work/unsigned.borsh" > "$work/unsigned.json"
jq -e '.stage == "unsigned_binding" and .signature_context == "misaka-palw/tir-container-binding/v1"
  and .network_domain == "24ad68f58ea4c11a3cce9e7f9a1080266fb9a2f1edcf8581cd339913cc434a1624af360cd74279ed2ef9fcc08788de73355b5c673261aeb5ba6094e91c72149f" and .signature_message == "e1d6260496d7c2b08a3231f1601071b82f8a51f9f721327806a672b41a966824cb1d5df812ce331397f041e92d648efea244a38b99e238431b0f136c0362fbc9"' "$work/unsigned.json" >/dev/null
registrant=$(PYTHONPATH=scripts/ops python3 -B -c 'from smol_admission_carriers import ADDRESS; print(ADDRESS)')
palw-class "${binding[@]}" --key-file "${REGISTRANT_KEY:?}" --expect-registrant-address "$registrant" --out "$work/binding.object" > "$work/signed.json"
jq -e --slurpfile u "$work/unsigned.json" '.stage == "signed_object" and .signature_message == $u[0].signature_message' "$work/signed.json" >/dev/null

preview=(misaka --network testnet-12 --rpc "${WRPC:?}" --output json palw submit-object
  --object "$work/binding.object" --key-file "$REGISTRANT_KEY" --fee-outpoint "$fee_input"
  --maximum-total-fee-sompi "$cap")
"${preview[@]}" > "$work/preview.json"
jq -e --arg p "$fee_input" --arg o "$work/binding.object" --argjson cap "$cap" '
  .dry_run == true and .funding == $p and .maximum_total_fee_sompi == $cap and
  (.carriers | length) == 1 and .carriers[0].object == $o and
  (.carriers[0].txid | test("^[0-9a-f]{128}$")) and .total_fee_sompi == .carriers[0].fee_sompi and
  .total_fee_sompi > 0 and .total_fee_sompi <= $cap' "$work/preview.json" >/dev/null
txid=$(jq -er '.carriers[0].txid' "$work/preview.json")
fee=$(jq -er '.total_fee_sompi' "$work/preview.json")
python3 scripts/ops/smol_fee_budget.py --db "${BUDGET_DB:?}" reserve binding "$txid" "$fee_input" "$fee"
```

ここまでで署名済みbindingとfee予約が揃う。運用担当は公開条件と元の支出承認を照合した後、同じシェル・同じファイルで次の1件を送る。

```bash
check_smol_migration
"${preview[@]}" --expected-carrier-txid "$txid" --yes > "$work/submitted.json"
```

CLIは送信直前に、指定UTXOが使用可能であること、手数料上限、再構成したIDが予約と一致することを検査する。応答が失われた場合は予約を維持し、同じIDをmempoolと選択枝で追跡する。次の支払前に同IDの収録と対象classに対するcontainer rootの台帳受付を確認し、実費・確定釣銭outpointを共通予算に反映する。
