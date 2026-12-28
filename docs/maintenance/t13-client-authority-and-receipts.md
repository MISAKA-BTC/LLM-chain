# T13 注文の再読とモデル権限、Courtの資料提供　clients76

2026-12-29　Codex③。専用ブランチ `codex/t13-complete-clients`。対象は新規Genesisでの通常経路。[Goal](t13-client-integration-goal.md)、[採択済み20 RFCの担当表](t13-client-completion.md)、[前回](t13-client-selected-envelope.md)、[Studio手順](../../../MISAKA-Studio/docs/ledger-observations.md)。実装と回帰定義の静的確認を記録する。

|対象|開始版|適用順|
|---|---|---|
|LLMarket|c305ce1d9e|6fd22e8fe2、41ced827cb、8b864a83e2、b78576121b|
|MISAKA-Studio|5c027d9|ef8559a、df45e9a、手順c46ba11|

## モデル規則の対象を訂正

[原則](../PRINCIPLES.md#palw-independence)、[RFC-0007のMainnet適用範囲](../rfc/0007-bft-model-admission.md)、[ADR-0007](../adr/0007-bft-only-model-admission.md)により、初期Mainnetの新規モデル決議は追加と停止だけ。§§10〜15の MODEL_RULE_UPDATE は将来候補。clients70の12件を当時の実装に即して読み直すと、静的に確認した8件、初期対象外1件、当時の接続待ち3件となる。clients75までの「規則更新は実装残」を訂正する。これは全体の進捗の再集計ではない。

[RFC-0019 §11](../rfc/0019-clients-rpc-and-diagnostics.md)に基づく選択理由・能力・原契約の照合は続ける。登録世代を数値規則の世代に転用しない。現行の投票を使って計算の意味を変更しない。プロトコル改定には独立した版と発効条件が必要。既存Claimは受理時の規則と原期限で再開する。

## 操作と再読の確認手順

### RFC-0016・0019　注文の通常経路

1. 同一受理内の指値、取消、差替え、約定と解放を含む履歴を用意する。[position-receipt](../../misaka/apps/cli/src/palw_position/journal/observation.rs) が [注文の復元](../../rpc/core/src/market_action/effect/assets/sequence/steps.rs) と既存の `moe3-action-acceptance-v6` を照合する。受理親、受理元、取引位置、署名原本、締切を含む注文、前後の口座・root、commitment、同一接続・epoch・generationを固定。通番の書込順が得られれば保存する。旧版の原本も引き続き読める。
2. 一致したときだけ [ローカルv7](../../rpc/core/src/market_action/client/steps.rs) を `stepsActionCheckpoint` に出力する。手元の独立したtxidと組で保全。RPCには公開照会だけを渡す。Studioは原本をブラウザに渡さない。表示は暫定。全約定、返金の出力、決済、支出可能、外部出金を個別に確認する。
3. [Wallet](../../wallet/core/src/utxo/context/market/receipts.rs) とWASMは rememberMoe3ActionReceipt → 再起動 → observeMoe3ActionReceipt、外部wRPCは getMoe3ActionReceipt、Rustは ActionCheckpoint::parse → read_market_action。選択子が変われば新しい子のヘッダーと同じ受理後状態を確認し、明細の確定子以外の差を拒否。受理撤回は previousAcceptanceRemoved と明細なし。未対応・履歴不足・範囲外・確定待ち・未観測は原因を保持し、同じ原本を再読する。接続断・矛盾・世代変更を未対応へ格下げしない。
4. 回帰は steps_keep_the_local_writer_sequence_even_when_the_legacy_action_also_matches、steps_pin_preserves_exact_release_and_allows_only_a_verified_new_child、steps_pin_never_promotes_an_unmatched_legacy_or_missing_transcript、pinned_order_steps_require_the_selected_action_and_clear_on_removal、receipt_preserves_u64_and_rejects_conflicting_acceptance。Studioの position-observation.test.ts で同一受理中に閉じる上場注文と5種類の不明理由を照合。旧保存点・復元不能な途中の注文は残高や通番から補わない。

### RFC-0004・0007・0019　外部採掘とモデル認可

- [mining review-paid-model](../../misaka/apps/cli/src/paid_submission.rs) は全指定モデルを同じ選択親とrootから評価。ヘッダーDAA、取得前後の選択点と公開世代、読取セッションを照合し、一部だけの結果を出さない。旧応答の取得不能な世代はnull。再接続・同じtipへの再公開時は全モデルを再読する。
- [registered_execution::model_authority](../../misaka/palw/sdk/src/registered_execution.rs) は自律型Genesis契約の発効を確認して policy、発効DAA、評価DAAと許可された2操作を返す。見積は候補、受理済みは選択親で評価。mine-paid-series の --quote と --inspect-rewards → Studio execution_contract.rs → ExecutionContractDetails。旧契約、未発効、旧クライアントで欄がなければ権限不明。新規署名を許可しない。デコーダの再読と実運転の適合判定を分離する。
- 回帰は selected_model_authority_starts_at_the_genesis_cut_and_cannot_replace_signed_rules、authority_is_optional_and_cannot_grant_rule_changes_or_retarget_claims。発効前、発効時、別の受付境界、権限の追加、旧Claimの差替え、2の53乗を超すDAAを確認する。

### RFC-0008〜0011・0015・0019　資料要求と手数料

- [選択済みCourt](../../misaka/palw/sdk/src/resident_job/court_v3.rs) → [報酬照会](../../misaka/apps/cli/src/paid_submission/series_award_receipts/duties.rs) → Studio paid_review/claim_duties → PaidProgress。GC2CRT03の登録・Original・Claim・予約・work・選択時計を照合し、申請、応答、判定不能を区別。公開期限ちょうどでは支払保留を立てない。拘束時刻ちょうどの応答は、未応答の判定に先立って受理され得る。選択記録を確認し、時計から処分、支出、資料の解放を許可しない。
- 一取引で複数の要求を支払った場合も、選択台帳の取引単位で一度だけ全件合計。義務・手数料各32件までを別表示する。省略分はSDKの全件集計に依存する。[3台照合](../../misaka/apps/cli/src/paid_submission/series_award_receipts/peers.rs) の courtSupply は同じ状態でClaim別に比較。全件一致、表示分と総額のみ一致、相違、未観測を区別。3台の一致から独立性や署名定足数を認定しない。
- 回帰は one_shared_charge_survives_a_withdrawn_reply_without_becoming_two_payments、hidden_material_rows_still_contribute_to_totals_and_overflow_is_rejected、publication_is_inclusive_and_lock_requires_a_selected_sweep、equal_material_prefixes_do_not_confirm_hidden_duties_or_a_withdrawn_original、Studioの selected_supply_counts_shared_fees_once_and_requires_the_original_work、selected_supply_separates_certification_payment_hold_and_inconclusive_at_lock、selected_supply_prefix_never_replaces_full_totals、workerReconnect。旧応答と再編による撤回で表示を戻し、古い応答を再利用しない。
- [登録表](../../consensus/core/src/palw_gc2/court_v3/registration.rs) の RELEASES は開始版で空。通常読取を追加した段階で、発効はしていない。旧TRACE、最小検証、別契約の時計は従来の扱いを維持する。

## 残件と検証担当への引継ぎ

[②の供給範囲](t13-codex2-client-evidence-goal.md) の独立復旧の選択履歴・後継支出と、保護された外部履行の現在照合は引継ぎ未到着。網・Genesis、owner・依頼、元の署名、選択親、root、DAA、公開世代が一致する原本を受領後、③のCLI、Wallet、WASM、Studioに接続する。旧受領で現在の支払を確定しない。別ホームの共有排他、実提供者の再照合、すべてのモデル・役務による無人循環も未判定。再編後は原期限を保持し再署名・再送を自動許可しない。

変更RustはLLMarket 14件、Studio 5件を構文確認。Studio開始版4a7c01ef3b以降のTS・TSX 45件に構文エラーなし。git diff --check と統合候補 LLMarket 09a8ed59f1、Studio 5c027d9 への git merge-tree でテキスト競合なし。型検査・ビルド・試験実行・ノード・実DB・署名・送金・公開操作・配備・pushは未実施。独立監査と公開条件は変更なし。

隔離会期なし。[全46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11は今回すべて未実測。検証担当が同一固定版の会期別台帳で開始する。C01〜C07で権限・役務・資料と6モデル、D01〜D04で混在注文、D07・D09〜D11で切断、同じ先端の世代変更、再起動・再編・両IBDと負荷を照合。6交代・第7世代、全席停止、並列Jobも対象。初回4台Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人後続Job受理、全体完成、公開再現は各々未判定。

## Agent Graph

GPT-6.3 Astra high。担当別の合成例のみ。各プレビューと送信のSHA-256は一致。全件completed。推論は出力の内数。自動実行と独立監査への算入なし。両専用worktreeのGit管理領域 clients76 に記録。

|担当・工程|SHA-256|入力|出力|推論|採否|
|---|---|---:|---:|---:|---|
|主担当 review|d2590bb56b1f11460b35b301987d92e7e1a28ee603340b66c8bf74c099d0ead9|150|3793|470|欠落と観測の分離、全件合計と部分表示を採用。役務ごとの費用配賦は行わない|
|市場 tests|05c1155542173503da20cc46e2f27170b45c4fd04e8907190e4ef9ff4fd54cd9|130|8009|2169|子の変更・改変・欠落の回帰観点を採用。別実装を導入しない|
|Studio review|7940c577a9adf942af3dc2b1533dd23c1539653bdb6983fa94cedad996450e50|134|2797|308|重複排除、32件境界、古い応答、拘束と処分の区別を採用|

合計入力414、出力14,599（推論2,947）、総計15,013。推定USD 0.587272。共通台帳に各1回計上。
