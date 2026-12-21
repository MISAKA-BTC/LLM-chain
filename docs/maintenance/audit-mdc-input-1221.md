# MDC-24 移行履歴の抽出と照合

基点 `baa0f6b130`。対象は [担当5の移行残件](testnet12-goal5-1221.md) と [MDC-24案 §3.4・§4](../rfc/proposals/RFC-LLMarket-Dynamic-Coinbase.ja.md)。[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md) の未採択状態を維持する。`APPROVED` は空であり、公開プロファイル、旧補助金、支払条件、合意上の移行点を変更していない。

## 既存経路で確認した範囲

| 入口 | 計上できる事実と制限 |
|---|---|
| [旧補助金表](../../consensus/src/processes/coinbase.rs) と [本体検査](../../consensus/src/pipeline/body_processor/body_validation_in_context.rs) | 通常の宣言額は各ブロック自身のDAAから `calc_block_subsidy` で求める。切替前後の目標間隔、2,629,800秒の月、ブロック単位切上げと終端0を保つ。発効済みの heartbeat、round、復旧用baseは0。minimal の宣言額は個別の条件で検証する。DAA差に単価を掛けても実発行額にはならない。 |
| [UTXO合流](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs) と [候補](../../consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs) | 各coinbase宣言から `mergeset_rewards` を得る。移行時の集計は出力側と同じfee viewで、対象blue・redからnon-DAA、round、無資格を除き留保額を引く。手数料、既発行の拘束解除・支払キューを加算しない。発効後の候補では、同じ補助金原資の重複を同一区分内とblue/red間の双方で拒否する。局所的なメモリ不足は別のエラーとして返す。 |
| [旧台帳の発行記録](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/input.rs) | MOE3は `minimal_review::issued` で実額を読む。MOE2は確定済みの配分から `total_reward` を復元する。Workが不明なら抽出を停止する。MOE2の決済行にminer受取先が残らないため `recipient` をnullとし、原支払いの再生に委ねる。 |
| [移行の照合](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs) | 実際の移行とオフライン照合で同じ旧受賞検査を使う。親に残る全MOE2・MOE3決済が履歴に含まれ、原資・Work・Ticket・金額と照合できることを要求する。MOE3では受取先も一致させる。移行時は引き続き発効遷移の実時計、承認済みdigestと親rootを照合する。 |

## 読取専用の照合手順

[既存の監査ツール](../../consensus/core/examples/palw-market-migration-audit.rs) を使用する。対象ヘッダの期待PALW rootと対応する選択親のcarriageを別々に取得する。Testnet12以外の既存の隔離手順では `--testnet12` の位置に対象の状態パラメータファイルを渡す。

```sh
palw-market-migration-audit --mdc-awards --testnet12 "$CARRIAGE" "$EXPECTED_ROOT"
palw-market-migration-audit --mdc-history "$REPLAY_A" --testnet12 "$CARRIAGE" "$EXPECTED_ROOT"
palw-market-migration-audit --mdc-compare "$REPLAY_A" "$REPLAY_B" --testnet12 "$CARRIAGE" "$EXPECTED_ROOT"
```

1. `--mdc-awards` で選択親、network、親の時計、受賞行とその合計を出力する。`retainedAwardSompi` は残存する受賞行だけの合計。親に正確な時計が残らなければ `parentRateClockMs` はnullになる。
2. `--mdc-history` は別に再生した履歴と親を突き合わせる。入力JSONは `network`、`parent`、`parent_root`、`profile`、`opening`、`sources` の6項目。ハッシュは128桁の16進数、時刻はRateClockのms、金額は整数sompi。profileは既存の候補用 `batch::Profile` を用いる。具体的な試験値は [回帰](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/tests.rs) の `mdc24_offline_replay_matches_selected_award_and_v2_digest_without_activation` にある。
3. `opening` は `cut_ms`、`covered_from_ms`、`issued_before_window`、`issued_total`、`reserved_window`、`outstanding`、`sources`。末尾の件数は窓外発行を分離した後の行数。トップレベルの `sources` 配列には窓外発行も含める。各行は `source`（`id`、`work`、`ticket`、`recipient`）、`amount`、`reserved_ms`、`status`。状態は `{"Issued":{"at_ms":T}}`、`{"Pending":{"deadline_ms":T}}`、`"Forfeited"` のいずれか。原期限は変更しない。窓の左端と同時の発行は累計だけに残し、発行前の予約を確認する。
4. `--mdc-compare` は原資IDで整列した2入力を比較する。移行用のv2資料では省略する窓外発行の元時刻も比較する。双方が同一なら同じ旧台帳で検査して候補digestと残存総発行枠を出力する。2入力の独立性と抽出元の完全性は別途記録する。ツールは `activationAllowed=false`、`ledgerWrites=false` を返す。

## 未確認と統合時の回帰

- 実台帳からの抽出と独立した2系列の選択履歴再生は未実施。単一の選択親からは全期間の支払時刻、旧通常補助金、未払予約、失権、MOE2の元受取先を復元できない。原資・Work・Ticketが定まらない経路を架空のIDやゼロで補完しない。合流時の重複検査は一候補内に限る。候補間の通算と合流時に提示額と実効額が異なる場合のUTXO、旧表の切替、未発行のcarve残額、繰延べは未決のまま。
- `git diff --check`、Rust変更9ファイルの `rustfmt --edition 2024 --config skip_children=true --emit stdout` による構文読取、監査example・history一式・openingの整形検査は終了0。`python3 -B scripts/sim/palw-mdc24-mixed-check.py` は終了0。既存の算術検査で混合窓45,375時点、旧債務索引558時点、Courtの分割32,768組を確認した。
- 型検査・Rust実行は親担当の一括検査へ集約する。`kaspa-consensus-core` の `palw-market-migration-audit` example、同libの `mdc24_offline_replay_matches_selected_award_and_v2_digest_without_activation` と `mdc24_moe2_settlement_excludes_moe3_owners_at_cut_and_on_debt_replay`、`kaspa-consensus` libの `mdc24_subsidy_bound_matches_rendered_sources_without_fees_or_released_custody` を対象に含める。公開操作・署名・配備は実施していない。

## 継続監査　移行後の選択時点と原債務

基点 `422185c4d3`。旧補助金の宣言・合流、移行時の旧受賞検査、MDCの新規発行と旧債務支払いの差額、期限順索引、確定Burnの世代別消費、復元と巻戻しを再確認した。旧表の切替、提示額と合流後の実効額の差、carve残額の扱いは未採択のまま維持する。旧固定Coinbase、未移行の隔離試験、公開設定は変更していない。

- [市場時計](../../consensus/core/src/palw_state_v2/moe3_order/batch.rs) は受入carrierのRateClockを入力とし、前回値からの増分を上限で抑える。従来の復元では市場時計だけを期限索引と照合していた。このため選択ブロックの時計が原期限ちょうどでも、市場時計だけを1 ms進めると未払額が消え得た。移行済み親を次の通常遷移で読むときとcarriage復元時に、同じ選択ブロックのcursorを要求し、市場時計の先行を拒否する。上限による遅れを許容する。
- [保護境界](../../consensus/src/pipeline/virtual_processor/utxo_validation/market_exit.rs) は選択親側の祖先から取得する。確定時と履歴復元時に `市場発効DAA ≤ 元DAA < 保護境界DAA ≤ 確定DAA` と元の成熟期間を検査する。従来は保護境界が確定DAAを超える場合や発効前の元DAAでも相対成熟の計算が通った。確定履歴のDAA順を検査した後、選択先頭が判明した時点で最終確定DAAと未確定の各元DAAが発効から先頭までに収まることも確認する。保護済み祖先そのものの認証は元の選択履歴を要する。
- `mdc24_import_cannot_retire_debt_ahead_of_selected_carrier` は期限ちょうどの未払9、時計だけが1 ms先行した場合の誤った未払0、cursor欠落・異なるブロック、正規の遅れ、対象行のundo/redoとrootを確認する。`mdc24_confirmed_credit_replays_each_slice_after_full_expiry` に発効・保護・成熟・先頭の各境界と巻戻し後の検査を追加した。
- Rust変更4ファイルの `rustfmt --edition 2024 --check` と `git diff --check` は終了0。既存のPython算術試験は混合窓45,375時点、旧債務索引558時点、Court分割32,768組で終了0。上記の新規Rust検査は未実行。これらは記録行の部分試験であり、実選択履歴、実ノードでの再編・IBD、合流時の実支払照合は未確認。

### 移行前の予約・発行時刻

旧履歴は選択親までを表す。親のRateClockが得られる場合は、予約時刻・発行時刻それぞれについて「旧履歴の時刻 ≤ 選択親の時計 ≤ 新契約の開始時刻」を照合する。未払債務の原期限はこの上限に含めない。従来の総額・窓だけの照合では、親と移行点の間に実在しない予約や発行があっても、同じ集計額を満たし得た。

- v2資料の作成時に、窓外の発行時刻が省略される前に確認する。窓内の行と旧債務は資料の読込時に最終イベント時刻を一度だけ求め、オフライン照合と発効時に同じ条件で確認する。新しい保存行や毎ブロックの履歴走査は追加しない。
- 旧形式などで親の時計が得られない場合は、従来の移行時刻による照合に限られる。`parentRateClockMs=null` の記録は、親時刻を確認済みと扱わない。実データでの独立履歴照合と発効用の承認は未了。
- 統合用に `mdc24_cut_excludes_activity_after_selected_parent_even_if_totals_agree` を追加。親と同時刻、親より1 ms後、窓外、移行点より先の親、未決債務の将来の期限を含む。整形と差分を確認した。Rust実行は親の統合候補で行う。
