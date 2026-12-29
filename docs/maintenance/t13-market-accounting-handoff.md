# T13 市場会計と発行履歴の実装台帳　Codex④

2026-12-28。[担当仕様](t13-codex4-market-accounting-goal.md)の[市場台帳](t13-market-closure-matrix.md)7行を扱う。①の集計表と旧417件の件数は変更しない。基準は [原則](../PRINCIPLES.md)、[RFC-0016](../rfc/0016-position-market-and-rewards.md)、[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md)と下表の受付版。

| 項目 | 記録 |
|---|---|
| 分岐 | `codex/t13-integrated` の `22484895e3be8494b04fa37b7f6a6a80ace1db8e` |
| 実装 | `codex/t13-market-accounting` の `a1ad93ea95bfd006796f4624a7c2f4ab1023c8ce`。Rust 40ファイル、追加1,806行、削除63行。新規回帰定義20件 |
| 静的確認 | 統合版 `27100e304e2703b8d32642c1247434f7835aa872` との仮マージは競合なし。生成ツリー `2278959a7d4d2233b383a8370f69e845b4b352b4`。40ファイルと仮マージで異なる4版を rustfmt の標準出力モードで構文確認。差分の空白検査、呼出元と新規テスト名の照合済み |
| 統合側の進行 | ①の `115a41e2b7dffd40a42898da5fd63e76fba9a5d6` が上記実装を取込済み。`da1662db138ac47acb5d094f649db6f7e16e0a5b` の担当40ファイルが検査済みの仮マージ版と一致。④は統合ブランチを変更していない |
| 対象 | T13新規Genesisと同一の明示契約。T12 DB・資産移行は対象外。過去の受理済み契約の精算規則を維持。公開値、署名条件、REVIEW_HOLDに変更なし |
| 判定 | 7行の担当コードと回帰の作成を終了。④による実マージ、型検査、ビルド、回帰実行、実DB、ノード、署名、資金操作、公開操作、pushは未実施。公開可否と実動合否は未判定 |

## 7行の経路と復元条件

[選択差分](../../consensus/core/src/palw_state_v2.rs)の配下を基準に関数名を示す。表の「追加」は同じIDの補強を指す。

| 元ID | 受付・選択遷移と追加内容 | 保存・復元・外部観測 | 対応する回帰 |
|---|---|---|---|
| 0016/1–3/開設 | `install_genesis_market` と `apply_registration`。Genesis原本又はBFT YES、model、artifactを結合。新規開設前は壊れた既存行も占有とする。再承認は旧順位と市場を維持 | `check_genesis_work_history → check_genesis_market_history → check_autonomous_market_origins`。n、v、z、ACTIVE、移行保留、開設ブロックと同一ブロックの共通順位、上場時計を照合。退役は元の決議へ戻り、残存板を再作成しない。市場と `auction_status` を比較 | 新規の genesis、additional、retired、auction の各回帰 |
| 0016/4/配分 | `allocate_coinbase → service_payments` と `Award::from_work → apply → check_conservation` の原資計算を `source_legs` に統一。名目CからP=F=⌊C/20⌋、A=J=⌊C/5⌋、D=C−P−F−A−J、B=D+J。複数モデルへJとD−2Jを別々に按分し各Dを復元 | `ServiceDebit::from_native_award` が実発行、元の席順・受給資格・BFT計画、最小版の償還額を照合。原資・Work・Attempt・予約と役務差分を復元し、`moe3_funding_status`、`deferredAward`、最小版の未使用額を比較 | every_source、public_replay、既存の席順・旧債権回帰 |
| 0016/6/手数料 | `moe3_creator → moe3_trade_terms` と `batch → venue → continuous`。通常売買の5% Burnと旧登録者分を元の板の開始時に固定。直接移転と内部購入は売買手数料の対象外 | CLOCKとBURN_ONLYの生成順、OPENの区分、HISTORY・TRADEの売手別累計を確認。空の板も `check_market_fee_history` で照合。部分約定ごとの端数をundo前とredo後に再検算し、`checked_auction_order` と売手支払を比較 | 新規の empty_book、pending_creator、book_fee、direct_position、seller_fee、valid_final |
| 0016/7/永久LP | `apply / retry_market / market_expiry::advance / maturity → install_market` で元の約定、LPと受益者を一括記帳。`apply_retirement` で現存realと対象lotのみ実消却。退役後の固定板・上場板の清算で新規交換と手数料を拒否し、未約定の拘束を解放 | `permanent::snapshot / check_replay`、`check_permanent_lp_history`、`check_retired_pool_history` が源泉、前後残高、正逆索引、決議別の実消却と未発行取消を照合。`Moe3Award.permanentLp`、退役、保有、返金を比較 | permanent_lp、既存の一括journal・固定板・連続板・退役回帰を拡張 |
| 0016/9.1–10/期限と残額 | 標準・GC2・最小版の元quoteを固定。`check_moe3_funding_headers`、`check_moe3_maturity_headers`、`check_pending_clock` で初回と再価格付けを区別。`moe3_due_service_debit / moe3_due_reserve_debits / moe3_due_market_burn` で精算済み・繰延拘束・異なる所有者を排除 | `selected_funding → moe3_debits` と `payout_restore / check_moe3_maturity_utxos` でoutpoint、元DAA、script、未払、残余と実消却を比較。元の最終日は含む。期限後は市場購入を行わず、成熟前に繰延原資を使わない | minimal_issuance、expiry_reopens、既存のGC2解放と旧契約回帰 |
| 0016/12/発行履歴 | `mdc::enqueue → mature → issue → mdc24_new_issuance`。保護と成熟を満たす対象CLOSEのBurnのみ。120秒のRateClock、4/5の繰越、翌期から720回、周期上限・失効、予約と発行それぞれの連続7合意日と生涯枠を維持 | `rolling::credits::check_edge` がPENDING除去、CONFIRMED、最初のHEAD、SPLIT・OWNER、同時刻TIMEと期限外prefixの各更新を照合。取込時は `restore / audit_splits / credits::audit` と旧債務を含め再計算。`auction_status` の `mdcTrial` と実発行差分を比較 | mdc_replay_pairs、mdc_edgeの2件と既存の上限・失効回帰 |
| 0016/12/発効 | `preflight_market_tx_terms → matches_mdc_stage → history::begin`。親DAA＜H≦正規子DAAの一回だけ網、承認履歴、親、root、原時計、窓と債務を照合。`seller::selected` からP2とCourtの契約を開く | `edge::check_parent / check_child` と `validate_state` で初回アンカー・時計の前進上限を検査。`finder40_fence / validate_recoveries` で受理時版を維持。旧49/51、新40/60はoffence単位の累積実回収差額。BMR1一括廃止や市場Burnを混入しない | mdc_replay_requires、mdc_history_rejects、既存の境界・分割回収回帰 |

### 追加の保存契約と保護対象

- [LP記録](../../consensus/core/src/palw_state_v2/moe3_award/position_fill/permanent.rs)は、既存の有償Genesisの識別条件 `is_paid_devnet() || mainnet_paid_tb1_profile().is_some()` を [通常の受付](../../consensus/src/pipeline/virtual_processor/processor/palw_accept.rs)で解決する。新規Genesisでこの条件を満たす網の有効な約定は `MOE3I || source` に約定直前のMarketAmountsと64バイトの結合値を保存する。選択rootが変わるため、同一会期は全ノードで同じ版を使う。過去DBへ記録を後付けしない。
- 固定されたMOE3のペアと8桁単位、網、元受賞のモデル・原資・受益者・終端ブロック、D/J/B/A/q/L/M、前後の市場を照合。後払いのBFT支払済みフラグだけを正規化する。実準備金はB+A増加、在庫はM減少、保有はM増加、seedは不変。LP持分、引出権、独立残高は作らない。生の行は [wire走査](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs) と通常のnative書込の対象。
- 一時停止ではプールの焼却を起動しない。[退役索引](../../consensus/core/src/palw_state_v2/common_admission/retired_index.rs)は発効中に受理した決議と供給台帳の `retirement_burn`、`cancelled_unissued` を独立に照合する。保有済みPOSITION、他モデル、検証bond、成立済み役務債権は回収対象にしない。仮想準備金と歴史的LP累計を焼却額に足さない。
- [親子の差分](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/edge.rs)はundo前・redo後の子、undo後・redo前の親について同じ判定を行う。同じ時計で複数受賞した場合も全時刻区間と各HEADを照合する。古いTIMEの削除は1回の保存で最大4行、左端を含む期限外の累積額だけを繰り上げる。
- 再起動、Prunedのanchorとsuffix、Archivalの履歴再生では `check_restored_market_v1`、`restore_minimal_gc2_activation_history_v1`、Falconの保存点検査、[状態搬送](../../consensus/core/src/palw_state_carriage_rpc_v1.rs)を通す。原本や選択枝が合わなければ復元を中止し、一致する親の履歴から再取得する。最後の残高だけで中間の受賞・予約・役務未払を推定しない。

## 全20 RFC・ADRとの接点

| 正本 | 対象 | 会計との結合・対象外の理由 |
|---|---|---|
| [RFC-0001](../rfc/0001-principles-and-governance.md)・[ADR-0001](../adr/0001-principles-and-authority.md) | 原則・版管理 | 網とGenesis、受付版で契約を固定する。未承認の公開値は補わない。 |
| [RFC-0002](../rfc/0002-tensor-ir-kernels-and-runtime.md)・[ADR-0002](../adr/0002-deterministic-kernels-and-runtime.md) | カーネル | 実行器は金額を決めない。登録済みartifactと選択済みWorkを消費し、別の計算結果から予算を再生成しない。 |
| [RFC-0003](../rfc/0003-jobs-tokenizers-and-generation.md)・[ADR-0003](../adr/0003-jobs-and-tokenizer-contract.md) | Job | Jobと署名済みquoteの原期限を保存し、再試行で期間を延ばさない。 |
| [RFC-0004](../rfc/0004-fow1-execution-and-ticket.md)・[ADR-0004](../adr/0004-execution-bound-ticket-and-work-identity.md) | FOW1 | 同じWork・Ticket・Attempt・予約の重複受賞と異なる原資への差替えを拒否する。 |
| [RFC-0005](../rfc/0005-qf1-qwen3-execution-profile.md)・[ADR-0005](../adr/0005-qwen3-execution-and-readout.md) | QF1 | 実行profileを変更せず、元受賞と後発Courtの対象を固定する。REVIEW_HOLDを維持。 |
| [RFC-0006](../rfc/0006-tb1-randomness-and-release.md)・[ADR-0006](../adr/0006-threshold-randomness-and-custody.md) | TB1 | 抽選済みの役務と席順を受け取る。新しい注文終了用乱数の供給・枠確保は①。 |
| [RFC-0007](../rfc/0007-bft-model-admission.md)・[ADR-0007](../adr/0007-bft-only-model-admission.md) | MAD2 | Genesis原本とBFTの正規YES、artifact、登録者有無、初回開設位置を照合する。 |
| [RFC-0008](../rfc/0008-g14-panel-and-verification.md)・[ADR-0008](../adr/0008-one-panel-independent-reexecution.md) | G14 | 受付時の適格な再実行席、重複・失権、最小版の実費償還を区別する。 |
| [RFC-0009](../rfc/0009-court-and-claim-final.md)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | Court | 裁定前の拘束を維持。モデル廃止と個別回収を分離し、同じsourceの再控除を拒否する。 |
| [RFC-0010](../rfc/0010-materials-and-funded-delivery.md)・[ADR-0010](../adr/0010-public-materials-and-funded-service.md) | 資料役務 | 専用原資と受給先の成立済み債権を市場原資から分離。資料提供者側の精算は②。 |
| [RFC-0011](../rfc/0011-gate-c-and-consensus-credit.md)・[ADR-0011](../adr/0011-independent-gate-c-certification.md) | 認証 | 元Claimの標準、旧契約、GC2/P2、最小版の認証を再利用。受付後に別版の資格を追加しない。 |
| [RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md)・[ADR-0012](../adr/0012-role-bonds-budgets-and-slashing.md) | 担保 | 検証bond、対象採掘lot、登録bond、未発行取消、実回収と返還を分ける。40%の基数は実回収額に限定。 |
| [RFC-0013](../rfc/0013-model-work-accounting.md)・[ADR-0013](../adr/0013-model-work-accounting.md) | MWA1 | 提案段階。発行・配分・保有権の入力に使わない。 |
| [RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)・[ADR-0014](../adr/0014-exec-capacity-and-consensus-clock.md) | EXEC | slot、予約の所有者と原時計を照合。最後のJobまでの独立した実行枠は①。 |
| [RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)・[ADR-0015](../adr/0015-dag-awards-and-settlement.md) | 受賞・決済 | 正規子、coinbase outpoint、元DAA、成熟、役務控除と市場残額のUTXOを同一履歴で照合する。 |
| [RFC-0016](../rfc/0016-position-market-and-rewards.md)・[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md) | 市場 | 上記7行。内部購入、直接移転、旧板手数料、退役、発行履歴を区別。§11.7の新注文規則は下記の分担。 |
| [RFC-0017](../rfc/0017-model-stop-and-retirement.md)・[ADR-0017](../adr/0017-model-control-and-retirement.md) | モデル制御 | 可逆停止、正規の永久廃止、BFTの期別支払と個別Courtの40/60境界を区別する。 |
| [RFC-0018](../rfc/0018-storage-pruning-and-ibd.md)・[ADR-0018](../adr/0018-bounded-storage-pruning-and-ibd.md) | 保存・IBD | native行、受賞と清算の原本、未払、7合意日窓、履歴root、再編差分を維持。取込の共通処理は②。 |
| [RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md)・[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md) | RPC | 選択状態の受賞観測に非償還LPを追加。欠落時は不整合。クライアント側の表示・再照会は③。 |
| [RFC-0020](../rfc/0020-devnet-release-and-migration.md)・[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md) | 発効 | DAA境界・承認pin・P2・Courtを突合。旧債務は元の窓にのみ算入し、隔離成功を公開有効化に使わない。 |

## 回帰索引

### 新規20件

各定義を実装と仮マージの両方で確認。実行結果は未取得。

| ファイル | 関数 |
|---|---|
| [consensus/core/src/palw_model_market_v1/moe3.rs](../../consensus/core/src/palw_model_market_v1/moe3.rs) | `every_source_residue_balances_before_model_and_service_rounding` |
| [consensus/core/src/palw_state_v2/common_admission/market_origin.rs](../../consensus/core/src/palw_state_v2/common_admission/market_origin.rs) | `genesis_cannot_reinstall_an_existing_or_damaged_market`、`retired_genesis_keeps_its_opening_but_cannot_restore_a_live_pool`、`additional_market_reopens_against_its_original_artifact_and_selected_yes` |
| [consensus/core/src/palw_state_v2/moe3_award/debit_tests.rs](../../consensus/core/src/palw_state_v2/moe3_award/debit_tests.rs) | `minimal_issuance_and_deferred_award_keep_the_original_inclusive_quote_end`、`expiry_reopens_selected_owners_and_cannot_consume_deferred_or_burnt_cash` |
| [consensus/core/src/palw_state_v2/moe3_award/position_fill.rs](../../consensus/core/src/palw_state_v2/moe3_award/position_fill.rs) | `permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` |
| [consensus/core/src/palw_state_v2/moe3_award/restored_funding.rs](../../consensus/core/src/palw_state_v2/moe3_award/restored_funding.rs) | `public_replay_service_rejects_a_balanced_extra_panel_seat_after_restore` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/fee.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/fee.rs) | `an_empty_book_restores_the_fee_at_its_start_not_the_remote_tip`、`pending_creator_bit_cannot_silently_change_at_checkpoint_or_replay`、`book_fee_pin_can_only_be_created_with_its_original_clock`、`direct_position_transfer_and_undo_never_move_trade_fees_or_reserve` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/activation_boundary.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/activation_boundary.rs) | `mdc_replay_requires_the_only_anchor_at_the_first_crossing_and_the_exact_capped_clock`、`mdc_history_rejects_orphan_journals_on_both_sides_and_clock_without_p2` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/mdc/rolling/tests.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/rolling/tests.rs) | `mdc_replay_pairs_confirmed_burn_with_the_exact_pending_removals_and_first_head`、`mdc_edge_replays_each_award_source_and_slice_before_accepting_the_same_total`、`mdc_edge_checks_time_spans_and_exact_retired_prefix_at_the_open_left_boundary` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/venue/settlement.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/settlement.rs) | `auction_and_continuous_clocks_keep_the_original_market_block`、`seller_fee_carry_survives_reopen_and_cannot_be_rebased_before_undo`、`valid_final_fill_does_not_excuse_a_wrong_intermediate_seller_fee` |

### 拡張と既存の回帰

| 区分 | 関数と期待結果 |
|---|---|
| 拡張 | `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal` がLP欠落・順序変更と巻戻しを、`retirement_snapshot_requires_both_indexes_exact_deadline_and_no_live_pool` が決議・別網・期外と供給額を検査 |
| 拡張 | `selected_orders_reserve_cancel_close_and_replay`、`rolling_orders_reserve_cancel_close_and_replay` で退役時に両側の拘束だけを返す。`native_last_round_partial_fifo_restart_and_boundary_reorg` で退役の逆索引を含める |
| 既存 | `service_remainder_follows_committed_seat_order`、`restored_legacy_cash_and_service_rights_follow_the_source_period`、`issued_funding_preserves_fees_and_unpaid_bft_after_market_resolution` が役務端数・元期・未払を保つ |
| 既存 | `gc2_selected_descendants_release_the_actual_coinbase_and_undo_at_the_original_parent` と `mdc24_gc2_issuance_restores_only_its_full_width_attempt_across_reorg` が成熟・原資とAttemptを照合。隔離専用の前提を公開網へ流用しない |
| 既存 | `same_inputs_banded_auctions_and_sequential_clob` が売買収支を比較。`exact_open_left_window_and_distinct_reservation_and_issue_clocks`、`original_obligation_survives_credit_expiry_and_never_issues_twice`、`mdc24_import_rejects_old_tick_overdraft_even_with_balanced_prefixes` が両窓、失効、過去の上限超過を検査 |
| 既存 | `mdc24_ibd_carriage_preserves_credit_and_rejects_unapproved_opening`、`mainnet_mdc_reserves_history_before_approval_but_cannot_activate_without_it`、`finder40_uses_p2_cut_and_the_original_court_policy`、`finder40_split_two_then_three_binds_one_offence_after_replay` が発効前後、旧債務、分割差額と再編を照合 |

## 残件と次の受入

- **担当実装**　今回の静的照合で7 ID内に既知の未修正項目はない。型整合性、実際の合意・資産保全は別判定。
- **他担当との接続**　①のTB1、最後のJob、EXEC、注文処理と資源、②の資料提供者精算・共通DB復元、③の外部表示を統合版で横断する。①は `venue::advance` の清算・返金、②は `check_moe3_maturity_utxos` の原資と債権、③は `Moe3Award` の `permanentLp` と `auction_status` の同一rootを照合する。
- **追加採択の境界**　統合版27100e304eの0016/11.7/受付終了はT13-MARKET-1の注文受付・価格帯の別行。①の契約版・境界別TB1割当・履歴入力を要する。旧板の時計やP2指定だけで新規則を選ばない。注文処理側で内部購入・poolを利用者間の基準出来高から除外し、帯外拒否・不成立返金・境界再編をD01〜D04で比較する。今回の7行に同規則全体の実装を含めない。
- **承認値待ち**　公開MDC-24の `history::APPROVED` は空。網、H、正規親、root、承認済みの発行・予約履歴、Court・P2の一致する指定を要する。隔離値の代用や旧契約の上書きを行わない。配分式と40/60自体は採択済み。
- **実測待ち**　固定候補で型検査・ビルド・回帰、同一会期の全46項目、独立監査と公開判定が残る。会期開始前に [46項目の原本](../devnet/verification-46.md) から別途、対象版・入口・契約・観測方法・証跡先を指定した会期台帳を作る。下表は全行未実施。前会期を合算しない。

| ID | 次会期の観測点 |
|---|---|
| A01・A02・A03・A04・A05 | Genesisのモデル、初代Ready、Ticket、G14と8台の同一Claim・費用・期限。初回Finalを独立判定 |
| A06・A07・A08・A09・A10・A11・A12・A13 | 初回と通常枠、時計飛越と原期限、6交代・第7世代、別候補、公開待機、断線復旧、旧契約の原資を照合 |
| B01・B02・B03・B04・B05 | 全6有償モデル、初回予約と通常配賦、所有者別競合、並列Job、先行債務に依存しない原資 |
| B06・B07・B08・B09・B10・B11 | BFT全席停止、役務失効、再送、再実行失敗、資料・反証・Court、GC2/P2の受給資格と同一源泉の再控除拒否 |
| B12・B13・B14・B15 | 保存点、再編・複数GC周期・Pruned/Archival、直列並列のrootと未払、600秒目標と低活動復帰 |
| C01・C02 | 自然受賞、正規子の受理、元Ticket一回消費、複数slotとDAG合流 |
| C03 | 同じoutpointを要求、拘束、成熟、解放、宛先UTXO、決済frontierまで追う。未成熟・重複拒否 |
| C04 | 名目と実発行、P/Fと失権、B/Aとq/L/M、未払・消却の差額をsompiとatomsで照合 |
| C05・C06・C07 | 決済、再投資、無人後続Jobを別判定。孤立枝の権利を除き、最大責任期間の債務・返金・保管を確認 |
| D01 | BFT YESとGenesisの初期realゼロ・在庫・同一性、15合意分×40回、連続板への移行、再承認後の開設位置 |
| D02 | 受付・取消の前後、割当と乱数欠落、価格帯、単一価格、部分約定の累計端数、FIFO・未約定返金 |
| D03 | 署名付き購入・売却、直接移転、内部購入、入出金、残高予約、退役返金、再編後の二重支払拒否 |
| D04 | 同一機材で高速化8項目とPALW併走、再編・IBD後の4台の取引原本、手数料、支払と資産root |
| D05 | 適格Burn、成熟と保護、4/5端数、120秒、翌期から720回、5倍上限、予約と発行の7合意日左端、失効、生涯枠、旧債務 |
| D06・D07 | 市場の偏りと経済影響の記録、署名方式・所有者と資産操作権限を分離して照合 |
| D08 | 新40/60、旧49/51。複数立証者の実回収、分割・直接・端数、重複拒否、再編復元を同じoffenceで比較 |
| D09・D10 | モデル表示情報と承認、CLI・Studio・Wallet等で選択枝、保有・未払・返金とLP非償還表示を照合 |
| D11 | 共通コードで同じ履歴と契約を使い、拒否理由、期限、資産差分を比較。隔離専用設定、未承認値と実行不能条件を明記 |

## GPT API 利用記録

Agent Graph、GPT-6.3 Astra。4件とも公開可能な合成例、送信前後の入力SHA256照合済み、応答完了。出力の括弧内は内数の推論トークン。回答の自動実行なし。担当者が契約とコードを照合。独立監査の代替にしない。

| 担当・工程 | 入力SHA256 | 入力 / 出力（推論） | 採否 |
|---|---|---|---|
| ④ 主担当 review high | `4d1ce9943a3ec8ea23d40589d05a772d6e5590e774167012ea1cb8dea212647e` | 193 / 5,413（813） | 不変の受賞、原子的なLP記録、欠落検出と供給計数の分離を採用 |
| 開設・手数料 review high | `faf4439c47a5af7887452bf4627af77a4854a6573452b18632e3842d6c43a0c6` | 146 / 3,371（681） | 起源、手数料固定、累計端数を採用。刻みに合わない1 sompi分割は除外 |
| 配分・残余 consensus xhigh | `eea1111af36bc04e5701774226884719e32132c4c26d40c23fcd05e100d09579` | 194 / 13,771（6,640） | 整数境界、原資、消却と未発行、巻戻しを採用。B=D+JとAを区別 |
| MDC-24 review high | `8826134fa3f8bf5c058a1470809511a62c8c3da175f0832b6efd07b471d8f822` | 179 / 1,320（288） | 複数市場の端数と発効履歴を採用。承認表への合成値追加なし |

合計入力712、出力23,875（推論8,422）、計24,587トークン。費用合計0.960696米ドル。
