# 統合87　②の要件台帳と通常入口の照合

統合先で `984af4148e..09f5b18ec7` を照合し、gRPC修正 `9955561a5f` を含めた候補で静的に判定した。[統合86の集計](t13-integration-status.md#progress-86)から、RFC-0001の10件を接続待ちから実装確認へ移す。型検査・回帰実行・実機測定・公開承認は含まない。

## 元ID単位の集計

| RFC | 採択 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち | 対象外 |
|---|---:|---:|---:|---:|---:|---:|
| [0001](t13-recovery-closure-0001.md) | 174 | 132 | 3 | 39 | 0 | 40 |
| [0009](t13-recovery-closure-0009.md) | 128 | 113 | 14 | 1 | 0 | 3 |
| [0010](t13-recovery-closure-0010.md) | 201 | 186 | 8 | 7 | 0 | 43 |
| [0012](t13-recovery-closure-0012.md) | 103 | 100 | 1 | 2 | 0 | 3 |
| [0018](t13-recovery-closure-0018.md) | 80 | 77 | 1 | 2 | 0 | 5 |
| 合計 | 686 | 608 | 27 | 51 | 0 | 94 |

再集計は `09f5b18ec7` の上記5文書で、前後の縦棒を除く8列の表から、先頭列の空白とバッククォートを除いて同じRFC番号＋`/` で始まる行だけを使う。末尾列の判定は各行ちょうど一つ。全780 IDに重複なし。対象外94件を除く。節の見出し・進捗追記・回帰索引・横断確認表は加算しない。

同版の[②集計表](t13-recovery-closure-matrix.md)と[未解消一覧](t13-recovery-closure-open.md)には改訂前の判定が残る。統合87での未解消は同版の実装残27件と、接続待ち61件から次の10 IDを除いた51件で再現できる。他のID・判定は一致した。

後続の統合 `4c0c9610e2` で②の `a553f715dd` を取り込み、上記5本を再集計した。現行の集計表・未解消一覧にも同じ10件が反映された。追加のCourt処理、停止通知、資料精算、測定集計に対応する未完の元IDは維持し、引継ぎ件数は加算しない。

## 変わった10件

| 元ID | 統合先で確認した入口と制約 |
|---|---|
| 0001/3/選外監視 | [公開holder](../../kaspad/src/palw_tb1_holder.rs)の `open_public` から公開資料の検査を経て、同じtip・世代で `submit_qf1_material_pair_in_view` へ渡す。独立監視者の実人数は未測定。 |
| 0001/3.1/運転継続 | [モデル選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/models.rs)と[受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs)で選択済み決議を参照し、[支払](../../consensus/core/src/palw_state_v2/moe3_award/market_expiry.rs)は `from_native_award` から元契約の発行額を確認する。全席停止のB06実動は別判定。 |
| 0001/9.1/移動 | [旧語数の案内](../../cli/src/wizards/import.rs)と[送金](../../cli/src/modules/send.rs)を分離し、通常の[署名処理](../../wallet/core/src/tx/generator/signer.rs)を使用する。同一網に限る。 |
| 0001/9.3/幅 | [ヘッダ復元](../../rpc/grpc/core/src/convert/header.rs)と[TX変換](../../rpc/grpc/core/src/convert/tx.rs)に加え、[返却先照会](../../rpc/grpc/core/src/convert/message.rs)で不正なtxidをゼロに置換していたため、統合87で解析エラーを伝播。追加回帰 `utxo_return_address_requires_a_full_transaction_id` は64バイト保持と空・32・63・65バイト・不正文字の拒否を扱う。 |
| 0001/9.4/配布 | [起動](../../kaspad/src/daemon/startup.rs)の共通入口で `shipped_network` と `readiness::evaluate` を通す。配布バイナリの一致確認は残る。 |
| 0001/10.2/日常 | 通常送金に加え、[Miner](../../consensus/core/src/palw_state_v2/minimal_review/admission.rs)、[Panel](../../consensus/core/src/palw_tb1/panel_reply_carrier.rs)、[Court同意](../../consensus/core/src/palw_bmr1_consent.rs)で役割別の署名対象を確認。 |
| 0001/10.5/利用案内 | [CLIのCallとStatus](../../misaka/apps/cli/src/paid_submission/falcon.rs)がABI互換と鍵・認可の条件を区別する。 |
| 0001/10.5.2/表示 | [owner_status](../../misaka/apps/cli/src/paid_submission/falcon/owner_inventory.rs)が同じ世代と所有者の在庫を二読し、索引外と未取得を不明のまま表示。 |
| 0001/並列/独立 | [Job巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)の `pending_pass` と `signed_intake_current`、[予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_resources.rs)の `acquire` を照合。実測上の公平性・処理量は別行。 |
| 0001/並列/実行 | [通信](../../kaspad/src/palw_tb1_holder/gateway_delivery.rs)は期限付きの `fanout` を使う。[再送](../../misaka/apps/cli/src/paid_submission/selected_replay/dispatch.rs)から `submit_selected_claim` に同一試行を引き継ぎ、同じ支払権を重複使用しない。 |

## 実装残に維持した入口

- 0001の認可資源・先取り・信頼起点の3件。現行の[認可資源検査](../../consensus/core/src/pq_accounts/auth_limits.rs)と[復元](../../consensus/src/consensus/factory/gc2_recovery.rs)には接続がある。新規版の署名宣言と実行・履歴全体への適用、停止後の復帰と全writerの整合が残る。
- 0010の8件。役務交代の[prepare_successor](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs)は候補生成まで。[close_accounts](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs)の呼出元は単体回帰。交代原本の確定、全原資の終端と実UTXOの同時反映、復元・受入が残る。
- 0009の14件、0012の立証不能、0018の市場実測上限。今回取り込んだ[費用集計](../../scripts/ops/t13_court_economics.py)と[市場上限検査](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs)だけでは、GC2の事件進捗・費用精算・不確定時の終端接続や、測定原本からの公開条件の確定を確認できない。
