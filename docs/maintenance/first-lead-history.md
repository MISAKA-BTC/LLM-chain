# Testnet12 旧配賦の初回 Lead 履歴検査

**判定は移行保留。** [RFC-0012 §3.2–3.4](../rfc/0012-bonds-budgets-and-slashing.md#first-lead) の第21期候補は未発効。[既存の移行処理](../../consensus/core/src/palw_bond_budget_v1/first_lead_t12.rs) は第20期の保留額を昇格前に読む。旧規則で33,520を通過した後に、同じ規則の発効点を動かしたり、有効額を保留額に戻したりできない。34,240は次の会計境界を示す。新しい移行規則も専用枠もこの検査では設定しない。

## 保存記録と不足区間

調査基点は `96187d0c01`、公開 Testnet12 の MAD2 初回登録後の旧 RC3。SmolLM2-1.7B の例を示す。

| 会計期 | 観測と判断 |
| --- | --- |
| 19（32,080以上32,800未満） | [決定](testnet12-mad2-first-1217.md) は32,506。[4台の配賦受理記録](../evidence/palw/testnet12-fence-30835-rc1/smol-assignment-tb1-744.json) は32,521、20,165,333,013 sompi、bootstrap。全モデル重み合計ゼロの起動期は、モデル別のブロック枠と報酬枠の上限が適用されない。少なくとも開設から期末までの受理履歴が必要。 |
| 20（32,800以上33,520未満） | [32,945の記録](../evidence/palw/testnet12-fence-30835-rc1/lead-room-32945.json) と保存済み4台の33,278で総重み78,224,032,168,313,952。対象の当期配賦行なし。旧規則の通常 Lead に使える対象枠はゼロ。 |
| 21（33,520以上34,240未満） | 旧規則での実際の昇格後に4台で再取得する。保存親33,240の[局所再生](../../consensus/core/src/palw_state_v2/tests/first_lead_capture.rs)の重みを使えば、旧規則での期末上限は614,222単位。専用1件を先に分離する候補での613,369単位とは区別する。どちらも公開第21期の実測には含めない。 |

第20期の検査入力は `session2/first-core-02/1797802889354935000.census.json`（SHA256 `76c720fb09c313efcc42789fd17d39f3a2372fd5295200f38eb697edabbe32c8`）。4台一致は観測時点ごとの条件であり、過去の受理記録と現在の親が同じ選択枝にあることは独立に確認する。

## 上限で除外できる範囲

旧 RC3 の [V3 配賦](../../consensus/core/src/palw_bond_budget_v1/allocation_v3.rs) で期内固定の重みを A、正の全モデル重み合計を S とする。専用枠なし、ブロック機会上限が有効な期に、予約を引く前の通常枠は DAA に対して単調に増える。同じ DAA のブロックを複数数えてもブロック枠は増えない。報酬累積は別に扱う。

```text
第21期の上限 = floor(720 × 1,000,000 × A / S)
固定入力の例 = floor(720,000,000 × 154618351126956 / 181245787059579367)
             = 614,222
```

[自ブロックと合流元の通常 Attempt](../../consensus/core/src/palw_state_v2.rs) は1,000,000単位を必要とし、[予約計画](../../consensus/core/src/palw_bond_budget_fold_v1.rs) で不足を拒否する。したがって、当該モデルへの予算帰属と適用規則を期内全体で確認できれば、上限が厳密に1件未満の期に限り、この経路での受理を除外できる。上限がちょうど1件のとき、予約後の残量が1件未満のとき、[起動期](../../consensus/core/src/palw_bond_budget_v1.rs) ではこの推論を使えない。

生涯未使用の判定には次が足りない。

- 登録・開設・認可と原契約の対応、全対象の開設順、再登録を含む同一モデルの履歴。artifact root の所有行と予算のモデルIDが異なる場合も追う。
- 全期間の選択枝と受付時規則。起動期、他の担保、Rider、ユーザー負担の経路など上限だけで扱えない範囲は、初回利用に算入するかを受付契約と照合する。選択子の自ブロック、Blue・Red の合流分を含め、受理・見送り・予約・振替・解放・失効と再編を再生する。現在の予約ゼロや資本平均の履歴では代替できない。旧規則では前期のブロック予約行は期替わりで消え、起動期の受付ではモデル別ブロック予約行を作らない。
- 実際の将来境界の親までの残りの全遷移。34,239の観測後も同じ DAA の子があり得る。既存債務と総予算の両軸、失効、同時対象、再起動・再編・IBD を確認し、履歴不明は保留する。

## オフライン再検査

[検査スクリプト](../../scripts/ops/testnet12_first_lead_history.py) は `observations` に同じ4台の保存結果を収めた JSON を読む。第20期は既存の [candidate](../../scripts/ops/testnet12_first_lead.py) が読める33,420未満の保存観測を使う。保存された試験用の規則や Fence は出力しない。任意の第21期入力は旧規則の `observe_legacy_roll` が返す観測配列を同じ形式にしたもの。取得元・import 世代・旧設定・昇格・7モデルの全重み・両資源は `audit_legacy_roll` と共通に検査する。

```sh
python3 -B scripts/ops/testnet12_first_lead_history.py before.census.json
python3 -B scripts/ops/testnet12_first_lead_history.py before.census.json after.census.json
(cd scripts/ops && python3 -B -m unittest test_testnet12_first_lead_history test_testnet12_first_lead test_testnet12_mad2_producer)
```

第21期入力がなければ `legacyRoll` は null。入力があれば `grossEpochBlockUnits` と `belowOneFullLead` を読み、報酬予約、選択時・候補時のブロック枠減少、残量ゼロを `flags` で区別する。残量ゼロでは不足分の全額を復元できない。期をまたぐ候補時の差額は null。終了0は入力検査成功のみを表し、`missingEvidence` と移行保留を残す。通信、署名、配備、権限変更は行わない。

## 初回有償EXEC v4の未使用判定

[RFC-0012 §3.5](../rfc/0012-bonds-budgets-and-slashing.md#first-paid-exec) の新規市場と、既に開設されている旧市場を分ける。後者は最初の開設以前から固定点までの選択履歴を使う。旧契約の現在残額や第21期の配賦だけでは初回権を確定できない。

```sh
python3 -B scripts/ops/testnet12_first_lead_bootstrap.py before.census.json \
  --after after.census.json --native pin.json lead-history.json --exec-census
```

- 4台の観測と停止DBの固定点を照合する。各予算所有モデルの `classMismatches` は全Attempt・Riderの受理時クラスと予算所有モデルが異なる件数。1件でも異なる場合は移行判定を保留する。旧出力でこの欄がない場合、その行全体が1件のAttemptで、保持された受理記録と所有モデルが一致するときに限り比較できる。
- EXECの失効や残額解放、FastJobからの引継ぎでも一度使った権利を再付与しない。固定点から発効までは同じDAAの別ブロックも含め、保持窓の履歴を照合する。祖先関係の不一致、窓外や帰属不明を未使用扱いしない。
- `unusedMask` と `census` は比較値。履歴の完全性、全4台の同一選択枝、正規の発効設定を別途確認する。この処理は署名・公開発効を許可しない。
