# T13　約定時点、支払原本、採掘登録の再開　clients56

2026-12-28　Codex③。専用ブランチ `codex/t13-complete-clients`。 [Goal](t13-client-integration-goal.md)、[20組の対応と46行の引継ぎ](t13-client-completion.md)、[前版の実装](t13-client-mixed.md)への追補。合意、権限、発効点と旧契約の解釈は維持する。

|対象|統合元と前版|今回のローカルコミット順|
|---|---|---|
|LLMarket|`79663c7f69` → `ec7290849177b2b8f62fee5898c078b594f1a788`|市場 `cd6447305064092ae3070b0ffe09e5afedc8fd4e`、採掘 `6f43047cabe025e0d78e5c478b1ba6f22c42c1e6`、受領 `5be2f7ad5aa136fb98394f8bf761b8ebc299a9fc`、支払 `3e8055809d9ba7b1db3f7ad48a94af0847d8c6c3`、再照合 `970ec930ef4c40e7348a6838ee73552b8cffea8f`|
|MISAKA-Studio|`4a7c01ef3b` → `1dff66d6d9c1bde934c15a4a98e2fb6cb5c58c82`|照会 `655063c68de608b12a458182eb3837319edbfb33`、予約 `31f5899524bde8ca3d14b0a7cecb7d7d69747953`、手順書 `8e7849dbafd2dbe0a13d5d47a2ff2b81931c2fd3`|

LLMarketは一式で統合する。個別適用時は受領が使う `verify_held` と `client_held` を支払コミットから先に取り込む。以下は未実行の受入手順。

## 連続板と上場中の注文　RFC-0015・0016・0019　C01〜C07、D03・D04・D10・D11

- [RPC](../../rpc/service/src/resident_observation/action.rs) と [CLI](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs) は同じ署名原本、受理元、索引、受理と直後の選択子、前後rootを照合する。[処理順](../../rpc/core/src/market_action/effect/assets/sequence.rs)は最大64操作について、親、body内位置、連続板取消の段階、署名者ごとの連続通番、連続板の優先順位を使う。順序未確定の二つの入金は重ねられる。入金を使う出金には先行の根拠が必要。
- [約定](../../rpc/core/src/market_action/effect/assets/cross/execution.rs)は新しい両注文の同じ連番・枝番、価格、数量と相手を照合し、入ってきた注文の時点で一度だけ買い手に計上する。古い買い注文に対する新しい売りは注文IDから相手を取得し、今回の脚だけを扱う。上場中の別署名者の注文・取消・差替えは本人の通番区間と台帳の開始・終了IDで照合する。対象の途中額、全口座の最終値、許可と通番が一致した場合だけ個別額を表示する。
- 所持3、即時約定3、後続の約定3、移転9を同じbodyに置く。後続約定が移転の前なら実効9、後なら不明。所持6に含まれる過去の約定を再計上しない。受取人が先に15を売り拘束して取消後に9を受け取るケースも照合する。SDK、Wallet `observe_moe3_action_receipt`、WASM `observeMoe3ActionReceipt`、CLI `palw position-receipt` とStudioの再読込を同じ原本で比較する。既存の `assetEffect` 形式、単独確認・決済・利用可能額の区別を維持。
- [回帰](../../rpc/core/src/market_action/effect/assets/tests/execution.rs) は `maker_credit_is_spendable_once_at_the_incoming_ask_slot`、`incomplete_or_different_maker_rows_never_supply_missing_funds`、`foreign_listing_hold_and_release_use_the_recipients_own_interval`、`independent_ask_in_another_body_may_credit_the_same_recipient`。明細不足、順序が定まらない競合、重複、上限超過は不明。復元担当が履歴を回復後、同じ原本から再照会。なお判別不能の場合は本体担当に受理元・索引・署名hash・前後rootと結合した適用順、途中残高・許可と解放の行を依頼する。

## 受領と入力予約　RFC-0001・0012・0015・0016・0019　C06・C07、D01〜D04・D07・D09〜D11

1. [通常送金](../../misaka/apps/cli/src/wallet/send_quote/journal.rs)、POSITION、[Falcon](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt.rs)、Job・役務の原本を再読込。接続先ごとの保存点を既定で読み、比較を進めるのは明示保存時だけ。撤回は経路を確認後に記録し、繰返し不在でも座標を保持する。次の受理が `newlySelected` かつ `lastWithdrawn` 有りなら同一原本の再受理。履歴欠落・旧記録に撤回を補わない。保存前に出力を完了させ、パイプ切断時に保存点を進めない。
2. 手元の入力予約は所有者、全キーと対応リンクを読み取る。修復・昇格・再送なし。通常送金・POSITIONの `inputReservationVerified` は照合できなければnull。支出可能とは扱わない。Falconは操作枠、手数料、署名控え、元の世代、受領座標、移行先を区別。Studioは接続ごとの比較履歴を最大64件保持し、旧応答の欠損は不明。比較用ファイルがない場合の再起動後の撤回判定には元の保存点が必要。
3. [P2](../../misaka/apps/cli/src/market_payout/dispatch/inventory.rs) は元のホームで `palw market-payout inspect-inputs --journal DIR --policy ID --request ID` を使う。既存SDK台帳をロックし、封印・要求・元資金・通番・署名段階・送信記録を照合する。通信・鍵・支払確定・外部履行の更新なし。旧未登録分は元のホームで `protect-inputs` により事前登録する。ホームの `.misaka-payout-holds-v1` または元のディレクトリの保護記録があれば既存予約を必須とする。
4. [複数ホーム](../../wallet/input-reservations/src/shared.rs)は `payment-book join` の既存引数に `--payout-journal ABSOLUTE_DIRECTORY` を必要数付け、同じ一覧で再開する。登録済み分は自動照合。別端末の未登録記録、未共有のブラウザ、証跡の全消失、共有領域の巻戻し、旧版併用の排他は保証しない。Studioの明示的なP2 statusは4読取一致、保護済み受領・網・取引・prefix・要求が一致するときだけWallet／WASM用保存点をコピー可能にする。外部履行は認証済み提供者と保護履歴をSDK `review_delivery` に接続するまで不明。
5. 回帰は `exact_inspection_never_repairs_or_promotes_a_payment`、`either_legacy_witness_prevents_reissuing_a_lost_hold`、`registered_missing_payout_cannot_be_omitted_from_enrollment`、`payout_enrollment_requires_the_original_key_set_and_pinned_journal_list`、`payout_inventory_holds_the_sender_lock_and_never_rewrites_a_bad_seal`、`read_only_receipt_compares_without_creating_or_advancing_a_checkpoint`、`retained_evm_withdrawal_survives_read_only_checks_and_a_broken_pipe`、`receipt_does_not_advance_past_conflicting_inputs_or_an_unused_dispatch`。Studioは `docs/ledger-observations.md`、`wallet-observation.test.ts`、`position-observation.test.ts`、`ledger-browser.tsx` とネイティブ照会回帰を参照。
6. [独立復旧・一般旧資産](t13-client-pqcli.md)について、発効済みの申請・取消・決議、所有者・後継・元世代と期限、限定原資、権利IDと受領額、受理と撤回位置を本体が提供する必要がある。既存の凍結・通常交代・旧POSITION引換を独立復旧や全資産移行の完了に数えない。

## 外部採掘と役務　RFC-0004〜0011・0015・0016・0018・0019　C01〜C07、D07・D09〜D11

- [登録再開](../../misaka/apps/cli/src/paid_submission/registration_resume.rs)と[既存登録の再審査](../../misaka/apps/cli/src/paid_submission/first_exec.rs)は通常の有償採掘から、準備時と送信前のモデル採択・契約、期限、原資と合算予算、選択親、接続と公開世代を照合。共有ドラフトは割当、席、宛先、先端・親・root、署名済み全取引と結合した許可をネットワーク送信前に消費する。旧許可なし、応答喪失時は同一登録の選択受理を追跡する。消費直後の停止では未着のまま原期限を迎え得る。個別登録の既存再照合と同一原本送信、元の役務と支払の追跡条件は維持。
- 回帰は `retained_exec_requires_the_same_approved_model_on_both_cuts`、`retained_exec_preserves_quote_and_exclusive_registration_deadlines`、`prior_reservations_cannot_upgrade_or_change_the_producer`、`draft_is_observation_only_without_a_grant_or_after_an_ambiguous_send`、`draft_binds_the_original_route_assignment_and_selected_carriage`。選択側のEXEC生成、同期履歴供給は別担当。

## 確認範囲

両統合元から `git diff --check` と変更Rustの構文読取を確認。型検査、ビルド、回帰実行、実DB、署名、支出、配備、公開、pushなし。RFC-0013未発効とRFC-0020の公開条件は維持。Devnet会期なし。[全46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同一版で会期前に台帳を作り、6モデル、6交代・第7世代、BFT全席停止、並列、障害復旧、経済と負荷を含める。初回Final、自然受賞、報酬拘束・成熟、UTXO決済、再投資、後続Job無人受理、全体完成と公開再現はそれぞれ別判定。

## GPT API

合成入力のみ。GPT-6.3 Astra high、各プレビューと送信SHA256一致、完答。各git-dirの `clients56` に利用記録。回答コードの自動実行、独立監査への算入なし。

|担当・工程|SHA256|入力／出力（推論内数）|採否|
|---|---|---|---|
|main review|`c41d6daf6dd4ee7ade9aaeeee3f90b05fbbd37ef22530e6590952019d57c95f2`|151／1624（568）|約定両側の照合と入金時点、部分順序を採用。全順列探索は不採用|
|position tests|`babee3d5f0f5c7897f1b80bf5a09386c03aace8db78d9c27c444ac2f417c50e2`|125／5790（2260）|二時点の認可、期限境界、送信許可を採用。合成実装の流用なし|
|wallet review|`ea77be56acdc0a2f17d08d959cd8d926d51322fc15dc7b655bb96158630100d6`|140／1720（191）|ホームと旧記録の片方でも予約再発行を防止。新しい送信権は付与しない|
|studio review|`dea64eae7207b1278d934044c1e446a8fbcf6a321ebaacc00509cace73d16625`|147／4397（671）|遅延、世代変更、応答消失、退避履歴の回帰を採用|

入力563、出力13,531（推論3,690を含む）、計14,094、推定0.545744米ドル。
