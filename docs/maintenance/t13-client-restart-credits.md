# T13　再起動後の入金比較、Falcon原本、外部Claim　clients63

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20組と46項目](t13-client-completion.md)、[前版の手順](t13-client-trade-payments.md)に対する追補。両リポジトリとも専用ブランチ `codex/t13-complete-clients`。前版までの対応表に以下の差分を適用する。合意・台帳の形式、署名条件、発効は変更しない。

|対象|統合元と直前版|今回の適用順|
|---|---|---|
|LLMarket|79663c7f69 → e3b5c49f7beeaba48801fad3635fba0cab5efa78|入金比較 `4a90e4b09056c517259bf06a5591ba0647ea2e89`、Falcon `5c9d9dcf520b64a6797bccbea074d4c20b4722be`、Claim `69fbd3794f56a16960308545f30c9da31974b707`、Walletと通信 `afcf89412865cd51ddb38809d40a80eed1fd1668`、WASM回帰 `c8e3865af79fd9e7bc6f35d8fd9f3355caf58b8e`|
|MISAKA-Studio|4a7c01ef3b → f4fa88e91e25fada5655672580e29080735c41e7|実装・回帰 `b6250b1f3bbb2cd06b5bdde1de83eebdb1e2516c`、docs/ledger-observations.md `8999bd9283e2b97404ef89a7f6360213fe183838`|

## 市場の混在取引と資産　RFC・ADR 0015、0016、0018、0019

[共通比較](../../rpc/core/src/market_order/credits.rs)は検証済みの注文、差替元、約定代金、取消・失効・上場清算の返金、非消費買いの返金を入力とする。選択先端・公開世代・取込世代を照合。配賦ブロックとpayoutKeyごとに受取人、総額、各注文分、配賦資料とキューの状態を照合する。約定の同一出力は所有者ごとに一度だけ数える。別の配賦との出力重複、同じ配賦の異なる受理はエラー。支払額は十進文字列、出力番号はu32。履歴の指紋や過去の出力から支出可能額を作らない。

|通常入口|保存、復元、失敗時の扱い|
|---|---|
|SDK `moe3_settlement::OrderUpdate`、[RPC](../../rpc/core/src/market_order.rs) `parse` → `read_with_refunds`、WASM `getMoe3OrderUpdate`|信頼する `palw order-read-contract`、注文ID、差替元ID、任意の前回文字列。取消は元注文を指定する。両注文の表示後に `nextPaymentCheckpoint` を同じ照会条件で保管。旧 `nextCheckpoint` も読める。旧値のみなら前回の入金は不明。欠落、曖昧な出力、履歴上限、切断、nullでは入金の保存値を更新しない。単独の `finish` は注文の比較のみ。保存値はRPCへ送らない。|
|[Wallet](../../wallet/core/src/utxo/context/market/receipts.rs)とWASM `rememberMoe3OrderUpdate(contract, order, replaced, checkpoint)` → `observeMoe3OrderUpdate(contract, order, replaced, handle)`|ローカルで確認した比較点を明示保存。端末のファイルまたはIndexedDBに注文専用領域、上限128 KiB。既存のP2・操作原本は16 KiBのまま。返された不変のハンドルと別に保持した契約・注文IDを使う。再開時は保管済みの原文と対象を再検査。欠落時は新規照会へ自動で移らない。直接のwRPCは原文のみ。|
|[CLI](../../misaka/apps/cli/src/palw_position/journal/comparison.rs) `palw position-receipt --operation ID --remember-settlement`|同一ホーム、接続先、網、契約版、操作の比較記録v4。v1〜v3も読む。最大131件の出力座標と指紋。ロック下で先行更新を検出し、出力成功後に同期・置換。部分読取では以前の入金比較点を保つ。通常の再照会とStudioは読取のみ。|
|Studio Order settlement、POSITION|両注文の持分、所有者手数料、出力、過去座標を分ける。注文単独の比較は接続ごとに直近16件。再起動後は公開IDを明示再照会。POSITIONではCLI保存済みの履歴も照合。|

`paymentComparison` の `currentDistinct` は今回確認した出力の種類数。前回記録がなければ `previousKnown=false`、`matched=null`。前回と同じ出力でも受理子や配賦が異なれば旧座標を `previousUnconfirmed` に残す。履歴不足は `complete=false`。外部出金は別途、対象の受領記録が必要。

## Falcon　RFC・ADR 0001、0016、0019

- [所有者検索](../../misaka/apps/cli/src/paid_submission/falcon/outbox/operations.rs)は `wallet falcon operations --owner OWNER [--after ID]`。同一genesis、契約版、所有者のローカル記録をID順に最大256件取得。Studio Walletから同じ検索を行い、個別の `wallet falcon receipt` のフォームに進む。操作・所有者・genesis・元選択ブロック・親・状態root・種類を照合。検索で署名原本や選択受理を返さない。
- [共有予約](../../misaka/apps/cli/src/paid_submission/falcon/outbox/delivery.rs)でAccount・EVMの送出と所持証明から手数料署名への遷移を送出前に消費。保存済み受領の照合でも該当するEVM記録を保護する。readyだけを戻しても消費を取り消せない。別ホームは同一の共有帳簿への加入が必要。全保存先の同時巻戻し、未加入端末、記録自体のない旧送出を自動復元できない。
- [旧POSITION](../../misaka/apps/cli/src/paid_submission/falcon/migration.rs)の直接呼出しと型付き入力を同じ審査に通す。原本のモデル、保有者、宛先、観測全量を再開時に照合。署名は実行時残量を要求するため、観測数量と実際の受領は分離。実行の成否、拒否、付与量は選択された取引番号と移行受領で判断。履歴上の受領は再加算しない。
- `wallet falcon review-emergency` で既存LMCAUTH1 tag 2を検査。凍結決議、発効DAA、次世代、鍵commitment、dual条件の5項目をStudioでも照合。全欠落は旧版、一部欠落は拒否。独立所有者の復旧が成立したとは扱わない。専用搬送、選択された復旧権限・後継世代と発効境界、一般旧資産の移行には本体の採択済み契約と認証済みの観測が必要。既存の `recoveryActivation` は不明、搬送許可はfalseを維持。

## 外部採掘・役務と通信　RFC・ADR 0004〜0011、0015、0018、0019

[follow-paid-claim](../../misaka/apps/cli/src/paid_submission/selected_replay/dispatch.rs) はG14・Final・受賞について原本と隣接する `.claim-dispatch-<digest>/` を一緒に保全する。原本、接続先、網、元期限と先端別の親を照合し、初回1回と通信不明時の最大3回を送出前に記録。待機は2、5、15秒。途中停止も1回として扱い、同一先端の応答済み・重複・非通信エラーの再送を抑止。送出履歴のない旧原本は署名時と初回観測時の先端で監視に限定。別ディレクトリに原本のみを複製した場合や、全記録を同時に巻き戻した場合の過去の送出は再構成できない。

Walletと直接のwRPCで注文、容量のClaim、役務のClaim・受取人ごとの最新照会を共有。同じURLへの再接続、同じClaimのround更新、後続Job指定の変更で旧成功・旧エラーの公表を抑止。Walletは役務の支払と残額のロックを読み、同じ公開状態とローカル予約を再照合。履行、報酬の可用性、再投資、後続Jobの成立を個別表示する。原期限、選出、合意成立は変更しない。

## 検証担当への引継ぎ

|対象|同一履歴での受入手順と追加回帰|
|---|---|
|C01〜C03・C07|各モデルで同一JobとClaimを追い、送出予約直後、応答消失、同先端再選択、別EXEC・並列slot、期限終了を比較する。Ticket、自然受賞、拘束・成熟、未払いと保管義務を別途確認。`reserved_attempt_survives_crash_and_reselection_without_resetting_backoff`、`legacy_packet_never_implies_unattempted_at_original_or_adopted_tip`、`missing_or_replaced_tip_record_cannot_restore_the_first_dispatch`|
|C04〜C06・D01〜D04|上場清算と連続板の売りを新旧注文で共有し、手数料と支払を一度だけ計上。非消費買いとの衝突、同額別出力、欠落、再受理、再編、再起動を比較。負荷・IBD後も資産と再投資先を確認。`pooled_credit_survives_restart_without_saving_an_amount_or_counting_it_twice`、`funded_refund_cannot_collide_with_a_replaced_order_or_erase_a_missing_credit`、`incomplete_queue_read_preserves_the_saved_credit_until_a_full_recheck`、Studioのorder-settlement・position-observation|
|D03・D07|別ホームの予約、旧P2、復元したready、凍結境界、旧POSITIONの宛先違い・数量差・拒否・撤回を比較。`offline_account_discovery_pins_owner_profile_and_cursor_and_never_returns_signed_bytes`、`restored_ready_directory_never_reopens_a_shared_account_delivery`、`raw_and_typed_legacy_claims_share_review_and_cannot_resume_after_an_inventory_change`、`recovery_projection_requires_the_whole_frozen_successor_or_a_legacy_reply`、wallet-observation|
|D09〜D11|旧版TIP・TIP/CLAIMとround指定を同じ接続で重ねて照会。画像失効、管理契約変更、切断、同期保留、同先端の公開変更を再現。外部RPCとWallet、Studioの残高と待機理由を比較。`latest_capacity_read_is_scoped_to_the_claim_without_the_round`、`superseded_failures_do_not_change_the_current_market_retry_class`、`order_history_shares_the_direct_read_clock_but_never_another_replacement_handle`、`full_order_history_fits_without_relaxing_the_payout_checkpoint_limit`、wasm/tests/t12-wallet-rollback.cjs、ledger-browser.tsx|

静的に呼出元、保存・復元、差分空白、変更Rustの構文を確認。ビルド、型検査、回帰実行、実DB操作、署名、支出、push、配備、公開発効は未実施。隔離会期は開始していない。[全46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11は全て未実測。検証担当は会期前に46行を準備し、全6有償モデル、6交代と第7世代、BFT全席停止、並列Job、障害・経済・市場・同時負荷を含める。初回Final、自然受賞、報酬拘束と成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現はそれぞれ独立に判定する。TB1・EXEC生成、GC2・Pruned IBDと同期RPCは各担当、提供者の履行は対応する外部受領に依存する。旧会期の実績を合算しない。

## GPT API利用

公開可能な合成例を各担当で確認し、GPT-6.3 Astra highで4件完答。プレビューと送信時のSHA256を照合。各git-dirのclients63に記録。推論は出力の内数。合計入力554、出力20,669（推論7,815）、計21,223トークン、推定0.831192米ドル。回答は自動実行せず、独立監査に含めない。

|担当と工程|SHA256|入力／出力（推論）|採択点|
|---|---|---|---|
|主担当 tests|6a6e401ba4fb1c8ed86098a57b754bfc90cf4f74ad46209964439d7e84a1cf0f|130／5,601（2,368）|共有出力の重複、別割当との衝突、欠落とゼロ。同じキーの複数出力は不採用|
|採掘 tests|7a1b1ff5d5846e5c3894c5c4f21d46e7b2a73f067c0ef703f664579b1ebf729e|144／10,282（4,856）|中断・仮想時刻・競合の回帰。代替の送出実装は不採用|
|Wallet review|1751244a093ed766c8e44df26ab86451202edeb63da5759f873272717c2b7210|153／3,337（438）|独立した消費記録、所有者別検索、別ホームと巻戻し|
|Studio review|8b9019058c8dfadc29260a3bf7aa1c05dd33c8975d3546d363ef36527872939f|127／1,449（153）|共有持分、同一出力再受理、明示的な再照会|
