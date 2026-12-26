# P2P接続とPruned IBDの待機分離

2026-12-20。基準は `d8958f7423206d943c6be9db3f6638ce3a269cbd`。専用ブランチ `codex/mainnet-parallelism` の実装記録。対象は [RFC-0001](../rfc/0001-principles-and-governance.md#bounded-parallelism)、[ADR-0001](../adr/0001-principles-and-authority.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md#parallel-acceptance) と [測定計画](../../PLANS.md)。以下はソース調査と試験設計。性能と4台一致の判定は保留。

## 待機と再開条件

| 通常経路 | 変更前の待機 | 今回の処理と保護 |
|---|---|---|
| `Router::enqueue_with_resources`、`Hub::broadcast_many` | 宛先単位の送信は既に `try_send`。送信待ちで後続を直列化していない | 動作を維持。満杯時の拒否と健全先受信の実測は別途必要 |
| `ConnectionHandler::message_stream` → `Hub::start_event_loop` | 受信側のVERSION、VERACK、READYと失敗時のclose通知をHub自身が待ち、別接続の登録・削除も待たせていた。満杯時は同じ受信ループへの通知待ちも起こり得た | 双方向サーバの既存512枠を受信待ち254、初期化2、登録・切断256に分けた。Router生成前に空きを確保。単一の非同期処理で初期化を最大2件進める。VERSION・VERACK各4秒、READY 8秒の既存上限を維持。登録は直列で閉鎖済み接続を除外し、既存接続・接続個体の同一性と登録後の境界を再検査。外向き専用構成は変更なし |
| `RequestPruningPointUtxoSetFlow::handle_request` → `Consensus::get_pruning_point_utxos` | 次バッチの要求待ちでは解放していたが、最大99ページのDB読取・変換・送信中は同じ読取権を保持 | 1ページ最大1,000件で読取権を解放。DB処理は従来どおり1ページ1回のblocking worker。元のpruning point、安定フラグ、順序、カーソル、99ページごとの確認を維持。各読取の前後に取込中と取込世代を確認し、送信前に現用インスタンスを照合。最終ページで確認応答待ちがあれば完了前にも再検査。世代交代時は `UnexpectedPruningPoint` で再取得し、旧カーソルを流用しない |
| `PruningMetaStores::import_session` | 履歴DBの行未作成時、毎回DBへ不在照会 | 行不在を従来の初期値でメモリに保持。読取エラーは伝播。排他更新時に同じキャッシュを置換。保存形式・書込み順序・署名記録は変更なし |

2枠とも応答待ちなら次の受信初期化は空きを待つ。接続登録と切断はその間も処理する。低速なDBの1ページ自体や、同じ取込世代への排他書込みは並行化しない。受信と制御の配分、1ページごとのロック取得増が実負荷で許容範囲に収まるかは未測定。

## 統合試験の入口

主担当が固定版でまとめて実行する。今回の担当範囲で実行済みなのはRustの書式・構文確認と差分検査。

```sh
cargo test --locked -p kaspa-p2p-lib --test registration_recheck
cargo test --locked -p kaspa-p2p-flows --lib pruning_page_releases_writer_and_fences_same_point_imports
cargo test --locked -p kaspa-consensus --lib cached_empty_import_epoch_is_replaced_and_survives_store_reopen
cargo test --locked -p kaspa-consensus --lib pruning_capture_same_point_new_import_epoch_refuses_stale_publication
```

- ループバックの先着接続を通知で保留し、次の接続が登録・切断・再接続してから先着を解放する。既存の境界再検査と重複キー保護も同時確認する。
- 読取後に書込み権を取得し、同一地点の新世代、取込中、読取途中の世代交代では配信を中断する。新規カーソルからの再開を確認する。別試験で実DBの初期値、2世代の開始・完了、ストア再生成後の値を照合する。
- 計画どおり逐次版と候補で先頭遅延0/100ms、各5回。4台では通常1組/秒と混雑4組/秒を各60秒、10秒地点で遅延、別試行で順序反転・切断。Hubの待ち行列別最大数・拒否・接続完了時間、DBの読取権保持時間・書込待ち・ページ順序、CPU、RSS、送受信、DB読書き、残件消化、PALW件数・p95/p99、期限逸失を比較する。再起動・再編・Pruned IBD後は同じ選択点の4台のroot、予約、未履行義務、決済、各署名journalを確認する。局所回帰だけではP0合格としない。
