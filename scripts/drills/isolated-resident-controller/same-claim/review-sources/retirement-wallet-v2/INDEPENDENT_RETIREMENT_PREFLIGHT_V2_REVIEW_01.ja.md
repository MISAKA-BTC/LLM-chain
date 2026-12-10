# 退役入力選択 preflight v2 独立レビュー

## 結論

対象 `retirement_source_preflight_v2.py` SHA-256 `10a7b24825441e282fb1774aec5f47c6f1bf4ddf2483e3137835105409b7444b` に、今回の範囲で阻害所見なし。保存済み実4台のウォレット・unsigned quote を使う独立オフライン検証は **36/36 PASS**。native、RPC、署名、送信、秘密鍵読取は実行していない。

この承認は、各端末の予約情報を維持し、4台とも同じ一意最大の native selectable input を選ぶことを確認する preflight に限る。実退役・受理の成功を示すものではない。

## 実データと native 根拠

保存済み実 source は blue 5692 / selected DAA 2845。4台の chain row は一致し、Node1 のみ小さい 5,000,000,000 sompi の outpoint を reserved とする。最大 9,999,462,663 sompi の outpoint は全4台で mature=true、bonded=false、reserved=false。実4 unsigned quotes は一致し、fee は 250,000 sompi。

- 実4 quote review: `fixtures/four-quote-review.json` SHA-256 `f0b8284c79ab12ac3d4f3ece6a6dadfa694c440a50b0ef244d92a7e3a9b7769f`。
- native `misaka/apps/cli/src/wallet.rs` SHA-256 `d11416f1b9d5f5c868cf30121ea8b8e832a65f62a5872ec1c1e6bbdaec6fc838`。46–75 行を Mac の保持ソースから独立に読取。reserved は当該 node 自身の PALW panel fee 予約であり、Funding::selectable は `mature && !bonded && !reserved`。730–747 行の表示集計順は bonded → reserved → mature → immature。
- native `misaka/apps/cli/src/bond.rs` SHA-256 `1523cc6cec5a9fca1d4fbe893b023a586678a3aa2af29214b637797c264d8d98`、984–1012 行は selectable のみを amount 降順で選ぶ。
- 保持した `normal_owner_replacement.py` SHA-256 `bad7c3b05fada8579693ad6f337b4e48b93d502a1ec2d0fdb37f70823f0078ce` の run_retire は、署名前に4台の raw wallet views を再取得し、preflight の4配列とそのまま比較する。全4台間の表示を同一化する処理はなく、新 preflight の raw per-node reservations と接続できる。

## 変更の境界

追加 helper は complete inventory（total <= 10,000、recent 件数一致、重複なし）、型、全 native category totals を実 row から再計算して検証する。reserved 以外の各 row と nonlocal envelope は全4台一致が必要。各台に unique-largest selectable input を要求し、4台の選択結果が完全一致し、選択 outpoint が全台 reserved union の外にあることを要求する。予約の解除、書換え、予約された入力の代替選択は行わない。

元 preflight の protected outpoint、heldByVesting、coinbase、native unsigned quote、fee cap、同じ source の前後比較は変更されていない。raw walletViews に加えて、walletSelection と実行 producer ref を明示する。

変更箇所を正確に逆変換すると、原本 SHA-256 `66f2d207a1f2854f80d5c636c9f3d995bf63a8420e526e3a86420a37719d3069` の全 bytes に一致する。h64/token も、保持原本 same_claim_orchestrator SHA-256 `b657d89da8139ed1b88f4dc42df9e7c795297d33376c6e521e3aa654b6cb41e8` からの実関数 AST と一致する。

## 独立検証

- 実4台の local reservation 差で旧全 view 比較が失敗することを再現し、v2 の同一選択が成立。
- 予約された選択入力、bonded、未成熟、amount/DAA/settlement/vesting drift、wallet truncation、誤集計、boolean/int 代用、未知 lock fields、重複 outpoint、最大額 tie を拒否。
- 実 unsigned_quote 関数を、保存済み native 応答を返す明示 transport fixture と inventory authority fixture で実行。protected / vesting / coinbase / stale source は quote 前に拒否し、fee cap と後段 source drift も拒否。
- subprocess / os process creation / socket を禁止した外側 guard の試行数は 0。入力ソースと全 fixture SHA は前後不変。実 CohortContext や native wallet/quote を新たに呼んだ主張はしない。

| 証拠 | SHA-256 |
|---|---|
| review_native_dependencies.py | a82102d659edf104127b840dc5eff163465c681caf2363dc0ac35ea46d6addd3 |
| independent-native-dependencies-review-01.json | d9f79ae9edaf2ae20403dc229130c9079832a4c30875ce3032acbf4140f50541 |
| independent-native-dependencies-review-01.log | 862e0bb5e0491c3f06804cf50175c6e83ddd0fa6dcd7159a24e732c26feed730 |
| independent-native-dependencies-guard-01.json | a2eb9df00447ac31f1ea7cd1fc0ed521d60f883f188a90c81be34d30f39d33f1 |

旧失敗 batch と旧 preflight / 旧 harness の証拠は保持する。実作業では新鮮な v10 remaining_reserve と source / pool / inventory / raw wallet 再検査が引き続き必要。

