# 退役用手数料入力とノードごとの予約表示

## 実際に停止した箇所

元の `normal_replacement_batch_locks_v10.py` は、残り11操作のうち10操作を通常受理した。最後の退役8は blue 5692 / DAA 2845 で、未署名見積り前の `four wallet selectability views differ` により停止した。退役8の送信ディレクトリ・署名・pending receipt は作られていない。元batchの失敗記録、10件の受理、既存のfloat1/retirement1を保持する。

4台を同じ親で照合すると、UTXO・金額・DAA・成熟・担保・settlementの各行は一致し、1台のみが別の5,000,000,000 sompi出力をローカル予約中と表示していた。選ばれる最大入力9,999,462,663 sompiは全4台で未予約だった。元の予約を書き換えていない。

稼働版a614の `wallet.rs` は、`reserved` をそのNodeのPanelが保持する手数料入力と定義している。`Funding::selectable` は `mature && !bonded && !reserved`。`bond.rs` の通常retireは、その集合を金額の降順にして最大入力を選ぶ。全wallet表示の完全一致は、このローカル予約の差も拒否するため過剰だった。

別途、同じ実親で4台の通常CLIによるunsigned quoteを確認した。4台の選択入力と見積り本文は一致し、手数料は250,000 sompi。自己送金の見積りは1入力の費用式を照合するためだけのもので、署名・送信していない。

## v2の変更

`retirement_source_preflight_v2.py` は、各Nodeの元wallet応答をそのまま記録する。各行の型・全件取得・重複なしを検査し、nativeと同じ bonded→reserved→mature→immature の分類で件数・金額集計を再照合する。予約以外の各行と非ローカル情報は4台一致を要求する。

各Nodeが通常の選択条件で選ぶ最大入力を別々に求め、4台の入力が完全に一致し、最大額が同額で競合せず、どのNodeにも予約されていないことを確認する。予約中の出力は統合一覧にも記録する。保護対象・vesting・coinbase・手数料上限・共通親・通常quoteの条件は元コードを維持する。

新しい選択記録とproducer参照をpreflightに加えた。元の `normal_owner_replacement.py run_retire` は署名直前に4つのwallet応答をNode順に完全再照合するため、途中で予約表示が変わった場合にも停止する。

Rust、Node、CLI、元の予約、Bond、署名済み期限、鍵、元helperは変更しない。変更箇所を逆変換すると元preflightのbytesに一致する。

## 検証と続行

作者の36ケースは、保存した実wallet/quoteを使い、予約差、入力不一致、chain情報差、集計差、不正型、重複、同額最大、保護入力、vesting、coinbase、期限前後のsource差、手数料超過を確認した。実 `unsigned_quote` の関数を呼び、外部transportとinventory authorityのみを明示fixtureにした。最終harnessでは元の `h64/token` guardもそのまま使用した。native呼出し、鍵読取り、署名、送信は0。独立レビューは別記録を参照する。

最後の退役8は、新しい出力先でv2見積り→元run_retire→既存scope/pacer→通常acceptの順に続ける。quoteより前に、元v10の残り12操作（退役1＋登録関連11）のreserveを実sourceで照合する。失敗したbatchを成功へ書き換えず、全退役の集計は実受理receiptから別に作る。続行・登録・MOE3/POSITIONの成功は、このsource検証から推定しない。
