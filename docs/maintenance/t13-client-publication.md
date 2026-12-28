# T13 口座と選択履歴の再照合　clients54

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20 RFC・ADRの対応と受入表](t13-client-completion.md)、[clients53](t13-client-recovery.md)の追補。両方とも専用ブランチ `codex/t13-complete-clients` のローカルコミット。以下は実装と未実行回帰の記録。

|リポジトリ|統合元と開始点|今回の取り込み順|
|---|---|---|
|LLMarket|`79663c7f69` から `79a22c988e8f4bcdedee3b2f693ac7f8cd5779af` までを継承|`a8568bdce0873e8abcecc67eda6eaafb8413fe55`、`8532dadd21db01800a1ed24cfeec30b76750e2bc`、`bbaccb880e4097431a20bb01a5fb582e3632c4c8`、`c7ec5ada911030a043614f10aedbd64a54946e5e`、`a4b0376ac59cf26d02ab4dc88312a39c48d04915`|
|MISAKA-Studio|`4a7c01ef3b` から `3ad92fc769ba765f7cc1af33fccf35f5b49ead56` までを継承|`9465dd4e7aef3a3b07ca36c169f81b778f6ad853`、`3daf0d6817bb80da3555b77780003594f2e825e3`、`ee1fcbb3f75ed5872997f8942b1c6d53c78fa53f`。手順書込み `91582c1fa789ae7346d1e502008917a3f980257f`|

## 口座と表示　RFC-0007・0015・0016・0019　C01〜C07、D01〜D04・D09〜D11

[読取側](../../rpc/core/src/market_position/publication.rs) と [供給側](../../rpc/service/src/resident_observation.rs) を既存の `getPalwFenceSchedule` に接続した。新しいviewは `moe3-position-publication-v1`。公開設定・合意・権限は不変。

- キー `TIP` は選択ヘッダ、同期済みimport epoch、virtual generation、選択DAAとvirtual DAA、網、genesis、params・schedule IDを返す。口座・モデル表示・受理履歴の読取前後に同じ値を要求する。旧版の明示的な未対応応答でのみ新しい照会を省略し、未取得世代はnull。busy、切断、取込中、タイムアウト、形式不正を旧版に読み替えない。
- キー `TIP/MODEL/OWNER` は同じ選択位置で、ネイティブの `moe3_position_view` と `reserved_wallet_atoms` を読む。owner、model、root、解放量、通番、保有者合計と両世代を照合し、解放量と売り拘束の和が保有者合計を超えないことを検査。板が未発効なら選択先の拘束は不明。実測0と区別する。外部RPCとSDKは `PositionPublication::read` → `wallet_open_sells` → 再読・比較。Wallet `observe_moe3_position` と対応WASMではWallet口座のみ `openSellAtoms` を返す。bondには転用せず、支出可能額や外部出金許可を作らない。
- CLI `position-account`・`position-holdings` の `read_holdings` → Studio `parseHoldings`。親で9 atoms、選択先で4 atoms拘束のとき、解放量900719925474099.31234567に対する合計を各々900719925474099.31234576、900719925474099.31234571と表示。再度拘束量を引かない。元の `committedOpenSellAtoms` と `committedTotalForShownAccountsAtoms` は親に限定。旧応答では選択先合計を出さない。
- モデル画像はWallet・WASMの `observe_model_display` とCLI保有量で同じ世代を要求する。Studioは同じTIPを再照会した場合も読取ごとに画像を復号し、寸法と承認期間・版を照合する。RPC・発効設定の変更、再編、期限切れ、遅延応答では名称、画像、未署名プレビューを破棄。委員承認の検査はノード、画像digestはネイティブ読取側。資料の欠落と失効を判別できない場合は承認不明。
- 回帰は `resident_query_is_exact_bounded_and_namespace_specific`、`same_tip_and_clock_still_require_both_publication_counters`、`selected_sell_reservations_never_reuse_a_parent_or_a_different_owner`、Studio `holdings_publication_counters_are_optional_canonical_decimal_strings`、`position-observation.test.ts`、`ledger-session.test.ts`、`modelDisplayRefresh`。

## 受理撤回と再選択　RFC-0015・0016・0019　C04・C06・C07、D01〜D04・D11

[照合本体](../../rpc/core/src/market_action/client/history.rs) をCLIのPOSITION・役務の受理走査、SDK・Wallet・WASMの保存点再読で共用。前回のページ境界限定の検査を更新した。V1の受理IDとV2 Lowの順序・出所・対象署名hash、各親のcoinbase、GC2 security parentを照合し、ページ開始点から受理IDの連鎖rootを計算して末尾と比較する。追加区間のヘッダ照会は1ページ2〜3件。撤回側は逆順で親を追跡する。撤回32件、全体256ページ・262,144ブロックの各上限を超えれば保留し、元の受理位置を維持する。

検証担当は同じ保存点から、受理が残る子の交代、旧先端と同じ先端での偽の撤回、別の位置への再受理、履歴途中の欠落、同一先端での世代変更を再現する。別位置はCLIで原本、index、受理・出所blockを別途確認した場合に限り再受理。外部保存点だけでは新位置確認を保留し、新しい受理記録を要求する。撤回で旧明細と決済を消し再送しない。回帰は `matching_rpc_projections_cannot_skip_the_frontier_or_claim_a_coinbase`、`reselected_packet_requires_independent_location_and_exact_witness`、`removed_headers_must_reach_the_join_in_reverse_order`、`unchanged_tip_or_committing_child_cannot_withdraw_an_ancestor`、`same_selected_action_still_rejects_a_new_generation_epoch_or_effect`、`orders_and_replacements_must_share_the_receipt_generation_and_selected_clock`。

## 共有入力予約　RFC-0001・0012・0015・0019　C03〜C06、D03・D07・D11

Unixの [入力予約](../../wallet/input-reservations/src/index.rs) に全キー集合とキー別の副リンクを追加した。主リンクか副リンクの一方が残れば、別ホームや旧P2の保護処理でも空き扱いしない。加入済みの全スロット名簿を順序付きで保持し、メンバー消失後に加入前の古い台帳を戻さない。

- `palw payment-book repair-links` は排他取得した現用台帳だけを修復する。所有者、元の予約、キー集合、リンク先の実体と本数を照合。未公開の準備だけを回収し、明示的拒否の保存後に `.releasing` がある場合だけ中断した解放を完了する。保護された保存は残す。出力の `checkedSets`、`restoredLinks`、`completedRejections`、`unindexedSets`、`discardedPreparations`、`protectedSaves` を検証し、新規署名0と再送権なしを確認する。
- 旧形式で既に欠損した集合、原予約・署名原本の消失、両リンクの同時消失、旧writer混在、台帳全体の巻戻しには全体復元が必要。拒否保存から解放記録まで、保護保存から原本公開までの中断は自動解放しない。全リンクと原本が残る旧形式は元の全入力の再照合時に副記録を追加する。
- 回帰は `pre_index_hold_requires_the_complete_original_for_upgrade`、`enrollment_after_abandoned_preparation_does_not_freeze_the_home`、`legacy_payout_lost_item_stays_reserved_across_homes_until_exact_repair`、`wallet_save_and_rejected_release_are_distinct_recovery_boundaries`、`damaged_or_conflicting_witness_never_reissues_a_grant`、`a_lost_joined_slot_cannot_reimport_pre_rejection_wallet_links`。

## 外部履行　RFC-0015・0016・0019　C03〜C07、D03・D04・D11

SDK [review_delivery](../../misaka/palw/sdk/src/external_fulfillment/native.rs) は認証済み照会だけを受け取り、既存 `reconcile_delivery` からも使用。元要求と原資が**当初**の保護点までに受理され、その点がjournalの共有保護点、現在のsettled、最新選択先へ順につながることを照合する。現在の予約・公開世代は照会前後と保存後にも確認。履歴欠落は保留、未受領で提供者が不在を確答した場合は受領待ち、通信不明はエラー。既存受領証の矛盾や保護履歴の分岐では保全停止する。受領証や停止記録の永続化は可能。新規の予約・履行は行わない。

CLI `palw delivery-receipt` と Studio はオフラインで、当初の保護点、共有保護点、停止原因の要求ID、再開条件と記録済み受領証を分ける。別の要求による停止も全体に適用。現在の履行は不明のまま。採用先サービスの認証済み提供者・GuardedLedgerとの接続と実測を要する。隔離V1、P2の台帳上の払出し、外部サービスの履行を混同しない。回帰は `a_newer_frontier_does_not_replace_the_original_protected_delivery`、`a_later_intent_or_a_different_original_root_cannot_confirm_a_saved_receipt`、`tx07_reopen_after_unknown_delivery_and_preserve_receipt_on_conflict`、Studio `delivery_reads_only_the_pinned_namespace_and_never_asserts_current_fulfillment` と `wallet-observation.test.ts`。

## 保留と検証境界

[前回の未接続](t13-client-recovery.md)のうち、他者の書込みで注文途中の適用順が不明な場合は中間状態の供給が必要。[Falcon独立復旧と一般移行](t13-client-pqcli.md)は決議、権利、後継、原期限、受領額と発効境界を同じ履歴で扱える本体状態待ち。公開発効条件は変更していない。

差分・呼出元の静的照合、`git diff --check`、変更Rustの構文読取のみ。ビルド、型検査、試験実行、実DB、署名、支出、公開・配備・pushなし。Devnet会期なし。[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同一候補で会期前に台帳を作成し、初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、無人後続Job、全6モデル・世代交代、全体完成と公開再現を個別判定する。

## GPT API利用記録

GPT-6.3 Astra high。合成例のみ、プレビューと送信のSHA256一致、全4件完答。各Git管理領域の `clients54/担当` に記録。回答コードの自動実行なし。独立監査には算入しない。

|担当・工程|SHA256|入力／出力（推論は内数）|採否|
|---|---|---|---|
|main review|`2b91124ddc7da81a75e3766a7ce70b377e55c670fd3fdd861a43ff8b4fa8c959`|180／4265（446）|当初の保護点・新しい共有保護点・世代変更を採用。受領と停止の保存は既存契約を維持|
|position tests|`db2a68e7473259aa4b021db04b42f97bee3a5f8a0cc3d37d5afb98c3b558f1f0`|118／4170（1802）|欠落・親・再出現・世代交代を採用。全履歴の一括取得は不採用|
|wallet review|`bd1b653a255e3557fc5f23905222a85753583339f4df2b68d9baa906e431b068`|141／4337（554）|副記録、所有者照合、明示拒否後の解放、旧予約の全入力照合を採用|
|studio review|`ac5aedca7a998c7edcaba19e038c827707d7aaa3ea09534db4e9aab0ecd6d50e`|134／3618（327）|読取ごとの識別、復号遅延、旧応答、整数境界を採用|

今回のみ入力573、出力16,390（推論3,129を含む）、計16,963、推定0.660184米ドル。
