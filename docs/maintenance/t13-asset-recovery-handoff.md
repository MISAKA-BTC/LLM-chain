# Codex②　T13新規Genesisでの資産保全・Falcon認可・独立復旧

2026-12-28。専用ブランチ `codex/t13-asset-recovery`、分岐元 `9e92152c714c5015f433e372cc01d23c3df71023`、実装末尾 `e3f5ea26c6ed09154a833db8a8021f53c1e2ced3`。①の[担当仕様](t13-codex2-asset-recovery-goal.md)の改訂 `0e45cdf5c5` に合わせた。T13を新しいGenesisで開始する。Testnet12との間の資産・台帳・履歴・checkpoint・IBD移行、目録、同意収集、実値待ちは対象外。既存網・既存データを維持する。

**判定**　採択範囲の実装と静的確認。公開発効・独立監査・実機合格は未判定。新規Genesisで通常認可を使うには、当該網で承認された設定が必要。独立復旧と後継支出は、既存の隔離専用経路でのみ受理できる。公開用の独立復旧、Falcon口座への復旧結果の接続、公開網での復旧費・支出の処理、復旧履歴のネットワーク同期は未接続。

## 適用条件と通常経路

[原則](../PRINCIPLES.md)、[RFC-0001 §§10.3–10.6・11.5.1](../rfc/0001-principles-and-governance.md)、[RFC-0015 §9.2](../rfc/0015-dag-blocks-and-settlement.md#evm-falcon-envelope)、[RFC-0016](../rfc/0016-position-market-and-rewards.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md)、[現行ADR](../adr/README.md)の0001・0016・0018〜0020を適用。既存の[PQ-I01〜07](t13-pq.md)、[③の読取](t13-client-restart-credits.md)、[予約・復元](t13-job-resources-handoff.md)と合わせて照合する。市場の照合順、報酬配分、GC2の合意判定、外部クライアント、運用設定は変更していない。

| 適用 | 入口から保存まで | 復元・観測・拒否条件 |
|---|---|---|
| 同一T13での登録・鍵交代 | 支払入力を持つlifecycle → `utxo_validation` の認可搬送 → `pq_enrollment` と `palw_candidate_v3` → `pq_authority_change`。新規登録では親と適用中の預入ロック、EVM口座、POSITION、精算待ち、当該操作、予約先を除外。鍵管理両署名と新Falcon鍵の所持を `Registration::verify` で検査 | 既存のKernelRoute口座行とFalcon行に完全長owner・内部番号・口座世代・suite・鍵世代・digestを結合。初回0、以後は現登録に対する+1。同一鍵の再登録、期限切れ、凍結後の登録を拒否。交代では残高と取引nonceを維持。選択受理後の行を確認し、収録や支払だけで登録成功としない |
| 通常支出 | RPCとpeer → `submit_selected_evm_transaction` → `pq_evm_pool_view` → `admit_pq_tx_info`。同一セッションで親・仮想DAA・公開世代・import epochを固定。RPCでは確定nonce・残高を読み、署名検証前にnonce範囲を検査。peerは従前の残高未照合を維持 | 発効後の通常EVMはFalcon-padded-512固定（897/666 B）。高保護はML-DSA-87とSLH-DSA-SHAKE-256sの双方。通常native UTXOはML-DSA-87。未登録・世代違い・無効化・期限超過・凍結時は拒否。支出時の最終判定は選択枝の実行器と既存nonce検査 |
| 保留取引と枝変更 | `MiningManagerProxy::submit_pq_evm_transaction` → `insert_authorized`。検証後とプール書込時に世代を再照合。署名済み元bytesごとに使用したpolicy・世代・鍵digest・期限をメモリに保持 | `build_evm_template_data` → `reconcile_authority` でownerとsenderの組ごとに一括再読。判定不能時は保留し当回の通常EVM候補から外す。同じnonceで旧権限が失効した場合だけ旧取引の価格条件を外し、容量等の審査後に置換。権限が同じ場合は増額条件を維持。選択や通知は課金・消費の根拠にしない |
| 同一Genesisでのcold start・再編・IBD | `check_pq_restored_state`、`check_paid_falcon_restore`、`check_fresh_registry` でGenesis・時点・登録行・停止決議を照合。未発効行、発効済み台帳欠損、他網の設定を拒否。既存の行差分に対する `check_registry_delta` を往復で再利用 | `validate_maturity_cold_start_v1`、`validate_recovery_pruning_v1`、`validate_maturity_import_utxos_v1` → `check_restored_market_v1`。新規有償DevnetまたはMainnet有償TB1のFalcon設定時に追加検査。Genesisには未実行のEVM行を要求しない。Archivalは元ブロック再生と同じ選択点で比較 |
| T13資産と未決権利 | `selected_holdings_v1` が既存の市場checkpointを検査し、POSITION原保有者・保有開始、売却拘束、bond、未決Claim、返金・立証者報酬・vesting・支払キューを区別。整数単位がatom供給に含まれるときに再加算しない | `SelectedAccounts::read` で同じblockの実行commitmentと口座state rootを照合。206欠損時は許可済みの認証付きflat再構成に限定。口座のnonce、残高、code、storage、固定契約、裏付けを検査。旧Shanghai期間の余剰を再配分しない。預入・出金、LP、NFT、独自token、allowance、proxy、sessionは元の拘束・契約storageを維持。未知のstorageから汎用の所有権や代理権を作らない |
| 新規Falcon構成での一段階命令 | `consensus/services.rs` が有償DevnetまたはMainnet、T12規則なし、Falconありの場合に限定。headerと選択親UTXO検査で発効以降の `LMCAUTH1` tag 2 を拒否 | 旧網の命令形式と履歴読取は維持。旧資格、停止票、通知、支払者の署名のみで独立復旧を成立させない |
| 隔離復旧専用 | [搬送V2の採択範囲](../rfc/proposals/RFC-T12-PQ-Recovery-Transport-V2.ja.md)に従い、`private-integration-config` と明示したDevnet窓の既存入口で実装。通常ノードのmempool・テンプレート・ブロック受付に有償フレームを追加しない | `isolated_carrier` と通常UTXO検査で専用witnessの一般支出への混入を防止。`recovery_preflight` は観測のみ。旧Freeze V1の通常署名を維持。公開受付、公開値の選定、発効は別途判断 |

## 復旧と支払の一体性

1. **登録**　停止前の独立資格・取消資格・後継構成・待機幅・最大寿命を `Terms::enroll` と `Journal::register_owner` で照合。選択親の資格と健全性、役務・支払委任が必要。拘束中の原資を使用しない。
2. **搬送と適用**　`vote_payload` / `apply_payload` → `accept_isolated_recovery_v2`。独立した有償の各座席の票と後続の決議適用を区別。元の親、署名本文、異なる席、世代、原期限、既存予約、Mass、検証上限を再確認。失効した票の搬送費は再び使用できない。申請・確定の前提は選択された停止と有効な後継決議。
3. **所有者**　`Ledger::request` → `request_at` と `accept_isolated_owner_window` → `Ledger::apply`。所有者と支払者のnonceを別に消費。受理位置から待機開始、加算overflow・短すぎる期限・最大寿命超過・重複を拒否。実行可能DAAと最終DAAを含む。取消と確定は正規受理順で同じ申請を一度だけ解決。静かな枝でも期限の次のDAAに失効し、旧鍵とnonceを戻さない。
4. **費用と保存**　手数料V1の `acceptance::verify/apply` とV2の `Effect::apply/undo` において元取引・未拘束入力・同一支払者の釣銭・上限・親状態を照合。V2は `matches_transaction` で署名込みhashと原本、席・釣銭・差分を再照合。ホストが選択状態を固定し、`Journal::attach` / `attach_owner` 等の返す単一WriteBatchをコミット又は破棄する。推測中のbatchや見積を確定として公開しない。
5. **後継支出**　`Ledger::finalized` → `accept_isolated_successor_spend`。選択された元owner・確定履歴・後継世代と鍵、通常の未拘束UTXO、重複、成熟、手数料と資源を照合。復旧費の資格を支出に使用しない。既存の隔離専用native支出であり、Falconの通常EVM支出を復旧した証跡には含めない。
6. **再開**　`Journal::resume_owner` が登録原本、委員票、決議、所有者操作、支出を元の選択状態とともに再生。新規の `PQ02RAW1` 登録は `isolated/PQ02/original/` に元取引を同じbatchで保持。欠損・破損・余分な行を拒否。旧登録は既存の認証済み原本を使用。owner・後継支出は一所有者・直接受理・一操作/ブロックの隔離条件。支出、確定、申請の順に離脱を反映し、原本から新しい枝だけを再構成する。

## ③への読取契約

- `wallet::Snapshot` の `paid-pq-account-v1` と `paid-native-pq-account-v1` は別々のまま。選択block、DAA、network、完全長owner、内部番号、世代・鍵digest・nonce、残高、預入ロック、POSITION・精算待ちを再読する。欠損・IBD途中・公開世代交代をゼロ残高や未登録と解釈しない。プールのPermitは保存・署名・受領に使用しない。
- `transport_v2::owner::OwnerRead` は隔離用。`Ledger::read_owner_at` または確定済み再生の `OwnerHistory::read_owner_at` から選択ガード下で取得。`Status` は Idle、Waiting、Eligible、Expired、Cancelled、Finalized。申請ID、受理block/index/DAA、earliest、expires、解決位置、後継世代、履歴、支払nonceを確認する。Eligibleは時間条件。公開の復旧許可を意味しない。
- `OwnerRead::retraction` の Application / Resolution で元申請と解決の撤回を区別。`OwnerHistory::last_successor_at` の `SuccessorReceipt` は直近支出のtxid、署名込みhash、block/index/DAA、支出手数料と確定履歴・世代を結合。`retained` がfalseなら支出の表示を撤回し、新しい選択枝を再読。読取エラーは不明扱い。`isolated-owner-notices-v1` の形式は維持。新しい型はノード内部の読取であり外部RPC公開は③の担当。
- `SelectedHoldingsV1` の `root()`・block・DAAと `SelectedAccounts` の認証済み実行ヘッダーを同一選択点で照合する。署名済み原本を通知本文へ転載しない。公開の復旧有効化情報・許可は承認済み契約と観測が揃うまで不明・不可を維持する。

## ①への統合と保留

| 変更 | コミット |
|---|---|
| 分担・基点 | `f7e72718b1` |
| 申請、解決、原本照合、reorg | `5afb999525` |
| 原資・費用・席集合・受理と再生 | `8a40f85732` |
| 元の資産行と未決義務の復元 | `b9c404cba8` |
| 選択状態、通常受付、支出読取、旧一段階命令拒否 | `5c8136ccf9` |
| Falcon同一nonceの枝別認可回帰 | `e3f5ea26c6` |

①は専用ブランチの文書コミットまでまとめて統合する。3担当の変更は互いの検査を利用する。単独で適用しない。実装末尾と①の `8c928cddc527efecf90810e047e55af627374168` の `git merge-tree --write-tree` は競合なし。変更したRust 54ファイルを `rustfmt --edition 2024 --config skip_children=true --emit stdout` で構文確認。差分の空白検査と入口・保存・再開の参照を照合。型検査、ビルド、試験・ノード実行、実DB操作、鍵生成、署名、資金操作、公開値設定・発効、配備、push、実マージは未実施。

- **公開用の未定義部分**　網が採択する新規Genesisの発効表、独立役務・取消資格、後継構成とEmergencyFallbackPlan、受付と費用の契約、承認された資源割当が必要。任意の設定を追加していない。独立鍵・参加者・容量が不足すれば停止を継続する。
- **未接続部分**　隔離V2をそのまま通常ノードへ通すことは採択範囲外。一般の生成・mempool・テンプレート・ブロック・選択台帳で復旧費と権限を確定する経路、複数所有者の後継Falcon登録との結合、認証済み復旧原本・支払履歴をArchival/Pruned IBDで配布する契約が残る。現在のノード内での原本照合・再構築だけでネットワーク越しの完全復元は証明できない。
- **統合後の検証**　①側で候補を固定して型検査・対象回帰・既存互換回帰・署名と資源量の境界・再起動と両IBDを確認する。EVM有無とprivate機能有無を分け、通常ノードが専用支払を単独で確定しないことも照合。独立監査、公開網の実証、配備・発効は個別判定。

## 次の隔離会期

[全46項目](../devnet/verification-46.md)のA01〜A13・B01〜B15・C01〜C07・D01〜D11を同一候補・会期の開始前に46行で記録する。各行に対象、実装入口、版、発効条件、手順、証跡先、結果、未実施理由と再開条件を置く。本作業は試験会期を開始していない。下記は重点手順。初回Final、自然受賞、報酬拘束・成熟、UTXO決済、再投資、無人後続Job、全体完成と公開再現は個別判定し、別会期の結果を合算しない。

| 項目 | 照合手順と必要な証跡 |
|---|---|
| D07 | 同じGenesisの4台でprofileと選択親を固定。登録・交代・発効の直前/当日/直後でML-DSA-87、Falcon、高保護を分け、同じnonceの旧鍵拒否・新鍵受理、凍結、票搬送費と別blockの適用費、取消、満了、確定、初回後継支出を追う。各段階の前後で枝を交換し、state root、owner、世代、nonce、受理位置、原期限、未消費入力、釣銭、費用、Mass、検証量、拒否理由を再起動・Archival・Prunedで比較。隔離の明示受付と通常網での合否は別行の証跡にする |
| D03 | POSITION売買・内部購入・入出金・売却代金の拘束中に鍵交代と再編。元のowner、注文/売却拘束、LP、未払、返金、bridge裏付け、同じ原資を使う競合、asset root、nonce、再適用後の支払回数を比較する |
| D10 | ③の通常CLI・Studio・Wallet・WASM・外部RPCで自前ノードと旧poolを使わず、登録、選出、切断復帰、Claim/Final、資産、復旧中・解決・支出の表示と撤回を照合。未公開の読取と入力不足は不明として記録 |
| B08 | 署名直後・送信応答消失・未確定時・支払だけが残る枝・署名者交代で中断。署名journalと同一原本、txid、署名込みhash、選択受理、拘束を照合し、応答欠落を根拠に再署名・再課金しない。申請を外した場合の待機開始と支出だけを外した場合の確定履歴を区別 |

## 回帰一覧

新規24件、削除0件。既存の `devnet_dual_authorization_to_falcon_carriage_and_rollback`、`paid_falcon_restore_requires_the_same_kernel_network_and_no_public_receipt`、`signed_recovery_rechecks_credentials_and_binds_settlement_to_the_selected_request`、`isolated_v2_native_acceptance_only_allows_valid_frames_and_preserves_rbf`、`paid_owner_window_after_both_seven_seat_decisions` と費用fixtureの `exercise_private_admission` も拡張。次の一覧は定義を静的に数えたもの。

| 新規回帰の所在 | 回帰名 |
|---|---|
| [consensus/core/src/palw_state_v2/moe3_order/batch/checkpoint/holdings.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/checkpoint/holdings.rs) | `fresh_selected_genesis_handles_an_empty_book_and_a_partial_pledge`、`original_rows_are_not_a_second_asset_after_conversion`、`deferred_buy_keeps_original_score_until_coinbase_queue_takes_over`、`reporter_award_survives_queue_transition_on_exactly_one_side` |
| [consensus/core/src/pq_accounts/native/recovery_fee/carrier.rs](../../consensus/core/src/pq_accounts/native/recovery_fee/carrier.rs) | `isolated_tags_distinguish_paid_ballot_from_application_and_mixed_frames` |
| [consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner/read.rs](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner/read.rs) | `reorg_with_or_without_the_request_is_not_timer_expiry` |
| [consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/replay.rs](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/replay.rs) | `damaged_payment_or_vote_refuses_restore_and_leaves_both_views_unchanged`、`expired_pending_vote_keeps_its_paid_change_and_does_not_reopen_nonce`、`decision_cannot_replace_a_paid_seat_even_at_same_nonce` |
| [consensus/core/src/pq_accounts/pool.rs](../../consensus/core/src/pq_accounts/pool.rs) | `permit_distinguishes_key_replacement_on_a_sibling_at_the_same_generation`、`permit_tracks_cut_freeze_genesis_and_inclusive_expiry` |
| [consensus/src/model/stores/isolated_recovery_v2/original.rs](../../consensus/src/model/stores/isolated_recovery_v2/original.rs) | `original_includes_signature_and_accepting_position`、`stale_transaction_cache_is_not_an_original` |
| [consensus/src/model/stores/isolated_recovery_v2/registration.rs](../../consensus/src/model/stores/isolated_recovery_v2/registration.rs) | `registered_original_layout_does_not_treat_corruption_as_a_legacy_proof` |
| [consensus/src/processes/transaction_validator/tx_validation_in_isolation.rs](../../consensus/src/processes/transaction_validator/tx_validation_in_isolation.rs) | `fresh_falcon_cannot_use_direct_emergency_rotation_after_activation` |
| [consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v1.rs](../../consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v1.rs) | `isolated_witness_cannot_enter_an_ordinary_populated_validation_shortcut` |
| [crypto/pq-auth/src/account/recovery_window/tests.rs](../../crypto/pq-auth/src/account/recovery_window/tests.rs) | `observation_keeps_original_timer_through_expiration_and_reorg`、`committed_resolution_retains_its_application_and_excludes_sibling_settlement`、`preflight_uses_the_same_live_request_and_lifetime_as_acceptance` |
| [mining/src/evm_mempool.rs](../../mining/src/evm_mempool.rs) | `successor_replaces_only_obsolete_authority_after_all_budget_checks`、`stale_publication_and_lookup_failure_preserve_queue_until_branch_is_known` |
| [misaka/evm/core/src/pq_assets/holdings.rs](../../misaka/evm/core/src/pq_assets/holdings.rs) | `reopening_requires_original_account_split_and_nonce_even_with_identical_backing`、`committed_storage_does_not_become_a_registered_sender_balance`、`wrong_backing_duplicate_account_and_missing_code_cannot_enter_inventory` |

## GPT API使用記録

共通Agent Graph、GPT-6.3 Astra。担当別の公開可能な合成例だけを送信し、プレビューと承認SHA256を照合。implementはxhigh、別会話のreviewはhigh。全8件完了、合計入力1,332、出力68,753（うち推論43,344）、推定USD 2.760776。送信前の引数訂正と見送りは加算なし。生成コードの自動実行なし。独立監査に算入しない。

| 担当・工程 | SHA256 | 入力 | 出力（推論内数） | USD | 採否 |
|---|---|---:|---:|---:|---|
| 主担当 implement | `c9e810832ca695064e6fd269dadf72c045f869fe14257729c1af8230f2d2a408` | 114 | 19804（10985） | 0.793072 | 同一セッション、公開世代とimport epochの再確認を採用。別台帳は追加せず |
| 主担当 review | `5d010b1dceeb906123bec8d785d3067ebece110068a38cc33fc5721ef8067ff2` | 175 | 2125（149） | 0.086400 | 参照不能時の保留、置換失敗の無変更、世代と予算再検査を採用 |
| 資産 implement | `b95f182845c054a36d9f7d963a3d3f307d0d058e48bff9cbf72b74f906c0025e` | 116 | 12737（8602） | 0.510408 | 検査付き集計と状態別の区分を採用。移行権限は追加せず |
| 資産 review | `68371ccd94a0d5d6030539b49ae12965a1c570091c0d3dd55ed9e5c2cb6ccb6e` | 109 | 2704（193） | 0.109032 | 同総額でも原本差異を拒否 |
| 所有者 implement | `f20c04c8a3e37ed0bf941e274dfbc72c5df69e93c378d3612b867456d4dfd875` | 201 | 12910（9834） | 0.518008 | 単一遷移、原本、逆適用を採用。固定窓や失効命令は不採用 |
| 所有者 review | `06b02879baa1aa3b874e591a5e6f43017f1409326128647cdbedc03219c07ab6` | 270 | 1178（176） | 0.049280 | 受理位置、期限端、解決競合と欠損検査を採用 |
| 費用 implement | `1dda22a5dd3298d8f4a582bb5fe56eebc2a0b7addc1d30f4ba0a024c58f31002` | 139 | 15936（12713） | 0.638552 | 入力検査、搬送と適用費の分離を採用。仮の料金は不採用 |
| 費用 review | `0ff10c422e966ac82e0451a1b96284ff0db26cbb4435014c6afffc5db9983102` | 208 | 1359（692） | 0.056024 | 票席、釣銭、親と再適用の整合を採用 |

## 変更ファイル

専用ブランチの本書と `PLANS.md`、以下のRust 54ファイル。

<details>
<summary>対象パス一覧</summary>

```text
consensus/core/src/api/mod.rs
consensus/core/src/config/paid_devnet/profile_identity_tests.rs
consensus/core/src/config/paid_falcon.rs
consensus/core/src/config/params/pq_fence/mainnet.rs
consensus/core/src/palw_state_v2/chain_state.rs
consensus/core/src/palw_state_v2/moe3_order/batch.rs
consensus/core/src/palw_state_v2/moe3_order/batch/checkpoint.rs
consensus/core/src/palw_state_v2/moe3_order/batch/checkpoint/holdings.rs
consensus/core/src/pq_accounts.rs
consensus/core/src/pq_accounts/falcon.rs
consensus/core/src/pq_accounts/native/recovery_fee.rs
consensus/core/src/pq_accounts/native/recovery_fee/acceptance.rs
consensus/core/src/pq_accounts/native/recovery_fee/carrier.rs
consensus/core/src/pq_accounts/native/recovery_fee/isolated_v1.rs
consensus/core/src/pq_accounts/native/recovery_fee/tests.rs
consensus/core/src/pq_accounts/native/recovery_fee/transport.rs
consensus/core/src/pq_accounts/native/recovery_fee/transport_v2.rs
consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner.rs
consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner/read.rs
consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner/spend.rs
consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/replay.rs
consensus/core/src/pq_accounts/pool.rs
consensus/src/consensus/mod.rs
consensus/src/consensus/services.rs
consensus/src/model/stores/isolated_recovery_v2.rs
consensus/src/model/stores/isolated_recovery_v2/history.rs
consensus/src/model/stores/isolated_recovery_v2/notice.rs
consensus/src/model/stores/isolated_recovery_v2/original.rs
consensus/src/model/stores/isolated_recovery_v2/owner.rs
consensus/src/model/stores/isolated_recovery_v2/registration.rs
consensus/src/model/stores/isolated_recovery_v2/spend.rs
consensus/src/pipeline/virtual_processor/processor/moe3_maturity_restore.rs
consensus/src/pipeline/virtual_processor/utxo_validation/recovery_funds.rs
consensus/src/pipeline/virtual_processor/utxo_validation/recovery_funds/preflight.rs
consensus/src/processes/transaction_validator/mod.rs
consensus/src/processes/transaction_validator/tx_validation_in_header_context.rs
consensus/src/processes/transaction_validator/tx_validation_in_isolation.rs
consensus/src/processes/transaction_validator/tx_validation_in_utxo_context.rs
consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v1.rs
consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v2.rs
consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v2/spend.rs
consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v2/tests.rs
consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v2/tests/paid_window.rs
crypto/pq-auth/src/account/recovery_window.rs
crypto/pq-auth/src/account/recovery_window/signed.rs
crypto/pq-auth/src/account/recovery_window/signed/tests.rs
crypto/pq-auth/src/account/recovery_window/tests.rs
crypto/pq-auth/src/evm.rs
mining/src/evm_mempool.rs
mining/src/manager.rs
misaka/evm/core/src/pq_assets.rs
misaka/evm/core/src/pq_assets/holdings.rs
protocol/flows/src/flow_context.rs
protocol/flows/src/v8/txrelay_evm.rs
```

</details>
