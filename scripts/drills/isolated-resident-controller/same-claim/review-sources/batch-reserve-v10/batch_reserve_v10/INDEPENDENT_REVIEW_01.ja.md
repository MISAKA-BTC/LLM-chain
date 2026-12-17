# 通常置換 batch v10 の独立レビュー

対象は `normal_replacement_batch_locks_v10.py`、SHA-256 `d30e90be6513f966a9f5ec5109c402bbeb757638bf774870a5d8c64400ca04f2`。この署名前の必要条件の追加について、残る blocking finding はない。native 実行・署名・送信・受理を実証する報告ではない。

## ソース上の順序

実 `execute()` は、依存ファイルの再照合、4 peer の `current()`、実際の checkpoint と直前の受理済み source の一致を先に確認する。その直後に `remaining_replacement_reserve()` を呼び、成功記録を保存した後で step の各出力先・intent・quote・send へ進む。不成立の場合、その step の before-signature hold だけを残して例外で停止する。batch 全体の binding は先に保存されるが、新しい step intent や quote に到達しない。

retirement の残数には固定の後続 registration 11 操作も含む。実 ordinal から計算するため、今回要求した部分 batch の count を小さくして後続必要数を隠すことはできない。今回の残り22操作は blue 5670 まで、registration 11操作は5703まで、最後の1操作は5733までが、この必要条件の最終許容値である。それぞれ次のblueは拒否する。

DAA は blue へ換算せず、厳密な整数と排他的上限を検査する。上限は、既存 `prepare()` が native snapshot から保存した `initialCalendar.rounds[2].releaseFromDaa` をそのまま使う。今回の原 calendar では2957である。helper単体が2957をハードコードする設計ではないため、実行用 batch の当該値が原 native calendar の2957であることは、既存の batch SHA・準備証拠との照合範囲に含まれる。異なる calendar の承認を意味しない。

`source blue + 3 × (remaining − 1) + 16 < 5750` は必要条件だけである。native worker 混在や今後の採用まで保証しない。判定から署名まで clock を予約する仕組みを新設しておらず、既存の held-source 再確認と各 helper の照合が引き続き必要である。元の per-edge native 制約、2 child の確認尾部、1回だけの送信、partial があれば自動再署名しない経路は変更されていない。

## 独立実行

作者の `review.py` 自体を変更せず実行した。新規作成される最終 report の出力先だけを `independent-review-01.json` に転送し、作者の report を保持した。process・network・ctypes native loader・OS操作を全体で禁止した。24/24 PASS、禁止呼出し0。実 `execute()` の bad-blue / bad-DAA 経路は quote に到達せず、許容限界の経路は最初の quote の transport interception で停止した。

helper と gate の各1箇所を除く逆変換は、元の v9 全 bytes と一致した。v9 SHA-256 は `3e302ff282c14cafde25ebff9ab4f61a017080f284dfe4a28d0a6bdf7404b484`。実行前後に対象、harness、fragments、作者 report、v9 の SHA が一致した。

- 独立24ケース report: `independent-review-01.json`、SHA-256 `2d38d8a4971a6cc7f66e99318cd86214987d26e36a6957c827a304cfda018865`
- 禁止 API・出力先・入力 SHA 記録: `independent-review-01-guard.json`、SHA-256 `1eb52d5e580ac923a78d3af2ac0437753b1860882b4403af08b77038e4c48e23`

今回の承認範囲は、原 Gen5 通常置換の署名前に必要条件を追加する v10 だけである。future/GC2 policy、KEY06、C1、最終決済の承認を含まない。
