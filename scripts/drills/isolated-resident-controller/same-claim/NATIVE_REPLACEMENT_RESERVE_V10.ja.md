# 置換処理の署名前に残り期限を確認する v10

`normal_replacement_batch_locks_v10.py` は、既存 v9 の各操作の前へ残り期限の必要条件を追加した。元の4台の照合、通常CLIの一度だけの署名・送信、v9 worker pacer、16 children 上限、選択枝での受理、2つの確認 child、元の5750 / ROLE release DAAを維持する。旧 v9 と実行済みの receipt は変更しない。

## 修正理由

旧 batch は送信前に source blue < 5750 を確認するが、source blue + 16 < 5750 は送信後の pacing-plan 作成で初めて検査していた。最後の操作で不足が判明してから署名済み pending を残すことを避けるため、fresh source の照合直後、step intent・quote・send を作る前に検査する。

残り操作数は固定の stage sequence と実 completed prefix から求める。retirement 段階では、その残りに後続 registration の11操作も含める。

```
source blue + 3 × (remaining operations − 1) + 16 < 5750
source DAA < original ROLE release DAA
```

3 children は通常処理の最小値であり、native inclusion、worker 混在、DAA、将来の完了を保証しない。DAAをblueへ換算せず、pacerの各 native boundを引き続き検査する。この判定は必要条件である。

## 記録と停止

成立した step は `step-NN-remaining-reserve.json` を保存する。不成立なら `step-NN-before-signature-hold.json` を保存し、その step の新規quote・署名・送信に入らず停止する。`currentStepSignaturesCreated=0` 等は停止したその step の値であり、過去の受理済み処理がゼロだったという意味ではない。過去の completed prefix を再実行しない。

## 検証範囲

作者の24ケースは、残り22操作の blue 5670 / 5671、registration11操作の5703 / 5704、最後の5733 / 5734、元のDAA境界、型とordinal、後続11操作の保持を検査した。実 `execute()` 関数にも transport / authority の明示fixtureを渡し、不成立ではquoteへ到達せず、成立境界では最初のquoteだけを interception した。native CLI/RPC、署名、送信、clockは実行していない。最初のtest harnessの`__file__`不足は修正前の原本と失敗記録を保存した。production helperのbytesはその修正で変わっていない。

追加helperとgateを取り除く逆変換は、元v9のbytesに厳密に一致する。scope、pacer、金融CLI、元の固定replacement planは不変。独立レビューの実出力と全source SHAは配送manifestに記録する。

この helper は元のGen5の通常置換だけを対象にする。future / GC2 の新しい搬送policy、実capacity採択、Work、MOE3/POSITIONの完成を表すものではない。
