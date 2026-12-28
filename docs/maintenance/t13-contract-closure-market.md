# T13 市場の受付契約と撤回・再適用

統合版 `5332e14bb7` の `docs/maintenance/t13-rfc-closure.md`「統合80以降の受渡し」と `t13-codex4-closure-goal.md` を参照した。同版同階層の①の `t13-market-closure-matrix.md` と `t13-settlement-closure-matrix.md` のIDに対する④の横断照合で、要件分母への追加は0件。④の基点は `1196ed0017edec0ad73a8cbb0d89db23826517d1`。変更の固定版は主担当の引継ぎに記録する。

[原則](../PRINCIPLES.md)、RFC-0012・0015・0016・0017・0020と同番号ADRに従う。新規Genesisに他網の開設履歴を渡さない。撤回した旧債務を復元する場合は同一網・元契約だけを参照する。新規受付の停止、既受理分の解放、実UTXO支払を別に判定する。

## 通常入口と3網

- [設定と発効](../../consensus/core/src/palw_gc2/mainnet_market.rs) の `palw_market_book_at(daa)` は発効DAAを含む。有償Devnetでも当該DAAのTX profileを要求する。Testnet-13とMainnetは選択されたGenesisに属するCourt、P2、schedule、元市場profile、責任profileとROLEの対応を要求する。未承認設定や別網の設定で有償経路を補わない。設定の構造検査は発効承認を兼ねない。
- [候補処理](../../consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs) が同じ選択親・候補DAAを渡す。[MDC履歴](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs) は履歴の承認がない状態と、無許可のCUTが残る状態を区別する。承認検索エラーは呼び出し元へ返す。既存MDC時計があるのに設定が落ちた場合、別網、起点変更、時計後退は発行額不明として拒否する。初回の履歴移入では親のblock・root・RateClockと承認済みdigestを照合し、既発行分を一度だけ控除する。
- 同じDAAの別枝で受理が消えた場合は対応する差分を逆順に戻す。復帰時には元の選択親と原本で承認、契約、履歴を照合し、最後に保存した状態へ同じ支払を二回適用しない。履歴不一致は原本を再取得し再検査できるまで保留する。

## 要件対応

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0016/12/発効 | 採択・3網、元bookの発効DAA以上 | 元網・Genesisと署名済設定、移入時は承認済の親・root・digest | preflight_market_tx_terms → palw_market_book_at → history::begin | CUTとCLOCKを復元、未承認の移入と親変更を拒否 | 起動前検査、履歴欠落と未発効を区別 | mdc_boundary_reselects_the_approved_network_parent_and_root_after_undo で承認済みの組だけを採用。mainnet_mdc_reserves_history_before_approval_but_cannot_activate_without_it で承認欠落を拒否 | ④本差分・実装確認。公開履歴は未承認 |
| 0016/12/発行履歴 | 採択・同一網既存債務 | 元Work・Ticket・受取人・額・原期限まで | history::debit → mdc24_new_issuance | PAID、未決、累積額、過去窓と原時刻を照合 | mdc_trial。締切超過、二重支払、額不一致は拒否 | mdc24_authenticated_cut_debt_replay_and_exact_clock で元期限同値を受理し、undo・redo後のrootと累積額が一致 | ④基点・実装確認 |
| 0015/4/一回性 | 採択・3網、受賞元の契約 | 元Claim、Work、全幅attempt、選択親と現在の発行差額 | apply_candidate_maturity_v1 → mdc24_new_issuance | 元発行の正逆、再編で別網・別時刻起点を拒否 | 発行増分0と台帳欠落を区別 | mdc_issuance_separates_no_contract_from_missing_or_foreign_history で無効、0、欠落を区別。mdc24_gc2_issuance_restores_only_its_full_width_attempt_across_reorg で原試行だけ復元 | ④本差分・実装確認。①の合流全組合せは別 |
| 0016/6/手数料 | 採択・3網、元受付と原資DAAを別判定 | burn-onlyの受付DAA、market burnのsource DAAを各下端含みで判定 | check_moe3_market_fences → moe3_trade_terms → for_contract | 元注文の料率bitを保全、現行料率への換算なし | 売買見積、対象外原資を旧率で再読 | moe3_reselects_the_original_source_and_acceptance_fee_fences と atom_trades_burn_only_for_both_origins_and_replay_the_old_leg で旧負担を保全 | ④本差分・実装確認 |
| 0016/11.1–4/市場別時計 | 採択・上場契約限定 | 銘柄・採択時のlisting policy・CLOCK | selected_listing → listing_clock_allows → venue::advance | 旧タグと新タグを区別、同高別枝で旧clockを復元 | listing_status。別版や時計後退を拒否 | mdc_saved_clock_reopens_only_once_after_listing_fork_switch は保存済差分の二度目を拒否し、別版を撤回に使わない | ④本差分・実装確認 |
| 0016/11.7/受付終了、0016/11.8/連続板 | 採択・上場最終回から連続板へ | 原期限・元決済価格、未約定数量と順序 | venue::advance → clear_listing → continuous | OPEN・HISTORY・RANKと残予約を照合して再開 | continuous_order_snapshot。期限の延長や順位不一致は不可 | native_last_round_partial_fifo_restart_and_boundary_reorg と continuous_delta_keeps_the_listing_clock_and_advances_once_per_taker で部分約定、境界復帰と一回消費 | ④基点・実装確認。①の探索性能・同時負荷は別 |
| 0017/§7/個別回収 | 採択・元P2の発効DAA以上で新契約 | 元Claim受理点、責任profile、実回収・元裁定 | finder40_fence → bind_split → claim_split | 受付時のcutとacceptedを保存、旧49/51と新40/60を区別 | 裁定と供給総額。別責任契約を拒否 | finder40_uses_p2_cut_and_the_original_court_policy、timely_post_final_filing_collects_both_retained_lots_once、producer_finder40_live_verdict_named_award_or_expiry_replays_once で原判定と一回性を維持 | ④基点・実装確認。実回収は②が担当 |

[新規回帰4件](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/activation_boundary.rs) は合成した履歴をローカル表で照合し、製品の承認表には登録しない。[既存の旧債務回帰](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/tests.rs)、[上場と連続板](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/tests.rs)、[Slash](../../consensus/core/src/palw_state_v2/bmr1/qf1.rs) と併せて①の一括検証へ渡す。今回は構文、差分、回帰定義のみ。型検査・試験実行・実DB・署名・支出・公開承認は未実施。次回は全46項目のうちC01〜C07、D05・D07・D08・D11で選択親、受付位置、未決・実支払・再編後の同一性を記録する。

Agent Graph review、子担当C。既存の認証レビューは再計上せず、別の公開合成例1件をGPT-6.3 Astra highへ送信した。SHA256 `285d162da1bcee6bf725ecd8546b058d0efdadb62a79c676de8c344ec1665df4` でプレビューと送信を照合し完了。入力135、出力626、推論102は内数、推定0.026120米ドル。旧債務、別枝、境界、承認欠落を回帰の観点に採用し、実装と判定は手元で行った。
