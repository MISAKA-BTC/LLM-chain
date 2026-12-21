# Testnet12 初回 Lead の受付履歴を停止DBで調べる

[RFC-0012 §3.2–3.4](../rfc/0012-bonds-budgets-and-slashing.md#first-lead) の移行判断用の区間調査。第19期の起動中にはモデル別の残枠から過去の利用を除外できない。既存の停止DB検査に読取モードを追加した。発効点、適格モデル、配賦、予算を変更しない。

## 検査対象

- [起動時の検査](../../kaspad/examples/t12-market-close.rs) は独立に固定した選択先頭、親、profile、UTXO commitment、親と先頭の状態根を照合する。対象は切替前のTestnet12。指定する最初のDAAは正の整数で、固定先頭以下とする。例えば第19期全体を含めるには32,080から始める。SmolLM2の決定32,506より前の同一モデルの履歴も別途追う。
- [履歴走査](../../kaspad/examples/t12-market-close/lead_history.rs) は新しい側から選択親をたどる。DAAの飛びと同値を許容し、指定値を下回る親に達するまで調べる。各点のヘッダー、UTXO検証状態、Blue順、保存差分と現在根を照合し、メモリ上で差分を戻して親へのcommitmentを検査する。ヘッダー、差分、必要な容量が欠ける場合は失敗とする。
- 同じ差分の新規Claimと新規予算予約をClaim IDで結び、受理DAA・Blue、担保を照合する。帰属先は受理時の予約のモデルIDで、classは別に記録する。更新、消費、削除を再集計しない。選択点と搬送元の異なるAttemptは総件数の内数とし、Riderは分ける。専用振替の識別値は `dedicatedDebit=true`、`epoch=null` とする。旧EXECの可能性もある孤立したAttempt予約を見つけたら停止する。
- `unattributedAttempts` は予算なし、モデルなしのAttempt、モデルなしのRiderの合計。`unattributed` に内訳を出す。帰属不明のまま初回枠が未使用と判定してはならない。

## 統合担当向け手順

親担当が固定候補の一括試験に `cargo test --locked -p kaspad --features evm --example t12-market-close lead_history` を含める。既存のアーカイブ検査用のLinux実行物を作る際に同じソースを使う。旧版の実行物は新しい引数に対応しない。

[停止DB検査](../../scripts/drills/testnet12_offline_db_migration.py) の `--market-archive` と同じ入力JSONを用意する。停止済み保存元のmanifest、独立pin、profile、実行物の各SHA256を事前に確定する。Linux x86-64の隔離検証先で次の入力検査を行う。

```sh
python3 -B scripts/drills/testnet12_offline_db_migration.py \
  --input "$ARCHIVE_INPUT" --output-parent "$WORK_VOLUME" --lead-history 32080
```

実検査には同じ引数に `--execute` を加える。専用の名前空間と新規overlayを使い、保存元の全ファイルを事後に再照合する。実行ログは `lead-history.log`、結果は `lead-history.json`。終了0の `receipt.json` と `preserved.json`、入力、保存元、実行物の対応を確認する。4台分を比べる場合は独立した取得元を確認し、同じ選択先頭・開始DAAで、直前の親、件数、全モデルの集計、帰属不明の内訳、128桁の `historyDigest` を照合する。digestは保存差分の比較用である。

## 判定の限界

検査で得られるのは指定範囲に保存された選択枝上の受付履歴。合流の色、未受理の取引、過去の再登録、他の支払経路、将来の発効親までの残区間や独立した全取引の再実行は含まない。受付件数は専用枠の消費件数と異なる。0件でも生涯未使用の判定や公開切替の許可には使えない。有償EXECの資金予約は通常の受付条件で別に確認する。QF1はREVIEW_HOLDを維持する。
