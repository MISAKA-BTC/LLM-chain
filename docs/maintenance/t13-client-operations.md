# T13 クライアントの操作と復元　2026-12-27 clients43・clients50

## 2026-12-29　Codex③　clients81

外部RPC3台の報酬、合算支払と後続JobをClaim別に比較。SDKとCLIは再投資前に選択親の成熟と受付世代を照合。 LLMarket 4f53ea8bb3、Studio a7e3840、手順c24bfdd。[通常経路・回帰と再開](t13-client-claim-payments-and-cancels.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients80

CLIの delivery-receipt --compare-record をSDKのローカル再読へ接続。異なる依頼の台帳停止を維持し、予約欠落から再送を許可しない。 LLMarket de5ee24035、Studio 671207b、手順64c1bca。[通常経路・回帰と再開](t13-client-journal-and-migration.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients79

有償グループの実際の受理元を照合。model list --classes-only とStudioの候補一覧からIDだけをPOSITIONへ渡し、認可と表示承認を再読する。 LLMarket 4b6e4fdb71、Studio f2b3835、手順32cb7c1。[通常経路・回帰と再開](t13-client-locations-and-classes.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients78

分割送金、応答消失後の原本、役務の割当離脱と再選択の手順を追加。同一先端でも古い見積りを除外する。 LLMarket 98b55c4827、Studio 4d5dac5、手順b37ee1c。[実装・回帰と再開](t13-client-dispatch-and-payment-path.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients77

送信済みClaimの再読で退役・不在をFinalや失敗に数えない。共有支払・手数料・指定offer・後続の選択済み役務を再照合。 LLMarket bae54a6271、Studio 8fee2dc、手順8b0394a。[実装・回帰と再開](t13-client-pool-and-handoff.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients76

position-receipt と再読、review-paid-model、mine-paid-seriesの資料要求を更新。履歴不足の理由、同一tipの世代変更、受理撤回、部分表示時の3台照合を分離。 LLMarket b78576121b、Studio df45e9a、手順c46ba11。[実装・回帰と再開](t13-client-authority-and-receipts.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-28　Codex③　clients75

上場の新旧期間、抽選待ち、申請前後の発効検査、後続Jobの受付時予算の再読を追加。 LLMarket 667732ccba、Studio 724d99c。[実装・回帰と再開](t13-client-selected-envelope.md)。型検査と実行は別担当。

## 2026-12-28　Codex③　clients74

CLIのP2入力保護と加入時の試行照合、Studioの確認手順を追加。外部履行と別ホーム実動は未確認。 LLMarket 06fb2c9d8c、Studio 6f77a61。[変更・回帰・再開手順と残件](t13-client-intent-escrow.md)。型検査・ビルド・実測は別担当。

## 2026-12-28　Codex③　clients73

LLMarket eee119ed44、Studio dbd4e40、手順722ffc4。review-job-statusで元のEXEC確定子、Job、役務別の実転送を再照合。delivery-usageで予約、実測と未計測、全件取得、公開先の読み戻しを区別。[実装・回帰・再開手順と残件](t13-client-delivery-usage.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients72

外部Jobの配送窓と共有資源を予約前に検査。出力欠落時にUnixの完了記録だけから元の役務取引を復元し、送信権を増やさず子ブロックの確定内容を再読する。 LLMarket f29b2f7487、Studio 3b10ab9、手順2fc16b1。[変更箇所と再現手順、未接続と検証範囲](t13-client-service-recovery.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients71

保存したTicketと元EXECの目標、署名群、再開時の容量を照合。登録・結果の再読、3接続先の比較、GC2のローカル能力を区別。旧ライセンスの新規生成を停止。 LLMarket 627472dc6a、Studio 623ced0。[操作別の実装、回帰、未接続と検証手順](t13-client-certified-attempts.md)。ビルド・型検査・実測は未実施。

## 2026-12-28　Codex③　clients70

注文、P2、旧外部受領、GC2の見積と受理済みClaimで、証跡の再取得と不一致の動作を追加。 LLMarket 3286a9d725、Studio 0e696e6。[実装表、引継ぎと未実行回帰](t13-client-execution-contracts.md)。型検査・実動は未実施。


**2026-12-28 [clients51 の実装と引継ぎ](t13-client-completion.md)**　旧P2入力の保護、登録済みUnixホームの予約、選択受理別の市場明細、後続Jobの期限、Studioの外部受領表示を追補。現在の履行確認は提供者への再照会が必要。 実行検証は別担当。以下の旧記録は各対象版の時点を示す。

**判定**　通常入口に実装差分あり。全要件の実装完了は保留。型検査、ビルド、回帰・実機・隔離会期、実署名と資金操作は未実施。実測合格なし。公開発効、QF1の解除、配備なし。新たな会期やソース固定は行っていない。下記は検証担当が期待結果と照合するための記録である。

[clients50 の支払・移転と再開手順、未実行回帰、API利用記録](t13-client-receipts.md) に再照合の条件を追記した。以下の着手時件数は clients43 のもの。

## 対象と分担

|作業ツリー|開始 HEAD とブランチ|比較した codex/t13-client-integration の保存点|着手時のステージ／追跡差分／未追跡|
|---|---|---|---|
|LLMarket|56909e71efc5052f6462d2f4ecb2be73b00ad9a4　codex/llmarket-t13-devnet|7713ee77590bc897b4c396756b69edbe231a9558|0／515／359|
|MISAKA-Studio|a79f6e5e6c09ea08572041616bb26358af71d4ad　codex/llmarket-t13-observations|f11b07895d3341028cbd174ff9c8920728421845|0／11／20|

数はHEAD比の全体。未追跡になった保存点のファイルも実体と比較した。CLI、Wallet、Studioの同期画面や市場照会には保存点以後の変更あり。共有ツリーで他担当の作業も続くため、再現時は未追跡ファイルも含めて採用版と照合する。ブランチ移動、親コミットの取込み、ステージ操作なし。

- 主担当は Studio の明示的な Mainnet 採掘先と CLI のコマンド振分、通常の Job・登録・送金、受領照合と共有入力予約、SDK の役務と報酬、RPC 変換、Wallet の市場観測、wRPC/WASM、ブラウザ表示と統合記録を担当。新しい照合は下記入口から呼ばれる。
- [POSITION・外部支払](t13-client-position.md)、[認可CLI](t13-client-pqcli.md)、[Wallet・WASMとモデル表示](t13-client-wallet.md)、[Studioの読取と採掘画面](../../../MISAKA-Studio/docs/ledger-observations.md)に各担当のファイル・引数・保存先・回帰・制約を記載。POSITION の dispatch と Falcon の fee も主担当の共有予約を使用する。
- [実装管理表](t13-rfc-implementation.md)、[作業範囲](t13-client-integration-goal.md)、[原則](../PRINCIPLES.md)、[RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md)と[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md)が入口。§§1–4 は役割、単一Claim、型付き原因と市場、§5 は署名順・復元、§§6–7 は複数読取先と判定、§§9–10 は型、整数、履歴カーソル、後発読取に対応。§5.1 と暫定市場表示は構造採択・公開未発効。実際の受付時契約を維持する。
- 認可は [RFC-0001](../rfc/0001-principles-and-governance.md)・[ADR-0001](../adr/0001-principles-and-authority.md)、決済は [RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)・[ADR-0015](../adr/0015-dag-awards-and-settlement.md)、市場は [RFC-0016](../rfc/0016-position-market-and-rewards.md)・[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md)、発効と再現は [RFC-0020](../rfc/0020-devnet-release-and-migration.md)・[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md)。採掘認可は RFC-0007、選出と裁定は RFC-0008・0011、資料は RFC-0010。合意、TB1、EXEC 生成、GC2 復元、同期 RPC 本体と公開設定は担当外。

## 通常操作から再読込まで

以下の palw、wallet、mining は misaka のサブコマンド。SDK は native-rpc、CLI の耐久記録は Unix が対象。API 名は Wallet の WASM 表記、Rust では同じ名前の snake_case。読取だけの入口で署名・操作権を取得できない。入口に未対応のクライアントはその旨を記載した。全行の回帰は未実行。

|操作・契約と要求|通常の入口と応答照合|保存、再開、結果|回帰または検証入口|
|---|---|---|---|
|認可・見積り・選出前。登録済みモデル、manifest、checkpoint、採掘担当と費用上限|CLI mining mine-paid-series --inspect-authority、--quote。Studio RemoteMinerPanel から remote-miner/quote。採択済みモデル、genesis、候補親、manifest digest、署名ゼロ、手数料、待機理由を確認。自己ノード・旧プール不要|同じ manifest と既存 outbox を再読。登録済みなら同じ登録を照合。将来の選出は未確定。Studio の採掘専用接続と台帳読取接続は別設定|unsigned_quote_binds_manifest_parent_and_fee_without_exporting_paths、missing_original_cannot_lend_another_jobs_selected_authority|
|Studio 有償採掘先の選択。既存の Mainnet 発効設定と有限 series 契約|RemoteMinerPanel → [paid_mainnet](../../../MISAKA-Studio/crates/misaka-studio-runtime/src/remote_miner/paid_mainnet.rs) → mining mine-paid-series。node.remote.paid_series.mainnet は rpc、activation.manifest、activation.sha256、manifest_sha256 を必須とし、専用の checkpoint を選択。Testnet と隔離 Devnet の従来設定を維持。読取専用接続からの昇格なし|見積・報酬・明示起動は同じピンと outbox。起動要求の mainnet_review はコマンドと両 digest を照合。起動済みの条件が変われば旧カウンタを非表示。鍵はローカル CLI が既存の権限で使用。未発効・同期保留では進めない|explicit_mainnet_worker_binds_preview_and_pins_without_inheriting_a_read_endpoint、series_pin_checks_the_consumed_bytes_and_preserves_unpinned_cli|
|役務登録・同意。minimal-operator-preflight-v2、minimal-review-candidate-snapshot-v1、minimal-resident-cycle-v1|palw resident-authority、minimal-operator、prepare-review-job、sign-review-job。[照合入口](../../misaka/apps/cli/src/minimal_services/job.rs)で原親、凍結候補、固定報酬、JobOfferV1 の版2、鍵の役割、原資、確定したReady、元期限を照合。登録は世代、前代、Bond、worker、本文を再照合。秘密鍵はローカル|保存先は指定した packet と同名の .job-signatures ディレクトリ。操作と全入力を予約。再開時に同じ引数と --out から署名列を再使用。初回送信には同じ送信先、親、契約、原本、未消費 ready が必要。旧記録から送信権を発行しない|manual_job_recovers_exact_bytes_and_excludes_automatic_workers、resident_restart_excludes_redraw_even_with_another_carrier_and_fee_inputs、manual_job_interrupted_during_signing_cannot_reissue|
|提出と用途受理。compact/V2 Low と op 243|palw service-receipt --packet FILE --remember。[共通走査](../../misaka/apps/cli/src/palw_position/journal/observation.rs)で txid、署名込みhash、収録元本文と位置、選択受理、入力有無を照合。[用途確認](../../misaka/apps/cli/src/paid_submission/manual_job/dispatch.rs)で受理直後の子の確定状態中の元 offer または operator 原本を照合|鍵不要。送信と観測の排他、前回受理位置の比較、受理撤回、再受理を出力。履歴なしや次の子が未観測なら purposeAccepted は null。前回点の更新は出力成功後。リレー応答だけでは進めない|purpose_uses_first_child_after_acceptance_across_pages、service_handoff_requires_positive_evidence_and_consumes_once_even_without_ack、restart_requires_observed_removal_before_reporting_reacceptance|
|Job → Claim → 資料・G14・Court・Final。受付時の Minimal または旧契約|CLI palw review-job-status --pinned-block CHILD --offer FILE、gc2-materials、review-fee、pending-review-fees。SDK resident_job::accepted と [selected_duty](../../misaka/palw/sdk/src/resident_job/duty.rs)。mining mine-paid-series の既存 worker、Studio Node-free mining と Check Court materials。close、slot、reservation、Original、Work、Claim、G14配分、承認、公開資料、Court と Final を照合|元 outbox と署名済み登録を保全。資料 cursor は同じ tip・世代に限定。原期限 DAA/ms、waitReason、resumeCondition を再構築。旧契約に存在しない項目は null。旧割当を再抽選しない。Wallet の役務送信と Studio の独立裁定は権限外|duties_bind_one_original_and_do_not_survive_a_missing_publication、original_restart_restores_exact_stage_and_never_overwrites_other_ticket、duty_keeps_original_clock_and_selected_claim_without_inventing_legacy_seats|
|自然受賞・拘束・成熟・決済・再投資・後続Job|CLI mining mine-paid-series --inspect-rewards --checkpoint … と --service-recipient、任意の --service-successor CLAIM=OFFER。Studio PaidProgress と reward-income。[progress](../../misaka/apps/cli/src/paid_submission/series_award_receipts/progress.rs) は award、custody、maturity と役務入金を別の観測点で出力。palw service-income、Wallet observePalwServiceIncome、RpcClient.getPalwServiceIncome、SDK service_income は resident-service-income-v2 の受取人と任意の後続offerを照合|同じ原本から再構築。複数寄与を同一出力に再加算しない。再投資は sign-review-job --reinvest-claim の同一の成熟入力と釣銭を確認。直接支出と後続受理位置を別表示。旧応答で後続を推定しない|one_claim_keeps_distinct_award_and_service_cuts_and_drops_both_after_reorg、one_spent_pool_binds_both_local_awards_and_one_offer_without_carrying_receipts_across_reorg、service-income.test.cjs|
|上場・連続板と注文。MOE3、OrderContract、nonce、期間、指値、数量、手数料上限、取消・差替ID|CLI palw auction-status、position-limit、同 --replace、position-cancel、order-settlement、position-receipt、position-resume。Studio Order settlement / PositionPanel。Wallet observeMoe3OrderUpdate、RpcClient.getMoe3OrderSettlement / getMoe3OrderUpdate、外部 [OrderUpdate](../../rpc/core/src/market_order.rs) は palw order-read-contract の固定JSONを使用|CLI は review v2、原本、比較点を保存。両注文の同一公開状態を照合。WASM の呼出元は両結果を受け取った後だけ nextPaymentCheckpoint を保存。注文単独は旧 nextCheckpoint も使用可。null または失敗時は旧値を維持。Studio とブラウザは endpoint・網・注文ごとに再取得。約定と返金、決済を別表示|saved_order_checks_the_actual_removed_fill_even_at_the_same_anchor、unchanged_tip_or_reused_generation_cannot_hide_republication、order-settlement.test.ts、position-read.test.cjs|
|市場容量。moe3-market-capacity-v1 と moe3-market-round-supply-v1|palw market-capacity [--claim C [--round R]]、Studio Check capacity、Wallet observeMoe3MarketCapacity、RpcClient.getMoe3MarketCapacity、SDK market_capacity::read_capacity。CLI の market-capacity-contract を独立に固定。[変換](../../rpc/core/src/market_capacity/client.rs)は TIP、TIP/CLAIM、TIP/CLAIM/round/ROUND を厳密に照合。候補DAA、プロファイル、枠内訳、上限、permit ID、child と producer の index を区別|永続するのは信頼した設定だけ。再接続後に再読。非対応roundを短いキーで代用しない。lane-unobserved は null、明示的な非割当は false、候補は true。受付・支出権は与えない|capacity_contract_keeps_legacy_keys_and_never_downgrades_a_round、round_observation_binds_child_budget_and_candidate_without_inventing_a_permit、market-capacity.test.ts|
|POSITION 入出金・委任・売却代金・決済。GetMoe3Position v1 と v2 の任意拡張|CLI palw position-holdings、position-transfer、position-approve、position-transfer-from、position-receipt。Studio PositionPanel、Wallet/WASM [observeMoe3Position](../../wallet/core/src/utxo/context/market.rs)、外部 [market_position](../../rpc/core/src/market_position.rs)、SDK moe3_position::read_position / read_movement。固定親、モデル、owner、spender、任意のbond、供給と準備金、nonce、8桁 atoms、保護点を照合|同一の親と root で再読。CLI は確定した注文拘束を分離。元の受理ID集合に同じ市場の他操作がなく、op 243 の前後状態が揃った場合は CLI と Studio で移転の適用、受理のみを区別。同一宛先の[連続移転](t13-integration-status.md#統合後のposition連続移転)は全候補と署名者の通番増分が一致した場合に個別額と合計を照合する。混在時は[通番・注文台帳の照合](t13-integration-status.md#mixed-actions)を行う。現行口座応答の未観測の拘束、移転効果、外部支出可能額を補完しない。旧 settlement 欠落は null。WASM ではウォレットと bond index 0 を区別。Wallet は市場の署名を行わない|position_scope_keeps_wallet_and_bond_zero_distinct、selected_position_preserves_legacy_and_refuses_unbacked_withdrawal、movement_preserves_large_atom_counts_and_unknown_settlement、position-observation.test.ts|
|外部支払。発効済み P2 payout または認証済み提供者の契約|CLI palw market-payout status、Studio の明示照会で4読取先と保護済み支払記録を照合。元の protectedPaymentCheckpoint を Wallet observeMarketPayoutReceipt、RpcClient.getMarketPayoutReceipt、SDK market_payout::read_protected_payment で再読。SDK external_fulfillment::fulfill と既存予約の照会専用 reconcile_delivery は GuardedLedger と Delivery の認証済み receipt.request と external_reference を照合|元要求・固定資金・受領原本を再読。保護済み受取、支出済み出力、提供者の履行を区別。旧 market-lock だけでは履行不明。外部POSITION償還は未発効。Studio・Wallet・WASM は外部プロバイダの履行を認定しない|spent_recipient_requires_protected_acceptance_and_exact_durable_dispatches、tx07_reopen_after_unknown_delivery_and_preserve_receipt_on_conflict|
|UTXO と入力競合。ML-DSA-87、wallet-send、既存 Borsh 版の保持|CLI wallet send --yes、同 --quote FILE、同 --signing-journal DIR。--outpoint 指定は両方必須。[支払原本](../../misaka/apps/cli/src/wallet/send_quote/journal.rs)の金額、出力、費用、署名、元宛先を確認。Wallet Core と WASM pendingPaymentIds / paymentStatus / resumeSignedPayment / recoverSignedPayment は CAS、署名前意図、digest、最大費用を検査|Studio は操作IDまたは設定済みの記録を照会。CLI は wallet payment-receipt --operation-id ID または --signing-journal DIR で鍵を開かず履歴へ。--remember で比較点を保存。再実行は試行済みなら履歴を再読。共有 [grant_inventory](../../misaka/apps/cli/src/paid_submission/grant_inventory.rs) は既存EXEC、Job、登録、POSITION、認可fee、通常送金、新規P2の全入力のローカル予約を保護。通常残高と送金候補から除外。Wallet Core は独自の永続領域で再走査。再編で入力が戻っても署名と試行は保存|client_input_hold_survives_reopen_and_blocks_other_purposes、dispatch_evidence_is_monotonic_even_if_ready_survives、completed_exact_send_restores_same_bytes_and_rejects_changed_quote、amount_journal_binds_all_inputs_in_order_and_preserves_exact_scope、default_amount_reuses_identity_across_reselection_but_separates_payers、signed_original_survives_restart_but_unknown_attempt_cannot_dispatch、wasm/tests/t12-wallet-rollback.cjs|
|通常Account／EVM。LMCAUTH1、LMCFKEY2、LMC-EVM2、凍結・復旧候補|wallet falcon status / account / prepare / register / call / review-emergency / receipt。Studio WalletObservationPanel は status --owner を使用。Wallet observePqAccount と外部 paid-pq-account-v1 または paid-native-pq-account-v1。照会は owner、現行権限、登録・支出境界、旧予約。EVM は inclusion と正規 receipt を照合|CLI は .misaka-account-v1 に世代と nonce、送付先、元状態、原本と試行を保存。receipt --remember は選択位置と撤回を再読。同一tipの取込変更でも無効化。凍結下の復旧決定や旧資産の移行額は未確認。Studio は管理操作未対応|account_restore_never_reinvokes_the_signer_or_renews_an_attempt、pending_included_accepted_and_reverted_remain_distinct、authority_keeps_full_generation_freeze_and_unknown_migration_across_reorg|
|モデル画像。model-nft-scope と model-nft-metadata v1|CLI position-holdings と Studio、Wallet / WASM observeModelDisplay、SDK holdings、[RPC変換](../../rpc/core/src/model_display.rs)。モデル、委員、期限、PNGとdigestを確認。表示権と採掘認可は別|再接続、失効、異なる委員世代、再編、欠損で旧画像を消す。SDK は認証した状態から scope を導出。表示だけの Wallet ではノードの票検査に依存|metadata_scope_binds_model_committee_and_exclusive_deadline、metadata_requires_current_approval_tip_and_exclusive_window、model-nft.test.cjs|

## 通常起動と送金の復元単位

- Studio での初回準備は [設定と再開手順](../../../MISAKA-Studio/docs/ledger-observations.md)を参照。Mainnet 専用の私有ディレクトリは state_dir または既定の paid-miner 配下の mainnet。再開時に消失したディレクトリを自動作成しない。認可ファイルの相対参照は元の位置から解決し、CLI は読み込んだ実バイトを --manifest-sha256 と照合。見積中に同じ URL へ再接続、取込世代変更、tip 変更、認可原本の変更があれば破棄する。発効設定は照合済みの一時複製を子の存続中だけ保持。起動後の応答がなければ状態と元 outbox を照会し、起動要求を自動再送しない。
- Unix の wallet send --yes は全入力を対象に同じ署名記録と一回限りの送信処理を使う。従来の入力指定の scope は維持する。DIR があればその私有領域、指定がなければ ~/.misaka-wallet-sends-v1/ の操作別領域。見積指定では元の全見積、未指定では amount-request.json に元の入力順・手数料・親を固定。既定の見積なし送金は genesis・支払元・受取先・sompi・coinbase 限定条件の組を一つの支払いとする。再実行時は支払元特定のために鍵をローカルで開く。明示 DIR または元見積による保存済み照会は署名鍵を開かない。入力やtipが変わっても自動で別の支払いを作らない。意図的な別送金だけに新しい DIR か新規の見積を指定する。署名意図だけ、宛先または試行証跡の欠落、原本不一致は保留。予約と署名を含む同じホームを保全する。UTXO 集約には適用しない。既定保存時の ID は送信前に標準エラー、ACK 後の JSON では operationId に出す。payment-receipt は意図と原本を再検証し、未送信でも ready を消費しない。ウィザードの同条件の自己送金も同じ支払いを参照するため、過去の出力が消費済みでも繰り返しの新規支出を自動認可しない。

## 復元・比較手順

1. 検証担当は [全46項目](../devnet/verification-46.md)の同一会期を用意し、承認済み候補版・ツールチェーン・有効な設定と各読取先の同一性を固定する。証跡は会期台帳で各IDの下に分ける。対象版、親、root、候補時計、取込と公開の世代、依頼ID、署名込みhash、受理位置、原期限、旧点と新点、差分と拒否理由を保存する。鍵・トークン・私的な原本は外に出さない。3 peer の診断比較と4台の再現・特定契約の4読取先を別に判定する。
2. 同一網の同じ tip、選択親、モデル、口座、Claim、受取人、注文と比較点を各入口へ渡す。例として 9007199254740993 atoms は 90071992.54740993 POSITION。既に解放済みの残高から売注文拘束を再減算しない。残高・拘束・未決済は異なる時点の値を合算しない。保護済み量がない場合は不明。Claim予算の child 99 と producer index 2 は同一になる必要がない。round 18446744073709551615 は末尾まで保持し、隣接値での応答を拒否する。明示的ゼロと欠損を別々に入力する。
3. 署名前の予約、署名意図、署名原本の耐久化、ready、dispatch、応答消失、ACK、本文、選択受理、用途受理、成熟の各境界で中断する。意図だけなら保留。初回送信の積極的な根拠と全入力の所有が揃う場合だけ同じ原本を使う。二つの再開を競合させて試行増分が最大1、再署名ゼロを確認する。保管先にしか原本のない場合や送信直前の中断も試行を復活させない。
4. 同じURLへの再接続、別ノード、旧通知の遅延、取込保留、同じ先端での世代変化、元親の撤回、再受理、先端が進むページ走査、本文欠落を順に再現。接続ごとの読取を破棄し、復元後は元の比較点から再照会する。現在の出力不在を自己取引の成功にしない。履歴不足では比較点を維持し、同じ網の履歴提供先で再開。古い応答は新しい結果・予約を解除しない。異なるノードのローカル世代番号を相互に順序比較しない。

|受入項目|同一会期で観測する結果。全件未実測|
|---|---|
|C01|同一の Job・Claim の Final、自然受賞、受賞ブロック選択、元Ticket一回消費を別々に記録。候補だけで受賞にしない|
|C02|同じclose内の複数slot、別closeの連続受賞、同時当選と合流で Work、原資、先行義務が入れ替わらない|
|C03|報酬要求・拘束・確定点・成熟・解放・UTXOと決済位置を別々に照合。早期・重複・無効な請求拒否は本体担当の証跡と対応付ける|
|C04|配分、内部購入、POSITION、手数料、Burn、未払を契約別に整数突合。寄与額を出力に二重計上しない|
|C05|実際の成熟入力、再投資、釣銭と次のJobの選択受理を無人で追跡。最後のJob後の独立資金による再開を別に観測|
|C06|受賞・支払・POSITIONが撤回されたとき、旧値を消し、署名と入力保護を維持。再受理時に一度だけ再計上|
|C07|複数Claimの役務交代後も元期限、資料保持、支払・解放・返金待ちを責任期間の終端まで追跡|
|D01|BFT承認後の入金ゼロ、15合意分×40回と10合意時間の切替、既存市場を区別|
|D02|締切前後、乱数欠落、部分・全約定、返金、取消、差替前後の約定量・端数・価格・時刻・優先順を照合|
|D03|売買・内部購入・入出金・売却代金を原本と照合。競合入力・支払後の再編・外部受領記録不一致で完了表示を抑止|
|D04|容量3形式を同じ候補で照合。専用実行からPALW同時負荷までの8項目の計測と4台の再編・IBD一致は本体・復元担当|
|D07|登録、交代、発効直前・境界・直後、支出、凍結、復旧、旧資産移行と長期同期を区別。上限と拒否原因を照合|
|D09|承認前・承認中・期限到達・再編後を同じIDで比較。全台配置、Explorer と独立票検査は別証跡|
|D10|自前ノード・旧プールを使わない通常の登録・受付・選出と切断復帰。UI と CLI は同じ outbox、読取のみの入口は同じ選択履歴で比較|
|D11|網ごとの設定と署名domainを固定し、同一履歴・同一要求で許否、原因、期限、予約、差額を比較。隔離窓や時計差を明示|

A01〜A13、B01〜B15、D05、D06、D08 も全46項目の原票どおり未実施。新会期を開始していないため、開始時に検証担当が全46行の対象版・根拠・観測先と再開条件を設定する。全6モデル、6交代と第7世代、全席停止、並行 Job・復旧、長期経済と取得時契約別の Court 会計を別会期から充当しない。初回Final、自然受賞、報酬拘束・成熟、UTXO、再投資、無人後続Job、全体完成、公開再現は独立の判定である。

## 残件と本体・復元担当への依存

|必要な情報と互換条件|消費先、現在の停止・再開条件|
|---|---|
|GetMoe3Position の追加版。選択親・root・公開世代、owner/spender/bond、元tx・nonce・受理位置と実効移転量、注文拘束、取消・撤回を特定できる行|SDK read_movement、Wallet observeMoe3Position、Studio。v1/v2 を維持。旧応答では個別効果を未確認のままにする。注文残高の完全な配分には認証された状態または追加行が必要|
|認可 Snapshot の選択親・root・世代、凍結理由・復旧資格、申請、決議、取消、期限、独立支払、後継発効、旧権利と移行先ごとの受領行|CLI falcon、Wallet observePqAccount。既存版の空欄を復旧可能や移行完了にしない。未発効の独立搬送、後継決定と移行送信は未接続|
|同じ署名原本の送信先別受領記録、保管先子ポインタ、撤回・支払・役務が対応する有界履歴。現行の選択履歴・op 243 が欠落する場合は元の履歴を保持した読取先が必要|service-receipt、position-receipt、paymentStatus。Wallet は通常送金の既存意図に対応する独立保管原本・digest・入力資料が揃う場合だけ再送不可で復旧。署名者保管先との自動連携、旧 P2 の予約移行、別端末・別ホーム・CLI と Wallet Core 間の原子的排他、旧バックアップの巻戻しは未対応。Unix 以外の CLI、UTXO 集約、過去に記録を作らなかった旧送信は対象外|
|モデル承認の原票、選択時の委員と採択行、外部履行提供者による認証済み要求ID・受領IDと保護点|表示APIはノードの票検査に依存。外部提供者の実接続・Studioの履行照合は未接続。外部POSITION償還を有効化していない|
|設定された採掘先、資料提供者、役務権限、稼働中の通常workerと選択履歴|Studio は専用 ledger_read と有償採掘の mainnet 設定を分離。一般 NodeNetwork の既定値、管理署名、役務の自動加入には変更なし。CLI worker は有効な設定と既存の権限が前提。Wallet・WASM 単独の採掘実行や資料送信の権限は追加していない。無人循環・全負債の実測、独立監査と公開判定は保留|

## 引継ぎ用の差分照合

作業ツリー外の `../evidence/clients50/main/client-sources.tsv` と前回の `../evidence/clients43/main/client-sources.tsv` は関連するソースと記録のパス、SHA-256、追跡区分の控え。共通ファイル内の既存実装や他担当差分も含むため担当行数や固定候補の証明には使用しない。両ツリーの HEAD とステージを再照合し、対象の追跡差分は git diff --check、未追跡の対象ファイルは末尾空白を確認。型・実行・統合の検証は行っていない。

## Agent Graph 利用記録　clients43

各担当が合成入力を確認し、プレビューと送信時の SHA256 を一致させた。gpt-6.3-astra、implement は xhigh、他は high。工程別の別会話で全7件完答。出力は推論を含む。回答の自動実行、非公開コード、鍵や実ログの送信は行っていない。ツリー外の共通証跡は ../evidence/clients43/ の担当別ディレクトリ。既報会期や子の記録を重複加算しない。

|担当・工程|SHA256|入力|出力（推論）|採否|
|---|---|---:|---:|---|
|main tests|e0a323f2420df3a3ee7752b77b037dfb555e5e5d638d152c3d40707486ab246e|104|7501（3046）|null と欠落、短縮拒否、世代・予算・期限の境界を採用。単独サンプルの移植なし|
|main review|f639c8a011440502fa934471dc79b4d014cb4108b38281749bbdd7f9af98fe85|165|4550（299）|試行と古いreadyの併存、再発行禁止とACK分離を採用|
|position review|a00b366eac0ac49fdc013957b3971177f5be5236fa13b85395dca3a6c1760b14|202|1174（178）|同時再開と耐久化順を採用|
|pqcli tests|9756418a63cb93dfcc898b6c69d9e4d0be44e32b29dcde56d8ef749b44c64a2d|116|7052（3699）|欠落権限、送付先、genesis、署名IDの境界を採用|
|wallet implement|30d64b1a8a16cfc95d9195fd82a2a97bb1d8c4ccec80f0e96f2ab39fa10c718f|191|12333（8805）|署名前意図、旧タグ保存を採用。既存CASを使用|
|wallet review|78d3a1b55e135905ad2b7ee0a368e11bc0b28069357c42b8c7a48cce9f3f4793|166|663（161）|遅延応答と同じtipでの再読を採用|
|studio tests|195e874174ba5c3daca035faa243316e0c2846dd9041ab450ea99e3f1006e11e|121|7982（2587）|同一URL再接続、旧応答、大きな世代の隣接値を採用。UI処理は現行実装で構成|

合計入力1,065、出力41,255（推論18,775を含む）、総計42,320、推定1.658720米ドル。API回答を独立監査・実行合格には計上しない。

### clients55　外部採掘の再開と選択履歴

[操作と回帰](t13-client-mixed.md)。CLIとSDKは保存したJob・EXEC・候補集合・署名役務・原期限で待機理由を再構成する。Studioは有償workerの起動試行と停止対象を識別する。公開世代をまたぐ支払と再投資は再照会待ち。実機での切断、再編、自然受賞と後続Jobの無人確認は未実施。

### clients56　採掘登録の宛先と送信履歴

[実装、回帰、再開条件](t13-client-execution.md)。現行の登録に準備時と現在の採択・原期限・予算と公開世代の再照合を適用。共有ドラフトは送信前に許可を消費し、応答喪失後は元の登録を追跡する。受信前の停止でも自動再送しない。実行検証待ち。

### 2026-12-28　Codex③　clients57

[実装、回帰、再開条件](t13-client-source-order.md)。CLIの報酬照会は登録・予約と保存結果を照合。Studioは任意保存した役務の公開IDを同じworkerと認可で再照会。同じ先端で公開世代が変わった結果は混ぜない。実行検証待ち。


### 2026-12-28　Codex③　clients58

期限切れの採掘を再開せず保存済み結果を復元。資料転送前後の原本と選択世代を照合。市場v2、Studio再照会、Falconの受領照合も追加。[変更順、受入手順と残件](t13-client-ordered-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients59

後続Jobの登録署名後に別割当と準備消失を区別し、CLIとStudioで原期限と再開条件を照合。市場返金、Falconとモデル表示を更新。[変更順、受入手順と残件](t13-client-indexed-orders.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients60

登録とOriginalの公開リンクを失った場合の読取・復元、個別EXECの後続割当での落選照合、返金先出力、P2送出と外部履行の再開を接続。[変更順、受入手順と残件](t13-client-refund-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients61

受賞親にある系列外の後続Jobを指定Claimから追跡。移行受領と注文返金は撤回後に再照会する。[変更順、受入手順と残件](t13-client-order-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients62

外部Claimの監視は保存原本と選択割当・EXEC・Claimを再照合し、再接続時にも同じ先端で再送予算を維持する。役務の成熟と後続Jobの受理を個別表示。[変更順、検証担当の再現手順と残件](t13-client-trade-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients63

CLIは履歴v4を明示保存。Walletは rememberMoe3OrderUpdate で不変のハンドルを作成し、observeMoe3OrderUpdate で復元。Claimの原本と先端別の送出予約を一緒に保全する。Falcon検索は個別受理照会への入口に限る。[対象版、復元手順、回帰と残件](t13-client-restart-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients64

署名済みOriginalの送出枠、役務配賦と共有UTXOの照合、支払再開、選択板を更新。応答消失、切断、世代交代時の再読を追記。[適用順、操作、再現手順と残件](t13-client-selected-book.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients65

登録と原期限から署名済みOriginalの全件を再読。再編時の送出保留と役務収入の世代交代をStudioに接続。旧通知は選択受理に数えない。 LLMarket 4ac9ef44f5、Studio d2f1c32。[適用順、回帰、再開条件](t13-client-target-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients66

監視期限後の保存済みG14・Final・受賞の再読を追加。Studioで受賞の拘束・引落し・残額と受取人別の入金を区別。 LLMarket 3544f81f28、Studio 0e69b58。[変更先、回帰と再開条件](t13-client-movement-paths.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients67

PANEL提供の送信予約を再起動後も維持。選択Original、資料義務、通知とCourtの選択時計、履歴上の引渡しをCLIとStudioで照合。 LLMarket 139bc0ad91、Studio 9d72a44。[適用順、回帰と再開条件](t13-client-shared-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients68

受賞後に進んだ支払先端の親で後続Jobを照合。親の欠落と手数料解放を区別し、競合注文と口座も同一履歴から再読する。 LLMarket e931f6df27、Studio 945b343。[適用順、回帰と再開条件](t13-client-bid-refunds.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients69

Claimのグループ送出で同じ予約・原本を確認。見積りと報酬照会に同じ後続対象を使い、モデル認可と実行契約、受賞と役務支払を個別照合。通常CLIの3ピア比較を追加。 LLMarket 722d9d78b8、Studio 10e9de4。[要件、変更先、統合手順、回帰と再開条件](t13-client-acceptance-windows.md)。実行検証は未実施。
