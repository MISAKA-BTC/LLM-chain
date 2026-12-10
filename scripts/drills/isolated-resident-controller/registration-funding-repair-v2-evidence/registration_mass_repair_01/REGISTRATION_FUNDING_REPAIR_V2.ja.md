# Owner0 登録 funding の通常修復 — source-only 手順

## 対象と実証済みの出発点

対象は既存 P2 同一 Claim の機能・会計試験である。全4台、Miner、Panel の鍵は1人の所有であり、主体の独立性は主張しない。Minimal bootstrap lease / canonical setup はこの修復の依存ではない。

owner0 の元 funding は blue5698 / selected DAA2848 で通常受理済み。元の担保 C は58,682,185,848,000 sompi、元 funding output は C+5,000,000 sompi。登録見積もりは署名前に native storage mass842105で拒否された。原受理・失敗イベント00484・元 helper・batch v10 は変更しない。

| 証拠 | SHA-256 |
|---|---|
| E/continuation-register-v10-01-01-owner-funding-0-accept/accepted.json | ccfd872e9208867b2ce8bdc0b942694ff5dbf7f4c14e40b4a0eef4444e9fd439 |
| E/continuation-registration-repair-prequote-02/review.json | a710bf3bf7db4dea64157e0a77bfa9f9078913a49cdd6df8e5f7b0f5a5380699 |
| 元 normal_owner_replacement.py | bad7c3b05fada8579693ad6f337b4e48b93d502a1ec2d0fdb37f70823f0078ce |
| new normal_owner_replacement_v2.py | e7c4a4582d2a67f8df29091cca19fabd97f20c7a9a21a54a6f6e6952def0a0c5 |
| 原420P plan | b6d12d89ba58c867ad829ba86618b2db5c08152440629940a74bccad4fc54ac0 |
| current replacement config v6-02 | 39dd76f0a73ea8693351068e2e0ffc1e64c64cd5bd4690621392bf2455299aa7 |
| retained keys receipt | f8e4ded5e65cf7a4fbc45840347dbcbe3e35476ee1180847561b1c69d0c58966 |

`E=/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`。

## 修復範囲

1. 原 funding が持つ treasury change だけを入力に、owner0へ100,000,000 sompiを通常 topup する。
2. 元 owner0 funding C+5m と受理済み topup100m の**exact 2 inputs**を通常 self-send に使う。output0=C+50m、output1=55m−actual fee≥50m。2入力・2出力は native quote と署名後の実バイト、4台の受理出力を個別に検証する。
3. 原 input2本が実際に消費済み、新 output2本が現在存在することと、元 funding / topup / consolidation のそれぞれの unique selected acceptance を4台で読む。`funding-repair.json` は新 owner の修復観測証跡であり、元 receipt の書換えではない。
4. owner0 登録見積もりは元 `--funding-acceptance` と明示 `--funding-repair` を同時に渡す。実際の新 funding を別フィールドで保持し、元担保 C と既存 fee cap5m を維持する。
5. owner1～3の新 initial funding は C+100m。100m は返却可能な ordinary float、fee ceiling は5mの別フィールド。既存 native register-sign / register-submit、acceptance schema、所有者、登録順序、責任は変えない。

`normal_owner_replacement_v2.py` は既存 `run_register`, `acceptance`, `run_native`, `secret_input`, `run_capability`, `quote_capability`, `load_keys`, `current`, `all_retired` の AST を変えない。新 pacing materializer v2 は集約の新 submitted schema を再検証して Gen5 worker v9 に渡す。batch v11 は正常登録済み owner0 の prefix2から残9操作のみを実施する。batch に修復分岐は追加しない。

## native 一次ソースと mass

`misaka/apps/cli/src/operator/bond_remote.rs` の price は native standard tx mass480000を超える funding を拒否する。`wallet/send_quote.rs` の Quote::permitted は block500000を比較するため、修復 helper は compute/transient/storageをそれぞれ≤480000と明示確認する。wallet send は保存 quote と現在 quote を鍵読取り前と署名前に再照合する。

元 funding の登録後 change は4.75mで、storage842105となる。今回の self-send change≥50mは storage≤80000、次の register change≥45mは≤88888、owner1～3の register change≥95mは≤42105という算術余地がある。ただし**実 native quote が最終の可否**であり、これらの計算は native acceptance の代用ではない。

一次ソース pins と bounded excerpts は同 bundle の `NATIVE_SOURCE_EXCERPTS.json`、詳しい理由は `REGISTRATION_STORAGE_MASS_SOURCE_BOUNDARY.ja.md` を参照。

## 有限条件とロック

topup前12、consolidation前11、owner0登録前10の残操作を保守的に数え、各 source で `blue + 3*(remaining−1) + 16 <5750` と `blue+16<5750`、actual selected DAA<2957を確認する。5698では最後の source と16 reserve の合計が5747。最小3 children/操作は将来の native throughput を保証しない。新しい carrier が16 children必要になれば後続は停止し得る。

各単独 quote/run/accept/finish 呼出しは既存 root の native-validation→fleet の両ロックを保持する runner で行う。scope と worker v9 は自分で同ロックを取得するため、その呼出しの間は外側ロックを解放する。batch全体を外側ロックで囲まない。すべて serial。未解決の intent/pending、source drift、別 operator、permit、ROLE freeze、未知出力があれば停止し、元署名を再実行しない。

source 条件は original8 Retiring＋preserved4 Active、owner0が未登録、4台の同じ selected parent、空 mempool、permitなし、正確な owner inventory、保護 input 非使用、原 calendar Gen5/ROLE5750。clock・DB・鍵・元 journal を変更するコードは追加しない。

## root コマンド契約

以下は未実行の手順である。各 helper/source pin と独立レビューを確認してから root が行う。既存の出力名があれば、その intent/receipt を読み、同名処理や署名を再実行しない。独立レビュー中は operational path に draft を置かない。

```bash
E=/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210
PY=/opt/homebrew/bin/python3
CFG="$E/continuation-replacement-config-v6-02.json"
KEYS="$E/continuation-replacement-keys-v10-01/keys.json"
ORIGINAL="$E/continuation-register-v10-01-01-owner-funding-0-accept/accepted.json"
NORMAL="$E/normal_owner_replacement_v2.py"
```

### 1. topup の正式見積もりと1回だけの通常送信

root が保存済み unsigned prequote を先に取得している。以下は新 helper 固有の review/producer/source proof を持つ正式な新規 review である。

```bash
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" quote-storage-topup \
  --keys "$KEYS" --original-funding-acceptance "$ORIGINAL" \
  --out "$E/continuation-registration-repair-v2-topup-quote-01"
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" run-transfer \
  --review "$E/continuation-registration-repair-v2-topup-quote-01/transfer-review.json" \
  --out "$E/continuation-registration-repair-v2-topup-send-01" --execute
```

topup は既存 transfer-submitted-v1 を出す。実 pending を確認後、通常の `prepare_native_worker_scope_locks_v6.py` →元 `prepare_replacement_pacing_plan.py` → `advance_same_claim_workers_locks_v9.py review/execute` を新規 output 名で実施する。exact runtime context と current config、beforeBlue5750/beforeDaa2957を渡す。実 operation のPASS/全target受理/2 proof-tail/空pool/permitなしを確認してから次を実施する。

```bash
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" accept \
  --submitted "$E/continuation-registration-repair-v2-topup-send-01/submitted.json" \
  --out "$E/continuation-registration-repair-v2-topup-accept-01"
```

### 2. exact2入力 self-send

```bash
TOPUP="$E/continuation-registration-repair-v2-topup-accept-01/accepted.json"
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" quote-consolidation \
  --keys "$KEYS" --original-funding-acceptance "$ORIGINAL" --topup-acceptance "$TOPUP" \
  --out "$E/continuation-registration-repair-v2-consolidation-quote-01"
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" run-consolidation \
  --review "$E/continuation-registration-repair-v2-consolidation-quote-01/consolidation-review.json" \
  --out "$E/continuation-registration-repair-v2-consolidation-send-01" --execute
```

この submitted schema は `same-claim-owner0-consolidation-submitted-v1`。scope v6の後に、**新 `prepare_replacement_pacing_plan_v2.py`** を使用する。旧 planner はこの schema を拒否する。新 planner は helper/SHA/元 funding/topup/keys/4quote/実 wire/元 selected histories を再認証し、`replacement-consolidation` の ordinary primaryを作る。worker v9、3～16 children、期限は不変。実通常受理・proof-tail確認後：

```bash
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" accept \
  --submitted "$E/continuation-registration-repair-v2-consolidation-send-01/submitted.json" \
  --out "$E/continuation-registration-repair-v2-consolidation-accept-01"
CONSOLIDATED="$E/continuation-registration-repair-v2-consolidation-accept-01/accepted.json"
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" finish-funding-repair \
  --keys "$KEYS" --original-funding-acceptance "$ORIGINAL" \
  --topup-acceptance "$TOPUP" --consolidation-acceptance "$CONSOLIDATED" \
  --out "$E/continuation-registration-repair-v2-finish-01"
```

finish は read-only native observations と新 evidence fileのみ。元コインが残っている、違う受理経路、unknown source、4台の差、残reserve不足などはHOLD。

### 3. owner0を通常登録し、残9操作へ接続

```bash
REPAIR="$E/continuation-registration-repair-v2-finish-01/funding-repair.json"
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" quote-register \
  --keys "$KEYS" --owner 0 --funding-acceptance "$ORIGINAL" --funding-repair "$REPAIR" \
  --out "$E/continuation-registration-repair-v2-owner0-register-quote-01"
"$PY" -Bu "$NORMAL" --cohort-config "$CFG" run-register \
  --review "$E/continuation-registration-repair-v2-owner0-register-quote-01/registration-review.json" \
  --out "$E/continuation-registration-repair-v2-owner0-register-send-01" --execute
```

owner0登録は元 registration submitted schema、元 planner、scope v6、worker v9で通常受理する。最後に new normal v2 の `accept` を使い native Active/登録担保/owner/operator/candidate ceilingを確認する。その actual registration acceptance と元 `ORIGINAL` だけを、batch v11の順序通りの `completedPrefix` 2件にする。topupやconsolidationを既存owner-fundingとして付替えない。

batch v11は registrations stage、count9、実keys、原plan、scope v6＋worker v9のreview済みpinでprepareし、実内容が owners1～3 funding/register/capability の9操作だけであることを確認する。実 source/reserveはbatch自身が各署名前に再確認する。run_register/acceptanceが元schemaを保つので、通常 prefix2の解釈を変更しない。

## 検証の範囲

author59 tests は、保存済み actual4 topup quote を全形状のまま使い、実 helper の source条件→quote→run control→pending wire→元 acceptance→typed repair→登録quote→prepared-only登録を通す。owner1～3も実funding/acceptance/registration-quote関数を通す。4台source drift、保護 input、原8/4 status、未知/重複 input、bool/negative/mass、期限reserve、元履歴の付替え・spent proof改変を拒否する。

後続block/quote/transaction/signature bytes/native bundle/UTXOは明示synthetic transport。既存 runtime snapshot と authenticated Bond reader は既存authorityへの明示transport境界であり、その暗号proofを新たにpositive再検証したとは主張しない。新しい repair checker を成功stubへ置換していない。global process/network/OS execution禁止、実signature/submission/clock writeは0。実native quote、署名、受理、登録完了はrootの実行証拠が別途必要。
