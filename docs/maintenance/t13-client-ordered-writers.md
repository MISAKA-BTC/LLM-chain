# T13　同一通番の候補、Falconの支出、期限後の役務　clients58

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20組の対応表と46行の引継ぎ](t13-client-completion.md)、[clients57](t13-client-source-order.md)の追補。専用ブランチ `codex/t13-complete-clients` で通常経路と回帰コードを変更。以下は未実行の受入手順。発効条件、合意、鍵の権限、支出許可は維持。

|対象|統合元 → 直前版|今回の実装順|
|---|---|---|
|LLMarket| `79663c7f69` → `e1e8a8518f4f9a6f95f0106c1b67a845ca4fe1d6` |市場 `2875718d1850322d9a0e15eec6224a8ce723ca18`、役務 `ca2eb4ceab4f972958b1307a8cbe19410a53a2c9`、Falcon `cd3783a8d92d929d031928e34e19bdfbdfd1dc4d`、RPC・Wallet `cf6c41b18038f11f51e411eec51ae9fad01b7daf` |
|MISAKA-Studio| `4a7c01ef3b` → `a392fa2a0c577dd82f97328aa1735ee347253652` |市場 `eab2a412f6c537a1e053a0cb0252332548012149`、Falcon `228b245519136ba13161b87c7602bfa9236f7035`、原本非公開 `29f8d2d8d31d66f71ec887cf6b850e338479790c`、手順 `90d917a932a2cee7c68b8fcda7be5ff7ef614bd9` |

## 市場と資産　RFC・ADR 0015、0016、0019　C01〜C07、D03・D04・D10・D11

1. [CLIの受理照合](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs) と [RPCの読取](../../rpc/service/src/resident_observation/action.rs) は同じ [SDKの明細処理](../../misaka/palw/sdk/src/moe3_position/movement.rs) を使用。前版のGC2順序root、受理元、署名原本、親子の状態、対象モデル、全候補の検査を継承。[通番照合](../../rpc/core/src/market_action/effect/assets/sequence/consumed.rs)は既存の連続板取消の優先順とbody内位置に従う。各支払者の開始通番から終了直前までを前後両方向からたどり、消費した取引ID列が一意のときだけ非消費候補を除く。別支払者にはその支払者自身の前後状態が必要。全口座・許可額・拘束・解放・約定相手の照合を省かない。
2. `palw position-receipt` を通番5→7、処理順「6の別原本、5の承認20、6の対象移転9」で比較。対象の使用後の許可額11を確認。順序を「5、6、6」とした場合は通番6の帰属は不明。対象を先頭に移した場合は非消費。消費しなかった候補から失敗理由、手数料、返金、売買実績を推定しない。取消先の一致も個別に照合する。旧履歴や明細不足で順序を復元できなければ従来の確定範囲に留める。
3. 従来の `actionCheckpoint` と `moe3-action-acceptance-v1` はそのまま使用可能。完全な `nonceUse.orderedWriters` がある場合、[CLI](../../misaka/apps/cli/src/palw_position/journal/observation.rs)は追加の `orderedActionCheckpoint` を返す。これは信頼済みの手元の原本で、外部から取得しない。[v2保存形式](../../rpc/core/src/market_action/client/writers.rs)は全候補の型付き列のダイジェストを保持する。上限16 KiBを維持。公開問合せはv1と同じQueryだけ。ノードに保存原本を渡さない。
4. [Wallet](../../wallet/core/src/utxo/context/market/receipts.rs) と [WASM](../../wallet/core/src/wasm/utxo/context.rs) は独立のtxidと追加原本を `rememberMoe3ActionReceipt` に渡し、再起動後は元の原文または保存ハンドルで `observeMoe3ActionReceipt`。wRPCの `getMoe3ActionReceipt` は原文。SDKは `market_action::ActionCheckpoint::parse` と `read_action` を同一接続内で使用。v2は `getPalwFenceSchedule` の `moe3-action-acceptance-v2` を使う。保護点・取込世代・公開世代、受理body、署名と位置、前後の口座、64候補以内の全件を再照合。個別実効額と `nonceConsumedByOriginal` は別。未対応、世代不明、候補差替え、応答変化でv1に自動降格しない。撤回時は古い候補・実効額を現在値として返さない。別の子が同じ受理後状態を固定した場合は元の受理位置を維持する。
5. StudioのPOSITIONで操作、注文、保有の各公開IDを明示的に保存し、再接続または再起動後に再照会。保存先は接続設定別で各1件。保存原本、金額、コマンドは保存しない。同じLedgerSession内で直前の受理情報を比較し、再起動後の比較にはCLIの記録を使う。旧応答・接続先変更・後発要求を挟む。Studioの `docs/ledger-observations.md` も参照。
6. 回帰は `greedy_positions_agree_with_every_small_serial_subsequence`、`intervals_never_wrap_or_walk_unbounded_gaps`、`only_the_ordered_spend_after_the_approval_consumes_the_allowance`、`inactive_foreign_credit_cannot_fund_a_debit_or_hide_an_unexplained_write`、`ordered_nonconsuming_cancel_cannot_match_a_live_cancellation`、`ordered_action_uses_the_same_public_query_and_checkpoint_gate`、`receipt_wire_does_not_downgrade_or_mix_publications`、`ordered_wallet_receipt_requires_the_exact_local_sequence_after_reopen`、`ordered_receipt_preserves_skipped_nonce_and_requires_the_current_publication`、`wasm/tests/t12-wallet-rollback.cjs`、Studioの `position-observation.test.ts`、`ledger-browser.tsx` とruntimeの原本除去。

## Falcon　RFC・ADR 0001、0016、0019　D01〜D04、D09〜D11

- [登録・交代](../../misaka/apps/cli/src/paid_submission/falcon/outbox/carrier.rs)の原本に当時の公開権限、手数料入力、DAA、上限を保持。入力消費後も管理署名、必要な所持確認、承認世代と手数料署名を検査。旧記録は不明。新しい凍結は署名対象の親と将来の発効境界を照合し、確定済み凍結の継続を区別する。
- [支出と再読込](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt.rs)は元の送信先と未使用権限に加え、既知の保留・包含・スキップ・受理・撤回を検査する。保存済みの受理、撤回、再選択で同じ取引と移行記録を照合。通信中の記録変更、受領出力失敗、同じURLへの再接続を挟む。観測しても新規送信権限を与えない。
- [EVM原本](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt/payload.rs)は受理位置と別の格納元を検査する。GC2はヘッダーのSecurityParentまたは[順序を再現した受理元](../../rpc/core/src/market_action/sources/membership.rs)を使う。後者は空グループと直接EXECを含め、V2の受理IDと各body位置、親からの累積root、全順序rootを照合する。旧版の生のマージ一覧でGC2の履歴不足を補わない。原本のバイト列と格納元ヘッダーの一致は実行順位を示さない。実行結果は同じ選択枝のRPC受領記録に依存し、レシートツリーの独立検証は行わない。Studioで一致位置、実行位置、ガス、成功・失敗、POSITION移行先・拒否・受領額を比較。
- 回帰は `carrier_review_retains_public_fee_terms_and_generation_without_the_seed_path`、`new_freeze_requires_its_signed_parent_and_future_boundary_but_committed_freeze_survives`、`restored_call_requires_unused_grant_and_no_pending_inclusion_skip_or_withdrawal`、`returning_to_a_withdrawn_block_rechecks_the_old_execution_and_migration_after_restart`、`falcon_execution_requires_committed_bytes_from_a_distinct_payload_block`、`source_page_requires_the_original_gc2_extension_and_unique_ids`、`only_the_accepted_native_occurrence_supplies_the_evm_group_slot`、Studioの `wallet-observation.test.ts`。

## 外部採掘と役務　RFC・ADR 0004〜0011、0015、0016、0018、0019　C01〜C07、D07・D09〜D11

- [mine-paid-series](../../misaka/apps/cli/src/paid_submission/miner_series/recovery.rs)で登録後かつ結果の公開前に停止。失効後に両リンクがない場合も元の割当と設定に対応した登録記録に限定し、同じseriesの排他中に両予約と保存結果を再照合する。登録前失効から登録や採掘を開始しない。追跡側は保存結果を読み、変更しない。登録のみ、自然落選、原本あり、受理待ちを区別する。
- [資料転送](../../misaka/apps/cli/src/paid_submission/panel_archive.rs)の待機中に割当の撤回と再選択を挟む。元のJob、slot、署名群、ファイルSHA256と提供者を固定し、転送前後で同じ選択履歴と公開世代を照合。照合待ちは `archive_selection_pending` と `reconcile-same-selected-original`。旧応答だけで配信済みと扱わない。
- 回帰は `expiry_alone_never_creates_a_registration_but_recovers_a_lost_link`、`expired_series_recovers_the_sealed_original_without_reopening_mining`、`archive_requires_the_original_group_after_provider_wait_or_reselection`、`archive_reads_the_digest_bound_stage_once_and_rejects_replacement`、`expired_mining_preserves_a_reselected_original_archive_duty`。

## 判定と引継ぎ

- 同一通番に複数の成立列が残る場合や、前後に残らない途中注文で約定相手も特定できない場合は不明。取引位置と前後rootにひも付く途中の拘束・解放・約定記録が必要。Pruned再読込は復元担当が保持する同一版の受理位置・空グループ・EXEC・前後状態・世代診断に依存する。
- 独立復旧と一般旧資産の移行には本体の発効済み申請・取消・決議・境界・後継者・制限原資、旧所有者と権利別の受領額・撤回履歴が必要。外部支払は保護履歴と提供者の認証済み照会が [review_delivery](../../misaka/palw/sdk/src/external_fulfillment/native.rs) に揃うまで未確定。共有予約機構を使わない別端末の支出排他は保証しない。RFC-0013は提案段階。公開条件の変更なし。
- 変更Rustの構文読取と差分空白検査のみ。型検査、ビルド、回帰実行、独立監査、実DB、署名、支出、公開操作、配備、pushなし。Devnet会期なし。[46行](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が開始前に同一版の台帳で全6モデル、6交代と第7世代、BFT全席停止、並列、経済、復旧、同時負荷を計画する。初回Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、後続Jobの無人受理、総合完成と公開再現は別判定。過去の実測を合算しない。

## GPT API

公開可能な合成入力のみ。GPT-6.3 Astra high、全件プレビューと送信時SHA256一致、完答。各git-dirの `clients58` に担当別記録。回答の自動実行、独立監査への算入なし。

|担当・工程|SHA256|入力／出力（うち推論）|採否|
|---|---|---|---|
|main review|`04eaa3fac2d3a68682353ed842b9ea3111acac8143a3465f6f121ec518f74db4`|155／7985（508）|前後からのID列照合、残高の独立再計算。失敗理由の推定なし|
|position tests|`9097c06acadeb2200ac8a9ae6edf5abfe3c623324f8844db24c6cf0896d38c23`|136／5303（1854）|失効と残る役務の分離、再選択、原本競合を採用|
|wallet review|`d1ac5110bb3d62368992d4a3108b1ae669c43edfbbd15a2be2bd245cd31e342c`|137／3251（189）|撤回証跡保持、移行・実行の再照合を採用|
|studio review|`eabff161dd84b2f24468a2f37132892eb38ca8b5e095ac5931a738b70489d143`|133／3327（269）|公開IDの明示保存、旧額の破棄、通番別表示を採用|

入力561、出力19,866（推論2,820を含む）、計20,427、推定0.799128米ドル。
