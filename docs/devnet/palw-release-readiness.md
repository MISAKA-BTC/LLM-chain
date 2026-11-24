# Testnet公開候補の接続・検証台帳

2026-11-25。S3の基準はT12作業ブランチの ad3016e40、MAD2の規範は採択commit 7ad72a9e0 にある。下表の既存試験には隔離profileでの結果を含む。公開候補全体の INTEGRATION VERIFIED と RELEASE READY は未達。公開有効化・VPS配備は承認待ち。

| 経路・SPEC | 確認した実装入口 | 拒否・保持条件 | 残る公開候補の検証 |
|---|---|---|---|
| TFO3・ADR-0176 | private node、PFS3受理、selected state、cold-settlement | quantumの二重使用を拒否。未認証Finalでは報酬を保持 | 同じ受賞UTXOについて独立Gate C、frontier通過、決済後再起動・reorg |
| Pruned Node・RFC-v2 0012 | pruning processor、palw_pruning_capture_v1、row_stream_v1、PALW retention janitor、storage_capacity | pruning pointの状態を確保してから削除。保持義務が不明な資料は保持 | 全対象状態でArchivalとroot一致、新規ピアのPruned IBD、実回収量・増加率と予算 |
| TB1・RFC-0061、ADR-0229 | palw_tb1、private_tb1_close、remoteのtb1_exposure | 資格・署名・期限・finalityを検査。finality撤回後のshare公開を停止 | 隔離3プロセスの証跡あり。通常Nodeとholderの配信、再起動、EXEC/PANEL双方の端から端までの確認 |
| FOW1・RFC-0062、ADR-0230 | TB1 EXEC登録、TIR実行、QF1 Readoutとwork carrier | 入力・seed・契約・Ticketの一致、採用basisに応じた評価条件 | 実LLM内部値から裁定・権利消費まで同一claimで追跡 |
| QF1・RFC-0066、ADR-0234 | tir/lower、tir/exec、qf1_local、palw_qf1のCourt、qf1_terminal_court | REVIEW_HOLD。artifact、tokenizer、trace、Readoutの一致 | 資料の期限とreorg、実機評価、通常受付とFinal後の権利を隔離profileで照合。公開採掘は別途承認 |
| MAD2・RFC-0067、ADR-0235 | 既存のMAS1 controlとmodel audit。T12の基準commitにはMAD2の規範が未収載 | 元genesisの管理操作を拒否。追加モデルの停止が承認に優先。BFT票をclaim認証に流用しない | kernel自動・BFT YES/NOの二経路、共通技術条件、原子的fork指定、停止集合・履歴を通常処理で検証 |
| MOE2・RFC-0064、ADR-0232 | palw_model_market_v1/moe2、private_moe2_settlement、remoteのexec_input/moe2 | 永久LPの移転・償還を拒否。過去cohortの資産・責任を保持 | 通常quoteとnative/EVM残高、同じ受賞権利の一回消費、支払と市場更新の原子性 |

## 保存台帳の基準

S3の永久保存世代は ef7c7a37e92c440fa3ef4f487455f1b8。既存の手順は [S3の決済追跡](../evidence/palw/tfo3-genesis-award-2026-11-24/s3-difficulty.md) にある。3ピアの停止DBから報酬受付DAA 7867に対する決済応答の全項目一致を再確認した。DAA 8602でfrontierは7866、後続claimのFinalは8527、Gate Cはpending。

S3ホームの観測値は約35 GiB、うち3ピアのconsensus DBは合計約32 GiB、PALW retentionは約94 MiB。snapshotツリーのdu集計は約146 GiBで、APFSの共有extentを含む。これを解放可能な物理容量には計上しない。Court serviceのブロック観測は予約簿を更新し、prefix 216のdeltaに更新前後の行を保存する。既存private-palwは各行をZstandardで圧縮する。ローリング保存に指定した世代は検証済みの最新2世代を保持する。以前の世代と手動で固定した世代は別管理。

短時間検証はリポジトリ直下で次を実行する。

```sh
python3 -m unittest discover -s scripts/drills/tests -p test_palw_devnet.py
python3 -m unittest discover -s scripts/drills/tests -p test_protected_receipt_payout.py
```

世代交代と復元を含む18件、決済ランナー23件が成功。これらは新規Pruned IBDや実受賞の最終決済の証跡には含めない。

## DAA 8602のDB内訳と旧blobの回収

停止DBを読み取り専用で開く診断を追加した。下記の `DB` は対象ピアの consensus-001 ディレクトリ。prefix別の値はRocksDBによるflush済み範囲の推計で、blob・WAL・APFS共有を含む回収可能量ではない。

```sh
cargo +1.93.0 run --locked --offline -p kaspa-database --example cold-store-sizes -- "$DB"
MISAKA_S3_COLD_CONSENSUS="$DB" cargo +1.93.0 test --locked --offline -p kaspa-database --test private_palw_journal -- --ignored --nocapture
```

| DAA 8602での測定対象 | バイト |
|---|---:|
| peer 0 SSTファイル長合計 | 5,933,773,336 |
| peer 0 旧blobファイル長合計 | 5,114,865,628 |
| peer 0 番号付きWALファイル長合計 | 51,129,831 |
| peer 0 / 1 / 2 のPALW delta SST範囲推計 | 5,777,443,736 / 5,780,125,962 / 5,749,160,297 |

従来のprivate-palw圧縮は新規書き込みに適用される。旧HDD presetの生存blob参照はGCが無効なままだとcompaction後も外部ファイルを必要とした。private-palwでblob GCを有効にし、通常compactionの対象となったSST内の生存値を圧縮SSTへ移す。pruning pointやdeltaの適用・取り消し形式は共通。

peer 0から抽出した8 MiB超の16行を一時DBに書いた。旧形式71,764,554バイト、新形式22,609,967バイト（SST＋blob、68.5%減）。旧形式DBを新設定で開き、対象prefixのcompaction後に旧blob 71,761,656バイトのファイルがすべて消え、再オープンした16行の全バイトが元の保存行に一致した。同じ16行の独立した旧形式DBで、全通常ファイルの割当はcompaction前84,529,152バイト、後24,506,368バイトになり、60,022,784バイト（71.0%）減少した。保存世代自体は書き換えていない。世代共有を含むボリューム全体の実回収量、DAAあたりの長期増加量は未測定。

同じDAA 8602の3ピアに `--cold-journal` を実行し、先端ブロック `76f6765de188b75eb889cf02d9daf913a8686f5b0e8d2d9ee6da42fce76f28f64eafe31f5012ccd7a4437e4f850ef0feb39c3eefd00244aea9ba5ac27bbad44f` の4件のjournal entryを巻き戻して再適用した。3件の応答は全項目で一致し、各ピアが `fullStateRestored=true` を返した。この検証は保存先端の局所的な再適用であり、決済後の分岐試験は未達。

## ファイルの割当と再開時の重複

`scripts/palw-devnet storage --home "$HOME/.local/share/misaka-tfo3-award/network-s3"` は停止ホームと全snapshotを読み取り、WAL、consensus SST・blob、UTXO index、資料、ログなどの区分ごとにファイル長と割当バイトを集計する。macOSではAPFSのファイル専有extentも照会し、取得不能な区分はnullを返す。ボリュームの空きは別に表示する。ファイル専有量には複数世代で共有する領域やディレクトリメタデータを含まないため、世代集合を削除した場合の回収予測には使えない。

保存ホームの全ピアのSST割当量は18,185,936,896バイト、blobは15,431,081,984バイト、WALは153,427,968バイト。停止ホームの計測ファイルは全区分で専有0バイト。最新世代の計測ファイルの専有量は2,449,408バイト、全保存世代・復元前バックアップのファイル専有量合計は39,175,168,000バイト。保存世代は削除していない。

DAA 8602のmanifestには同一ハッシュのPanelモデルが17件あり、2件目以降のファイル長は合計2,885,381,120バイト。再開時に元台帳のrunにあるモデルと隣接tokenizerの両方のSHA-256を入力と照合して既存パスを使用する。どちらかが異なれば独立した保持先にコピーする。既存コピーを削除する移行は行わない。

## DAA 8602のpruning pointと資料保持

3ピアでpruning point、retention root、checkpointはいずれもgenesisにあり、pruning point indexは0だった。この世代では通常の履歴pruningで先端のdeltaを回収できない。先端から選択親を16ブロック遡るとDAAは8594になった。各ピアで該当する16件のdelta（値の合計99,642,903バイト）を独立したprivate-palw DBに書き、flushと再起動後に全バイトを照合した。SSTの割当は12,161,024バイト、区間のDAA増分8あたりで割ると1,520,128バイト/DAA。対象は選択されたdeltaの短区間で、他のDB区分、並列ブロック、履歴の削除を含むノード全体の増加率は別途計測が必要。

この区間のdeltaではCourtの `StagedCourtSeed`（wire tag 210）が99,631,680バイトで、全行の値の99.98%以上を占めた。このentryはCourtキーとその変更前後の行を保存する。

受賞claimのGate Cはcertified、後続FinalのGate Cはpendingで、両方とも資料保持対象だった。各claimのopen court、open DA sessionは0件。合意状態からの保持判断に、係争、未回答のDA session、進行中claim、Final後の独立Gate C待ちを含めた。3ピアの測定結果は全項目が一致した。[保存世代の測定値](../evidence/palw/tfo3-genesis-award-2026-11-24/s3-storage-retention.json)

既存のS3 cold readerのDB・policy・salt指定を使い、診断を再現できる。

```sh
"$reader" --cold-storage-window "$db" "$policy" "$salt" 16
"$reader" --cold-retention "$db" "$policy" "$salt" "$claim"
```

保持判定の変更commitは `7f50782d5`。kaspadの `palw_retention::` 21件、Panelの `seat_r_tests::foreign_gc` 4件と `seat_r_tests::the_foreign_retention` 1件が成功。読み取り失敗、一覧の不完備、資料差し替え、再起動後と分岐変更後の保持義務を含む。
