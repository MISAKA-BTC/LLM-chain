# T13-MARKET-1　上場オークションと選択履歴の引継ぎ

2026-12-28 JST　Codex④　専用ブランチ `codex/t13-listing`。開始 `09f5b18ec77f3763396eb4dfed2172e6414fb1e6` は `984af4148e`、`1981328f79` を含む。実装 `e54313cd82fac5a4e7b3bacac706ae2afc13e9a1`、凍結位置・Genesis照合 `da7c2ca9de55cdc1103ec44f2890ff5addf9e2b5`。作業場所は `/Users/wata/.codex/worktrees/llmarket-t13-listing/LLMarket`。T13新規Genesisを対象とし、T12移行、配布値追加、REVIEW_HOLDの変更なし。

[担当仕様](t13-codex4-listing-goal.md)と統合88の追記、[原則](../PRINCIPLES.md)、[市場](../rfc/0016-position-market-and-rewards.md#auction-controls)、[経済判断](../adr/0016-position-economics-and-permanent-liquidity.md)、[TB1](../rfc/0006-tb1-randomness-and-release.md)・[保管](../adr/0006-threshold-randomness-and-custody.md)、[EXEC](../rfc/0014-exec-schedule-and-capacity.md#t13-exec-issuance)、[保存](../rfc/0018-storage-pruning-and-ibd.md#t13-market-envelope)、[発効](../rfc/0020-devnet-release-and-migration.md#t13-tx-acceptance)に対応。以下はコードと静的照合の記録。ビルド・型検査・回帰実行・実DB・署名・支出・配備・実マージ・pushは今回未実施。

## 元ID別の入口と受入条件

[元台帳](t13-market-closure-matrix.md)の5行。パスの batch は [moe3_order/batch](../../consensus/core/src/palw_state_v2/moe3_order/batch.rs)、venue は [batch/venue](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs) を指す。

|元ID|通常入口と判定|保存、復元後の観測、拒否・保留|代表回帰、次の担当|
|---|---|---|---|
|0016/11.7/受付終了|モデル承認の opened → palw_candidate_v3 → advance_at → venue::advance → control → pricing → fold_orders。600秒で取消・変更を停止し、750秒から15秒ごとに処理。885秒に最終終了、900秒に清算。40回後RUNへ一度だけ移す|CLOCK・ACTIVE・RUN、版契約、9枠、凍結集合のroot、判定、基準・清算ID・表示標本を同じ選択差分で保持。listing_status の signedPeriod、auctionControl、waitingForDraw、referenceTick、referenceClearingId、priceBand。署名版・帯外・期限・停止を再検査|simultaneous_selected_clock_jump_restores_both_books_and_detects_missing_history、release_requires_later_selected_position_and_excludes_the_right_endpoint。①は世代と通常供給を統合し③は表示を照合|
|0016/11.6.5/所有者別予約|署名前の listing_clock_allows・preview_batch_limit、mempool、exec_refill、MarketWindowV1 の reserve_template_order_if、選択台帳の prepare_limit・plan_execution。買いの入金原本と売りの保有量を照合。取消・置換、部分約定と残額を同じ所有者と資産で集約|OPENと現金・モデル別POSITION・所有者・価格別の集計を reservations::replay で差分の両端から照合。支払枠拒否で仮予約を戻す。異なる署名期間を受理せず、既に資金を拘束した拒否注文は元の返金先に限定|multi_book_replay_requires_every_cash_position_and_release_index_in_the_same_delta、listing_template_reserves_only_eligible_orders_and_rolls_back_payout_refusal。②は再起動後の全残高を照合|
|0016/11.6.6/一括保存|TransitionBuilder で清算・約定・拘束解除・累計手数料・返金・売手債務を同じ遷移に置く。連続板は価格時間優先・先行取消・自己約定停止を維持|OPEN、RANK、両TRADE、HISTORY、CLOSE、FILL、CANCEL、RUN、待機支払と供給原本を checkpoint::replay、venue::replay::atomic と冷復元で照合。中間約定・順序・一方の索引欠落は拒否。部分状態を公開しない|continuous_replay_requires_both_trade_indexes_close_and_final_rank、native_last_round_partial_fifo_restart_and_boundary_reorg。②はDB同期書込みの直前・直後の中断と世代昇格を検証|
|0016/暫定/連鎖撤回|template/market_window と provisional::record_delta は保護済みprefixから選択親・次の位置・nonce・許可・残高を再構築。同DAA別親、旧候補への後続追加を拒否|共通祖先まで後続の依存注文・約定・返金を逆順で外し正規順で再適用。resident_observation/order::comparison は rolled-back / off-branch、消えた約定と清算を示す。market_action/client は元受理の撤回を previousAcceptanceRemoved とし、再送・引出し権限を与えない。欠落は previous-unavailable 又は保留。元債務・支払child・重複を refund_progress で照合|provisional_suffix_requires_the_exact_next_point_across_equal_daa_siblings、tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout、refund_pages_reject_a_gap_a_replaced_child_or_a_second_queue_entry。②は復元と署名・曝露保持、③は旧枝通知・再送抑止を照合|
|0016/11.6.8/同時負荷|resources::t13_market_budget、fits_listing_supply、reserve_t13_template、fast_cycle の保管残、[compare_market_load](../../consensus/core/src/palw_model_market_v1/moe3/auction/load.rs)|空市場を含めた同時締切の枠を先取り。注文単位と固定処理を分け、履歴・候補の合計超過は選定保留。現物資源の測定は別判定|t13_obligations_reopen_market_wide_reservations_before_any_new_order。①②と実証担当が下記D04で実測|

[会計7件](t13-market-review-86.md)は開設、配分、手数料、永久LP、期限と残額、発行履歴、発効の元契約を継続。モデルの再承認で時計を作り直さない。配分、MDC、旧債務、内部購入、連続板の経済条件を維持する。清算原本の回は0起算のまま保存する。

## 発効と署名

- [検査入口](../../consensus/core/src/config/params/validation.rs)で統合①の check_t13_market_1_startup が時計、計画容量、発効と発行を検査。続いて preflight_market_tx_terms と [check_market_1_supply(false)](../../consensus/core/src/palw_tx_profile/market_1.rs) が板、網、Genesis、H、役務、保管枠、供給契約を検査する。供給方式・組数・必要保管量は板ID経由でTX、SCHEDULE、Courtに結合する。旧候補のIDを流用しない。
- Courtのみの段階で新市場を選ばない。公開P2はHから市場条件を固定する。[check_opening](../../consensus/core/src/config/params/mainnet_activation.rs) は market_1_history_at で構成中のP2を照合する。後続Minimal未設定の中間状態では実運転の t13_market_1_at は偽となる。最終の validated_runtime_params で check_market_1_supply(true) を要求。公開は後続のMinimal発効DAAがHより大きく、隔離はHと同時。公開版で後続Minimalを設定済みなら市場はHから、発行はMinimalから。契約照合では発行の現在可否を市場選択に読み替えない。
- 起動検査から realtime_exec_active_at → exec_terms_match、また供給検査から palw_active_exec_schedule_at → palw_schedule_candidate_valid → mainnet_market_at → MarketV1::check → check_market_1_book を参照する。これらから起動検査や履歴検査を再呼出ししない。旧版では v6 の欠落終了と既存の署名形式を再生する。
- H前の市場は再上場しない。Genesis起点を扱う板はH=0の明示と原開設・artifact一致を要求する。共通のFastFinal600の正の発効DAA、先行する採択親の要件は緩めていない。現行の段階的な公開設定ではH=0の契約は作成できない。公開MDCの承認表も空のまま。これらの値は追加していない。
- ③向けの符号化は v7 の signedPeriod を上場 `0x4c4d070100000000 + n`、連続 `0x4c4d070200000000` とした。署名対象の元payloadと入金先を照合した後に内部の回番号へ変換する。v6との相互代用は不可。標準RPCは集計だけを提示し、個別結果は注文IDと元受理記録を使って別途照合する。公開取引の秘匿は保証しない。

## 供給、境界、価格と復元

1. [fast_vss/listing](../../consensus/core/src/palw_state_v2/fast_vss/listing.rs) が署名済みの役務世代で市場用の独立した組を先行準備する。各市場の同時利用枠に5組を用意し、10列目は割り当てない。通番は `(cycle × 256 + lane) × 10 + i`。各回で [supply](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/supply.rs) が全9枠のReady、全dealer列、各席の役務、通信鍵、元の担保・期限・容量を一括確認する。担当世代と保管額は既存の同意契約内に限る。EXEC、PANEL、ROLEと原本を共用しない。
2. [control](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/control.rs) は当該位置の注文処理前にOPEN集合を注文ID順に固定する。凍結位置、blue score、DAA、時刻も解放署名に拘束する。市場時計は選択親由来の経過msに前進上限を適用し、TB1照合では元の起点を足す。通常worker、保管者、受理、復元で同じ窓を使う。署名・曝露記録は旧枝分も保持し、ローカル記録で結果を選ばない。
3. 同じDAAでも後続位置の正規証拠だけを半開区間で受理する。復元seedと独立通番を使い§11.7.2のBorsh順・SHA-256・LE 4語・u128棄却法を適用。pending は受付保留、continue はその位置から再開、draw は終了。unassigned は全枠不成立、timeout は元の凍結を再確認した解放欠落、conflict は矛盾、rejected は全語棄却、skipped は窓飛越、last は最終境界。別通番への切替・遡及受付なし。履歴欠落や矛盾する台帳は復元拒否・再取得対象とし、抽選の不成立に数えない。
4. [pricing](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/pricing.rs) が開設時のXL/(95U)を整数化し同距離は低い方を選ぶ。U=0を拒否。確認済みのblockとblue scoreに対し直近4回、利用者間4ロット以上、実約定各側2所有者以上の最新清算を一度だけ使う。内部購入・プール分は除外。基準移動±2%と帯±5%は内向きに丸める。遅い決済で既開始回を書き換えない。5合意秒単位の標本は両側各2所有者未満で抑制、表示可能で不成立なら価格なし・数量ゼロ。表示標本を清算入力にしない。
5. ②への復元入口は通常の checkpoint::replay、check_listing_contract_v1、restore_minimal_gc2_activation_history_v1、moe3_maturity_restore と palw_state_carriage_rpc_v1。欠けた凍結、解放証拠、旧枝の清算ID、残高索引、誤った版の履歴を拒否する。PrunedとArchivalで同じtip、root、取込世代を固定し、資料が揃うまで署名・再送・二重返金を進めない。

## 実証担当への手順

[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を次の隔離会期ごとに全行計画し、未実施・部分・失敗には理由と再開条件を残す。初回Final、自然受賞、拘束と成熟、UTXO決済、再投資、無人後続Job、公開再現を別判定とする。今回の静的結果を会期合格に合算しない。

- D01〜D03 はH直前・一致・飛越、600秒、750秒から15秒ごと、885秒、900秒、36,000秒の各前後1msと一致、停止と再開、空回、多市場、再送を検証する。通常の9枠確保で継続と終了の双方を観測し、未割当、欠落、矛盾、時刻飛越と別に数える。後続位置の証拠、採択前後、受付集合、返金UTXOの一回性を追う。
- D04 は同一機材・同じ固定履歴でPALW単独、参照版併走、候補併走を比較する。会期開始前に機材、制限、負荷、反復数、許容遅延、PALW低下率、各資源の上限を固定する。複数市場同時締切、単一市場集中、大量取消、キャッシュ全失効、上限直前・一致・超過を再生する。市場別にtip、block、blue score、モデル、回、注文ID、選択順で結び、受付はOPENまたは即時約定、保留はauctionControl、取消はCANCEL、約定はFILL・TRADEとCLOSE、残高反映は同じ差分の予約・支払・DB反映で採る。拒否は版・帯・期限・資金・役務・容量・履歴欠落別に分ける。受付、取消、清算、書込みのp95/p99、CPU時間、RSS、検証回数、DB書込量、滞留、PALW処理量、期限逸失、実効受付時間と片側偏りを市場別に集計する。上限内の連続回で滞留が累積せず、締切p99が参照版より短く、全事前基準と4台の再起動・再編・IBD後の一致を満たすこと。閾値・実測は未確定。
- D05・D08・D11 はMDC成熟、Courtの元契約、同一入力での網間の差を照合する。保管者の実在、同意した役務資源、収録可能量、独立した承認、実際の署名・鍵・DB・同期は実証待ち。REVIEW_HOLD解除と公開は別承認。

## 静的確認と分担

実装2コミットはRust 73ファイル、追加4,482行、削除195行。`git diff --check` と `rustfmt --edition 2024 --config skip_children=true --emit stdout` による構文読取を実施。統合① `8b239f206862c06b7d2f18af2dfc2ff4efecb3be` に対する仮マージ結果は `e8a4336b7228ba3843de0690672ae3276977324b`。競合なし。共有2ファイル params/validation.rs と palw_tx_profile/market_1.rs は仮マージ後も構文・関数呼出しを照合した。①の共通EXEC・TB1、②のDB・同期、③の画面は各担当が統合判定する。

### GPT API利用記録

Agent Graph の GPT-6.3 Astra、review、high。合成例のみ、プレビューと送信のSHA256を照合。4件完了。推論は出力に含み、合計入力621、出力12,146、うち推論1,004、推定0.490808米ドル。自動実行・再送なし。採否は各担当がソースと仕様を照合し決定した。独立監査とは別に扱う。

|担当|SHA256|入力|出力（内推論）|採否|
|---|---|---:|---:|---|
|主担当・境界、統合|af3065f364bc0065addce541d9e794d4c1fe7894baf760a34dda258d887480a8|163|6521（299）|注文前凍結、半開区間、原判定保持を採用|
|A・価格、観測|cb728b81f98c9799cc497782ae45fe716ae9f895557d2673c5b1f0975b027ca7|153|3751（362）|同高別清算、一回性、丸めと所有者検査を採用。古い清算への遡及は不採用|
|B・予約、復元|6899e283ca1e55138c6348f4e969be910a8b2026db6b64bb9af624e853fcc524|142|1293（209）|市場横断の拘束額照合、予約撤回を採用|
|C・発効、供給|5b49c57ce8a88e858b14620efba6bac894137d57a46fd5722e679ba0f1c0212d|163|581（134）|9枠同時割当、矛盾区別、曝露保持を採用|

### 新規回帰35件

基点との関数名・テスト属性差分を抽出し、仮マージ結果にも各定義が残ることを確認。既存回帰の拡張は件数外。すべて実行前。

|ファイル|関数|
|---|---|
| [consensus/core/src/palw_market_observation_v1/tests.rs](../../consensus/core/src/palw_market_observation_v1/tests.rs) | `market_one_open_order_requires_original_signed_period_and_dynamic_reference`、`only_the_locally_pinned_order_contract_selects_market_one` |
| [consensus/core/src/palw_model_market_v1/moe3/auction/pricing.rs](../../consensus/core/src/palw_model_market_v1/moe3/auction/pricing.rs) | `first_reference_rounds_half_down_then_clamps_with_wide_products`、`price_band_and_step_round_inward_without_widening_on_repeated_limits` |
| [consensus/core/src/palw_state_v2/fast_vss/listing.rs](../../consensus/core/src/palw_state_v2/fast_vss/listing.rs) | `market_rounds_are_disjoint_across_leases_lanes_and_execution`、`listing_capacity_reserves_history_and_original_preparation_before_market` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/reservations/replay.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/reservations/replay.rs) | `multi_book_replay_requires_every_cash_position_and_release_index_in_the_same_delta` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/venue/control/tests.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/control/tests.rs) | `signed_listing_period_never_aliases_an_older_market`、`listing_draw_uses_the_first_unbiased_little_endian_word_and_exact_domain`、`release_requires_later_selected_position_and_excludes_the_right_endpoint`、`two_unassigned_markets_freeze_once_and_reopen_all_forty_rounds_before_clob`、`simultaneous_selected_clock_jump_restores_both_books_and_detects_missing_history`、`only_explicit_zero_cut_queues_the_original_genesis_pool_once` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/venue/pricing/tests.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/pricing/tests.rs) | `latest_confirmed_receipt_moves_once_and_reorg_replaces_the_source`、`fourth_round_is_inclusive_and_older_receipts_expire_even_on_a_jump`、`two_sided_filled_owners_exclude_unfilled_orders_and_pool_volume`、`quote_uses_latest_five_second_boundary_and_never_leaks_a_stale_sample`、`valid_two_sided_orders_allow_a_published_zero_and_expiry_suppresses_it`、`replay_requires_the_same_round_price_and_the_same_close_identity`、`legacy_snapshot_may_not_adopt_an_orphan_market_one_band`、`one_band_governs_limits_no_match_releases_and_clearing_candidates` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/venue/replay/atomic.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/replay/atomic.rs) | `maker_replay_compares_intermediate_priority_lots_fees_and_release`、`continuous_replay_requires_both_trade_indexes_close_and_final_rank` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/venue/supply/tests.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/supply/tests.rs) | `listing_grant_all_nine_half_open_windows_and_serial_exhaustion`、`listing_market_freeze_commits_opening_assignment_and_generation_before_reorg`、`listing_native_grant_wire_and_corrupt_clock_are_not_unassigned`、`simultaneous_market_capacity_closes_once_and_keeps_old_opening_after_handover`、`listing_tb1_origin_and_lagging_market_keep_the_original_window` |
| [consensus/core/src/palw_state_v2/moe3_order/provisional.rs](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs) | `historical_suffix_cannot_be_appended_to_a_candidate_after_a_reorg` |
| [consensus/core/src/palw_tx_profile/market_1.rs](../../consensus/core/src/palw_tx_profile/market_1.rs) | `v7_p2_construction_and_runtime_have_distinct_minimal_requirements`、`v7_pre_provider_commitment_and_detached_schedule_cannot_activate` |
| [consensus/src/pipeline/virtual_processor/processor/template/market_window.rs](../../consensus/src/pipeline/virtual_processor/processor/template/market_window.rs) | `provisional_suffix_requires_the_exact_next_point_across_equal_daa_siblings` |
| [mining/src/manager/exec_refill.rs](../../mining/src/manager/exec_refill.rs) | `listing_refill_keeps_signed_versions_distinct_and_never_chains_continuous_cancels` |
| [misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common/fast_cycle.rs](../../misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common/fast_cycle.rs) | `market_custody_separates_concurrent_boundaries_and_refuses_a_new_branch_binding` |
| [rpc/core/src/market_position/publication/book.rs](../../rpc/core/src/market_position/publication/book.rs) | `market_one_aggregate_keeps_suppression_distinct_from_no_match` |
