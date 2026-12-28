# T13 クライアント　複数支払人、外部履行の再照合、PANEL再開

2026-12-28、Codex③、clients67。専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)、[20組の仕様と操作](t13-client-completion.md)、[前版](t13-client-movement-paths.md)、[Studioの操作手順](../../../MISAKA-Studio/docs/ledger-observations.md)と併読する。差分は通常クライアントに限定。受付時の合意・原期限、送信権限と発効条件を維持する。

|対象|基点 → 前版|今回の適用順|
|---|---|---|
|LLMarket|79663c7f69 → 32c9bff7c5|55018d0a10 POSITION → 095bfc6c19 PANEL・Court → 323561856c 履行記録 → 139bc0ad91 照会専用SDK|
|MISAKA-Studio|4a7c01ef3b → 8cee576|4bfe5d1 Claim → 6d6d842 依頼ID検算 → 9d72a44 再照会 → a5f70c6 手順|

## 操作、証拠と復元

### POSITIONと市場　RFC／ADR 0015、0016、0019

CLIのPOSITION受領照会と外部RPC resident_observation/action は共通の rpc/core/src/market_action/effect/assets を使用。GC2の選択親と受理元、正規順序、元の署名と位置、隣接rootに結合する。sequence/consumedで支払人別に観測した通番区間と注文履歴を照合する。対象の署名者のwriters、orderedWritersへ他人を追加しない。本人の未確定候補を含む投影は従来どおり明示したv3・ローカル読取に限る。

sequence/alternativesは各支払人の後続処理に必要な最小通番を独立に求める。残高、委任枠、確定した板の拘束・解放と約定入金は同じ状態に反映する。成立し得る全順序で対象移転の実効量と委任枠の前後、最終口座が一致する時だけassetEffectを返す。途中の不足・桁あふれ、対象自体が不定、順序・残高の欠落、未確定の板変更、64個を超える同時状態では金額を保留。状態上限は読取用。最終残高を根拠に経路を選別しない。

元の取引IDとmoe3-action-checkpoint-v4でSDK・Wallet・WASMから再読。Studioで同じ受理位置を比較。支払人ごとの候補を新たに公開せず、旧保存点へ金額を補完しない。離脱・同一URL再接続・公開世代変更時は新しい選択履歴と保存した原本を再照合する。

### 外部履行　RFC／ADR 0015、0016、0018、0019

1. CLIの `palw delivery-receipt --journal DIR --policy POLICY --source SOURCE --recover-request` は既存の保護済み原本から依頼IDを復元する。通常の `--request ID` と排他。SDK external_fulfillment/evidence の共有ロック下で名前空間、元予約、保護点、引渡し記録を確認する。不在時は原本の復元が必要。停止は台帳全体に適用する。
2. StudioのWallet画面で保存済みgenesis・policyに対して送付元IDを指定する。runtime/api/observation/wallet は既存のワークスペース依存blake2b_simdでV1のフィールド順、u128金額とu64通番から依頼IDを再計算。通常の再照会フォームへ両IDを引き継ぎ、明示操作後に再読する。明細のコピーは確認済みの固定項目だけに限定。保存した受領記録も currentFulfillment=null、resendAuthorized=false を維持。
3. WalletのUtxoContextとWASMの `rememberExternalDelivery(genesis, policy, source, request, record)` に信頼済みローカルJSON文字列を渡す。元ID群と返った `wallet-external-delivery-v1` ハンドルを別に保持し、同じネットワークの `readExternalDelivery(genesis, policy, source, request, handle)` で再読する。最大16 KiB、要求ID、全体のSHA256、読取世代、保護点を検算。通信不要。更新後も以前のコピーを置換しない。コピーは履行台帳の代用や再送許可に使わない。
4. 現況は採用サービスが元台帳、4つのID、GuardedLedgerと認証済み照会をSDKの `review_recorded_delivery` に渡す。再ロック後の元予約と保護履歴に一致すれば状態と照合時のpublication・reservationを返す。照会のみの実装でも利用できる。既存のDeliveryでは `reconcile_recorded_delivery` が同じ経路を使う。照合結果は元台帳に受領証・停止を記録し得る。送出処理は呼ばない。欠落・停止から成功を推定せず、再接続後は再照合する。

### 採掘、資料提供、裁定　RFC／ADR 0004、0008、0011、0014、0015、0019

- paid_submission/panel_archive と miner_series は元のEXEC・slot、選択Original、発効済みPANEL契約と公開世代を確認。選択型のBlue下限到達後は有効な受付行を再確認。原期限、解放境界、証明書成立、旧契約の固定境界を区別する。
- `serve-paid-panel-archives --close-authority` は保存済み割当・送信先・親・原本を selected_replay/dispatch で照合する。送信直前に永続予約し、応答済み・上限到達・送出履歴不明の旧原本は選択受領の観測に限る。応答不明の再試行は元の枠と期限内のみ。後継が別枝に変わっても元の原本へ別の割当を付けない。awaiting_selected_receipt は選択受理の保証を持たない。
- `--inspect-rewards` の seriesJobs[].claimDuties をStudioのpaid_review、PaidProgress、ClaimMaterialsへ接続。選択親・DAA・root、署名済み原本、Claim、EXEC、予約、初回通知、承認、資料保持義務・請求、裁定を照合。FastCourtはSDKのselected_court_clockを共用し、担当Jobがなくても選択msを読み、両方ある時は一致を求める。旧DAA境界を代入しない。申立期間終了後も未裁定なら解決を待つ。履歴不在・資料判定待ち・過去の引渡しは現在の供給成立と分ける。

## 検証担当向け　未実行

[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11はこの差分で全て未実測。隔離会期は開始していない。検証担当は会期ごとに46行を準備し、前版の再現条件とともに同じ会期の原本、各世代、前後の選択履歴、出力と終了コードを残す。

|対象|手順と期待結果|回帰入口|
|---|---|---|
|D01〜D04、C04〜C06|上場・連続板の切替を含む混在取引。2支払人、各2候補と必須移転を5位置に並べ替え、開始残高5通りで全列挙と比較。最終額が同じでも途中不足・委任枠相違は不明。旧応答、再編、IBD後の同一性と負荷は別測定|foreign_candidates_never_enter_the_local_nonce_report、foreign_approval_overwrite_cannot_hide_different_allowances_at_the_target、competing_payers_match_all_small_credit_and_debit_subsequences|
|C03〜C07、D03、D10〜D11|応答喪失から送付元で復元。停止、保護履歴欠落、依頼ID差替え、提供者不応答、旧記録、再接続、再読を比較し二重履行を認めない|delivery_receipt_recovers_one_original_without_granting_delivery、tx07_saved_request_rechecks_the_original_without_replaying_delivery、interrupted_delivery_copy_keeps_legacy_and_safety_stop_historical、delivery_copy_rejects_changed_identity_amount_root_and_current_claims、checkExternalDelivery、delivery_reads_only_the_pinned_namespace_and_never_asserts_current_fulfillment、wallet-observation.test.ts、ledger-browser.tsx|
|C01〜C03、C07、D10〜D11|全6モデルで期限前後・同一親・再起動・交代と再編を照合し、旧原本の送出権が増えないことを確認|archive_floor_is_not_expiry_but_release_original_end_and_certification_still_stop、panel_provider_repolls_only_unresolved_dispatch_and_never_calls_it_selected、restored_panel_packet_cannot_repeat_an_ack_or_gain_a_legacy_send、provider_cannot_pin_a_replacement_successor_after_signing|
|C01〜C07、D07、D09〜D11|元のClaimを再読し、履歴の欠落、通知・申立・裁定、解放、受賞と再投資を個別照合。鍵交代と表示失効時は前版の照合も再実施|material_read_wait_is_not_release_or_a_missing_contract、archive_history_is_only_for_the_bound_miner_and_original、claim_material_history_requires_the_selected_signed_original_and_same_parent、fast_claim_without_a_review_job_keeps_its_own_clock、court_clocks_keep_notice_filing_and_unresolved_followup_separate、worker-browser.tsx|

差分、呼出元と応答項目、Rust・TS/TSX・変更CJSの構文を静的確認。ビルド、型検査、試験実行、実DB、署名、送信、支出、公開、配備、pushは実施していない。初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現は別々に未判定。

未確定の板変更には注文ID別の認証済み途中明細が必要。独立復旧と一般移行は本体に発効済み申請・取消・後継と資産別受領の状態が必要。外部履行の現況にはサービス側の認証済み照会と保護履歴が必要。Prunedでの保持・再取得は復元担当の実証に依存し、全保存先の同時巻戻しや未共有端末の保証はない。前版の未解決条件を継承する。

## Agent Graph

各担当が合成入力のプレビューと送信SHA256を照合。GPT-6.3 Astra highの4件は完答し、各git-dirのclients67に記録。入力534、出力25,646（推論6,743を含む）、計26,180トークン、推定1.030112米ドル。回答を自動実行せず、独立監査には算入しない。

|担当と工程|SHA256|入力／出力（推論）|採否|
|---|---|---|---|
|主担当 tests|535e71817c158739bf40dc2c492364fbffdcd3063028a4456a48aecd066761b5|165／14,214（3,434）|独立通番の小規模全列挙と委任上書きを採用。単独プログラムを移植せず既存fixtureに統合|
|採掘 tests|eead310612ed8b8b1320f94e3408245d1066c8a21c069aede8a9640289a8d603|113／6,578（2,729）|Blue境界、原期限、旧履歴、未確認の回帰を採用|
|Wallet review|edfcbe515b9844736ea30abe65e295e145e9a75bb1ca4bb217dcc671b3f6560c|137／3,986（384）|原本照合、履歴と現況の分離、途中書込と矛盾を採用|
|Studio review|d23fb2a76f01b7dd632d224944c072bccb518e4beba4c225fcdfc6b6ba2e6757|119／868（196）|選択時点と履歴の分離、混在応答の拒否を採用|
