# T13　返金先出力、支払引き渡しと登録原本の再読込　clients60

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20組と46項目の対応表](t13-client-completion.md)、[clients59](t13-client-indexed-orders.md)の追補。両方とも専用ブランチ `codex/t13-complete-clients`。今回の回帰コードと下記手順は未実行。

|対象|統合元 → 直前版|今回のコミット順|
|---|---|---|
|LLMarket|`79663c7f69` → `22ab61304960792fc07b62789b2c574b69a3e173`|採掘 `17b3d4c28f444995b1112018aa0b5573076347fa`、P2と外部履行 `18380ef52b5fe23e96072d0620365e5747dae88d`、返金 `a16836a3d09047ebc46c726406086fed59dd5f78`|
|MISAKA-Studio|`4a7c01ef3b` → `de45d197f692897ca41c95a64cfcd15388b61243`|登録とWallet `51e86c144a14385298951119909aa602ce2777d3`、返金 `fbb607c66d5b30ba571a48cbcd0c220bd390684c`、外部履行 `198feb19c40cf06ce3b6c8d982163c3806a18131`、手順 `3ba0fb05785788c291b344e4a4c3d8edb4d2235e`|

## 買い注文の返金　RFC・ADR 0015、0016、0019　C01〜C07、D01〜D04、D09〜D11

[受理時の債務](../../rpc/core/src/market_action/refund.rs)が確定した指値買い・差替の非消費原本が対象。署名者・金額の単独一致、キューからの消失、現在残高では支払いを認定しない。合意の変更なし。[既存の出力順](../../consensus/src/processes/coinbase.rs)と[次の選択子による受理](../../consensus/core/src/palw_autonomous_income/credit.rs)を利用する。

|入口|照合・復元|観測点|
|---|---|---|
|[CLI position-receipt --operation](../../misaka/apps/cli/src/palw_position/journal/observation.rs)|元の署名、位置、選択親、受理、前後root、通番、注文行、受取人と全額。既存の `refundActionCheckpoint` で再読込|受理時の `orderObservation.fundedRefund` と後続の `refundProgress` を分離|
|[読取RPC](../../rpc/service/src/resident_observation/refund_payment.rs)|`getPalwFenceSchedule` の追加view `moe3-refund-payment-v1`。公開するキーはtip・開始ブロック・注文取引IDの固定長Borshを小文字hex化。既存GC2公開点・選択tip・取込世代・仮想世代・履歴読取上限を適用。1ページ最大16状態|[各状態の親、root、繰越スコアまたは支払順](../../rpc/core/src/market_action/refund/payment.rs)。最初の支払可能な親で打ち切り、別の支払に飛ばさない|
|[SDK read_action](../../rpc/core/src/market_action/client/refund_progress.rs)、wRPC getMoe3ActionReceipt|元の保存点を再検査し、受理からの選択枝を毎回たどる。繰越から通常キューへの移動のみ許可。金額、支払先、親、先頭の子、世代、後続経路を照合。最大64ページで超過時は不明。末尾はbody検査後に再読込|支払元ブロック、coinbase ID・絶対出力位置、受理した子、UTXO DAA。受理の撤回時に以前の入金を返さない|
|[Wallet・WASM](../../wallet/core/src/utxo/context/market/receipts.rs)|rememberMoe3ActionReceiptに信頼済みの原本を保存。再起動後、取引IDとローカル参照でobserveMoe3ActionReceipt。入金のtip・世代・原債務を再照合。単独の読取応答を原本として取り込まない|履歴限定。現在の未使用額、成熟、再投資可否は別照会|
|Studio POSITION|操作IDで再読込。元の債務、照合世代、選択子、整数金額、受理DAAを照合。同一LedgerSessionでは前の受領位置の変更・未確認を警告。再起動後にCLI原本で再読込|決済済みの履歴と現在の支出可能残高を合算しない。古い応答を反映しない|

検証担当は5ロット、刻み20、10,000 sompiの原本で以下を照合する。

1. 繰越中は `deferred`、先頭8件の外側または次ブロック待ちは `coinbaseQueue`。複数ページをまたぎ、親抜け・同じ先端での世代変更・再度の繰越・別額を挿入した場合に入金を確定しない。
2. 支払列の前後に別出力を置き、同じ受取人と金額を含める。親の先頭最大8件の全連続列を突き合わせ、唯一の開始位置に元のpayout keyの順位を加算。重複する一致区間も `ambiguousOutput`。支払ブロックが先端なら `awaitingAcceptance`。次の選択子が親coinbaseを先頭で受理し、body、出力スクリプト・金額、受理IDと累積rootが一致して初めて `credited`。
3. 元の注文受理を残し、支払ブロックと受理した子を再編する。再接続後に旧出力を消し、新しい出力を照合する。元の注文自体の撤回も別途確認。旧peer、履歴欠落、保持窓外、確定待ちは入金不明。取得できた原因は `refundProgressReason`。以前の返金照会を残し、追加viewの非対応をゼロ額に変換しない。
4. 対象回帰は `only_one_whole_drain_can_assign_equal_refund_outputs`、`refund_pages_reject_a_gap_a_replaced_child_or_a_second_queue_entry`、`refund_output_needs_the_first_accepted_coinbase_on_the_current_branch`、`exact_payment_page_preserves_the_obligation_on_old_peers_but_not_conflicts`、`ordered_action_uses_the_same_public_query_and_checkpoint_gate`、`refund_credit_cannot_move_between_publications_or_survive_a_withdrawal`、`wasm/tests/t12-wallet-rollback.cjs`、Studioの `position-observation.test.ts`。

## 支払とFalcon　RFC・ADR 0001、0015、0016、0019　D01〜D04・D09〜D11

- [market-payout](../../misaka/apps/cli/src/market_payout.rs)の4読者が同じ保護点を確認した後、[advance_with_escrow](../../misaka/palw/sdk/src/external_fulfillment/payout.rs)はロック署名を保持し、SDKの送出記録前に出力0を予約する。[予約の印](../../misaka/apps/cli/src/market_payout/dispatch/inventory.rs)とroute、取引ID、署名hash、元入力を照合。印を書いた直後と予約の保存後に中断し、同じ原本の初回送出だけを再開する。送出済み・結果不明・記録不一致では再発行しない。旧SDKのadvanceに新規権限は加えない。CLIのstatusとinspect-inputs、Studioで `transport.escrowPreparationPending`、署名段階、予約照合を比較。
- [外部履行](../../misaka/palw/sdk/src/external_fulfillment.rs)の `handoff-v1-<source>` に原保護点、sourceとintentの受理block・txを保存。[fulfill](../../misaka/palw/sdk/src/external_fulfillment/native.rs)は公開点を固定した上でReadyを一度だけAttemptedに変更。応答消失後と旧記録では提供者に同じ要求を照会する。保存済み受領と照会結果が異なる場合は停止。受領2段書込みの間に中断し、同じ受領のみ補完する。保存後の世代変更を検査。`delivery-receipt` とStudioの照会は原受理組、引き渡し段階、保存済み参照、停止理由まで。現在の履行は認証済み照会に依存。
- StudioでWallet支払、Falcon口座・操作ごとに照合済み公開IDを接続設定別に1件ずつ任意保存。再起動後の明示再照会、削除、接続先変更、同一URLの再接続、遅れた応答を確認。署名、残高、P2同意、送信先設定を保存しない。EVMのスキップ単独では選択実行を確定しない。
- 回帰は `payout_escrow_failure_retains_signed_lock_for_first_handoff_only`、`payout_escrow_preparation_recovers_only_before_handoff_with_the_same_signed_lock`、`tx07_active_reopen_cannot_repeat_an_unknown_or_legacy_handoff`、`tx07_same_protected_prefix_rejects_substituted_intent_before_provider_lookup`、`tx07_interrupted_receipt_persistence_requires_the_original_provider_reference`、`tx07_active_fulfillment_rechecks_generation_after_receipt_flush`、Studioのwallet-observation、ledger-browser、runtime wallet。

## 外部採掘と役務　RFC・ADR 0004〜0011、0015、0016、0018、0019　C01〜C07・D07・D09〜D11

- [mine-paid-series](../../misaka/apps/cli/src/paid_submission/miner_series.rs)で、登録署名後、Ticket結果の保存後、公開リンク作成前に中断する。登録とOriginalのリンクを両方失った試験fixtureで、[元の割当と認可から導出した記録](../../misaka/apps/cli/src/paid_submission/registration_resume.rs)を照合。照会側はリンクを作成せず、[常駐workerの排他中](../../misaka/apps/cli/src/paid_submission/miner_series/recovery.rs)に最初のJob処理前に復元する。別inodeのコピー、不正ファイル、権限の違う後続割当、対となる予約欠落では代替しない。
- [--inspect-rewards](../../misaka/apps/cli/src/paid_submission/series_award_receipts.rs)とStudioのseriesJobsでassignment、registrationTxHash、registrationSourceを確認。保持journalは `retainedJournal`、リンク復元後は `outbox`、旧応答は不明。Originalの保存元を独立に確認。個別EXECの後続割当で落選結果、両予約、選択受理を照合。見積りで保持済み登録を新規署名可能枠に戻さない。
- 回帰は `registration_inspection_never_publishes_or_accepts_an_unrelated_copy`、`recovery_probes_only_the_exact_or_bound_job_even_without_public_links`、`missing_public_registration_never_replaces_both_certified_miss_guards`、Studioの `registration_source_requires_an_authorized_assignment_even_without_a_slot_original` とworkerReconnect。Studio手順は同リポジトリのdocs/ledger-observations.md。

## 残件・検証範囲

今回の返金追跡は原債務が確定した非消費買いに限定する。途中の注文行が残らない約定、取消後や部分約定後の別の返金契約、履歴上限を超える待機は引き続き個別の根拠が必要。独立復旧・一般旧資産は本体の発効、申請・異議・決議・後継者・原資・旧権利別の受領履歴に依存する。登録の認可や後続割当の原本欠落、共有未加入ホーム、全記録同時巻戻し、送出済み旧P2の予約欠落に復元権を作らない。提供者の認証済み照会、端末横断の同一要求排他、Pruned状態の保持と復元は本体・復元・運用担当と照合する。RFC-0013は提案段階。公開条件を変更しない。

両リポジトリの祖先・差分空白・変更Rustの構文を静的に照合。型検査、ビルド、試験実行、独立監査、実DB、署名、送金、公開、配備、pushなし。隔離会期なし。[46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同一固定版の会期台帳を開始前に作成し、全6有償モデル、6交代と第7世代、BFT全席停止、並列Job、障害復旧、経済、市場、同時負荷を含める。初回Final、自然受賞、報酬拘束・成熟、UTXO決済、再投資、後続Jobの無人受理、全体完成、公開再現を別判定とする。別会期の結果は合算しない。

## GPT API利用記録

GPT-6.3 Astra high、公開可能な合成例。各担当がプレビューと送信時SHA256を照合し4件完答。各git-dirのclients60に担当別記録。回答の自動実行・独立監査への算入なし。

|担当と工程|SHA256|入力／出力（うち推論）|採否|
|---|---|---|---|
|main review|`cb5a1b5777c54e28c87408882183c67aaf2e647249b0188ae5350be02bf3d3db`|154／6514（1523）|全連続列と支払順位、重複区間、選択子の照合を採用。既存の通常読取を使用|
|position tests|`6c26932567faa972aad98aa20159b2779e1fa7b6b4d3ffe3880532b99e9ad2d9`|132／7163（3356）|別inode、公開リンク欠落と予約保護を採用。模擬workerは除外|
|wallet review|`e1e35c536a53c1280f34d07bb2cc3fd0c3dc50590fdf68eb445a3f9e06d4c2aa`|129／3390（309）|送出抑止、受理組の照合と現在の履行判定を分離|
|studio review|`59b61626cba03f0f67a1b8815d72e4e5ceaf3a62a0d56434f068f40eccc684e2`|137／7971（798）|配送と入力消費の区別、再接続時の再照会を採用。独自型は除外|

合計入力552、出力25,038（推論5,986を含む）、計25,590トークン、推定1.005936米ドル。
