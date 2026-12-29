# 統合92　①への途中引継ぎ

[固定指示](t13-remaining-implementation-goal.md)・[元99行](t13-remaining-implementation-rows.md)・[再照合台帳](t13-implementation-finish92.md)・[API利用記録](t13-recovery-closure-api.md)。同一T13内の契約・資産・未決権利を保全する。T12の移行・目録作成なし。両方の専用枝は `codex/t13-implementation-finish92`。統合元・検証用checkoutには変更を加えていない。

## 開始点と重複の照合

LLMarketは `dd1427441dd0788c3fb00d29973b713e5c1bf9ff`。実装基点 `9c1b76eba0` はPrunedの原発効履歴 `d876f77fa4` を含む。原版の再実装は不要。旧枝 `codex/t13-recovery-closure` の `bb8fb7838b` から `5665d4a95e` までの確定分を含めた。Studioは `4ea180a9d676301da18e26f90c3127739116a5f1` から `1835a1b98bc7e4e8eefad1a0a124e2c03eaf0bf6`。クライアントの根拠はStudio側の `docs/ledger-observations.md` にある。

旧保存点 `49d32fa5c7` の変更29ファイルを `76a01a7ab5` の統合時に比較した。12ファイルは保存点、11ファイルは②先端と同じblob。残り6ファイルはgc2_bootstrap、palw_panel、palw_producer、successor_exchange、fast_cycle/jobsとdelivery/runtime/usage。新旧の呼出元と合成差分を追う。未コミット分を取り込んでいない。

- `terminal.rs` の開始点は② `2b73c05fd4` と同一。後続のClosed::at_closeで使用済みCaseの支出と未使用の加入・取消・失効を分離し、退任口を含む過去支出の照合を残した。全役務終了を確定する呼出元と全額の実支出はR01・R02で継続する。
- `sites/archive.rs` の開始点は② `1f93b831a9` と同一。panel_archive → archive_attempt → archive_site、pin_upload、reserve_archiveで原登録と現存資料を確認する。再接続・予約・共有枠・転送中のファイル保護を維持した。元枝の認可差分と台帳は `837059201c`・`1fab309e4e` で統合した。

## 優先回帰と判定条件

| 親・版 | 通常経路と復元 | ①の対象と期待値 |
|---|---|---|
| R01・R02　`9a2ad60b5d`・`106bda9bec`・`26a1dae8a2` | restore/assignment/paymentsでAと退任Jの全消費、継続出力番号、支払順を復元。settlement/rotationで旧契約とR2の原登録・先行入力・時点を正逆に照合 | `assignment_utxo_debit_requires_matching_rooted_settlement`、`poster_rotation_changes_only_the_binding_at_the_previous_coin`。別Job、署名変更、前口違い、余分な印は不受理。全額終端は別判定 |
| S02　`e1b61e814b` | 元のFinal、承認、初回裁定、実原資、選択カーソルを再照合。損失、必要な探索行の削除、累計の差額を正逆で検査 | `worker_forfeiture_consumes_authenticated_source_once_after_current_court_and_replays`。Dだけ50を差し引き残り57を保持。子と改変差分が一致していても累計・LP・市場行の改変を拒否。元UTXOとMuHashは実動で照合 |
| S05　`09b414a2b7` | 保管対象のページと原資要求を分離。係争を探索時に除外し、AwardWorkV1と発行前に元期限で再読 | `post_final_receipt_opens_award_and_later_refutation_preserves_receipt`。元のFinalを維持。係争時は要求せず、撤回後に元の権利を再判定 |
| C04・S13　`bb17ccf2a3` | 隔離P2のIsolatedLedger::review_recordedで既存受領の照会だけを渡す。保存後も世代・予約を再読してから排他を解く | `tx07_isolated_receiver_is_guarded_and_shared_across_reopened_journals`、`tx07_active_fulfillment_rechecks_generation_after_receipt_flush`。履歴欠落・世代変化で保留、矛盾で停止。公開提供者の認証済み接続は未実装 |
| R68〜R78　`2b53e51105`・`7155dbe919`・`fc23297717` | 外部Jobの署名・送信前に実在する全meterを固定。新規見積と同一Close内のslot順を照合 | `missing_meter_does_not_burn_a_fresh_intent_or_block_exact_readback`、`expired_ordinary_debit_uses_one_authenticated_child_without_inferring_readiness`。原予約なしで新規署名不可。実拠点、実測、全経路の初回準備可能点は未確認 |

## 静的確認

LLMarket `bb17ccf2a3` までの変更Rust 218ファイルとPython 4ファイル、Studio `1835a1b` のRust 3ファイルとTS・TSX 9ファイルをそれぞれrustfmtの構文読取、Python AST、TypeScriptの構文解析で確認した。両枝の差分検査と最新統合先への仮マージは競合なし。新しい差分の再確認は次の保存点で行う。

[全46項目](t13-recovery-closure-drill.md)と[網間同値](../devnet/network-parity.md)を同一会期に引き継ぐ。今回の作業には型検査、ビルド、試験実行、DB操作、署名・支出、配備、push、公開発効を含めない。Pruned TCPの再試験、実機計測、独立監査と最終判定は①。QF1のREVIEW_HOLD、未承認Genesis、未採択の公開権限、MWA1の状態を維持する。
