# T13　外部履行記録の欠落と旧POSITION移行の再受理　clients80

2026-12-29　Codex③。[Goal](t13-client-integration-goal.md)・[操作別受入表](t13-client-execution-contracts.md)・[前回の受理位置と混在取引](t13-client-locations-and-classes.md)・[Studioの操作](../../../MISAKA-Studio/docs/ledger-observations.md)。両リポジトリの専用ブランチは `codex/t13-complete-clients`。適用は表の順とし、後続版には前の実装を含む。

|対象|今回の開始版|ローカル適用順|
|---|---|---|
|LLMarket|2ee61db80f|edfbeb4228 旧POSITIONの再受理 → d7177b3447 共通照合、CLI、Wallet、WASM → de5ee24035 SDKの通常入口とCLI接続|
|MISAKA-Studio|32cb7c1|671207b 親の再読、凍結、欠けた予約 → 64c1bca 操作手順|

## 外部履行の原本と復元先　RFC・ADR 0015、0019

Unixの既存V1契約を使う。元の網とGenesis、提供者と契約版を含むpolicy、source、requestを元の操作から確定する。通常の `palw delivery-receipt` の完全なJSONを本人だけが読める通常ファイルで保全する。署名原本や保護台帳を置き換えない。

1. 同じ網で `misaka palw delivery-receipt --journal DIR --policy POLICY --source SOURCE --request REQUEST --compare-record FILE` を実行する。CLIの `market_payout::DeliveryReceipt` は所有者、権限、16 KiB上限、ファイルの同一性を調べる。原IDが必要で、予約からIDを得る `--recover-request` とは併用しない。通常照会の形式は維持する。
2. SDKの `external_fulfillment::compare_recorded_delivery` （native-rpc）は `recorded_delivery` で共有ロック中のローカル記録を取得する。[共通処理](../../rpc/core/src/delivery_record.rs)の `DeliveryScope::review` は保存側の完全な予約、元依頼IDの再計算、両側の4識別子、受領・引渡し・受理組、保護点を検査する。復元側に限って予約フィールドの欠落を扱う。明示null、重複、異なる依頼、予約のない受領、孤立した引渡し、読取失敗はエラー。権限と公開RPCへの追加はない。
3. Walletの `remember_external_delivery` で得た不変ハンドルを同じ網で再使用する。WASMの `reviewExternalDelivery(genesis, policy, source, request, saved, lookup)` は保存ハンドルと通常照会のJSON文字列を取る。欠落した照会や比較結果は新たな原本にできない。完全な保存2件の順序なし比較は引き続き `compareExternalDelivery` を使う。
4. CLI・SDK・Wallet・WASMの `external-delivery-review-v1` は saved と lookup を分ける。どちらかの台帳停止（別IDを含む）→同一ブロックのroot等の矛盾→予約欠落→元の受理組・受領欠落→提供者再照会の順に再開条件を選ぶ。元資料を保全して、欠けた側を復元し、同じIDで再読する。保護点の違いから時系列を推定しない。現在履行と時系列はnull、再送許可はfalse。
5. StudioのWalletで同じ依頼を再照会する。接続中に保持した同じ網・Genesis・policy・source・requestの過去資料と、現在の結果を別欄で確認する。停止は台帳単位で保持する。旧CLIの部分記録を完全な原本として出力しない。接続変更、再起動、最大64件からの退避後に予約が欠けている場合は、元の保存ファイルで上記CLI照合に戻る。提供者の現時点の状態は不明。

## Falconと市場　RFC・ADR 0001、0016、0019

|通常入口と入力|保存、再開と期待結果|
|---|---|
|Wallet・WASMの `recheckPqAccount`、`recheckPqAccountAt`。元の口座契約・owner・保存ハンドル・任意の比較ブロック|[口座保存点](../../wallet/core/src/utxo/context/authority/checkpoint.rs)を再検査し、旧受理点が除去された場合だけ保存済み移行取引を再照会する。inclusion statusの選択受理位置、追加枝、同じ公開世代、PQ明細、receiptとwriterの全該当ログを突き合わせる。元の宛先とモデルの組が一致する場合だけ、新枝の受領額または拒否を使う。|
|同じ取引が新枝の途中で再受理された場合|二点比較 `positionMigrationHistory` と `accountHistory.positionMigrationReacceptance` を分ける。比較対象と同じブロックなら `inComparedBlock` で参照し明細を重ねない。未発見、旧照会非対応、宛先変更、ログ欠落から金額を補完しない。矛盾・再接続・世代変更では結果を破棄し再読する。支出許可false、移行全体の完了はnull。|
|StudioのFalcon口座 → Check account → Check committed parent history|発効済みの親・口座明細・公開世代が揃った場合にownerと親を指定して通常CLIの status --at を再読する。親のDAAとroot、同一先端の明細、発効境界を確認する。新しい応答だけで凍結の発効段階、残りDAAとSLH検証gasを表示する。親の事後状態、子のcommitment、現在の口座を区別する。独立復旧は不明。|
|Wallet・WASMの `rememberMoe3OrderUpdate`、`rememberMoe3ActionReceipt`、`rememberMarketPayoutReceipt`|[市場の保存処理](../../wallet/core/src/utxo/context/market/receipts.rs)で既存の網・対象・内容別ハンドルを維持する。保存待ちの前後で接続先・同一接続の再読順・処理世代・網と保存バイト列を照合する。新しい同一対象の読取や同じ網への再接続が先に進んだら古い結果を返さない。別対象は独立。オフライン保存は継続できる。|

## 検証担当への引継ぎ

- CLIの `delivery_receipt_recovers_one_original_without_granting_delivery`、`delivery_review_reads_only_bounded_private_regular_exports`、SDKの native-rpc 付き `tx07_reopen_after_unknown_delivery_and_preserve_receipt_on_conflict`、Walletの `delivery_review_preserves_missing_originals_and_both_journal_stops`、`market_import_cannot_publish_after_a_newer_read_or_same_network_reconnect`。空の復元先への書込みと追加配送がないことを照合する。
- RPC・Walletの `migration_locator_needs_canonical_acceptance_not_payload_visibility`、`pq_reopened_migrations_reject_split_transactions_and_impossible_writer_order`、`pq_rediscovery_matches_all_requests_on_the_added_suffix_and_uses_fresh_amounts`、`pq_rediscovery_keeps_missing_or_changed_writer_requests_unknown`。再編後の途中ブロック、明示指定、別世代と未観測を分ける。
- Studioの `delivery_reads_only_the_pinned_namespace_and_never_asserts_current_fulfillment`、wallet-observation.test.ts の `standalone Falcon history` と `an unobserved delivery reservation`、ledger-browser.tsx の親履歴・停止・欠落・復元を実行する。凍結境界の直前と到達時、同じURLへの再接続も含める。
- 静的確認は変更Rustの構文（LLMarket 12件、Studio 1件）、4a7c01ef3b以降のStudio TS・TSX 48件の構文、git diff --check、統合版LLMarket bea5cc6b4c・Studio 5c027d9とのgit merge-tree。文字上の競合なし。型検査、ビルド、上記回帰実行、実DB、署名、支出、公開操作、配備、pushは実施していない。
- [②の引継ぎ](t13-codex2-client-evidence-goal.md)は未着。独立復旧の後継支出とGuardedLedger・認証済み提供者による現在照合は、元の選択親、root、世代、支払原本に結合できる供給入口が届いた時点で接続する。P2保護支払と外部受領は別判定。共通予約に参加しない端末の横断排他、実提供者での照合は未確認。既存の外部採掘・役務・報酬経路は前回の受入表を継続する。QF1 REVIEW_HOLDを維持する。
- 隔離試験は未開始。次の会期は[全46行](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を開始前に作成し、全6有償モデル、6交代と第7世代、BFT全席停止、並列Job、再起動・再編・同期、経済・市場・同時負荷を同一会期で照合する。特にA13、B08、C01〜C07、D01〜D04、D07、D09〜D11は上の再読条件と対応付ける。4台初回Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現はすべて未判定。別会期分は合算しない。

## Agent Graph

合成例のみ。各担当のreview（GPT-6.3 Astra、high）でプレビューと送信のSHA256を照合し各1回完了。推論は出力の内数。採否は担当別の利用記録にも保存した。回答の自動実行なし。独立監査・実測合格は未判定。

|担当|SHA256|入力|出力|推論|採用した観点|
|---|---|---:|---:|---:|---|
|主担当|48359cc7ee650d1d4f6483758bb6777ff8ad77f17aabd2c704ed98560b6a5339|143|7988|181|原本と照会の分離、別依頼の停止、欠落時の再送禁止|
|旧資産|4c149c2a3bbe48696d5c9e8638a9475239d4aeee8c0b6afc2ccd1806a5d6a28d|150|1915|272|比較と再受理の分離、取引単位の全ログ、未観測|
|Studio|83f7631ceee4f29abf57319e63864af7c1386cd151283fe3e14ac8b0886aafd0|155|3363|134|停止と受領の区別、別ID、root矛盾と遅延破棄|

入力448、出力13,266、うち推論587、総計13,714。推定USD 0.534224。
