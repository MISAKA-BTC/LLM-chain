# Testnet12 初回委員登録の復旧判定

2026年12月17日 JST、T12-MAD-020。**ユーザー決定「限定初回登録を復旧方針として採択する」。発効値と公開操作は未承認。** 旧条件での初回登録は終了している。通常交代には承認元の現任委員が必要で、未登録状態から始められない。[RFC-0007 §§5・6・16・16.1](../rfc/0007-bft-model-admission.md) と [ADR-0007](../adr/0007-bft-only-model-admission.md) に従う。委員が成立した後に定足数を失う場合の特例復旧は未採択であり、今回の未登録とは分ける。

## 公開旧版での観測

主担当が08:50:48〜56に採取した `fence-1235/admission31.json`（SHA256 `04d420b3dbba5235de2f23b65281d4050c0a4633c56edef61a75b80ce9808d5b`、終了0）では、4台から次の異なる時点を照合した。

| 対象 | 観測結果 | 判定できる範囲 |
|---|---|---|
| 選択先端の親 | `8d220f34…`、DAA 31,188、Blue 127,708、PALW state root `f2e3c146…` | 旧役務の排他的終端 28,714 を経過。authority・registration・boundary・generation・opening・seat・due・activity の8分類はすべて0件 |
| 選択先端 | `721c9963…`、DAA 31,189、Blue 127,711、仮想DAA 31,189 | 委員未登録。TB1初回復旧も未記録。役務担保額で共通候補24件 |
| 次の受付評価 | DAA 31,190 | 指定7登録の有効YESは0件、採掘認可0件、欠測0件。応答は全件 `effectiveAdmissionYes=null` で、NO決議を示さない |

役務4席の[公開原票](../evidence/palw/testnet12-mad2-service-seats-public.json)の順序は出力番号 0・5・7・6。4件とも各93,906,321,001,040 sompiのUTXOを観測。同意取引用の手数料候補6,081,608,351 sompiは金額・script・旧DAAが一致した。これらは担保余力、未予約、手数料の支出可能性、鍵保有者の独立性・同意、役務選出を確約しない。[以前の手数料3候補の観測](../evidence/palw/testnet12-fence-30835-rc1/producer-facts-0539-1217.json)は別の選択点である。

## 承認と実行の依存関係

1. **未登録に限る復旧方針は採択済み**。旧発効24,618、旧終端28,714、既存の契約・資産・期限は保存する。[当初の実装・回帰の記録](testnet12-independent-audit.md)に続き、今回、未登録履歴での [FirstEnrollmentV1](../../consensus/core/src/palw_tb1/mad2_first.rs) の一度限りの利用を復旧方針とした。旧profileの複数の発効点を一括設定する `assemble_testnet12_paid_profile.py` ではこの変更を構成できない。
2. **発効入力と公開変更の承認**。network・genesis・admission plan、直前の params、schedule、identity の3 ID、独立した発効DAA (A) とその直前の実親の block・DAA・Blue・PALW state root を固定する。[設定検査](../../consensus/core/src/config/params/mad2_first.rs)では公開Court・GC2・ROLE解除V2の後継設定より前に導入し、他の発効点と共有できない。通常更新で使う選択DAA＋100は初回登録の境界を決めない。[RFC-0020 §12.7のPQ専用発効](../rfc/0020-devnet-release-and-migration.md)やTB1復旧の権限も流用しない。配備・有効化は対象バイナリと設定ごとに承認を確認する。
3. **実親と未使用履歴の再検証**。前掲の親は既に子を持つ過去の観測点。将来の発効を跨ぐ実親に転用できない。実親DAAは旧終端以上かつ (A) 未満であり、[合意側の照合](../../consensus/core/src/palw_state_v2/mad2_first.rs)では指定した実親と未登録履歴が一致し、子のBlueが増加し、子のDAAが (A) 以上 (A+4096) 未満であることを要する。親の交代、既使用、旧記録の発見、期限超過では当該条件のまま進めない。境界行は登録行と別に保持される。
4. **担保所有者の個別同意と取引承認**。[通常CLI](../../misaka/apps/cli/src/mad2_enrollment.rs)で選択ヘッダーが境界行を含む親状態を確定した後に、`review-mad2-enrollment` と [`review-mad2-service-bonds`](../../misaka/apps/cli/src/mad2_enrollment/service.rs) を通す。相異なる4席、用途別の鍵、適格担保の余力と未使用UTXO、genesis市場の移行条件を再確認。元本は各20,165,333,013 sompi、合計80,661,332,052 sompi、勤務終端 (A+4096)、通常解放 (A+4160)。未決事件のある席は拘束を継続。4所有者の当該絶対期限と金額への同意、対になる登録・同意取引の重複しない手数料入力、署名・支出・送信の承認を要する。両取引の同時収録、選択枝での登録、再起動・再編時の復元を検査する。
5. **対象ごとの実効化と運転**。初回登録時に対象の明示genesis記録を照合する。追加のモデル採用には BaseCompatible、提案前に固定したMODEL_ADMISSION権限のroster、有効な世代の異なる3/4席のYES、発効条件、停止・廃止の有無を確認する。定足数・署名用途・原期限を維持し、無応答を票に数えない。4台で同じ選択点の採掘認可を照合し、通常Minerの資本配賦、producer担保・権限、実受理は別に確認する。QF1の保留は維持する。

## 読取専用検査

`e089bd4a3` の [観測](../../scripts/ops/testnet12_public_fence_observe.py)はモデル指定時の記録をv3とし、4台で親ヘッダーのhash・DAA・Blueを取得。子の前後2回の状態取得から得る親DAAと照合し、親rootは子ヘッダーに結び付ける。[事前検査](../../scripts/ops/testnet12_public_fence_preflight.py)の `--mad2` では保存した履歴件数と再集計の型も照合する。v1・v2の記録に親DAAの推定値を加えず、親での期限判定は `null` とする。現時点の診断が正常に完了しても発効・登録を認可せず終了1、資料不整合は終了2。

主担当のMac回帰は最初の42件で1件失敗。試験が集計と原票を同じ辞書で保持し、集計変更時に原票まで変更したため、先に4台不一致を検出した。保存済みJSONと同じく独立した辞書に直し、観測・事前検査・手数料の42件すべて成功、終了0。`mad139b.log` のSHA256は `5f97ec0e13281487a2a5cf21e01b46cfa0cc8803e4a62afc4f5d63fa9f5786a4`。旧版v2の親での期限判定は未確認のまま、v3の `mad2review34.json`（SHA256 `067e21a5e73a49adf32bbd0c84cb4d726d1bc87b0663e36712e773dd0811a563`）は親での期限経過を確認し、委員未登録のため終了1。将来の境界親・登録資格はいずれも未確定。
