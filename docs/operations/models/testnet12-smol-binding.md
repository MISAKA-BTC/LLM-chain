# testnet-12 SmolLM2 の初回 container binding

対象は有償認可5取引のうち最初の1件。旧観測 DAA 23,078 の未bindingと DAA 23,359 のfee入力を、実行時の選択台帳で照合する。既に同じbindingがある場合はその受付を使用する。異なるrootが確定していれば停止する。初回結合先としてユーザーが採択したrootは `2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be`。対応する[未署名の結合データ](../../evidence/palw/testnet12-smollm2-initial-binding.borsh)を照合し、市場移行の発効と選択台帳の登録bondの所有鍵を確認した段階で登録者が署名する。支払は照合済みの登録者coinbaseのうち少額の方を使用する。

DAA 23,763で4台の同じsinkを照合し、登録Bondの公開鍵から導いたP2PKH payloadが承認済み手数料原資のscriptと一致した。IBMの既存CLIで `/etc/misaka/t12/t12-bond-1.key` から同じ登録者アドレスを導出できた。この端末で署名前に `misaka --network testnet-12 --output json key address --key-file "$REGISTRANT_KEY"` の結果と登録者アドレスを照合できる。[登録者と署名本文の照合記録](../../evidence/palw/testnet12-smol-registrant-signing-review-23763.json)

管理対象4ノードに同じ署名前候補を配置した。以下のパスは各ノードのローカルファイルを指す。index は129,035 bytes、segment は1,869,559,364 bytes。全4台で下記の候補SHA256と一致した。

```bash
ARTIFACT=/root/bmr1-rollout-e4da2f2-20261202/models/smollm2-1.7b-instruct.class.palwtir
CONTAINER=/root/bmr1-rollout-e4da2f2-20261202/models/candidate-container-2a8a0644/smollm2-1.7b-instruct.palwart
```

署名前と送信直前に、公開ノードから取得した同一親のcarriage・state root・header commitmentと登録委員会manifestを使って市場移行を照合する。review-binding は、builder が使用した genesisHash・consensusParamsId・consensusScheduleId を接続先の getPalwNodeStatus と照合する。後続4取引の作成でも同じ照合を行う。署名前に `bindingReview` の `registeredHex64MarketEligible`、`legacyMarketRow`、`migrationPending`、`moe3Exists` を確認する。最初の項目は、同じ選択親で通常のYES票が行う対象クラスの市場検査の結果である。旧 `getPalwModelMarket` は行が存在しないクラスにも見積値を返すため、旧市場行の実在はこの親状態から読む。委員会登録がgenesis市場の移行を開始する。登録済みSmolLM2の旧市場がある場合、その移行を開始するのは当該モデルの正規YESである。以下の関数を同じBashセッションで定義する。JSON RPCは対象ノードのloopbackポートを使用する。現在のsinkのヘッダーが選択親の適用後状態をcommitする。PARENTにはsinkのverboseData.selectedParentHash、HEADER_ROOTにはsinkのheader.palwStateRoot、STATE_ROOTにはそのcarriageの内部state rootを渡す。

```bash
fee_input=0004533d5d92d418be4c7b6a6af3f67d3be4f5953db704204793b3026f1c2aefb6aaa2a5b1bd0d2c86c53768f31ee3084433c6b9d1e6ee4fa88aae36fd798fc2:2
check_smol_migration() (
  set -euo pipefail
  python3 scripts/ops/smol_admission_carriers.py review-binding \
    --builder "${BUILDER:?}" --config "${CONFIG:?}" --carriage "${CARRIAGE:?}" \
    --parent "${PARENT:?}" --state-root "${STATE_ROOT:?}" --header "${HEADER_ROOT:?}" \
    --manifest "${MANIFEST:?}" --rpc-port "${JSON_RPC_PORT:-26314}" --fee-outpoint "$fee_input"
)
```

Bashで実行する。 `ARTIFACT` は登録済み .palwtir、`CONTAINER` は対応の .palwart インデックス、`REGISTRANT_KEY` は登録者の鍵ファイル、`WRPC` は対象ノードのBorsh wRPC接続先、`BUDGET_DB` は5取引共通の既存予算DBを指す。以下は候補rootと公開証跡の署名対象を固定する。

```bash
set -euo pipefail
umask 077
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
work="${BUDGET_DB:?}.binding"
mkdir -m 700 -- "$work"
cap=469687
binding=(tir-container-binding --network testnet-12 --artifact "${ARTIFACT:?}" --container "${CONTAINER:?}"
  --expect-class f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f35386d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370 --expect-root d1d5fad69a2b91fab49cbd95539a5a5e93134fc277e70dd6eefb7c7a6b67c685d0f9a51ec36cdaa19f39f8c455a268d69a7e6c060197490b1150b3fd8ad3ca81 --expect-container-root 2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be)
palw-class "${binding[@]}" --out "$work/unsigned.borsh" > "$work/unsigned.json"
jq -e '.stage == "unsigned_binding" and .signature_context == "misaka-palw/tir-container-binding/v1"
  and .network_domain == "24ad68f58ea4c11a3cce9e7f9a1080266fb9a2f1edcf8581cd339913cc434a1624af360cd74279ed2ef9fcc08788de73355b5c673261aeb5ba6094e91c72149f" and .signature_message == "e1d6260496d7c2b08a3231f1601071b82f8a51f9f721327806a672b41a966824cb1d5df812ce331397f041e92d648efea244a38b99e238431b0f136c0362fbc9"' "$work/unsigned.json" >/dev/null
registrant=$(PYTHONPATH=scripts/ops python3 -B -c 'from smol_admission_carriers import ADDRESS; print(ADDRESS)')
misaka --network testnet-12 --output json key address --key-file "${REGISTRANT_KEY:?}" |
  jq -e --arg address "$registrant" '.ok == true and .address == $address' >/dev/null
reviewed_tip=$(check_smol_migration | jq -er '.selectedTip')
palw-class "${binding[@]}" --key-file "${REGISTRANT_KEY:?}" --expect-registrant-address "$registrant" --out "$work/binding.object" > "$work/signed.json"
jq -e --slurpfile u "$work/unsigned.json" '.stage == "signed_object" and .signature_message == $u[0].signature_message' "$work/signed.json" >/dev/null

preview=(misaka --network testnet-12 --rpc "${WRPC:?}" --output json palw submit-object
  --object "$work/binding.object" --key-file "$REGISTRANT_KEY" --fee-outpoint "$fee_input"
  --maximum-total-fee-sompi "$cap" --reviewed-tip "$reviewed_tip")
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

署名後・予約前に中断した場合は、同じ作業ディレクトリで署名済み object と unsigned/signed JSON を照合し、check_smol_migration で reviewed_tip を再取得して preview と reserve を完了する。reserve は同一の取引 ID・入力・費用で再実行できる。

ここまでで署名済みbindingとfee予約が揃う。運用担当は公開条件と元の支出承認を照合した後、次の1件を送る。再開時も同じ永続 BUDGET_DB（絶対パス）と隣接する署名済み binding.object を使用する。送信結果が不明なら先に予約 ID の収録・mempool 状態を確認する。新しいシェルでは上記の check_smol_migration と fee_input を定義し、最新の同一親の照合資料を設定する。

```bash
set -euo pipefail
umask 077
work="${BUDGET_DB:?}.binding"
reservation=$(python3 scripts/ops/smol_fee_budget.py --db "$BUDGET_DB" lookup binding)
txid=$(jq -er --arg p "$fee_input" 'select(.outpoint == $p and .fee > 0 and .fee <= 469687) | .txid' <<<"$reservation")
fee=$(jq -er '.fee' <<<"$reservation")
reviewed_tip=$(check_smol_migration | jq -er '.selectedTip')
misaka --network testnet-12 --rpc "${WRPC:?}" --output json palw submit-object \
  --object "$work/binding.object" --key-file "${REGISTRANT_KEY:?}" --fee-outpoint "$fee_input" \
  --maximum-total-fee-sompi "$fee" --expected-carrier-txid "$txid" --reviewed-tip "$reviewed_tip" --yes > "$work/submitted.json"
```

CLIは送信直前に、指定UTXOが使用可能であること、手数料上限、再構成したIDが予約と一致することを検査する。応答が失われた場合は予約を維持し、同じIDをmempoolと選択枝で追跡する。次の支払前に同IDの収録と対象classに対するcontainer rootの台帳受付を確認し、実費・確定釣銭outpointを共通予算に反映する。

bindingの受理後は、次の読み取り照合で初回支払の証跡を保存する。CARRIER_BLOCKは予約取引を載せたブロック、ACCEPTING_BLOCKはその取引IDを受理した選択枝のブロック。後者の適用後状態を含むcarriageを用いる。

```bash
python3 scripts/ops/smol_admission_carriers.py verify-binding \
  --builder "$BUILDER" --config "$CONFIG" --carriage "$CARRIAGE" \
  --parent "$PARENT" --state-root "$STATE_ROOT" --header "$HEADER_ROOT" \
  --manifest "$MANIFEST" --db "$BUDGET_DB" --rpc-port "${JSON_RPC_PORT:-26314}" \
  --carrier-block "$CARRIER_BLOCK" --accepting-block "$ACCEPTING_BLOCK"
```

受理ブロックの直前・直後の状態を、各ヘッダーのcommitmentに照合する。同じclassとinventoryが直前は未binding、直後は指定rootであることを要求する。同じrootを再提出しても初回bindingの成功には数えない。出力には両commitment、取引ID、元UTXO・実費・釣銭が残る。この照合はブロック単位の状態変化を確認する。釣銭の現在の未使用状態は、次回支払時の照合対象である。

### 初回登録をIBMに渡す手順

1. [実測記録](../../maintenance/testnet12-palw-sessions-1218.md#dispatch327)の準備段階では空の受信先を維持する。統合版の4台が実際の初回発効点を通過し、その子の状態が確定したら、同じ選択枝で[担保所有者4件の同意](../../../scripts/ops/testnet12_mad2_owners.py)を検証し、[予算DB](../../../scripts/ops/testnet12_mad2_reservation.py)に元の登録と同意を予約する。
2. [受け渡し処理](../../../scripts/ops/testnet12_mad2_dispatch.py)の `publish` に同じDB、発効設定、所有者応答、IBMのRPC、4台の稼働検査と認証済みの通信処理を渡す。IBMの `execute` には配備時に確認したハッシュと各サービスの情報を使用する。署名済み原本、親、候補、2入力が一致した場合だけ受信先へ配置する。配置完了、ノードの送信前記録、選択枝での受理をそれぞれ確認する。
3. 配置後は応答の有無にかかわらず両端の記録を保全し、`recover` からIBMの `read_native` を呼ぶ。取り出した送信前記録を [稼働検査](../../../scripts/ops/testnet12_mad2_running.py)の `submission` に渡す。未記録・不一致でも再署名や再配置を行わず、4台で受理履歴、取引、担保、両入力を照合する。

### FirstEnrollmentV1での登録後の費用処理

[初回登録用の運用手順](../../maintenance/testnet12-palw-sessions-1218.md#fees325)では、登録・同意の原本を4台の選択履歴で確認後、[コントローラ](../../../scripts/ops/testnet12_mad2_model_fees.py)の `reserve` を使う。引数は元の予算DBと候補、段階、案件の条件、紐付けの `carrierBlock` と `acceptingBlock`。IBMへのRPC、4台の状態照合、認証済みの遠隔実行を渡す。署名するのは元の発行先のIBMだけで、予算DBの複製は作らない。以下の旧CLI入力例だけで初回登録用の署名を実行しない。

1. `proposal` の条件は `proposalId` と `deadlineExclusive`。提案には紐付けの釣銭、開示には登録の釣銭を使い、一括で予約する。紐付け取引がマージされた場合も、選択枝での受理とその子を照合する。専用の同意資金は転用しない。
2. 提案と開示の受理後、[投票処理](../../../scripts/ops/testnet12_mad2_ballots.py)で4台の提案を照合し、3席の署名を検証する。`vote` には返却された `assembly` をそのまま渡し、提案の釣銭を使用する。支出先の指定や署名の差し替えを許可しない。
3. [発行先](../../../scripts/ops/testnet12_mad2_issuer.py)の `model-fees` は送信しない。応答を失った場合は元の案件・期限、署名時の先端が選択履歴にあること、未使用の入力を再確認し、完了記録と一致する原本だけを回収する。記録が途中で切れた場合は保全し、自動で再署名しない。予約済みなら既存DBから復元する。送信の前に先端、mempoolと受理済み取引を確認する。
4. 案件の投票期限を初回の役務終端以下とし、投票前に選択枝の証拠期限が元の投票期限＋64 DAAであることを確認する。応答消失からの復旧で署名済み原本を取得できても、heartbeatの指定親が既に変わっていればそのまま公開できない。指定親を書き換えず、収録・受理と入力の使用状況を調べる。
5. 集約票の受理を確認したら、[決定確認](../../../scripts/ops/testnet12_mad2_decision.py)の `collect(args, peers, observe=observe)` に同じ予算DB・候補、4台のRPC、[稼働状態を照合する処理](../../../scripts/ops/testnet12_mad2_running.py)を渡す。`yes` はその案件への決定、`candidateMiningAuthorized` は同じ候補の賛成決定が有効で、採掘許可も確認できた場合に限る。既存の別世代の認可を新規案件へ流用しない。資本配賦、Job、Claim、受賞・決済は別に実測する。

### 予約済みの提案または集約票をHeartbeatに渡す

- [登録後の受け渡し処理](../../../scripts/ops/testnet12_mad2_model_dispatch.py)の `publish` に、当該段階で `reserve` に渡した引数をそのまま使う。観測処理は初回の `recover` が返した記録を含めて4台を照合する。公開用の入力を手作業で差し替えない。
- `model-dispatch` はIBMで署名済みの原本と予約済みの取引を照合する。提案には初回登録、集約票には受理済み提案の親・子の記録が必要。元の登録記録は両段階で保持する。直前の入力は各段階の `previous.json` に保存する。MacとIBMのどちらかに配置記録があれば応答消失時も再実行せず、元の取引ID、選択履歴、入力の使用と送信待ちを確認する。
- `inboxInstalled` は配置結果を表す。提案と開示は4台での案件確認、決定は[採掘認可の検査](../../../scripts/ops/testnet12_mad2_decision.py)まで進める。[実測と未実証の範囲](../../maintenance/testnet12-palw-sessions-1218.md#model328)を確認する。

### 採択・認可後の初回資本配賦の事前検査

[初回登録から投票まで](../../maintenance/testnet12-palw-sessions-1218.md#model328)の5取引とは別に、[専用入力](../../evidence/palw/testnet12-smol-assignment-funding-23792.json)を照合する。配賦額を手数料入力から差し引かない。配賦額は登録者の既存担保から割り当てる。

1. 統合版と同じライブラリで[見積ツール](../../../scripts/ops/testnet12_mad2_quote.rs)に `borsh` をリンクし、引数に対象profileのパス、続けて `--assignment` を指定する。標準入力は整数 `2776218151` のみ。出力のJSONが対象設定に一致することを確認する。
2. 4台のサービスと受理履歴を復元検査する観測関数を渡し、[配賦の事前検査](../../../scripts/ops/testnet12_mad2_capital.py)の `collect(peers, quote, args=args, observe=observe)` を実行する。観測関数と引数を省いた診断は決定を検証しない。署名も送信もしない。[通常版での確認範囲](../../maintenance/testnet12-palw-sessions-1218.md#producer329)を参照。
3. `fund-capital-assignment` では選択親、descriptor、初回の配賦内容、手数料入力と上限を直前に再確認する。配賦取引の受理、実効化、採掘workerでの使用可否を分けて追跡する。

### 初回配賦の準備と通信中断時の扱い

- [配賦処理](../../../scripts/ops/testnet12_mad2_assignment.py)の `prepare(args, peers, quote, observe=observe, invoke=invoke)` を使う。登録から決定までに使った同一のDBと候補、統合版での手数料見積、4台の署名直前の観測と認証済みのIBMへの接続が必要。[発行元](../../../scripts/ops/testnet12_mad2_issuer.py)に `assignment` を渡す。VPS側の実行環境には配賦処理と共通ロック用の `testnet12_mad2_dispatch` を含める。
- 手元ではDBの隣の `<DB名>.first-capital-1`、IBMでは登録用保管先の `first-capital-1` に保存する。1回目の依頼を保存した後の通信再試行は `reopenOnly` で元の署名済みファイルだけを確認する。選択親の変更、記録の欠落・破損、部分完了があれば停止し、原本と受理状況を照合する。別名で作り直さない。
- 戻り値の取引IDとパケットのSHA256は準備結果に限る。投票用のHeartbeat入力を流用しない。送信時は元の選択ブロック、取引、支払いの予約と使用状況を照合し、送信結果が不明なら先に選択枝と受付記録を調べる。[確認済みの範囲](../../maintenance/testnet12-palw-sessions-1218.md#assignment331)を参照。

### 資本配賦の送信と受理確認

1. [配賦処理](../../../scripts/ops/testnet12_mad2_assignment.py)の `submit` は `prepare` と同じ引数で実行する。4台の選択親、登録者とBFT決定、署名済み原本、釣銭、専用手数料入力、配賦額を再確認する。IBM側の実行環境に [testnet12_selected_carrier](../../../scripts/ops/testnet12_selected_carrier.py) を含める。発行元の `assignment-submit` は保存済み原本の照合と1回の `mining submit-paid-hex64` に限る。
2. `submit.json` があれば送信を繰り返さない。`response.json` はCLIの応答を示す。応答がなくても[受理検査](../../../scripts/ops/testnet12_mad2_assignment_follow.py)の `collect(args, peers, observe=observe)` を使う。署名した時点のブロックが選択枝から外れた場合や、手数料入力と釣銭の状態が一致しない場合は原本を保全して調査する。
3. `notObserved` は未確認、`pending` は受理済み・実効化待ち、`effective` は有効な配賦額を確認した状態。実効化時点は受理されたDAAから計算し、選択済みのDAAで判定する。モデルの報酬枠やブロック枠が十分か、実際にJobを開始できるかは別に検証する。[公開実測と模擬検査の範囲](../../maintenance/testnet12-palw-sessions-1218.md#receipt333)を参照。

### 5取引の署名前入力

次のテンプレートは `scripts/ops/smol_admission_carriers.py` 用。署名・送信は別工程。bindingでは上記の未署名Borshと `review-binding --fee-outpoint` を使う。後続の `enrollment`、`proposal`、`vote` は各々のJSONを `--request` で渡す。提案と技術開示は `proposal` 1回で別々の2取引になる。

| 取引 | 入力を確定する条件 | 手数料上限（sompi） |
|---|---|---:|
| binding | 採択済みroot、未署名Borsh、登録者の承認済み元UTXO | 469,687 |
| enrollment | 選択枝上のbinding、公開manifest、市場移行の発効とgenesis市場の適格性 | 489,762 |
| proposal | 委員登録の受理、HEX64有効化、候補descriptor、提案ID、将来の排他的DAA期限 | 263,950 |
| disclosure | 同じ候補の開示。手数料入力はproposalと別のoutpoint | 250,000 |
| vote | 同一提案の実anchor・commitmentと、元rosterの異なる3席の署名 | 531,837 |

総上限は2,005,236 sompi。下記のBashは要求JSONだけを組み立てる。各段階が到来してから実値を設定する。手数料元は承認済み2本またはその確認済み釣銭に限る。釣銭の履歴は `--history` に `{"元取引ID":"その取引を載せたブロックhash"}` の形式で渡す。Pythonラッパーが選択UTXOから `output` と `accepting_daa` を設定する。鍵はローカルファイルのパスのみを渡す。

```bash
fee_input_json() {
  jq -en --arg txid "${1%:*}" --argjson index "${1##*:}" --arg path "${PAYER_SEED_FILE:?}" --argjson cap "$2" '
    select(($txid | test("^[0-9a-f]{128}$")) and ($index | type == "number" and floor == . and . >= 0 and . < 4294967296)) |
    {point:{transactionId:$txid,index:$index},payer_seed:$path,fee_cap:$cap}'
}
# 各コマンドの標準出力が該当段階の --request JSON
fee_input_json "${ENROLLMENT_OUTPOINT:?}" 489762

jq -en --arg id "${PROPOSAL_ID:?}" --argjson deadline "${DEADLINE_EXCLUSIVE_DAA:?}" \
  --argjson a "$(fee_input_json "${PROPOSAL_OUTPOINT:?}" 263950)" \
  --argjson b "$(fee_input_json "${DISCLOSURE_OUTPOINT:?}" 250000)" '
  select($a.point != $b.point) |
  {proposalId:$id,deadlineExclusive:$deadline,measurementRef:null,fees:[$a,$b]}'

jq -en --arg anchor "${PROPOSAL_ANCHOR:?}" --arg commitment "${PROPOSAL_COMMITMENT:?}" \
  --arg candidate "${CANDIDATE:?}" --slurpfile votes "${THREE_VOTES_JSON:?}" \
  --argjson fee "$(fee_input_json "${VOTE_OUTPOINT:?}" 531837)" '
  select(($votes | length) == 1 and ($votes[0] | type == "array" and length == 3)) |
  {anchor:$anchor,expectedCommitment:$commitment,candidate:$candidate,yes:true,
   operation:{action:"assemble",votes:$votes[0],funding:$fee}}'
```

`PROPOSAL_ID` は64 Bの提案識別子（16進128桁）。`THREE_VOTES_JSON` は各委員の正規出力から `slot` と `signatureHex` の2項目を取り出した3要素の配列。anchor・commitmentと釣銭txidには選択枝で受理された値を使用する。

後続の委員会登録・提案・開示・投票では、最初の予約と同じ永続DBを使い続ける。署名準備から予約保存まで、同じDBの隣の `.prepare.lock` で排他し、予約済みの段階と入力を署名前に拒否する。動作中にロックファイルを移動・削除しない。別のDBを指定した場合や、署名後に保存が完了する前に中断した場合は、予約照会だけでは再署名を防げない。再試行前に原票・署名記録・選択枝とmempoolを照合する。

smol_admission_carriers.py は署名済み取引と手数料予約を同じ SQLite トランザクションで保存する。出力を受け取る前に中断した場合は、同じ DB から各段階の送信用取引を復元できる。

```bash
python3 scripts/ops/smol_fee_budget.py --db "${BUDGET_DB:?}" lookup enrollment --include-transaction
```

段階名は enrollment、proposal、disclosure、vote。提案・開示の2件は一括で保存される。lookup は予約 ID・手数料・入力・transaction を読み出す。実際の再送前には同 ID の収録と mempool、対象段階の台帳状態を照合する。旧 DB の ID のみの予約には取引本体がないため、当時の署名済みファイルを使用する。

ノードで設定を上書きしている場合は、`review-binding`、`enrollment`、`proposal`、`vote` に同じ `--override-params-file`、照合済みのLinux RC1 `--cli`、同じノードの `--borsh-port` と `--rpc-port` を指定する。選択先端が確約する親の状態と手元の資料を照合する。`proposal` と `vote` は委員登録後に限り、別途承認済みの手数料入力で署名する。`vote` は元の提案名簿の3票を集約する。追加の開示費用を伴う `canonicalWork` はこの2取引の承認範囲外。初回委員登録の期限超過はこの手順では復旧できない。

監査用の原票にはCLIの `point` と `reviewDaa` が含まれる場合がある。提案と開示の原票を同じ予約DBから照会するには以下を使う。

```bash
python3 scripts/ops/smol_fee_budget.py --db "${BUDGET_DB:?}" lookup-packet proposal
```

提案packetの `selectedParent` は照合済みの台帳状態、`templateParent` はその状態をheaderで確約した選択tip。heartbeatはこの親子関係と、提案・開示の両方を含むtemplateの合意markerを確認する。復元時にどちらのhashも書き換えない。初期のDBに提出用JSONがない場合は元のbuilder出力を使う。

heartbeat用の入力は、署名済み取引を予約した同じDBから復元する。段階名は `enrollment`、`proposal`、`vote`。提案はheartbeatが受け取る9項目に限る。監査用の原票はそのまま保持する。以下は提案と集約票それぞれの復元例。

```bash
python3 scripts/ops/smol_fee_budget.py --db "${BUDGET_DB:?}" heartbeat-packet proposal
python3 scripts/ops/smol_fee_budget.py --db "${BUDGET_DB:?}" heartbeat-packet vote
```

委員会登録には roster marker、集約票には decision marker と提案の元期限を使用する。運用担当が掲載を指示する際は、復元したJSON全体を設定済みの `MISAKA_T12_HEARTBEAT_MAD2_PACKET` のパスへ原子的に配置する。収録後は取引IDと選択枝の `mad2-admission` を照合する。

集約票の収録後は、同じ予約DBと対象ノードのJSON RPCを使って有効なYESを照合する。

```bash
python3 scripts/ops/smol_admission_carriers.py verify-vote --db "${BUDGET_DB:?}" --rpc-port "${RPC_PORT:?}"
```

照合結果には提案・開示・集約票の取引ID、収録block、DAA、descriptor、決定markerを含む。採掘許可とモデル別配分も個別に表示する。各ノードの結果を比較する際は選択tipを揃える。

登録者Bondの初回資本割当を行った場合は、意図したsompi額を指定して同じ選択tipのYES・Bond割当・モデル配分を照合する。

```bash
python3 scripts/ops/smol_admission_carriers.py verify-assignment --assignment-sompi "${ASSIGNMENT_SOMPI:?}" --db "${BUDGET_DB:?}" --rpc-port "${RPC_PORT:?}"
```

`assignmentPhase=pending` の場合は台帳が返した反映予定epochとDAAを参照する。`effective` になった後も、当該epochの配分行、利用可能額、ブロック枠を出力の `allocation` で確認する。実登録の予約可否は登録CLIの `fundingAtParent` で確認する。

### Miner・G14 Panelのtokenizer照合

有償EXECを実行するMinerと、選出後に完全再実行するPanelは、登録された tokenizer.json の生バイトを使う。初回bindingの署名にはtokenizerファイルを使わない。各実行端末で次の照合ができる。整形して保存したJSONはバイト列が変わる。

管理4台の候補containerと同じディレクトリに `tokenizer.json` を配置済み。各台で配置後にファイルを読み戻し、下記の登録commitmentとSHA256 `9ca9acddb6525a194ec8ac7a87f24fbba7232a9a15ffa1af0c1224fcd888e47c` を照合した。上記の `CONTAINER` を使う場合は `TOKENIZER="$(dirname -- "$CONTAINER")/tokenizer.json"` とする。

```bash
python3 - "${TOKENIZER:?}" <<'PY'
import hashlib
import sys
from pathlib import Path

with Path(sys.argv[1]).open("rb") as stream:
    data = stream.read(2104557)
if len(data) != 2104556:
    raise SystemExit("unexpected tokenizer size")
digest = hashlib.blake2b(key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0")
digest.update(len(data).to_bytes(8, "little"))
digest.update(data)
if digest.hexdigest() != "57c55fb228e8bb272c1d3e3a75eb8e7a238fe2e6a7ccc5e4cd6b874c1278fbc79342c2d466bc52d53000bb0de6de57cb196fc0a413c2751d45cfb69551615ac2":
    raise SystemExit("registered SmolLM2 tokenizer commitment mismatch")
print(digest.hexdigest())
PY
```

G14 の実再実行で承認取引を作成すると、公開用の --execute-t12-hex64 は result.jobTokenIds に元ジョブの token ID 列を返す。Final または Award の作成端末では、この配列を operation.job_token_ids に渡し、トップレベルの job と tokenizer を省略できる。配列は枠に登録された件数と prompt root の両方に一致する必要がある。要求 JSON の既存上限は64 KiBで、長い配列には従来の job・tokenizer ファイル入力を使用する。Panel 承認の台帳受理と Court の終結は Final 作成時に別途検証される。

### 通常CLIからの委員会・市場照会

`PINNED_BLOCK` に照会時の sink、`MANIFEST` に公開委員会 manifest、`CLASS` に対象 SmolLM2 class ID を指定する。

```bash
misaka --network testnet-12 --rpc "${WRPC:?}" --output json mining review-mad2-enrollment \
  --pinned-block "${PINNED_BLOCK:?}" --manifest "${MANIFEST:?}" --class "${CLASS:?}"
```

`selectedParent` と `daa` は指定ブロックが確約した親状態を示す。`authorityEnrolled` は既登録の有無、`enrolledAuthorityMatchesManifest` は既登録委員会との一致を示す。`genesisMarkets` で各市場の移行状態を、`bindingReview` で対象classの登録者とcontainerを確認する。照会には手数料入力や鍵は不要。

### 登録済みSmolLM2の提案と開示

委員会の登録を確認後、提案ID、排他的期限、承認された2個の手数料入力を指定した要求JSONを使う。各入力の費用上限と5取引全体の承認枠を事前に照合する。次のコマンドは提案と開示の署名済み取引を新規ファイルに保存する。

```bash
misaka --network testnet-12 --rpc "${WRPC:?}" --output json mining prepare-mad2-model-proposal \
  --pinned-block "${PINNED_BLOCK:?}" --candidate "${CANDIDATE:?}" --request "${PROPOSAL_REQUEST:?}" \
  --output-packet "${PROPOSAL_PACKET:?}"
```

提出には同じファイルを `mining submit-paid-hex64 --packet` に渡す。提出時には最新の選択枝で受付条件を再照合する。委員は両取引が揃って収録された提案のanchorを確認してから投票する。

### 委員による有償モデル提案への投票

委員会登録と提案・開示の収録後、各委員は対象モデル、提案anchor、提案commitment、自分の席、YES／NOを指定する。自席の鍵と既存の署名journalがあるディレクトリを使用する。

```bash
misaka --network testnet-12 --rpc "${WRPC:?}" --output json mining sign-mad2-model-vote \
  --pinned-block "${PINNED_BLOCK:?}" --model "${CLASS:?}" --anchor "${PROPOSAL_ANCHOR:?}" \
  --commitment "${PROPOSAL_COMMITMENT:?}" --manifest "${MANIFEST:?}" --candidate "${CANDIDATE:?}" \
  --slot "${SEAT:?}" --directory "${SEAT_DIRECTORY:?}" --decision "${DECISION:?}"
```

出力の `slot` と `signatureHex` は集約用の1票。YES集約には異なる3席が同じ提案に対して署名した票を使用する。委員の署名に手数料入力は不要。提案の期限は送信・収録時にも適用される。

集約要求JSONには `anchor`、`expectedCommitment`、`candidate`（候補JSONのパス）、`yes` を指定する。`operation.action` は `assemble`、`operation.votes` は各委員から受け取った票の配列、`operation.funding` は承認済みの手数料入力1件とする。

```bash
misaka --network testnet-12 --rpc "${WRPC:?}" --output json mining prepare-mad2-model-quorum \
  --pinned-block "${PINNED_BLOCK:?}" --manifest "${MANIFEST:?}" --request "${QUORUM_REQUEST:?}" \
  --output-packet "${QUORUM_PACKET:?}"
```

集約取引のIDと決定markerを記録する。提出時は `mining submit-paid-hex64 --packet "${QUORUM_PACKET:?}"` を使用する。収録後は同じ提案anchor、descriptor、決定markerが選択台帳にあることを確認する。

5取引の収録後、上記の `verify-binding` と同じ引数で `verify-budget` を実行する。現在の選択先端に対応するcarriageと、初回bindingの搬送・受理ブロックを指定する。委員会登録・提案・開示・YES集約までの受理を同じ先端で確認し、各取引の入力、釣銭、手数料、5件合計を表示する。入力には承認済みの2原資とそこから生じた釣銭を使用する。

### 受賞原資の準備

成功Finalと元の予約が選択枝で確認できたら、原資を供給するtestnet-12 producerと同じホストで次を実行する。`ORIGINAL_BLOCK` は対象ClaimのOriginalを収録したブロック、`REQUEST_PATH` は稼働producerの `MISAKA_T12_MOE3_SOURCE_REQUEST` が指す未使用のパスを指定する。

```bash
misaka --network testnet-12 --rpc "${WRPC:?}" --output json mining moe3-source-template \
  --original-block "${ORIGINAL_BLOCK:?}" --output-request "${REQUEST_PATH:?}"
```

CLIは同期したテンプレートの補助金と支払scriptを照合してから、選択親と原資契約を含むJSONを一括で作成する。producerはその親で生成するときに台帳上の受賞資格を再確認する。生成前に親が変わった場合は旧依頼を退避し、受賞の有無を確認して現在の親で取り直す。依頼ファイルの作成だけでは受賞・決済は成立しない。

### Finalと受賞の手数料見積

1入力・元所有者への釣銭1出力、追加rent・置換なしの場合、payload長を `L` Bとして手数料を1件あたり `max(250000, ((18201 + L) * 25) // 2)` sompiで見積もる。事後Court契約（v4）の登録contextは4,359 Bで、受賞時の参照は240 B＋4,359 B＝4,599 B。実登録のjob token数を `N` とする。

| 搬送 | payload長（3取引、順にB） | Nが1〜447のときの手数料（sompi） |
| --- | --- | --- |
| Final | 8、240、8＋4N | 250,000＋250,000＋250,000＝750,000 |
| 受賞 | 8、4,599、8＋4N | 250,000＋285,000＋250,000＝785,000 |

新規契約の6取引合計はこの条件で1,535,000 sompi。公開送信前に各入力・手数料上限の承認を確認し、署名時には実context長・token数・入力額・釣銭で照合する。モデル認可の承認済み5取引には別の入力と用途が指定されている。

### 同じFinalの受賞取引を提出する

専用補助金を含む実ブロックが選択tipになったら、そのhashを `SOURCE_BLOCK` に固定する。`FINAL_REQUEST` は同じClaimで使用したFinalの要求JSON、`AWARD_FEES` は受賞用に承認を得た異なる3件の手数料入力のJSON配列とする。モデル認可5取引の費用枠はこの3件を含まない。以下は新しい作業ディレクトリで実行する。オンラインCLIは指定tipの完全なblockをRPCで取得し、header、取引Merkle root、Original参照、専用補助金を署名前に照合する。

```bash
set -euo pipefail
umask 077
jq -e --slurpfile fees "${AWARD_FEES:?}" '
  select(.operation.stage == "final" and ($fees | length) == 1 and ($fees[0] | length) == 3)
  | .operation.stage = "award" | .operation.fees = $fees[0]
' "${FINAL_REQUEST:?}" > award-request.json
misaka --network testnet-12 --rpc "${WRPC:?}" --output json mining paid-hex64 \
  --pinned-block "${SOURCE_BLOCK:?}" --request award-request.json --output-packet award-packet.json > award-review.json
jq -e --arg c "${CLAIM:?}" --arg a "${ATTEMPT:?}" --arg src "$SOURCE_BLOCK" '
  .result.claim == $c and .attempt == $a and .result.source == $src and (.result.transactionIds | unique | length) == 3
' award-review.json >/dev/null
misaka --network testnet-12 --rpc "$WRPC" --output json mining submit-paid-hex64 --packet award-packet.json
```

送信結果の3取引IDを保存し、原資blockの選択子で受賞受付を確認する。選択tipが先に動いた場合は、元packetの取引の収録・支出と同一Claimの既受賞を確認してから原資を再準備する。

### POSITION配布の確認

市場約定を記録したブロックに選択子が付いた時点で、売買前に配布額を照合できる。4台のJSON RPCをローカルポートへ転送し、同じ公開profileを読むreaderを指定する。ENDは市場約定の状態を確約する選択子またはその子孫とする。

公開設定をファイルで適用した4台には、同じ設定の通常ファイルを `--profile` で指定する。読取専用の `t12_paid_final.py` と `t12_smol_order_series.py` が対応する。後者は開始時に一度だけファイルを読み、同じ内容でFinal、POSITION、報酬と市場決済を検査する。Finalの2回の読取りで `profileSha256` と4台のgenesis、params、scheduleを照合する。設定を読み込めない旧readerでの代用は不可。4台とも組込設定を使う場合のみ引数を省略する。

```bash
python3 scripts/drills/t12_smol_order_series.py --distribution-only --profile "$PUBLIC_PROFILE" \
  --ports "$PORT1" "$PORT2" "$PORT3" "$PORT4" --fixture "$READER" --output "$NEW_DIRECTORY" \
  --claim "$CLAIM" --attempt "$ATTEMPT" --marker "$FINAL_MARKER" --final-child "$FINAL_CHILD" --end "$END"
```

`position-distribution.json` に元のFinal、受賞coinbaseの受付、買付額、LP分、MinerのBondに帰属したPOSITION、約定前後の市場状態を記録する。役務支払と実売買は後続の通常のorder-seriesで照合する。

### EXEC closeとprogramの同時収録

`register-paid-hex64 --output-packet` が保存した署名済みJSONは、testnet-12のheartbeat minerに設定した `MISAKA_T12_HEARTBEAT_MAD2_PACKET` のパスでも読み込める。同時収録を使う場合は、運用担当が当該パケットをそのパスに原子的に配置し、個別取引のmempool送信を省く。minerは指定親のclose、program、同梱されたPanel支払指示を一つの候補に含め、Nodeが検証したfreezeをcoinbaseに確認してから採掘する。親が変われば元のパケットを新しい親へ転用できない。掲載後は選択枝のEXEC close receiptと元の登録keyを照合する。

同じ掲載先は、当選後に `paid-hex64 --output-packet` が保存したOriginalにも対応する。Original・元の登録を含むjob reference・producer同意の3取引を同梱し、署名済みの資料供給契約がある場合はその第4取引も含める。掲載先では登録本文から得た期限、四Rootから再計算したTicket、固定target、Claim ID、所有者署名を確認する。採掘後は、選択枝のOriginal receiptでClaim IDを照合してからPanel割当に進む。

G14に選出された1席が `paid-hex64` のReplayで全量再実行を終え、一致を確認して保存した承認パケットも同じ掲載先に渡せる。承認と元Claim参照の2取引を同時収録し、選択枝のdutyからNodeが検証した承認markerと、保存したmarkerを照合する。公開Court・Finalの追跡には同じClaim IDを使う。

公開Courtの終端後、CLIのFinal操作で保存したパケットも同じ掲載先へ渡せる。Final要求、元Claimのjob reference、work disclosureを同一ブロックに収録する。期限は元のEXEC資金予約の失効DAAで、当該DAAには掲載できない。選択枝に記録されたFinal receiptとブロックを確認してから受賞・決済へ進む。

### EXEC登録前の資金期限

`courtBucketAtParent` の `quoteDeadline` は資金を使用できる最後のDAAである。`hardDeadlineRangeInclusive` はCourt裁定期限の範囲で、`latestOriginalForQuoteDaa` は署名したCourt期限と原資期限から求めた最も遅いOriginal受付DAAである。残りのTB1・受付条件でもこの範囲は狭くなり得る。

公開Originalの登録期限を `E`、証拠期間を `W` とすると、通常の市場支払は早くても `E + W`。報酬拘束が適用されるOriginalはこのDAA当日も拘束され、最短は `E + W + 1` となる。CLIは受理可能期間中の報酬拘束の発効を含めて `marketClockFloorDaa` を求め、そこまで届かないquoteを署名前に拒否する。資金計画にはさらにFinalの収録、settled anchorの成熟、受賞原資ブロックとその決済ブロックの収録余裕を見込む。

例としてSmolLM2の受付回帰fixture（hard 4,020、material 4,030、liability 4,040 DAA）と観測済みの `W = 3,000` を組み合わせると、Original受付を `A` として最短の登録期限は `E = A + 4,021`。原資は少なくとも `A + 7,021` まで、報酬拘束が適用されれば `A + 7,022` まで必要になる。これは包含余裕ゼロでの計算例であり、公開値は登録時のprofileと選択枝で照合する。[受付fixture](../../../consensus/core/tests/smollm2_court_admission.rs)・[Court期間の観測](../../evidence/palw/testnet12-legacy-court-clocks-23689.json)
