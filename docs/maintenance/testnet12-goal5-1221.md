# Testnet12 担当5　MDC-24 と個別 Court の統合記録

対象は `codex/t12-1221-5`。共通基点 `6ba4408616` に含まれる `823663cb03` と `39b133a007` の実装を利用した。第1候補 `d153a6f22a` には適用していない。公開発効、公開実証、Rust の型検査と試験はいずれも未実施。QF1 の `REVIEW_HOLD` を維持する。

## 変更と観測点

| commit | 入口と保存先 | 検査 |
|---|---|---|
| `fd498e4f99` | `consensus/core/src/palw_bmr1.rs`、`palw_state_v2/bmr1/{producer,common_tb1,qf1}.rs`、GC2 dealer と Panel | 受付契約を QF1・役務・producer 別に保存。新契約の同一 offence では累計実回収額の40%を切り捨て、差分だけを立証者全員の枠に足す。残額を消却。異なる offence の端数は通算しない。旧契約の49/51と従来の丸め順を保存。 |
| `fd498e4f99` | `palw_state_v2.rs` → `bmr1/qf1/accounting.rs` | 復元時に回収記録・消費済み offence・保留額・支払額・初回と終端の消却・供給集計を照合。producer の元lot回収を独立に照合し、新契約分は下記の支払記録で合算。旧GC2の複数席順序は既存の証拠読取側で検査。BFT恒久廃止の100%消却を対象外とする。 |
| `f2216e52f5` | `palw_state_v2/moe3_order/batch/mdc/history.rs` → `palw_model_market_v1/moe3/mdc24/{opening,checkpoint}.rs` | 同一 network、親 block、状態 root、時計起点、profile、履歴 digest を要求。旧発行額・予約額・未払債務・使用済み原資、Work、Ticket を引き継ぐ。旧債務は原期限と受取先を確認し、支払済み行を一度だけ記録。再度 Credit を引かない。 |
| `f2216e52f5` | `moe3_award.rs`、`private_moe2_settlement.rs`、`mdc.rs` と `mdc/rolling.rs` | MOE3 の実発行と旧 MOE2 の原資を照合。発行時に予約と発行の連続30日窓を別々に確認。総上限から既発行と未払債務を控除し、Burnで総枠を戻さない。IBDでは過去の各周期の基礎枠優先・追加4倍上限・新規発行の移動窓を再計算。 |
| `f2216e52f5` | `consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs` | 履歴移行を指定した場合のみ、実候補の対象 blue/red 補助金から留保分を除いた合計と記帳差分を比較。不一致の候補を拒否。既発行分の拘束解除・移転、手数料を追加発行に数えない。 |
| `53d4349ea2` | `palw_state_v2/transition_builder.rs` → `bmr1/qf1/producer_award.rs` → `sweep_reward_reveals` | Final前のproducer判決とFinal後のlot回収を受付時契約へ結ぶ。新契約は実回収額・指名された立証者・payload・終端を違反IDに固定し、保留・支払・消却を合算。被告と同じbond、operator、公開鍵又は受取先なら支払わず、期限で消却。旧版は既存の精算を維持。 |
| `ee4c7592c9` | `mdc/history/replay.rs` → `mdc/rolling.rs` | 復元時に旧債務の支払・期限切れと新規発行を時刻順に突き合わせる。最終時点で窓外の旧支払も、支払時点の連続30日と総上限で検査。 |
| `6c9c8a1129` | `consensus/src/processes/coinbase.rs` と `palw_candidate_v3.rs` | 出力生成と同じfee viewとblue・red・round区分を使用。対象補助金の上限と記帳済み額を照合。carveの不発行残額の配分は未確定。 |
| `729274a1fa` | `mdc/history/{debt,replay}.rs` と `scripts/sim/palw-mdc24-mixed-check.py` | 旧債務を元の期限順と支払時刻順で索引化。同じ時刻の複数支払を累計額で区別する。復元で全支払と各期限の累計を再検査。未発効の旧試作から履歴digestと支払行をv2へ変更し、旧試作の行は受理しない。 |
| `9f57c33c99`・`7ef905846f` | `config/params/validation.rs`、`batch/{resources,status}.rs` | 移行対象networkとprofileだけで追加予算を事前検査し、同じ値を市場状態へ表示。1ブロックで旧MOE2とMOE3の受賞は排他。移行開始1行、支払ID・時刻・期限索引最大34行、確定Burn一覧1行。追加計36キー、差分と作業領域各75 KiB、論理操作536を見積もる。既存の上限とnative writerの検査は維持。 |
| `7ef905846f` | `mdc/rolling/credits.rs` | 移行契約のみ、確定時刻・DAA・保護境界・元DAAとreceipt IDを同じjournalへ記録。IBDでCLOSEの実額から周期別の配分・消費元・余り・失効を再計算し、消費内訳と最終状態に照合。記録の前提は認証済み選択履歴。保護境界そのものの根拠は元の選択枝で照合する。 |

市場入力は担当6の `5db30e146d` の記録と一致し、`fd4d974b21` でも確認した。オークションと連続売買ともに同一 journal の CLOSE receipt から `mdc::enqueue(builder,trial,daa,id,burn)` へ実消却額を渡す。正の額、元DAA、receipt ID と leg 0、保護済み prefix、成熟を確認する。creator配分、取消、Court回収、内部購入は入力に含めない。既存の全市場共通の余りを持つ4/5計算、次の120秒周期から720周期、30日換算30M〜150M、未消化失効を使う。

## 実施済みの軽量確認

- 引継ぎの SHA256SUMS は5件一致。基点からの `git diff --check`、変更した Rust 31ファイルの `rustfmt --edition 2024 --emit stdout --config skip_children=true` による構文読取、history・accounting・producer_award・resources・rolling/{credits,tests} 各モジュールの `rustfmt --check` は終了0。
- `git show 6ba4408616:scripts/sim/palw-mdc24-sim.py | python3 -B -` は終了0。対象10,000 LMCから8,000 LMCを配分。飽和例では追加4M配分、4M失効。既存の試算であり、Rust実装の合否は未判定。
- `python3 -B scripts/sim/palw-mdc24-mixed-check.py` は終了0。旧債務の支払と期限、新規発行、連続30日の端点を組み合わせた45,375時点で直接集計と一致。同一違反の2回分割32,768組で40%・49%の累計端数と精算の保存則を確認。旧債務の期限索引は最大1,025件を含む558時点で全件集計と一致。独立した算術確認に限る。

## 担当1の固定候補で実行する回帰

共有targetでの統合時に対象環境のfeaturesを維持する。以下はすべて未実行。

```sh
cargo check --locked -p kaspa-consensus --lib
cargo test --locked -p kaspa-consensus --lib mdc24_subsidy_bound_matches_rendered_sources_without_fees_or_released_custody
cargo test --locked -p kaspa-consensus-core --lib producer_finder40_live_verdict_named_award_or_expiry_replays_once
cargo test --locked -p kaspa-consensus-core --lib bmr1_distinct_outpoints_of_one_operator_cannot_receive_its_court_reward
cargo test --locked -p kaspa-consensus-core --lib t26_t81_a_proven_court_verdict_records_court_conviction_and_rewards_the_challenger
cargo test --locked -p kaspa-consensus-core --lib mdc24
cargo test --locked -p kaspa-consensus-core --lib moe3_order::batch
cargo test --locked -p kaspa-consensus-core --lib finder40_split_two_then_three_binds_one_offence_after_replay
cargo test --locked -p kaspa-consensus-core --lib court_recovery_binds_individual_lots_and_rounds_across_sources
cargo test --locked -p kaspa-consensus-core --lib timely_post_final_filing_collects_both_retained_lots_once
cargo test --locked -p kaspa-consensus-core --lib gc2_p2_two_signed_positions_collect_once_and_leave_an_unsigned_lot_intact_across_replay
cargo test --locked -p kaspa-consensus-core --lib native_recovery_requires_exact_lot_and_accounted_finder_reserve
cargo test --locked -p kaspa-consensus-core --lib bmr1_ordinary_mining_principal_tracks_real_claims_and_original_hold
cargo test --locked -p kaspa-consensus-core --lib bmr1_priced_receipt_budget_keeps_actual_collateral_until_original_retention
```

| 試験名 | 確認する結果 |
|---|---|
| `producer_finder40_live_verdict_named_award_or_expiry_replays_once` | 実回収101で旧49・新40。aliasの保留40は終端で全額消却。回収2では0。二重精算・記録消失の拒否と期限をまたぐ再編。 |
| `mdc24_debt_index_outlives_clearing_capacity_and_reorg` | 旧債務513件、同時刻の逆順支払257件、期限ちょうど、期限超過、重複、3種の索引欠落、undo/redoとroot。 |
| `mdc24_migration_reserves_debt_even_with_full_burn_retirement` | 追加予算を含む上限ちょうど、キー1件不足、差分1 byte不足。移行なしの予算は維持。 |
| `mdc24_confirmed_credit_replays_each_slice_after_full_expiry` | Burn 900から720生成し、次期1消費、719失効。全世代が消えた後で確定時刻のずれ、成熟不足、保護不足、重複・欠落・消費元の変更を拒否。再編後に再照合。 |
| `mdc24_import_checks_mixed_debt_between_new_awards_after_window_retirement` | 旧支払が連続窓上限を1超える場合を、窓が空になった後の復元でも拒否。1ms後に左端が外れる場合は許容。 |
| `mdc24_subsidy_bound_matches_rendered_sources_without_fees_or_released_custody` | carveなしの赤ブロックの一括・個別払いで出力325から手数料15・既発行の払戻し70を除き240。補助金欠落・桁あふれ・留保過大を拒否。 |
| `mdc24_authenticated_cut_debt_replay_and_exact_clock` | 旧債務9・発行17・総上限26。欠落、異なる親、時計、金額、重複、期限超過を拒否。undo/redo後のroot一致。 |
| `mdc24_auction_and_clob_require_protection_and_maturity_before_next_tick` | 元DAAの改変・二重計上を拒否。成熟した450＋450から720生成。当期0、翌期1、未使用720失効。 |
| `mdc24_ibd_carriage_preserves_credit_and_rejects_unapproved_opening` | v5のcarriage往復で残高維持。承認のない履歴と決済行欠落を拒否。実ノードのIBDは別途必要。 |
| `mdc24_partial_ticks_cannot_exceed_either_rolling_cap` | 予約窓・発行窓のどちらの残枠が1でも追加可能額は最大1。 |
| `mdc24_import_rejects_old_tick_overdraft_even_with_balanced_prefixes` | 総額を変えず過去の1周期に支出を集中した履歴を拒否。 |
| `source_index_survives_old_event_limit_trim_reorg_and_same_clock` | 4,200件の同時刻、履歴整理、再編、欠落拒否。 |
| Courtの分割と旧契約 | 同一違反2＋3で報酬2、消却3。別違反101と99の新規合計79、旧合計98。二重回収と二重精算を拒否。 |

## 担当1に集約する発効前の残件

1. [MDC-24案 §3.4・§4](../rfc/proposals/RFC-LLMarket-Dynamic-Coinbase.ja.md) に従い、実履歴の抽出と独立照合、親・時計・総上限・成熟・発効点を含む固定値、pruned側への配布を確定する。履歴の `APPROVED` は空。未確定の市場Burnは既存の `MAX_PENDING` 256件。旧未払行はこの制限から分離した。移行資料の `opening.sources` はu32。静的履歴と索引のサイズ、復元時の処理量と常駐メモリは実履歴で別途測定する。現行の設定検査はMDCを隔離devnetに限定する。
2. 旧DAA月別表からの切替、並行候補の提示額と合流時の有効額が異なる場合のUTXO規則、原期限付き繰延べは未採択。現候補は同時予約・発行と既存債務の消費を扱う。別枠の補助金を含め記帳総額と合わない場合は停止し、減額や再配分はしない。全発行経路の実動完了にはこの決定と追加接続が必要。
3. [RFC-0017 §7](../rfc/0017-model-stop-and-retirement.md) の新契約のnetwork・責任profile・受付境界、複数適格者の受給資格と配分のnative認証を確定する。既存の単独指名・先行提出の経路を使い、`APPROVED_FINDER40` は空。公開の新40%支払は未発効。
4. 統合後に型検査、上記回帰、実台帳での発行・拘束・回収・再編・Pruned/Archival IBDの照合が必要。公開操作は今回の範囲外。
