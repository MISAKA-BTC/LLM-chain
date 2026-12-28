# T13　起動、初期登録と発効履歴の引継ぎ

2026-12-28　Codex④　[担当仕様](t13-codex4-launch-readiness-goal.md)・[進捗](../../PLANS.md)

専用ブランチ `codex/t13-launch-readiness` の基点は `7f4ecb9d43bb16ed07e933a3a62054105abaad2e`。統合基点 `61f1e406cfe6247d28a9f9e44fd5b542e74e341a` と `62be74fcbe`、`a3e6413d8f`、`32c9bff7c5` を含む。GC2の退役世代、v11移行、返金先再確認、発効後の欠落の修正も `6b05654b3a`、`7437de771b`、`083cac286c` として既に含む。

実装末尾 `16b8c7b66311ae84c83da677a3a938ef294b8c87`。Rust 38ファイル、追加2,431行、削除405行、新規回帰26件。基点差分の構文と空白を静的確認。統合 `ad8213dfd4fdb7c11e75c4caa80ae972342f3ae1` との `git merge-tree --write-tree` は競合なし。仮マージのツリー `632130011f8f74c3d7824b7d577814c70fbc3735` でも対象38件を `rustfmt --edition 2024 --config skip_children=true --emit stdout` で構文確認した。実マージとpushは行っていない。

## 適用範囲と判定

- [原則](../PRINCIPLES.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md)、[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md)、[網間同値条件](../devnet/network-parity.md)に従う。[既存起動](t13-mainnet-startup-handoff.md)、[契約別認証](t13-credit-finality-handoff.md)、[資産保全](t13-asset-recovery-handoff.md)の受付条件・署名条件を引き継ぐ。
- 実装の対象は配布済みの網と、専用の検査を通した隔離プロファイル。T13は独立Genesisの承認・配布待ち。`shipped_network` は未承認のsuffix 13を明示拒否する。T12のGenesis、TB1計画、残高、履歴、DB、IBDを代入しない。T12固有のG1-316は発効させない。現行Mainnetのhash-only起動を保つ。未承認の有償Genesisや数値を補完しない。
- 事前検査は起動できる構成かを返す。選択された担当、承認、当選、実資金、署名許可、有償運転の成立は保証しない。新規受付は実受理時点、旧債務は受付時の契約と原期限、登録と支出は各境界を使う。隔離条件は公開条件へ引き継がない。
- ④の担当実装と回帰定義は完了。型検査、ビルド、試験実行、実DB、実鍵、署名、支出、実動合否、監査、公開発効と配備は今回の対象外。Mainnet公開判断は保留。

## 通常経路と復元

番号は下の回帰索引。各行の右端は次の固定候補で測定する条件であり、今回はすべて未実測。

|対象|入口と消費先|保存・再判定|回帰|未実測条件|
|---|---|---|---|---|
|起動と登録|[daemon](../../kaspad/src/daemon.rs) の通常起動と main の `enrollment_params` → [configured](../../kaspad/src/daemon/startup.rs) → resolve、引数検査、runtime_config、prepare、inspect|網とGenesis、paramsとscheduleの両IDを確定。private factoryは検査済み設定に対する再上書きを拒否。起動時に設定ファイルを一度だけ解決|2,4,5,12,13,17,19|同じ配布物で3網を切替。別網の設定と独立Genesis混入を拒否|
|段階別の判定|[readiness::evaluate](../../kaspad/src/daemon/startup/readiness.rs) → Report、require_requested → daemonのログ、起動拒否、EXEC worker設定|各段階の契約、版、開始DAA、必須性、理由、再開条件を返す。選択無し・取込中はeffective無し。静的確認、選択待ち、発効待ち、隔離限定、非該当、未採択、不足、異常を分離。判定を許可として永続化しない|12–20|最初の選択、将来発効、再編、選択状態を失った場合の表示|
|担保と支払元|check_identity → [genesis_initial_utxo_set](../../consensus/src/consensus/utxo_set_override.rs) と panel の手数料下限 → producer / panel|選択網の初期出力、予約済み担保、所有者、支払先prefix、palw-fee-outpointの候補。公開入力の検査後に鍵を照合。BASE専用で起動した場合は自動昇格しない|14,15,19|実際の担保、支出済みUTXO、再編後の系列と支払可能額|
|登録、役務、資源|[palw_duty_preflight_v1](../../kaspad/src/palw_duties.rs) → [enrollment_plan、court、holder](../../kaspad/src/palw_tb1_holder/resident_preflight.rs) → 各openとworker|公開計画、役務分離、ReadyFeesの鍵なし読取、予算と署名済み権限、アーカイブ・待機・移管を照合。実際の担当と残高はworkerで再取得|13–15,20–25|原期限、予約競合、実効容量、署名者と選出の一致|
|発効と旧契約|[network_history、contract_at](../../consensus/core/src/config/params/mainnet_activation/network.rs) → [同一writerの両ID](../../consensus/core/src/config/params/identity.rs) → 管理DBと起動表示|Genesis行から昇順でDAA以下の最終行を選ぶ。前進専用カーソルを持たない。履歴に固定された契約内の登録・支出境界は別々に判定|1–5,8,16,18|境界前後、飛越、巻戻し、過去の受理済み契約の再読|
|再起動と同期|[preflight_selection、require_history](../../consensus/src/consensus/factory/mainnet_history.rs) → [prepare_writable_for_startup](../../consensus/src/consensus/factory/startup.rs) → Factoryの再開 → [try_make_active](../../consensus/src/consensus/ctl.rs)|Mainnet既存行は維持。Dev/TestのConsensusV2は網名とsuffix、Genesis、各DAAと両IDを `palw/activation-history/1` に、必須印を `palw/activation-history/required` に同じ管理書込みで記録|6–11,16|Pruned・Archival、中断再開、現用世代切替と同一DAA別枝|
|Jobと毎秒EXEC|[offer_scores](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) → KEY保護、候補世代再確認。exec_cut → [realtime_active](../../kaspad/src/palw_round_producer.rs)|新規Jobは候補子のDAAを照合。EXECはpayload、実スケジュール、適用時の市場とannexが揃う時点でも `realtime_exec_active_at` を使う。workerは各回で選択親と許可を再確認|14,19,26|Blue飛越、DAA据置、同時負荷、実受理と取消|

**管理DBの互換条件**　既存の履歴を削除、変更、遡及追加しない。未登録履歴の例外は旧Devnet無suffixまたはTestnet-11/12で、配布版とGenesis・契約列が一致し、現用DBのPALW tipがある場合に限定する。履歴必須印だけ残った場合、別網混入、破損は拒否する。T11の起動拒否は維持。既存の私設DBで元の履歴が確認できない場合は起動を保留し、元の整合した保存世代と配布設定の復元を運用担当へ引き継ぐ。管理行の捏造や別網からのインポートは行わない。

**再同期の境界**　ヘッダー先端と実行済み先端を別々に検査する。両方のDAAより後にある追加だけを受け入れる。取込中は履歴を延長しない。登録時に管理情報と選択先を二度読みし、変更中、ヘッダー先行中、履歴保存待ちでは登録を保留する。新規DBでの初期登録は元の計画を検査する。世代公開前にDBの実体、ディレクトリ、Genesisと永続履歴を再確認する。初期登録だけでGC2の復旧状態をインストールしない。

## RFCと同番号ADRの対応

[現行RFC](../rfc/README.md)・[同番号ADR](../adr/README.md)の採択条件とこの差分との関係を示す。番号は実装済み機能の合格件数を表さない。

|組|今回確認する条件と引継ぎ先|
|---|---|
|0001|配布網、Genesis、両ID、Falcon登録と支出、世代とsuiteを分離。実際の認可は②の口座処理|
|0002|モデルのartifact入力とTIRの固定資料を検査。実際のdigestと実行可否は通常loaderとworker|
|0003|Jobの受付設定、原時計、資源と署名済み権限。tokenizerと生成入力はJob契約|
|0004|Ticketと仕事IDを選択状態で照合。再編で以前の許可を再利用しない|
|0005|有償契約と非報酬QF1を区別。非報酬はREVIEW_HOLD|
|0006|TB1の元計画、受付起点の世代交代、再開窓とKEY保護。旧契約を保存|
|0007|BFT承認と登録済みモデルを照合。MAD2初回の発効と元の名簿を分離|
|0008|G14の担当・資料・予備順の判定は元の受付条件。起動設定だけでは承認できない|
|0009|Court、公開反証、Finalは元の時計と権限。専用の資料資金を検査|
|0010|資料提供費、保管領域、独立担当と公開設定の分離|
|0011|受付時のG14と旧契約の互換を維持。新規creditを起動条件から付与しない|
|0012|用途別担保と支払元、初回枠、原期限。処分は既存の裁定と会計|
|0013|MWA1は未採択。予算・報酬・起動許可の前提にしない|
|0014|EXEC v2、スケジュール、候補時点のKEY保護、許可と予約。実収録は①|
|0015|受賞とGC2成熟、未決責任と決済を別判定。実際のUTXOを再照合|
|0016|TX・MOE3・POSITIONの発効を照合。資産移動と再投資は①の市場と③の読取経路|
|0017|モデル停止・解除・恒久廃止は選択状態を再取得。起動で旧権限を復活させない|
|0018|GC2・Minimal、管理履歴、Pruned・Archivalの同期中断と世代公開を照合|
|0019|段階別の理由と再開条件を通常ログへ出す。口座とクライアントへの表示は③|
|0020|独立Genesisの配布設定と通常経路を統一。隔離と公開承認を分離|

## RFC-0020の次会期への引継ぎ

[3網共通化](../rfc/0020-devnet-release-and-migration.md)の7項目と[自律運転](../rfc/0020-devnet-release-and-migration.md#palw-liveness)の7項目を別々に追う。各行とも静的な接続確認まで。未配布網の実動には承認済みの独立Genesisと契約が必要になる。

|番号|3網で照合する対象|自律運転で必要な証跡|
|---|---|---|
|1|同一契約のTB1から決済までの通常処理|TB1の初回権使用後、唯一の後継による非常復旧、重複防止|
|2|隔離用の準備、時計、観測と通常の役務処理の分離|G14予備順、無応答、遅着、全席停止、原期限と一回承認|
|3|同一配布物と起動設定の切替、異網拒否|工程別の資源解放と未決担保の保持、満杯時の進行|
|4|実際の選択親子列、Blue飛越、DAA据置と混雑の再現|Finalの冗長搬送、署名前後の停止、反証、費用の一回性|
|5|新規TB1の実受理起点と旧履歴の分離|期限直前・一致・直後、予備切替と最大入力での受付|
|6|共通予約と収録、既存義務の保護、受理・取消|TB1・PANEL・G14の遅延先からの独立性、送信予算|
|7|再起動、再編、同期後の状態・会計・期限の同値性|初回専用枠の実発効境界、同時配賦・片側不足・既存予約|

[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を次会期の対象に維持する。今回は試験会期を開始していない。①は固定したソースとバイナリで事前検査、対象回帰、4台の選択点比較、Pruned・Archivalの中断再開、複数GC周期を測る。初回Final、自然受賞、報酬拘束・成熟、UTXO決済、再投資、後続Jobの無人受理、全体完成、公開再現を個別に記録する。

**承認・統合の依存先**

- 配布担当が承認済みのT13固有のGenesis、配布設定、担保、モデル資料、発効値を用意した後に `shipped_network` と `startup_genesis::verify_shipped` へその版を登録する。現時点の拒否を外すだけでは接続できない。Mainnetの有償起動にも承認済みの資金、TIR、役務、発効履歴が必要。
- ①は `startup::prepare` から渡る設定と実際の候補DAAをTB1・EXEC・市場の同一選択点で照合する。②はFalconの登録・支出を別の境界で再確認し、独立復旧の公開搬送には別途採択を要する。③は選択網、Genesis、両ID、先端・世代を既存の読取契約と照合する。今回のReportはノード内の診断であり、新しいRPCや署名権限を追加しない。
- 設定変更やDB切替後は `preflight_selection` と `evaluate` を新しい入力で再実行する。初期登録時の観測値を後の署名・支出に用いない。運転中の再編は各workerの選択点と原契約の照合を通す。

## GPT API利用記録

4担当とも公開可能な合成例を個別に確認し、Agent Graphのプレビューと送信ハッシュを照合。GPT-6.3 Astra、review、high、各1件完了。推論は出力の内数。回答の自動実行と独立監査の代替は行っていない。

|担当|SHA256|入力|出力|推論|費用 USD|採用した観点|
|---|---|---:|---:|---:|---:|---|
|主担当|f9d24d8d7d226a52ee2c90bb69ffafa291e2cbf40e32eebaf873b8c24e1978f4|174|1345|248|0.055192|同一高別枝・再起動の再判定、静的設定による許可の禁止|
|発効|2c93e669da98ff41e09f6f05203875b3f779d1224aa233844d86dd463cfff019|179|3964|341|0.159992|片方のIDだけが変わる境界、飛越・後退、同一行の重複排除|
|履歴|b02961d99d25277509baecace936ba5516e7880da4dff3b1922b5143828690d0|153|4221|994|0.170064|既存履歴不明時の拒否、取込中の追加保留|
|役務|b53a84ba8824d22fbbc16daca05d458b3c34837b11a3d31784094d81aa7097fc|222|3728|424|0.150896|鍵を開く前の入力検査と独立した役務の継続|
|合計|4件|728|13258|2007|0.536144|実装と回帰は各担当が手元で作成|

## 新規回帰索引

基点と実装末尾の差分で追加されたテスト関数。全件とも定義の確認のみ。05はdevnet-prealloc機能の対象。

|番号|定義先|関数|
|---|---|---|
|01|[network.rs](../../consensus/core/src/config/params/mainnet_activation/network.rs)|`enrollment_writer_pins_survive_reopen_skip_retreat_and_old_receipts`|
|02|[network.rs](../../consensus/core/src/config/params/mainnet_activation/network.rs)|`foreign_genesis_and_unapproved_suffix_cannot_inherit_t12_bootstrap`|
|03|[network.rs](../../consensus/core/src/config/params/mainnet_activation/network.rs)|`selection_preserves_single_id_changes_and_rejects_malformed_chains`|
|04|[network.rs](../../consensus/core/src/config/params/mainnet_activation/network.rs)|`shipped_histories_reopen_the_same_genesis_and_writer_pair`|
|05|[preallocation.rs](../../consensus/core/src/config/params/mainnet_activation/preallocation.rs)|`preallocated_history_reopens_only_its_exact_outputs_and_network`|
|06|[mainnet_history.rs](../../consensus/src/consensus/factory/mainnet_history.rs)|`enrollment_and_restart_reopen_the_same_pruned_and_archival_import`|
|07|[mainnet_history.rs](../../consensus/src/consensus/factory/mainnet_history.rs)|`malformed_length_foreign_genesis_and_absent_history_have_distinct_errors`|
|08|[mainnet_history.rs](../../consensus/src/consensus/factory/mainnet_history.rs)|`recovery_keeps_original_contracts_but_freezes_appended_cuts`|
|09|[mainnet_history.rs](../../consensus/src/consensus/factory/mainnet_history.rs)|`same_height_reorg_and_header_lead_use_fresh_selected_hashes`|
|10|[mainnet_history.rs](../../consensus/src/consensus/factory/mainnet_history.rs)|`shipped_history_is_network_specific_and_hash_only_remains_unmanaged`|
|11|[mainnet_history.rs](../../consensus/src/consensus/factory/mainnet_history.rs)|`staged_publication_rechecks_durable_history_and_genesis_under_the_owner_guard`|
|12|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`a_foreign_effective_config_is_not_a_local_preflight`|
|13|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`enrollment_and_normal_preflight_use_the_same_release_before_custody`|
|14|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`incomplete_producer_configuration_reports_shortfalls_without_exposing_paths`|
|15|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`invalid_address_and_placeholder_are_refused_before_reading_producer_seed`|
|16|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`same_daa_reorg_and_interrupted_import_do_not_reuse_a_selection`|
|17|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`t13_cannot_fall_back_to_t12_or_a_private_override`|
|18|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`three_networks_keep_independent_registration_and_spend_boundaries`|
|19|[readiness.rs](../../kaspad/src/daemon/startup/readiness.rs)|`three_releases_agree_on_idle_startup_and_refuse_unconfigured_exec`|
|20|[palw_duties.rs](../../kaspad/src/palw_duties.rs)|`duty_preflight_leaves_unrequested_services_idle_on_all_networks`|
|21|[palw_duties.rs](../../kaspad/src/palw_duties.rs)|`requested_standby_cannot_share_custody_or_bypass_preflight`|
|22|[resident_preflight.rs](../../kaspad/src/palw_tb1_holder/resident_preflight.rs)|`bootstrap_enrollment_rejects_a_foreign_plan_before_loading_identity`|
|23|[resident_preflight.rs](../../kaspad/src/palw_tb1_holder/resident_preflight.rs)|`court_preflight_binds_genesis_and_unique_inputs_before_reading_seeds`|
|24|[resident_preflight.rs](../../kaspad/src/palw_tb1_holder/resident_preflight.rs)|`incomplete_resident_job_cannot_create_a_holder_lease_or_journal`|
|25|[resident_preflight.rs](../../kaspad/src/palw_tb1_holder/resident_preflight.rs)|`managed_archive_limits_and_disjoint_roots_are_checked_without_retaining_authority`|
|26|[jobs.rs](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)|`key_protection_follows_child_activation_and_reorg_across_a_blue_jump`|
