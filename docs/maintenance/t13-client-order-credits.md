# T13　注文の返金、旧POSITION受領と後続Job　clients61

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20組と46項目](t13-client-completion.md)、[clients60](t13-client-refund-payments.md)の追補。両方とも専用ブランチ `codex/t13-complete-clients`。以下は実装と検証担当向けの手順で、試験結果は未取得。

|対象|統合元 → 直前版|変更順|
|---|---|---|
|LLMarket|`79663c7f69` → `a6d9b46d34074ac07b990ea8191f50a27e46a0a2`|後続Job `d0941e699103bb201516760d6ac031724cf07b30`、Falcon `e52eb59e3a9ae1d5b952147a719152dd37e15480`、取消・清算 `874e7f1fec615baddbcaea0e837f823a49498a68`、失効 `dd99d4b0aaec45d5ecec603b004fefaf9b416bb9`|
|MISAKA-Studio|`4a7c01ef3b` → `3ba0fb05785788c291b344e4a4c3d8edb4d2235e`|Walletと採掘 `7ccdc18c98dcd565a2afee227d91e4437dcb6129`、注文 `a9bd84d813f7dd49483d9e780e86935a0e21a41d`、失効 `09830a2cda7076029fa60f14fa8bb59caebdee83`、手順 `75c4ff87aa41ac30e74ad905f58b2d6758ec3c10`|

## 市場　RFC・ADR 0015、0016、0019　C01〜C07・D01〜D04・D09〜D11

|通常入口|選択履歴との結合と再開|観測結果|
|---|---|---|
|[CLI](../../misaka/apps/cli/src/palw_position.rs) `palw order-settlement --order ID --include-refund`、[SDK](../../misaka/palw/sdk/src/moe3_settlement.rs) `read_order_review`|元IDと前回のblock/root、現行契約、選択先端、import epoch、公開世代。CLIは接続も再検査。既定の単独照会は従来形式|厳格なsettlementと追加のorderRefundを分離。旧ノード・履歴不足は理由を付けて不明|
|[CLI position-receipt](../../misaka/apps/cli/src/palw_position/journal/observation.rs)、[Wallet](../../wallet/core/src/utxo/context/market.rs)、[WASM](../../rpc/wrpc/wasm/src/client.rs)|注文の新旧を直列に照会し、比較点の更新前に同一公開を照合。保存点に一時的な支払状況を混ぜない。署名原本の再読込では取消の効果と前後rootも照合|注文更新のorderRefundとreplacedOrderRefund、署名原本のcancelledOrderRefundを区別。非消費原本のrefundProgressは従来どおり|
|[外部RPC](../../rpc/service/src/resident_observation/refund_payment.rs) と [共通読取](../../rpc/core/src/market_action/client/refund_progress/orders.rs)|getPalwFenceScheduleのmoe3-order-expiry-v1、moe3-order-refund-origin-v1、moe3-refund-payment-v1。キーは先端・開始点・元注文IDの順。発効済みGC2・市場Profile、選択親子と状態root、元注文、直前の債務なし、直後の返金行を照合|キュー繰越、coinbase待ち、受理待ち、出力曖昧、受理済みを分離。現先端は子による確定待ち。出力番号はキュー全列が一意のときだけ採用|
|StudioのOrder settlementとPOSITION|ローカルCLIから同じIDと世代を照合。旧CLIが追加引数を拒んだ場合だけ基本照会。再編・再接続後は新しい観測で再判定|整数文字列を維持。以前の出力・受理が一致しない場合に注意を表示。現在残高・成熟・外部出金は別判定|

1. 同一所有者・同額の複数注文で、元注文Oを取消Cまたは差替R。払い戻しキーはO。上場の取消行に所有者・金額が残らない場合は直前の注文を読む。同一遷移内の新規と取消で直前行がないとき、元署名の個別効果が取れる取消側だけ追跡する。差替後に新注文も清算し、二つの支払を混ぜない。
2. 連続板の部分約定で価格差400、残拘束3,000、累積解放3,400なら取消・失効分は3,000。失効はresting/partialからexpiredへの隣接状態と、元の期限DAAか市場時計を厳密に超えたことを確認。等号では失効にしない。上場清算で同じ拘束3,000、約定支払1,600なら未約定1,000と差額400を一行1,400で照合。
3. 失効探索は選択親を逆順に最大16状態ずつ、支払は順方向に最大16状態ずつ。契約上限を優先し各64ページ以内。上限、履歴欠落、同額列の重複は入金を確定しない。受理済みの直後に支払枝を外し、同一先端の世代変更と再接続も確認。署名や再送の権限は増えない。

回帰は[発生原因と期限](../../rpc/core/src/market_action/refund/origin.rs)の `continuous_cancel_excludes_improvements_and_binds_original_order`、`auction_refunds_unfilled_and_improvement_once_in_one_row`、`expiry_needs_a_selected_edge_strictly_after_either_original_deadline`、`order_route_checks_the_origin_root_and_stage_even_at_the_selected_tip`、`cancellation_payment_uses_the_original_order_and_current_acceptance`。Studioは `order_review_never_joins_another_generation_or_order` と order-settlement.test.ts、position-observation.test.ts。

## 口座　RFC・ADR 0001、0015、0016、0019　D01〜D04・D09〜D11

[共有読取](../../rpc/core/src/pq_account/migration.rs)でCLI・Wallet・WASMの移行行を、元EVM取引、受理ブロック、取引index、実行結果、skip、writer、所有者と受取先、ログの相対順で照合。既存の口座別上限を適用。RPC受領に絶対ログ番号がないため相対順の照合に限る。CLIの `wallet falcon status --at` と [receipt](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt.rs) は選択子がある場合にその親状態で凍結・保有・決済行を照合。先端ではhistoricalPositionCommittedByまたはmigrationStateCommittedByがnull。

検証担当は `receipt --remember` で再起動・撤回・再受理を確認。positionMigrationHistory.previousとlastWithdrawnは各1件。旧記録の欠落は不明。受取人変更、数量違い、拒否、無関係なログの混在も照合する。Studioはローカルのnode.ledger_journals.emergencyにownerとfreeze/recovery別のmanifest絶対パス・sha256を固定し、Walletから `wallet falcon review-emergency` を読む。ブラウザから新しいファイルを指定できない。ファイルまたは選択権限の変更で再検査。候補照合は送信・発効・独立復旧を認めない。

回帰は `position_credit_history_survives_restart_repeated_removal_and_reselection`、`selected_migrations_bind_receipt_and_absolute_log_order_across_unrelated_events`、`position_migration_requires_the_original_settlement_units_or_exact_refusal`、Studioの `browser_settings_cannot_add_or_replace_a_detached_wallet_file`、`emergency_review_uses_only_the_configured_owner_packet_and_read_only_result`、wallet-observation.test.tsとledger-browser.tsx。

## 外部採掘　RFC・ADR 0004〜0011、0015、0016、0018、0019　C01〜C07・D07・D09〜D11

[報酬検査](../../misaka/apps/cli/src/paid_submission/series_award_receipts/successor.rs)の `--inspect-rewards` で `--service-successor CLAIM=OFFER` を明示。系列外でも、指定分のdirectSpend、元の報酬予約、静的Job、搬送ブロックと期限を受賞親の[SDK読取](../../misaka/palw/sdk/src/resident_job.rs)で照合。verifiedPayments[].directSpend.successorObservationと該当Claimのmilestones.service、StudioのPaidProgressでEXEC・Original・役務・G14・Court・Final、待機理由と再開条件を比較する。混在支払の別Claimには転記しない。支払の方が新しく受賞親に後続Jobがなければ、後続だけ未観測。再読込時は同じ原本、選択子、import、世代を再確認。

回帰は `job_generation_is_bound_only_to_the_live_committing_child`、`carrier_and_static_job_are_distinct_from_payment_acceptance_and_payload`、`successor_never_inherits_a_replaced_generation_or_a_previous_original`、`successor_duty_tracks_only_its_nominated_share_and_disappears_on_reorg`、Studioの `successor_review_binds_award_parent_static_job_slot_and_selected_final` とpaid-handoff.test.ts。

## 残件と判定

連続板約定時の価格差・自己対当防止分は別のmodel feeの出力に対応する。返金キーでは追わない。次の実装先は個別移動番号と支払キーの復元、途中の注文が残らない場合の原本照合。独立復旧、一般旧資産の移行は本体の発効済み権限と旧権利別受領履歴、Prunedでの再読込は復元担当の認証済み履歴供給に依存する。P2の未加入ホーム間排他、旧送出記録の欠落、提供者による履行は共有予約と認証済み照会に依存。RFC-0013は提案段階。合意条件と公開条件は変更しない。

両リポジトリの祖先関係、差分の空白、変更Rustの構文を静的に確認。型検査、ビルド、試験実行、独立監査、実DB、署名、送金、公開、配備、pushは未実施。隔離会期は開始していない。[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当は会期前に同じ固定版の46行を作り、6有償モデル、6交代と第7世代、BFT全席停止、並列Job、障害復旧、経済・市場・同時負荷を含める。初回Final、自然受賞、拘束・成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現は独立判定。過去会期を合算しない。

## GPT API利用

公開可能な合成例をGPT-6.3 Astra highに4件。各担当がプレビューと送信時SHA256を照合し、git-dir内clients61に採否を記録。全件完答。推論は出力の内数。合計入力570、出力20,432、うち推論4,600、計21,002トークン、推定0.821840米ドル。回答は自動実行せず、独立監査には数えない。

|担当・工程|SHA256|入力／出力（推論）|採択点|
|---|---|---|---|
|主担当 review|`3976a769a6e0ef90d130bbf7089f1eb9c2f46055b1d0ecbcbb3730fe0175f8ac`|151／5,861（1,406）|取消IDと元注文キーの分離、累積解放の二重計上防止|
|採掘 tests|`0a10a8b205e878bc6e8ef81d9adb36cbe49f4ffd40cd3ba0b46003ae40c3c011`|155／6,897（2,887）|混在受賞、期限、再編の回帰|
|Wallet review|`810fd62155adb6dfa392ea54b627636891046d6dbfb9c438968de4a0cb864d0c`|134／4,242（158）|受領・ログの照合と拒否の分離|
|Studio review|`0555eb56faf6b44495b42e64699331fc0cecdca2a77c9de3eb1e40fba17fc9cb`|130／3,432（149）|異なる観測と復旧候補の混同防止|

## 本体担当との境界　注文返金以外の市場支払

[支払キー生成](../../consensus/core/src/palw_state_v2/moe3_order.rs)の `model_payout_key` は本体内部。公開済みの `sell_payout_key` と `order_creator_keys` は下表の用途に流用できない。[連続板](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/continuous.rs)と[上場清算](../../consensus/core/src/palw_state_v2/moe3_order/batch.rs)の既存書込と同じ入力を公開読取で照合する必要がある。

|本体での用途|キーのholder|支払先と金額の単位|
|---|---|---|
|moe3-clob-improvement|買い注文ID|買い手、当該移動で解放された現金。自己対当防止による解放を含む場合は内訳を保持|
|moe3-clob-sell|売り手|同一移動内の所有者ごとの合計|
|moe3-batch-sell|売り手|当該清算内の所有者ごとの合計|

必要な読取は選択ブロック、前後の状態root、DAA、モデル、元注文または清算レシート、所有者、該当する移動番号、用途、支払キー、受取人、総額、内訳の対象注文IDと数量。移動番号は受理取引のindexや約定番号と同一とは限らない。本体が既存遷移に基づく対応を公開できる場合は、合意書込を変えずその読取を利用する。クライアント側では元の受理・清算資料で内訳と合計を再照合してから支払列と受理履歴をたどる。旧版・資料不足・複数候補は支払不明とする。

### 統合67の追補

注文の `--include-refund` は売却代金と買い差額も対象にする。旧契約の売却・買い差額は移動番号、Court市場の売却は清算記録から決まるキーを用いる。異なる方式で補完しない。注文別観測で同一の一括支払を複数回表示する場合はブロックと支払キーで重複を除く。観測できない支払と、現在支出できる残高を区別する。
