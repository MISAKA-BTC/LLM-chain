# T13　選択時点の板、支払原本、Original、役務収入　clients64

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[20組と46項目の対応表](t13-client-completion.md)、[前版](t13-client-restart-credits.md)の追補。両方とも専用ブランチ `codex/t13-complete-clients`。前版の入金履歴、Falcon、P2、モデル認可、同期の照合条件を継承する。権限、発効条件、合意状態、DB形式は変更しない。

|対象|統合元 → 前版|今回の適用順|
|---|---|---|
|LLMarket|79663c7f69 → 6755ce27d9332096a384e00ce04ee06f750cfeaf|Original `1cd0dc4e574eb44d4daf5a15dfdc6dd2e9d7bb1f`、通常支払 `2f3a7270df24740ee8f6a4c9813952b539366ea2`、市場 `31278bd464f2a9a64b60d20c6515c5af19750f39`|
|MISAKA-Studio|4a7c01ef3b → 8999bd9283e2b97404ef89a7f6360213fe183838|役務 `d7337a0ce86e1c01977e0123f2b691133183b2fc`、市場・支払 `837ca9997436a301828e197de67b308c0c8cf476`、手順 `175b1984b7e2717b86ff4a76e5a2e5467f746400`|

## 市場　RFC・ADR 0015、0016、0018、0019

[読取側](../../rpc/service/src/resident_observation.rs)で getPalwFenceSchedule に `moe3-owner-book-v1` を追加。キーは `TIP/MODEL/OWNER` の小文字128桁3個、いずれも非ゼロ。既存のPOSITION、上場時計、容量照会のwireは維持。[選択済み状態](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/view.rs)の読取だけを追加し、受付・適用・保存処理は変更しない。

|通常入口|同一観測の照合と復元|
|---|---|
|[共通RPC](../../rpc/core/src/market_position/publication/book.rs) `PositionPublication::owner_book`、native SDK `moe3_position::read_owner_book`、wRPC WASM `getMoe3OwnerBook(genesis, model, owner)`|同期済みの網・genesis・params・schedule・先端・状態root・DAA・取込epoch・公開世代と口座を照合。重複キー、余分な欄、非正規な数値、上限超過、異なるモデル・所有者を拒否。旧ノードが明示的に未対応、または現時点の売り予約を取得できない場合は selectedBook が null。直接SDKを使う呼出側も接続交代と照会順を管理する。|
|Wallet / WASM `observeMoe3Position`、SDK `read_holdings`、CLI `palw position-holdings`|ウォレット単位の選択売り拘束を板と照合し、bond単独には載せない。wRPCの同一モデル・所有者で照会世代を共有。再起動時は元のIDから再取得。公表が切り替わった応答を残高・署名許可に転用しない。個別の受理・約定・支払は前版の原本、position-receipt、注文比較を再読する。|
|Studio POSITION、[操作手順](../../../MISAKA-Studio/docs/ledger-observations.md)|上場は予想価格・数量と時計を表示し注文一覧を出さない。連続板は価格別残量、最良気配、指定所有者の注文ID・当初数量・残量・手数料上限・予約・期限を分離。親と選択時点の期間、経過時間、受付、取消、価格帯を照合。連続板では取得した未期限切れ注文だけを取消候補にする。旧版は親の時計のみを明示。未署名引数の確認に限定し、CLI署名前に再検査する。|

全市場でOPENの上限は現行profileの最大256件。連続注文はRANK・HISTORYを照合し、所有者の全モデル買い拘束と対象モデルの売り拘束を既存索引に照合。売りは残lot×lotAtoms、買いは残lot×tick×100 sompi。価格別の所有者残量は板の同値段の数量以下。選択口座の売り拘束は対象の残注文合計と一致させる。残高差による個別約定の推定、外部出金、発効、SafetyFault時の注文許可は行わない。

## 支払と採掘　RFC・ADR 0001、0003〜0012、0015、0018、0019

- [通常支払](../../wallet/input-reservations/src/delivery.rs)はUnixの予約台帳にgenesis・操作別の準備と一回限りの送出消費を記録。所有者には元の署名済みバイト列を結合。Wallet Core の署名・通常送信・resume_signed_payment、CLIのwallet sendで入力予約と原本を再検査。最終検査後に消費し、切断や送信直前の停止でも同じ権利を再作成しない。消費後の再編と厳密な拒否でもこの操作を未送信に戻さない。
- [wallet payment-receipt](../../misaka/apps/cli/src/wallet/send_quote/journal.rs) の dispatchEvidence と resumeCondition、Studio Wallet、Walletの holdReason を照合。旧版の入力予約のみ、準備証跡の欠落、不明な送出は原本と選択履歴を追跡する。共有先の不通・競合は元の加入先と原本を復元し再読する。ブラウザは従来のIndexedDB改訂確認。未加入端末、非Unix、全保存先の同時巻戻しは共有排他の保証外。
- [外部採掘](../../misaka/apps/cli/src/paid_submission.rs) の submit-paid-hex64 --follow-original、mine-paid-series 登録後のOriginalを既存の[送出記録](../../misaka/apps/cli/src/paid_submission/selected_replay/dispatch.rs)に接続。元ファイルと隣接する .claim-dispatch- 配下を保全する。接続先、選択親、公開世代、候補時計と元EXECを確認。送出前待機は枠を消費せず、最初のcarrier直前から一群を1回とし、同じ先端で初回と通信不明時の最大3回（2、5、15秒）。途中切断で枠は戻らない。旧版の送出履歴なしは元先端と初回読取先端で監視に限定。最初の認証後に同じEXECのcloseまたはcertificateが見えない間は原期限内だけ original_reconciliation_pending。異なる認証や不整合は停止して原本を保全。
- Studio RemoteMinerPanel → PaidProgress → PaidWalletReview。inspect-rewardsの指定受取人別配賦と共有出力を一度ずつ照合。対応するworker、RPC、網、主網発効資料のdigestを確認して、出力単位に既存のpalw service-incomeを手動照会。genesis、先端・DAA、状態root、取込・公開世代、配賦root、成熟、全資金行、消費、指定後続と釣銭が一致する場合だけWallet結果を表示する。旧版や世代差では不明を維持して再取得する。Final、自然受賞、拘束、成熟、UTXO決済、再投資、後続Job受理のいずれも相互に代用しない。

## 検証担当の受入手順

[全46行](../devnet/verification-46.md)はA01〜A13、B01〜B15、C01〜C07、D01〜D11すべて未実測。今回は隔離会期なし。以下は追加回帰の入口と期待結果。実行担当は同じ版と会期の署名原本、ID、選択位置、root、世代、前後の応答、終了コードを保存する。

|対象|同一入力での再現と回帰|
|---|---|
|C01〜C03、C07|全6モデルで登録、候補時計変更、EXEC離脱、carrier途中中断、同じ先端への復帰、重複、期限終端を比較。original_preflight_wait_keeps_all_dispatch_slots_across_turns、original_partial_group_keeps_one_debit_after_clock_change_and_restart、original_response_loss_and_duplicate_never_authorize_a_fifth_group、signed_original_waits_only_for_its_own_missing_exec_before_deadline|
|C04〜C06、D01〜D04|上場取消停止、受付締切、第40回終了、同一価格の部分約定、再編、同じ先端の世代差を比較。native_last_round_partial_fifo_restart_and_boundary_reorg、owner_book_has_a_separate_bounded_subject_and_decimal_quotes、owner_depth_matches_remaining_sells_and_never_attributes_another_maker、auction_is_indicative_and_cannot_carry_continuous_depth_or_private_orders、position-observation.test.ts、modelDisplayRefresh、holdings_publication_counters_are_optional_canonical_decimal_strings|
|D03、D07|準備直後、消費直後、応答消失、加入別ホームから旧保存点を復元。payment_delivery_follows_enrollment_and_stale_prepare_never_renews_it、restored_signed_revision_never_presents_consumed_or_missing_dispatch_as_reviewable、ready_snapshot_requires_independent_preparation_and_an_intact_input_grant、wallet-observation.test.ts。旧P2、Falcon、旧POSITIONも前版条件で再照合する。|
|D09〜D11、C04〜C07|共有報酬の一部だけを次Jobに結び、旧版、同URL再接続、遅延応答、異なる世代で未確認に戻るか比較。one_payment_links_two_awards_but_only_the_nominated_successor、workerReconnect、paid-handoff.test.ts、service-income.test.ts、ledger-session.test.ts、wasm/tests/t12-wallet-rollback.cjs。容量照会のTIP、TIP/CLAIM、round指定も前版どおり確認する。|

静的確認は統合元からの差分、Rustの構文読取、通常呼出元、再読込と回帰入力の照合。ビルド、型検査、回帰実行、実DB操作、署名、支出、公開再現、pushは実施していない。本体側の独立復旧・一般旧資産移行の認証済み受領、提供者の外部履行原本、Pruned側の履歴保持と同期公開は依存先の実装・資料を要する。これらが不足する場合は操作ID、元契約・原期限と選択履歴を保ち、認証済みの同一原本を再読できるまで不明を維持する。全体完成と公開発効は未判定。

## Agent Graph

公開可能な合成例を各担当で確認。GPT-6.3 Astra highの4件はプレビューと送信SHA256を照合し完答。各git-dirのclients64に採否を記録。合計入力505、出力22,858（推論5,801を含む）、計23,363トークン、推定0.918360米ドル。回答は自動実行せず、独立監査に算入しない。

|担当と工程|SHA256|入力／出力（推論）|採否|
|---|---|---|---|
|主担当 tests|fca2253b285e43d950473774b93a1d8c439d497313ccc91cf74673e7dd1b2fcd|120／7,236（2,245）|部分約定、価格順、所有権を推定しない回帰、旧応答を採用。板の実装は既存状態を使用|
|採掘 tests|31b86519ff88bf0132af534ac9f6475323ff7065204b012ae1ced9d503f0db0b|134／8,239（2,517）|送出前待機、途中中断、再起動の回帰を採用|
|Wallet review|63ea4449c6af0fcc32445fca9328e7507ec9a8d392fe902a5186c70383113c4c|133／5,742（816）|最終検査後の一回消費、競合と巻戻しを採用。署名違いの別操作化は不採用|
|Studio review|fdbaff20557c78b3e82d170331b4904961a2fd14f4ce346c05775f9aaa1d0338|118／1,641（223）|配賦とUTXOの分離、明示後続、同じ世代の照合、旧応答を採用|
