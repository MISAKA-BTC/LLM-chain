# T13　複数の受理候補が残る移転、登録の照合と受賞原資　clients66

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20組と操作別の対応表](t13-client-completion.md)、[前版](t13-client-target-writers.md)の追補。専用ブランチ codex/t13-complete-clients。採択済みの受付契約と原期限を保持。合意状態・発効条件・署名権限の変更はない。

|対象|統合元 → 前版|今回の適用順|
|---|---|---|
|LLMarket|79663c7f69 → dac979dab3|f0945e195f 市場 → a0bdcbcf59 Claim → 3544f81f28 Falcon・共有予約|
|MISAKA-Studio|4a7c01ef3b → b5105c5|101f2fd 移転 → 0e69b58 登録・受賞 → 8cee576 手順|

## 通常経路と再開条件

### 市場と決済　RFC／ADR 0015、0016、0019

- CLIのPOSITION receiptとresident_observation/actionで同じAssetRows::compare_targetを使用。GC2の本人の通番、選択親、正規受理元と順番、索引、両状態rootと注文の正の記録から、全ての候補列で実行される対象の移転・委任移転・承認を確認する。対象通番自体が競合しない場合も対象。周囲の曖昧なIDはapplied=nullのまま保つ。
- rpc/core/src/market_action/effect/assets/sequence/alternatives.rs。後ろから各位置以後に完結できる最小通番を取り、前から構造上成立する実行と見送りを全て追う。確定した他の支払人の移転、予約・解放、約定の入金は当該位置で処理する。各経路で対象の実効量と委任枠の前後を比較してから同じ口座状態をまとめる。全経路が同じ確定済み最終状態に達した場合だけassetEffectを返す。残高を見て候補を捨てない。途中の算術失敗、結果不一致、順序不明、未確定の注文変更、他の支払人の競合、同時に64を超える異なる口座状態では金額の判定を保留する。64は読取時の資源上限であり合意条件に追加しない。
- CLIの元IDと非公開moe3-action-checkpoint-v4をSDK、Wallet、WASMで再読。公開照会moe3-action-acceptance-v3の候補、対象、受理位置、金額と公開世代を前版どおり照合する。Studioのposition-observationは対象通番の候補が1件の場合を移転系で受け入れ、他の候補の判定を再計算する。旧保存点に新しい明細を補完しない。欠落時は不明とし、原本を維持して履歴復元後に再読する。

### Account、旧資産と共有予約　RFC／ADR 0001、0019

- wallet falcon status --owner OWNER [--at BLOCK] とStudioのWallet画面。選択先端の登録、現在の確定済み親、指定ブロックの後続子が認証する登録を分ける。historicalAuthorityは鍵commitment、世代、二重署名条件とFalcon結合を比較する。先端には後続子がない。登録の変更から復旧の成立を推定しない。
- nativeOwnerInventoryは標準ML-DSA-87 P2PKHのUTXOだけを対象に、同じ先端・取込世代・公開世代で明細を二度照合。bond、予約、未確定支出、未成熟、成熟済み未予約の順に重複を除き、u128の金額を十進文字列で返す。共有予約はwallet/input-reservationsのreserved_read_onlyで照合。参照で加入・補修しない。共有名簿欠落は不明。非共有運用は当該ホームだけが範囲。総額は旧資産全体の移行額や支出許可を表さない。
- wallet falcon review-emergency --owner OWNER --backup-keys PATH。wallet authの公開鍵束を確定済み登録の鍵と比較する。Studioはローカル設定node.ledger_journals.emergencyのownerとbackup_keysのmanifest・sha256で固定し、ブラウザから別ファイルを指定できない。未登録、鍵の一致、不一致を区別し、世代交代中は再読。鍵本体を送らず、秘密鍵の所持、独立復旧の資格・発効を認定しない。freeze／recoveryとは排他。

### 外部採掘と役務　RFC／ADR 0004、0008、0011、0015〜0017、0019、0020

- follow-paid-claim → selected_replay/receipt と selected_award。監視期限到達後に保存済み原本があれば受領の再読に限定。元の宛先、期限、登録、EXEC、Job、Claim、試行、予約、役務と選択親を再照合。G14承認は実際の収録時点とCourt・役務の早い期限で確認。結果表示前にも保存点と読取世代を照合。証拠欠落や撤回で以前の受理を確定しない。原期限延長、補送、新規署名、後続Jobの起動は行わない。
- inspect-rewards → Studio paid_review/economics、payments → PaidProgress、AwardCustody。EXECのslot・証明書、承認と個別G14の参照、受賞原資、役務・市場の引落し、失効・没収、残額を照合。即時発行の予定と確定、各支払への寄与と受領者UTXOを区別する。履歴再取得時に旧世代の入金・再投資を持ち越さない。

## 実行担当向けの追加回帰

[46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全て本差分で未実測。今回は隔離会期を開始していない。前版の操作表と合わせ、同一会期の署名原本、入力・出力、選択履歴、各世代、原期限と終了コードを保全する。

|項目|再現と期待値、回帰入口|
|---|---|
|D01〜D04、C05〜C06|通番5の二候補が共に3 atoms移転し通番6で9を移す例。残高12なら対象9、片方だけ4なら不明。委任枠上書き、他口座の入金順、2の31乗の等価列、上限超過、保存後の差替えを照合。mandatory_transfer_requires_every_viable_path_and_never_selects_by_the_final_balance、overwritten_approvals_can_merge_only_with_the_same_target_result、equivalent_approval_paths_do_not_require_enumerating_every_sequence、interleaved_credit_must_fund_every_possible_order_of_the_debits、movement_projection_merges_before_its_state_bound_and_never_wraps、mandatory_movement_keeps_its_effect_and_unknown_neighbors_on_reopen、position-observation.test.ts|
|D03、D07|旧鍵・現行鍵・未登録・鍵交代、同額別出力、共有加入中断と名簿欠落で照合。public_backup_is_generation_bound_and_never_a_recovery_grant、committed_history_compares_the_entire_authority_without_claiming_recovery、owner_inventory_counts_each_hold_once_and_preserves_integer_amounts、owner_inventory_rejects_foreign_rows_duplicate_points_and_equal_total_replacements、read_only_owner_inventory_requires_the_complete_pinned_roster、owner_totals_match_the_selected_generation_and_checked_amounts、wallet-observation.test.ts|
|C01〜C03、C07、D10|全6モデル、監視期限直前・到達・再起動、受理済みと離脱、元の予約・試行不一致。stopped_claim_watcher_can_only_read_a_retained_result、late_result_requires_the_whole_original_reference、recovered_g14_uses_inclusion_clock_and_preserves_earlier_hard_end、lost_claim_acknowledgement_is_read_only_after_restart_at_watch_deadline|
|C04〜C07、D09〜D11|同一Jobの引落し後に拘束段階へ再編し、旧入金・後続Jobを消す。モデル表示失効、同一URL再接続、公開世代変更も前版と比較。deferred_debits_follow_the_selected_exec_slot_and_reorg_back_to_locked、pending_source_debit_never_accepts_a_second_committed_amount_or_premature_custody、duty_keeps_original_clock_and_selected_claim_without_inventing_legacy_seats、miner-observation.test.ts、worker-browser.tsx|

差分、Rust構文、呼出元と応答契約を静的確認。ビルド、型検査、回帰実行、実DB、署名、支出、公開操作、配備、pushは未実施。初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、無人後続Job、全体完成と公開再現は別々に未判定。

未確定の注文や複数支払人の競合には元IDごとの受理・拘束・解放の認証済み途中行が必要。独立復旧申請・取消・待機・限定手数料・後継発効、旧直接鍵、返金分岐、EOA等の移行先と受領額は本体側の採択・発効済み状態が必要。提供者の外部履行、Pruned履歴復元、非共有端末と全記録同時巻戻しの制約は[前版](t13-client-target-writers.md)を継承する。

## Agent Graph

各担当が合成入力を確認し、プレビューと送信SHA256を照合。GPT-6.3 Astra highの4件は完答。各git-dirのclients66に記録。計577入力、23,596出力（推論5,468を含む）、24,173トークン、推定0.948456米ドル。回答は自動実行せず、独立監査に算入しない。

|工程|SHA256|入力／出力（推論）|採否|
|---|---|---|---|
|主担当 review|97b5280ff5acc69d4ed90c7bfc4f729129b15654602d283e2c5e288d05dfe9bf|193／10,905（3,253）|対象結果を比較後に同一状態を統合し、実行可能な列の算術失敗は全体保留。必須取引は既存の順序判定を使用|
|採掘 tests|b539bf6ebb6480ab2c7f747eaead7c1e8e89de0f71c1189a671c424992b84cc3|120／6,480（1,928）|期限境界と原本照合、送出記録不変を採用|
|Wallet review|5fc6fca9ae50e28965f855dede18f8e3cae3044099010238a9ac60632eee09b2|140／3,358（115）|明細の同一性、排他集計、欠損と空、世代変更の切り分けを採用|
|Studio review|ad2134f6dd8c7ad8319fa74e92e6820d5577ce29175dac3ff8a57da9dd546beb|124／2,853（172）|Job、Claimと選択時点、個別承認と集約記録、支払、再編の比較を採用|
