# RFC-0016　市場・POSITION・報酬の通常経路

[共通の完了条件](t13-rfc-closure.md) ／ [RFC-0016](../rfc/0016-position-market-and-rewards.md) ／ [ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md)

①の統合79・80。基点は `8b22eee254`、追加は `fdaa680ee8`、統合80は `0d85abaf0e`。T13新規Genesis内の同一契約を3網で扱う。以下は静的に追った範囲。複数の義務をまとめた行があり、全規範要件の分母には使わない。試験実行、実測、監査、公開承認は未判定。

| 要件ID | 適用条件 | 入力・時計・上限 | 通常入口→消費先 | 保存・再開 | 観測・拒否 | 回帰定義と期待値 | 版・判定 |
|---|---|---|---|---|---|---|---|
| 0016/1–3/開設 | Genesis・正規採用 | model・artifact・既存市場 | install_genesis_market → record_opening → venue::opened | check_genesis_market_historyで再照合 | 開設済み市場を再初期化しない | autonomous_genesis_market_without_committee_survives_reorg_and_snapshot で原市場を維持 | 基点・接続待ち。④の追加採用時も同一性を確認 |
| 0016/4/配分 | MOE3 | 同一原資、50/20/20/5/5、席順 | allocate_coinbase → service_payments → moe3_award | 元期と未割当を保存 | 役務端数を席順で照合 | service_remainder_follows_committed_seat_order で順序一致 | 基点・接続待ち。④の資格と失権を含める |
| 0016/5/内部購入 | 市場成立 | 原資とプール残高 | MarketAmounts::quote → purchased_position_split → check_conservation | 受賞原本と配分を照合 | 合計が同じでも受取先別に拒否 | filled_receipt_rejects_shifted_atoms_with_the_same_total で付替え拒否 | 基点・実装確認 |
| 0016/6/手数料 | 新規通常売買と旧契約 | 累積約定額、作成者区分 | Clob::plan → fee → 約定履歴 | 既約定額を復元 | 新版は5% burn、旧版は元条件 | same_inputs_banded_auctions_and_sequential_clob で端数照合 | 基点・接続待ち。全旧版の再生 |
| 0016/7/永久LP | BMR1対象限定 | 停止区分・保留残高 | batch::close → 拘束解放 | checkpointの保有量を照合 | 恒久廃止と一時停止を区別 | ④の処分、②の回収、①の返金を同一履歴で比較する回帰を要照合 | 基点・接続待ち |
| 0016/8–9/返金 | 原資付き拒否 | 原資・支払枠・元受取人 | order_quote → fold → 支払待ち | 枠復帰後一度だけ支払、撤回可能 | 満枠で債務を失わない | funded_refund_waits_at_the_cap_then_pays_once_and_reverts で重複なし | 基点・実装確認 |
| 0016/9.1–10/期限と残額 | 原資別の受付契約 | 原期限・役務・失権 | moe3_award → retry_market | 未決原資と元期を保持 | 繰延、失効、役務の未割当を区別 | restored_legacy_cash_and_service_rights_follow_the_source_period で元期を維持 | 基点・接続待ち。GC2・最小版の全残額を照合 |
| 0016/暫定/連鎖撤回 | 暫定suffix | 選択親・nonce・許可・残高 | reserve_template_order_if → record_delta | 同一枝のprefixへ戻す | 暫定約定を外部支出に使わない | tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout で複数市場を巻戻す | 基点・接続待ち。②復元と③表示 |
| 0016/11.1–4/市場別時計 | 上場契約 | 開設点から15合意分×40回 | batch::advance_at → venue::advance → continuous | RUNと締切ごとの原本から再生 | 最終回の後だけ連続取引 | native_last_round_partial_fifo_restart_and_boundary_reorg で境界の再編を確認 | 基点・実装確認 |
| 0016/11.6.1/専用実行 | 上場・連続 | 期限・変更市場 | venue::advance → expiry::visit → finish_release | RANKからOPENを原本順に再読、予約数量を照合 | DAA・経過時間とも同値は有効。不一致は拒否 | sparse_rank_scan_skips_unsettled_auctions_and_preserves_open_id_order と restored_deadline_and_replayed_expiry_use_the_two_inclusive_clocks | 統合80・実装残。締切時・連続板が多い時の走査範囲を下記に記載 |
| 0016/11.6.2/価格別集計 | 受付・取消 | 価格・数量・注文ID | reservations::modify → verify_levels → clear_timed | snapshotでOPENから全予約を復元して照合。deltaで各水準を戻す | visit_pricesで範囲外・欠落を拒否 | whole_book_matches_grid_across_reorders_restarts_and_stops と native_last_round_partial_fifo_restart_and_boundary_reorg で取消・復元・価格順を確認 | 統合80・実装確認 |
| 0016/11.6.3/高速清算 | 上場締切 | 価格区間・LP・端数 | clear_listing → clear_timed → engine::select_band → batch::close | 注文原本・配分と復元後の売買合計を照合 | 不正数量を価格探索前に拒否 | same_inputs_banded_auctions_and_sequential_clob で全価格版と清算全体の一致、interior_pool_plateaus_and_ties で区間内同点、cumulative_prices_check_both_sides_before_the_first_quote で上限 | 統合80・実装確認。台帳全体の実測は別判定 |
| 0016/11.6.4/署名再利用 | 通常取引 | 網・署名対象・鍵・署名 | market_cache → 取引検査 | キャッシュの再開時は空 | 権限とnonceは都度判定 | full_identity_success_only_and_cold_restart で成功のみ再利用 | 基点・接続待ち。通常入口での方式別適用と検証量を照合 |
| 0016/11.6.5/所有者別予約 | 売買・部分約定 | 所有者・資産・予約・支払枠 | reservations::plan_execution → 残高と支払 | 注文別の拘束から再照合 | 支払枠不足時は予約を戻す | listing_template_reserves_only_eligible_orders_and_rolls_back_payout_refusal で仮予約撤回 | 基点・接続待ち。②の複数市場復元 |
| 0016/11.6.6/一括保存 | 選択受理 | 約定と残高差分 | TransitionBuilder → 選択状態 | HISTORY・TRADE・RUNと元帳を一括復元 | 未完保存は現用化しない | native_last_round_partial_fifo_restart_and_boundary_reorg に加えDB中断を照合 | 追加・接続待ち。②のDB境界 |
| 0016/11.6.7/容量 | 新規受付 | 総注文枠・約定数 | staged.projected_len → fits | 拒否時の板を維持 | 満枠でも枠の置換を許す | global_cap_can_refuse_only_the_increment_and_accept_a_slot_replacement で純増だけ拒否 | 追加・接続待ち。共通の検証量・作業領域上限 |
| 0016/11.6.8/同時負荷 | 実証担当 | 同一機材・固定負荷 | PALW併走と締切 | 同一履歴を再生 | p95/p99・CPU・RSS・滞留 | compare_market_load の比較範囲とD04の実機条件を照合 | 基点・接続待ち。性能未測定 |
| 0016/11.7/受付終了 | 設計のみ | 乱数窓・価格帯・有効版 | listingの時計 → market_phase | 不足地点から再判定 | 不足回を飛ばさない | failed_clock_checks_are_never_cached_and_cached_clocks_do_not_override_order_phase で期限再確認 | 基点・仕様決定待ち。未採択値を公開へ補完しない |
| 0016/11.8/連続板 | 正規の連続期間 | 注文ID・価格時間順・残高 | accept_cached → continuous::execute → stage → 台帳更新 → commit | 拒否時は計画破棄。再起動時は原本から再構築 | 拒否で次の有効注文の順位を変えない | abandoned_taker_plans_leave_fifo_volume_and_depth_unchanged と native_last_round_partial_fifo_restart_and_boundary_reorg で板とrootを比較 | 追加・実装確認 |
| 0016/12/発行履歴 | MDC-24 | 成熟Burn・120秒・720周期 | mdc::enqueue → mature → issue | restoreで過去の上限も再検査 | 期間超過や過大計上を拒否 | mdc24_import_rejects_old_tick_overdraft_even_with_balanced_prefixes で相殺済み超過も拒否 | 基点・接続待ち。②と枝別の復元 |
| 0016/12/発効 | 採択済み・公開未発効 | 対象網と元契約履歴 | preflight_market_tx_terms → 有効版 | 同一網の履歴を検査 | 条件不足時は発効不可 | mainnet_mdc_reserves_history_before_approval_but_cannot_activate_without_it で承認欠落を拒否 | 基点・接続待ち。④の発効表と照合。公開実値は別管理 |

[連続板](../../consensus/core/src/palw_model_market_v1/moe3/auction/clob.rs)と[台帳処理](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/continuous.rs)の間でのみ計画を保持する。DBの原子性や公開性能はこの変更単独で判定できない。[実測の引継ぎ](../devnet/t13-market-rewards.md#market-79)を参照。


## 統合80の走査と復元

基点 `460dfa9ac0`。上場の締切がない時、連続注文が全体の4分の1以下なら[既存の順位索引](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/expiry.rs)を使う。比率は点読みと順次読みを選ぶ実装上の目安で、価格・順序・認可条件には影響しない。市場ごとの残量が一致しなければ解放前に拒否する。回帰 `sparse_rank_scan_refuses_missing_or_misdirected_ranks_and_incorrect_market_lots` で欠落、別注文への誤参照、数量不一致、破損を区別する。

上場締切時、連続注文が多い時、上場中の市場がない時はOPENを一巡する。期限順の索引は未接続。変更のある市場と期限到来分だけに絞る要件は保留する。受理済みの状態形式・rootを変更していない。cold復元はcheck_market_checkpoint_v1で選択DAAと未失効の連続注文を照合する。undo・redoは元OPENと子の時計、HISTORYの終端・未約定量を照合する。上場注文の期限超過分は元の締切まで拘束する。実測は全46項目を維持し、同時締切・取消集中・連続板比率ごとに行う。
