# T13　混在取引の個別判定と署名原本の再開　clients65

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20組と操作別の表](t13-client-completion.md)、[前版](t13-client-selected-book.md)への追補。専用ブランチ codex/t13-complete-clients。RFC／ADR 0001、0004、0007、0008、0011、0015〜0017、0019、0020の受付時契約、選択履歴、原期限を維持する。合意状態、発効条件、署名権限は変更していない。

|対象|統合元・前版|今回の適用順|
|---|---|---|
|LLMarket|79663c7f69 → e3b9bac92b|e07b70574d 原本再開 → b4c7e8f057 Falcon → 4ac9ef44f5 市場と返金|
|MISAKA-Studio|4a7c01ef3b → 175b198|aa480e4 worker → d2f1c32 市場とWallet → b5105c5 手順|

## 操作と再読込

1. CLIのPOSITION receipt → palw_position/journal/observation/movement → rpc/core の market_action/effect/assets → ActionCheckpoint → read_market_action → rpc/service の resident_observation/action。元取引IDと署名済みhash、受理元と索引、親・受理・子、両root、合意設定と公開世代を照合する。GC2の実行順と注文の正の記録で各通番の最初と最後の候補を求める。全通番を満たす列で対象が必ず使われるか必ず除外される場合に限り、他の通番の競合を残して対象を判定する。orderedWritersのappliedがnullの行は未確定。対象自体が不明なら旧来の不明を保つ。残高差から約定を推測しない。取消対象と新規注文のIDを先に分け、売り手の約定と旧買い手の同一約定を取得上限内で照合する。
2. 個別判定を使うときは非公開の moe3-action-checkpoint-v4 に全候補の順序、未確定ID、注文根拠のdigestと該当する返金を固定する。外部SDK・Wallet・WASMで元IDと保存点を復元し、公開照会 moe3-action-acceptance-v3 で再照合する。旧形式の読取とdigestを保持する。旧ノード、履歴不足、世代差では確定を延期し、保存点を上書きしない。取消返金は元注文と今回の取消、未消費の有償買いは対象の非消費と割当を確認。後日の支払UTXOと支出可能額は別判定。Studioはposition-observationで候補と原本を再照合する。
3. wallet falcon operations／receipt → paid_submission/falcon/outbox と service_acceptance。新規のslot_hold 2は原本に結び付けた準備と消費、通番と該当手数料を共有予約で照合。加入時も再確認する。古いready、別ホームで独立証跡欠落、控えだけの復元から未送信を確定しない。Accountの外部提出は同一署名のmempool又は選択受理で判断。読取時のlocalSubmissionとdeliveryObserved、以前の受理・撤回を区別し、明示的な --remember で出力前に消費を保全する。Studioは読取のみ。EVMの元送信先と応答、旧P2の既存拘束を維持する。
4. mine-paid-series と submit-paid-hex64 --follow-original → selected_replay/original と dispatch。選択済みのEXEC登録、元のClaim、slot、試行、署名契約と原期限を照合する。3件又は供給者同意付き4件の原本を一群で追跡する。一部受理を補送の許可にしない。旧照会位置が欠落しても対象の選択受理を確認できる場合は読取を進める。送信には元の選択位置、又は対応する署名契約で同一親とcommitmentを持つ直下の置換を確認する。深い再編や履歴欠落は保留。期限や保存済み試行枠を延長しない。
5. Studio RemoteMinerPanel → PaidProgress／PaidWalletReview。paid_waitの最新通知からEXEC、旧履歴、資金、モデル、後続Jobの待機を区別。初回の証明書未観測を不明とし、署名済みの照会位置を保持する。LedgerSessionで同一URLの再接続、同期保留、同一先端の世代交代、手動照会後の古い成功・失敗を破棄する。通知だけで役務収入を確定しない。

## 検証担当の再現条件

[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は本差分で未実測。隔離会期なし。前版の手順に以下を加え、同一会期で同じ原本、ID、位置、root、世代、時計、前後の応答と終了コードを記録する。

|項目|入力と期待値、回帰入口|
|---|---|
|C01〜C03、C07|全6モデルで原登録あり・なし、3／4件の一部受理、再起動、期限終端、直下・深い再編を比較。original_bootstrap_uses_one_authenticated_deadline_without_extending_it、original_receipt_needs_the_same_registration_and_signed_deadline、original_supplier_acceptance_never_authorizes_filling_in_missing_members、original_reselection_never_uses_a_deeper_reorg_or_missing_child|
|C04〜C06、D01〜D04|上場から連続板への切替で通番7から9へ、実行順8・7・7・7・8。先頭は不消費、末尾は消費、中央3件は不明。元注文と取消のID順反転、署名違い、配賦・支払・撤回も照合。greedy_positions_agree_with_every_small_serial_subsequence、every_middle_candidate_remains_possible_at_the_maximum_counter、selected_bid_is_decided_even_when_two_other_transfers_are_not、cancellation_lookup_never_hides_a_new_sale_or_its_older_bid、target_pin_preserves_unrelated_ties_and_rechecks_the_exact_refund、position-observation.test.ts、t12-wallet-rollback.cjs|
|D03、D07|加入別ホーム、古い準備、手数料欠落、応答消失、同一原本の外部提出後の撤回で再送枠が戻らないこと。sequence_only_restore_or_different_original_never_confirms_unused_dispatch、dispatch_requires_the_original_fee_and_enrollment_rechecks_both_delivery_markers、identical_external_carrier_retires_local_grant_only_on_explicit_remember、falcon_inventory_binds_owner_profile_and_order_without_dispatch、wallet-observation.test.ts|
|C04〜C07、D09〜D11|同一URLへ再接続し同期保留、モデル認可・画像失効、TIP／TIP/CLAIM／round、別世代の役務入金を比較。paid_original_wait_preserves_only_the_exact_exec_and_expires_with_the_next_outcome、paid_waits_distinguish_input_reservations_pending_spends_and_closed_authority、ledger-session.test.ts、miner-observation.test.ts、workerReconnect、modelDisplayRefresh|

差分、Rust構文、通常呼出元と保存形式の静的照合のみ。ビルド、型検査、回帰実行、実DB、署名・支出、公開操作、配備、pushなし。初回Final、自然受賞、報酬拘束・成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現は独立に未判定。

残件は選択履歴だけで区別できない同一通番の途中効果、独立復旧と一般旧資産の受領、提供者の外部履行、Pruned履歴不足。必要な本体側の途中行、元権利・後継・受領額・撤回位置、保護点での履行照会、同期公開条件は[依存先と再開条件](t13-client-completion.md)を継承する。未加入の独立端末や全記録の同時巻戻しはローカル予約だけで排他を保証できない。

## Agent Graph

合成入力を個別確認し、プレビューと送信のSHA256を照合。GPT-6.3 Astra highの4件は完答。各git-dirのclients65に保存。入力533、出力23,961（推論6,216を含む）、計24,494トークン、推定0.962704米ドル。自動実行や独立監査への算入なし。

|担当・工程|SHA256|入力／出力（推論）|採否|
|---|---|---|---|
|主担当 tests|f1f3fe7869492613635b09539fb3eaab7c04f7d77be78722c5f6347686329329|142／10,232（2,273）|全列挙との比較と64件の上限を採用。区間は現行の [first,end) を維持|
|採掘 tests|a9c287c995ead2c57cab144290c158cf77a41ac11015f119647d0322c830f683|141／7,421（2,924）|3／4件の一群と照会位置、再選択の境界を採用|
|Wallet review|3116c962b3efd09f96db8fc592b61e796f22c1af43f93e66afc7d290c3b56829|128／4,053（779）|独立記録の照合、欠落と旧記録の不一致を採用|
|Studio review|337a26f0940e63dc1abe23a2602cc7bdffe99c5226d85e829b8870ee5a1e6855|122／2,255（240）|手動照会の優先、古い成功・失敗、同期保留の回帰を採用|
