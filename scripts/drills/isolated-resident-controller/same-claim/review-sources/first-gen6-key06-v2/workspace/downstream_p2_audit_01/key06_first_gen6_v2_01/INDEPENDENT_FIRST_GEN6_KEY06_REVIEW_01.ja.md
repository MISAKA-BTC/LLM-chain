# 最初の Gen6 KEY06 planner 独立レビュー

## 結論と範囲

`prepare_native_key06_plan_v2.py` SHA-256 `39ec0762a14f815344587ab15c6b04d99aa457eb3b2832474554bde44b5b182b` は、**最初の Gen6 / original tail-v1 / pre-capacity runtime-v6** の限定経路について阻害所見なし。独立オフライン検証 **49/49 PASS**、エラー・失敗・skip・禁止 API 試行は全て0、入力 SHA は前後不変。

これは read-only planner のコード・接続レビューである。新しい KEY06 の署名、送信、native CLI、RPC、clock、node操作は実行していない。実 planner main と現在の runtime 全履歴を今回の fixture で実行したとは主張しない。KEY06 native 選択受理は未証明のまま残す。

## 実保存証拠の独立照合

Mac の以下の public JSON を read-only で別途再ハッシュし、actual schema と原点を確認した。

| 証拠 | SHA-256 | 確認事項 |
|---|---|---|
| continuation-cohort6-physical-fees-v4-01.json | 40d61f38ea1a8743880e17ec74a0ad2919b2f42f631e2ce5d6a2bca0ef0802f1 | physical-fee-coins-v1、cohort6、実4台 selected acceptance、下記原 plan |
| continuation-cohort6-physical-fees-v7-01.plan.json | 5a5acf14e8830461fc4da29d275461709c1c84fd4a1ca74bf13f48e00aed9ee9 | cohort6、physicalCoinCount61、runtime-v6、initial owner recovery固定 |
| continuation-replacement-config-v6-01.json | 45bcc19049f455d5f57f6dbef0b2173c16370ff54a04ebd893281158b2cca328 | cohort-config-v1、同じ genesis、capacity=null、initial recovery固定 |
| continuation-owner-recovery-completion-01/operation.json | 93a742b1f005a812400bb8fd3dde26815bd492823e550cc7fedff35807568985 | 元 owner recovery operation、PASS |

確認した原点は全部 `/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210/` 配下。live state を新たに問い合わせたものではない。

## 変更と接続

- 原 tail producer は e19c3a7f… の `prepare_key06_tail_funding_v1.py` のみ。後続版/PENDING/別パス/別 digest を許可しない。
- runtime-v6 522fa73e… の実 `current_context` を必須呼出しし、original owner93a742、candidate、CLI、genesis、同 context を照合。capacity または GC2 installation を持つ状態はこの入口では拒否する。
- 現 calendar epoch は厳密な整数5、funding generation は厳密な整数6、実 selected successor assignment の一致を要求する。
- 61物理feeの実 receipt/plan と最初の runtime/config の原点を固定する。読取済み status だけを後続 runtime の認証代用にはしない。
- scope-future-v4 ecb8a5b2…、worker-future-v6 2c59eebe…、native KEY06 authority98fb1db6… を確定 SHA で結ぶ。pending 証拠は実 producer ref と authorityVerifier、firstGen6PreCapacitySource を保持する。
- 以前に独立検証した native `is_orphan` strict false 修正を適用。元の12 command結果・intent、全34,436 byte signed payload、seat/Bond/proposal/fee-input/output、native4 preview、二重入力排除、保持 source と before/after 比較は変えていない。
- authority98fb の source pin7件と一致し、workerの実 typed KEY06 callback は各 edge で現在の親・candidate DAA・native committed rootに対する4peer previewを再検証する。plannerは選択受理を偽らない。

## 検証の内訳と限界

原19件の実保存 native mempool/real wireケースを保持し、新30件の first-path/source接続境界を追加した49件を独立再実行。新 helper は actual v6 current_context 呼出しの返却形を明示 observation fixture とし、原 native history の認証自体は exact pinned production reader に残している。元の58件 authorityレビューと26件 worker-hookレビューの範囲は変更していない。

first-path guard と metadata / new pins / 既承認 native orphan 修正を戻すと、原 planner の全 function AST に一致する。原 producerを再実行したり、4枚のsigned KEY06を再準備したりする変更はない。

| 独立証拠 | SHA-256 |
|---|---|
| test_first_gen6_key06_plan_v2.py | ebc753df48283e69140442896d96f390c43934c5bc3a64abe25986cd82adbe39 |
| independent-first-gen6-review-01.json | f2068599894835351159c631357cb82da2cfd1c69e8ddcd3465402bab4d8e70e |
| independent-first-gen6-review-01.log | 413493dc3e5eea53f717ceaf62134512de49113511b37f4f3a5bdbde20a7ad79 |

後続世代・capacity採用後・GC2 installed context は別経路のレビューが必要であり、この最初のGen6専用入口の承認には含めない。

