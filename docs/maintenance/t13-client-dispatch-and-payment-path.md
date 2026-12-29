# T13 送信記録と市場支払の選択履歴　clients78

2026-12-29　Codex③。両方とも専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)・[前回](t13-client-pool-and-handoff.md)・[契約と操作別受入](t13-client-execution-contracts.md)。新規Genesis向け通常経路の追加実装。既存契約、署名、発効と公開条件は変更しない。

|対象|開始版|ローカル適用順|
|---|---|---|
|LLMarket|9524751a4c|4199dd5896、市場支払 → 37333c7d80、共通RPC → 98b55c4827、Wallet・WASM・共有予約|
|MISAKA-Studio|8b0394a|4d5dac5、役務表示 → b37ee1c、[操作手順](../../../MISAKA-Studio/docs/ledger-observations.md)|

## RFC-0001・0019　WalletとWASMの支払

1. [送金生成](../../wallet/core/src/tx/generator/pending.rs) から [署名意図](../../wallet/core/src/utxo/payments/signing.rs) と [初回送信](../../wallet/core/src/utxo/payments/dispatch.rs) へ同じ取引と元入力を渡す。[接続中の観測](../../wallet/core/src/utxo/payments/live.rs) で同期、網、genesis、params、schedule、salt、import epoch、先端、仮想DAAと提供された選択DAA・virtual generationを照合。既知の旧応答は後二者をnullに保つ。署名後に先端が進んだ場合も、同一接続と同じ設定・epoch・照会能力で原アンカー、選択履歴、拘束と入力を再確認。同じ先端で世代だけ変わっても停止する。
2. [原資](../../wallet/core/src/utxo/payments/funding.rs) は getPalwAcceptanceReads で64入力ごとに先端・仮想DAA、順番、金額、script、coinbase、作成DAAを照合。分割送金の未受理釣銭に限り、未収録なら孤立していない親の該当出力を照合し、保存した親原本があれば一致も要求する。通常のアドレスは孤立取引を含む保留中の競合支出を再読する。アドレスを抽出できないscriptは出力点と拘束の検査まで。欠落や矛盾を別原資への差替えで解消しない。
3. 署名意図の保存前に観測を再確認し、署名直前に同じ意図と予約、接続を再検査。署名原本の保存後、搬送前に Borsh Phase の末尾タグ10 Recorded を保存する。従来のタグ0〜9は読める。**新しいタグを扱う前に同じ保存先を読むWalletと予約読取側を一緒に更新する。** 旧読取側は新タグで停止し得る。旧版へ戻すために原本や予約を削除しない。[共有読取](../../wallet/input-reservations/src/payment_store.rs) は同じ形式と原本を検査。残高・役務収入の照会だけで共有先への参加を開始しない。Unixで参加した保存先、ブラウザで同一originの保存領域が各々の保護範囲。別端末、別origin、未参加ホーム、全記録の巻戻しを横断する排他は未確認。
4. [paymentStatus](../../wallet/core/src/utxo/payments.rs) を同じIDで再読する。transportAttempt は送信枠を消費した時点のgenesis、選択親、検証したヘッダーの palw_state_root、時計・世代、署名原本のSHA256、試行1・残り0とRPC応答の有無。headerCommitment はヘッダーの値に限る。具体的なwRPC接続のURLは識別用のダイジェストだけを残す。取得不能なアダプターや旧記録で欠ける情報はnull。originalEndpointMatches を現在の接続の認証には使わない。observedPublication.selectedBlock は再読時の先端。外側の selectedBlock は当該取引の選択受理先。応答だけで受理・決済に進めない。未送信と判断できる取消処理はその試行を開始した呼出元が所有する版と原本に限る。
5. [resumeSignedPayment](../../wallet/core/src/utxo/payments/resume.rs) と状態照会は署名、massを含む原本を [共通RPC読取](../../rpc/core/src/mempool_observation.rs) で照合。mempoolLookup と mempoolOrphan を区別する。孤立を含め原本が見つかった Signed は送信不明として保存し、再起動後に不在になっても初回送信を許さない。未対応、旧応答、履歴不足は成功にも再送根拠にもならない。選択受理と撤回は選択履歴で再判定する。

検証担当は同じ原本で署名前の世代変更、64件境界、分割時の親受理と欠落、意図・原本・送信枠の保存直後の中断、応答消失、別接続への復帰、孤立→不在、同一IDの別原本、旧版読取と再編を比較する。先端更新中の複数RPCの所要時間と進行可否も未実測。

回帰は wallet_status_requires_the_import_identity_used_by_the_live_sample、wallet_fence_keeps_generation_distinct_from_import_and_legacy_absence、only_unconfirmed_batch_change_can_fall_back_to_a_pending_parent、payment_status_binds_current_publication_without_relabeling_selected_acceptance、observed_packet_never_regains_first_dispatch_after_a_pool_miss、dispatch_callback_cannot_undo_a_new_revision_or_same_id_different_original、payment_join_checks_current_wallet_wire_and_never_reconstructs_lost_holds、signed_pool_read_checks_an_unchanged_id_against_the_saved_bytes。

## RFC-0015・0016・0019　返金、売却代金、価格改善分

[共通受領の照合](../../rpc/core/src/market_action/client/refund_progress.rs) で元の鍵、受取先、整数額に加え、受理元からの選択経路、支払ブロックの選択親、coinbaseの出力列全体を照合する。CLIのposition-receiptとそのStudio表示、Wallet・WASMのobserveMoe3ActionReceipt、外部SDKで同じ受領を再読する。先端の一意な未受理出力は awaitingAcceptance、複数一致は ambiguousOutput。入金には対応するcoinbaseの受理も要る。枝の離脱、反復、先端後の追加を拒否する。剪定で本文が欠けた場合は元の債務を保ち進捗を historyUnavailable に戻す。注文の約定額や口座残高から支払済みと推定しない。

検証担当は同一ブロックの複数支払、同額出力、未受理から受理への更新、支払後の再編、両IBDで比較する。回帰は refund_and_trade_progress_require_the_original_key_recipient_and_integer_amount、payment_terminal_edges_match_the_remaining_selected_page_even_when_uncredited、payment_path_rejects_detached_repeated_or_post_tip_steps_and_preserves_missing_history、payment_terminal_classification_rechecks_the_complete_coinbase_batch。

## RFC-0004・0008・0011・0019　外部採掘と役務

CLIのminer_seriesからStudioのpaid_quote、paid_wait、PaidProgressへ引き継ぐ。registrationQuote が assignment-detached なら、途中で止まった capacity.job と保持済みの割当、原署名の有無、元のBlue・DAA期限を追う。再開条件は reselect-recorded-successor。再接続後に同じ先端でもpin、selector、再照合結果が変われば古い見積りを外す。archive_selection_pending は期限到達、未選択のOriginal、解決済みselector、原本のSHA、Claimが合うJobが一つのときだけ表示。次の観測で待機理由を更新する。通知から資料提供、受領、報酬は認定しない。

検証担当は保存後に割当を外し、同じ先端の再照合、別Jobとの重複、再選択と次の通知を比較する。回帰は detached_quote_keeps_the_retained_selector_and_only_the_stopped_capacity_job、archive_wait_accepts_only_resolved_selectors_and_clears_on_the_next_outcome、ui/test/miner-observation.test.ts の一意性と見積失効、ui/test/ledger-browser.tsx の切断と復帰。

## 残件と検証範囲

[②の供給契約](t13-codex2-client-evidence-goal.md) の引継ぎは未着。Falcon独立復旧の後継支出と保護された外部履行の現在照合は、元契約・本人・選択親・root・DAA・両世代の根拠を受領後に各利用側へ接続する。通常の搬送記録や模擬応答で代用しない。

変更RustはLLMarket 17件、Studio 3件をrustfmtで構文確認。Studioの4a7c01ef3b以降のTS・TSX 45件に構文エラーなし。git diff --check と仮マージでLLMarket 8a188504bc、Studio 5c027d9とのテキスト競合なし。型検査・ビルド・回帰実行は別担当。実DB、ノード、署名・支出、公開・配備、pushは対象外。独立監査とREVIEW_HOLDを維持する。

隔離会期を開始していない。[全46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11は全件未実測。固定版で検証担当が同一会期の台帳を作成し、C01〜C07で6有償モデルと役務、D01〜D04で混在取引と資産、D07・D09〜D11で復元・両IBD・並行負荷を照合する。A13・B08を含む②の依存条件、6交代と第7世代、BFT全席停止も引き継ぐ。初回4台Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人後続Job受理、全体完成、公開再現はそれぞれ未判定。

## Agent Graph

各担当が公開可能な合成入力のプレビューと送信時のSHA256を照合。review、highが各1回完了。推論は出力の内数。回答を自動実行せず、採否と実装を手元で判断した。

|担当|SHA256|入力|出力|推論|採用点|
|---|---|---:|---:|---:|---|
|主担当|483dacba926bd398a8c6f04fe869a4d8e11dda6671eb3138dc10cb02f19aa233|159|5508|685|現在観測、試行、応答を分け、古い拒否応答で予約を解放しない|
|市場|4e75bca8b03c3349319c32dcbc2c3042b7190acb0b384d3ce74cc3794568b305|139|2633|407|終端の選択経路、重複出力と欠損時の検査|
|Studio|b22d5bd839fa294a24fbb933e06b779941f13ae3cf6cbff7861854e028b87a43|133|3174|194|Jobの一意な対応と古い見積りの除外|

合計入力431、出力11,315、推論1,286、総計11,746。推定USD 0.456048。各1回を共通台帳に計上。
