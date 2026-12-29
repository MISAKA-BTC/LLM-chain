# T13　Claim別の3台比較、再投資の受付点と取消競合　clients81

2026-12-29　Codex③。[Goal](t13-client-integration-goal.md)、[操作別受入表](t13-client-execution-contracts.md)、[前回の履行原本と移行](t13-client-journal-and-migration.md)、[Studio操作](../../../MISAKA-Studio/docs/ledger-observations.md)。両専用ブランチは `codex/t13-complete-clients`。今回の適用順を以下に記す。

|対象|開始版|ローカル適用順|
|---|---|---|
|LLMarket|8bee015160|8e8e515cc0 市場の取消候補 → 63ba79a2bc CLIのClaim別照合 → 4f53ea8bb3 SDKとCLIの再投資前照合|
|MISAKA-Studio|64c1bca|a7e3840 支払の再同期と指名Claim → c24bfdd 操作手順|

## 同じClaimを追跡する　RFC・ADR 0019、0004、0008、0011、0015、0016

1. [CLI](../../misaka/apps/cli/src/paid_submission/series_award_receipts/peers.rs)の `mining mine-paid-series --inspect-rewards` に元のmanifest、manifest SHA256、outbox、checkpointを指定する。既存の主接続と `--expected-reward-peer` に加え、異なる2件の `--compare-reward-peer PEER=ENDPOINT` を指定する。支払は `--service-recipient`、後続は `--service-successor CLAIM=OFFER` で指定する。鍵・再送不要。旧形式の全体比較と各台の元応答を残す。
2. 同じGenesis、系列、profile、tip、選択親のDAA・commitment・内部rootを確認してから、[comparison.claimProgress](../../misaka/apps/cli/src/paid_submission/series_award_receipts/claim_progress.rs) をClaim順に作る。公開世代番号は各ノード内でのみ照合する。異なる親は differentSnapshot、世代不足は publicationUnavailable とし、Claim別の比較は返さない。
3. 各台で選択済み割当、署名済みOriginalの照合値、受理位置、EXEC close、slot、予約を結合する。承認資料は元受付契約に従う。Finalの識別子とDAA、自然受賞の原資・受賞ブロック・モデル・work・名目額とPOSITION、拘束、成熟を別欄で比較する。即時発行の成熟は既存の決済記録から比較できる。拘束が未観測のままでも、架空の拘束を作らない。
4. 支払の選択点は受賞の観測より先に進み得る。3台の支払先、支払tip、選択DAAとnative事後rootの一致を確認する。同一台のimport、同一tipでの世代も照合する。支払出力とClaim別の原資・配分、coinbase成熟、指定したモデルの直接再投資、後続Jobの進行を切り分ける。後続Jobは別途コミット子と親の両root、世代を検査する。ひとつの合算出力の全額を各Claimの入金として足さない。他のClaimへの再投資の帰属は推定しない。
5. `sameObservation` はその欄の資料が一致したことを表す。支出権、定足数、無人成功は判定しない。部分応答、片側の不足、重複、撤回は `unobserved`。支払照会の指定なしは `notRequested`。同じ観測点で資料が異なる場合は `differentObservation` と元記録の照合を促す。支払または後続の観測点が異なれば `differentSnapshot` とし、同じ指定で3台を再読する。再起動時も保存済み原本から再構成し、前回の比較は引き継がない。

## 再投資の受付点と画面の更新　RFC・ADR 0015、0019

- [SDK](../../misaka/palw/sdk/src/service_income.rs)の `Income::check_reinvestment_intake` は [resident_job::intake](../../misaka/palw/sdk/src/resident_job.rs) で照合した選択ヘッダのDAA、選択ブロック、native事後root、取込世代、virtual世代を指定した生存出力と突き合わせる。候補DAAやWalletの仮想DAAが先に進んでいても選択点の成熟下限が不明・未到達なら保留する。
- [palw sign-review-job](../../misaka/apps/cli/src/minimal_services/job.rs) の `--reinvest-claim` だけがこの照合を通る。元の入力・手数料・予約・支払人・モデル・profileの確認と送信前再読を維持する。支払資料と受付を同じ点から取得し直し、既存の署名journalを再使用する。出力に成熟下限と到達判定を付ける。独立資金のJob、署名対象、承認条件、合意規則は変更していない。
- StudioのPaid progressで同じ受領先とClaimを指定してWalletへ進む。未消費の合算出力では指名したClaimの取り分を選び、提案中のofferを受理済みとして渡さない。消費済みの場合は元のモデル・work・予約・受賞、支払受理点、後続Jobの静的ID・候補・原期限と釣銭を照合する。役務側で公開世代を失った場合、以前の使用可能表示を取り消し、先行手動読取の遅延成功・遅延失敗を破棄する。後発の手動読取は独立に照合する。

## 市場で取消と移転が同じ通番を競う場合　RFC・ADR 0016、0019

[注文行](../../rpc/core/src/market_action/effect/assets/book.rs)と[別支払人の通番再生](../../rpc/core/src/market_action/effect/assets/sequence/consumed.rs)をposition-receiptと共通市場読取で使用する。別の確定取消、変化のない過去の取消、または正の拘束が同一の両端資料で残るとき、対象の取消候補を除外する。売り差替えは対象の上場期間と新規注文の不在を両端で確認する。買い差替えの全額返金要件は維持する。全口座、受理順、通番、委任と残高を再生してから個別効果を出す。取消候補の除外だけで返金・所有権・移転額を確定しない。再編後は旧明細を流用せず、処理順・注文資料が欠けた場合は不明のまま再読する。

## 静的確認と検証担当の未実行回帰

- LLMarketの変更Rust 8件の構文、Studioの4a7c01ef3b以降のTS・TSX 48件の構文、両方のgit diff --checkを確認。git merge-treeで統合版LLMarket e4d4b1e2c9、Studio 5c027d9と文字上の競合なし。本版の型検査、ビルド、試験実行、実DB、署名、支出、公開発効、配備、pushは未実施。
- CLIで `three_readers_bind_the_shared_payment_but_only_the_nominated_successor`、`claim_comparison_separates_dropped_bodies_moving_service_and_legacy_issuance`、`missing_maturity_or_successor_parent_never_erases_an_independent_receipt`、`claim_comparison_never_combines_partial_peers_or_reuses_a_prior_clock`。配列順の入替え、部分欠落、数値精度、世代差と後続だけの差異を区別する。
- SDKで `reinvestment_requires_the_same_resident_cut_and_selected_maturity`。選択DAAが成熟境界の直前と一致した場合、Walletだけが成熟した場合、同じtipでの世代変更を比較する。
- 市場で `mandatory_listing_close_excludes_another_attempt_but_never_funds_the_earlier_transfer`、`surviving_hold_excludes_a_foreign_close_only_on_matching_live_order_rows`、`prior_cancel_excludes_stale_retry_without_assigning_the_prior_refund`。過去の取消で別の移転に資金を作らない。
- Studioでledger-session.test.tsの `a lost service publication` と `a newer service poll`、service-income.test.tsの `a wallet change must match the nominated Job`、worker-browser.tsxのworkerReconnectを照合する。
- [②の供給契約](t13-codex2-client-evidence-goal.md)の独立復旧後の支出、GuardedLedgerと認証済み提供者による現在履行は引継ぎ未着。共通予約に参加しない端末の横断排他、未採択の権限、実提供者での確認は未判定。支払一致で代替しない。QF1 REVIEW_HOLDを維持する。
- 隔離試験は開始していない。次会期には[全46行](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を事前登録する。特にC01〜C07、D01〜D04、D07、D09〜D11のClaim別証跡と、全6モデル、6交代と第7世代、BFT全席停止、並列Job、障害復旧、会計・市場・同時負荷を同一会期で照合する。4台初回Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現は個別に未判定。別会期を合算しない。

## Agent Graph

各担当が公開可能な合成例を1件ずつreview（GPT-6.3 Astra、high）へ送信し、プレビューと送信のSHA256を照合。全件完了。推論は出力内数。個別利用記録へ採否を保存した。回答は自動実行していない。独立監査と実測はいずれも未判定。

|担当|SHA256|入力|出力|推論|採用した観点|
|---|---|---:|---:|---:|---|
|主担当|584f1752367cd28075a7e3a9defcc219e906646fa6229f28b36c1bcbfce76f1b|133|5258|142|各台の資料を先に照合、合算出力の指名、世代差・欠落と配列順|
|市場|e9d1968c37d509481665ef913c9e1d815cdc0a19007a89ba94320e262484e124|124|990|271|取消除外と返金証跡の分離|
|Studio|47270888a570fb7edb0f926dffc7b17172671a2df0c34bf8065f99d0ffe16d19|150|4587|152|指名Claim、遅延応答の失効、後続受理と完了の分離|

入力407、出力10,835、うち推論565、総計11,242。推定USD 0.436656。
