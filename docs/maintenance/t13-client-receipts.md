# T13 支払と移転の再照合　clients50　2026-12-27

[通常操作と受入条件](t13-client-operations.md) の追補。LLMarket 56909e71efc5052f6462d2f4ecb2be73b00ad9a4、MISAKA-Studio a79f6e5e6c09ea08572041616bb26358af71d4ad と各作業ツリーの未追跡を含む差分。着手時に clients43 の対象135ファイルを照合。ステージは両方0件。HEAD 比の追跡差分／未追跡数は560／404、14／29。保存点 7713ee7759 と f11b07895d からの追跡差分は519、29ファイル。ブランチ、他担当の本体・復元処理、同期 RPC、発効設定を変更していない。

根拠は RFC・ADR-0019 の通常操作・原因保持・再開、RFC-0015 の外部支払と保護点、RFC-0016 の個別市場、RFC-0001 の権限境界。未発効なら既存の発効条件で停止する。以下の「確認」は検証担当の期待値であり、全行とも未実測。独立監査、ビルド、型検査、試験実行、署名、支出、公開発効、配備は行っていない。

## 入口、永続化、再開

|操作と契約|要求から結果まで|中断・再編後の再読込|
|---|---|---|
|D07・D10–11　認可と通常支払いの照会|[Studio](../../../MISAKA-Studio/docs/ledger-observations.md) の WalletObservationPanel → wallet-observation → wallet falcon status --owner または wallet payment-receipt。owner、選択親、root、世代、発効境界、支払ID、署名込みhash、network、genesis、originalParent、destinationDigest を照合。[CLI原本](../../misaka/apps/cli/src/wallet/send_quote/journal.rs) から読めない旧宛先は不明。凍結・復旧・旧権利移行の欠落を成功にしない|Studio は保存済みの ledger_read 等の接続と、操作IDまたは設定済み支払記録を使用。ブラウザから任意パス・署名引数を受け取らない。再接続後は再照会し、比較不能なら旧点を維持。履歴比較の永続化は CLI の --remember。Studio に署名、管理・復旧権限なし|
|C06・D03・D07　Wallet の署名意図からの復旧|Rust UtxoContext::recover_signed_payment、WASM recoverSignedPayment(id, safeJson, backupSha256)。[検査](../../wallet/core/src/utxo/payments/recovery.rs) は独立保管した原本・digest、既存意図と全入力、genesis、出力、正確なfee、PQ_ONLYの通常支払署名を照合|CASで Recovered を保存。dispatchUnknown のまま入力を保護。再投入で試行・署名・revisionを増やさない。paymentStatus で同一原本の受理・撤回を再読。原本未保管、部分署名、旧意図の入力不足、役務payloadは保留。[詳細](t13-client-wallet.md)|
|C06・D02–03　POSITION 移転、委任、承認|[CLI](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs) の palw position-receipt と [SDK](../../misaka/palw/sdk/src/moe3_position/movement.rs) が op 243 の前後状態、同じ署名原本と受理ID集合、単一操作、nonce、debit・credit・allowanceを照合。[Studio](../../../MISAKA-Studio/ui/src/lib/position-observation.ts) は effectObservation の根拠と整数差額を確認|同じ操作IDを読み、適用済み、受理のみ、証拠不足を分ける。選択子の欠落、他の同一市場操作、撤回時は不明。Wallet・WASM・外部 GetMoe3Position の口座残だけからは判定しない。[上限と回帰](t13-client-position.md)|
|C06・D03・D11　P2 の資金確保と送付|[palw market-payout run](../../misaka/apps/cli/src/market_payout.rs) は発効した policy と --yes、元の3入力・受理位置、nonce、金額、owner と escrow 権限を必要とする。[dispatch](../../misaka/apps/cli/src/market_payout/dispatch.rs) は先頭 --rpc と3観測先の順序、peer ID、入力を固定。入力3本とnonce、lock出力0を同じホームの grant_inventory で段階別に保護。秘密鍵を送らない|私有 journal の SDK records に署名意図、原本、各段階一回の sent_ms を保存。RPC前に client-v1-要求ID-段階.json に txid、署名込みhash、4先端、保護点、試行1・残0を保存。該当応答のみ別の ack へ。transport は署名前、署名結果不明、署名済み未送信、試行結果不明、RPC応答済みを識別。元経路変更、旧署名の経路欠落、予約不一致なら新規署名を停止。送信試行を復活させない|
|D03・D10　P2 保護済み支払の照合|CLI の明示 --rpc と palw market-payout status --policy P --request ID --journal DIR --observers B C D。4つの異なる数値ループバックとpeerを必要とする。Studio は設定済みの同じ journal と4読取先に対する明示確認時だけ呼ぶ。各読取先の取込世代・tip・DAA・接続を前後で照合。4応答が一致し [SDK](../../misaka/palw/sdk/src/external_fulfillment/payout.rs) が署名済み lock・支払原本と受理位置・保護点を検査したときだけ protectedPaymentReceipt を返す|[受領保管](../../misaka/palw/sdk/src/external_fulfillment/payout/receipt.rs) は run の決済時または status --remember で payment-v1-要求ID を records より先に保存。次回、旧保護点からの連続性も照会。rememberedPaymentReceipt は過去の記録。Studio は --remember を渡さない。矛盾時は照会でも安全停止を保存し得る。recipientLive は出力0の現在の生存だけを表す|
|D03・D11　Wallet・外部 SDK の同一支払再照会|信頼するローカルの4読取照合から出た protectedPaymentCheckpoint 文字列と、別に固定した網・要求IDを使う。[ProtectedPayment::parse / read_protected_payment](../../rpc/core/src/market_payout/client.rs)、SDK market_payout、wRPC read_market_payout、WASM RpcClient.getMarketPayoutReceipt(id, checkpoint)、Wallet UtxoContext.observeMarketPayoutReceipt(id, checkpoint)。既存 getPalwFenceSchedule の market-payout-v2 で previous に元保護点を要求|呼出側が元の checkpoint を保全。profile、同じ支払行、選択ヘッダ、元の署名点、支払受理、元と現在の保護点、取込世代を再照会。単一先での再照合は4先合意の再取得や支出許可を与えない。生の RpcApi 呼出側は接続寿命と新旧要求を別途管理する。旧ノードで世代不明・履歴欠落なら保留。接続復帰時は元のIDで照合。安全停止では自動再開しない|
|D03　外部業者の履行照会|採用サービス側の market_external_v1 用 [reconcile_delivery](../../misaka/palw/sdk/src/external_fulfillment/native.rs) は既存 [source 予約](../../misaka/palw/sdk/src/external_fulfillment.rs) と GuardedLedger、認証済み Delivery::lookup が必要。元要求、資産、金額、送付先、保護点、同じ公開世代と受領IDを照合。履行指示を呼び出さない|予約なしは Held、確定的不在は AwaitingReceipt、応答不明はエラー。対応した認証済み receipt.request と非ゼロ external_reference の組だけ Fulfilled とし保管する。保存済み受領の消失・差替えは SafetyStop。P2 と v1 のIDや保存領域を混用しない。実事業者とその認証接続は未提供。外部POSITION償還は未発効|

## 検証担当の再現条件

[全46項目](../devnet/verification-46.md) の同じ会期で、元の設定と私有記録を保全し、証跡を各IDの下に分ける。出力の実測値、元の先端・root、比較後の先端・root、各ローカル世代、試行回数、受理・撤回位置を記録する。異なる読取先の世代番号は大小比較しない。

1. 同じ登録者と送金を使い、発効直前・境界・直後と同じURLへの再接続を比較。復旧用の保管原本は入力順、額、fee、署名を一つずつ変更。遅延した古い照会で新しい受理を更新しない。回帰は wallet_reader_rejects_signer_flags_and_target_substitution、wallet-observation.test.ts、local_backup_binds_every_input_fee_and_signature_without_granting_dispatch、wasm/tests/t12-wallet-rollback.cjs。
2. 同一の移転を親、受理直後、選択子追加、再編後に照合。単独適用と未適用、複数操作を分ける。回帰は transfer_needs_the_exact_nonce_debit_credit_and_window、movement_requires_complete_ids_and_one_original、position-observation.test.ts。承認と委任も[個別手順](t13-client-position.md)どおり比較。
3. P2 の予約、署名意図、署名原本、sent_ms、試行記録、応答消失、受領保存、records 更新でそれぞれ中断。元 journal を再読。別操作との入力競合、読取先の順序変更、保護点の変更、同じ先端での世代交代を与える。各段階で追加送信ゼロを確認する。未送信原本の正当な初回引渡しだけを別計数。回帰は payout_ack_requires_exact_original_and_sender_even_across_aliases、same_tip_payout_requires_the_original_session_and_import_generation、spent_recipient_requires_protected_acceptance_and_exact_durable_dispatches。
4. 同じ要求IDと 9007199254740993 sompi で完全一致、4件目欠落、受取先の後続支出、別の支払受理ブロックを比較。CLI・Studio と元 checkpoint による Wallet・WASM・外部再読で金額末尾まで一致すること。受取先が支出済みでも同じ保護受領を確認し、現在の生存は false。未観測時は不明。外部業者の履行は常に別判定。回帰は payout_checkpoint_rejects_wrong_request_network_and_fee_aliases、protected_payment_recheck_keeps_spent_output_unknown_and_fault_separate、payout_status_requires_explicit_reconciliation_and_four_local_readers、tx07_receipt_reconciliation_never_delivers_or_rebinds_a_lost_response。
5. プロファイルの金額上限がこの例より低い場合は大整数を合成回帰に限り、会期の実測には承認範囲内の額を使用。旧 P2 の予約移行、異なるホームや Wallet Core との排他、原本の独立保管先との自動連携、複数市場操作の個別適用行、外部業者の実サービス、認可復旧と旧資産移行の決議・受領記録は未接続。復旧時に journal を初期化しない。欠落した私有ファイルは元の保全先との照合が前提である。

## Agent Graph 利用記録

全件 GPT-6.3 Astra high、合成例、プレビューと送信時の SHA-256 を照合、完答。出力内の括弧は推論分。各担当の記録と以下の集計は同じ依頼を指す。回答コードの自動実行や独立監査への計上なし。

|担当と工程|SHA-256|入力|出力（推論）|採用、対象外|
|---|---|---:|---:|---|
|main review|ccc924e0c02da47366173e0219f6cc52a132965cea6c245a2a4a8fb9a671b18e|161|10178（2197）|全入力の所有、引渡し前の記録、受領と現存の分離。自動移行は見送り|
|position tests|4b0fbb47ce6b3927a327d361052aa086d688949855072dc5b7b8905801e66ef1|126|7874（3311）|隣接する状態、nonce、同時操作の回帰。個別適用行は未提供|
|studio tests|0608aefe90c2fb04ceade3df2a51aa1a65ba34cbf9ccba1e45e67430ff3389c7|117|3849（940）|欠落とゼロの区別、遅延、発効前後の回帰|
|wallet review|41cee0181f665bd2acd5ff068a2aee6c99f071f7adaf3e2bd8ec46cb82a50d80|188|848（191）|独立したdigestと入力の証拠、冪等なCAS、再送禁止|

clients50 の4件は入力592、出力22,749（推論6,639を含む）、総計23,341、推定0.914696米ドル。証跡は ../evidence/clients50/ の担当別ディレクトリに保存。clients43 の利用量とは別集計。
