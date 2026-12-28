# T13 クライアント　競合する買い注文の返金、口座と後続Jobの復元

2026-12-28、Codex③、clients68。両方とも専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)、[全20 RFC・ADRの入口と条件](t13-client-completion.md)、[前回の複数支払人・外部履行・PANEL](t13-client-shared-writers.md)、[Studio手順](../../../MISAKA-Studio/docs/ledger-observations.md)を引き継ぐ。実装差分は通常の読取・復元経路。合意、受理時の契約、原期限、公開条件、署名権限を変更しない。

|対象|統合版 → 前版|適用順|
|---|---|---|
|LLMarket|79663c7f69 → c0a74d6a2f|c86451611c 市場 → 39e86b110f 口座保存 → 763b867e8f 再投資 → e931f6df27 共通の撤回照合|
|MISAKA-Studio|4a7c01ef3b → a5f70c6|7565344 返金 → 5115eda 後続Job → 945b343 手順|

## 通常操作と再開条件

### 市場　RFC・ADR 0015、0016、0019

CLIの palw_position/journal/observation/movement と外部RPC resident_observation/action は同じ AssetRows、注文索引、通番の実行順、funded refund を読む。署名原本、受理ID、出所と位置、GC2の適用順、同じ市場の選択親と受理直後のrootが前提。最大64候補。競合する買いのある場合は前後それぞれで繰延行を一度走査し、同じIDの支払待ち行と重複させない。

1. 注文IDで確定する成功を先に固定。同じ支払人でなお競合する買い注文だけを調べる。前後とも索引の明示的な `not-found`、元取引IDの返金が空から支払人宛の預託全額へ変わったこと、繰延時のBlue一致を要求する。成立後の取消や自己約定防止でも全額が戻り得る。返金額だけで不成立と判断しない。
2. 該当候補に `orderedWriters[].refundRecord` を付け、全通番を再評価する。未確定候補は不明のまま。移転原本が成功した場合は残った全候補の口座・委任と実効量を照合。不成立の原本は全候補を残し、当該原本自身の返金債務だけを `fundedRefund` とする。支払先UTXO、成熟、支出可能性は個別判定。
3. 新証拠を含むときは `moe3-action-checkpoint-v5` に全候補と不明ID、成功・返金行のダイジェストを保存。RPCは `moe3-action-acceptance-v4` を明示要求する。以前の照会・保存形式は従来の意味を維持。旧ノードから新証拠を補完しない。CLIの照会、ActionCheckpoint／read_market_action、Wallet・WASMの `rememberMoe3ActionReceipt(transaction, checkpoint)` と `observeMoe3ActionReceipt(transaction, handle)`、Studioの受領再読で同じ原本、先端と公開世代を比較する。金額は整数で維持する。

### 口座、凍結、選択枝　RFC・ADR 0001、0018、0019

Wallet Coreの UtxoContext とWASMで、信頼した設定から作成済みの契約と別保管のownerに対し `rememberPqAccount(contract, owner)`。完全な選択口座、権限、親、状態root、凍結、旧POSITIONと移行明細を専用の不変領域へ保存する。上限144 KiB。支払記録の上限は従来通り。保存中に世代が変われば結果を破棄。返った `accountCheckpoint` を別に保管する。ハンドルは署名・支出権限を与えない。

- 切断時の `readSavedPqAccount(contract, owner, handle)` は historicalOnly。再接続後の `recheckPqAccount(contract, owner, handle)` は旧ヘッダを前後で確認し、選択中なら現在の公開世代で同じ旧明細を再取得する。鍵変化の検出は独立復旧の成立を意味しない。凍結決定には信頼した名簿・世代・署名親・発効境界を要求する。撤回された凍結を現況に持ち込まない。
- 市場と口座は共通の ActionCheckpoint の履歴照合を使用。追加枝がない場合もV1/V2の削除列を突合し、最大32個の離脱ヘッダを順にたどる。旧位置の離脱と合流先が現在の先端であることを再確認。追加列も受理行も空で、再受理の主張がない場合に限る。追加枝があれば既存の全ページ照合を維持する。CLIは照合済みの先端を比較に渡し、旧審査点の離脱を保存する。履歴欠落、空応答、切断、途中の再編では撤回・再送を認めない。

### 役務支払から後続Job　RFC・ADR 0003、0004、0008、0011、0014〜0016、0019

`mine-paid-series --inspect-rewards` の series_award_receipts で指定したClaimとofferを照合。支払先端が受賞観測より先なら、同一importの支払公開世代とDAAを確認し、支払ブロックがコミットした親の状態を一括で一度追加取得する。支払後のUTXO root、受賞観測の親、後続Jobを観測した親を区別する。元受賞ヘッダと収入を再読し、公開世代が変わった結果は保留する。

Studioの paid_review、paid-handoff、PaidProgress は `serviceIncome.successorCut` と後続観測の親、root、世代、元Job、slot、Claimを照合する。明示的なnullなら支払だけを残す。省略された旧応答のみ旧受賞時点の照合を許す。EXEC確定後、Claim未観測でOriginal手数料が解放済みならSDKの `original-fee-released` と `reconcile-original-reservation-and-fees` を引き継ぐ。再編で拘束が戻った場合は元の選択状態を再評価する。新規送信や割当の許可には使わない。

## 検証担当向け　全項目未実測

[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を省略せず、検証会期ごとに別の46行で計画・実施・照合する。本担当は隔離会期を開始していない。既存手順に次を加え、原本、前後の選択履歴、世代、出力と終了コードを同一会期で保存する。

|対象|再現条件と期待結果|回帰入口|
|---|---|---|
|D01〜D04、C04、C06|上場・連続板の同一通番に買いと移転を置く。全額、部分額、別宛先、重複、取消、自己約定防止、索引欠落を比較。元の買いと移転を個別再読し、4台の再編・IBD後にも金額と不明を比較。負荷と資源は別途実測|full_funded_refund_excludes_only_the_unplaced_bid_on_checked_roots、refund_exclusions_recompute_the_whole_sequence_and_leave_unrelated_ties、refund_journal_and_pending_payout_are_mutually_exclusive、funded_writer_pin_requires_the_same_refund_and_surviving_movement_after_restart、position-observation.test.ts|
|C06、D03、D07、D10|分岐置換と祖先への後退を別々に行い、途中欠落と再受理を比較。再起動後の元予約と返金先を照合。新しい位置のない後退から旧効果を復活させない|ancestor_retreat_requires_two_exact_removal_only_projections、removed_headers_must_reach_the_join_in_reverse_order、verified_retreat_preserves_removed_review_and_resumes_from_the_join、restart_requires_observed_removal_before_reporting_reacceptance、refund_credit_cannot_move_between_publications_or_survive_a_withdrawal|
|D07、D09〜D11|登録・発効前後、鍵交代、凍結、旧資産受領後に口座保存と再読。別owner・設定・同じURLでの再接続・同一先端の世代交代を比較。従来の通常支出、画像承認・失効の再読も継続|pq_checkpoint_binds_the_owner_profile_and_exact_original_bytes、pq_recheck_separates_rotation_republication_missing_history_and_removal、pq_recheck_never_carries_a_withdrawn_freeze_into_the_current_authority、pq_history_reopens_the_full_asset_view_without_relaxing_payment_limits、wasm/tests/t12-wallet-rollback.cjs、前版の表示回帰|
|C01〜C07、D10、D11|全6有償モデルでClaimから受賞、複数slotと合流、拘束・成熟・決済、再投資を個別追跡。二つの受賞が同じ支払に入っても指名したofferだけを後続に結ぶ。親の欠落、解放済み手数料、再編、再接続後の遅延応答と役務交代を照合|newer_payment_uses_only_its_own_committed_parent_even_without_a_visible_offer、released_original_fee_stops_waiting_until_the_selected_hold_returns、successor_publication_distinguishes_descendant_unavailable_and_legacy、one_payment_links_two_awards_but_only_the_nominated_successor、paid-handoff.test.ts、workerReconnect|

両統合版からの差分、入口・呼出元、Rust構文、Studioの変更TS/TSX 37ファイルと変更CJSの構文のみ確認。型検査、ビルド、回帰実行、実DB、署名、支出、公開、配備、pushは未実施。初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、後続Jobの無人受理、全体完成、公開再現はそれぞれ未判定。

## 未接続の契約

- 複数の板変更から実効量を一意に読めない場合は本体の注文ID別の途中状態が必要。受理位置、順序、モデル・所有者、予約・解放、約定と出力の対応を選択rootと一緒に供給できた段階で market_action/effect と resident_observation に追加する。旧読取では不明を維持する。
- 独立復旧と一般の旧資産移行には本体の発効済み申請、取消、後継認可、資産別の送付元・受取先・金額・受理位置が必要。pq_account と authority の履歴照合に接続する。口座差分から復旧理由や移行完了を推定しない。
- 外部履行の現況は提供者の認証済み依頼別照会と元の保護台帳に依存。未共有の別端末、全保存先の同時巻戻し、Pruned履歴の再取得は前版の条件を継承。同期・復元担当の保持と再取得、公開設定、独立監査は未確認。

## Agent Graph

担当別に合成例のプレビューと送信SHA256を照合。GPT-6.3 Astra high、4件完答。git-dir内 clients68 に記録。入力562、出力12,182（推論3,124を内包）、合計12,744トークン、推定0.491776米ドル。自動実行せず、独立監査には算入しない。

|担当と工程|SHA256|入力／出力（推論）|採否|
|---|---|---|---|
|主担当 review|460167074520c815ac374c8dabf38d94a49921d6993aaf4c66706cd7a4f9c5d5|177／2,338（413）|注文索引と返金の両証拠、取消・自己約定防止の除外、通番の再評価を採用|
|Wallet review|6b1e0ccc0aefd4c807f422f41a02f3cfa3d8a7ddc7043eca41e6d5ef55dac9a7|145／3,973（389）|撤回の積極的な確認、履歴と公開世代の分離、古い失敗の破棄を採用|
|採掘 tests|4a34de4427b1f4a2085e0c37fc453587dfff635deefdae2fdfa76a4b0c56bb78|122／5,303（2,187）|親と支払後状態の分離、欠落・世代回帰を採用。既存fixtureへ統合|
|Studio review|9762ef1d10fc672abd5eba92f6cd64b780974185a12afbeb39dc7a448274be03|118／568（135）|受取先、合算支払と指名Claim、後続対応、再起動時の撤回を採用|
