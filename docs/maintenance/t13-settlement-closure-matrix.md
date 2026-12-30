# T13 受賞・決済の通常経路

[実装判定基準](t13-rfc-closure.md)に従う。[RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)・[ADR-0015](../adr/0015-dag-awards-and-settlement.md)の①担当分。基点は `8b22eee254`（基）、追加差分は統合79（追）。新規Genesisと同一網の再開が対象。3網とも受付時の有効な契約を使用する。T12からの資産・DB移行は対象外。公開発効・QF1 REVIEW_HOLD・署名上限は変更しない。

統合80までの棚卸しは28項目で、実装確認11件、接続待ち16件、実装残1件。RFC全体の分母は未確定。通常接続を追えていない箇所を実装確認に含めない。

- [常駐支払](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)から[受賞](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award.rs)と[監視](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award/watch.rs)を呼ぶ。監視は診断専用。再起動時には署名済み原本を再検査し、再編では選択履歴から読み直す。
- [状態遷移](../../consensus/core/src/palw_state_v2.rs)と[受賞会計](../../consensus/core/src/palw_state_v2/moe3_award.rs)を参照。表の「未照合」は静的根拠の不足。既存関数の欠如までは断定しない。連携先の確認は[採掘循環](t13-mining-cycle-handoff.md)・[認証](t13-credit-finality-handoff.md)を参照。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0015/1/DAG権限 | 採択・T13新規 | 正規仕事と親状態、BFTは採否等のみ | PALW枝選択→secure_head | 同じ履歴で再構成 | 独立票による拒否を許さない | 全旧anchor入口の拒否は未照合 | 基・接続待ち。④の新規網設定と旧readerを突合 |
| 0015/2/当選権利 | 最小検証・発効後 | 元Claim・Ticket・期限・権利 | next_award→preview→moe3_award::apply | 元予約とWorkの再照合 | 期限・席・宛先不一致を拒否 | award_cannot_outlive_either_original_deadline_or_borrow_a_sibling_window で期限超過拒否 | a51a69cdbf・実装確認。受付時のTicket・凍結target、元期限と選択親を再照合 |
| 0015/3/受理伝播 | 採択・通常受理 | 署名原本と親 | producer→submit_block_call・P2P→選択 | 受理済み再送と再選択を区別 | submit応答で支払扱いしない | concurrent_ordinary_deliveries_commit_one_body_and_retry_remains_idempotent で同時再送、別原本の拒否も別途定義 | 83・実装確認。RPCとP2Pの通常受理、3peer実測は未実施 |
| 0015/4/一回性 | 採択・並行枝 | Work・予約・消費キー | apply→moe3_award_owns_consumption | 旧枝を戻し新枝で再計算 | 別予約の消費は監視で拒否 | mdc24_gc2_issuance_restores_only_its_full_width_attempt_across_reorg で元Attemptを復元 | a51a69cdbf・実装確認。別Attemptによる同Work再使用と非選択原資の解放を拒否 |
| 0015/5/包含境界 | 繰延契約 | 受賞位置・後続Work・深度 | advance_deferred_maturity_with_gc2→settlement_candidate_with_evidence | 親の認証済み位置を再読 | 未到達は拘束継続 | candidate_only_frontier_progress_cannot_release_source で候補だけの前進拒否 | 基・実装確認 |
| 0015/6/取消 | 元契約継続 | conviction・未払分・責任 | worker_forfeiture→原資消費 | 失権分のみ復元 | LP・役務分の過剰焼却を拒否 | worker_forfeiture_uses_one_exact_utxo_effect_and_reorg で原資復元 | 基・接続待ち。市場を含む改変deltaの両方向拒否 |
| 0015/7・9/外部残高 | 採択・native/EVM | selected-parent・同一source | EVM再生→native決済 | 正規順の巻戻し | pendingを確定扱いしない | mergeset遅延と残高の組合せ未照合 | 基・接続待ち。②③と統合 |
| 0015/9.1・9.2/Falcon | 採択・新契約 | 世代・nonce・署名 | 通常EVM入場→選択 | 同一網の後継鍵で復元 | 旧方式の新規受付拒否 | 復旧後の支払い未照合 | 基・接続待ち。②の認可・履歴 |
| 0015/10/係争 | 最小検証 | Court終端・原契約 | next_request→moe3_funding_status | 係争中は次周に再確認 | heldと失効・発行を区別 | gc2_maturity_keeps_source_locked_without_complete_selected_confirmation で拘束 | 基・接続待ち。②の異議・④の後発反証 |
| 0015/11.1/受賞境界 | 事後Court付き有償G14 | 当時のFinal・期限 | 受賞受付→繰延拘束 | 新版への読替禁止 | 受賞と解放を分離 | gc2_maturity_does_not_promote_legacy_v5_at_current_gc2_profile で旧版維持 | 基・接続待ち。新規と元契約の入口網羅。[S06 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c |
| 0015/11.2.1/有界探索 | 明示的なG05の適用範囲 | 元深度・読取量・候補枠 | advance_deferred_maturity_with_gc2 → MaturitySearch、照会はobserve_g14 | 選択枝と元契約に結合した進捗を再検査 | 未完時は原資維持、観測不足を区別 | restore_binds_progress_to_the_exact_ordinal_and_preserves_held_rows で継続位置を照合 | 83・実装確認。公開発効は含めない |
| 0015/11.2.2/原資 | 繰延GC2 | 実UTXO・保持額・証跡 | advance_deferred_maturity_with_gc2→DeferredSourceDebit::stage | UTXO差分と親状態を復元 | 原資不一致なら解放しない | gc2_selected_descendants_release_the_actual_coinbase_and_undo_at_the_original_parent で解放と復元 | 基・実装確認 |
| 0015/11.3/発効 | 採択・発効前 | 網・候補DAA・profile | next_award→public_source_active | 親別に再判定 | 未設定時の新規要求なし | public_source_requires_the_candidate_admission_profile で不一致拒否 | 基・接続待ち。④の発効表と照合。[S07 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c |
| 0015/GC2/順序 | v3隔離・公開契約区別 | SecurityParent・全group・codec | Header→実fold | 入力全体の復元必須 | 欠落時は選択しない | gc2_v3_header_requires_the_real_parent_order_and_state_fold で順序改変拒否 | 基・接続待ち。公開全consumerと取得上限 |
| 0015/GC2/観測集合 | GC2 | 一意な認証・v(w)・観測範囲 | observe→checked_index→secure_head | 全集合の再構築 | 矛盾時は勝者なし | gc2_conflicting_verified_identities_never_expose_a_prefix_winner で部分集合拒否 | 基・接続待ち。②のIBDと全consumer |
| 0015/複数Final/仕事量 | GC2 | ExecutionAnchor・後続正Work | credit/history→confirmation_frontier | 選択枝と全観測を分離 | 同Anchorで深度を増やさない | parallel_winners_credit_only_their_execution_anchors_and_never_multiply_depth で重複なし | 基・接続待ち。別枝の再搬送と復元 |
| 0015/最小検証/原本 | 最小検証GC2 | 未消費・期限内のOriginalとEXEC | qf1_source_inventory_page→pruning・material_status_page | Court解放後も2位置を保持 | 欠落を未発生としない | released_award_refills_only_its_two_locators_and_never_repairs_an_active_court で対象限定 | 基・実装確認 |
| 0015/最小検証/専用source | 最小検証GC2 | 選択子・金額・宛先・有限許可 | needs_source→queue::publish→selected_source | 親別grantの再利用、再発行なし | 誤宛先・許可枯渇を拒否 | lost_producer_queue_never_refreshes_payer_allowance で予算維持 | 基・実装確認 |
| 0015/障害時/再読 | 最小検証GC2 | 当選直後の親・epoch・世代 | funded→immediate_source→funded_resident_group | 不読時は確認済みにせず再試行、再起動で再読 | 本体・枝不一致は保留、他の役務へ | immediate_source_retries_a_missing_body_and_reopens_a_restored_parent で同親再読とA→B→A | 追・実装確認 |
| 0015/低活動/継続位置 | 常駐の最小検証 | 署名原本・1回最大64行 | next_plan→watch_reward→inspect_reward_at | resident-reward-watch-v1.cursorに設定ID・位置・直前groupを原子的保存。確認失敗も一巡後に再読 | reward claimログ、保存失敗はメモリで継続 | reward_rotation_survives_restart_empty_pages_append_and_wrap で0〜129行の境界と追記 | 追・実装確認 |
| 0015/低活動/破損 | 同上 | 原本と走査位置を分離 | Worker::open→Watch::resume | 不一致は先頭から。署名原本を変更しない | 非通常ファイルを置換しない | reward_offset_requires_matching_owner_index_and_inventory と reward_scan_survives_unwritable_offset_and_never_follows_a_link で不正位置拒否と継続 | 追・実装確認 |
| 0015/低活動/確認探索 | 最小検証の新規原資 | 同一Final・親・取込世代・公開世代 | palw_minimal_reward_source_watch_v1 → minimal_reward_source_proof_inner_v1 | 再起動時は原本から再探索、競合時は古い探索位置を破棄 | 規則待ち、探索中、資料・容量待ち、後続不足を区別 | a_late_source_probe_never_replaces_a_newer_page_or_an_evicted_scope で後発の位置を保全 | 0d85abaf0e・実装確認 |
| 0015/低活動/見積り | 同契約の選択済み原本 | 仕事・試行・別anchor・原期限・枝 | minimal_follow_on_watch → Projection::finish → watch_reward | 仮見積りを永続化せず、再編後は再読 | retainedGap と projectedGap を分離、観測超過時は不足量を出さない | in_flight_jobs_change_only_the_purchase_projection_and_must_be_reobserved で進行中分は確定量に含めない | 0d85abaf0e・実装確認 |
| 0015/低活動/優先処理 | 有限の許可済み最小検証Job | 原許可の期限・件数・別々の料金上限・残量 | take_follow_on_turn → follow_on_policy → funded_fast_job | 元の署名原本、予約、支出と同一の通常処理 | 1回の巡回でJobを重複処理しない | idle_group_can_advance_but_never_repeat_or_starve_a_funded_job_turn と follow_on_capacity_never_borrows_an_earlier_payment_or_another_fee_limit で一回性と上限を照合 | 775ee2566a・実装確認 |
| 0015/低活動/後続Job | 採択・未発効 | 独立原資・役務・上限・原期限 | funded_fast_job → follow_on、watch → matches_unissued | 共有仮予約・確定済み入力と選択親を再照合 | 未認証量・見込額を支出に使わない | marginal_authority_deducts_the_quote_and_never_borrows_a_reward で現Jobを先に控除 | 17d89f2fb6・実装残。複数周期の搬送費、役務と資料計画を照合。窓外の役務・実保管と終端原資は未確認。[S11 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c 6a1e02d39e 805f0f5d41 Studio 1013f81。[S11 の211追補](t13-implementation-finish92-handoff.md#handoff211) 59458b77f1 bcebd8b2e6 |
| 0015/低活動/再投資 | 最小検証の適格BFT収入 | 支払権限・実UTXO・一回キー | observe_income→observe_reinvestment→observe_spends→observe_job_payment | 支出撤回と履歴未取得を再判定 | accepted・unconfirmed・unavailableを区別 | returned_input_revokes_the_job_while_missing_history_remains_unknown で再編と不足を区別 | 基・実装確認 |
| 0015/EXEC/暫定履歴 | 採択・発効後 | ExecutionAnchor・正規仕事 | 認証済み索引→confirmation_frontier | 失効枠は再利用禁止、suffix再生 | EXEC数・DAA単独の成熟拒否 | confirmation_counts_distinct_positive_anchors_and_later_work_only で後続限定 | 84・接続待ち。搬送履歴・重複・撤回を照合。市場の連続した保護範囲と個別の支出条件を引き続き照合。[S12 の164追補](t13-implementation-finish92-handoff.md#handoff164) 9bee240699（入口照合） 12164a8f08。[S12 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c |
| 0015/EXEC/外部履行 | TX-07は隔離P2限定 | 固有要求ID・原資・保護prefix | 要求拘束→履行前再検査 | 深いreorgでは既払い記録を維持して停止 | 未決・不明時は払出不可 | 外部受領証と再送の全経路未照合 | 基・接続待ち。隔離条件を公開へ転用しない。[S13 の164追補](t13-implementation-finish92-handoff.md#handoff164) 12164a8f08 |

§8は別途実証する。次の[隔離会期](../devnet/verification-46.md)は全46行を維持し、特にC01〜C07・B08・D11で実LLMの同一Claim・3peer以上の選択一致・拘束・実UTXO・再投資・後続Jobを個別に記録する。署名と支払の中断、同期直後の本体不足、同高別枝、再起動、Pruned復元も含める。今回は型検査・試験・実証・独立監査・公開判定を実施していない。

## 統合80　最小検証Jobの有界な見積もり

[通常の確定履歴](../../consensus/src/pipeline/virtual_processor/processor/gc2_maturity_rewind_v1.rs)で実際のFinalと後続証跡を再照合する。[見積もり](../../consensus/core/src/palw_state_v2/moe3_award/gc2_confirmation/follow_on_monitor.rs)は進行中の選択済みレビューだけを追加する。途中ページ、原本不明、履歴の読取り上限超過では優先順位を変えない。上限は1回につき当該履歴のmax_parent_readsと64の小さい方。上限内の見積もりでも原本前のJob、将来の受賞、端末の保存位置を認証に数えない。

[監視](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award/watch.rs)が不足を確認した場合、[通常の支払巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)のGroupで送信がなければ最小検証Jobの確認を前倒しできる。支出権、採掘義務、報酬資格は増えない。必要量を満たす見積もりのときは優先処理を行わず、独立した通常の実需Jobは引き続き進める。新たな発行債務が生じる計画の終端可能性は保証しない。

## 統合81　署名前の原資と認証見込み

- [Job見積り](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/follow_on.rs)は現Jobの検査を維持し、現在分を控除した上限と、後続の手数料入力候補を最大16回の照会で調べる。同じ周期は最大1件。[予約台帳](../../wallet/input-reservations/src/jobs.rs)上の仮予約も除外する。走査打切りは `partialScan` で示す。読出し失敗を枯渇と扱わない。
- [報酬監視](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award/watch.rs)は同じ未発行Claim、選択親と期限を照合して優先度を判断する。認証済みの量と処理中の見込みを分ける。将来の役務・保管・担保や末尾の追加債務まで満たせることは未確定で、`terminalFundingProven=false` を維持する。
- 回帰定義に `retained_cycle_and_alternate_fee_slots_never_buy_two_anchors`、`finite_horizon_distinguishes_end_from_partial_and_read_failure`、`funding_preview_counts_tentative_and_committed_claims_without_owner_exemption`、`projected_work_only_suppresses_demand_for_a_matching_unissued_claim` を追加。実行は別担当。

## 統合82　同じ周期にある手数料・役務・保管余力

`c8c4ee57ac` で[署名前の一括確認](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_resources.rs)から[準備済み後続周期の照会](../../consensus/core/src/palw_state_v2/fast_jobs/resources/prepared.rs)を呼ぶ。選択親・公開世代・元の役務契約を固定し、先行予約と現Jobの後に残るCourt役務、共用資料、役務別の保管量、審査枠を現見積で照合する。選択済み・予約済みの周期を除き、元のReadyと期限に合う周期だけを[未拘束の手数料入力対](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/follow_on.rs)に対応付ける。

`sameLeaseRoomAtQuote` は現在の契約の余力、`preparedWithFees` は手数料と周期が一致した件数、`newDepthBeyondPrepared` はその件数で賄えない深度。手数料の走査打切りや将来枠の読出し失敗では後二者を未確定にする。現在の見積額での診断に限る。後継契約、独立した将来の担保・運転資金、認証Work、末尾の支払完了は保証しない。新しい支出権限や予約は作らない。

回帰定義は `prepared_room_counts_all_workers_but_only_this_lease_stock`、`incomplete_future_read_does_not_return_a_partial_service_estimate`、`prepared_room_is_joined_to_unclaimed_fee_pairs_by_exact_sequence`。実行は別担当。

## 統合83の追加照合

実装 b8a7333b76。28行中13行を静的確認、接続待ち14行、実装残1行。[受理と再送](t13-settlement-dag-83.md)では本体を保持している間も内容を再照合する。

[成熟処理](../../consensus/core/src/palw_state_v2/moe3_award/maturity.rs)は親状態で次のClaimを選び、探索進捗を保存する。[G14照会](../../consensus/core/src/palw_state_v2/moe3_award/maturity_progress/observation.rs)では保持候補を含めて2d+1件を上限とし、履歴不足や探索途中で確認数を確定しない。g14ConfirmationSearch とGC2の confirmationSearch を区別する。照会は選択状態を書き換えない。

[復元](../../consensus/core/src/palw_state_v2/moe3_award/maturity_codec.rs)でG14の元契約・履歴位置・保持行を、[GC2](../../consensus/core/src/palw_state_v2/moe3_award/gc2_discovery.rs)で保存位置とWORKを照合する。Court保留後は再訪時に適格性を再判定する。境界前の契約を維持し、原資と発効条件は変更しない。

## 統合84　後続JobとEXEC

[後続周期の試算](../../consensus/core/src/palw_state_v2/fast_jobs/resources/prepared.rs)と[現在の引当](../../consensus/core/src/palw_state_v2/fast_jobs/resources.rs)は同じ配賦・担保負債・日次と短期の保留・初回専用枠を使う。選択親から先行提案と現Jobを一度ずつ控除した作業用台帳に、同じ見積額で準備済みの周期を追加する。予算不足は追加可能件数を減らす。元の請求行または保留行とのキー衝突・読取異常は試算を未確定にする。元帳への試算行の保存や見込収入の加算は行わない。

[通常の署名前照会](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/follow_on.rs)で、打切り前に全対象周期を読み終えた場合だけその範囲の見積りを使用する。[次の搬送費](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight/next_carrier.rs)は直後の周期に限り、明示された原資を最大16件確認する。選択済みと仮想UTXOの一致、満期、鍵用入力、担保、共有予約、[2件合算の権限](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/key_budget.rs)を照合する。既存の独立したJobの受付は将来の見積りに依存しない。

- preparedWithFees は同一役務の見積りと手数料入力対が合う周期数。explicitCarrierSequenceAtQuote は別途、現Jobと異なる搬送費入力を照合できた周期を示す。値なしの場合は根拠不足。全額不足を示さない。将来の収録、原資予約、認証、支払を保証せず、terminalFundingProven=false を維持する。
- 回帰定義は later_jobs_cannot_reuse_the_first_exec_allocation、later_jobs_charge_each_prior_offer_and_the_current_offer_once、hidden_shadow_conflict_invalidates_only_the_future_estimate、partial_fee_scan_only_invalidates_the_unread_horizon、direct_carrier_needs_the_same_ready_sequence_and_unclaimed_input、projected_next_carrier_uses_a_separate_source_and_remaining_joint_authority。
- [EXEC搬送の再照合](t13-settlement-dag-84.md)に別署名、複数の搬送元、依存注文の扱いを記録した。決済済み残高と外部履行は別に判定する。

<a id="settlement-87"></a>
## 統合87　受賞原資と後続Job

28件中15件を実装確認、接続待ち12件、実装残1件。静的確認の対象は元IDごとの通常経路。全分岐の実動合格は未判定。

- `0015/2`　[受賞要求](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award.rs)から[入場時の原本](../../consensus/core/src/palw_tb1/qf1_original_carrier.rs)を照合。最小検証の資格を持つ登録は署名時のtargetでTicketを照合し、旧契約を現行targetで再抽選しない。[ブロック受付](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs)は宣言額・未発行額・原資出力・親の予約・Workと確認条件を検査し、[受賞会計](../../consensus/core/src/palw_state_v2/moe3_award.rs)で発行時の参照を保持する。
- `0015/4`　[原資要求前](../../consensus/core/src/palw_model_market_v1/moe2/award_reference.rs)にGC2の完全なAttemptとWorkの両方を検査。MOE2・MOE3のどちらが先に消費した場合も同Workの再使用を拒否する。[復元時](../../consensus/core/src/palw_state_v2/gc2_original_receipt/consumed_owner.rs)は発行行があれば元Attemptと記録対象版のclose・slotを再照合。[Coinbaseの生成と照合](../../consensus/src/processes/coinbase.rs)は支払対象のMinimal宣言で非選択BlueとREDの全額留保を確認。選択親の留保は元の宣言額以内に限る。ローカルの留保投影不整合は処理を止めて再取得する。手数料と旧契約の配分は維持。
- 回帰追加は `only_the_selected_minimal_source_can_release_subsidy_after_a_parent_change`、`gc2_consumption_rechecks_the_issued_close_and_slot_independently_of_market_rows`。宣言と留保、選択親変更、旧枝から復元した原本を照合する。

### 後続Jobの範囲

[通常の未署名候補選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)は競合する手数料対を価格照会前に除外する。同一周期内の再試行では、別workerの予約済み候補を最大16枠先読みして飛ばす。署名済み原本の再送、現用の一括予約、署名前の再照合は維持する。

[見積もり](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/follow_on.rs)は、最大16枠の手数料検査と、[明示原資の先頭16点](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight/next_carrier.rs)の検査を区別する。既存拘束と今回分を含めて候補順に入力額、料金、件数、署名量を累積する。最大組合せの探索は行わない。現在の仮予約を含む共有台帳で最大48入力をまとめて再照合し、先の候補が競合したら後続の搬送見積もりを切り離す。

| 観測項目 | 範囲 |
|---|---|
| explicitCarrierSequencesAtQuote | 現時点の原資と手数料を照合した候補列。未準備の将来周期を含み得る |
| preparedWithExplicitCarriers | 同じ役務のReady、担保、保管・検証余力、発注権限を照合できた周期 |
| preparedWithDeliveryPlan | さらに[資料計画](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/delivery.rs)の同一テンプレート・番号、各交代分の範囲、元の期限、競合する転送量を照合した周期。計画未設定は不明 |
| newDepthBeyondDeliveryPlan | 上記の計画でも賄えない確認深度。認証済みWork量は別に判定 |

新規回帰は `fresh_job_retry_skips_shared_holds_without_changing_sequence_or_reusing_a_trial`、`projected_job_prefix_charges_every_cost_and_rejects_held_or_replayed_inputs`、`projected_carriers_require_bounded_ordered_unique_trials_before_probing`、`projected_carriers_stop_at_first_gap_and_discard_a_failed_read`、`carrier_prefix_cannot_reassign_removed_fees_or_count_aliased_sources`、`fee_and_carrier_inventory_is_one_bounded_read`、`later_delivery_cannot_reuse_an_earlier_ordinal_or_miss_its_own_cut`。

今回の署名に先立つ見積もりで、将来のUTXO・役務・資料保管・収録枠を確保しない。各発注で元の権限と実際の選択状態を再読する。後続の仕事が新しい発行債務を生む場合に、最後の決済を保証できない。terminalFundingProven=false を維持する。

<a id="settlement-89"></a>
## 統合89　後続Jobの資源見通し

8cefc42e75。[後続の試算](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/follow_on.rs)で現在、準備中、Readyを分ける。最大16の後続原資と2周期先までに開始済みの準備を扱い、同一順位で交差する保管・役務、全dealerの共通Ready、共有転送窓と残額、選択世代を再照合する。未確認、期限切れ、打切りを独立表示する。報酬監視では追加や再起動をまたぐ巡回位置を保持する。将来の新規債務まで賄えるとは判定せず terminalFundingProven は偽のまま。0015/低活動/後続Job は実装残。
