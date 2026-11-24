# TFO3 の受賞経路と確認点

| 処理 | 通常のコード経路 | 確認する結果 |
| --- | --- | --- |
| Studio、署名済みclaim | `palw_devnet_studio.run_queue` → Studioのキュー → Gatewayのworker → Gateway outbox → FP rail → ノードの取引受付 | 同じmodel、tokenizer、job ID、execution root、claim ID、取引IDがStudioの記録と選択チェーンの受付点で一致する。Gatewayは正規の価格照会後に同じ運用予算で再判定する。 |
| 仕事の重複と担保 | `palw_state_v2/objects.rs` のfree-prompt受付、`fp_work_id_v1`、`palw_fp_commitment_price_answered_v1` | class・prompt token IDsのハッシュ・executor bondから仕事を識別する。同じ仕事への二つ目のclaimは `DuplicateWork`。採掘権の予約を含む受付時の総額と、輸出上限の基礎になるclaim自身の担保額を個別に読む。 |
| Panel、Court、Final | `palw_panel/protected_replay.rs` → full-replay approval取引 → 選択チェーン上の承認。Courtの予約・解除、反証記録と通知期限をfoldが処理する。 | G14のPanelは1席。S3の承認元はpeer 0、executorはpeer 1。正しい実行で予約が解除された場合と、不一致を裁定する場合を分けて記録する。 |
| Gate C、Ticket | native certification fold → `palw_fp_receipt_clock_v2` → beacon → `fp_quantum_ticket_v3` と `palw_fp_quantum_receipt_target_v1` | 承認者はproducerを除いた抽選プールから選ぶ。独立検証者の正直な持分と参加が前提。Final DAA・認証DAA・beacon・当選indexを別々に保存する。 |
| 受賞候補 | `palw_fp_spendable_at_virtual_v3_impl` → `PalwProducer::produce_receipt` → `finalize_palw_receipt_template_v3` → `submit_receipt_block` | 候補DAAでADR-0176のblock unitsとreward残高、export holdが足りること。選択親と時計を再確認し、PFS3にclaim、quantum、beaconを署名する。 |
| 初回受理・伝播 | producerとサービスのsubmitBlockが共有する `FlowContext::submit_rpc_block` → 通常のブロック検証・virtual処理 → relay | 生成ピアの最初のsubmitイベントと、他2ピアの最初のrelayイベントを対応づける。DAG受付に続いて同じhashの選択と適用済みPALW rootを確認する。 |
| 一回消費 | `palw_v2_check_receipt_spend_with_parent_v3` → `apply_receipt_spend` → `bond_budget_receipt_spend_v1` | 既存の仕事所有者を維持し、対象claimのspent集合に当選indexを1件追加する。ADR-0176はblock単位とworker carveを同じ遷移で消費する。settlement-once有効時のobligationは `ReceiptSpend(claim, quantum)`。 |
| 支払・確定 | coinbaseの `push_worker_output` → 選択子のcoinbase → その後続のacceptance data → virtual UTXO → `getPalwSettlement` | UTXOの `blockDaaScore` で決済照会する。対象の線形fixtureでは出力0。古い決済方式では支払点以降の認証済みattemptまでsafe frontierが到達する必要がある。coinbaseの通常成熟と、anchorなしの長期成熟を別に記録する。 |
| 再起動・reorg | native deltaのundo/redo、永続化した状態からの再開、`palw_devnet_reorg.py` と `tfo3-consumed-receipt` | 受賞直前の状態は受賞headerに、適用直後は支払子のheaderに結びつける。後の選択状態で同じ署名を再検査し `QuantumAlreadySpent` を確認する。受賞以降のforkと、受賞自体を巻き戻すfixtureは区別する。 |

S3の実claimは `7af71df28137ec3faa61815499209c358ffb782c7dd8296c09146a06772a04fed430b70b6c1406fef7a30c63ce1d6dedc269ef605e23b6ce1d435934c6490166`。DAA 3293で停止したスナップショットは `796e4905b2a7451d8f87de43aae5d685`。S3の8席は1席のPanel選出と独立Gate Cの抽選プールを支える。台帳のgenesis、期間、難易度はこのチェックポイントに固定される。

短時間fixtureに使う保存済みT-N1当選履歴はGate C適用前のもの。archiveの署名済み受賞、選択子、worker出力、後続attemptを現在のコードで照合し、UTXOと決済状態を過去のnative readbackに結びつける。現在のS3での初回受理・P2P伝播はS3の実走で取得する。

```sh
cargo build --locked -p kaspad --features private-integration-clock --example tfo3-archive-suffix --example tfo3-consumed-receipt
python3 scripts/drills/palw_receipt_archive_suffix.py \
  --archive "$HOME/Downloads/misaka-tn1-settled-receipt-20261121.jsonl.zst" \
  --validator target/debug/examples/tfo3-archive-suffix --output ./historical-receipt.json
```

最小プールの独立試験は `cargo run --locked -p kaspa-consensus-core --example tfo3_gate_c_minimum_pool` で実行する。S3と同じ区分のgenesis設定で通常の適格性判定と復元抽選を呼び、producerのみのプールが空になることと、成熟した別operatorが1人なら75位置すべてがそのbondに割り当てられることを確認する。必要な賛成は41位置。このfixtureは割り当てまでを検証し、認証署名の生成やFinalの成立は扱わない。実走の8席の構成は保存済みS3台帳に従う。

3ピアが同じbeaconについて使用期限までの落選を返し、前回の終了コードが3だった場合は、停止済みの同じS3台帳で次の実推論を実行できる。前回の `ticket-loss.json` と選択チェーンの所属を確認し、証拠ストアと登録済みモデルを引き継ぐ。以下の2行は別ターミナルで実行する。試行回数、所要時間、保存領域の上限は実走ごとに決める。

```sh
scripts/palw-devnet up --home "$HOME_DIR" --after-ticket-loss --resume-gateway "$GATEWAY"
scripts/palw-devnet test award --home "$HOME_DIR" --mode full --prompt 'Continue the sequence: seven, eight,'
```

## S3のCourt journalと保存容量

S3の2件目のclaimを受理した後、DAA 4539で各ノードの10 GB上限に達した。停止後、全ピアの適用済みブロック（DAA 4538）とstate rootが一致した。大きな `PalwStateV2Deltas` にはCourtサービス行の更新前後が含まれる。塩付きの隔離ノードに `KASPAD_ROCKSDB_PRESET=private-palw` を指定すると、journalをSST内でZstandard圧縮し、通常の4 KiBデータブロックとBloom filterで個別キーを読む。S3の実データ16行（198,293,370バイト）はHDD形式で70,616,032バイト、この設定で22,331,565バイトだった。64 MiBにまとめた初期設定では13,302,692バイトだったが、16件のキャッシュに残さない個別読み出しに1.48秒かかり、4 KiBでは0.33秒だった。既存のHDD形式の行も同じキーで読み出す。

停止したS3の `datadir/consensus/consensus-001` ディレクトリを `MISAKA_S3_COLD_CONSENSUS` に指定し、次の短時間試験で両形式の保存量、再オープン後のポイント読み出し、全バイトの一致を確認できる。試験用データベースは一時ディレクトリに作成する。

```sh
cargo test --locked -p kaspa-database --test private_palw_journal -- --ignored --nocapture
```

決済後の3ピアreorg試験は、共通受賞ブロック以降の分岐を通常の合意で切り替える。各ピアの停止済み試験コピーでは、同じ実受賞ブロックの保存済みdeltaを支払子が認証したcarriageからメモリ内で巻き戻し、再適用する。`awardJournalReplay` に受賞直前・直後のroot、完全な状態の再現、各終了コードを記録する。

Gate C適用中の旧決済方式では、決済後のreorg検証が選択状態のsafe frontierに一致するattemptのブロックhash、claim ID、受付DAA、Final DAA、認証DAAを取り出す。その受付DAAがworker UTXOの受付DAA以降であることを照合する。S3の保存済みDAA 4614で行った事前試験では、3ピアが同じattempt（受付4000、Final 4442、認証4512）を保持していた。この数値は受賞前のfrontierに対応する。

S3の開発ビルドでは、3ピアのCourt journal圧縮がCPU時間を多く使う。既存の圧縮レベル12を保ち、ロック済みの `zstd-sys` だけに最適化を指定して隔離ノードをビルドできる。

```sh
cargo build --offline --locked --config 'profile.dev.package.zstd-sys.opt-level=3' \
  -p kaspad --bin misaka-rfc12-private-node --features private-integration-clock
```

DAA 4614の同じ保存台帳から採取した16行（198,306,359バイト）を使い、同時にS3を稼働させた状態で比較した。通常の開発ビルドの書き込み・flushは20.44秒と19.12秒、最適化ビルドは4.35秒と3.67秒だった。各回の保存量は22,340,176バイトで、再オープン後の16件の値も元データと一致した。これはストレージ処理の測定値で、DAAあたりの実走時間は別に計測する。
