# T13 複数署名者の明細と再開時の原本照合　clients55

2026-12-28　Codex③。[実装Goal](t13-client-integration-goal.md)、[全20 RFC・ADR と受入表](t13-client-completion.md)、[clients54](t13-client-publication.md)の追補。専用ブランチ `codex/t13-complete-clients`。下記は実装と回帰コード作成の記録。実行判定は検証担当に引き継ぐ。

|対象|継承した版|今回の実装順|
|---|---|---|
|LLMarket|統合元 `79663c7f69` から `80fb2c62e6aea2c564ddded9ffd1216dcd9e01f4`|`92d706812044d829be8226bf629e7486823c5bb5`、`dc3f0f96daf6f72373a58d333d97925aa8d5aa27`、`a5a3d2a0451f89cdae21461e49e3eff037121667`、`55d481c0331c9f83b15942e7da46ffea52e037cd`|
|MISAKA-Studio|統合元 `4a7c01ef3b` から `91582c1fa789ae7346d1e502008917a3f980257f`|`33043290b7b2f8b6ffac78bfddbff26491d29de6`、`5b3ab7c0792df480f1251a1d79377701569c54bf`、`7969f5dbc0cb61e2fd13ec37a4cdf120b8b46b1a`。手順書込み `1dff66d6d9c1bde934c15a4a98e2fb6cb5c58c82`|

## 混在取引　RFC-0015・0016・0019　C01〜C07、D03・D04・D10・D11

1. [position-receipt](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs) と[履歴RPC](../../rpc/service/src/resident_observation/action.rs)で、受理集合と照合した全bodyから各候補の支払者、元ブロック、位置を採取。署名者候補は除外の手掛かりに限る。対象は原本照合済みの移転・代理移転・許可更新。各署名者固有の通番を別々に追う。
2. [共有処理](../../rpc/core/src/market_action/effect/assets/sequence.rs)は最大64件。選択親先行とbody内位置順は [ordered_body と受理ループ](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs)、連続板取消の優先は [venue::ordered](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs) に従う。全候補が成功した場合の通番順をブロック間の制約に加え、循環がなく、順序の定まらない組の処理が独立し、実際の前後通番が全員分一致するときだけ採用する。受理IDの並びは使わない。許可と残高を処理ごとに照合し、同じ署名者の注文・取消・差替えには既存の注文行、拘束と解放、約定照合を使う。自然な受賞や外部受領は別に確認する。
3. 同じ受取先に9と5が入る例では、集計14と対象9を区別。残高4で9を送る場合は、5の入金が先行した根拠が必要。許可11に対し許可12への更新と代理送金9が混在するときは、先に更新なら12→3、後なら11→2かつ最終12。順序不明では `assetEffect` は null。単独操作の `confirmed` に昇格させない。
4. [ActionCheckpoint](../../rpc/core/src/market_action/client.rs) と Wallet `observe_moe3_action_receipt`、WASM `observeMoe3ActionReceipt` は元の保存点と再照会を照合。Studioは同じCLI入力で通番後退・二重計上を拒否。所有者の通番不変なら代理者の許可額は全体区間内で減少する。再編時は元の保存点を残す。旧記録の欠落明細を新しい集計から復元しない。
5. 回帰は `overlapping_credits_need_each_payers_nonce_and_all_wallets`、`incoming_funds_require_an_earlier_slot_or_selected_parent`、`delegated_allowance_uses_the_exact_approval_slot`、`incoming_credit_and_listing_hold_need_the_signed_open_order`、`contiguous_body_order_rejects_nonce_cycles_and_honors_cancel_phase`、`bounded_schedule_handles_the_last_body_and_rejects_missing_witness`、`delegated_checkpoint_preserves_a_later_owner_reset_without_reassigning_the_spend`、Studio `position-observation.test.ts`。

## FalconとWallet　RFC-0001・0012・0015・0016・0019　C06・C07、D01〜D04・D10・D11

- [wallet falcon](../../misaka/apps/cli/src/paid_submission/falcon/account.rs) と [Wallet／WASM](../../wallet/core/src/utxo/context/authority.rs) は設定済みの実行環境、先端、取込世代と公開世代を照合。trusted contract の任意の `recovery.generation` は正規10進文字列、`recovery.roster` は発効条件の公開鍵順。凍結決議は親、世代、ネットワーク、効力DAAと照合。名簿がない旧入力は決議の一致を不明にする。CLIで世代を確認できない場合の新規署名・送信と受領履歴の更新は保留。
- [outbox](../../misaka/apps/cli/src/paid_submission/falcon/outbox.rs)で署名結果を完了記録の前に `signed-copy-v1.json` にも保存。完了行のみ欠損ならscope・review・intent・控えを照合して `receipt` で読める。再署名と送信権の復元は不可。新規EVM原本は当時の送受者、登録世代、期限・手数料・データに照合。旧記録では当時の認可を不明とする。撤回前の受領・移行の記録を維持し、繰り返し不在と再受理を区別。旧POSITIONは既存の移行ログがある範囲に限る。
- 回帰は `retained_signature_after_stage_loss_can_only_be_observed`、`restored_terms_bind_full_account_recipient_generation_and_gas`、`repeated_absence_preserves_original_receipt_and_reacceptance`、`freeze_decision_requires_the_trusted_roster_generation_parent_and_daa`、`selected_pq_detail_separates_freeze_boundary_from_owner_recovery_and_reorg`。

## 外部採掘・役務・支払　RFC-0004〜0011・0015・0016・0018・0019　C01〜C07、D07・D09〜D11

- SDK [resident_job](../../misaka/palw/sdk/src/resident_job.rs) と CLI `mining mine-paid-series` は受付・見積りの選択先、DAA、取込世代と公開世代を再照合。Job受理後は元の候補集合、lease・sequence、EXEC、予約、原期限、選出G14の保存済み署名と照合。受付契約を維持し、現役の別世代を代用しない。失敗・未実行時は同じJobの照合先を返す。
- [報酬照会](../../misaka/apps/cli/src/paid_submission/series_award_receipts.rs)は元の受賞の親と、後に観測した支払の先端を分ける。再読間の世代変更で支払・再投資・後続Jobが失効したら `publicationChanged` として再照会。元の受賞は選択が続くときだけ保持。後続Jobの受付と次のOriginalは個別に観測する。
- 回帰は `job_waits_for_its_bound_original_without_redrawing_a_missing_claim`、`a_service_payment_cannot_carry_a_prior_generation_through_the_final_anchor_check`、`failed_review_never_resumes_at_final_or_another_claim`、`duties_bind_one_original_and_do_not_survive_a_missing_publication`。
- Studioの有償workerは `launch_review` を起動試行ごとに消費。Mainnetの照合条件も維持する。旧UIは更新が必要。別タブの遅延停止・ログ要求は起動識別子 `run_id` で区別。CLIが原本と排他を管理する。見積りはPREPARED時の親と現在の評価点を分ける。手順は Studio の `docs/ledger-observations.md`。

## 未接続・検証境界

- 別署名者の注文と移転がさらに同居する場合、順序が定まらない許可更新や資金移動、重複原本、範囲超過は個別額を保留。既存の売買対応で解決できない場合は、本体側で選択親、受理、前後root、元位置、署名原本に結合した適用順と途中の増減・許可残高が必要。同期担当から履歴が再取得できた時点で同じ原本を再照合する。
- [独立復旧と一般旧資産](t13-client-pqcli.md)では、本体の発効済み権利、後継、原期限と受領額の供給が必要。署名結果と控えを両方失った場合は元の保全資料が必要。[外部履行](t13-client-publication.md)は認証済み提供者と保護済み履歴への接続が必要。公開条件、合意、署名権の変更なし。
- 両統合元からの差分で `git diff --check` と変更Rustの構文読取まで確認。型検査、ビルド、回帰実行、実DB、署名、支出、公開、配備、pushなし。Devnet会期なし。[46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同一版で会期前に台帳を作成し、初回Final、自然受賞、報酬拘束・成熟、UTXO決済、再投資、無人後続Job、全6有償モデル、6交代・第7世代、全体完成と公開再現を別判定する。

## GPT APIの記録

全件 GPT-6.3 Astra high、公開可能な合成例のみ。プレビューと送信のSHA256一致、完答。各git-dirの `clients55` に記録。回答コードの自動実行なし。独立監査への算入なし。

|担当・工程|SHA256|入力／出力（推論内数）|採否|
|---|---|---|---|
|main review|`42db808f57a873757a905e1c4a16a7bbfedbc3a983ab430f3f5732d1ff29fc01`|131／8920（1224）|主体別通番・途中残高と許可額を採用。全順列探索は使わず、合意実装の処理順と独立性を照合|
|position tests|`96acf349c6fce473b3958f28157696400ed07453609dcfc6b27559d042eb50b5`|112／3986（1594）|元役務・受賞と支払の時点分離、同先端世代交代を採用。独自の履歴モデルは不採用|
|wallet review|`791d3142821a262081d56a02fb545f4a0c7fbeddf3cd17602fbcef4124f8c492`|137／1580（197）|控えの照会限定、撤回保持、公開世代再照合を採用|
|studio review|`30176c5cdb25f77558aeee297b64f14f64d00a17a8aa5ad2f19ebb46dc2b6136`|133／5764（193）|起動確認の排他内消費、遅延要求回帰を採用|

今回のみ入力513、出力20,250（推論3,208を含む）、計20,763、推定0.814104米ドル。
