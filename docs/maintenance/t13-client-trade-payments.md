# T13　市場代金の入金、P2原本とClaimの再照合　clients62

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20組と46項目の対応](t13-client-completion.md)、[clients61](t13-client-order-credits.md)の追補。両リポジトリとも専用ブランチ `codex/t13-complete-clients`。通常経路の実装と回帰コードを引き渡す。実行結果と公開可否は未判定。

|対象|統合元 → 直前版|今回のローカルコミット順|
|---|---|---|
|LLMarket|79663c7f69 → 019167b62d9726fdca11a2f9eff5711b600c8001|Claim `cca2b2dc561c043ef25ad180c1ddbb880e0cd2fa`、P2 `a5b263cca261358f4cdc3c30924cd54592de7714`、代金 `b3fc458f8e2e926dd684b21d14625abb019186fd`、同一ブロック取消 `861b80cb30cdd1508d246ce7a66868afe54ed581`|
|MISAKA-Studio|4a7c01ef3b → 75c4ff87aa41ac30e74ad905f58b2d6758ec3c10|実装 `25b172b4ccf4dc396084dd77a40ebcd2c1cb24e9`、docs/ledger-observations.md `f4fa88e91e25fada5655672580e29080735c41e7`|

## 市場の混在取引と資産　RFC・ADR 0015、0016、0018、0019　C01〜C07・D01〜D04・D09〜D11

|入口|照合と復元|観測|
|---|---|---|
|[CLI](../../misaka/apps/cli/src/palw_position.rs) `palw order-settlement --order ID --include-refund` と [SDK](../../misaka/palw/sdk/src/moe3_settlement.rs) `read_order_payments`|注文ID、前回のblock/root、tip、genesis、params、schedule、import epoch、公開世代を固定。支払照会後に注文と公開を再読|厳格なsettlement、orderRefund、orderPaymentsを分離。従来の既定照会とread_order_reviewを維持|
|[position-receipt](../../misaka/apps/cli/src/palw_position/journal/observation.rs)、[Wallet](../../wallet/core/src/utxo/context/market.rs)、[WASM](../../rpc/wrpc/wasm/src/client.rs) getMoe3OrderUpdate|[OrderUpdate](../../rpc/core/src/market_order.rs)のread_with_refundsで新旧注文を直列照会。署名済み原本・比較点を維持し、現在の入金状況だけを再計算|orderPaymentsとreplacedOrderPaymentsは別注文。旧決済・返金フィールドや保存点の意味を変えない|
|[外部RPC](../../rpc/service/src/resident_observation/trade_payment.rs) getPalwFenceSchedule|moe3-trade-origin-v1とmoe3-trade-placement-v1はtip、開始点、注文ID。moe3-trade-payment-v1は最後がネイティブ支払キー。GC2と市場の発効・選択親子・安全停止・状態root、再読時の世代を照合|[共通読取](../../rpc/core/src/market_action/client/refund_progress/trades.rs)は発生元を再読し、キューの全順序、支払ブロック、出力番号、受理子を照合。現先端での配賦、coinbase待ち、受理待ち、複数一致、受理を区別|
|Studio Order settlementとPOSITION|ローカルCLIの同じ注文と公開を照合し、以前の出力と比較。再接続時に同一URLでも旧応答を破棄|注文分、所有者総額、清算手数料、価格差、自己対当防止分を分ける。出力の消失に注意を表示。現在の残高・成熟・外部出金は別判定|

[ネイティブ支払キー](../../rpc/core/src/market_action/refund/trade.rs)は既存のモデル支払と同じドメイン、接頭辞、モデル、holder、DAA、移動番号、用途。合意書込に変更なし。連続売りは直前のOPENと受理ID集合から当該所有者の全約定を抽出し、同じ受注取引と優先番号ごとに純額を集計。上場売りは売買双方の数量とプール分が合う場合のownerRoundSaleだけを使う。両者のholderは所有者。買い手の即時解放は元注文IDを使い、後日の返金を含む累積額を二重計上しない。キューの既存行、支払先、金額、件数、移動順を照合する。

[同一ブロックの上場取消](../../rpc/service/src/resident_observation/refund_payment.rs)では、親に行がなく、終端が取消IDだけを保持する場合に、受理IDのrootとGC2の受理順を再構成し、発注と取消・差替えの両本体を取引位置で照合。元注文の数量・価格・所有者・モデル・回、nonce順と直後の返金行を使う。連続板の取消優先処理には流用しない。原本が欠ける場合は履歴不足、矛盾はエラー、読取中断は中断として扱う。

読取上限は移動番号0〜4095、受理ID最大512、内訳最大512、キューは注文ごとに最大64ページ、表示は最大64件・192 KiB。既存profileの小さい制限を優先。上限、旧応答、切れた約定履歴、特定できない出力は未観測を残す。上限は合意上の件数や手数料を変更しない。比較点の一致だけで未使用UTXOと判定しない。

### 検証担当の手順と回帰

1. 同額の連続売りを別取引で二つ、同じ売り手の複数注文を一取引で約定させる。入金先と順序を交換し、違う支払キー、受理子、親root、同じ先端の別世代を拒むことを各入口で照合。複数注文の上場売りは合算してから丸め、注文別純額を推定しない。
2. 買いの価格改善後に残量を取り消す。自己対当防止で約定なし、期限切れ、同一ブロックの上場差替え、元本体欠落でも比較。再起動・再編・再選択後に原本と支払先を再読し、過去の入金を流用しない。
3. Rustの `payment_layout_tracks_native_sell_and_creator_keys`、`same_value_owner_distributions_require_all_new_keys_and_exact_taker_shares`、`auction_fee_is_charged_once_and_buyer_release_excludes_later_refunds`、`direct_trade_page_rejects_refund_identity_deferred_queue_and_replaced_child`、`placement_is_not_a_later_maker_fill_or_cancellation`、`same_block_listing_replacement_uses_only_the_superseded_terms`、`listing_pair_uses_verified_body_rank_then_transaction_index`、`missing_listing_bodies_leave_payment_unknown_but_conflicts_are_not_downgraded`。Studioはorder-settlement.test.tsとorder_review_never_joins_another_generation_or_order。

## P2の復元と入力保護　RFC・ADR 0001、0012、0015、0018、0019　D01〜D04・D07・D09〜D11

[CLI](../../misaka/apps/cli/src/market_payout.rs) `palw market-payout inspect-inputs` と `protect-inputs` は `--request ID` または `--all` を指定。旧契約は明示policy ID、genesis、[封印台帳](../../misaka/palw/sdk/src/external_fulfillment/payout.rs)が一致する読取と永久保護に限定。読取時は共有ホームとrosterを作成しない。保護中断は先行予約を残し、同一原本で再照合。新規発行と送信には従来の発効条件を維持。

検証担当は登録済みホーム間の移動、旧保存点への復元、署名開始後の中断、送出保留、応答消失を個別に再現。署名不明、signedNotDispatched、dispatchUnknown、rpcAcknowledgedを比較し、送信権を再発行しないことを照合。Studio Network → Walletで一覧から同じ原本を選び、同意を取り直して4読取先の各tip・DAA・世代を照合する。旧応答の欠落は不明。公開IDから再読できるが、同意・過去の確認結果は引き継がない。外部提供者の現在の履行には別途認証済み受領証が必要。

回帰は `archived_payout_book_requires_both_policy_id_and_genesis_even_when_empty`、`payout_rollback_cannot_restore_signing_or_handoff_in_either_home`、`payout_withheld_before_rpc_is_neither_an_ack_nor_a_retry_grant`、`interrupted_payout_signing_stays_inspectable_and_never_begins_twice`、`payment_recheck_does_not_upgrade_legacy_import_only_publications`、`payout_occupancy_observation_does_not_create_a_home_or_publish_membership`、Studioのwallet-observation.test.ts、ledger-session.test.ts、ledger-browser.tsx、ネイティブのP2一覧と4者照合。

## 外部採掘と役務　RFC・ADR 0004〜0011、0015、0016、0018、0019　C01〜C07・D07・D09〜D11

[CLI](../../misaka/apps/cli/src/paid_submission/selected_replay.rs) `mining follow-paid-claim` は保存した段階原本、選択親、割当、EXEC、Claim、選出を完了判定前に照合する。切断、同一URL再接続、同じtipで公開世代を変更、競合する別ClaimのFinal、元の選択への復帰を比較する。外れた原本はclaim_reconciliation_pendingに理由と原期限・監視期限・再開条件を表示。同一プロセスで再接続だけを理由に再送回数をリセットしない。再起動時には署名原本と選択状態を再照合し、プロセス内の再送時計は持ち越さない。

Studio Service incomeで配賦、UTXO受理、選択先端での成熟、再投資の搬送、後続Job選択と原期限を比較する。Wallet時計の先行では成熟扱いにしない。再表示時の同期保留は同一アプリ内で維持し、再起動後は明示したIDから再読。回帰は `competing_close_and_claim_cannot_finish_a_retained_watch`、`same_tip_reconnect_and_republication_cannot_dispatch_or_reset_retry_budget`、`malformed_payment_publication_never_qualifies_as_another_selected_tip`、`publication_retries_only_transport_and_pending_state`、Studioのservice-income.test.tsとledger-browser.tsx。

## 判定と外部依存

両リポジトリで統合元の祖先関係、差分の空白、変更したRustの構文を静的に確認。ビルド、型検査、回帰実行、実機検証、実DB操作、署名、送金、独立監査、公開、配備、pushは未実施。Falconの独立復旧と一般旧資産の移行は発効済み権限・権利別の本体受領履歴、Prunedでの再読込は認証済み履歴供給に依存。P2は未加入ホーム、全保存先の同時巻戻し、旧版で記録のない送出、外部提供者の実履行を推定できない。RFC-0013は提案段階。合意・公開条件を変更しない。

隔離会期は開始していない。[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当は固定版ごとの会期前に46行を作り、6有償モデル、6交代と第7世代、BFT全席停止、並列Job、障害復旧、経済・市場・同時負荷を含める。初回Final、自然受賞、拘束・成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現は個別判定。過去会期の実績を合算しない。

## GPT API利用

GPT-6.3 Astra highに公開可能な合成例のみ4件。全件完答、各担当でプレビューと送信ハッシュを照合。各git-dirのclients62に記録。推論は出力の内数。合計入力538、出力23,370、うち推論5,870、計23,908トークン、推定0.939104米ドル。回答を自動実行せず、独立監査にも数えない。

|担当と工程|SHA256|入力／出力（推論）|採択点|
|---|---|---|---|
|主担当 tests|`bc535eadea2cbbebde50186e243b403168805e2ce90ff253bc63e40749e3b63f`|137／7,894（2,196）|合算と注文分の区別、移動番号・受取人と選択変更の回帰|
|採掘 tests|`bbdee80d6b8f307837d7f2334bf5d4a288719a94260a398cacbd9897b8a0856b`|128／6,379（2,878）|再選択、再接続と再送抑制の回帰|
|Wallet review|`313d42c2eec80febf71d35a4cde812d0e984252c654bc1b46eaa8543e880c8cc`|142／3,616（599）|旧版の保護、同一原本と予約照合、競合時の発行停止|
|Studio review|`6c3afa64225a99da6652c260b59e039f4cbdf253d36214075ff057c010371150`|131／5,481（197）|外部履行の区別、同意破棄と公開IDの再読|
