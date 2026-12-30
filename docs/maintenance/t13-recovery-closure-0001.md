# RFC-0001　T13同一Genesisの認可・権利・復旧

[統合85の仕様決定](t13-spec-decisions-85.md)により該当行を実装残に更新。既存の入口と回帰名は変更前の参照先を含む。

分岐元 `8b22eee2546959ab57eea52c2268e6e17d299a8d`（表中は `8b22eee254`）、実装 `83d78fe046e0c23e00a70e17c40c1fe9bb695dbf`（表中は `83d78fe046`）。[RFC-0001](../rfc/0001-principles-and-governance.md) の規範行と [ADR-0001](../adr/0001-principles-and-authority.md) の判断を同じIDへ関連付けた。版の優先は [原則](../PRINCIPLES.md) のMainnet初回署名境界と権限限定、RFCの各用途別追補、元契約の順。12月3日の鍵派生固定、4日の旧EOA例外撤回、9日の旧移行案を改めた14日のT12専用境界、20日の固定署名を区別する。ADRの代替案と付録Aの旧ZIP調査記録は新たな承認・発効・独立監査の根拠にしていない。

## 読み方

- F はT12移行を伴わない初回Falcon規則。各網で正規に設定した `LaunchRules` を使用する。事前登録以外の未発効操作を許可しない。新しいプリセット、署名権限、発効値は設定していない。専用の網別承認に加え、同一契約の読取条件を共有した。T12の既存DB・資産の持越しは範囲外。
- V は隔離専用の費用付き復旧V2。ホストが認証済み原本・選択ガード・単一writer・未拘束資金を提供する必要がある。部品と回帰だけを通常ノード接続に数えない。T はT12固有の方式更新・移行。Tの全表と合格条件を残し、T13で共有する義務は F・V または共通の行へ配賦した。
- すべての「実装確認」は静的判断。表の回帰は定義と期待のみで未実行。外部担当との接続待ちに記した回帰は部分根拠で、未接続側を検証しない。設計原則・非採択・延期と明記したものは単独の状態遷移や再始動を持たない。外部の実測・鍵・認証・承認条件をコードの未接続と分ける。
- 共通の失敗時は選択位置の変化なら結果を捨てて再捕捉、不足なら同一世代の認証済み資料を取得して再読、矛盾なら昇格停止。送信済みの署名原本は巻き戻さない。正常時は同じ親と受理順で再生し、別枝では支出のみの撤回と確定自体の撤回を区別する。

## 通常入口・観測先

- [選択受理](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs) → [口座の空き](../../consensus/src/pipeline/virtual_processor/processor/pq_enrollment.rs) → [原本再判定](../../consensus/core/src/pq_accounts/history.rs)。[履歴](../../consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1/falcon.rs) の `historical_fold_v1` 呼出側と `check_falcon_edge_v1` は、受理順・元取引・親子の時計を照合する。初回挿入は認証済み差分に限る。独立の過去UTXO空き証跡は保存していない。
- [起動・剪定](../../consensus/src/pipeline/virtual_processor/processor/moe3_maturity_restore.rs) → [元の保有・返金・報酬](../../consensus/core/src/palw_state_v2/moe3_order/batch/checkpoint/holdings.rs) と [EVM口座](../../misaka/evm/core/src/pq_assets/holdings.rs)。[移行中](../../consensus/core/src/palw_state_v2/moe3_migration.rs) は元保有順、既集計数と未決Claimを照合。①は同じtip・世代の `evm_binding`、nonce・残高、`pq_normal_active` から保留・置換・再告知を判定する。
- [V2原本](../../consensus/src/model/stores/isolated_recovery_v2/owner.rs) → [資格と権限](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner/read.rs) → [通知・支払](../../consensus/src/model/stores/isolated_recovery_v2/notice.rs)。申請タイマー、現在資格、確定、後継支払を分ける。③は `OwnerRead`・`SuccessorPayments` の値を使い、通知や入金を認可に使わない。④は承認済みGenesisと元の規則IDを照合する。

## 最新の要件別判定

全214行。実装確認134、実装残1、接続待ち39、仕様決定待ち0、対象外40。対象外を除く分母174。接続待ちは担当間の同一候補での引継ぎ・照合を含む。commitは静的に参照した版。§11.9と§11.10は末尾の索引で同じ義務を参照する。

統合85で実装残へ変更した3行は、[採択後の進捗](#統合85の採択分)を併読する。各行に残した入口・回帰・不足は統合85の時点の記録。

次節の冒頭は① `b59b5c2695` 時点の集計を引用した。判定表の各行には上記の最新集計を用いる。

## 要件別の静的判定

全214行。実装確認122、実装残3、接続待ち49、仕様決定待ち0、対象外40。対象外を除く分母174。接続待ちは担当間の同一候補での引継ぎ・照合を含む。commitは静的に参照した版。§11.9と§11.10は末尾の索引で同じ義務を参照する。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
|0001/1/計算|共通・元Claim|固定モデル・入力・規則から仕事を評価|poll_selected_original → execution::run → replay_live_original_with_meter|原入力・重み・位置資料と四Rootを元の選択点で再読|票ではなく計算結果、実行不能なら保留|`p2_numerical_replay_requires_both_full_identities_and_actual_input_root`。名称・回答一致で加点しない|`0bbe7eb7af` 実装確認|
|0001/1/発効|共通・Genesis|採択・実装・検査・発効を分離|mainnet_activation::network → 起動|署名scope・網別DB|別網の起動拒否|`no_runtime_injection_or_conversion_from_v1`。文書日・管理票を発効に使わない|`8b22eee254` 実装確認|
|0001/1/新規仕事|共通・TB1|FOW1と用途別TB1|resolve_initial_tb1_recovery → fast_jobs::execution::bind → fast_exec_certificate|EXECの閉鎖・slot・独立回・元ターゲットで再生|元Job外のseed・slotは不成立|`restored_original_parent_reads_the_exact_exec_slot_without_a_live_tip`。新規入口で旧方式を使わない|`0bbe7eb7af` 実装確認|
|0001/1/旧契約|共通・元Claim|family・policy・署名・原期限|apply_palw_transition_v7_inner → Court・Final|Claimと原期限を差分で復元|Final・事件・不成立|`legacy_publication_keeps_original_quorum_deadline_and_registration_version`。改番で期限を延ばさない|`8b22eee254` 実装確認|
|0001/2/計算検証|共通・G14|完全再実行・局所検査・公開反証|registered_audit::audit_live_original_for → Qf1TerminalCarrier → hex64_history::judge_bounded|質問箇所の原資料と裁定行を再照合|資料待ちと局所反証の成立を区別|`court_inventory_capacity_is_pending_before_evaluation_and_retry_keeps_identical_evidence`。計算証明に置換しない|`0bbe7eb7af` 実装確認|
|0001/2/認証限定|F・選択履歴|hash・署名・Merkle・乱数は同一性と認証のみ|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`accepted_history_needs_parent_and_every_id_across_group_boundaries`。原本欠落をroot単独で通さない|`83d78fe046` 実装確認|
|0001/2/経済的責任|共通・元Claim|検出範囲・決定論的裁定・個別bond|apply_palw_transition_v7_inner → Court・Final|Claimと原期限を差分で復元|Final・事件・不成立|`unreadable_court_rows_hold_only_their_claim_without_convicting_it`。取得失敗だけで没収しない|`8b22eee254` 実装確認|
|0001/3/Miner|共通・元Claim|固定入力・署名・資料と責任|poll_selected_original → execution::sign、③submit_selected_claim|署名原本・提出予約、受理済み証跡を再確認|未確定グループは原本照合待ち|`predebited_claim_members_share_one_reservation_across_an_interrupted_publication`。自分で承認しない|`0bbe7eb7af・③4a58421d82` 接続待ち。③のCLI送出を①で確認。Studioから独立席まで同一版で照合|
|0001/3/G14|共通・G14|選出1席が別に完全再実行|ready_fees → audit_live_original_for、④local_replay_key_v1|元入力・四Root・期限・判定親|別担当席や別入力の結果は不採用|`local_replay_reuse_binds_selected_input_contract_and_all_four_trees`。fork選択・没収権なし|`①57846b33b7` 実装確認。履歴・選出席と元の四Rootを再取得し、別入力のcacheを破棄。標準G14と最小GC2の実動は分ける|
|0001/3/公開検証者|共通・元Claim|適格notice・資料要求・局所反証|palw_qf1_public_opening_request → Qf1TerminalCarrier → fold_terminal_court|原事件・資料要求・反証・期限をrestore::check_deltaで順逆再検査|qf1_first_refutation、有償原本なしで即時有罪にしない|`qf1_immediate_refutation_requires_a_paid_source_and_current_decision`。申立てだけで有罪にしない|`0bbe7eb7af` 実装確認|
|0001/3/NodeCourt|共通・元Claim|同一性・有界局所関係・状態遷移|palw_candidate_v3 → fold_terminal_court → restore::validate_snapshot|最初の有害事実と裁定原位置を再構成|qf1_court_outcome_at、事件不整合は復元停止|`qf1_replay_preserves_the_first_adverse_filing_and_exact_verdict`。未取得の全実行は主張しない|`0bbe7eb7af` 実装確認|
|0001/3/選外監視|共通・元Claim|独立再実行・個別反証|daemon → ConfiguredHolder::open_public → material_pair・PublicRead::select → audit_live_original_for → submit_qf1_material_pair_in_view|公開資料を同じtipで読取り、読出し中は保持|資料不足時は無関係の請求を継続|`unavailable_original_does_not_hide_other_opening_requests_on_the_same_tip`。モデル採用権なし、`panel_material_resumes_empty_pages_and_restarts_at_new_tip`|`7f852aa2af・①da1662db13` 実装確認。専用資金と公開資料に限定。選出・管理権を取得しない|
|0001/3/holder|共通・TB1|準備・秘密保持・規定時点の公開|successor_dealer::inbox::common::advance_transfer → retained_ready、palw_tb1::releases|曝露原本を保存。check_selected_rounds_v1で元履歴と時計を再読|公開済み秘密を別roundに再利用しない|`original_tb1_release_survives_restart_and_lost_signature_stops_local_signing`。任意再抽選・finalityなし|`0bbe7eb7af` 実装確認|
|0001/3/管理BFT|Mainnet・管理票|追加と対象停止だけ|apply_palw_transition_v7_inner → check_autonomous_authority → apply_safety|受理済み権限用途を変更しない。過去の票の扱いは3.1参照|権限表外の決議を拒否|`restricted_model_authority_refuses_legacy_ballots_but_leaves_worker_updates_alone`。資産・個別裁定・再認可・規則変更権なし|`0bbe7eb7af` 実装確認|
|0001/3/役割分離|共通・G14|用途別domain・bond・署名の結合|fast_jobs::verify_admission → fast_job_authority_active、mad2_quorum::verify|署名domain・割当・世代・bondと鍵を元の依頼で再検査|別鍵、別役務権限を拒否|`certificate_replacement_generation_or_changed_key_rejects_the_old_offer`。兼務でも資格を混用しない|`0bbe7eb7af` 実装確認|
|0001/3/観測単位|共通・G14|選出席・実監視者数・Node数・定足数|series_award_receipts::peers::inspect → compare_service|観測者別の先端・世代を固定|3読取先の一致と各役務の進行を区別|`peer_clocks_are_local_and_service_may_advance_independently_of_the_award`。別々に観測|`③4a58421d82` 接続待ち。③統合済み。読取先数と実監視者数・Node数・定足数の対応は未照合|
|0001/3.1/用途|Mainnet・管理票|追加・停止以外、別profile票、T12暗号票|mad2_admission::verify_scoped → record_decision、④check_autonomous_model_history|元proposal・roster・承認と競合を復元|停止以外の管理権限への転用拒否|`autonomous_restore_binds_live_registration_to_selected_yes_and_conflict`。拒否し過去票は元世代で検査|`①57846b33b7` 実装確認。原YES・競合・停止の正本を同一profileで検査|
|0001/3.1/運転継続|共通・元Claim|管理停止でも保存した認可と独立worker|effective_admission_receipt_at_cut → fast_jobs::verify_admission → Mailboxes::for_grind → ServiceDebit::from_award|承認済み決定を読み、委員不在だけで解除しない|元YES有効性と資本不足を区別|`paid_winner_intake_keeps_the_selected_yes_after_service_plan_and_committee_expiry`。委員鍵・RPC・報酬請求を前提にしない、`issued_funding_preserves_fees_and_unpaid_bft_after_market_resolution`|`①da1662db13` 実装確認。全席停止・復帰の実動はB06で別判定|
|0001/3.1/旧管理|Mainnet・管理票|未決提案は原期限、有効停止は維持|check_genesis_market_history → ④selected_safety_head、②retired_index::validate_snapshot|停止世代と廃止済artifactを復元|停止元欠落や解除状態の捏造を拒否|`autonomous_restore_requires_each_stop_id_and_its_original_owner`。停止解除を推定しない|`①57846b33b7` 実装確認。停止原本と廃止索引を復元。新規の解除権限なし|
|0001/4/段階|共通・元Claim|登録・BFT・Claim・Final・当選・受賞・決済|apply_palw_transition_v7_inner → Court・Final|Claimと原期限を差分で復元|Final・事件・不成立|`post_final_receipt_opens_award_and_later_refutation_preserves_receipt`。各状態は独立、Finalで支払わない|`8b22eee254` 実装確認|
|0001/4/同時処理|共通・元Claim|適格反証・失効・未解決・依存取消|fold_terminal_court → restore::check_delta、④minimal_review::check_parent|新旧両方向で親の未決事件と承認を再照合|係争時の受賞を保留|`pending_material_or_refutation_holds_only_its_original_review_until_undo`。同batch成功より優先|`①57846b33b7` 実装確認。通常と最小GC2の適用前・巻戻し後の親を照合|
|0001/4/分離|共通・元Claim|未解決責任を保持し別Claimを進める|apply_palw_transition_v7_inner → Court・Final|Claimと原期限を差分で復元|Final・事件・不成立|`unreadable_court_rows_hold_only_their_claim_without_convicting_it`。取得失敗を不正と判定しない|`8b22eee254` 実装確認|
|0001/4/仮定|共通・G14|正直席の実検証・取得・包含・故障前提|qf1_material_duties → qf1_court_outcome_at → court_material_owed_v1|未応答中の担保・原資料と責任は保全|取得や包含が成立しないと成功にしない|`pending_court_keeps_bond_material_and_service_while_public_opening_is_unavailable`。存在だけで成立を保証しない|`0bbe7eb7af` 実装確認|
|0001/5/採用|Mainnet・管理票|BFT YESのみ、timeout・技術PASS不足|mad2_admission::verify_scoped → common_admission::apply_registration|現在の決定・未競合・原期限・kernelを登録行と照合|q不足・不一致・期限到達時に登録拒否|`qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa`。自動採択拒否|`0bbe7eb7af` 実装確認|
|0001/5/全モデル|共通・MOE3|係数1.0・一意な市場・同じ停止条件|activate_genesis_models → check_genesis_market_history、apply_registration → note_admitted_opening|一意市場・廃止artifact・有効停止を照合|既存市場の二重開設拒否|`retirement_snapshot_requires_both_indexes_exact_deadline_and_no_live_pool`。Genesisはcreator不在のみ、fork免除なし|`①57846b33b7` 実装確認。全登録・元の停止権限・Genesis市場・廃止を一括照合|
|0001/5/技術|共通・G14|G-COLL等UNKNOWN・kernel・codec・数値意味|apply_registration → canonical_registration_matches → registered_decoder|署名対象disclosure・実行契約と既登録kernelを再読|技術契約不一致をYESだけで通さない|`qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa`。YESで免除しない|`0bbe7eb7af` 実装確認|
|0001/5/実行|共通・G14|公式共通runtimeと独自実装の同一規範|execution::run → DecoderSpec、④registered_audit → replay_live_original_with_meter|元入力・model・同じ四RootとTicketを再読|独自runtimeの名称は適合根拠にならない|`replay_rejects_changed_ticket_or_count_without_publishing_an_original`。高速化を過去の不正扱いにしない|`①57846b33b7` 実装確認。生成側と再実行側で同じ登録frameと元の入力を検査|
|0001/6/一回性|F・同一網の残余|同じ仕事・用途・権利の重複|check_restored_market_v1 → selected_holdings_v1|元の権利行・査定時点を復元|残高・未決額・差分不一致|`deferred_buy_keeps_original_score_until_coinbase_queue_takes_over`。同一返金を二重計上しない|`83d78fe046` 実装確認|
|0001/6/原資|共通・MOE3|市場・役務・bond・未発行・実回収・既発行|positive_assignment_case::qualify_checked_worker_payment_v2 → accounting::check_disbursement|供給・費用と没収・支出原本を別々に保持|資金不足と失権は別判定|`worker_payment_cannot_leave_a_relay_required_assignment_without_current_custody`。混同と追加発行を拒否|`0bbe7eb7af` 接続待ち。0010のJ/A/Uの一般供給・返金と①決済を統合。[R30 の追補](t13-implementation-finish92-handoff.md#handoff146) 0f7a364703。[R30 の147追補](t13-implementation-finish92-handoff.md#handoff147) 6e3b10ad26。[R30 の148追補](t13-implementation-finish92-handoff.md#handoff148) eb663b5838。[R30 の149追補](t13-implementation-finish92-handoff.md#handoff149) eb9facc8c7。[R30 の150追補](t13-implementation-finish92-handoff.md#handoff150) b45ed8520b。[R30 の151追補](t13-implementation-finish92-handoff.md#handoff151) 2d4aa0631a e422f698c6。[R30 の152追補](t13-implementation-finish92-handoff.md#handoff152) 43765bcf5a。[R30 の153追補](t13-implementation-finish92-handoff.md#handoff153) 51720228ca。[R30 の154追補](t13-implementation-finish92-handoff.md#handoff154) dc7ed79472。[R30 の155追補](t13-implementation-finish92-handoff.md#handoff155) ce9b31cbdb。[R30 の156追補](t13-implementation-finish92-handoff.md#handoff156) 7614e3b4aa。[R30 の157追補](t13-implementation-finish92-handoff.md#handoff157) 01f2343e8e。[R30 の158追補](t13-implementation-finish92-handoff.md#handoff158) 51220547bd。[R30 の159追補](t13-implementation-finish92-handoff.md#handoff159) f47f3e9cc2。[R30 の160追補](t13-implementation-finish92-handoff.md#handoff160) 3f0114e2fb。[R30 の161追補](t13-implementation-finish92-handoff.md#handoff161) 559a86e39a。[R30 の162追補](t13-implementation-finish92-handoff.md#handoff162) 746cd5e002。[R30 の163追補](t13-implementation-finish92-handoff.md#handoff163) 13d60bb8db 9e14ed3b05。[R30 の167追補](t13-implementation-finish92-handoff.md#handoff167) 585d235911。[R30 の168追補](t13-implementation-finish92-handoff.md#handoff168) 5c45d0c73d。[R30 の169追補](t13-implementation-finish92-handoff.md#handoff169) eced34900f。[R30 の170追補](t13-implementation-finish92-handoff.md#handoff170) a2bde2f1e6 fd80b4c598。[R30 の171追補](t13-implementation-finish92-handoff.md#handoff171) 1badf4f491 a9fabcd7c7。[R30 の172追補](t13-implementation-finish92-handoff.md#handoff172) 1f75b92a3c 4cf55694b4 c18dcef6af。[R30 の173追補](t13-implementation-finish92-handoff.md#handoff173) 18781c37d3 Studio e99ccd4。[R30 の174追補](t13-implementation-finish92-handoff.md#handoff174) 988720dc27 875cbb3a25 858379b8d8。[R30 の175追補](t13-implementation-finish92-handoff.md#handoff175) 4a90b145a9 31b035e0fd。[R30 の176追補](t13-implementation-finish92-handoff.md#handoff176) b5fd97d09d b8fc51d70c e9ff408cd2。[R30 の177追補](t13-implementation-finish92-handoff.md#handoff177) edcd5219dd 47d1ca9cbf 2293e34e4c。[R30 の178追補](t13-implementation-finish92-handoff.md#handoff178) dba3e3241c 82aebe1aa2。[R30 の179追補](t13-implementation-finish92-handoff.md#handoff179) 6b00fa347c。[R30 の180追補](t13-implementation-finish92-handoff.md#handoff180) bfc8f04ff4 7431dd35ec。[R30 の181追補](t13-implementation-finish92-handoff.md#handoff181) cbc39c0215。[R30 の182追補](t13-implementation-finish92-handoff.md#handoff182) e7749b42b9。[R30 の183追補](t13-implementation-finish92-handoff.md#handoff183) 28b55ceeb8 4c42afded5 e7feffc890。[R30 の184追補](t13-implementation-finish92-handoff.md#handoff184) bafe14242b 879ad5f6ec。[R30 の185追補](t13-implementation-finish92-handoff.md#handoff185) 2ab7a56b2d ef433f15b2。[R30 の186追補](t13-implementation-finish92-handoff.md#handoff186) b1561a7dd3。[R30 の187追補](t13-implementation-finish92-handoff.md#handoff187) de65ed8707 b0261b68df。[R30 の188追補](t13-implementation-finish92-handoff.md#handoff188) 8a3abd13c0 e395fdcc8c。[R30 の189追補](t13-implementation-finish92-handoff.md#handoff189) 6e78b0760e 2cd93db66b c1e30207ae。[R30 の190追補](t13-implementation-finish92-handoff.md#handoff190) 47d9ed14b0 a7ad5f414c 6c235057c4。[R30 の191追補](t13-implementation-finish92-handoff.md#handoff191) eea706fb61 9a6ec3e54d 6eb491cde7。[R30 の192追補](t13-implementation-finish92-handoff.md#handoff192) 7d56114a78 08caba6a7e。[R30 の193追補](t13-implementation-finish92-handoff.md#handoff193) 75041ad2d8 9e50560693。[R30 の194追補](t13-implementation-finish92-handoff.md#handoff194) 1b8a37b939 e6eafb2923 cb4ae0f1c6。[R30 の195追補](t13-implementation-finish92-handoff.md#handoff195) 7676c68345 762a7c3136。[R30 の196追補](t13-implementation-finish92-handoff.md#handoff196) 1b99faf572 0653f66ca7。[R30 の197追補](t13-implementation-finish92-handoff.md#handoff197) 1798c6ada7 8c6ada2d20。[R30 の198追補](t13-implementation-finish92-handoff.md#handoff198) 8d03436cd9 02ab10a795 87ae16f422。[R30 の199追補](t13-implementation-finish92-handoff.md#handoff199) e5264514b5 e9e8345e3e。[R30 の200追補](t13-implementation-finish92-handoff.md#handoff200) 0a6ac8b57b 490deb16a5。[R30 の201追補](t13-implementation-finish92-handoff.md#handoff201) 287924a0ca 81a42e228f 2812de807d fcb3976c2b。[R30 の202追補](t13-implementation-finish92-handoff.md#handoff202) ef609c3ab1 bf48beee4d 34e1e1f337 3e7bd04e23。[R30 の203追補](t13-implementation-finish92-handoff.md#handoff203) 94bb55a8fb。[R30 の204追補](t13-implementation-finish92-handoff.md#handoff204) 654ab2764c。[R30 の205追補](t13-implementation-finish92-handoff.md#handoff205) 40c0617319。[R30 の206追補](t13-implementation-finish92-handoff.md#handoff206) 35b0fc6690。[R30 の207追補](t13-implementation-finish92-handoff.md#handoff207) ff2ff65f61。[R30 の208追補](t13-implementation-finish92-handoff.md#handoff208) 9f158b89e4 d01f8c9f53。[R30 の209追補](t13-implementation-finish92-handoff.md#handoff209) 48ed67f786 eac58f8099 5054b3755a。[R30 の210追補](t13-implementation-finish92-handoff.md#handoff210) c39496a707 f88e11526c。[R30 の211追補](t13-implementation-finish92-handoff.md#handoff211) cb3414c4a9。[R30 の212追補](t13-implementation-finish92-handoff.md#handoff212) 5fadb2c768。[R30 の213追補](t13-implementation-finish92-handoff.md#handoff213) 67cf8bbd5f da7e884819。[R30 の214追補](t13-implementation-finish92-handoff.md#handoff214) 900abca7d6 ecd9d46f08。[R30 の215追補](t13-implementation-finish92-handoff.md#handoff215) 0b0330e262 / Studio 867deae |
|0001/6/上限|共通・MOE3|全体・モデル・個別bond同時制約|fast_jobs::bind_exec → adopt_fast_job_offer_v1、reserve_claim_v1|元予約とepoch残高、累積Jobとbondの限度を再読|枯渇で二重消費を拒否、原枠を復活させない|`model_budget_clips_reward_and_never_restores_the_bond_window`。いずれかの超過を拒否|`0bbe7eb7af` 実装確認|
|0001/6/配分|共通・MOE3|50/20/20/5/5と端数|MarketAmounts::quote → 配賦|保存額と供給を開き直す|残高・上限エラー|`service_remainder_follows_committed_seat_order`。正規席順で原資内|`8b22eee254` 実装確認|
|0001/6/個別回収|共通・元Claim|新規40%発見立証・残差焼却、旧49/51維持|bind_producer・service_split → check_restored_custody_v1 → check_restored_reporter_payments_v1|元の受付境界・実回収と未払い賞・分割queueを復元|過大・誤った支払先と二重支払拒否|`producer_finder40_live_verdict_named_award_or_expiry_replays_once`。BMR1の100%焼却と分離|`0bbe7eb7af` 実装確認|
|0001/6/高速計算|共通・元Claim|正しい高速計算|hex64_history::judge_bounded → fold_terminal_court|照合箇所・値と裁定を順逆保持|所要時間・資源不足を不正判定に転用しない|`court_history_resource_cannot_turn_into_refutation_or_decode_from_message_text`。算術詐欺として扱わない|`0bbe7eb7af` 実装確認|
|0001/7/VM|共通・G14|既知のTIR primitiveと版付きkernel|execution::run → DecoderSpec::from_artifact → TirExecutor::new|固定planと登録されたframeを再読|別網や不一致のartifactを不許可|`registered_model_cold_hook_rejects_wrong_network_and_reuses_verified_cache`。汎用VMを使わない|`0bbe7eb7af` 実装確認|
|0001/7/自動認可|Mainnet・管理票|kernel単独の旧追加経路|check_fold_addition → apply_registration|YESと元登録の照合。旧開設を新規採用に読み替えない|技術検査だけの自己認可なし|`active_class_without_committee_cannot_self_admit_at_or_after_current_cut`。新規受付なし|`0bbe7eb7af` 実装確認|
|0001/7/Panel|共通・G14|標準新規G14|draw_pinned_panel → qf1_panel_approval_checked → restore::validate_snapshot|選出席と元の承認記録を復元|空席・選出不能でFinal承認を作らない|`qf1_restart_requires_the_selected_original_deadline_and_replay_seat`。Panelゼロで成功にしない|`0bbe7eb7af` 実装確認|
|0001/7/延期|文書規範|画像・動画採掘と改善|docs/rfc・docs/adr → MAPPING.md|Git履歴。台帳遷移なし|旧参照の解決|文書と対応表を静的照合。開始だけで有効にならない|`8b22eee254` 対象外。明示延期、別の採択が必要|
|0001/7/係数|共通・MOE3|年次昇格・追加0.3・core市場免除|check_genesis_work_history → check_genesis_market_history|登録済modelの出自と市場を再読|登録を理由に別係数・市場免除を認めない|`autonomous_genesis_market_without_committee_survives_reorg_and_snapshot`。新経済でいずれも適用しない|`①57846b33b7` 実装確認。共通の市場・初回EXECの復元に旧倍率の分岐なし|
|0001/7/費用|共通・G14|後付けID・receipt非衝突|execution::run → replay_minimal_content → work_weight|同じ署名前入力と元のTicket targetを照合|計算費をID一致から認定しない|`p2_numerical_replay_requires_both_full_identities_and_actual_input_root`。費用保証としない|`0bbe7eb7af` 実装確認|
|0001/7/取得|Mainnet・管理票|HF定期可用性|common_admission::apply_registration → canonical_registration_matches|元のartifactとdisclosureで登録。供給義務は別行で維持|取得成功を登録認可の代用にしない|`genesis_commitment_covers_meter_container_disclosure_and_fence`。採用の代用不可、artifact・資料契約を保持|`0bbe7eb7af` 実装確認|
|0001/7/重み|Mainnet・管理票|変更重みは新instance|registered_artifact::open_selected → execution::run → inventory_root|登録model_root・class・inventoryを再照合|重み不一致なら既登録modelとして継続しない|`registered_model_cold_hook_rejects_wrong_network_and_reuses_verified_cache`。既存モデル上書き禁止|`0bbe7eb7af` 実装確認|
|0001/8/体系|文書規範|現行RFC・ADR各20本、旧71/235は完全path対応表|docs/rfc・docs/adr → MAPPING.md|Git履歴。台帳遷移なし|旧参照の解決|文書と対応表を静的照合。並行正本・旧本文複製なし|`8b22eee254` 実装確認|
|0001/8/互換|文書規範|wire・domain・enum・ID・DB番号|docs/rfc・docs/adr → MAPPING.md|Git履歴。台帳遷移なし|旧参照の解決|文書と対応表を静的照合。文書整理で変更しない|`8b22eee254` 実装確認|
|0001/8/改訂|文書規範|設計はRFC、理由はADR、実装記録を分離|docs/rfc・docs/adr → MAPPING.md|Git履歴。台帳遷移なし|旧参照の解決|文書と対応表を静的照合。意味変更は両方へ、再編再承認不要|`8b22eee254` 実装確認|
|0001/9/識別|共通・Genesis|genesis・網ID・handshake・prefix・port・seed|shipped_network → Release::assemble、daemon → handshake_rule_ids_verdict_v1|網別DB、bind_release_history → require_history → commit_staging_checked|異なるGenesis・識別・復元元は拒否。許された将来cutは契約履歴で判定|`independent_header_excludes_every_shipped_predecessor`、`staged_publication_rechecks_durable_history_and_genesis_under_the_owner_guard`。網の混用を拒否|`①37f6e9dfac` 実装確認。承認済みの設定のみ使用。公開接続先と実値は別待ち|
|0001/9/署名|共通・ネイティブ|ML-DSA-87 P2PKH、公開鍵2592・署名4627|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`sign_with_context_roundtrip_and_separation`。固定contextとsighashで検査|`8b22eee254` 実装確認|
|0001/9/導出|共通・ネイティブ|BLAKE2b-512による64B payload|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`address_format_keeps_the_existing_nist_keygen_vector`。送受同一導出・既存tag|`8b22eee254` 実装確認|
|0001/9/前検査|F・ネイティブ|型・長さ・canonical push・script上限|validate_with_native_registry → native::verify|UTXOと親の登録行を同時に戻す|PqInputUnauthorized|`native_dual_witness_size_follows_the_containing_header_cut`。重い処理の前に拒否|`8b22eee254` 実装確認|
|0001/9.1/派生|共通・ネイティブ|seed・domain・網・account・change・index・prefix固定|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`address_format_keeps_the_existing_nist_keygen_vector`。UTXO commitmentと分離|`8b22eee254` 実装確認|
|0001/9.1/新規|共通・ネイティブ|CSPRNG32B・24語|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`new_wallet_generation_rejects_twelve_words_in_native_and_wasm_apis`。12語指定は永続化前に拒否|`8b22eee254` 実装確認|
|0001/9.1/復元|共通・ネイティブ|既存12語とpassphraseを保全|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`existing_twelve_word_wallet_keeps_its_bip39_seed`。旧seed同一、強度増加を認定しない|`8b22eee254` 実装確認|
|0001/9.1/移動|共通・ネイティブ|旧財布から独立乱数の新財布への通常送金|prompt_for_mnemonic → wallet作成・Send::main → sign_transaction_inputs_mldsa87|既存鍵とUTXOを元規則で復元|導出・型不一致|`address_format_keeps_the_existing_nist_keygen_vector`。KDFの引伸しを移行にしない、`twelve_word_import_explains_fresh_entropy_without_promising_a_transfer`|`3655edf40f` 実装確認。新24語と同一網の通常送金を案内。復元で自動移動しない|
|0001/9.2/例外|F・支出切替|EOA・POSITIONの署名例外撤回|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`registered_call_cutover_and_external_verification`。新規旧署名拒否、旧履歴は元規則|`8b22eee254` 実装確認|
|0001/9.2/通信|共通・TB1|ML-KEM-768・ML-DSA-87・AES-256-GCM、元乱数256bit以上|advance_transfer → Record::advance_common → Progress::begin|round・phase・方向・連番に結合、再開時も元契約固定|相手未認証で配布しない|`fresh_session_authenticates_both_holders_and_one_record`。新規秘密通信だけ、一般P2P秘匿を含めない|`0bbe7eb7af` 実装確認|
|0001/9.2/保証|文書規範|Category・出力幅・元乱数・UTXOとTB1評価を分離|docs/rfc・docs/adr → MAPPING.md|Git履歴。台帳遷移なし|旧参照の解決|文書と対応表を静的照合。全体の安全性を一律認定しない|`8b22eee254` 実装確認|
|0001/9.3/幅|共通・Genesis|block・tx・MerkleはHash64、UTXO専用64B、EVM内部値別|Header → RPC・gRPC・WASM → checked_levels → try_finalize|Hash64を元の幅で保存と復元、EVMは独自型|余剰・短いIDを拒否|`hash64_from_str_rejects_wrong_length`、`hash64_borsh_roundtrip`。暗黙切詰めなし、`nativeHeaderWidth`|`3655edf40f・①da1662db13` 実装確認。通常・optionalとSDKの切詰め防止。JS回帰は未実行|
|0001/9.3/用途|F・支出切替|EVMとnative・TB1のdomain分離|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`registered_call_cutover_and_external_verification`。別用途の鍵を転用しない|`8b22eee254` 実装確認|
|0001/9.3/発行|共通・Genesis|Genesis総額100億BILIの内訳、旧MSKも同単位|mainnet_activation::network → 起動|署名scope・網別DB|別網の起動拒否|`every_genesis_commits_to_the_premine_this_build_mints`。仮想準備金やbondを追加mintしない|`8b22eee254` 実装確認|
|0001/9.3/符号|共通・ネイティブ|型ごとに現行profileと明示移行を優先|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`address_format_keeps_the_existing_nist_keygen_vector`。旧仕様との不一致で再解釈しない|`8b22eee254` 実装確認|
|0001/9.4/配布|共通・Genesis|同じOS・CPU・ABIで3網共通実行物|startup::configured → resolve → shipped_network → readiness::evaluate → daemon|署名scope・網別DB|別網の起動拒否|`foreign_genesis_and_unapproved_suffix_cannot_inherit_t12_bootstrap`。網別ビルドなし、`three_releases_agree_on_idle_startup_and_refuse_unconfigured_exec`|`①da1662db13` 実装確認。同一実行物内で分岐。実バイナリSHA256は配布検証待ち|
|0001/9.4/設定|共通・Genesis|網ID・chain・genesis・domain・peer・DB・規則・Fence|shipped_network → t13::shipped → Release::assemble|初期設定を署名や費用の許可に転用しない|無承認の既定値を拒否|`unapproved_release_never_uses_default_testnet_funding_or_model_terms`。別網履歴・試験値の公開流用拒否、設定は署名権でない|`①57846b33b7` 実装確認。同じコンパイル済み網選択から導出し、承認済みparams・scheduleを照合。実値は別待ち|
|0001/9.4/共通|F・再起動|設定されたFの選択親と受付DAA|fresh_falcon_profile → wallet::reader_launch、with_fresh_falcon、historical_fold_v1 → check_falcon_history|新規Genesis・有償隔離・旧T12を区別して復元|未承認規則の復元を拒否|`first_launch_restore_follows_installed_rules_and_preserves_t12_boundary`。未発効・発効・別枝で規則を共通選択|`②4b31ddd968・④1a7d318a32` 実装確認|
|0001/9.4/旧契約|F・選択履歴|元契約の継続と新規受付を分離|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`legacy_publication_keeps_original_quorum_deadline_and_registration_version`。網名やローカル時刻で履歴を変更しない|`83d78fe046` 実装確認|
|0001/10.1/専用境界|T・専用|12月14日T12 PQ-I01〜07・PQ01〜17、旧履歴・署名権限|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。T12待ち条件をT13で代用しない|`8b22eee254` 対象外。T12移行を除外|
|0001/10.1/版|文書規範|方式は本RFC、EVMは0015、保存0018、移行0020|docs/rfc・docs/adr → MAPPING.md|Git履歴。台帳遷移なし|旧参照の解決|文書と対応表を静的照合。採択・実装・通常接続・公開を分離|`8b22eee254` 実装確認|
|0001/10.2/日常|共通・ネイティブ|native通常と各日常署名はML-DSA-87|kaspa_pq・verify_miner_work・panel_reply_commitment・fast_court_consent::verify|既存鍵とUTXOを元規則で復元|導出・型不一致|`address_format_keeps_the_existing_nist_keygen_vector`。EVM例外は10.5.1、用途別domain、`replay_attribution_binds_each_role_signature_and_its_own_original_lot`|`①da1662db13` 実装確認。通常署名の対象と役割を固定。高保護署名とEVM切替は別行|
|0001/10.2/両署名|F・初期口座|高保護・鍵交換のMLとSLH|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`both_signers_must_authorize_the_same_bytes_and_domain`。同じ本文、片署名・OR拒否|`8b22eee254` 実装確認|
|0001/10.2/重要決議|T・専用|T12の重要BFTは同席の両署名|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。Mainnet管理権を増やさない|`8b22eee254` 対象外。専用決議|
|0001/10.2/独立資格|F・停止境界|停止専用に事前登録SLH|pq_freeze_delta → pq_normal_active|署名親と停止境界を原本再検査|凍結・変更拒否|`three_enrolled_recovery_seats_can_only_halt_the_signed_branch_and_boundary`。署名の用途限定|`8b22eee254` 実装確認|
|0001/10.2/秘密通信|共通・TB1|KEMと署名、新旧sessionを分離|advance_transfer → Progress::begin → run|元の役務に限定したtranscriptを照合|別用途への流用を拒否|`common_channel_authenticates_only_the_common_duty_domain`。旧shareを新規へ転用しない|`0bbe7eb7af` 実装確認|
|0001/10.2/native|共通・ネイティブ|元の完全長owner・既存導出|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`address_format_keeps_the_existing_nist_keygen_vector`。固定ベクトル一致|`8b22eee254` 実装確認|
|0001/10.2/UTXO|共通・Genesis|要素写像と版付きcommitment|startup_genesis::verify_shipped → utxo_commitment_scheme_at → multiset_for_utxo_view_v2|元の選択親と差分から再計算。取込とstagingの双方でheaderを照合|方式の相違・元履歴の不一致・再構成不能で昇格不可|`utxo_commitment_v2_pipeline_crosses_fork_rebuilds_branches_and_cold_reopens`、`utxo_commitment_v2_pruning_import_checks_scheme_and_actual_staged_rows`。旧版を含む境界を復元|`①37f6e9dfac` 実装確認。方式発効は別の明示設定|
|0001/10.2/ABI|F・初期口座|EVM20B・32Bの互換値|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`selected_branch_binding_survives_restore_and_rejects_occupied_slots`。番号一致だけでowner認定しない|`8b22eee254` 実装確認|
|0001/10.2/サイズ|F・初期口座|ML2592+4627、SLH64+29792、両署名34419B|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`both_signers_must_authorize_the_same_bytes_and_domain`。鍵・本文別、過不足拒否|`8b22eee254` 実装確認|
|0001/10.2/強度|文書規範|共通依存・端末・乱数・digestの故障|docs/rfc・docs/adr → MAPPING.md|Git履歴。台帳遷移なし|旧参照の解決|文書と対応表を静的照合。独立性や256bitを一律認定しない|`8b22eee254` 実装確認|
|0001/10.3/所有者|共通・ネイティブ|鍵更新後も64B ownerと資産同一|kaspa_pq → P2PKH受付|既存鍵とUTXOを元規則で復元|導出・型不一致|`enrollment_and_successors_bind_the_original_address_and_generation`。アドレス不変|`8b22eee254` 実装確認|
|0001/10.3/所在|F・初期口座|20Bから完全長owner、世代、policy、鍵を照合|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`selected_branch_binding_survives_restore_and_rejects_occupied_slots`。逆引きの衝突拒否|`8b22eee254` 実装確認|
|0001/10.3/既存口座|F・EVM資産|旧EOA・残高・nonce・code・storage|check_restored_market_v1 → SelectedAccounts::read|同じ実行headerと206または検証済みflat|口座分割・nonce不一致|`empty_balance_accounts_and_distinct_parent_child_snapshots_still_reserve_addresses`。空残高だけで再割当しない|`8b22eee254` 実装確認|
|0001/10.3/預入|F・初期口座|選択UTXO・同時入金・枝差分|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`branch_overlay_preserves_other_locks_and_observes_replacements`。他のlockがあれば登録拒否|`8b22eee254` 実装確認|
|0001/10.3/既存権利|F・同一網の残余|POSITION・未決精算・返金先|check_restored_market_v1 → selected_holdings_v1|元の権利行・査定時点を復元|残高・未決額・差分不一致|`key_exchange_preserves_the_original_payee_and_unqueued_award_on_each_branch`。元受取人を保全|`83d78fe046` 実装確認|
|0001/10.3/予約番号|F・契約境界|固定契約・予約CREATE・precompile・他owner|reviewed_contracts → register_for_mode|固定pinと実行storageの再開|未審査呼出し拒否|`launch_pins_check_roster_reservations_and_all_delegate_targets_at_startup`。予約と競合する登録拒否|`8b22eee254` 実装確認|
|0001/10.3/世代|F・登録開始から|account・暗号policy・roster・鍵世代を分離|register_falcon → evm_binding|212の口座・結合を順逆再生|結合世代・登録失敗|`devnet_dual_authorization_to_falcon_carriage_and_rollback`。同一nonceで旧鍵を継承しない|`8b22eee254` 実装確認|
|0001/10.3/用途nonce|V・所有者操作|申請、支払、取引nonce|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`paid_owner_window_after_both_seven_seat_decisions`。鍵交換による再使用なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/10.3/次版|T・専用|可変suite集合・AND・資格・後継・状態・nonce|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。v1を次版扱いしない|`8b22eee254` 対象外。T12汎用方式更新|
|0001/10.3/旧読取|F・初期口座|既存AccountPolicyの固定長と認可|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`snapshot_scans_only_exact_account_and_freeze_rows`。旧行・登録境界保全|`8b22eee254` 実装確認|
|0001/10.3/事後登録|F・停止境界|停止中の初回登録・後付け復旧鍵|pq_freeze_delta → pq_normal_active|署名親と停止境界を原本再検査|凍結・変更拒否|`freeze_parent_and_boundary_are_rechecked_on_forward_and_reverse_edges`。閉鎖、新codecを自動発効しない|`8b22eee254` 実装確認|
|0001/10.4/鍵|共通・ネイティブ|新規元乱数256bit以上、ML・SLH独立生成と保管|paid_submission::falcon::account::inspect → backup_review|保存時と現在の世代・owner・公開鍵を再照合|バックアップの確認に復旧権限を与えない|`public_backup_is_generation_bound_and_never_a_recovery_grant`。共通seedを使わない|`③56a8e0549e` 接続待ち。③は公開鍵のみ。独立した秘密保管・復旧資格の再開を照合|
|0001/10.4/資格|V・所有者操作|標準wallet・SDKで登録、backup、世代照会|read_saved_pq_account → recheck、隔離V2のOwnerRead|現世代と撤回済みの停止を分離|公開情報から復旧認可を作らない|`pq_recheck_never_carries_a_withdrawn_freeze_into_the_current_authority`。通知と認可を分離|`③56a8e0549e・②6414beb597` 接続待ち。独立認証済みの選択入力と③wallet・SDK登録、backup|
|0001/10.4/登録|F・初期口座|正規所有資格・新鍵所持・復旧鍵を一度だけ確定|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`enrollment_and_successors_bind_the_original_address_and_generation`。重複登録は無変更|`8b22eee254` 実装確認|
|0001/10.4/交換|F・初期口座|現行両署名と別domain新鍵所持|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`enrollment_and_successors_bind_the_original_address_and_generation`。同ownerの世代+1のみ|`8b22eee254` 実装確認|
|0001/10.4/policy更新|T・専用|ACTIVE suite集合と現在の両署名|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。取引から任意方式を選べない|`8b22eee254` 対象外。T12方式更新|
|0001/10.4/停止|F・停止境界|事前rosterと固定条件|pq_freeze_delta → pq_normal_active|署名親と停止境界を原本再検査|凍結・変更拒否|`freeze_parent_and_boundary_are_rechecked_on_forward_and_reverse_edges`。資産・ownerを変更しない|`8b22eee254` 実装確認|
|0001/10.4/復旧|V・所有者操作|元資格・世代・後継・所持・nonce|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`paid_owner_window_after_both_seven_seat_decisions`。一度だけ確定|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/10.4/迂回|F・ネイティブ|登録後の旧script・代理・古いcache|validate_with_native_registry → native::verify|UTXOと親の登録行を同時に戻す|PqInputUnauthorized|`rotated_native_owner_requires_the_selected_keys_even_if_scripts_were_cached`。旧鍵単独を拒否|`8b22eee254` 実装確認|
|0001/10.4/原子性|F・選択履歴|鍵変更と受理済み手数料・nonce|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`accepted_history_needs_parent_and_every_id_across_group_boundaries`。元取引と効果を同順に復元|`83d78fe046` 実装確認|
|0001/10.4/旧codec|F・初期口座|LMCAUTH1・LMCUTXO1・LMC-EVM1のdomainと固定長|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`spend_rechecks_policy_generation_and_freeze`。新意味は別codec、既存行不変|`8b22eee254` 実装確認|
|0001/10.5/旧EOA|F・支出切替|ECDSA・typed・代理・session|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`binds_call_fields_branch_policy_and_expiry`。発効後の未承認形式を拒否|`8b22eee254` 実装確認|
|0001/10.5/envelope|F・支出切替|genesis・chain・policy・owner・送受・世代・nonce・額・data・価格・expiry|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`registered_call_cutover_and_external_verification`。本文相違でcallerを設定しない|`8b22eee254` 実装確認|
|0001/10.5/事前上限|F・支出切替|正規長・余剰・suite・期限・nonce|submit_selected_evm_transaction → checked_pq_admission、execute_block_evm_inner_v2 → decode_selected_candidate|選択親の世代と同一blockで直前までに確定したnonceを使用|取得不能は保留。検証前のsenderをcallerにしない|`pq_nonce_precedes_verification_on_rpc_relay_and_publication_change`、`falcon_cutover_preserves_sender_and_nonce_and_replays_once`。連番・逆順・不正本文の分類を保存|`①57846b33b7・②9190f7b388・4d4d957360` 実装確認。実行は認証を省略せず、class 1・2とgas順序を維持。統合と試験は別待ち|
|0001/10.5/全入口|F・支出切替|RPC・mempool・P2P・body・execution・IBD|receive_transactions → submit_selected_evm_transaction、check_pq_payload → checked_priority_fee、pq_execution_authority → decode_selected_candidate|同じviewで照合後にtxを公開。履歴は元のDAA・権限|一時取得不能は保留、別枝の失効と区別|`stale_publication_and_lookup_failure_preserve_queue_until_branch_is_known`。元契約の再判定|`①57846b33b7・②9190f7b388・4d4d957360` 実装確認。同一仮ツリーの入口・支出・保存履歴とIBDの呼出先を確認。実統合と動作試験は別待ち|
|0001/10.5/原資|F・入出金|入出金・返金、裏付け、資格|executor → pq_assets::eligible|裏付けと受取人を親状態で復元|未登録先・誤返金|`bridge_ledger_refuses_a_withdrawal_the_bridge_never_backed`。超過・二重使用を拒否|`8b22eee254` 実装確認|
|0001/10.5/呼出|F・契約境界|CALL・DELEGATECALL・CREATE・CREATE2|reviewed_contracts → register_for_mode|固定pinと実行storageの再開|未審査呼出し拒否|`protected_calls_use_runtime_hash_and_pq_asset_rules`。管理者・委任先・占有の既定拒否|`8b22eee254` 実装確認|
|0001/10.5/代理|F・契約境界|allowance・permit・1271・session・relay|reviewed_contracts → register_for_mode|固定pinと実行storageの再開|未審査呼出し拒否|`protected_calls_use_runtime_hash_and_pq_asset_rules`。未審査codeに権限を与えない|`8b22eee254` 実装確認|
|0001/10.5/tip|F・入出金|正のtip・優先手数料・coinbase|executor → pq_assets::eligible|裏付けと受取人を親状態で復元|未登録先・誤返金|`pq_automatic_credits_require_bound_recipients`。無資格なら候補を含むブロック拒否|`8b22eee254` 実装確認|
|0001/10.5/注文|F・入出金|市場払出し・拒否返金・未決旧注文|executor → pq_assets::eligible|裏付けと受取人を親状態で復元|未登録先・誤返金|`adr0089_a_settlement_block_burns_refunds_and_credits_exactly_the_parents_list`。元の受取資格・原資を維持|`8b22eee254` 実装確認|
|0001/10.5/旧注文切替|T・専用|境界前の注文精算と移行前凍結|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。旧権利を再割当しない|`8b22eee254` 対象外。T12切替条件、T13残余は10.6|
|0001/10.5/外部権限|F・契約境界|bridge・multisig・custodian・管理変更|reviewed_contracts → register_for_mode|固定pinと実行storageの再開|未審査呼出し拒否|`protected_calls_use_runtime_hash_and_pq_asset_rules`。未審査管理権限を認めない、外部chainは保証外|`8b22eee254` 実装確認|
|0001/10.5/固定集合|F・契約境界|constructor・初期化・runtime・admin・proxy・delegate・upgrade|reviewed_contracts → register_for_mode|固定pinと実行storageの再開|未審査呼出し拒否|`protected_calls_use_runtime_hash_and_pq_asset_rules`。変更可能・未知bytecodeの永続実行を拒否|`8b22eee254` 実装確認|
|0001/10.5/非永続|F・契約境界|eth_call等の非永続試験|reviewed_contracts → register_for_mode|固定pinと実行storageの再開|未審査呼出し拒否|`protected_calls_use_runtime_hash_and_pq_asset_rules`。資産や認可状態を書き換えない|`8b22eee254` 実装確認|
|0001/10.5/完全長台帳|T・専用|正規bytecode全体・長さ・domainからの完全長値|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。32B再hashを強度回復に使わない|`8b22eee254` 対象外。T12の許可台帳。F初期は任意codeの承認なし|
|0001/10.5/強制移転|F・契約境界|SELFDESTRUCT・残高付きCREATE・EC session|reviewed_contracts → register_for_mode|固定pinと実行storageの再開|未審査呼出し拒否|`protected_calls_use_runtime_hash_and_pq_asset_rules`。経路を閉鎖|`8b22eee254` 実装確認|
|0001/10.5/利用案内|文書規範|ABI互換と要PQ wallet署名を区別|wallet falcon call --help・Status → compatibility|Git履歴。台帳遷移なし|旧参照の解決|`falcon_help_separates_abi_compatibility_from_account_authorization`|`3655edf40f` 実装確認。許可されたABIと送信・鍵の条件を分離|
|0001/10.5.1/用途|F・支出切替|通常EVMはFalcon-padded-512、nativeはML|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`registered_call_cutover_and_external_verification`。AQSと取引による上書きなし|`8b22eee254` 実装確認|
|0001/10.5.1/固定長|F・支出切替|公開鍵897B・署名666B|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`registered_call_cutover_and_external_verification`。可変長・別codec・別前処理拒否|`8b22eee254` 実装確認|
|0001/10.5.1/高保護|F・支出切替|高保護はMLとSLH、管理・代理・出金を保全|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`both_signers_must_authorize_the_same_bytes_and_domain`。Falcon単独に降格しない|`8b22eee254` 実装確認|
|0001/10.5.1/事前登録|F・登録開始から|登録開始は支出切替より前、期限包含|register_falcon → evm_binding|212の口座・結合を順逆再生|結合世代・登録失敗|`devnet_dual_authorization_to_falcon_carriage_and_rollback`。管理両署名と別domain所持署名必須|`8b22eee254` 実装確認|
|0001/10.5.1/結合|F・登録開始から|network・genesis・chain・owner・番号・policy・旧登録・新鍵・期限|register_falcon → evm_binding|212の口座・結合を順逆再生|結合世代・登録失敗|`devnet_dual_authorization_to_falcon_carriage_and_rollback`。空から世代0、交換は現行+1のみ|`8b22eee254` 実装確認|
|0001/10.5.1/交代|F・登録開始から|owner・残高・取引nonceを継承|register_falcon → evm_binding|212の口座・結合を順逆再生|結合世代・登録失敗|`devnet_dual_authorization_to_falcon_carriage_and_rollback`。口座世代変更で旧結合を失効|`8b22eee254` 実装確認|
|0001/10.5.1/停止|F・停止境界|未登録・復旧中・緊急停止|pq_freeze_delta → pq_normal_active|署名親と停止境界を原本再検査|凍結・変更拒否|`fresh_falcon_cannot_use_direct_emergency_rotation_after_activation`。旧署名へ戻さず登録は元条件のみ|`8b22eee254` 実装確認|
|0001/10.5.1/承認|共通・Genesis|初回固定cardの用途・suite・境界、T12 crypto票は不使用|mainnet_activation::network → 起動|署名scope・網別DB|別網の起動拒否|`no_runtime_injection_or_conversion_from_v1`。未承認注入禁止|`8b22eee254` 実装確認|
|0001/10.5.1/発効前|F・支出切替|乱数・秘密保護・自己検査・外部一致・負荷・復旧|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`registered_call_cutover_and_external_verification`。公開発効DAAを補わない|`8b22eee254` 接続待ち。③端末、④資源と①独立監査|
|0001/10.5.2/参照出力|F・ネイティブ|完全長owner・用途・現行鍵、元のoutpoint・額・満期・拘束|validate_with_native_registry → native::verify|UTXOと親の登録行を同時に戻す|PqInputUnauthorized|`rotated_native_owner_requires_the_selected_keys_even_if_scripts_were_cached`。鍵更新で条件変更なし|`8b22eee254` 実装確認|
|0001/10.5.2/直接出力|F・ネイティブ|旧明示鍵の出力は元scriptのまま、破綻後の権利追加不可|validate_with_native_registry → native::verify|UTXOと親の登録行を同時に戻す|PqInputUnauthorized|`rotated_native_owner_requires_the_selected_keys_even_if_scripts_were_cached`。現profileは参照型のみ|`8b22eee254` 対象外。新規Genesisで移行可能な旧直接鍵出力の設定なし|
|0001/10.5.2/移行|F・ネイティブ|健全時の同owner移行のみ、元拘束・署名fee上限・入出力一括撤回|validate_with_native_registry → native::verify|UTXOと親の登録行を同時に戻す|PqInputUnauthorized|`rotated_native_owner_requires_the_selected_keys_even_if_scripts_were_cached`。第三者送金・任意call不可|`8b22eee254` 対象外。旧直接指定出力がない。T12移行除外|
|0001/10.5.2/表示|共通・ネイティブ|利用可能・移行必要・移行不能を区別|Packet::execute・Status → owner_status → rotation_review → unchanged|同一世代・同一UTXOと拘束、予約を二読し再確認|鍵変更前に3区分を表示。支出権付与なし|`rotation_amounts_keep_unknown_generation_freeze_and_unindexed_scripts_distinct_from_zero`|`3655edf40f` 実装確認。現profileのowner参照型。未取得・用途不明はnull。T12移行を含めない|
|0001/10.6/旧目録|T・専用|旧EOA・預出金・reserve・注文・LP・POSITION・NFT・token・管理・session・nonce・未払|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。認証済みowner資産別記録|`8b22eee254` 対象外。T12の親目録作成を除外|
|0001/10.6/同意|T・専用|健全旧方式と新鍵所持、chain・原資ID・受取人・nonce・期限|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。事前同意を認証済み境界で再照合|`8b22eee254` 対象外。隔離T12 Precut V1限定|
|0001/10.6/保全|F・EVM資産|同一網の未移行残高・storage・nonce・管理権|check_restored_market_v1 → SelectedAccounts::read|同じ実行headerと206または検証済みflat|口座分割・nonce不一致|`committed_storage_does_not_become_a_registered_sender_balance`。無断焼却・再割当・二重払出しなし|`8b22eee254` 実装確認|
|0001/10.6/残余|F・同一網の残余|元POSITION、旧市場・pledge、変換済みatom|check_restored_market_v1 → selected_holdings_v1|元の権利行・査定時点を復元|残高・未決額・差分不一致|`original_rows_are_not_a_second_asset_after_conversion`。残余を二度足さない|`83d78fe046` 実装確認|
|0001/10.6/再開|F・同一網の残余|保存ページの最終holder・単位・未決Claim・artifact|check_restored_market_v1 → selected_holdings_v1|元の権利行・査定時点を復元|残高・未決額・差分不一致|`selected_migration_revalidates_holder_pages_and_cannot_skip_pending_claims`。差異なら再開停止、消滅した終端Claimは許可|`83d78fe046` 実装確認|
|0001/10.6/未決|F・同一網の残余|原注文と拘束、取消署名・nonce|check_restored_market_v1 → selected_holdings_v1|元の権利行・査定時点を復元|残高・未決額・差分不一致|`replay_checks_same_block_nonce_steps_and_cancel_identity_on_both_edges`。同じ枝のOPENから一度だけ再構成|`83d78fe046` 実装確認|
|0001/10.6/報酬|F・同一網の残余|未決報酬・vesting・支払・受取人|check_restored_market_v1 → selected_holdings_v1 → checked_unmoved_rewards|原Final・受取権・未決報酬を検査し、Claim退役後は元の受取人を保持|同額で別のproducer・class・実行root・額面・確定DAAなら拒否|`selected_reward_reopens_only_for_the_original_final_across_undo_and_import`。同じ請求の重複支払を拒否|`②84ccdeb991` 実装確認|
|0001/10.6/欠損|F・EVM資産|元口座と裏付け、許可済みflatのみ|check_restored_market_v1 → SelectedAccounts::read|同じ実行headerと206または検証済みflat|口座分割・nonce不一致|`wrong_backing_duplicate_account_and_missing_code_cannot_enter_inventory`。欠損を空・同意なしとしない|`8b22eee254` 実装確認|
|0001/11.1/権限|T・専用|MAD2共通基盤と独立用途、票の転用禁止|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。finality・reorg拒否・資産処分権なし|`8b22eee254` 対象外。T12専用管理|
|0001/11.1/配布|T・専用|実装・codec・費用・vector・失敗条件を先行固定|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。未知方式はUnsupportedCryptoPolicy|`8b22eee254` 対象外。T12専用管理|
|0001/11.1/SuiteDescriptor|T・専用|不変ID・用途・算法・長さ・domain・prehash・上限・依存・vector|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。任意コード受理なし|`8b22eee254` 対象外。T12専用管理|
|0001/11.1/CryptoPolicy|T・専用|世代・許可集合・AND・状態・境界・旧hash・証明・plan|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。後継を推定しない|`8b22eee254` 対象外。T12専用管理|
|0001/11.1/AccountPolicy|T・専用|owner・世代・通常と復旧資格・nonce|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。10.3の次版|`8b22eee254` 対象外。T12汎用方式|
|0001/11.1/CryptoDecision|T・専用|chain・操作・世代・proposal・hash・roster・親・期間・発効・結果|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。決定内容固定|`8b22eee254` 対象外。T12専用管理|
|0001/11.1/SignatureJournal|T・専用|網・操作・世代・競合scope・票bytes・送信・lock|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。再編でも再署名しない|`8b22eee254` 対象外。T12専用管理|
|0001/11.1/循環禁止|T・専用|決定証明と署名前payloadを分離|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。証明を自己参照しない|`8b22eee254` 対象外。T12専用管理|
|0001/11.1/版|F・初期口座|suite・tag・DB・prehash・contextの再利用禁止|pq_account_command → pq_authority_change|212のownerと世代、同一行の逆適用|未登録・別owner|`fresh_launch_rejects_unknown_or_malformed_rows_and_inactive_carriers`。未割当方式を推定しない|`8b22eee254` 実装確認|
|0001/11.2/全用途|T・専用|登録・生成・受付・保存・cache・復元とPALW全役務・通信|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。単一停止値を全用途に拡大しない|`8b22eee254` 対象外。T12全用途更新専用|
|0001/11.2/cache|F・登録開始から|検証方式・domain・鍵・各世代・同値の認証context|register_falcon → evm_binding|212の口座・結合を順逆再生|結合世代・登録失敗|`permit_distinguishes_key_replacement_on_a_sibling_at_the_same_generation`。別親の成功を流用しない|`8b22eee254` 実装確認|
|0001/11.2/KEM|共通・TB1|新sessionだけ切替、元share・VSS・freeze資材保全|advance_transfer → Record::advance_common → Progress::run|元契約の保持中に別sessionへ上書きしない|再送確認を新しい解放にしない|`replayed_receiver_confirmation_cannot_release_a_second_record`。旧契約を付替えない|`0bbe7eb7af` 実装確認|
|0001/11.3/roster|T・専用|n=3f+1、f≥1、q=2f+1、事前固定、投票中変更不可|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。4席3・7席5、別席集合を足さない|`8b22eee254` 対象外。T12通常両署名|
|0001/11.3/票|T・専用|同一席の全署名・同一本文、世代・用途・網・矛盾を照合|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。旧署名・roster外・重複拒否|`8b22eee254` 対象外。T12通常両署名|
|0001/11.3/交代|T・専用|operator・席・独立鍵所持、競合scopeを世代固定|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。停止資格による更新と再署名禁止|`8b22eee254` 対象外。T12通常両署名|
|0001/11.3/決定|T・専用|証明・descriptor・契約・資源・DAAを一件化|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。NO・期限・前提・告知不足は未発効|`8b22eee254` 対象外。T12方式決議|
|0001/11.4/REGISTERED|T・専用|試験と元履歴だけ|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。登録・通常使用不可|`8b22eee254` 対象外。T12汎用状態|
|0001/11.4/ACTIVE|T・専用|登録・通常・移行・履歴|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。元条件で許可|`8b22eee254` 対象外。T12汎用状態|
|0001/11.4/DEPRECATED|T・専用|既存の指定用途と後継移行|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。新規登録なし、履歴保持|`8b22eee254` 対象外。T12汎用状態|
|0001/11.4/MIGRATION|T・専用|spend_untilと固定窓を照合|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。新規登録なし、履歴保持|`8b22eee254` 対象外。T12汎用状態|
|0001/11.4/FROZEN|T・専用|独立した事前資格と認証済み起点のみ|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。通常支出・登録不可|`8b22eee254` 対象外。T12汎用状態、Fは10.5.1|
|0001/11.4/RETIRED|T・専用|旧方式の新認可禁止、独立復旧は別規則|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。履歴用verifier保持|`8b22eee254` 対象外。T12汎用状態|
|0001/11.4/順序|T・専用|配布・登録・専用決定・発効・非推奨・廃止|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。自己認証・弱い方式選択禁止|`8b22eee254` 対象外。T12汎用状態|
|0001/11.4/時計|F・選択履歴|選択親・当該header DAA・merge受理順|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`canonical_order_includes_empty_groups_and_only_one_parent_coinbase`。virtualや到着時刻で再解釈しない|`83d78fe046` 実装確認|
|0001/11.4/告知|T・専用|最小告知、移行・支出・取消期限|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。遅延時ActivationWindowMissed、日程不変|`8b22eee254` 対象外。T12方式決議|
|0001/11.4/旧署名|F・選択履歴|旧義務は元suite・期限、停止後は保全停止|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`freeze_parent_and_boundary_are_rechecked_on_forward_and_reverse_edges`。履行名目の新規旧署名拒否|`83d78fe046` 実装確認|
|0001/11.5/旧停止|F・停止境界|LMCFRZ01はML停止専用|pq_freeze_delta → pq_normal_active|署名親と停止境界を原本再検査|凍結・変更拒否|`freeze_binds_the_roster_chain_generation_and_boundary`。後継証明に転用しない|`8b22eee254` 実装確認|
|0001/11.5/plan|T・専用|対象・用途・後継・事前roster・操作・上限・猶予・資格|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。未知方式や事後登録禁止|`8b22eee254` 対象外。T12 EmergencyFallbackPlan|
|0001/11.5/停止|V・票と適用|事前独立資格・固定rosterのq|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`isolated_seven_seat_v2_collects_both_quorums_and_reverses_atomic_apply`。対象の新規認可だけ停止|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5/後継|V・票と適用|別domain・停止ID・plan・前世代・後継・発効DAA|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`isolated_seven_seat_v2_collects_both_quorums_and_reverses_atomic_apply`。同じ票で停止と再開をしない|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5/所有者|V・所有者操作|ACTIVE後に本人の事前許可と所持|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`paid_owner_window_after_both_seven_seat_decisions`。BFTは新鍵を選べない|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5/再開|V・確定後|後継世代・鍵、旧停止維持|Writer::step → accept_isolated_successor_spend → reconcile_spends|支払のみ撤回可能|SuccessorReceipt・UTXO|`suffix_totals_keep_first_and_latest_and_drop_only_the_detached_spend`。旧署名の再開なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5/停止継続|F・停止境界|無許可、未登録、共通依存障害、q不足|pq_freeze_delta → pq_normal_active|署名親と停止境界を原本再検査|凍結・変更拒否|`three_enrolled_recovery_seats_can_only_halt_the_signed_branch_and_boundary`。任意差替え・AND条件緩和なし|`8b22eee254` 実装確認|
|0001/11.5/非常時|公開未採択|単署名限定、次の資格・費用・用途・監査済み復帰|隔離V2の許可を拡張しない|既存の状態と保全停止を維持|公開受付なし|未定義。隔離回帰を代用しない。平時ORや任意policy変更不可|`8b22eee254` 対象外。公開fallback未採択|
|0001/11.5/役務|T・専用|通信・TB1・Miner・G14・GC2・blockの事前独立資格|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。元選出・仕事・Ticket・DAG維持、別finalityなし|`8b22eee254` 対象外。T12限定搬送|
|0001/11.5/公開搬送|公開未採択|事前独立鍵・健全依存・参加者・有限枠・正規会計|隔離V2の許可を拡張しない|既存の状態と保全停止を維持|公開受付なし|未定義。隔離回帰を代用しない。全停止後復旧可能を主張しない|`8b22eee254` 対象外。公開費・搬送方式未採択|
|0001/11.5.1/同意|V・所有者操作|Terms::enrollの独立資格・取消・後継・正の待機・最大寿命|Writer::step → register_owner、stage_funds|Enroll時に同意と原資を同期記録、Resume時にmatch_enrollment|OwnerRead・資格欠落|`signed_recovery_rechecks_credentials_and_binds_settlement_to_the_selected_request`。事後登録・通知の認可利用拒否|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/申請|V・所有者操作|chain・owner・元世代・停止ID・policy・nonce・期限・所持|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`acceptance_boundaries_and_operation_binding`。誤った本文を拒否|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/時計|V・所有者操作|受理DAA+待機・最大寿命・重複|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`checked_wait_nonce_and_generation`。overflow・短期限を拒否|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/競合|V・所有者操作|申請nonce消費、通常支出と競合交換を停止|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`same_daa_cancellation_and_finalization_are_ordered`。未確定支出拒否|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/通知|V・所有者操作|OwnerHistory::take_notices、原位置と期限|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`paid_owner_window_after_both_seven_seat_decisions`。欠けた票・基準点では発行せず通知失敗は合意外|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力と③への同一選択点の通知|
|0001/11.5.1/確定|V・所有者操作|earliest以上・期限以下・未消費・元世代・健全性・所持|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`inclusive_window_and_fresh_credentials`。元申請の消費と一世代更新を一度だけ|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/取消|V・所有者操作|事前独立取消資格と申請ID|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`same_daa_cancellation_and_finalization_are_ordered`。確定後不可、旧資格を戻さない|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/失効|V・所有者操作|元期限超過と既消費nonce|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`expiry_preserves_consumed_nonce_without_a_cleanup_transaction`。古いnonce・旧方式を復活させない|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/再編|V・所有者操作|同DAAでも受理順、受理位置・待機・世代・nonceを一括撤回|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`reorg_with_or_without_the_request_is_not_timer_expiry`。別枝のタイマー継承なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/権限|V・所有者操作|事前資格・共通依存・支払者・後継状態を分離|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`paid_owner_window_after_both_seven_seat_decisions`。壊れた共通依存でsponsor不可|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.5.1/後継Falcon|公開未採択|確定後のFalcon再登録権限|隔離V2の許可を拡張しない|既存の状態と保全停止を維持|公開受付なし|未定義。隔離回帰を代用しない。native支出から推定不可|`8b22eee254` 対象外。公開再登録契約未採択|
|0001/11.6/費用V1|T・専用|第1入力32488B、以降空、通常16384B維持|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。署名・期限・容量を一括確認|`8b22eee254` 対象外。T12隔離V1をV2へ転用しない|
|0001/11.6/分割V1|T・専用|停止通常、後継は操作A、全票・費用・予約同一block|T12専用契約、Mainnetへ加えない|旧読取を保全、持越しなし|新規Genesisで不使用|対象外。T12回帰を流用しない。部分課金・別署名集合の同決議を拒否|`8b22eee254` 対象外。T12隔離V1維持|
|0001/11.6/支払者|V・所有者操作|障害前登録済み独立資格と正規資金|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`only_pre_enrolled_slh_can_authorize_the_fee_even_for_an_ml_spending_policy`。事前委任のない支出なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/入力|V・所有者操作|未拘束UTXO限定、bond・reserve・他人・旧方式混在不可|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`rejects_foreign_or_locked_funds_replays_and_invalid_fees`。本人以外の資金を使わない|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/出力|V・所有者操作|同owner釣銭と規定feeのみ|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`checks_parent_funds_registry_and_standard_change_without_legacy_witnesses`。第三者・任意call拒否|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/署名|V・所有者操作|網・genesis・操作・payload・世代・鍵・全入出力・fee上限・nonce・期限|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`detached_fee_covers_actual_transaction_including_payload_and_mass`。変更で不成立|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/許可|V・票と適用|固定plan列挙操作と費用資格、owner又はq証明|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`isolated_v2_native_acceptance_only_allows_valid_frames_and_preserves_rbf`。署名省略なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/原子性|V・票と適用|UTXO・支払nonce・状態・手数料を一括反映|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`damaged_payment_or_vote_refuses_restore_and_leaves_both_views_unchanged`。失敗時は無課金、undoも一括|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/予約|V・票と適用|標準byte・Mass・検証上限、復旧予約|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`four_and_seven_seat_recovery_share_the_real_block_mass_limit`。過大・不足を拒否|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/冪等|V・票と適用|同一payload・決議と再送|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`decision_cannot_replace_a_paid_seat_even_at_same_nonce`。二重実行・課金なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/釣銭|V・確定後|後継資格でのみ未拘束釣銭を使用|Writer::step → accept_isolated_successor_spend → reconcile_spends|支払のみ撤回可能|SuccessorReceipt・UTXO|`spend_checkpoint_requires_exact_verified_id_inputs_outputs_and_fee`。支出だけ撤回可|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/事前資金|V・所有者操作|wallet・委員の通常原資と各段階の搬送見積|Writer::step → accept_isolated_owner_window → Ledger::apply|resume_owner、attach_owner・detach_owner|OwnerRead・資格欠落|`paid_owner_window_after_both_seven_seat_decisions`。EVMのみなら停止、mint・担保流用なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力と③原資準備、①4台確認|
|0001/11.6/票V2|V・票と適用|保留票と搬送費を同時確定|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`expired_pending_vote_keeps_its_paid_change_and_does_not_reopen_nonce`。失効しても費用を返さない|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/適用V2|V・票と適用|選択枝上のq席・予約・適用費と決議|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`isolated_seven_seat_v2_collects_both_quorums_and_reverses_atomic_apply`。別枝票の合算不可、票だけで権限を変えない|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.6/撤回V2|V・票と適用|元収録逆順に費用・予約・票・適用を復元|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`isolated_seven_seat_v2_collects_both_quorums_and_reverses_atomic_apply`。正逆索引不整合は保留又は拒否|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.7/測定|共通・資源|q席全署名、時間・鍵・DB・IBD・message・gas・Mass|資源予約 → 原本確認 → 反映|署名原本・入力予約を再照合|保留・再捕捉|`four_and_seven_seat_recovery_share_the_real_block_mass_limit`。4席q3両署名103257B、収容確認前に発効しない|`8b22eee254` 接続待ち。①④公開資源表と実測|
|0001/11.7/分割|V・票と適用|全署名取得後に一決定|Writer::step → accept_isolated_recovery_v2 → Effect::apply|replay_committee、元有償差分と逆索引|票・認可・費用不一致|`isolated_seven_seat_v2_collects_both_quorums_and_reverses_atomic_apply`。閾値低下・検査省略・上限拡大なし|`0e0bdee4ef・6414beb597` 接続待ち。独立認証済みの選択入力|
|0001/11.7/失敗|F・支出切替|方式別費用、EVM内失敗gasと不正native無課金を区別|register_for_profile → register_versioned_verify、recovery_preflight → accept_isolated_recovery_v2|EVMは実消費gasを記録。不正nativeは有償差分を作らない|失敗時もF003費用を先取り。gas不足はPrecompileOOG|`failed_f003_call_pays_before_checking_the_witness`、`protected_calls_use_runtime_hash_and_pq_asset_rules`。不正入力の境界とSLH価格|`①37f6e9dfac・②ad2d1dc6db` 実装確認。未確定の合意資源表は別行|
|0001/11.7/識別|共通・ネイティブ|hash・KEM・AEAD・commitment別版、元データ再計算|tb1-channel::context → progress、Params::utxo_commitment_scheme_at → multiset_for_utxo_view_v2|通信の方向・phaseと原契約、UTXO原本・差分から再計算|元データなしに別方式へ付替え不可。用途外の資格は与えない|`context_encoding_binds_direction_phase_and_field_count`、`utxo_commitment_v2_is_not_armed_or_retimed_by_the_palw_sweep`。旧署名条件を保全|`①37f6e9dfac` 実装確認。旧アドレス・Genesis・経済・DAGの暗黙切替なし|
|0001/11.7.1/資源| T13採択・未発効 |鍵・署名・作業量・AND・txとblock総量、内部失敗も計上|native_static・palw::price・evm_quote → Block::reserve、選択順は check_selected_auth → reserve_member|元の規則IDと期限で再生。費用やcacheで緩和しない|発効前に版付き総枠・超過処理を固定|`signed_triples_include_static_work_and_suballocate_f003`・`metered_header_needs_one_matching_review_and_separate_domain`・`physical_ballots_and_opposing_evidence_count_each_signature_once`| `②bbee995e32・bcc3238c5c・c569d81e92` 実装確認（da7cadf7ec、未発効。実測は別判定）。[§11.7.2](../rfc/0001-principles-and-governance.md#t13-auth-budget)の全認可入口で回数・バイト・作業量を合算。[R03 の追補](t13-implementation-finish92-handoff.md#handoff146) d1a92061f0 a66bc2d43a 092ac1ecf2 313bc90c7e。[R03 の147追補](t13-implementation-finish92-handoff.md#handoff147) 4311615743 e213fb72e5 c1f8d72d22 1e41679ef1 fd1b770f9b。[R03 の148追補](t13-implementation-finish92-handoff.md#handoff148) 3687aaa7f6。[R03 の149追補](t13-implementation-finish92-handoff.md#handoff149) 2747c1ac19。[R03 の150追補](t13-implementation-finish92-handoff.md#handoff150) 8a61672018。[R03 の151追補](t13-implementation-finish92-handoff.md#handoff151) 14c0d45ee4。[R03 の152追補](t13-implementation-finish92-handoff.md#handoff152) cb0b0d3a83。[R03 の153追補](t13-implementation-finish92-handoff.md#handoff153) ebb74bebf3。[R03 の154追補](t13-implementation-finish92-handoff.md#handoff154) aa8e3ede11。[R03 の155追補](t13-implementation-finish92-handoff.md#handoff155) a1f93c3f5a b288e91dc7。[R03 の156追補](t13-implementation-finish92-handoff.md#handoff156) a80adf6d05。[R03 の157追補](t13-implementation-finish92-handoff.md#handoff157) dc6fd07a6f。[R03 の158追補](t13-implementation-finish92-handoff.md#handoff158) 291f59e792。[R03 の159追補](t13-implementation-finish92-handoff.md#handoff159) 6130e69749。[R03 の160追補](t13-implementation-finish92-handoff.md#handoff160) 3116058bf0。[R03 の161追補](t13-implementation-finish92-handoff.md#handoff161) 8b1d776174。[R03 の162追補](t13-implementation-finish92-handoff.md#handoff162) 573d49f847。[R03 の163追補](t13-implementation-finish92-handoff.md#handoff163) 5f1c611b52。[R03 の167追補](t13-implementation-finish92-handoff.md#handoff167) a03412955d c7edb73bd5 3fcdf0f9e5。[R03 の168追補](t13-implementation-finish92-handoff.md#handoff168) a290dcc6c8 b3b09cb65e ee50e8d05a。[R03 の169追補](t13-implementation-finish92-handoff.md#handoff169) e9ff87ba04。[R03 の170追補](t13-implementation-finish92-handoff.md#handoff170) 106808e543。[R03 の171追補](t13-implementation-finish92-handoff.md#handoff171) 9a1d6ebd72 f8df532319。[R03 の172追補](t13-implementation-finish92-handoff.md#handoff172) f52a67f8dc。[R03 の173追補](t13-implementation-finish92-handoff.md#handoff173) bcd113cf0c。[R03 の174追補](t13-implementation-finish92-handoff.md#handoff174) 42c34eaf59。[R03 の175追補](t13-implementation-finish92-handoff.md#handoff175) 932f0a4f81。[R03 の176追補](t13-implementation-finish92-handoff.md#handoff176) cf8f74c761 d7c0165629 b8fc51d70c。[R03 の177追補](t13-implementation-finish92-handoff.md#handoff177) c6849e50a8。[R03 の178追補](t13-implementation-finish92-handoff.md#handoff178) bf2034a33d。[R03 の179追補](t13-implementation-finish92-handoff.md#handoff179) 2384dd1bbb。[R03 の180追補](t13-implementation-finish92-handoff.md#handoff180) fa035f911d。[R03 の181追補](t13-implementation-finish92-handoff.md#handoff181) 0497a1afcc。[R03 の182追補](t13-implementation-finish92-handoff.md#handoff182) 002f2e5a8e。[R03 の183追補](t13-implementation-finish92-handoff.md#handoff183) 90343f3f4e。[R03 の184追補](t13-implementation-finish92-handoff.md#handoff184) 8da65d8fdd。[R03 の185追補](t13-implementation-finish92-handoff.md#handoff185) 2fc4c50514。[R03 の186追補](t13-implementation-finish92-handoff.md#handoff186) dc8bcff5f0。[R03 の187追補](t13-implementation-finish92-handoff.md#handoff187) 2f9b5f582c。[R03 の188追補](t13-implementation-finish92-handoff.md#handoff188) fae497468c。[R03 の189追補](t13-implementation-finish92-handoff.md#handoff189) da7cadf7ec |
|0001/11.7.1/先取り| T13採択・未発効 |静的分は割当前、動的分は実行前、料金とcacheで緩和しない|check_selected_auth、check_metered_call → sign_metered_call、Work::selected → register_versioned_verify → charge → before_return → finish|元の受付順で実行、trace・再生でも同じ費用を課す|局所の負荷拒否と有償検証の上限を分離|`caught_second_f003_reverts_root_storage_and_logs_but_keeps_nonce_and_gas`・`omitted_limits_preserve_legacy_review_but_explicit_zero_is_a_separate_intent`・`merged_accounts_panel_and_evm_replay_the_same_physical_prefix`| `②bbee995e32・4e19a9bf17・bcc3238c5c・c569d81e92` 実装確認（da7cadf7ec、未発効。実測は別判定）。[§11.7.2](../rfc/0001-principles-and-governance.md#t13-auth-budget)の失敗・キャッシュ・再生時にも同じ上限を適用。[R04 の追補](t13-implementation-finish92-handoff.md#handoff146) d1a92061f0 a66bc2d43a 092ac1ecf2 313bc90c7e。[R04 の147追補](t13-implementation-finish92-handoff.md#handoff147) 4311615743 e213fb72e5 c1f8d72d22 1e41679ef1 fd1b770f9b。[R04 の148追補](t13-implementation-finish92-handoff.md#handoff148) 3687aaa7f6。[R04 の149追補](t13-implementation-finish92-handoff.md#handoff149) 2747c1ac19。[R04 の150追補](t13-implementation-finish92-handoff.md#handoff150) 8a61672018。[R04 の151追補](t13-implementation-finish92-handoff.md#handoff151) 14c0d45ee4。[R04 の152追補](t13-implementation-finish92-handoff.md#handoff152) cb0b0d3a83。[R04 の153追補](t13-implementation-finish92-handoff.md#handoff153) ebb74bebf3。[R04 の154追補](t13-implementation-finish92-handoff.md#handoff154) aa8e3ede11。[R04 の155追補](t13-implementation-finish92-handoff.md#handoff155) a1f93c3f5a b288e91dc7。[R04 の156追補](t13-implementation-finish92-handoff.md#handoff156) a80adf6d05。[R04 の157追補](t13-implementation-finish92-handoff.md#handoff157) dc6fd07a6f。[R04 の158追補](t13-implementation-finish92-handoff.md#handoff158) 291f59e792。[R04 の159追補](t13-implementation-finish92-handoff.md#handoff159) 6130e69749。[R04 の160追補](t13-implementation-finish92-handoff.md#handoff160) 3116058bf0。[R04 の161追補](t13-implementation-finish92-handoff.md#handoff161) 8b1d776174。[R04 の162追補](t13-implementation-finish92-handoff.md#handoff162) 573d49f847。[R04 の163追補](t13-implementation-finish92-handoff.md#handoff163) 5f1c611b52。[R04 の167追補](t13-implementation-finish92-handoff.md#handoff167) a03412955d c7edb73bd5 3fcdf0f9e5。[R04 の168追補](t13-implementation-finish92-handoff.md#handoff168) a290dcc6c8 b3b09cb65e ee50e8d05a。[R04 の169追補](t13-implementation-finish92-handoff.md#handoff169) e9ff87ba04。[R04 の170追補](t13-implementation-finish92-handoff.md#handoff170) 106808e543。[R04 の171追補](t13-implementation-finish92-handoff.md#handoff171) 9a1d6ebd72 f8df532319。[R04 の172追補](t13-implementation-finish92-handoff.md#handoff172) f52a67f8dc。[R04 の173追補](t13-implementation-finish92-handoff.md#handoff173) bcd113cf0c。[R04 の174追補](t13-implementation-finish92-handoff.md#handoff174) 42c34eaf59。[R04 の175追補](t13-implementation-finish92-handoff.md#handoff175) 932f0a4f81。[R04 の176追補](t13-implementation-finish92-handoff.md#handoff176) cf8f74c761 d7c0165629 b8fc51d70c。[R04 の177追補](t13-implementation-finish92-handoff.md#handoff177) c6849e50a8。[R04 の178追補](t13-implementation-finish92-handoff.md#handoff178) bf2034a33d。[R04 の179追補](t13-implementation-finish92-handoff.md#handoff179) 2384dd1bbb。[R04 の180追補](t13-implementation-finish92-handoff.md#handoff180) fa035f911d。[R04 の181追補](t13-implementation-finish92-handoff.md#handoff181) 0497a1afcc。[R04 の182追補](t13-implementation-finish92-handoff.md#handoff182) 002f2e5a8e。[R04 の183追補](t13-implementation-finish92-handoff.md#handoff183) 90343f3f4e。[R04 の184追補](t13-implementation-finish92-handoff.md#handoff184) 8da65d8fdd。[R04 の185追補](t13-implementation-finish92-handoff.md#handoff185) 2fc4c50514。[R04 の186追補](t13-implementation-finish92-handoff.md#handoff186) dc8bcff5f0。[R04 の187追補](t13-implementation-finish92-handoff.md#handoff187) 2f9b5f582c。[R04 の188追補](t13-implementation-finish92-handoff.md#handoff188) fae497468c。[R04 の189追補](t13-implementation-finish92-handoff.md#handoff189) da7cadf7ec |
|0001/11.7.1/前段|F・支出切替|未知suite・形式・件数・重複・失効の軽量検査|decode_profile_candidate → authorize|親の登録・実行nonceを再照合|呼出者・期限・不認可|`registered_call_cutover_and_external_verification`。過長・未知・期限超過拒否|`8b22eee254` 実装確認|
|0001/11.7.1/地域負荷|共通・資源|送信元別・全体検証・queue・並列数|checked_pq_admission → pq_work::Work::begin → current_pq_duplicate → admit_pq_tx_info|同一managerでRPCと転送を共有。検証・挿入終了で枠を返す。保留と有効期限は変更しない|StateUnavailableは再試行。既知・同一認可の原本のみDuplicate|`busy_pq_sender_is_retryable_without_touching_selected_pending`、`sender_and_global_work_are_reserved_before_checks_and_released_on_error`。同一sender・全体の競合と解放|`②3442356d97` 実装確認。ローカル負荷を合意の無効理由にしない|
|0001/11.8/保存|F・再起動|口座世代・規則・決定・code・nonce・原資を同一時点で再検査|check_pq_restored_state → check_fresh_registry|Genesis・domain・元の選択点|不一致なら昇格拒否|`first_launch_restore_follows_installed_rules_and_preserves_t12_boundary`。欠落・未知を現在値で補完しない|`83d78fe046` 実装確認|
|0001/11.8/同期|F・選択履歴|Archival・Prunedの受理順とroot|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`staging_rejects_a_different_branch_even_with_the_same_inner_root`。不完全stagingを昇格しない|`83d78fe046` 実装確認|
|0001/11.8/中断|F・選択履歴|同一tip・root・取込世代・公表世代のみ再開|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`cold_replay_resumes_only_verified_edges_and_drops_mixed_generation`。入替えで途中結果破棄|`83d78fe046` 実装確認|
|0001/11.8/署名履歴|共通・資源|署名・曝露・二重署名lockは可逆台帳から分離|handover_votes::local_vote → 送信前の選択位置再確認|署名原本を残して再開|別枝の相反署名を作らない|`transition_after_signing_preserves_the_only_original_before_relay_and_resumes_without_resigning`。再編やDB復元で消さない|`①c465013d89` 接続待ち。①の交代票。③を含む全writerの原本管理を統合|
|0001/11.8/旧検証|F・選択履歴|旧verifierを元履歴だけに限定|historical_fold_v1 → check_falcon_history|認証済み差分と全受理原本の再判定|欠損保留・枝違い拒否|`fresh_falcon_cannot_use_direct_emergency_rotation_after_activation`。旧認可への自動復帰不可|`83d78fe046` 実装確認|
|0001/11.8/信頼起点|T13採択・未発効|独立固定・取得・連続した更新・異議停止|audit_with_adoption → trust::stage / install_issuer → sign_leaf・signing_permit|VERIFIED管理batch・独立保全先・同一ownerの読取復元|gc2_sync_status_v1 の trustAnchor と確定表示、登録済み署名者と送出の保留|`retained_manifest_chain_rejects_missing_or_replaced_predecessor` 等。§11.8.1追補参照|`d25e607eef・fad0452e81・dfa73c54a9・dd7f485a83` 実装残。検証可能な別ホスト通知と同じ選択履歴の復帰照合を追加。資料未接続の署名者・全原因解消・既払と復帰実行・全同期方式は残る。公開未発効。[R05 の追補](t13-implementation-finish92-handoff.md#handoff146) e57975f746 07b2b2fc59。[R05 の147追補](t13-implementation-finish92-handoff.md#handoff147) aebe46f7fa 34162a7eb5。[R05 の148追補](t13-implementation-finish92-handoff.md#handoff148) e809466cd8 90cf85b633。[R05 の149追補](t13-implementation-finish92-handoff.md#handoff149) b2513c7315 9e777d9c93。[R05 の150追補](t13-implementation-finish92-handoff.md#handoff150) 4721025af1。[R05 の151追補](t13-implementation-finish92-handoff.md#handoff151) 0dd01ac0d1。[R05 の152追補](t13-implementation-finish92-handoff.md#handoff152) 1a29d431fc。[R05 の153追補](t13-implementation-finish92-handoff.md#handoff153) fc46b3defc。[R05 の154追補](t13-implementation-finish92-handoff.md#handoff154) 5670661971。[R05 の155追補](t13-implementation-finish92-handoff.md#handoff155) 8dd4f31478。[R05 の156追補](t13-implementation-finish92-handoff.md#handoff156) 645c3db689 7d4e3d2535。[R05 の157追補](t13-implementation-finish92-handoff.md#handoff157) 26e44087d7。[R05 の158追補](t13-implementation-finish92-handoff.md#handoff158) 799167e292。[R05 の159追補](t13-implementation-finish92-handoff.md#handoff159) b6f84a67c4。[R05 の160追補](t13-implementation-finish92-handoff.md#handoff160) 100ed8b138。[R05 の161追補](t13-implementation-finish92-handoff.md#handoff161) 8c731207e2。[R05 の162追補](t13-implementation-finish92-handoff.md#handoff162) 083550a90e 119e0e606d。[R05 の163追補](t13-implementation-finish92-handoff.md#handoff163) 00fd8d2c6b。[R05 の167追補](t13-implementation-finish92-handoff.md#handoff167) 200a8c53fd 3fcdf0f9e5。[R05 の168追補](t13-implementation-finish92-handoff.md#handoff168) 566a7660ac b124b89887。[R05 の169追補](t13-implementation-finish92-handoff.md#handoff169) 65954c1871。[R05 の170追補](t13-implementation-finish92-handoff.md#handoff170) 451f87c018。[R05 の171追補](t13-implementation-finish92-handoff.md#handoff171) 1116f48394。[R05 の172追補](t13-implementation-finish92-handoff.md#handoff172) dae55c41db。[R05 の173追補](t13-implementation-finish92-handoff.md#handoff173) 5ad021b9a9。[R05 の174追補](t13-implementation-finish92-handoff.md#handoff174) e6f0e45294。[R05 の175追補](t13-implementation-finish92-handoff.md#handoff175) 5ee3b694a8。[R05 の176追補](t13-implementation-finish92-handoff.md#handoff176) c9d22554ad。[R05 の177追補](t13-implementation-finish92-handoff.md#handoff177) 769867bae0。[R05 の178追補](t13-implementation-finish92-handoff.md#handoff178) 63a0c9d61e。[R05 の179追補](t13-implementation-finish92-handoff.md#handoff179) 9272dd1034。[R05 の180追補](t13-implementation-finish92-handoff.md#handoff180) dfce1c21e8。[R05 の181追補](t13-implementation-finish92-handoff.md#handoff181) 790639affa。[R05 の182追補](t13-implementation-finish92-handoff.md#handoff182) a8e4af20fb。[R05 の183追補](t13-implementation-finish92-handoff.md#handoff183) 57118afcef。[R05 の184追補](t13-implementation-finish92-handoff.md#handoff184) 241809cf01。[R05 の185追補](t13-implementation-finish92-handoff.md#handoff185) c0cfc35023。[R05 の186追補](t13-implementation-finish92-handoff.md#handoff186) 55bcfc03bb。[R05 の187追補](t13-implementation-finish92-handoff.md#handoff187) 553f183a9a。[R05 の188追補](t13-implementation-finish92-handoff.md#handoff188) c7cbe966b8。[R05 の189追補](t13-implementation-finish92-handoff.md#handoff189) de63b706d6 8c86093d87 c983120619。[R05 の190追補](t13-implementation-finish92-handoff.md#handoff190) 83d2e0cd15。[R05 の191追補](t13-implementation-finish92-handoff.md#handoff191) 2439d9284c。[R05 の192追補](t13-implementation-finish92-handoff.md#handoff192) c817f07ff8。[R05 の193追補](t13-implementation-finish92-handoff.md#handoff193) 98bf8c9306。[R05 の194追補](t13-implementation-finish92-handoff.md#handoff194) c9add75a2a。[R05 の195追補](t13-implementation-finish92-handoff.md#handoff195) f9f1ff7790。[R05 の196追補](t13-implementation-finish92-handoff.md#handoff196) 962d2314f1。[R05 の197追補](t13-implementation-finish92-handoff.md#handoff197) 60e437e98b。[R05 の198追補](t13-implementation-finish92-handoff.md#handoff198) c209e4e823。[R05 の199追補](t13-implementation-finish92-handoff.md#handoff199) 31961e1e12。[R05 の200追補](t13-implementation-finish92-handoff.md#handoff200) 4033886c12。[R05 の201追補](t13-implementation-finish92-handoff.md#handoff201) c93eabc257。[R05 の202追補](t13-implementation-finish92-handoff.md#handoff202) 1b0ed32003。[R05 の203追補](t13-implementation-finish92-handoff.md#handoff203) 722ddb29d3。[R05 の204追補](t13-implementation-finish92-handoff.md#handoff204) 2a7ec2733e。[R05 の205追補](t13-implementation-finish92-handoff.md#handoff205) d097d6ac8d。[R05 の206追補](t13-implementation-finish92-handoff.md#handoff206) 9f0d2af668。[R05 の207追補](t13-implementation-finish92-handoff.md#handoff207) d84daf284c。[R05 の208追補](t13-implementation-finish92-handoff.md#handoff208) 5763632421。[R05 の209追補](t13-implementation-finish92-handoff.md#handoff209) d44300a2cc。[R05 の210追補](t13-implementation-finish92-handoff.md#handoff210) 4b09598f23。[R05 の211追補](t13-implementation-finish92-handoff.md#handoff211) b5fc09eac6。[R05 の212追補](t13-implementation-finish92-handoff.md#handoff212) b579ba1e7f。[R05 の213追補](t13-implementation-finish92-handoff.md#handoff213) 8adf76cce2。[R05 の214追補](t13-implementation-finish92-handoff.md#handoff214) 68958ffdb7。[R05 の215追補](t13-implementation-finish92-handoff.md#handoff215) 531375e10e |
|0001/11.8/独立原本|公開未採択|隔離原本を無認証peerで補わない|隔離V2の許可を拡張しない|既存の状態と保全停止を維持|公開受付なし|未定義。隔離回帰を代用しない。ローカル複製と広域配布を区別|`8b22eee254` 対象外。独立復旧原本の公開配布未採択|
|0001/並列/独立|共通・資源|選択親・世代・契約・権限・共有予算・期限・市場順|pending_pass → signed_intake_current・prepared_room → Ledger → venue::independent::rebuild|未資金グループと独立した実行可能な手番を維持|同じ手番を再使用しない|`idle_group_can_advance_but_never_repeat_or_starve_a_funded_job_turn`。独立仕事を止めず競合は正規順で確定、`six_independent_paid_holders_continue_across_partial_failure_and_recovery`|`①da1662db13・③69ae8ea45f` 実装確認。独立Jobと正規市場順を同じ候補で照合。実負荷は別行|
|0001/並列/実行|共通・資源|通信別期限・再試行・共有ロック外計算・送信前再照合|gateway_delivery::fanout・PublicRead::select → reserve_funded_send・submit_selected_claim → submit_connected|送信journal同期後も選択状態を再検査|更新中は前の結果を捨てる|`an_epoch_start_is_rechecked_after_the_send_journal_sync`。古い結果を捨て不明原資を保護、`predebited_claim_members_share_one_reservation_across_an_interrupted_publication`|`7f852aa2af・①da1662db13・③69ae8ea45f` 実装確認。通信別期限と署名済み再送、共有原資の直列化。継続比較は別行|
|0001/並列/負荷|共通・資源|CPU・メモリ・通信・DB・接続・queue、処理別上限と優先枠|palw_round_producer::import::ImportEpoch::capture → confirm|書込み中のslotを再利用しない|同じ親への再取込でも未署名処理を破棄|`same_parent_import_discards_unsigned_work_and_never_reopens_a_writing_slot`。新規流入の制御、期限順の進行と処理統合、混雑で無効にしない|`①c465013d89` 接続待ち。①の取込競合のみ。④と同一機器・逐次基準での負荷計測が必要|
|0001/並列/復元|共通・資源|既存義務・再開位置・署名・予約、前任・q・反証・成熟・順序|award::watch::watch_reward → resume・next → inspect_reward_at|追記・空ページ・末尾折返しでも回転を維持|特定候補を連続して優先しない|`reward_rotation_survives_restart_empty_pages_append_and_wrap`。再編・IBDで二重計上や署名なし|`①57846b33b7` 実装確認。同じJob・選択世代で受賞、成熟と履歴の撤回を照合。負荷と連続性は検証待ち|

## 比較したコードと接続条件

① `57846b33b7341e5c2086e8254ec5e6cda3150ad3` に② `c3cf0b9b6b`、③ `dcab64a1d5`、④ `ebb6583633` が含まれる。同一ツリーの呼出しと回帰を再照合。以下の別枝記録は比較時の版を示す。更新対象の判定は表と次節を優先する。

- [原本の実行](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/execution.rs) と [監査側](../../misaka/palw/remote/src/tb1_exposure/exec_input/registered_audit.rs) が `verify_registered_frame` を共用。`local_replay_key_v1` は別の元契約・Claim・入力・四Rootで再使用を許さず、`next_pair` は待ち処理より前にcacheを破棄する。生成者のCLI送出までを確認。Studioと選外監視者の操作は別判定。
- [Genesis履歴](../../consensus/core/src/palw_state_v2/canonical_ccu/genesis.rs) の `check_genesis_work_history` → `check_genesis_market_history` → `check_autonomous_model_history` で元の市場・追加YES・停止IDを照合。登録時にGenesisの市場免除や追加モデルの係数差を設けない。`palw_state_v2.rs` の `minimal_review::check_parent` は適用前と撤回後の両方で呼ばれる。
- ①統合版 `consensus/core/src/config/params/t13.rs` は `shipped_network` → `approved()?.assemble()` → `check_base`、`validate_startup_registry`、`verify_ids`、`verify_shipped`、`pq_fence::mainnet::install`。最終paramsとscheduleを再照合する。`APPROVED=None` を維持。配布物・peer・DBと費用・署名の承認は別判定。
- [受賞読取](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award/watch.rs) は `inspect_reward_at` でJobとtip・世代を固定。`moe3_terminal_award` はGC2の原attemptと既存枠を区別し、`confirmation_quantity` は見込みを除く。回帰 `terminal_award_reauthenticates_contract_specific_consumption`、`projected_jobs_never_enter_selected_quantity_and_reorg_reopens_both_gaps`。ほかの保存復元は[0002〜0007](t13-recovery-closure-rows-02-07.md)に対応付けた。

① `5332e14bb749e89d35da58247b517c469b693295`（`c465013d89122c06fc21f8cac7d4dc2d827c6cf8` 以後は指示書のみ）、③ `56a8e0549e8809fcb7a64223532e28dff053c226`、④ `1196ed0017edec0ad73a8cbb0d89db23826517d1` をGitで静的に照合。③ `4a58421d825eeeaf4e5a2a0ad71bdc65a8a72f36` は①に含まれるが②への統合根拠にはしていない。④ `2337ba8b69246222993b456246aff8bee4b07f00` 以降の補足も以下に明記。表中の番号なしは②の短縮commit。実マージ・回帰実行は行っていない。

- ② `5a44b957cfffb9aca083090144bf2b711daf3d39`・`d73dfe7358613b24509c5328ce43a07e6218e0ea`・`0bbe7eb7af6c41c624f2c79fdc003ed316d6c28e` の累積で、`court_material_owed_v1` と `material_reorg_pinned`、`palw_retention::retire::recover`、`palw_panel::pin_retained_path` の照合を追った。公開要求・再編・読取中の参照を保持し、最後の参照が消えた後だけ廃棄する。共有した範囲は `shared_provider_file_v1` と `palw_material_provider_file::expand` で検証前に原bytesへ戻す。回帰は `range_reader_and_changed_ledger_veto_retirement_until_fresh_recheck`、`two_claims_release_only_the_last_link_after_appeal_and_reorg`、`shared_bytes_roundtrip_exactly_and_do_not_relax_cold_capacity`。
- ② `3f73ae7df2` の `retired_index::validate_snapshot` は失効したmodelとartifactの対応を調べる。④別枝の `check_autonomous_model_history` は同じ用途別YESと停止の原本を検査し、`minimal_review::check_parent` は適用前・撤回後の親を固定する。後者の回帰は `replayed_assignment_signature_and_approval_require_the_same_open_parent`。旧停止・未決の履歴は受付時の規則で一度だけ復元する必要がある。
- ②のTB1共通役務は `misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common.rs` から `misaka/palw/tb1-channel/src/progress.rs` の新セッションを開始。32Bの元乱数、ML-KEM-768、ML-DSA-87、AES-256-GCMと方向・phase・round・連番を照合した。再起動側は `custody_remains_bound_to_first_profile_after_restart_and_rollback`。④ `1196ed0017` の `check_public_origin` と `check_public_successor` は原任期と次任期の承認であり、通信認証だけから役務権限を与えない。
- ③別枝の `paid_registration` と `series_award_receipts` は `registered_execution::observe` へ候補の閉鎖DAAと既受理の別々の文脈を渡す。回帰は `matching_registry_does_not_substitute_for_the_original_execution_rule`。財布の `wallet/core/src/utxo/context/authority/checkpoint.rs` では `pq_recheck_separates_rotation_republication_missing_history_and_removal` で登録履歴・再告知・欠落の表示を区別した。公開情報から隔離復旧に必要な複数時点の認証済み資料を生成できない。
- ④別枝の公開設定拒否は `public_profiles_refuse_drill_inputs_before_any_release_or_key_access`。② `5493c1c009` と④ `1196ed0017` では `consensus/src/consensus/services.rs` の `with_fresh_falcon` と `processor/palw_historical_state_v1/falcon.rs` のprofile選択に競合があった。② `4b31ddd968` が旧T12除外と `wallet::reader_launch` を両入口の共通条件にし、④ `1a7d318a32` が重複する2箇所の変更を撤回。未承認のFalcon設定を拒否し、有償Devnetと承認済みGenesis規則を区別する。設定のない旧契約でFalcon行を補完しない。
- ② `84ccdeb9918bb512afcad240ddbe50f9ebf46aca` について `git merge-tree --write-tree --name-only` は① `5332e14bb7` に対し `44d371755a29145a845c53881f758f433fd99b33`、④ `93ed839b9adf76053b1f9e9b6ecb1665ca1c86ec` に対し `f98c88ac3222b69e27095dae5d8a5aeb2745c176` で両方競合なし。後者の仮ツリーで `reader_launch` が `uses_genesis_contract()` と承認表を使うことを照合。③ `dcab64a1d5` と④ `93ed839b9a` はCLI `Review::first_launch` に前者の `first_launch_matches` と後者の `uses_genesis_contract` が共存するが、他の送達・POSITION・観測等のファイルに競合あり。③の `first_account_requires_the_installed_launch_and_excludes_a_relabelled_migration` を統合時に確認する。
- [選択状態の読取](../../consensus/src/consensus/mod.rs) の `pq_evm_pool_view(owners: &[(BlockHash, [u8; 20])])` は `pq_publication` 前後の世代・取込epoch・tip・DAAを固定し、`Freeze::normal_active` と `evm_binding` を元に `pool::View.contexts` へ所有者順の `Option<SpendContext>` を渡す。同世代別鍵での `permit_distinguishes_key_replacement_on_a_sibling_at_the_same_generation` と、有効期限等号・停止時の `permit_tracks_cut_freeze_genesis_and_inclusive_expiry` は②で確認。①でのnonce取得と一時保留は次節を参照。
- ② `84ccdeb991` の `write_vesting_row_at_final` → `checked_unmoved_rewards` はClaimが残れば確定DAA・producer bond・class・実行root・escrowを照合し、既に退役していれば保存済みの支払先を維持する。現時点のbondから宛先を再導出しない。配分元本を超える買戻し額とEXEC別枠との確定時点不一致を拒否。未払い・支払queueの片側保有は `reporter_award_survives_queue_transition_on_exactly_one_side` も参照。

## 0001/10.5/事前上限　支出と元の受付順

① `57846b33b7` と② `4d4d957360e7ff202dfced3865ea550d385f8196` の `git merge-tree --write-tree --name-only` は競合なし。仮ツリー `fc518ce7e5a659663b32733f9e766280d3393509` 上で以下を照合した。実マージ・検証は行っていない。

1. [flow_context.rs](../../protocol/flows/src/flow_context.rs) の `submit_selected_evm_transaction(raw: Vec<u8>, rpc: bool)` は発効後の `claimed_binding` と `pq_evm_pool_view(&[binding])` で選択世代の `pool::View` と `SpendContext` を取得。RPCと `v8/txrelay_evm.rs::receive_transactions` の両方が [manager.rs](../../mining/src/manager.rs) の `submit_pq_evm_transaction` へ進む。
2. ② `9190f7b388` の `checked_pq_admission(api, view, raw, context, known: Option<(u64,u128)>, verify)` は `Permit::for_context` と `claimed_nonce_and_deadline` を先に検査。RPCは既知のnonce、P2Pはsenderの `get_evm_flat_account_at_head` または `get_evm_account_states` を使用。`nonce_refusal` が過去・gap等号以上なら `admit_pq_tx_info` 前に拒否する。P2PにRPCの残高判定を追加しない。DAAと `pq_evm_pool_current(view)` を取得前後・検証後に確認し、世代切替・取得失敗は `StateUnavailable` として保留する。
3. 無状態の [本文](../../misaka/evm/core/src/tx.rs) は `check_pq_payload` → `checked_priority_fee` → `verify_at(raw, genesis, chain, daa, limit, falcon)`。長さ・正規形・suite・符号化・期限を検査し、現在のsinkのnonceを履歴へ適用しない。`processor/evm.rs` は元の親とDAAから `pq_execution_authority` を取得する。
4. ② `4d4d957360` の [実行](../../misaka/evm/core/src/executor.rs) と [trace](../../misaka/evm/core/src/trace.rs) が `decode_selected_candidate(db: &CacheDB<EmptyDB>, raw, pq, chain_id, daa)` を共用。同一block内の順序で、直前までにcommitしたnonceを検証前に比較する。期限切れは無効。認可に失敗した本文はclass 1で、署名検証を経た不一致だけがclass 2。V1の宣言gasのprefixとV2の残gas・重複の順を維持。実行revert後のnonceを次候補に引継ぎ、skipでreceipt・消費gas・nonceを増やさない。
5. `ctl.rs` → `validate_falcon_staging_v1`、`moe3_maturity_restore` → `check_falcon_suffix_v1`、`resume` → `check_falcon_edge_v1` で元世代の権限とundo/redoを検査。統合後に表中の2回帰と `stale_publication_and_lookup_failure_preserve_queue_until_branch_is_known`、`gas_pool_v2_class2_skip_consumes_no_pool`、`gas_pool_v2_accepts_the_run_v1_strict_prefix_skips`、`class2_skips_leave_no_trace`、`cold_replay_resumes_only_verified_edges_and_drops_mixed_generation` を実行し、同じ親の再取込・逆順・重複・revert・失効・再提出とroot・gas・receiptを照合する。

## 統合81の追加照合

① `37f6e9dfac9e06735718e27843e000644ae39874` と② `ad2d1dc6db3e90f13914c65327ccd8ace71e57bd` の仮ツリー `5c913d6386864ebebe07ce20ca214cb793278e5a` で競合なし。送出・キューは①を維持した。以下は静的確認のみ。

- §9　`Params::network_name`・`prefix`・`default_p2p_port` は元のNetworkIdを使用。[起動](../../kaspad/src/daemon.rs) は `network.to_prefixed()` 配下のDB・Panelを選択し、明示peerと設定済みDNSを区別する。既定portが同じ網でも `handshake_rule_ids_verdict_v1` がGenesis・params・互換identityを照合。[保存](../../consensus/src/consensus/factory/mainnet_history.rs) は過去のcutと関係DBを再確認し、`malformed_length_foreign_genesis_and_absent_history_have_distinct_errors` と `management_cold_reopen_preserves_the_original_history_and_archival_mode` で欠落・異網・保存形式を区別。RPCの `model/header.rs` は `store!`・`load!`、gRPCの通常とoptionalは `Hash64::from_str` で幅を維持。③の全SDKは別途確認。
- §§10.2・11.7　Genesisの `verify_outputs` は同じDAAの `recomputed` とUTXO・Merkle・headerを比較。[選択枝](../../consensus/src/pipeline/virtual_processor/processor/utxo_commitment_v2.rs) は `LegacyV1`・`Shake256V2` を受理headerの明示cutだけで選ぶ。両方向で未消費行と差分を使い、元方式のcommitmentも再計算。Prunedは `import_commitment` と保存後の再走査で同じheaderを照合。`approved_order_fixes_fee_outputs_and_reconstruction_uses_the_header_scheme` と `utxo_commitment_v2_rehashes_old_unspent_rows_and_composed_reorg_views`。TB1は `common_channel_authenticates_only_the_common_duty_domain` と `replayed_receiver_confirmation_cannot_release_a_second_record` で旧原本と異なる用途・連番を拒否。
- §11.7　[有償の内部検証](../../misaka/evm/core/src/mldsa_verify.rs) は有効なEVM取引内の不正な署名にも、F003の規定費用またはSLH設定費用との最大値を検証前に課す。`simulate_call_with_authority`・実行・traceが同じhandlerを使用。外側の認可不成立と区別。nativeでは `recovery_preflight` は支払の承認を返さず、原本・入力・予約の照合後だけ効果を適用。`unreserved_buy_does_not_spend_inputs_collect_fees_or_contribute_to_the_multiset` と `paid_owner_window_after_both_seven_seat_decisions` は不成立時の原資を保護。
- §11.7.1　② `3442356d979bd324319399c351b7f2aae034568d` の [検証枠](../../mining/src/manager/pq_work.rs) は送信者別に同時1件、全体は利用可能CPU数と既存pool件数上限の小さい方。ML・SLH・Falconの回数とraw合計bytesを予約し、両署名はMLとSLHの両方を使用。重い処理中にpoolロックを保持しない。追加の待ち列は持たず、混雑時は `StateUnavailable` で再試行。選択世代・nonce・期限・認可・署名bytes・TTLを再確認し、同一の既知行に対してもRPCの残高確認を維持。`current_pq_duplicate_never_renews_or_reuses_a_sibling_authority` は期限の延長、別鍵・別bytesの再使用を拒否。
- **新規合意上限の接続**　`MAX_MLDSA_VERIFY_PER_TX` と `MAX_MLDSA_AUTH_BYTES_PER_EVM_BLOCK` はF003の想定値。実行時に全方式を合算するカウンタではない。方式別作業メモリ、複数入力・内部呼出し・失敗を含む取引とblockの認可bytes・検証単位、上限超過時の処理と適用版を[RFC-0001 §11.7.2](../rfc/0001-principles-and-governance.md#t13-auth-budget)に固定し、事前引当・実行・trace・履歴再生に同じ規則を接続し、境界とcache有無の一致を確認する。公開発効条件に未採択値や上記のローカル制限を転用しない。現行T13の `APPROVED=None` を維持。

## 未完ID（0001/を省略）

- 実装残3件　11.7.1/資源、11.7.1/先取り、11.8/信頼起点
- 隔離ホスト・端末接続待ち31件　10.3/用途nonce、10.4/資格、10.4/復旧、11.5/停止、11.5/後継、11.5/所有者、11.5/再開、11.5.1/同意、11.5.1/申請、11.5.1/時計、11.5.1/競合、11.5.1/通知、11.5.1/確定、11.5.1/取消、11.5.1/失効、11.5.1/再編、11.5.1/権限、11.6/支払者、11.6/入力、11.6/出力、11.6/署名、11.6/許可、11.6/原子性、11.6/予約、11.6/冪等、11.6/釣銭、11.6/事前資金、11.6/票V2、11.6/適用V2、11.6/撤回V2、11.7/分割
- 他の接続待ち8件　3/Miner、3/観測単位、6/原資、10.4/鍵、10.5.1/発効前、11.7/測定、11.8/署名履歴、並列/負荷

## §11.9・§11.10の実装順・試験表

T12固有の公開移行ゲートは対象外。以下は同じ義務に対する実装順と検証要件の索引であり、個別義務の分母には再加算しない。右列は上表IDの `0001/` を省略。FとVに共通する判定を同じ実装で検査し、通常の認可行を別台帳に複製しない。すべて未実施。

| ID | 必要な観測 | 関連ID |
|---|---|---|
| PQ-I01 | 旧bytes維持、未知拒否、全codecの固定例 | 10.4/旧codec、11.1/版 |
| PQ-I02 | 事前roster・両署名・競合lock・順逆 | 11.3/票、11.1/SignatureJournal |
| PQ-I03 | 全役務で同一世代を消費 | 11.2/全用途、11.2/cache |
| PQ-I04 | 停止下の搬送から後継支出 | 11.5/後継、11.6/釣銭 |
| PQ-I05 | 認可終端と旧資産の保全 | 10.5/代理、10.6/旧目録 |
| PQ-I06 | 登録・交換・投票・復旧・観測 | 10.4/資格、11.3/票、11.5.1/通知 |
| PQ-I07 | 同一候補で資源と障害を実証、監査 | 11.7/測定、11.8/同期、並列/負荷 |
| PQ-01 | 発効後ECDSAを全入口拒否、旧履歴維持 | 10.5/全入口、10.5/旧EOA |
| PQ-02 | 別owner・旧鍵・世代・nonce再利用拒否 | 10.4/交換、10.5.1/交代 |
| PQ-03 | 4中3、7中5。重複・矛盾・不足拒否 | 11.3/roster、11.3/票 |
| PQ-04 | モデル票・片署名・別集合・別chainを拒否 | 11.3/票、11.1/権限 |
| PQ-05 | 未配布・改変・未知・過長を有界拒否 | 11.1/配布、11.7.1/前段 |
| PQ-06 | 前・同block・後・遅延競合で親と告知を再現 | 11.4/時計、11.4/告知 |
| PQ-07 | 旧停止維持、役務を含む有償復旧から支出 | 11.5/役務、11.6/適用V2、11.6/釣銭 |
| PQ-08 | 他者・担保・任意call・過大費・再課金拒否 | 11.6/入力、11.6/出力、11.6/冪等 |
| PQ-09 | 事後資格・別停止・無断緩和拒否 | 10.3/事後登録、11.5/停止継続 |
| PQ-10 | session・permit・1271・relay・proxy・bridge終端 | 10.5/代理、10.5/外部権限 |
| PQ-11 | 入出金・返金・tip・市場・強制入金とnonce保存 | 10.5/原資、10.5/tip、10.5/強制移転 |
| PQ-12 | 既存12語、新規24語、独立資格とbackup | 9.1/復元、9.1/新規、10.4/資格 |
| PQ-13 | 全認可用途で停止と更新 | 11.2/全用途 |
| PQ-14 | 再起動・別枝・cache・両IBDと署名lock | 11.8/中断、11.8/署名履歴 |
| PQ-15 | 最大署名・q・復旧・不正入力の上限 | 11.7/測定、11.7.1/資源 |
| FIX-01 | 用途・固定鍵・旧世代・高保護違反拒否 | 10.5.1/用途、10.5.1/高保護、10.5.1/交代 |
| FIX-02 | 独立資格、早期確定・取消・再編、旧拘束 | 11.5.1/確定、11.5.1/取消、11.5.1/再編、10.5.2/移行 |
| PQ-16 | 旧EOA・未決旧債務と境界再送の保全 | 10.6/同意、10.6/未決、10.6/報酬 |
| PQ-17 | LtHash V2・EVM内部hash・TB1の保証限界 | 9.2/保証、9.3/幅、10.2/UTXO |

## 未接続の引継ぎと検証

- ①は選択親と発効DAAが更新された時点で、同じ世代番号でも登録鍵・domain・owner・停止・期限・実行nonce・残額を取り直す。親不一致を恒久不正にせず、消費済みnonceを再利用しない。③は同じ原本へ遡って取消と失効・支払だけの撤回を区別する。
- [採択した隔離専用契約](../rfc/proposals/RFC-T12-PQ-Recovery-Transport-V2.ja.md)で通常ノードへの受付追加は別判断。実装 `3435bb8fb551c0269b96b1db3b48f178b9b7e8bb` の [OriginalView](../../consensus/src/model/stores/isolated_recovery_v2/host.rs) は `private-integration-config` 内で `accept_isolated_recovery_v2`・`accept_isolated_owner_window`・`accept_isolated_successor_spend` を再実行し、直接受理の親・carrier・accepting・DAA・原入力を照合。登録の逆適用と `Journal::resume_owner` の各段階は対応する原位置の再検証済み結果だけを消費する。委員票の搬送だけで効果を認めず、申請と費用を一括再現し、支払だけの枝変更は元の確定を戻さない。`paid_owner_window_after_both_seven_seat_decisions` に別親・別carrier・別DAAの拒否を追加した。

### 隔離専用の直接受理と残る供給元

② `0e0bdee4efe81bd6c0bfc343c28d87f88acc6a80` と① `22484895e3be8494b04fa37b7f6a6a80ace1db8e` の仮ツリー `cb7ca9d818cb98fef1aa8c60e93c2995bca4f7b9` は競合なし。実マージなし。既存API回答の受理順、欠落行と矛盾の区別を適用し、再送なし。

1. [Consensus](../../consensus/src/consensus/isolated_owner.rs) の `isolated_owner_writer` と `replay_isolated_owner` は `private-integration-config` のDevnet内でT12を除外し、有効なnative PQ設定を要求する。世代・取込epoch・通常tip・DAAを照合し、`read_holder_state` または `palw_tb1_read_schedule_state` で同じ分岐元のnative rootを確認する。通常側は隔離取引を拒否するため、旧読取 `d763855246` の「全隔離取引を通常の選択履歴から探す」条件を廃止した。以降は隔離側で認証した連続した直接受理履歴を、操作のないブロックも含めて比較する。
2. [Replay::with_inputs](../../consensus/src/model/stores/isolated_recovery_v2/adapter.rs) は `Replay<Operation>` の原本と収録位置・受理序数・当時のMerkle規則・PALW commitmentを照合する。[事前検査](../../consensus/src/pipeline/virtual_processor/utxo_validation/recovery_funds/preflight.rs) は同じスレッド上の `Original::capture` からの明示要求中だけ、宣言反映後に親・block・DAA・root・本文位置・署名込みhash・入力全件と拘束を照合する。`verify_expected_utxo_rules_from_body_v1` が隔離操作1件を拒否し、この資金検査だけが成立した場合に限り別途隔離署名・予約・支払を再検証する。通常受理、別の拒否、同一本文の競合、二重採取、別の選択枝、後からのマージ受理は使用しない。
3. [Writer::step](../../consensus/src/model/stores/isolated_recovery_v2/adapter/writer.rs) は専用DBの単独ハンドルと選択ガードの下で、`Enroll` 時だけ停止前の同意・両署名・取消資格、支払許可・所有者・原資を照合し、`register_owner` と初期資金を同じ同期batchで記録する。`Resume` は既存先頭を認証済みの原履歴と照合し、`replay_committee` → `resume_owner` → `reconcile_spends` で、受理済みの各操作を元の時点から再演する。各呼出しは1件の進行、元署名の欠けた複製のみの補完または `Undo(元先頭)` の1件撤回を行い、書込後は先頭から再読する。別枝への移行は旧先頭を固定して逆順に行う。後継支払の直前に静穏ブロックがあっても、直前の有償操作が同じ選択履歴にあることを再確認する。DBだけで再登録しない。全履歴が一致した読取からのみ `OwnerRead`、`SuccessorPayments`、`Snapshot` を返す。
4. 追加回帰は `restart_requires_a_pinned_prefix_and_undo_requires_the_same_retired_head`、`private_replay_never_reinterprets_success_or_an_unrelated_native_refusal`、`private_capture_never_reuses_a_missing_nested_or_failed_walk` と `paid_owner_window_after_both_seven_seat_decisions` の資金再検査。従来の `direct_body_requires_original_witness_parent_and_position`、`private_prefix_does_not_guess_anchor_or_successor`、`stale_writer_discards_both_success_and_conflict` を維持。単一writer全体の実DB再開と再編、発効版の適合性は未実測。

[隔離ホストと支払再生](t13-recovery-isolated-host.md)の `229a3513a9`・`522ec34ef8` で、`open_private_owner` から直接の資金走査、先頭の読戻し、旧枝の撤回と通知出力までを追加。認証済みの原本を作る独立した保管元との接続が残る。

**接続待ち31件の内訳**　認証済み原本を供給する隔離ホストの呼出元が必要な28件は§10.3の1、§10.4の1、§11.5の4、§11.5.1の9、§11.6の12、§11.7の1。上の入口を呼ぶ独立した選択ログ保管元が未接続。登録前のgrant・terms・原署名、資格の独立性と現在の健全性、名簿・EmergencyPlan・元policy・決議、各時点の受理順と署名済み本文、payer nonce・原資・鍵の世代・共有予約・期限、各受理時点のnative走査の入力、選択ガードと専用DBの供給を要する。公開ノードの拒否記録や隔離DBの複製からは生成できない。通常搬送、独立原本の配布、公開網の新権限は採択範囲外。残る3件は同じ供給に加え、§10.4/資格の③wallet・SDK登録とbackup、§11.5.1/通知の③財布への同一選択点での通知引渡し、§11.6/事前資金の③原資準備と①の4台確認が必要。従って31件を静的な実装確認に振り替えていない。

#### 2026-12-29　隔離選択ログ原本と専用writerの読戻し

② `c076ddbd0d` から `7621e4f745`。① `2ded899bf3` との仮ツリー `959b0f07ad02b48666138ed2cb3d67bb024d29ee` は競合なし。実マージなし。対象は同一T13内で既存の隔離用設定を満たす場合に限る。

- [Consensus::mount_private_owner](../../consensus/src/consensus/isolated_owner/archive/log.rs) は明示登録と保存済みの再開を分け、専用DBを `open_private_owner` に渡す。独立認証済みの `SelectedLog` を読み、通常側の登録基準ヘッダーを `Consensus::get_header` から取得する。`DirectBranch::index` と `project` が署名済みの全直接受理列と本文を別々に走査する。署名込み同一性、重複、静穏区間、履歴全体の件数を検査し、受理序数、本文位置、原取引、親と受理点、先端を復元する。本文順を受理順とみなさない。旧入力 `Selection` の呼出しも維持した。
- [Host::visit](../../consensus/src/consensus/isolated_owner/archive.rs) は選択ログを読みながら再生・同期書込・通知を行う。同世代で先端・DAA・状態が変わる場合と同じwriter内での世代逆行を拒否する。旧枝は保存済み先頭が現枝から外れた間だけ必要となる。旧枝を撤回する前に、現枝の全ページで親の状態、DAA、PALW commitment、当時の本文Merkle root、委員会から本人・後継支払への順を確認する。現枝の静穏ページで取引が欠けていれば旧枝を取り消せない。
- 明示登録は最初の1回のみ。再開は未登録のDBを初期化しない。書込の都度、排他中の保存済み先頭から再読する。最終許可分を書いた後にも選択を取り直し、[Writer::step](../../consensus/src/model/stores/isolated_recovery_v2/adapter/writer.rs) が書込禁止でさらに1回照合する。後続のbatchが必要なら `Stored`、先頭一致後は `Waiting` または `Ready`、原本欠損・世代変更は保留。個別の `Host::step` は従来どおり1回だけ進める。
- 回帰コード `private_log_projects_only_the_same_signed_carrier_in_both_orders`、`private_mount_enrolls_once_and_rereads_even_the_last_permitted_write`、`private_mount_rejects_regression_and_same_generation_replacement`、`quiet_private_replacement_cannot_hide_a_body_row_before_undo`。構文、差分、呼出関係のみ照合。型検査、実DB、再起動、再編、IBD、試験実行は別担当。
- **外部接続待ち31件を維持。** ① `2ded899bf3`、③ `4b6e4fdb71` にも独立認証済みの直接受理列、署名原本、資格健全性、各時点の決議・資金・順序・予約を保管し、旧枝・世代を維持する発行元と、専用DBを開き起動時に渡す呼出元がない。これらを保持する隔離ホストが `mount_private_owner` に供給し、選択変更後も同じ `Host::synchronize` に更新世代を渡す必要がある。通常側に必要な親・mergeset履歴やmanifest順序付き再演が欠ければ保留する。上記28件と、端末登録・通知・事前資金等の追加条件を持つ3件を切り分ける。公開受付、権限、発効条件、T12は変更していない。

合成例のみ別会話でプレビュー・送信SHA256一致。回答の自動実行なし。原文は作業ツリー外に保存した。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 推定米ドル | 完了・採否 |
|---|---|---:|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `40d5b996455f5e1387a36d21a1bc74d5426cd4e672e03adf9bcd76e5f9a818db` | 92 | 13383（9418） | 0.536056 | 完了。保持点の同一性、明示登録と再開の分離、旧枝の照合を採用。簡易writerへの置換は不採用 |
| review・gpt-6.3-astra high | `0310e9f74ae67029b072fc4a3e993b2bec5d05079ee1114007e16c8d299590ca` | 110 | 3656（470） | 0.147120 | 完了。世代逆行・静穏ページ・全体上限・最後の書込後の再読を採用。外部認証成立は推定しない |

今回の2件は入力202、出力17039（推論9888）、推定0.683176米ドル。Aの前14件と累計16件、入力1693、出力119119（推論70172）、推定4.778304米ドル。独立監査の代替にはならない。

#### 2026-12-29　原本の世代別保管と隔離ノード起動時の再生

② `7db19d922d` から `6414beb597`。① `61618c6c10` との仮ツリー `c89e41c5b6c1a0df19965c64d6d5179386c9ed7f` は競合なし。前節の残件のうち、受理原本の保管元と専用DBを渡す起動経路を次の範囲で実装した。

1. [隔離専用入口](../../kaspad/src/private_integration.rs) `create_private_integration_core_with_isolated_owner` は既存の有償DevnetでGenesisの一致と通常の起動検査を要求する。明示した `Launch` は外部で独立認証した選択の読取ガード、確定世代、用途別に開いた単独所有の2つのDB、復旧モード、件数・走査・保存上限を受ける。公開ノード、T12、通常引数や作業ディレクトリから復旧処理を起動しない。明示指定のない従来の隔離コンストラクタはDBを要求しない。
2. [Factory](../../consensus/src/consensus/factory.rs) の `new_active_consensus` が起動検査を完了したactiveだけを弱参照で保持する。[daemon](../../kaspad/src/daemon.rs) の `create_core_with_startup` は既存のprivate native検査後、worker開始前に一度だけ取り出す。`OwnerStartup::install` はmanagerの同一個体を前後に確認する。[ColdOwner](../../consensus/src/consensus/isolated_owner/producer.rs) は停止中・開始済み・取込途中・不安定なUTXO・未同期のanticone・容量停止を拒否し、基準点の選択所属と全UTXOを確認する。稼働中の `Consensus::start_private_owner` は従来の `pq_publication` を要求する。stagingは起動資格を発行しない。
3. [Branch::retain](../../consensus/src/consensus/isolated_owner/producer.rs) は登録同意・元署名と支払許可を再確認し、直接受理順と署名済みの物理本文から二つの順序列を作る。原本用DBに署名込みhashごとの取引と、静穏ページを含む各世代の順序列・親子root・開設位置・tip・DAA、登録証跡を保持する。選択ガード下で復旧用writerの次の遷移を通知・書込禁止で事前確認し、原本と先頭を一つの同期batchで保存する。旧世代・旧枝を上書きしない。原本保存は所有者操作や支払の確定を意味しない。
4. `Enroll` は空の枝と明示した停止前資格を要求する。新規原本作成時は効果DBも空でなければならない。`Publish` は直前世代と、その全接頭部または旧枝を要求する。`Resume` は原本を補作しない。再開時は独立して認証された両順序の署名込みhash列からも保存本文を取り出せる。保存原本・正規符号・再計算hash・選択世代が一致した場合だけ[専用writer](../../consensus/src/model/stores/isolated_recovery_v2/adapter/writer.rs)で既存の権限・原期限・資金を再審査する。原本保存直後に停止した場合も同じ世代を再確認し、未登録の効果DBには明示登録を要求する。書込み上限で返る `Stored` を復旧完了や後継権限と扱わない。
5. 回帰コードは `cold_source_requires_an_explicit_first_publication_and_exact_previous_generation`、`retained_originals_require_the_signed_hash_and_canonical_bytes`、`retained_manifest_commits_quiet_gaps_and_the_two_orders_separately`、`retained_byte_limit_never_resets_for_a_second_order_or_retired_branch`、`cold_private_authority_never_opens_a_running_or_exiting_publication`。構文、差分、呼出先と仮統合のみ確認。実マージ、型検査、実DB、起動、障害注入、再編、回帰実行は行っていない。

**残る接続待ち31件**　28件は独立に選択した親・受理順、当初の資格と署名、元の決議・予約・期限・支払者、各時点の必要なnative履歴と資格の健全性を認証し、実際に専用起動入力を渡す運用主体との接続が必要。選択結果の保管から再生までを実装しても、選択や承認自体を保管先から復元できない。外部の明示した起動入力なしで原本を生成する経路、稼働中の新しい選択を発行する主体、一般搬送は追加していない。3件は前節の③登録・backup、③通知引渡し、③事前資金・①4台照合も必要。署名権、公開発効条件、権限の認証方法は変更していない。

合成例のみ別会話でプレビューと送信SHA256が一致。入力原文は作業ツリー外に保存。回答は自動実行していない。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 推定米ドル | 完了・採否 |
|---|---|---:|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `6f6515217cc382e472d52f6ad86d6a5ac38cff9ac1c13877da0eccb0d56f023e` | 94 | 27131（16690） | 1.085992 | 完了。署名原本の不変保管、旧枝保持、外部資格による再確認を採用。提案例の別DBと別署名方式は不採用 |
| review・gpt-6.3-astra high | `b1e20c1dd9752fabb60ef812a7f998dd702a619e125409bd8e3c32243ca0cd8e` | 108 | 3426（247） | 0.137904 | 完了。世代置換・部分保存・欠損・容量の確認と独立認証の分離を採用。独立監査の判定は行わない |

今回の2件は入力202、出力30557（推論16937）、推定1.223896米ドル。Aの前16件と累計18件、入力1895、出力149676（推論87109）、推定6.002200米ドル。

## 2026-12-28　端末・並行実行の再照合

基点② `3cca461355`。① `95d54742b1` → `df80ef427d` → `da1662db13`、③ `93385c2195` → `69ae8ea45f`、④ `61d47d36e9` と照合。①に③の初期版・④が含まれる。作業枝や他枝の更新は仮マージとソース照合で確認した。独立の端末原本、公開値、負荷・会期試験は未確認。隔離31件の部品は追加していない。

- §3 選外監視。① `kaspad/src/daemon.rs` の専用workerから `ReadyFees::public_court_tasks_only` と `registered_audit::next_pair` に到達する。選択されたOriginalの公開資料で再実行し、欠損なら `palw_qf1_public_opening_request`、違反なら `palw_qf1_history_filing_for` に進む。取得不能を有罪にしない。前回の③端末待ちは、この権限に必要な操作がすべて通常の公開監視workerで可能と確認した。② `7f852aa2af` は公開読取中にholderロックを外し、payer、署名、journalを保持側へ残す。選択親、取込epoch、公開世代、DAAと再読した二入力の一致を求め、変更時は検証結果・ページ位置を無効にして再取得する。旧seatと評価課題は従来の資金順。`configured_openings_can_request_a_second_batch_while_the_first_is_pending`、`retry_reopens_on_split_selected_change_and_stops_after_one_spend` も参照。
- §3.1。① `late_paid_install_after_committee_expiry_needs_no_governance_mailbox` の通常起動、保持済み認可と原期限の `paid_winner_intake_keeps_the_selected_yes_after_service_plan_and_committee_expiry`、`moe3_award/market_expiry.rs` の発行済み原資との照合を接続。PanelとBFTの権利は分け、`bft_paid` が偽のとき委員分を支払済みにしない。委員の有効性を新規採択から外す変更はない。
- §9.1、9.3、10.5、10.5.2。② `3655edf40f`。12語復元時に別途24語を独立生成する通常の `Mnemonic::random`、同じ網の受取先・backup、通常送金を案内。`Signer::try_sign` 以降を維持。完全長IDは①通常/optionalのRPC、gRPCと `consensus/client/src/{header,optional_header,outpoint}.rs` を照合。`gc2_grpc_full_raw_and_optional_views_preserve_the_same_identity` と `gc2_rpc_roundtrips_fixed_suffix_in_borsh_workflow_and_json` に加え、WASMのsetterとconstructorは32/63/65Bを拒否し、展開した親IDの後半まで保持する。EVM内部の型とは別。端末は許可ABIとPQ署名の相違を表示。`owner_inventory::report`、`rotation_review` は鍵変更前に、変わらないowner参照型、成熟・拘束・未決、利用可能、移行必要、移行不能を区別する。対象網では移行対象となる旧直接鍵出力を導入していない。二読で確認した参照型だけは後二者が0。登録世代、凍結、未取得、索引外の出力を0と扱わず、全額や署名可能性を保証しない。
- §9.4、10.2。① `startup::configured` と `readiness::evaluate` から網別DB・署名入力・Genesis・有効規則を検査してworkerを生成。`public_profiles_refuse_drill_inputs_before_any_release_or_key_access`、`three_networks_keep_independent_registration_and_spend_boundaries`、`unarmed_genesis_refuses_worker_before_opening_keys`。日常署名は送金、Minimalのminer、`panel_reply_carrier::panel_reply_commitment`、GC2の `panel_v2::verify_signatures` と `fast_court_consent::verify` のML-DSA-87を元の契約と役割で照合する。高保護管理操作の両署名、既存の旧契約、EVMの例外は変更しない。
- 並列の独立・実行。① `fast_cycle/jobs.rs` の `pending_pass`、`signed_intake_current` と `funding/job_resources.rs::acquire` が持越しと未決予算を確認。③ `miner_series::independent_jobs` は版付き独立Jobに限り次の手番を許し、`submit_selected_claim` から `submit_connected` は同じ署名済み原本と初回の受理探索範囲を用いる。`one_owner_wins_but_an_independent_job_and_other_genesis_continue`、`signed_unaccepted_resident_trial_waits_through_handover_and_reopens_only_on_exact_rollback`、`signed_storage_failure_keeps_the_trial_and_its_budget_visible`、`same_tip_reconnect_and_republication_cannot_dispatch_or_reset_retry_budget`。Ticketと発行枠は `recorded_ticket_is_bound_to_the_certified_attempt_and_exact_unsigned_threshold`、`prepared_room_counts_all_workers_but_only_this_lease_stock`、市場は `fifo_and_rejection_match_serial_across_uneven_shards` と `selected_schedule_visits_only_due_orders_in_original_order_once`。通信は `gateway_delivery::fanout` で同じ有界期限を各接続に課し、接続後の更新時に送信しない。`timeout_cancels_only_the_unresponsive_peer`、`changed_tip_after_connect_exposes_no_frame`、`publication_change_during_send_reservation_keeps_the_debit_and_original_backoff`。同一payerと署名予算を共有するバッチは直列を維持。全処理の負荷・待ち時間・公平性は未実測。

残る8件は、Studioの別リポジトリ `3b10ab9` 相当から同一署名原本への追跡、実監視者数を含む独立した役割記録、0010の一般原資と返金、秘密鍵の独立保管・復元、Falconの発効前の独立監査、認可検証の実測、署名履歴を全writerで再開する照合、並列負荷の実測。3読取先の一致から監視者数・定足数を推定しない。

## 統合85の採択分

- 11.8/信頼起点　audit_with_adoption → Generation::verify → trust::stage → recovery_batch・recheck_verified_owner。発効前の独立照合と保留の到達範囲は末尾の§11.8.1を参照。実装残。

- 11.7.1/先取り　Declaration::read → Block::reserve → Execution::charge・finish（新規版の呼出元待ち）。`f003_suballocation_is_signed_sticky_and_capped_across_the_block`。`2b047442e7` 実装残。新版署名D・F003と候補/実行/trace/履歴の同一適用が未接続。

- 11.7.1/資源　authority_static → pq_authority_change・Work::reserve → verify_at。`three_dual_seats_and_distinct_rotation_approvals_count_each_key`。`2b047442e7` 実装残。他のnative・system・全方式の全経路合算と方式別の作業領域の実測が必要。

① `27100e304e` と台帳 `b59b5c2695` を照合。§11.7.2は既存の11.7.1/資源・先取りの2行、§11.8.1は11.8/信頼起点の1行に含めた。公開未発効。合成例のAPIは上記作業を通じ既存回答を再利用し、再送なし。

- ② `2b047442e7` の `pq_accounts/auth_limits.rs` は三次元のS、署名対象のD・F003内数の固定長読取、各取引とblockの先取り、失敗時にも戻さない内部累積U、超過後の取引全体失敗判定を定義した。通常の鍵管理は検証前の正規形状確認、端末は認可部分の作業量見積、`mining/src/manager/pq_work.rs` はRPC・中継共通で最大4件・作業領域配分16MiBを上限とする。元の小さい上限を優先し、新たな未検証待ち行列を作らない。`all_three_limits_are_inclusive_and_never_return_unused_or_failed_work`、`four_heavy_local_verifications_fill_the_scratch_limit_without_adding_a_queue`。作業領域は予算であり実測ではない。依然必要なのは網・用途・版・発効点の承認済み設定、新規D署名本文、native入力とsystem・全経路の同一事前予約、内部呼出しのgas後の検証前課金、超過のtransaction全体巻戻し、traceと履歴照合、全workerの共通枠および未検証待ちのpeer別・総量の確認。旧署名へのD追加は禁止。現行版で新規合意上限を強制しない。
- ② `fadd097d25` の `ManifestV1`、`gc2_bootstrap::trust` は承認済みリリースと独立固定の原本一致、SHA3-512、世代直前digest、時計巻戻り、対象時刻と発行時刻の排他7日上限、元の有効期限を検査。`bootstrap_uses_both_exclusive_clocks_and_respects_the_original_deadline`。GC2復元は保護済みpruning点でpositionにblue score、認証indexに同点を保護する確認済み履歴の再構成index、policyにprofile IDを参照する。取込stageで原本・RateClock・各rootを比較し、確認済み祖先と前起点からの連続性を検査して、既存のVERIFIED管理batchに原本・時計を同時保存。日次再読での同世代矛盾と検証済み `VerifiedNotice` は停止原因を保管する。期限切れだけで連続検証中の合意規則は変えない。配布固定値は空で、実際の原本・独立固定・検証器版を要する。現状は未発効時に既存判定のまま。位置と各rootの供給者との一致、破綻・失効の監視と原本再取得、通知搬送と全署名者・外部履行の停止、停止記録の独立保全と全原因の解消を証明する復帰承認、全同期形式の同一照合が残る。自動再開や旧署名からの再承認を追加していない。

- ② `172c2ecbdf` で `trust::current_anchor` が管理batch反映後と同一原本の再開検査後にだけ通知照合用の起点を返す。初回採用時に独立保全先へ印を残し、`stop_notice` で停止印へ移してから原因別に記録する。停止後も別の認証済み原因を保存し、同一記録の再受信は再送不要と返す。保全先欠落・中断・別内容への差し替えで停止を解除しない。回帰は `a_lost_record_or_an_interrupted_stop_never_reopens_and_distinct_causes_survive` と `a_missing_distribution_blocks_fresh_bootstrap_but_not_continuous_validation`。日次の配布元欠落は新規採用を保留する。全複製の同時巻戻しへの独立検知と再開承認、外部署名者への停止伝達は引き続き未確認。

### §11.7.2 の通常経路と再開条件

② `83799fa1a5`。起点 `a553f715dd`。① `8a4962a49b` との仮統合で、配達本文の照合後にブロック上限を検査する順序、既存の市場入力およびEVM署名のキャッシュを保つことを確認した。§11.7.1/資源・先取りの2行を引き続き実装残に分類する。

- **既存の認可**　`registered_input` が登録済みUTXOの入力別に両方式の要否・旧署名長・sig_op_countを照合する。旧P2PKHでは `authenticated_payer_key_at` のキャッシュ外も同じ鍵・署名・sighash・`kaspa-pq-v2/tx/mldsa87` のまま `misaka_pq_auth::verify` の portable 検証を経由する。RPCと中継の `submit_pq_evm_transaction` は元のnonce・期限・重複判定に続き `Lease::check_envelope` により選択済み方式と実際の原本長を照合する。`checked_priority_fee` と `decode_pq_tx_to_env` から `evm_static` → `spend_shape` へ進み、EVM1/2の署名部分の長さを検証・実行・traceで共通に確認する。署名を省略する権限は生じない。
- **ローカル制御**　`verification::with_slot` を ML・SLH・Falcon の個別検証で共有する。ANDは一方を解放して次を検査。並行4件・予約16 MiBを上限とし、空きが戻るまで待つ。PQ EVM受付は追加キューを設けず全体4件、現在の最重方式で144単位以内に収め、超過は再試行可能とする。他のネイティブ直接検証、送信peerを正規化した待機列全体の合算、実消費のピーク測定は別途必要。
- **未発効のブロック上限**　`validate_palw_v2` と復元の `check_fresh_falcon_restore` が `scheduled` で網・Genesis・合意設定・開始DAA・版・旧形式の最大量を検査する。承認済み設定表は空。元のヘッダDAAに従う `validate_tx_in_header_context` と、候補・補充・代替候補・本文検証の `source_auth_meter` が `Block::reserve_native`、`reserve_system`、`reserve_existing_evm` を使う。候補の後続除外と本文の超過拒否を分離し、個別呼出し失敗・cache hitの予約を戻さない。EVMのDepositClaimとMarketSettleには独立の追加署名がない。対象は通常支出、口座管理、既存EVM署名、当該2種のシステム操作。未対応のPALW固有署名をゼロ換算しない。
- **発効前に必要な処理**　既存EVM1/2はDとF003専用内数の署名欄がなく、30,000,000 gas と500,000 gasの検証料金だけでは8回以下を保証できない。失敗する呼出しの全入力長は成功時の正規長から導出できない。この共存条件では `scheduled` で発効を保留する。新規署名形式と発効条件の承認が必要。Dの付与、gas控除後の検査、超過時の失敗、trace・履歴再生は末尾の追補を参照。残るPALW固有認可と選択順の複数搬送元の合算、既存正規義務の収容、装置別測定、実IBD・再編も未確認。
- **回帰コード**　`source_cut_is_inclusive_and_replay_uses_the_original_header`、`inputs_and_body_share_counters_and_replay_cannot_refund_duplicate_keys`、`script_and_authority_are_charged_even_for_identical_inputs`、`v1_and_v2_have_distinct_static_costs_and_no_trailing_dynamic_fields`、`raw_shape_must_match_the_selected_lease_before_any_verification`、`all_leaf_verifiers_share_both_inclusive_local_bounds`、`release_never_reinterprets_wide_legacy_f003_as_zero`。構文・差分・呼出確認のみ。実行結果ではない。

### その他の確認条件

- ④の発効条件はchain・Genesis・suite・費用上限・時点・許可code・監査等の確定時に同一候補で再照合。未承認の定数と信頼起点は補っていない。T12のmanifest・移行窓・roster・planを代用しない。付録Aの12観測は添付版に限る。NIST・EIP参照は実装の承認ではない。
- [全46項目](../devnet/verification-46.md)は次の隔離会期ごとにA01〜A13・B01〜B15・C01〜C07・D01〜D11を維持。B04〜05・B08〜14で資金競合・再署名禁止・再同期・負荷、C01〜07で元Ticketから成熟・支出・再投資・再編・残債、D03・07・08・11でPOSITION・鍵切替・回収額・3網の同一入力を確認。旧枝と新枝で同じ高さでもowner・登録世代・鍵・nonce・市場資産・元の期限・次の使用権を別々に記録し、同じ枝の再開前後で一致を求める。初回Final・自然受賞・成熟・決済・再投資・無人継続・公開再現を別判定とする。
- 今回は差分、Rust構文、呼出関係と回帰名の静的照合のみ。型検査、回帰実行、DB、ノード、鍵・資金、実測、独立監査、公開承認は未実施。

## 担当AのAgent Graph

公開可能な合成例のみ。別会話で各プレビューと送信承認SHA256を照合した。回答を実行せず、上記実装・確認は手元で実施。推論数は出力の内数。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 完了・採否 |
|---|---|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `0badcafbfb10e12c1c9dbef32f631a5809e08901adabc6e62f5de0b646e8c155` | 106 | 7887（3358） | 完了。順序付き接頭部・上限と孤立行の照合を採用。予約内数案は保有と拘束が別勘定なので不採用 |
| review・gpt-6.3-astra high | `576f18420b8bf325f600fc5112345a1789a81b53b55a506ee001928456290809` | 125 | 4751（811） | 完了。原位置・不完全ページ・別枝での再照合を採用。新DBと既存ガードの置換はなし |
| implement・TB1・gpt-6.3-astra xhigh | `9db72dd67cd11ab3f4aa848df056477cfd0ba369c22e0ed372297f6353967d1e` | 115 | 3829（2063） | 完了。予約原本を先に検査し、両方の欠落と索引だけの失効を分ける案を採用。単一時計の例は既存のBlue・DAA・係争条件へ適合 |
| review・TB1・gpt-6.3-astra high | `0f297da4f6dd485304610243bbcdd719056d012960a88b3b55086168a61f4328` | 125 | 563（175） | 完了。前任索引の一致と初回の再使用防止を採用。新しい永続フラグは既存の初回原本・共有消費行と重複するため不採用 |
| implement・隔離・gpt-6.3-astra xhigh | `91300560dccd80344a2c24cde0037ed53dd934a1331a3dafb554866da380b5f5` | 79 | 7896（5752） | 完了。読取前後の世代・署名原本の照合を採用。新規署名鍵・依存を不採用 |
| review・隔離・gpt-6.3-astra high | `210e3251e0dc95f971201bb7be15d9b1258a77f1871e71530f8a6d4c1ee48d0d` | 80 | 1012（128） | 完了。履歴・位置の同一性とwriter失効時の再取得を採用。期限は元の境界を維持 |

隔離追加は入力159、出力8908（推論5880）、推定0.357592米ドル。玩具台帳の合成例を送信。事前プレビューで拒否された初稿は送信していない。

合計入力630、出力25938（推論12287）、推定1.042560米ドル。うちTB1追加は入力240、出力4392（推論2238）、推定0.177600米ドル。実装案と別会話のレビューは倉庫の4名引継ぎの合成例を使用した。

### §11.7.2 追加分のAgent Graph

公開用の架空のページ処理とネスト上限だけを使った。各プレビューと承認送信のSHA256は一致。回答は別会話で、コードの自動実行・再送はない。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 完了・採否 |
|---|---|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `55b896ce759c10e98a14f11db8fdecf01b63e20b844a06b135d68c6ba67256da` | 111 | 11021（8049） | 完了。候補ごとの予約量保持と固定順による再生を採用。単一整数への縮約は不採用 |
| review・gpt-6.3-astra high | `4b1b7f785605d39fe8361f160edaf91b77a918d10ac1cc55864748f9877e15ec` | 128 | 4292（181） | 完了。正常長から失敗時の最大入力を求められない指摘を採用し旧契約の共存検査を維持 |

追加分は入力239・出力15313（推論8230）、推定0.614432米ドル。直前の6件と合わせて8件、入力869・出力41251（推論20517）、推定1.656992米ドル。独立監査は未実施。

### §11.8.1　独立固定と保全停止の到達範囲

対象は `0001/11.8/信頼起点` の1行。通常のGC2復元と同じ物理所有者を前提にした静的確認で、全214行の判定は実装確認132、実装残3、接続待ち39、仕様決定待ち0、対象外40のまま。実装残には§11.7.1の2行も含む。公開用 `RELEASES` は空。公開値・権限・旧契約・T12の起点に変更はない。

- ② `00e01418c7`、`5f100f6d75`、`23f4f4ce0c`。通常の起動監査後に [daemon](../../kaspad/src/daemon.rs) が [trust::install_issuer](../../consensus/src/model/stores/gc2_bootstrap/trust.rs) を実行する。固定契約がある場合、未公開世代の署名を拒み、同一プロセス内で別のDB・網の署名権限と混在させない。独立保全先を署名前に読み直し、日次再照合では同じ網・Genesis・世代の矛盾を保持する。原本と違う次世代の候補は未承認digestとしてだけ表示する。取得不能時の新規取込を止め、連続検証中の合意の期限を変えない。
- [同期状態](../../consensus/src/consensus/mod.rs) の `gc2_sync_status_v1` は設定済みの起点に限り `trustAnchor` を返す。`protectionHold` 中の `secureHead`・`confirmedHead` は空にして観測値を別に残す。[Factory](../../consensus/src/consensus/factory/gc2_recovery.rs) は原本・世代pin・DB物理所有者・保全先・旧原本列を再照合する。停止中は中断作業のない同一VERIFIEDだけを再開し、時計窓が古い場合も保留を解除しない。世代の昇格や廃棄は許可しない。
- ② `2278dd0227`、`02d0208e7f`、`aaaec67488`。既存の [ML-DSA署名](../../consensus/core/src/pq_accounts/trust_anchor.rs) と同一の鍵・本文・domain・乱数で、Panel、producer、EXEC、receipt V3/V4、TB1、GC2、MAD2、[通常のMessageSignerと入力別の署名](../../misaka/pq/validator-core/src/lib.rs) に同期読取権を適用した。停止を先に表示し、署名中の読取権が戻ってから停止印と記録を保存する。承認のない代理署名や旧署名の再発行は行わない。Panel・producer・EXEC・holderの通常送出や再接続でも再確認する。①の `handover_votes::local_vote` と `submit_rpc_block_if_current` の既存確認を維持した。
- 回帰コードは `an_unpublished_or_held_signer_never_resumes_on_marker_recreation`、`retained_manifest_chain_rejects_missing_or_replaced_predecessor`、`a_daily_successor_is_not_adopted_and_only_scoped_conflicts_stop_the_signer`、`a_failed_installed_guard_cannot_fall_back_to_the_unarmed_contract`、`adoption_never_extends_the_original_window_on_restart_or_clock_failure`。配布元・保全先を分離し、欠損・差替え・排他・同一世代の競合・古い時計窓を対象とした。型検査、ビルド、試験、DB実動、署名・送金は未実施。
- `aaaec67488` と① `c305ce1d9e` の仮ツリーは `608823f99befc84db7e62e333eb0fe243d977735`、① `09a8ed59f1` は `42e0f582834b63113ec9bfa5d4e5cc7ed51edaba`。共に競合なし。実マージなし。
- 実装残は、同一保全先を共有しない署名者・外部履行への認証済み停止の配布と再確認、全同期方式での同じ原本・履歴の取得と再照合、破綻後の全原因解消と公開復帰記録に基づく再固定・再昇格。起動・署名・同期照会に加えて、末尾の監視処理で無活動中も既存の独立配布元を確認する。停止印の消去や別世代の提示だけで自動復帰する手順を追加していない。実値待ちは承認済み配布物、検証器版、網ごとのdigest、別経路での固定、保全原本。検証待ちは同一候補での再起動、PrunedとArchivalの比較、失効後の再固定、全署名者の二重署名拒否の実測と独立監査。

### §11.8.1 追加分のAgent Graph

中断前の公開可能な合成例を再利用した。各プレビューと承認送信のSHA256は一致。実装案とレビューは別会話。再送や回答の自動実行はない。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 完了・採否 |
|---|---|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `0ad4e99df2e814f0991bff32fa631c7dc81c58e390fef2f7adaba73069e679d7` | 93 | 22673（15525） | 完了。署名ごとの失敗可能な同期許可を採用。別のファイルロックは採らず、既存のVERIFIED物理所有者と同一プロセス内の排他を使用 |
| review・gpt-6.3-astra high | `eae282ec46d13669bcfa9c0a3efc24d345c0150baedab6da8568ead61f523f28` | 113 | 871（92） | 完了。保全印欠落・矛盾・読取継続の検査を採用。自動解除は追加しない |

追加分の入力206、出力23544（推論15617）、推定0.943408米ドル。直前の8件を含め10件、入力1075、出力64795（推論36134）、推定2.600400米ドル。

### §11.8.1　無活動時の独立配布元と保全印の確認

② `0d4c19223a` からの追加実装は `3af6072e61`、`2032fb09e2`、`ee7aba2d3d`、`d25e607eef`。① `09a8ed59f1` との仮ツリー `b6b4618268181f0631b11dc1a9be0c2b8d26ac35` は競合なし。起動登録、配布元、保全印、署名前検査と復元の呼出関係、Rust構文、差分を静的確認。型検査・ビルド・試験・署名・実DB・実マージは未実施。

- [通常起動](../../kaspad/src/daemon.rs) の `trust::watch` は、独立した二つの固定値と一致する原本を既に検査したときだけ [TrustMonitor](../../kaspad/src/daemon/trust_monitor.rs) を登録する。通常の `AsyncRuntime` 上で即時確認し、以後は保全印の確認間隔30秒と日次確認の残り時間の短い方を待つ。30秒はローカルの運用間隔で、合意時計・通信契約・発効条件を変えない。停止要求後は新たに検査を開始せず、実行中のブロッキング処理の完了を待つ。
- [Watch::observe](../../consensus/src/model/stores/gc2_bootstrap/trust/idle.rs) と署名前の `Guard::ready` は日次確認の時計・排他・`refresh_distribution` を共有する。固定済み配布元ファイルを再読し、利用不能なら新規取込を保留する。未承認候補は観測に限る。同一網・Genesis・世代の矛盾を保存し、署名保留と確定表示抑止へ伝達する。保全印の消失を検出した場合は新規署名を直ちに止め、元の保全先に `lost-custody-v1` を記録する。Unixでは開いたディレクトリの物理識別子と照合する。保存先が利用不能な間は保留を維持し、元の保存先が戻れば停止記録だけを再試行する。停止記録を書けないままプロセスが失われた場合は、独立保全先での欠落・異常の継続検出が前提となる。
- 競合原本が再起動時にも同じ配布元にある場合は、既存の停止印と同じ競合記録の両原本を要求する。元の原本を承認版と運用者の両digestで再検査し、競合側を今回の入力と照合して、同一の既存VERIFIED所有者の保留読取に限定する。欠損・別原本・未承認の更新は新規取込や署名を許可しない。配布元そのものを更新する外部運用、保全先を共有しない署名者への停止伝達、承認付き復帰は別途必要。判定分母は前節と同じ。
- 回帰コードは `no_idle_worker_is_armed_by_an_unpinned_chain`、`idle_distribution_and_live_requests_share_one_clock_and_conflicts_survive_restart`、`idle_missing_source_does_not_block_monitoring_or_recreate_a_lost_marker`、`a_replaced_custody_directory_never_receives_the_original_owners_record`、`stopped_before_start_never_dispatches_a_check`、`the_monitor_keeps_observing_when_imports_or_signing_are_held`、`stopping_waits_for_the_in_flight_check_without_dispatching_a_second_one`。

### 無活動時の確認に関するAgent Graph

公開可能な架空の保管庫の周期監視と停止処理を合成例にした。別会話のプレビューと送信SHA256はそれぞれ一致。回答は自動実行せず、追加の依存や独立監査の代替には使用しなかった。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 推定米ドル | 完了・採否 |
|---|---|---:|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `ecf388df55224f3760c7c1ec2b3d387709c99acd7b5e96c1c687eddcef3d557c` | 94 | 12452（9390） | 0.498832 | 完了。共通排他、単一の周期処理、進行中の確認を待つ停止を採用。固定周期の追いつき処理を避け、次回までの残時間を使う |
| review・gpt-6.3-astra high | `cf7f48749e10f6cc683560067c7015796370846cc4d322516d3bf27df31bfeb7` | 111 | 2532（269） | 0.102168 | 完了。配布欠損時の保全印確認、停止時の完了待ち、保留解除防止の回帰を採用。保全印の自動再作成は不採用 |

追加2件の入力205、出力14984（推論9659）、推定0.601000米ドル。直前の10件を含め12件、入力1280、出力79779（推論45793）、推定3.201400米ドル。

### §11.8.1　同じ保全先を参照する別プロセスと復旧原本

② `539c0d5e6e` からの追加実装。RFC-0009 §15.6–7を併読する。② `fad0452e81` と① `8a188504bc` の仮ツリーは `440a2dd470c359837f47f9742d62b20b86b68e02`。競合なし。起動、署名、公開前の再確認、停止、同一所有者の復元に至る呼出関係と構文・差分を静的確認した。

- `659df0186d`、`383c97ce02`、`fad0452e81`。再検査したVERIFIEDの管理世代に対して [trust::published](../../consensus/src/model/stores/gc2_bootstrap/trust.rs) から [publish_companion](../../consensus/src/model/stores/gc2_bootstrap/trust/issuer.rs) を呼ぶ。保全先の `issuer-v1` に既存の `ManifestV1` を保存し、通常ノードだけが稼働中の排他ロックを保持する。承認済みの次の世代を一時ファイルから切り替え、途中の書込みが残れば保留する。検証済み通知・同一世代の競合・保全印異常で排他を撤回し、進行中の同期署名を待つ。停止時の保全先の記録に失敗しても稼働ロックの撤回は維持する。
- [companion::attach](../../consensus/core/src/pq_accounts/trust_anchor/companion.rs) は既存のローカル入力 `--palw-gc2-bootstrap-inputs` と `--palw-gc2-bootstrap-inputs-sha256` から網・Genesis・profile・保全先・運用者固定を得る。承認済みのリリースおよびノードの稼働ロックを要求し、元の保全印と所有者ファイルの物理的な一致、原本、余分な停止記録を出力前に確認する。署名処理中は保全印の共有ロックを保持する。入出力の異常や所有者の停止を検出したプロセスは自動復帰しない。対象はUnixで同一の保全先とロックを共有できるプロセスであり、ロックを無視できる運用者は信頼境界の内側にある。
- [署名デーモン](../../misaka/pq/signer/src/main.rs) は起動時に固定した上で [要求と監査記録の署名、応答直前](../../misaka/pq/signer/src/lib.rs) に照合する。旧要求には網の指定がないため、対象鍵を同一網専用の状態ディレクトリで初回に明示固定する。以後このディレクトリの `gc2-issuer-binding-v1` があれば引数省略による起動を拒否する。[remote miner](../../misaka/palw/remote/src/bin/palw-remote-miner.rs) はAttempt・資料署名とブロック提出、[fork-choice issuer](../../misaka/palw/remote/src/bin/palw-fork-choice-issuer.rs) は認証署名と原本公開の直前に照合する。網が既知で固定版がある場合は初回から入力必須。既送信分を取り消さず、署名形式・旧受付契約・T12の起点に変更はない。
- `dfa73c54a9`、`8b01c69f33`。停止中に同じ保護済み所有者を再度開くとき、明示固定したローカル入力 `adoption.trust.recoveryReview` があれば [review_originals](../../consensus/src/model/stores/gc2_bootstrap/trust/review.rs) で旧原本と独立した承認版の記録、対象網、記録原本のSHA256と長さ、修正後profile・検査器、復旧起点・state・認証集合・未決・既払の各固定値を照合する。全原因を元の名前、長さ、SHA256で照合し、通知は保存した元原本と原因IDも検査する。候補の照合前後に再確認する。[check_review_candidate](../../consensus/src/model/stores/gc2_bootstrap/recovery.rs) は既存の復旧世代の原本・保護点・UTXO・認証index・保護点PALW全体への参照を突き合わせる。通知で使う既払の参照に対応する `pruning_inner` は状態全体への参照なので、既払専用の確定証拠としては扱わない。照合結果はログへ残し、署名許可・確定表示・停止解除・合意上の復帰を行わない。
- 回帰コードは `a_stale_owner_or_replaced_marker_cannot_resume_an_attached_signer`、`a_published_companion_lease_is_withdrawn_before_a_durable_stop`、`a_published_successor_replaces_only_the_previous_issuer_and_staging_is_a_hold`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases`。型検査・ビルド・回帰実行・実DB・署名・配備は未実施。Rust標準ファイルロックはリポジトリ固定の1.93を前提としている。
- 実値待ちは実リリースと承認済み復旧記録・全停止原因の独立照合資料。承認版の一覧は空。実装残は共有保全先に参加していない署名者・別ホスト・外部送金経路、網指定を持たない旧署名者の新規状態や全状態消失に対する外部での対象鍵の強制紐付け、全経路の再生と原因解消、二重払いなしの確認、明示された復帰profileの選択受理。実証待ちは実プロセス間の排他・異常停止・復元・再送防止。§11.8/信頼起点の実装残判定を維持する。

### §11.8.1　プロセス間停止・復旧原本のAgent Graph

公開可能な保管庫の合成例。実装案とレビューの別会話でプレビュー・承認送信SHA256を各々照合し一致。自動実行・再送なし。入力原本は作業ツリー外の証跡先に保存した。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 推定米ドル | 完了・採否 |
|---|---|---:|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `38de239f15fef8562e85637b24ff83447cf57c9ccd75f039edb7b6f1b3eecb87` | 105 | 19489（14228） | 0.780400 | 完了。読取専用の署名前検査、物理所有者の再確認、停止と共有する排他を採用。例の固有ファイル形式は採用しない |
| review・gpt-6.3-astra high | `df745e504ec5809fdc0a2eb4f04378b9d1940ee26c6ec8acd58b898b4030f8ef` | 106 | 2812（263） | 0.113328 | 完了。全原因の突合、候補の再読、部分一致と復帰判定の分離を採用。未承認の解除権限は追加しない |

追加2件の入力211、出力22301（推論14491）、推定0.893728米ドル。直前の12件を含め14件、入力1491、出力102080（推論60284）、推定4.095128米ドル。独立監査は別途必要。

### §11.8.1　別ホストの保存通知と選択履歴に沿った復帰点の確認

② `1f93b831a9` から `dd7f485a83`。① `e43e9ab5d0`・`d7e1d5b962` には②の常駐監視・別プロセス用の保全処理は未統合。これらと④ `61d47d36e9` への仮統合で本変更の競合なし。実マージなし。

1. [TrustMonitor](../../kaspad/src/daemon/trust_monitor.rs) は独立固定された起点を持つ既存の監視だけに接続する。別ホストの資料を利用する場合は事前固定のローカル入力 `adoption.trust.noticeArchive` に、別ホストの保全記録を参照できる既設の独立したディレクトリを明示する。ローカルの保全先や処分対象の保存先との重複は拒否する。未指定でも従来の通常受信とローカル監視は継続する。共有先の配備・認証・更新をこの機能は行わない。
2. [Inbox](../../consensus/src/model/stores/gc2_bootstrap/trust/mounted.rs) は初回取得後にディレクトリの実体を固定する。既存の `notice-<cause>` ごとに同一の起点・位置・上限と正規長を照合する。別ホストの停止印、保全障害、署名許可や既払の主張は受け入れない。未取得・壊れた資料・別枝ではその資料の処理を保留または拒否する。ローカルの監視ループと分けて停止時に両方を待つ。
3. 既存のP2P履歴検査枠とメモリ予約を使い、[gc2_submit_notice_v3](../../consensus/src/pipeline/virtual_processor/processor/gc2_certificate_relay_v1/notice.rs) が実際の選択状態、元の決議・権限・期限・反証を再検証する。正常な新規保全に限り既存 `Gc2CertificateBroadcast` でOriginalと公開 `G2FAULT3` 本体だけを1回中継する。ローカルの保護済み起点や支払・義務参照を囲む保存形式は送信しない。重複や単独peerの拒否で新たな権限や停止を作らない。
4. [review_selected](../../consensus/src/model/stores/gc2_bootstrap/trust/review.rs) は停止中かつ独立承認原本と運用者の再固定が一致したとき、旧起点→修正候補の保護点→書出世代の先頭→現在の選択先端で祖先関係を確認する。保護点と書出先端の位置を区別し、実際のヘッダー・DAA・RateClock・UTXO・EVM・状態・未決責任と、[保管済み世代](../../consensus/src/model/stores/gc2_bootstrap/recovery.rs)の参照を再読する。確認前後の原本、原因一式、tip、取込epoch、公表世代のいずれかが変われば結果を破棄する。別の検証器・設定を要する場合は修正版のstaging待ち。
5. 回帰コードは `mounted_notice_never_relays_local_references_or_a_rejected_or_duplicate_source`、`notice_mount_excludes_local_stops_symlinks_and_replaced_directories`、`selected_review_requires_old_target_export_and_tip_on_one_history`、`selected_review_rejects_same_tip_after_import_or_republication`。構文・差分・呼出と仮統合のみ確認した。実機での複数ホストの中継、同一履歴での再起動・Pruned・Archival比較、型検査と試験実行は検証待ち。

**実装残と実値待ち**　未接続の署名者や外部送金経路への伝達、他ホスト資料の継続配布、全停止原因の解消、既払の専用commitmentと二重払い・二重署名の不在、全差分・認証index・保持資料の修正版での再生、明示された復帰発効条件での切替は未完。保護点の内部状態rootは既払の専用証拠にはならない。受信した別ホスト資料だけで承認や解除を行わない。公認リリース、GC2CRT03通知の発効表、独立承認済み復帰記録は空のまま。新たな鍵、公開設定、T12からの移行を追加していない。

合成例だけ別会話でプレビューと送信時のSHA256一致。入力原本は作業ツリー外に保管、回答の自動実行なし。

| 工程・モデル | 入力SHA256 | 入力 | 出力（推論） | 推定米ドル | 完了・採否 |
|---|---|---:|---:|---:|---|
| implement・gpt-6.3-astra xhigh | `87c34fe251a8f35b5e57dde19589f72199f8d63f19755b8b06d23207c5ebf30b` | 90 | 20512（12352） | 0.821200 | 完了。参照専用と既設保全先の分離を採用。共有側の異常単独による停止と署名者への直接命令は不採用 |
| review・gpt-6.3-astra high | `aebac6b1198f1d53b730aa028f2a7edb8aaadfa20b455ad4c13bffa1590b573e` | 113 | 5428（335） | 0.218024 | 完了。同一tip再出現、媒体置換、読取失敗による停止解除の禁止を採用 |

今回の2件は入力203、出力25940（推論12687）、推定1.039224米ドル。Aの前18件と累計20件、入力2098、出力175616（推論99796）、推定7.041424米ドル。外部の独立監査を代替しない。

## 2026-12-29　署名対象の内部検証枠と実行時の超過

`bbee995e32`・`55d0ab7d42`・`4e19a9bf17`。11.7.1/資源と先取りは実装残。新しい本文の識別子、署名用途、承認版と発効点を決める作業はこの変更に含まない。

- [新規形式の選択](../../crypto/pq-auth/src/evm/metered.rs)と[発効表](../../consensus/core/src/pq_accounts/auth_limits/activation.rs)は空。Genesis、chain、世代、suite、登録・支出境界、パラメータと発効DAAを照合する。新規Falcon CALLではcalldata直後、公開鍵の前にDとF003内数を各3個のLE u64で置く実装案。署名に48 B全体を含める。旧EVM1/2の署名対象、通常の高保護口座の二方式条件は維持。
- [CLI](../../misaka/apps/cli/src/paid_submission/falcon/limits.rs)の `authLimitsV1` は `dynamic` と `f003` の順に各々回数、認可B、単位を指定する。欠落時は従来の申請、明示ゼロは新規申請。未発効時は鍵を開く前に新規申請を拒否する。元のowner・nonceの枠で審査内容に両方を含め、保存時と再開時に対象欄を再読。鍵交代後の受領照会は元の権限と発効点で照合。旧申請のdigestは維持する。
- [選択履歴と実行](../../misaka/evm/core/src/mldsa_verify/work.rs)では元ブロックの全経路先取りと別に、選択EVM列を検査する。個別候補の検証前に同じ原本から枠を再現する。失敗・重複・gas上限除外による繰越なし。規定gas支払後に入力長と方式別固定長の大きい方を課す。子の失敗でもUを戻さず、超過後の検証を呼ばない。外側の成功時は状態確定前にRevertへ変え、元の失敗・gas不足を保持する。直接F003も最終結果を照合する。署名欄のない履歴やeth_callは計測のみ。候補照会の `f003Work` は実行前の不成立をnullで、実行したが未消費のときは三軸ゼロで示す。
- `manifest_limits_require_two_exact_triples_without_duplicate_or_null`、`candidate_work_distinguishes_skipped_unmetered_and_failed_checks`、`legacy_work_is_observed_without_new_limits_and_oog_retains_its_result` と上表の回帰を追加。実行は①。旧形式の共存条件、PALW固有の認可、複数搬送元にまたがる全経路の合算、SDK側の入力、実装別作業領域と正規義務の収容、再編と両IBDの実測を残す。

## 2026-12-29　複数の搬送元にまたがる認可の先取り

② `bcc3238c5c`、起点 `09fdd7893e`。11.7.1/資源・先取りの両方が実装残。発効表は空のまま。T12を含む旧ブロックの認可や手数料を変更しない。

- [native入力と同一取引の集計](../../consensus/core/src/pq_accounts/auth_limits/source.rs)から[PALWの形状検査](../../consensus/core/src/pq_accounts/auth_limits/palw.rs)と[MAD2](../../consensus/core/src/pq_accounts/auth_limits/palw/mad2.rs)に接続した。通常のヘッダ文脈、元ブロック、候補選択の各入口で共用する。bond登録本人とoperator所持、能力変更、引退、資本配賦、旧市場の売買、TB1 Ready・Release・PANEL、MAD2登録同意・定足数・対立証拠、MOE3役務票、BMR1制御・再審・廃止、burn解除の本人または定足数を本文別に計上。台帳から読む鍵、同一鍵、cache hitでも各署名を全長で数える。席で署名する場合と、単一の署名の下に複数のshareを含む場合を区別した。既存の署名者、定足数、期限と成立条件は元の検証処理で確認する。
- [EXEC close](../../consensus/core/src/palw_tb1/exec_close_carrier.rs)は `authorization_count` が既設の `RecordBytes::read` で署名配列の確保に先立ち、各登録の所有者と付随するquote同意を数える。GC2の可変長Court包絡と旧固定長の判別は `acef930879` の扱いを継承。
- [選択時の合算](../../consensus/src/pipeline/virtual_processor/processor/auth_limits.rs)は `calculate_utxo_state_relatively_inner_v1`、`calculate_virtual_fold_v1`、署名済み候補の再投影、receipt組直し、隔離専用の原資再生から呼ぶ。UTXO検証の前に、受理ブロック自身のsystem操作と、通常またはGC2実効順の各搬送元のnative・口座・PALW・EVMを一つの枠で検査する。自身の遅延EVM列や過去のsystem操作を重ねない。許可のないRoundではnative側はcoinbaseのみ。元のブロック全体の検査とEVM実行時の独立検査も維持。重複・不成立を理由に枠を戻さず、履歴再読では毎回同じ順序から枠を再構成する。
- 読めない原本やcommitmentの不一致はローカル保留。上限を超えた選択候補は不採用。仮想候補のみに任意の親があれば、同じ選択親単独でDAA・実効順・EXECを一度再構成する。必須部分だけで収まらない場合は保留し、選択済みの親や履歴を書き換えない。
- 回帰コードは表の2件と `bond_owner_operator_and_referenced_capital_key_have_distinct_costs`、`panel_and_native_share_one_transaction_limit`、`qualified_dealer_shares_are_not_separate_signatures`、`close_preflight_counts_each_owner_and_only_present_quote_consents`、`court_close_reopens_the_exact_variable_context_without_widening_fixed_contracts`、`retry_only_a_prospective_merge_with_optional_parents_and_complete_sources`。構文、呼出箇所と差分のみ確認。① `916ab62167`・④ `61d47d36e9` と仮統合した範囲で本変更の競合なし。①の別担当2箇所には競合あり。
- 未完はPALWの未対応搬送（例としてOriginal、Courtの再参照、QF1、MOE3受賞）、ヘッダ・coinbase固有の認証、選択順やRound許可決定時点の検証も含む全経路での先取り、SDK、作業領域の実測と全既存義務の収容確認。旧ML-DSA-65の価格を推測しない。旧形式ではF003を含む内部検証の最大回数・失敗時の認可Bを既存上限に収める保証がない。`legacy_capacity` の発効保留を維持し、旧形式にDを補わない。公開識別子や発効点の設定、再編・IBDを含む型検査と実行確認は未実施。

Agent Graphの共通予算で合成例を別会話に送信し、プレビューと送信SHA-256を照合。出力は推論を含む。先の2件の入力候補はプレビュー段階で除外して送信なし。

|工程|SHA-256|入力|出力（推論）|推定米ドル|状態と採否|
|---|---|---:|---:|---:|---|
|implement xhigh|`174b8583da933571fa66132c31084d0cf5ff9240a8f1f8f752e8b3c3e69388e2`|92|15256（9212）|0.610976|完了。物理的出現順の集計と失敗時の未確定枠破棄を採用。日次枠・独自IDは不採用|
|review high|`fa434424115c59de882f4fd161751587f2c11d57ad5bb28a7e0aa33e5c5522f6`|103|3337（246）|0.134304|完了。旧形式の最大値が不明なら発効を止める条件、ネストと再試行の境界を照合。独自の上限追加はなし|

今回2件、入力195、出力18593（推論9458）、推定0.745280米ドル。A累計22件、入力2293、出力194209（推論109254）、推定7.786704米ドル。独立監査と実証は別判定。

### R03・R04 追補　PALWの署名とOriginalの再参照

② `c569d81e92`。両行とも実装残。発効表、契約、価格を変更していない。① `916ab62167` と残件表 `dd1427441d` に対する仮統合では他担当の `positive_assignment_funds/terminal.rs`・`delivery/runtime/sites/archive.rs` に競合。④ `61d47d36e9` は競合なし。担当16ファイルの構文と差分を確認した。型検査・回帰実行・実動は未実施。

- [ヘッダ](../../consensus/core/src/pq_accounts/auth_limits/header.rs)は `check_pow_algo_id` から可変配列の展開前に本数と固定長を確認。PAV2・PXR1・PXE2・PFS3・PNR9は各1、PFS4は執行者と構築者の2、PAV3はbase、各提供者、seal。ブロック本体と選択時の各予算にも合算する。
- [QF1](../../consensus/core/src/pq_accounts/auth_limits/palw/qf1.rs)は旧Originalの1署名にGC2 O1/O2で別の拘束署名を追加する。EXEC登録のGC2CRT03では所有者・支払者に加えて、契約中の各承認を `authorization_count` から数える。通常・高速の役務同意、Panelの受取人・不一致・資料要求も既設のML-DSA-87で合算する。入力の認可は個別に加算する。
- [選択・再生](../../consensus/src/pipeline/virtual_processor/processor/auth_limits.rs)でFinal、MOE3、旧受賞の開示、Court、分割・パラメータ搬送から親の受理記録を引く。`qf1_source_block_at` と `verify_accepted_body` で保存元を確認し、同じ参照のOriginalを元版で再計上する。参照単体には新たな署名を割り当てない。明示要求と開示を重複計上せず、候補が競合する場合は各試行に予算の写しを使う。未取得の保存原本は局所不足として扱う。
- 追加回帰は `receipt_budgets_both_approvals_before_opening_the_vectors`、`reopened_original_prices_the_signed_version_and_rebuilds_from_bytes`、`court_registration_charges_all_actors_and_bounds_the_length_fields`、`only_one_explicit_work_or_court_request_owns_the_reopen`。既設の競合候補回帰にも要求元の照合を追加した。
- 未接続はCourtの状態遷移に伴う追加の `Registered::reopen`・`origin::reopen` と供給者同意の再検査、各搬送を伴わない内部呼出しの累積枠、旧方式の最大検証量と発効境界での全経路の再生照合。登録時の承認計上だけで後続の再検査を済ませた扱いにはしない。未設定の発効値、価格のない方式の換算、公開許可は追加していない。

合成例のみのAgent Graph。送信プレビューと承認SHA-256は各回一致、別会話。外部回答は直接実行せず、実装と回帰は手元で作成した。

|工程|SHA-256|入力|出力（推論）|推定米ドル|状態と採否|
|---|---|---:|---:|---:|---|
|implement xhigh|`290d4ba0bf4a36a770065af7958e6bfc2f5db2d3ec7b67a6764c55624da5cc7c`|95|8481（4634）|0.340000|完了。原本の再検査費用を検査前に加算する案を採用。仮の単価は不採用|
|review high|`b8c77dc942dae857c93ba35705d83077e0c7fb7207c6bd71e1c1d721d75df8fb`|113|2820（240）|0.113704|完了。選択した契約版の別署名を区別し、参照自体には署名を仮定しない条件を採用。業務規則の変更なし|

今回2件、入力208、出力11301（推論4874）、推定0.453704米ドル。A累計24件、入力2501、出力205510（推論114128）、推定8.240408米ドル。

## 第189回　認可の先取りと独立復旧

[根拠と対象回帰](t13-implementation-finish92-handoff.md#handoff189)。R03・R04の原行のうち認可量の合算・予約・失敗処理・再生・発効判定を実装確認へ変更。旧義務を収容できない構成は空表のまま発効保留。資源実測はR63。独立承認後の全writer復帰はR05・R17に残る。
