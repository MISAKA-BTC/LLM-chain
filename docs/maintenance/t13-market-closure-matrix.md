# RFC-0016　市場・POSITION・報酬の通常経路

[統合85の仕様決定](t13-spec-decisions-85.md)により該当行を実装残に更新。既存の入口と回帰名は変更前の参照先を含む。

[共通の完了条件](t13-rfc-closure.md) ／ [RFC-0016](../rfc/0016-position-market-and-rewards.md) ／ [ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md)

①の統合79・80。基点は `8b22eee254`、追加は `fdaa680ee8`、統合80は `0d85abaf0e`。T13新規Genesis内の同一契約を3網で扱う。以下は静的に追った範囲。複数の義務をまとめた行があり、全規範要件の分母には使わない。試験実行、実測、監査、公開承認は未判定。

| 要件ID | 適用条件 | 入力・時計・上限 | 通常入口→消費先 | 保存・再開 | 観測・拒否 | 回帰定義と期待値 | 版・判定 |
|---|---|---|---|---|---|---|---|
| 0016/1–3/開設 | Genesis・正規採用 | model・artifact・既存市場 | install_genesis_market → record_opening → venue::opened | check_genesis_market_historyで再照合 | 開設済み市場を再初期化しない | autonomous_genesis_market_without_committee_survives_reorg_and_snapshot で原市場を維持 | 統合86・実装確認。[④の実装](t13-market-accounting-handoff.md)と[統合側照合](t13-market-review-86.md)。公開判定は別 |
| 0016/4/配分 | MOE3 | 同一原資、50/20/20/5/5、席順 | allocate_coinbase → service_payments → moe3_award | 元期と未割当を保存 | 役務端数を席順で照合 | service_remainder_follows_committed_seat_order で順序一致 | 統合86・実装確認。[④の実装](t13-market-accounting-handoff.md)と[統合側照合](t13-market-review-86.md)。公開判定は別 |
| 0016/5/内部購入 | 市場成立 | 原資とプール残高 | MarketAmounts::quote → purchased_position_split → check_conservation | 受賞原本と配分を照合 | 合計が同じでも受取先別に拒否 | filled_receipt_rejects_shifted_atoms_with_the_same_total で付替え拒否 | 基点・実装確認 |
| 0016/6/手数料 | 新規通常売買と旧契約 | 累積約定額、作成者区分 | Clob::plan → fee → 約定履歴 | 既約定額を復元 | 新版は5% burn、旧版は元条件 | same_inputs_banded_auctions_and_sequential_clob で端数照合 | 統合86・実装確認。[④の実装](t13-market-accounting-handoff.md)と[統合側照合](t13-market-review-86.md)。公開判定は別 |
| 0016/7/永久LP | BMR1対象限定 | 停止区分・保留残高 | batch::close → 拘束解放 | checkpointの保有量を照合 | 恒久廃止と一時停止を区別 | ④の処分、②の回収、①の返金を同一履歴で比較する回帰を要照合 | 統合86・実装確認。[④の実装](t13-market-accounting-handoff.md)と[統合側照合](t13-market-review-86.md)。公開判定は別 |
| 0016/8–9/返金 | 原資付き拒否 | 原資・支払枠・元受取人 | order_quote → fold → 支払待ち | 枠復帰後一度だけ支払、撤回可能 | 満枠で債務を失わない | funded_refund_waits_at_the_cap_then_pays_once_and_reverts で重複なし | 基点・実装確認 |
| 0016/9.1–10/期限と残額 | 原資別の受付契約 | 原期限・役務・失権 | moe3_award → retry_market | 未決原資と元期を保持 | 繰延、失効、役務の未割当を区別 | restored_legacy_cash_and_service_rights_follow_the_source_period で元期を維持 | 統合86・実装確認。[④の実装](t13-market-accounting-handoff.md)と[統合側照合](t13-market-review-86.md)。公開判定は別 |
| 0016/暫定/連鎖撤回 | 暫定suffix | 選択親・nonce・許可・残高 | reserve_template_order_if → record_delta | 同一枝のprefixへ戻す | 暫定約定を外部支出に使わない | tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout で複数市場を巻戻す | 基点・接続待ち。②復元と③表示。[M01 の164追補](t13-implementation-finish92-handoff.md#handoff164) 9bee240699（入口照合） 12164a8f08。[M01 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c 6a1e02d39e 805f0f5d41 Studio 1013f81。[M01 の167追補](t13-implementation-finish92-handoff.md#handoff167) 31dc1c2b28。[M01 の168追補](t13-implementation-finish92-handoff.md#handoff168) ff634b97d5 Studio fbdfcbe。[M01 の169追補](t13-implementation-finish92-handoff.md#handoff169) Studio 59a809a。[M01 の170追補](t13-implementation-finish92-handoff.md#handoff170) b0aaab5bf5。[M01 の174追補](t13-implementation-finish92-handoff.md#handoff174) e92d3331f1。[M01 の175追補](t13-implementation-finish92-handoff.md#handoff175) e84bb2a585。[M01 の177追補](t13-implementation-finish92-handoff.md#handoff177) 1f38ea9425。[M01 の179追補](t13-implementation-finish92-handoff.md#handoff179) 2c78f6fbaa。[M01 の180追補](t13-implementation-finish92-handoff.md#handoff180) 379555656d Studio 5760f2d。[M01 の181追補](t13-implementation-finish92-handoff.md#handoff181) af8790a505。[M01 の182追補](t13-implementation-finish92-handoff.md#handoff182) b2b8e6f792。[M01 の265追補](t13-implementation-finish92-handoff.md#handoff265) 0ca290cbdc。[M01 の266追補](t13-implementation-finish92-handoff.md#handoff266) 6d92220bcc |
| 0016/11.1–4/市場別時計 | 上場契約 | 開設点から15合意分×40回 | batch::advance_at → venue::advance → continuous | RUNと締切ごとの原本から再生 | 最終回の後だけ連続取引 | native_last_round_partial_fifo_restart_and_boundary_reorg で境界の再編を確認 | 基点・実装確認 |
| 0016/11.6.1/専用実行 | 上場・連続 | 市場ID、経過期限、DAA期限、全板上限 | venue::advance → expiry::visit_due → close・finish_release | OPENから市場と両期限を再構築、両方向の差分で更新 | 同値は有効、二重失効でもID順に一度、未到来市場の注文は取得しない | selected_schedule_visits_only_due_orders_in_original_order_once、derived_schedule_survives_reversed_delta_and_rejects_changed_deadlines で逐次版と巻戻しを照合 | 統合81・実装確認。実測は11.6.8 |
| 0016/11.6.2/価格別集計 | 受付・取消 | 価格・数量・注文ID | reservations::modify → verify_levels → clear_timed | snapshotでOPENから全予約を復元して照合。deltaで各水準を戻す | visit_pricesで範囲外・欠落を拒否 | whole_book_matches_grid_across_reorders_restarts_and_stops と native_last_round_partial_fifo_restart_and_boundary_reorg で取消・復元・価格順を確認 | 統合80・実装確認 |
| 0016/11.6.3/高速清算 | 上場締切 | 価格区間・LP・端数 | clear_listing → clear_timed → engine::select_band → batch::close | 注文原本・配分と復元後の売買合計を照合 | 不正数量を価格探索前に拒否 | same_inputs_banded_auctions_and_sequential_clob で全価格版と清算全体の一致、interior_pool_plateaus_and_ties で区間内同点、cumulative_prices_check_both_sides_before_the_first_quote で上限 | 統合80・実装確認。台帳全体の実測は別判定 |
| 0016/11.6.4/署名再利用 | 通常取引 | 網・署名対象・鍵・署名 | market_cache → 取引検査 | キャッシュの再開時は空 | 権限とnonceは都度判定 | full_identity_success_only_and_cold_restart で成功のみ再利用 | 統合83・実装確認。MOE3全4タグ、EVM V1・Falcon V2。検証予算は温冷共通 |
| 0016/11.6.5/所有者別予約 | 売買・部分約定 | 所有者・資産・予約・支払枠 | reservations::plan_execution → 残高と支払 | 注文別の拘束から再照合 | 支払枠不足時は予約を戻す | listing_template_reserves_only_eligible_orders_and_rolls_back_payout_refusal で仮予約撤回 | 統合82・接続待ち。所有者別に複数市場の原本と集計を照合。②とのDB復元全体を引き続き確認。[M02 の164追補](t13-implementation-finish92-handoff.md#handoff164) 9bee240699（入口照合） d285d66b40 12164a8f08 / Studio cd09354 28ab79e。[M02 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c 6a1e02d39e 805f0f5d41 Studio 1013f81。[M02 の167追補](t13-implementation-finish92-handoff.md#handoff167) 31dc1c2b28。[M02 の168追補](t13-implementation-finish92-handoff.md#handoff168) ff634b97d5 Studio fbdfcbe。[M02 の169追補](t13-implementation-finish92-handoff.md#handoff169) Studio 59a809a。[M02 の170追補](t13-implementation-finish92-handoff.md#handoff170) b0aaab5bf5 |
| 0016/11.6.6/一括保存 | 選択受理 | 約定と残高差分 | TransitionBuilder → 選択状態 | HISTORY・TRADE・RUNと元帳を一括復元 | 未完保存は現用化しない | native_last_round_partial_fifo_restart_and_boundary_reorg に加えDB中断を照合 | 追加・接続待ち。②のDB境界。[M03 の164追補](t13-implementation-finish92-handoff.md#handoff164) 0c547d961f。[M03 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c。[M03 の167追補](t13-implementation-finish92-handoff.md#handoff167) 31dc1c2b28。[M03 の168追補](t13-implementation-finish92-handoff.md#handoff168) ff634b97d5 Studio fbdfcbe。[M03 の169追補](t13-implementation-finish92-handoff.md#handoff169) Studio 59a809a。[M03 の170追補](t13-implementation-finish92-handoff.md#handoff170) b0aaab5bf5。[M03 の171追補](t13-implementation-finish92-handoff.md#handoff171) 69d8709a0f 1d1a8f0efd。[M03 の174追補](t13-implementation-finish92-handoff.md#handoff174) e92d3331f1。[M03 の175追補](t13-implementation-finish92-handoff.md#handoff175) e84bb2a585。[M03 の177追補](t13-implementation-finish92-handoff.md#handoff177) 1f38ea9425。[M03 の179追補](t13-implementation-finish92-handoff.md#handoff179) 2c78f6fbaa。[M03 の180追補](t13-implementation-finish92-handoff.md#handoff180) 379555656d Studio 5760f2d。[M03 の181追補](t13-implementation-finish92-handoff.md#handoff181) af8790a505。[M03 の182追補](t13-implementation-finish92-handoff.md#handoff182) b2b8e6f792。[M03 の265追補](t13-implementation-finish92-handoff.md#handoff265) 0ca290cbdc。[M03 の266追補](t13-implementation-finish92-handoff.md#handoff266) 6d92220bcc |
| 0016/11.6.7/容量 | 新規受付 | 総注文枠・約定数 | staged.projected_len → fits | 拒否時の板を維持 | 満枠でも枠の置換を許す | global_cap_can_refuse_only_the_increment_and_accept_a_slot_replacement で純増だけ拒否 | 統合84・実装確認。全市場の同時上限を受付と起動で共有。索引復元の並列化は既存の作業領域内に限定。実測待ち |
| 0016/11.6.8/同時負荷 | 実証担当 | 同一機材・固定負荷 | PALW併走と締切 | 同一履歴を再生 | p95/p99・CPU・RSS・滞留 | compare_market_load の比較範囲とD04の実機条件を照合 | 基点・接続待ち。性能未測定。[M04 の164追補](t13-implementation-finish92-handoff.md#handoff164) 9bee240699（入口照合）。[M04 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c bf77736578 |
| 0016/11.7/受付終了 | T13採択・未発効 | 乱数窓・価格帯・有効版 | listingの時計 → market_phase | 不足地点から再判定 | 不足回を飛ばさない | failed_clock_checks_are_never_cached_and_cached_clocks_do_not_override_order_phase で期限再確認 | 統合89・実装確認。[専用準備から復元と公開表示まで](#market-89)。実測は別判定 |
| 0016/11.8/連続板 | 正規の連続期間 | 注文ID・価格時間順・残高 | accept_cached → continuous::execute → stage → 台帳更新 → commit | 拒否時は計画破棄。再起動時は原本から再構築 | 拒否で次の有効注文の順位を変えない | abandoned_taker_plans_leave_fifo_volume_and_depth_unchanged と native_last_round_partial_fifo_restart_and_boundary_reorg で板とrootを比較 | 追加・実装確認 |
| 0016/12/発行履歴 | MDC-24 | 成熟Burn・120秒・720周期 | mdc::enqueue → mature → issue | restoreで過去の上限も再検査 | 期間超過や過大計上を拒否 | mdc24_import_rejects_old_tick_overdraft_even_with_balanced_prefixes で相殺済み超過も拒否 | 統合86・実装確認。[④の実装](t13-market-accounting-handoff.md)と[統合側照合](t13-market-review-86.md)。公開判定は別 |
| 0016/12/発効 | 採択済み・公開未発効 | 対象網と元契約履歴 | preflight_market_tx_terms → 有効版 | 同一網の履歴を検査 | 条件不足時は発効不可 | mainnet_mdc_reserves_history_before_approval_but_cannot_activate_without_it で承認欠落を拒否 | 統合86・実装確認。[④の実装](t13-market-accounting-handoff.md)と[統合側照合](t13-market-review-86.md)。公開判定は別 |

[連続板](../../consensus/core/src/palw_model_market_v1/moe3/auction/clob.rs)と[台帳処理](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/continuous.rs)の間でのみ計画を保持する。DBの原子性や公開性能はこの変更単独で判定できない。[実測の引継ぎ](../devnet/t13-market-rewards.md#market-79)を参照。


## 統合80の走査と復元（統合81の前段階）

基点 `460dfa9ac0`。上場の締切がない時、連続注文が全体の4分の1以下なら[既存の順位索引](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/expiry.rs)を使う。比率は点読みと順次読みを選ぶ実装上の目安で、価格・順序・認可条件には影響しない。市場ごとの残量が一致しなければ解放前に拒否する。回帰 `sparse_rank_scan_refuses_missing_or_misdirected_ranks_and_incorrect_market_lots` で欠落、別注文への誤参照、数量不一致、破損を区別する。

上場締切時、連続注文が多い時、上場中の市場がない時はOPENを一巡する。期限順の索引は未接続。変更のある市場と期限到来分だけに絞る要件は保留する。受理済みの状態形式・rootを変更していない。cold復元はcheck_market_checkpoint_v1で選択DAAと未失効の連続注文を照合する。undo・redoは元OPENと子の時計、HISTORYの終端・未約定量を照合する。上場注文の期限超過分は元の締切まで拘束する。実測は全46項目を維持し、同時締切・取消集中・連続板比率ごとに行う。


## 統合81の市場別・期限別索引

基点 `5332e14bb7`。[通常の行書込](../../consensus/core/src/palw_kernel_route_fold_v1.rs)と[差分の適用・取消](../../consensus/core/src/palw_state_v2.rs)は、OPENを変更する直前に同じ `update_market_schedule` を呼ぶ。注文の残量だけが変わる部分約定ではキーを動かさない。取消・失効・全約定では旧キーを除き、逆順では旧注文から復元する。上場注文のDAA超過は即時解放せず元の締切まで待つ。連続注文の時刻期限は市場開始時刻と署名済み経過期限の和で表す。表現可能範囲を超える和は最大時刻でも超過しない。

[期限抽出](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/expiry.rs)は締切市場のID範囲と両期限を厳密に超過したIDの和集合をとる。対象原本をID順に照合し、従来と同じ失効・市場別清算・返金順を保つ。変更のない市場のOPENは走査しない。ACTIVE時計は最大256件まで空回の進行を確認する。連続板の復元、複数市場の事前読込、上場気配は指定市場のID範囲に限る。受付前の他市場の空き枠見積は期限索引から求め、実残高を解放しない。選択状態の全体監査、所有者の市場横断残高、旧単一周期契約に必要な全件検査は維持する。

[経路状態](../../consensus/core/src/palw_kernel_route_v1.rs)の索引は保存対象外。復号と配布行からの復元は原本全体とRUNを検査した後に再構築する。既存の状態root、取引形式、公開発効条件を維持した。Pruned用複製にも索引を伴わせ、選択チェックポイントで件数・両期限・DAAを照合する。NativeHeap、復号と行書込の予約に市場キーと両期限キーのBTree領域を含めた。

回帰定義 `selected_schedule_rebuilds_from_unordered_markets_and_saturates_unreachable_deadline` は別市場の開設時刻と最大期限、`native_last_round_partial_fifo_restart_and_boundary_reorg` は原本と永続バイト列、配布行、部分約定、失効のundo・redoを照合する。新規に実行した試験はない。全46項目の次会期ではD04・D11で締切集中、期限重複、再編、復元の全件版との同値性とCPU・RAM・遅延を測る。


## 統合82　所有者別の注文検索と市場横断の拘束

基点 `43c1d5ccf5`。[OwnerBook](../../rpc/service/src/resident_observation.rs)の連続板照会は[所有者と注文IDの範囲](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/expiry.rs)で当該所有者の原本だけを読む。市場別の期限索引と同じ処理で追加・除去し、残数量だけの変更では維持する。原本IDの所有者が途中で変わる差分を拒否する。配布行・復号・再編で再構築し、全市場の上限と件数を照合する。

[残高の確認](../../consensus/core/src/palw_state_v2/moe3_order/batch/reservations.rs)は、当該所有者の買い拘束総額、注文をもつ各市場と照会市場の買いロット・売りロット・売り拘束量を原本から照合する。受付・決済の権限や発効設定は変えない。[通常書込](../../consensus/core/src/palw_state_v2/native_writers.rs)と[復号](../../consensus/core/src/palw_native_resource_v1/wire_kernel_aux.rs)の予約、NativeHeapに所有者キー分を追加した。全体のDB整合性検査は維持する。

[回帰定義](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/tests.rs)に `owner_index_reconciles_cross_market_cash_and_exact_lots_before_reporting` と `owner_index_follows_selected_originals_and_rejects_in_place_owner_change` を追加した。`native_last_round_partial_fifo_restart_and_boundary_reorg` は部分約定の照会結果を復号・配布行・再編再適用後に比較する。静的確認のみ。全46項目のうち特にD04・D11で複数市場、同一所有者、同時負荷と再編後の照合を実施する。

## 統合83　署名検証成功の再利用と論理容量

基点 `41125a0d82`。現行設定の受付版と発効条件を維持した。

- [取引種別](../../consensus/core/src/palw_state_v2/moe3_order.rs)は暫定窓と同じ4タグを識別する。AMM・旧請求・POSITION・上場と連続板で、[支払人](../../consensus/core/src/mldsa87_primitives.rs)と[スクリプト](../../crypto/txscript/src/lib.rs)が同じ署名検証成功を参照する。タグは認可を与えない。実際の網、入出力・ALL、移行・掲示条件、nonce、許可・期限の検査はキャッシュから独立し、スクリプトは照会前にsigopを課す。
- [EVM V1](../../crypto/pq-auth/src/evm.rs)は規則版・網・chain・鍵世代と両署名必須の有無を区別し、署名対象に元口座のoperation_messageを使う。両署名必須の場合は両方の成功を一括で記録する。[Falcon V2](../../crypto/pq-auth/src/evm/falcon512.rs)は独立した版とsuiteを維持する。[入口と実行](../../misaka/evm/core/src/tx.rs)の制約、送信者・登録世代・鍵・署名対象の照合、実行対象のnonceとgasを再利用しない。
- [キャッシュ](../../crypto/pq-auth/src/market_cache.rs)は完全な鍵、署名、ドメインと署名対象の照合を毎回実施する。通常224枠と両署名4枠に分け、鍵と署名の合計保管量が従来の上限内であることを定数式で確認する。枠競合・上限外・再起動時には通常検証する。権限や支出済み状態は保存しない。
- [受付上限](../../consensus/core/src/palw_state_v2/moe3_order/batch/resources.rs)と[容量診断](../../consensus/core/examples/market-capacity.rs)で、2組のカウンタを含む作業領域と署名検証を含む総演算量の算出を共通化した。[起動条件](../../consensus/core/src/palw_state_v2/moe3_order/activation.rs)は全注文の両検証を温冷共通で計上する。履歴予約の有無を区別する。全市場合計の最悪ケースで実際の差分と作業領域が上限に収まること、冷温時の実測は引き続き確認する。
- 回帰を新設した。 `script_and_native_payer_use_all_metered_market_namespaces`、`account_success_is_bound_to_both_policy_and_full_chain_scope`、`oversized_local_cache_entry_still_executes_the_verifier_each_time`、`invalid_resource_totals_cannot_wrap_to_a_smaller_envelope`。既存の `binds_call_fields_branch_policy_and_expiry` と `all_markets_reserve_before_admission` で権限・署名変更と予算境界を拡張。静的確認のみ。

## 統合84　全市場の同時締切と作業領域

基点 `22484895e3`。RFC-0016 §11.5・§11.6第7項、ADR-0016の標準機材条件に従い、既存の論理単位を維持する。未発効の上場設定や公開値は変更しない。

- [同時上限](../../consensus/core/src/palw_state_v2/moe3_order/batch/resources/peak.rs)は全市場の既存注文を計N件、対象の新規操作も計N件とする。[上場時計](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs)の稼働中と新設の合計上限256に40回を掛け、全市場が空でも10,240回分を計上する。清算は注文がある市場だけで起き、占有価格数の2倍と空でない市場数の和は3N以下。連続板では約定ごとに既存注文か新規注文が終わり、最大2N件を計上する。
- [受付と起動](../../consensus/core/src/palw_state_v2/moe3_order/batch/resources.rs)の論理予算と[事前診断](../../consensus/core/examples/market-capacity.rs)に同じ上限を使う。診断の `simultaneousPeak` は内訳であり `atCapacity` に再加算しない。64枠の既存v6・rolling・移行なしの定義では署名128回を含む36,552演算、固定カウンタ込み2,428,928 bytes。履歴移行の追加予約は別途維持する。
- [索引復元](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/independent.rs)は最初の連続約定前に完了し、補助スレッドを必ず合流させる。連続約定用に確保する8 KiB × Nの論理作業領域をこの期間だけ512 KiBの補助スタックと共用する。上限不足、並列枠使用中、起動失敗時は逐次復元する。復元・昇格時も同じ判定を使い、並列可否を合意判定に使わない。
- 新規回帰 `empty_clocks_and_full_disjoint_books_share_one_peak` と `single_and_split_books_preserve_signed_legacy_and_listing_units` は空・集中・分散、上限超過、旧契約・上場契約の全64枠までを対象とする。`fifo_and_rejection_match_serial_across_uneven_shards` と `idle_and_peak_include_listing_and_optional_rolling_costs` に並列可否と診断値を追加した。静的確認のみ。全46項目の次会期で特にD04・D11の同時締切、実メモリ、差分、検証量、PALW併走時の遅延と逐次・並列のroot一致を確認する。

## 統合86　市場会計と独立乱数の分担

[会計7件](t13-market-review-86.md)を照合し、開設順位と退役履歴を `0ef984a91c` で補強。21行中16件を静的確認、4件が接続待ち、1件が実装残。[④の次の担当](t13-codex4-listing-goal.md)は§11.7と所有者別予約・一括保存・連鎖撤回の市場側。§11.6.8の実測は別工程。v7の新しい市場を旧版の固定締切で起動しない。

<a id="market-89"></a>
## 統合89　専用準備と受付終了

[④の経路と回帰索引](t13-listing-handoff.md)の5a0b9d7637、③の77cbd05ea5とStudio 552a7fd、①の09c236eee2とd9d7b96ef1。各レーン5組から異なる9枠を割り当てる。受付終了と価格帯を選択状態に保存し、listing_status と注文前の市場別再読につなぐ。SCHEDULE計画・役務登録・準備分の同時保持を容量に加えたため、未発効v7の板IDと依存する候補は再計算が必要。

[復元](../../consensus/src/pipeline/virtual_processor/processor/round_restore.rs)は市場専用の準備も対象とし、選択親・原本・Blue・DAAを照合する。準備用の時計と進み幅に上限がある公開時の市場時計を区別する。listing_cuts_keep_their_own_clock_and_selected_carrier と listing_publication_cannot_exceed_its_same_block_schedule を定義。GC2の親追加は市場準備中も見送る。残る4行のDB・利用側・同時負荷の確認は維持する。
