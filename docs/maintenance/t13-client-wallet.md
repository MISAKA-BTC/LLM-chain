# T13 Wallet・WASM・モデル表示の担当記録　clients43・clients50

## 2026-12-29　Codex③　clients81

Studioの役務報酬は指定Claimを優先し、Walletの遅延結果を失効。CLIの再投資は仮想DAAと選択点の成熟を分ける。 LLMarket 4f53ea8bb3、Studio a7e3840、手順c24bfdd。[通常経路・回帰と再開](t13-client-claim-payments-and-cancels.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients80

市場保存中の再接続と同一対象の新しい読取を検知。Wallet・WASMの外部履行照合、Studioの親履歴と凍結発効を追加。 LLMarket de5ee24035、Studio 671207b、手順64c1bca。[通常経路・回帰と再開](t13-client-journal-and-migration.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients79

Wallet・WASMの受理位置と撤回位置を同時保存。PAYLOC01を読むWalletと共有予約側を同時に更新する。旧記録の未収録位置は不明。 LLMarket 4b6e4fdb71、Studio f2b3835、手順32cb7c1。[通常経路・回帰と再開](t13-client-locations-and-classes.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients78

Wallet・WASMで送信前の入力照合、原本の保留観測と試行記録を追加。新タグ10を扱うWalletと共有予約読取側を一緒に更新する。 LLMarket 98b55c4827、Studio 4d5dac5、手順b37ee1c。[実装・回帰と再開](t13-client-dispatch-and-payment-path.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients77

通常送金は見積りから初回送信前まで同じ公開世代を確認。Wallet・WASMのアドレス別応答とFalconの署名済み搬送を再照合。独立復旧は②待ち。 LLMarket bae54a6271、Studio 8fee2dc、手順8b0394a。[実装・回帰と再開](t13-client-pool-and-handoff.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients76

信頼済みの stepsActionCheckpoint をWallet・WASMで原取引IDと共に再読。外部RPCは既存v6。旧原本を自動昇格せず、未観測や撤回時に明細を表示しない。支出権限の追加なし。 LLMarket b78576121b、Studio df45e9a、手順c46ba11。[実装・回帰と再開](t13-client-authority-and-receipts.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-28　Codex③　clients75

Wallet・WASMの共通読取りで、容量設定、開設DAA、抽選待ちと部分支払を区別。支出権限の追加なし。 LLMarket 667732ccba、Studio 724d99c。[実装・回帰と再開](t13-client-selected-envelope.md)。型検査と実行は別担当。

## 2026-12-28　Codex③　clients74

Falcon原本と手数料の認可見積もり、交代前資産、P2の署名前出力を確認。内部呼出しや独立復旧を保証しない。 LLMarket 06fb2c9d8c、Studio 6f77a61。[変更・回帰・再開手順と残件](t13-client-intent-escrow.md)。型検査・ビルド・実測は別担当。

## 2026-12-28　Codex③　clients73

LLMarket eee119ed44、Studio dbd4e40、手順722ffc4。Studioで同一のFalcon受付と凍結、旧POSITIONの移行と受領先の現保有を再読。独立復旧、後継の発効、全旧資産の移行完了と外部履行は未立証。[実装・回帰・再開手順と残件](t13-client-delivery-usage.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients72

Falcon原本の照合用ハッシュを明示保存し、現在の凍結と当時の操作を同じ公開世代で比較。Studioで設定済みの役務原本を読取り、取引受理と元のJob・登録成立を分離。 LLMarket f29b2f7487、Studio 3b10ab9、手順2fc16b1。[変更箇所と再現手順、未接続と検証範囲](t13-client-service-recovery.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients71

外部履行V1のコピーをStudioで照合し、台帳単位の停止を優先。CLIの旧EOA鍵・署名処理を撤去。evm-sendの別名はPREAだけを有効にする。 LLMarket 627472dc6a、Studio 623ced0。[操作別の実装、回帰、未接続と検証手順](t13-client-certified-attempts.md)。ビルド・型検査・実測は未実施。

## 2026-12-28　Codex③　clients70

Falcon初回口座で元の契約と旧T12混在を確認。P2のロック出力と原資の二重予約を保存前に照合。Wallet・WASMの外部V1記録2件を同じ読取世代で比較し、現在履行と再送権限は未確定のまま維持する。 LLMarket 3286a9d725、Studio 0e696e6。[実装表、引継ぎと未実行回帰](t13-client-execution-contracts.md)。型検査・実動は未実施。


**2026-12-28 [clients51 の実装と引継ぎ](t13-client-completion.md)**　Unixの通常支払に共通入力予約とv3保存を追加。旧版は選択履歴の照合後に移行。WASMの別origin・独立端末には共有排他なし。observeMoe3ActionReceiptとobservePqAccountAtはローカルで固定した契約と公開履歴の読取専用。 実行検証は別担当。以下の旧記録は各対象版の時点を示す。

2026-12-27。LLMarketのHEADは `56909e71efc5052f6462d2f4ecb2be73b00ad9a4`。保存点 `7713ee77590bc897b4c396756b69edbe231a9558` 後の未追跡 `payments/resume.rs`、送信前の再照合、署名記録と復元処理を引き継いだ。Studioの変更は別担当。作業版は未固定。根拠は [原則](../PRINCIPLES.md)、[RFC-0019 §§5–7](../rfc/0019-clients-rpc-and-diagnostics.md)、[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md)、[RFC-0001 §§10–11](../rfc/0001-principles-and-governance.md)、[D07の管理表](t13-pq.md)。

## 操作から再読込まで

|操作・通常入口|要求、照合、保存と結果|未実行の回帰・観測点|
|---|---|---|
|通常口座の送金・集約、旧対応のsweep、Rust `PendingTransaction::try_sign_checked`、WASM `signMlDsa87Checked` と完全署名の `signChecked`|[PaymentSession](../../wallet/core/src/account/payment.rs) が [sign_online](../../wallet/core/src/tx/generator/pending.rs) で口座・接続世代・送信先・同期、同じ先端でもノード予約とローカル予約を読み直す。署名の前に順序付き未署名取引、入力、手数料、先端を同じ保存領域で排他確保する。署名者はローカル。[SigningIntent](../../wallet/core/src/utxo/payments/signing.rs) の作成に成功した操作のみ署名。全署名を除いた取引が予約原本と一致してから全バイトを保存。未送信が確定するまでは署名し直さない。| `signing_intent_survives_restart_and_only_exact_original_dispatches_once`、`palw_explicit_inputs_recheck_node_reservations_without_a_new_tip`、`account_batch_rejects_same_rpc_rebound_at_identical_tip`。同じ入力を2口座で競合させ、意図保存前に失敗した側の署名・送信がゼロであることを確認。|
|Rust `try_submit`、WASM `submit`、明示的初回送信 `pendingPaymentIds → paymentStatus → resumeSignedPayment`|[支払記録](../../wallet/core/src/utxo/payments.rs) の同一revisionを比較して送信前に `dispatchUnknown` を保存。未送信の通常native取引だけ[再開処理](../../wallet/core/src/utxo/payments/resume.rs)で原本digest、手数料上限、元アンカーの選択所属、追跡UTXO、成熟、mempool、予約を再照合する。応答喪失は自動再送なし。RPC受付 `rpcReceived`、選択受理 `selectedBlock`、撤回 `revokedBlock`、決済未観測 `settled=null` を分離。署名意図だけなら `signingStateUncertain`、署名済みdigestはnull。| `signed_original_survives_restart_but_unknown_attempt_cannot_dispatch`、`one_revision_one_writer_and_missing_primary_never_rewinds`、`previous_store_version_preserves_dispatch_tags_until_checked_migration`。署名前、署名直後、原本保存後、送信意図保存後、応答消失後で再起動する。再走査後に同じID・digest・拘束額を照合する。|
|選択履歴再同期と残高|[照合処理](../../wallet/core/src/utxo/payments/acceptance.rs) は同一起点の `getVirtualChainFromBlock` と V2 Low で追加・除外・受理ID列、親、署名込みhash、元blockを比較し、元blockのヘッダー、本文、取引全体を検査する。取込世代・同期・接続・先端の変化で保留。履歴不備なら比較点と予約を維持し、現在の選択結果を返さない。ネイティブとNode.jsは既存 `payment-v1-<network>`、ブラウザは既存IndexedDBに保存する。Borshの旧タグ0–2を維持し意図を末尾追加。v1の過去受理は撤回反映後に再照合し、完全な読取りでv2に移行。旧writerはv2を解釈できない。| `same_txid_different_signature_or_missing_origin_never_proves_selection`、`same_sink_different_import_epoch_invalidates_payment_review`、`same_score_reacceptance_notifies_revocation_then_maturity_once`。同じtxidで署名だけ変更、同じDAAで別blockへ移動、同じURLで再接続、同じ先端で取込世代変更を個別に注入。|
|役務収入 `observePalwServiceIncome`|同じClaim・受取人で新要求開始後の旧wRPC応答を破棄。[Wallet](../../wallet/core/src/utxo/context/service_income.rs) は照会中に署名保留が増減すれば金額の公開を止める。出力選択可能性、報酬受領、後続Job受理は別の条件。|C03〜C06でCLIと同じ入金・釣銭・後続原本を使い、支出を保留中に旧応答を遅延させる。役務原資としての認可は判定しない。|
|RFC-0001の登録、交代、凍結観測|[Wallet](../../wallet/core/src/utxo/context/authority.rs) の `UtxoContext::pq_account_read_contract(params, reader, owner)` で承認済み設定から固定JSONを作り、`observe_pq_account`／[WASM](../../wallet/core/src/wasm/utxo/context.rs) の `observePqAccount(contract, owner)` に渡す。契約ごとに `paid-native-pq-account-v1` または `paid-pq-account-v1` の `TIP:OWNER` を二読。署名を許可せず、選択ヘッダー、genesis、契約・取込世代、owner、登録有無、世代、鍵commitment、通常認可、Falcon登録・支出境界、nonce、旧資産予約を表示。残高は64桁のwei十六進文字列。毎回再読込。| `authority_keeps_full_generation_freeze_and_unknown_migration_across_reorg`。D07で世代9007199254740993、nonce上限、停止中の発効境界到達、登録撤回、旧応答欠損を比較。未発効、照合不能、明示的未登録を区別。|
|モデル画像・メタデータ|SDK [holdings](../../misaka/palw/sdk/src/moe3_position/holdings/metadata.rs) はネイティブ選択状態のScopeを使用。[Wallet](../../wallet/core/src/utxo/context/model_display.rs)／WASM `observeModelDisplay(genesis, model)` は `model-nft-scope` と `model-nft-metadata` v1を二読し、[共有RPC変換](../../rpc/core/src/model_display.rs)で委員名簿、モデル、先端、有効窓、表示文字、PNGとdigestを確認。承認票自体はノードが検査する。再接続、失効、欠損、再編、旧応答の場合は以前の画像を消し、nullまたはエラー。永続キャッシュなし。| `metadata_scope_binds_model_committee_and_exclusive_deadline`、`metadata_requires_current_approval_tip_and_exclusive_window`、`wasm/tests/t12-wallet-rollback.cjs` の `checkSameTipReservation`。D09で同じIDから期限直前、期限到達、別委員世代、再編前後を再読する。|

## 境界と未実測

[全46項目](../devnet/verification-46.md)の同一会期でC03〜C06、D03、D07、D09〜D11の支払・表示部分を照合する。C01・C02・C07、D01・D02・D04など他担当の結果をWallet単独で認定しない。型検査、ビルド、単体・統合・実機試験、署名、送金、発効、配備は未実施。静的にソースと呼出元、差分の空白を確認した。導入時は旧版との同時書込みを避ける。

- 支払原本の排他は同じ保存領域・同じ入力を対象とする。別端末、異なる入力で再作成した同一支払目的、オフライン署名、部分署名、既署名PSKB受領前の操作は対象外。署名保管先への自動問合せ、自動再送は行わない。意図だけが残った場合の原本取込みは下記clients50の範囲に限る。履歴欠損時は元blockを提供できる同じ網のノードで再開する。
- D07の登録・鍵交代・復旧の発行手続、旧資産の移行完了は観測だけでは確定しない。現行Snapshotに復旧資格、復旧決議、実際の移行受領記録はない。将来の版で選択親・状態root・公開世代・owner・決議ID・適用世代・旧資産別移行記録が必要。旧応答はnull。公開設定は更新していない。
- D09のRPCは票と承認原本を返さない。Wallet側はノード検証済みの表示に限定する。票を独立に再検査するには、原本・承認時のanchor・認証済み委員情報と当該モデルの採択記録が必要。画面側は読込み開始時に旧表示を消し、成功時だけ表示する。

## GPT API

開発元Agent Graphの合成例。clients43の共通利用台帳の対象は下記2件。プレビューと送信SHA256は同一。記録は `../evidence/clients43/wallet/`。回答のコードは実行していない。

|工程|SHA256|入力|出力（内数の推論）|完了と採否|
|---|---|---:|---:|---|
|implement xhigh|30d64b1a8a16cfc95d9195fd82a2a97bb1d8c4ccec80f0e96f2ab39fa10c718f|191|12,333（8,805）|完答。意図保存の成功者だけが署名、旧タグ保全、中断時の保留を採用。SQLite例の導入は見送り、既存CASを使用。|
|review high|78d3a1b55e135905ad2b7ee0a368e11bc0b28069357c42b8c7a48cce9f3f4793|166|663（161）|別会話で完答。同じ先端でのrevision再読、遅延結果の破棄、中断時の照合を採用。独立監査の代替にはしない。|

合計入力357、出力12,996（推論8,966を含む）、計13,353、推定0.522696米ドル。

## clients50　Wallet Core・WASMで署名意図から原本を回収

2026-12-27、上記と同じHEAD、ステージ変更なし。[RFC-0019 §5.1](../rfc/0019-clients-rpc-and-diagnostics.md#signed-action-recovery) の原本照合と曝露不明時の保留を通常のnative支払いに適用。構造採択、公開未発効。今回の変更先はWallet Coreの支払記録、署名前の予約、WASMラッパー、回帰と本記録。共有RPC契約の変更なし。

1. [sign_online](../../wallet/core/src/tx/generator/pending.rs) は署名前に全入力のUTXO資料を順序どおりにBorsh化し、SHA-256とgenesisを [SigningBound](../../wallet/core/src/utxo/payments.rs) に追加する。旧タグ0〜3は維持し、新しい意図は4、回収は5。タグ3はgenesisと資料digestが不明のため、ウォレットで再走査した全入力の資料が一致する場合だけ回収できる。新しい意図は支出後に入力が消えていても、全発信アドレスの追跡と保存済み資料digestの一致が必要。別genesisの履歴は保留する。
2. 署名意図だけが残ったら、利用者が別途保管した署名済みの `serializeToSafeJSON()` 原文、その保存時のUTF-8 SHA-256（小文字hex）、取引IDを用いる。入力が残っている場合は `pendingPaymentIds()` からもIDを探せる。[Rust](../../wallet/core/src/utxo/payments/recovery.rs) は `UtxoContext::recover_signed_payment(id, json, backup_sha256)`、[WASM](../../wallet/core/src/wasm/utxo/context.rs) は `recoverSignedPayment(transactionId, json, backupSha256)`。照合はローカル内で完結し、RPCへ原文や鍵を渡さない。対象は通常のnative、payloadなし、gas 0、ML-DSA-87 P2PKH、全入力SIG_HASH_ALL。意図と入力・出力順、額、宛先、mass、全署名を除いた取引全体、入力総額から出力を引いた正確なfeeを比較し、各入力をPQ_ONLYのスクリプトエンジンで検証する。
3. 一致時だけ既存CASで `Recovered` へ一度で書き換える。未送信を示す `Signed` を経由しない。原本再指定時は書込みせず、異なる原本は拒否する。返値は `dispatchUnknown`、`localRecovery.backupSha256`、`signedBorshSha256`、`inputsHeld=true`、`firstDispatchReviewable=false`、`holdReason=selectedHistoryPending`。再同期後に `paymentStatus(id)` で元の比較点から履歴、署名込みhashと元blockの本文を再読する。選択後は `selectedBlock`、再編後は `revokedBlock`、再受理待ちなら `awaitSelectedOriginalWithoutResending`。決済は不明のまま。署名者の遅延応答、`resumeSignedPayment`、送信前取消、受付応答からも再送権は生じない。
4. D03・D07・D10〜D11の担当確認時は、同じ二入力と二出力で意図保存直後に中断し、別保管の署名原本で復旧、保存直後の再起動、同じ原本の再投入、受理、撤回まで追う。全段階で署名・送信の追加回数ゼロ、競合入力の予約継続、再投入でrevision不変を照合する。別の金額、署名、入力順、出力順、発信者、手数料、mass、genesis、保存時digestの不一致は全て拒否。回帰は `local_backup_binds_every_input_fee_and_signature_without_granting_dispatch`、既存の `signing_intent_survives_restart_and_only_exact_original_dispatches_once`、`signed_original_survives_restart_but_unknown_attempt_cannot_dispatch`、WASMの `checkSameTipReservation`。後者の追加分は未署名・意図未保存の拒否とローカル処理を確認する。型検査、ビルド、全回帰、実署名・送金、公開操作はいずれも未実施。ソース・差分の静的確認のみ。

制限として、元の署名保管先と独立に保持したdigestは利用者の信頼境界にある。署名前の記録だけで署名時のバイト列を特定できない。署名者が原本を残さなかった中断、旧意図で再走査できない入力、提示されたfeeと実差額の不一致、履歴欠損は保留し、入力を再利用しない。保管先への自動照会、端末間の署名台帳、役務・市場のpayloadや部分署名はこの入口の対象外。釣銭なし経路の見積feeと実差額が一致するかは未実測。

GPT APIは今回1件。開発元Agent Graphの独立会話で合成例をreview highに依頼。プレビュー・送信SHA-256は `41cee0181f665bd2acd5ff068a2aee6c99f071f7adaf3e2bd8ec46cb82a50d80`、入力188、出力848（推論191を含む）、計1,036、推定0.035424米ドル、完答。記録は `../evidence/clients50/wallet/`。資料欠損の拒否、独立した原本digestの照合、CASの冪等性、曝露不明時の送信禁止を採用。回答の自動実行なし。実機合格や独立監査の判定には使用しない。

### clients50 統合時の追補　通常署名と初回送信

新しい通常署名と署名済み取込みは SignedBound、DispatchBound、RpcReceivedBound の追記タグで元の genesis を引き継ぐ。paymentStatus の genesis は古い未記録行では null。旧タグの番号は維持し、旧行の履歴照会・元の親の検査を継続する。Recovered には未送信への遷移も ACK への遷移も許さない。通常送信と resumeSignedPayment は RPC の返答後にも取込世代を再読する。古い拒否で入力を解放せず、元の記録から再照会する。回帰 signing_intent_survives_restart_and_only_exact_original_dispatches_once に各状態の再読と同名網・異なる genesis の拒否を追加。same_sink_different_import_epoch_invalidates_payment_review と合わせて未実行。

### clients52　加入前検査と再開

[接続先と未実行の回帰](t13-client-continuation.md)。Unixの加入前に既定および明示したWalletの保存原本・照合リンク・予約を検査。改訂番号の競合と保存途中の予約を区別し、原本不明時は保留。ブラウザは同一IndexedDBの照合値、Node.jsは同一ファイルのリンクを再読する。保存領域全体の巻戻し、異なるorigin、未加入ホームは共通排他の対象外。原予約・原本の照合ができるまで新しい送信権を作らない。

### clients53　送信試行と履歴の再照合

[支払の再開手順と回帰](t13-client-recovery.md)。初送信と原本再開で同じ履歴を検査し、試行の改訂・原本・cursorに限り応答を反映。古い拒否や応答消失では予約を維持する。旧P2・別ホーム加入、独立復旧、一般移行の適用条件は維持。

### clients54　共有予約の復旧と外部履行の照合

[再開条件と回帰](t13-client-publication.md)。加入済み台帳の順序を固定し、主・副リンクで占有を判定。`palw payment-book repair-links` は既存予約に結び付く欠損を修復する。原予約や両リンクの喪失には元の台帳が必要。外部履行は当初の保護点まで確認し、照会専用の `review_delivery` から再送しない。CLI・Studioの保存済み受領証だけでは現在の履行は不明。

### clients55　信頼済みの凍結名簿と代理移転

[WalletとWASMの照合手順](t13-client-mixed.md)。凍結決議は設定済み名簿・世代と署名親・境界に照合。名簿のない旧入力から一致を推定しない。代理送金の元保存点では所有者と署名者の通番を分離。同一の取引を再読して元の許可変化を確認する。実行判定待ち。

### clients56　入力予約の照会と旧P2の加入

[実装、回帰、再開条件](t13-client-execution.md)。通常送金とPOSITIONの原本、入力の全予約を再確認。旧P2のオフライン照会、共有予約への加入と再開、StudioからWallet／WASMへの保護済み支払記録の引継ぎを接続。未登録端末と外部履行は別判定。実行検証待ち。

### 2026-12-28　Codex③　clients57

[実装、回帰、再開条件](t13-client-source-order.md)。WalletとWASMにPOSITIONとP2の明示的な原本保存を追加。独立IDとハンドルを再入力し、最新の選択枝で再照会。送信権や利用可能額は復元しない。実行検証待ち。


### 2026-12-28　Codex③　clients58

Wallet・WASMで追加の orderedActionCheckpoint を従来の照会入口から再読込。v2の候補列を両時点で再確認し、手数料支払原本とFalcon実行の照合を追加。[変更順、受入手順と残件](t13-client-ordered-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients59

追加の refundActionCheckpoint をSDK・Wallet・WASMで再読込。同一通番の競合時には保存した注文行と候補列を要求。共有予約への参加時はFalcon手数料入力を確認。[変更順、受入手順と残件](t13-client-indexed-orders.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients60

Wallet・WASMの返金履歴を元取引と公開世代に結合。P2はロック署名後、送出記録の前に預託出力を予約し、提供者への引き渡し履歴は元の受理組に固定する。[変更順、受入手順と残件](t13-client-refund-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients61

Wallet・WASMで旧注文と新注文の返金を分離。旧POSITION受領をEVMログと照合する。[変更順、受入手順と残件](t13-client-order-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients62

P2の旧契約の照会と一括保護、署名・送出の再発行防止、4読取先の公開世代とStudioの同意を再照合。[変更順、検証担当の再現手順と残件](t13-client-trade-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients63

WalletとWASMで注文履歴を専用領域に明示保存し、再読時に対象と公開状態を再照合。Falconの送出消費を共有予約にも記録し、所有者から操作を検索。独立復旧と未加入端末の排他は未判定。[対象版、復元手順、回帰と残件](t13-client-restart-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients64

通常支払に準備と一回消費の独立記録を追加。Unixの加入先で送出前の保存点に戻しても権利を再発行しない。旧記録と未加入端末の限界を明記。[適用順、操作、再現手順と残件](t13-client-selected-book.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients65

Wallet、WASMの個別保存点v4と取消・未使用買いの返金、Falconの原本と共有消費、外部提出と撤回を照合。独立復旧と一般旧資産の受領は依存先の資料待ち。 LLMarket 4ac9ef44f5、Studio d2f1c32。[適用順、回帰、再開条件](t13-client-target-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients66

公開鍵束、過去の確定済み登録、標準UTXOの拘束・予約・成熟をCLIとStudioで照合。共有参照では加入を完了しない。独立復旧や一般移行の成立は未判定。 LLMarket 3544f81f28、Studio 0e69b58。[変更先、回帰と再開条件](t13-client-movement-paths.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients67

外部履行の元予約から依頼IDを復元。Studio・Wallet・WASMは履歴を保存・再読し、現況照合にはサービス側の認証済み照会とGuardedLedgerを要求。 LLMarket 139bc0ad91、Studio 9d72a44。[適用順、回帰と再開条件](t13-client-shared-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients68

口座と旧資産の選択明細を専用保存点へ記録。切断中の過去表示、再接続後の現在比較、選択枝撤回を区別。独立復旧・一般移行の成立は未判定。 LLMarket e931f6df27、Studio 945b343。[適用順、回帰と再開条件](t13-client-bid-refunds.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients69

Wallet・WASMで旧POSITIONの受領を指定した2ブロック間で比較。旧先端だけの撤回と受理そのものの撤回を区別。独立復旧の成立には本体の履歴が必要。 LLMarket 722d9d78b8、Studio 10e9de4。[要件、変更先、統合手順、回帰と再開条件](t13-client-acceptance-windows.md)。実行検証は未実施。
