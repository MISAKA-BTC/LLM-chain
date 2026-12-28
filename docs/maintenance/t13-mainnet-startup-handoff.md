# T13 Mainnet 初期設定と発効処理の引継ぎ

2026-12-28、Codex④。基点は `codex/t13-integrated` の `1eead6e7f12c379d87ad2e7a0c3a7abe6e520c98`（`65908387e3` を含む）。専用ブランチは `codex/t13-mainnet-startup`、実装は `540a8c347648f757aa4ea867aa1c8e3fd4b053f5`。統合担当はこの差分と本書を一緒に取り込む。統合先 `4b9d29a66928a351aa4e199140ae3c7e2675814f` との実装差分は `git merge-tree --write-tree` で競合なし。実際の統合、候補固定と実証は未実施。

**現行の配布設定は有償運転不可。** 従来のhash-only起動は維持する。有償役務の要求があると、未設定のGenesisを理由に書込DB、holder、workerより先に拒否する。部分設定を無効扱いにして起動することも禁止する。承認済み値を入れる先は下記の型付き配布設定と後続の公開履歴。網ごとに実装や配布バイナリを分けない。

## 統合箇所と段階判定

- ①は [設定解決](../../kaspad/src/daemon/startup.rs)、[配布設定](../../consensus/core/src/config/params.rs)、[初回配賦](../../consensus/core/src/palw_bond_budget_v1/first_lead.rs)、[初回EXEC](../../consensus/core/src/palw_bond_budget_v1/first_exec.rs) を引き取る。通常の `create_core_with_runtime_inner` は一度読んだParamsを検査と構築に使う。起動引数反映後に網、Genesis、params ID、schedule IDを再照合する。初期登録だけを行う `enrollment_params` も同じ設定を通す。EXECの有効性は毎ラウンドの `realtime_exec_active_at` で再判定する。
- ②は [管理DB](../../consensus/src/consensus/factory/mainnet_history.rs) と [Factory起動](../../consensus/src/consensus/factory/startup.rs)、[UTXO取込](../../consensus/src/consensus/utxo_set_override.rs)、仮想処理の `first_exec_headers_v4` を照合する。履歴は既存の管理メタデータのpropsに `mainnet/activation-history/1` として保持する。値はGenesis 64バイト、行数u64、各行の開始DAA u64とparams ID・schedule ID各32バイト。整数はリトルエンディアン。初期行は0。別網・別Genesis、既存行の変更・削除、既存有償世代の履歴欠落、新規境界が選択ヘッダーDAA以下の場合は拒否する。元の配布版と発効ファイル、管理DBと対応世代を組で復元する。初回生成前の空ディレクトリは孤立世代がなければ再開可能。読取専用検査後、世代ロック下で再検査し、同期保存後に処理を渡す。ローカルの行は合意の認可根拠にならない。
- ③は [公開設定CLI](../../misaka/apps/cli/src/public_gc2.rs)、[ウォレット](../../wallet/core/src/tx/consensus.rs)、有償登録と初回EXEC見積りを確認する。CLIの事前検査とノードはオリジナルのJSONバイト列を [共通読込](../../consensus/core/src/config/params/mainnet_activation.rs) に渡す。重複キーを消す再シリアライズを先に行わない。旧契約は受理ブロックの `consensus_params_id_at_role_cut` と保存された責任・期限で再生する。
- 静的に確定するのは入力、容量規則、認可の前提と起動経路。起動時に判定できるのは実際の配布物との一致、要求役務のローカル鍵と担保・手数料候補、保存世代と履歴。選択UTXO、担保の現在状態、役務選出とReady、採掘許可、配賦受理、発効・予約、実際の残容量、Job受付は選択枝ごとに再照合する。Genesis登録だけではこれらの権利は付かない。

## 承認済み実値待ちと再開条件

1. 資産管理者と運用者が [premine](../../consensus/core/src/config/premine.rs) と `PALW_MAINNET_GENESIS_BONDS` に順序付きの `PalwRcGenesisBondCard` を提供する。各行は一意の0〜39のindex、別々のML-DSA-87公開鍵各2592バイト、bond鍵で手数料を使える64バイトの支払先。担保額は `PALW_MAINNET_GENESIS_BOND_COLLATERAL_SOMPI` のu64。初期登録なしのBASE回復は空配列とNoneの組を使う。実在しない登録を作らない。総額100億BILIの内訳に担保・手数料を含める。秘密鍵は配布物に含めない。
2. 統治・役務担当は `first_lead::Policy`、`PaidTb1Profile`、`ModelGovernanceProfile` の実値を提供する。初回枠、原予算digest、前身planとparams、段階別容量、Panel、難易度とtarget、Court、BMR1、MAD2の資料・期限・権限を含む。[mainnet_paid_payload](../../consensus/core/src/config/params/startup_protocol.rs) で元の網マーカー、FIRSTL01、FOW1TB01または02、MAD2MP02の順に組み、[mainnet_candidate](../../consensus/core/src/config/params/startup_genesis.rs) でbits、Merkle root、UTXO commitment、Genesis hashを再計算。照合した値だけをGenesisに固定する。
3. モデル・実行担当が基底artifact root、必要な追加root、[mainnet_tir::PINNED](../../consensus/core/src/config/params/mainnet_tir.rs) を提供する。Genesis、資金付き基底objectsとcatalogのBorsh、class ID順のartifact・TIR本体・対応bond index、最終root、GenesisWorkV1の列、容器発効点、lane・費用・役務容量、予算・配賦、GenesisExecの開始DAA・価格・枠数を照合する。現行の1ブロックのTIR登録上限を守る。初期TIRの有償JobはP2後のGenesisWorkとFastJob。追加モデルのHEX64には通常のMAD2 YESが必要。
4. 配布審査担当が [startup_protocol::APPROVED](../../consensus/core/src/config/params/startup_protocol.rs) に、対象Genesis、各Fence、Court実測と方針、G14・kernel・認証の各審査記録、Falcon導入前のparams IDとschedule IDを固定する。審査記録は既存の型で対象Fence、Genesis、DAA、source commit、evidence、reviewを照合する。MainnetにはT12用記録や免除を流用しない。初回Falconは [pq_fence::mainnet::APPROVED](../../consensus/core/src/config/params/pq_fence/mainnet.rs) のFirstLaunchに前後両ID、Genesis、EVM開始、登録・支出境界、LaunchRulesが必要。
5. 公開移行担当はROLE世代の完全な契約から始め、Court、P2、Minimal、後続契約を順に提供する。入力は `--override-params-file` に渡す4 MiB以内の完全な公開export、または初期の世代単独指定。各段階の前身、選択親・状態root、監査資料と日程を固定する。MDC-24と新しいCourt回収にはCourt v4とP2 v4、[移行履歴](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs)の承認済みBookとdigest、責任方針、発行済みIDと旧債務、funding calendarが必要。旧版の発効を新制度の準備完了と表示しない。

## 現行20組と回帰の対応

[原則](../PRINCIPLES.md)、同番号の[現行RFC](../rfc/README.md)と[ADR](../adr/README.md)を適用する。節番号はRFC。以下は担当範囲の通常入口、保持する状態と期待結果。回帰名は新規と既存を含み、合格結果を示すものではない。

| 番号・節 | 入力から受渡し、保存・復元、拒否条件 | 回帰名と期待結果 |
|---|---|---|
| 0001 §§3.1, 9.3–9.4, 10.5.1, 11 | 配分からGenesisを再計算。FirstLaunchの原契約、権限表と登録・支出境界を再読 | `funded_mainnet_assembly_checks_the_actual_registered_rows`、`first_launch_binds_boundaries_and_forbids_migration`、`unconfigured_mainnet_restore_cannot_inherit_falcon_or_t12_rows` で混入拒否 |
| 0002 §§1–4 | Catalog.openでclass・能力・登録費用とartifactを照合し登録列を復元 | `genesis_capabilities_only_extend_the_declared_funded_seats` で対象外bondを拒否 |
| 0003 §§1–4 | tokenizer、容器、仕事の記述をverified_workと原登録で照合 | `work_openings_must_cover_the_exact_class_inventory` で欠落・余分を拒否 |
| 0004 §§2–5 | GenesisWorkをP2で取り込み、FastJobの受付で仕事識別子を再読。登録からTicketを発行しない | `genesis_delta_requires_first_crossing_even_on_a_daa_jump` で飛越時も一度だけ適用 |
| 0005 §§1–7 | 実行規則と資料契約を保存し、容器の差替えを拒否。QF1保留を維持 | `genesis_commitment_covers_meter_container_disclosure_and_fence` で各項目を識別 |
| 0006 §§2, 4–7, 9.2 | 有償Genesisの前身・鍵・容量から復旧。ROLEと新規leaseの境界を選択枝で判定 | `mainnet_role_generation_requires_the_funded_autonomous_predecessor_and_its_own_cut`、`certified_fence_is_explicit_and_old_receipts_keep_their_prior_identity` で旧受付を維持 |
| 0007 §§1–6, 16 | 初期登録と追加認可を分離。common_admissionの初期市場、追加時のBaseCompatibleとBFT_DECISION、採択後の登録を再読 | `genesis_zero_cut_opens_once_without_an_enrollment_or_addition_vote`、`a_p2_inventory_cannot_authorize_a_genesis_class` で架空の投票・再開設を防止 |
| 0008 §§1–3, 7 | G14の1席完全再実行、資料開示、受付時のPanel版と期限を維持 | `original_acceptance_controls_panels_across_the_migration` で元の選出条件を保持 |
| 0009 §§1–7 | 元のCourt時計と後続Court、P2、Minimalの時計をcheck_openingで照合 | `court_alone_preserves_prior_clock_and_grants_no_market_or_cycle` で先行解禁を拒否 |
| 0010 §§1–6 | 資料在庫、独立搬送、分割費用、保管、post-Final責任と両担保を設定・再読 | `winner_stock_must_cover_both_sources_and_evidence_before_a_profile_can_start` で不足拒否 |
| 0011 §§1–4, GC2 | 旧認証を受付版で保持。新規はG14と公開Court、GC2各版の条件で認証 | `arming_reviews_cannot_cross_genesis_or_replace_a_fence` と `mainnet_p2_binds_the_calendar_and_exact_predecessor` で別網・別前身拒否 |
| 0012 §§1–5 | 担保・配賦・初回Leadと新規EXECの履歴を同じ予算journalで再読 | `genesis_lead_and_new_exec_have_disjoint_histories_and_one_epoch_limit`、`ordinary_reservation_before_first_exec_and_before_weight_remains_spent` で二重取得拒否 |
| 0013 §§1–4 | MWA1は提案段階。既存の仕事の識別・計量から発行や採掘資格を付与しない | `native_row_roundtrips_without_granting_a_vote_or_eligibility` で復元後も権限なし |
| 0014 §§3–9 | 有償対象、共有容量、予定表、選択アンカー、MinimalのEXEC annexを確認 | `mainnet_schedule_requires_its_own_paid_service_and_selected_anchor`、`exec_needs_the_explicit_later_market_contract_and_preserves_both_predecessors` で先取り拒否 |
| 0015 §§1–7 | Genesis UTXO取込と決済元の初期台帳を固定。後続は通常の受賞・成熟・決済frontierで判断 | `mainnet_import_rechecks_the_same_ledger_and_never_repairs_bad_pins` で誤った初期値を自動修正しない |
| 0016 §§2–7, 11–12 | 全モデル係数1.0。MOE3、8桁POSITION、上場、連続板、MDC-24の履歴を同じ帳簿で復元 | `mainnet_market_needs_the_adopted_parent_and_later_payment_cut`、`v4_opening_needs_approved_mdc_history_before_market_or_split` で履歴欠損と早期払出を拒否 |
| 0017 §§1–7 | 責任方針と受付版を固定。P2 v4以降の新規Courtは40/60、旧契約は49/51を維持。BMR1廃止対象は100% burn、検証担保を保護 | `finder40_uses_p2_cut_and_the_original_court_policy` で元契約を維持 |
| 0018 §§1–2, 5–7 | Factoryで管理履歴と選択ヘッダーを再読。保存点で初期登録・予算・旧契約を照合 | `management_cold_reopen_preserves_the_original_history_and_archival_mode`、`restart_retains_each_prior_cut_and_rejects_retroactive_extensions` で後退・遡及拒否 |
| 0019 §§1–5 | daemon、CLI、Walletで網・発効文書、役務・再開理由を共有 | `hash_only_default_is_readable_but_cannot_start_paid_duties`、`exact_export_preserves_nested_predecessor_and_refuses_duplicate_keys` で誤設定拒否 |
| 0020 §§6–7, 12.3, 12.7、3網同値 | 配布設定、T12履歴、隔離入力を区別し、同じ登録・UTXO・予算・契約検査を通す | `shipped_genesis_reopens_unchanged_and_rejects_partial_replacements`、`mainnet_default_entry_points_share_the_release_and_schedule` で再起動時の3識別値一致 |

## 追加回帰と実証担当への依頼

実装コミットでRust 51ファイルと新規 `#[test]` 25件。表にない追加回帰は以下。各回帰の対象は同一コード版。

- `paid_genesis_payload_reopens_exact_first_lead_and_original_recovery` で原契約の前・一致・後、二重trailer、別権限を検査。`stable_mainnet_root_and_no_cross_network_history` で異網の発効履歴を拒否する。
- `rejects_partial_cross_network_duplicate_or_unfunded_allocations` と `approved_order_fixes_fee_outputs_and_reconstruction_uses_the_header_scheme` で不足・重複、順序による支払先、ヘッダーのUTXO方式を照合する。
- `genesis_models_need_unique_nonempty_id_and_artifact`、`old_profiles_cannot_gain_autonomous_genesis_authority` でID・rootの重複と旧権限の拡張を拒否する。
- `genesis_exec_has_its_own_boundary_and_no_migration_census` と `delayed_exec_does_not_take_ordinary_room_from_an_already_full_epoch` でT12移行表の混入と通常枠の事後減額を防ぐ。
- `empty_management_directory_is_retryable_but_an_orphan_generation_is_not` で初期化中断と管理行のない世代を区別する。

**実装残件**　④の採択済み設定・受渡し範囲で静的確認から特定できた未接続は修正済み。実値を入れた有償Genesisから全段階を通す成立性は未確認。①の処理本体、②の同期、③のクライアント全体の完了判定は含まない。独立した発効判断が必要な事項として、RFC-0006「初回からの選択辺」の新規則ID・署名対象・予約・境界は別途採択を要する。公開設定で隔離用edge_commitmentsやfollow_planを許可していない。T12専用G1-316をMainnetへ転用しない。公開EXEC v2の許可、QF1のREVIEW_HOLD、独立監査、署名・送金・配備・公開発効はいずれも変更していない。

**検証待ち**　④では `rustfmt --edition 2024 --config skip_children=true --emit stdout` で全変更Rustファイルを構文読込し、`git diff --check` を確認した。型検査・ビルド・試験実行・実DB操作は行っていない。実証担当は統合後の固定版でcore、consensus、kaspad、CLI、walletの型・対象回帰、同一配布物の3網切替、発効直前・一致・飛越・直後、旧契約回収、空DB・再開・再編・Pruned IBD・Archivalの4台一致を確認する。新規会期ごとに[46項目](../devnet/verification-46.md)全行を開始前に台帳化し、証跡、未実施理由、再開条件を保存する。初回Final、自然受賞、拘束と成熟、UTXO決済、再投資、後続Jobの無人受理、全体完成、公開再現を個別に判定する。

## 合成例によるAPI利用台帳

共通Agent Graph、GPT-6.3 Astra。実装案はimplement・xhigh、別会話レビューはreview・high。送信前に最小の合成例とpreviewのSHA256を照合。主担当の初回previewは入力検査で停止し、修正後の送信分だけを計上した。全8件完了、入力1,161、出力57,816（推論28,140を含む）。各行は入力／出力（内数の推論）。回答の自動実行は行っていない。採否と手元の検査を区別し、独立監査の証跡には含めない。

| 担当・工程 | 送信SHA256 | トークン | 採否 |
|---|---|---|---|
| 主 implement | `476e761c8995562582c8972306fcd44c08735002b66e5fa5537e4de942fa9d4b` | 116／15362（7888） | 行数と全履歴の前方一致、遡及拒否を採用。独自DBは不採用 |
| 主 review | `88a6d9a03bc7176327a146cd7b7ae6707f162b9c4b86c75e2f624fa3d44c6552` | 158／3646（234） | 世代ロック下で再検査、同期保存、履歴欠損拒否を採用 |
| Genesis implement | `002768a3814c6ce4e6c0b5390c564d8b4538a1912dae9a3f65ec776e210d0f34` | 127／8880（5746） | 重複、上限、順序の検査を採用。合成資産の流用なし |
| Genesis review | `2cc257859423aaa0ff103af5e84f00f7755165559c5c83cbaf1415e17e0602e0` | 144／1401（190） | 余分な出力、登録鍵の差替え回帰を採用 |
| 登録 implement | `d155540dec4dbbbca5b01381b223ca94acd1426e1dcd679d4735c5d4c1b96970` | 124／6281（3323） | 完全一致と全体拒否を採用。部分集合の受理なし |
| 登録 review | `ffc47e72d72ceecb155b5d2a566f78557751f1b71e7f078b7ab7a7d7d45be452` | 168／6328（376） | 境界飛越、重複開設、復元時の債務と権限を照合 |
| 発効 implement | `08de7bac0f1ebc3192d4593d90f21b2f8e6b7aa1eed27b789745b13cc197b756` | 125／14385（9738） | 前身一致と重複拒否を採用。独自の認可IDは不採用 |
| 発効 review | `7da33a7b07c8cd261658d8fb9340520853c2372aa980d8baf040ade445b0f417` | 199／1533（645） | 入替拒否、後続版の追加、Falconの独立境界を採用 |
