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

## 4台を順次停止した場合の初回EXEC履歴照合

4台で観測した配賦発効後の同じ選択ブロックを先に保存する。各DBには、そのDBを停止したときの独立した先頭pinを用意する。各検査入力の `leadHistoryThroughBlock` に、共通の観測点の完全長ブロックIDを入れる。通常の `--lead-history 32080` 実行で、停止先頭までの全量と、指定ブロックを含む共通部分を同じ走査から出力する。指定点が選択履歴にない場合は停止する。指定を省く従来の単一履歴も読める。

4件の保存元、取得元とpeerの対応、保存時の実行プロセス・取込世代を別途照合する。各REPORTと同じディレクトリに実行時の `receipt.json` と `preserved.json` を置く。親担当の確認用コマンドを以下に示す。

```sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B scripts/ops/testnet12_first_lead_bootstrap.py \
  "$BEFORE" --after "$AFTER" --reader "$PROFILE" "$BINARY" "$FULL_COMMIT" \
  --archive "$PEER1" "$PIN1" "$REPORT1" "$INPUT1" \
  --archive "$PEER2" "$PIN2" "$REPORT2" "$INPUT2" \
  --archive "$PEER3" "$PIN3" "$REPORT3" "$INPUT3" \
  --archive "$PEER4" "$PIN4" "$REPORT4" "$INPUT4"
```

4件のmanifest重複、取込世代・観測peerの変化、先頭の不整合、共通点までの予算履歴・digest・件数の差を拒否する。peer名は採取側の申告であり、manifestの相違だけで物理的独立性は確定しない。共通点以後の利用は各停止先頭までの記録と発効時の残区間で再照合する。出力の `commonCensus` は共通点時点の比較用。署名・配備や生涯未使用の判定は行わない。

### 停止先頭の独立pinを取得する

`scripts/ops/testnet12_first_exec_archive_pin.py` に `--ports` の4ポート、`--pins` のRC3観測元一覧、`--tip` の停止DB先頭ブロックID、`--pin-out` の新規出力先を渡す。4台が同期し、対象の最初の選択子が現れた後に実行する。再起動した台はサービスとRPCの対応、peerと取込世代を改めて固定する。標準出力の観測記録も保存する。

対象ヘッダーの状態根は親の処理後を表す。対象自身の処理後の根には選択子の親状態を使う。4台で両ヘッダーと再構成結果を比較し、観測後にも選択枝と取込世代を確認する。同じDAAの親子もブロックIDで区別する。出力は停止DB読取器の独立入力であり、読取器が実際の保存先頭と照合するまでDB一致は未判定。過去の任意の観測点を停止先頭の代用にしない。

旧RC3で期の先頭ブロックがDAA 33,520を飛び越した場合、当期のブロック枠は実際の開始DAAから数え、次の期は34,240から始まる。旧RPCが開始DAAに720を足した値を表示した場合は、その値も別に記録する。MAD2側の境界は34,240の一致を要求する。

### 停止前のpeerと停止DBの対応

この照合で使う共通点は `--after` の配賦発効観測点である。停止先頭と共通点は別々に照合する。再起動後のpeerを、再起動前の取得記録のpeerに置き換えてはならない。

1. `CONTINUITY` は停止前の4台分の `peers` と `service` を収める。各行の `who` は同じ順序のpeer観測、`service` は systemd の MainPID・InvocationID・NRestarts・ActiveState と実行物の sha256。前後の配賦観測のpeer・取込世代を照合する。
2. `HOSTS` の `services` は同じ物理ホスト順で独立に取得した unit・boot・exe の記録。boot は改行を含む boot_id の元バイト、exe は稼働実行物のSHA256。ホスト対応と取得元を事前に固定する。サービス再起動後にも同じOS起動世代を確認する。OSが再起動していればこの組み合わせは使用できない。
3. 各 `READBACK` は停止前の systemctl show 出力 `before`、実行物SHA256 `exe`、停止完了時の出力 `stopped`、停止DBの verified.json の内容 `receipt` と files.json のSHA256 `manifest`。観測元から独立に取得し、保全済みの記録を変更しない。`PIN` は読取器の入力そのもの、`OBS` はそのpinと直後の選択子を含む単独の4台観測結果。受理履歴からpinを逆算しない。

```sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B scripts/ops/testnet12_first_exec_archive_sources.py \
  "$CONTINUITY" "$HOSTS" "$BEFORE" "$AFTER" \
  --archive "$READBACK1" "$PIN1" "$OBS1" --archive "$READBACK2" "$PIN2" "$OBS2" \
  --archive "$READBACK3" "$PIN3" "$OBS3" --archive "$READBACK4" "$PIN4" "$OBS4" \
  --out "$SOURCES"
```

上記4台比較に `--sources "$SOURCES"` を追加する。RC3設定のSHA256、保存時の入力形式、同一peer・取込世代・manifest・pinの対応が一致した場合に限り `sourceBindingsMatched` が真になる。出所の真正性、保存区間外の利用状況、初回権の発効可否は別途確認する。従来の `--sources` なしの比較は対応を確認しない。退避先の異なる4台が同じ選択先頭を持つ場合、同じpinの使用は可能である。
