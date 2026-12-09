# 最小検証GC2・CCU・無人採掘の実装記録

更新日：2026-12-10 JST。対象worktreeは `/Users/wata/Downloads/palw-testnet-work/rdc-integration-20261209`、branchは `codex/rdc-integration-20261209`。基点HEADは `c9dfe91db1a66615bd4e34980598cab93c96586d`。基点後の未コミット差分を対象とし、旧候補のビルド成功を今回の成功に数えない。

[実装引継ぎ](PALW_RFC_IMPLEMENTATION_HANDOFF.ja.md)から通常入口へ不足していた実装と、採択された[5項目の設計判断](PALW_MINIMAL_GC2_COMPLETION_DECISIONS.ja.md)および[固定役務料金の精算](PALW_MINIMAL_GC2_FEE_SETTLEMENT_DECISION.ja.md)を対応付ける。仕様の正本は既存RFCである。

## 1. 現在の判定

RFC・ADR、通常Node／CLI／worker、保存・復元、異常系の試験ソースを統合した。**型検査、Rust試験実行、候補ビルド、同一Claimの4ノード実受理、24時間／7日の無人運転は未実施。ソース接続を実動合格とは呼ばない。** 静的確認と固定版のdigestは[一括検証範囲](PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md)と統合証跡へ記録する。

既存T12/P2のPOSITION容量対応は[別の実装記録](T12_POSITION_CAPACITY_IMPLEMENTATION.ja.md)のまま。新しい最小検証profileの具体値・公開発効は設定していない。

## 2. 仕様・実装・復元の対応

| 対象 | 接続した通常経路 | 主な実装 |
| --- | --- | --- |
| BFT認可とCCU | 元モデル開示から共通meter・基準CCU・最大CCU・係数を導出し、元Jobのsnapshotを検査 | [meter](consensus/core/src/palw_canonical_ccu_v1.rs)、[native認可](consensus/core/src/palw_state_v2/canonical_ccu.rs) |
| モデル別target・自然当選 | 元Ticketと元targetの比較、完了観測窓の決定論的retarget、空振り・複数当選・reorg復元 | [経済式](consensus/core/src/palw_minimal_economics_v1.rs)、[target state](consensus/core/src/palw_state_v2/natural_target.rs)、[CLI](misaka/apps/cli/src/natural_target.rs) |
| operator・同一支配 | 本人署名でworker・世代・role・control関係を登録し、元snapshotの連結成分で同一支配を除外 | [署名型](consensus/core/src/palw_minimal_review_v1/operator.rs)、[関係状態](consensus/core/src/palw_state_v2/minimal_operator/relations.rs) |
| Job・資金・容量 | 三者署名前にnative候補、実UTXO、fee／liability上限、初期receipt幅、Court保護枠を同じ受付処理で照合 | [Job受付](consensus/core/src/palw_state_v2/fast_jobs.rs)、[保護stock](consensus/core/src/palw_state_v2/fast_cycle/protected.rs)、[CLI](misaka/apps/cli/src/minimal_services/job.rs) |
| 事前Jobから実EXEC | FFEXE002と実Ready・freeze・certificateを元Jobへ結合。FastExecBoundへ元受付clock・epoch・金額を保って予約を一回移管 | [EXEC](consensus/core/src/palw_state_v2/fast_jobs/execution.rs)、[budget移管](consensus/core/src/palw_bond_budget_v1/fast_job.rs) |
| Originalと元価格 | 実TIR推論・prompt・seed64・TicketからOriginalを作り、価格はReady以前のquote anchorのnative stateで再検証 | [ProducerWork](consensus/core/src/palw_fast_worker_v1/producer.rs)、[価格認証](consensus/core/src/palw_state_v2/private_moe2_settlement.rs) |
| G14 1席・Gate C 1席 | 別用途の実VSS、固定候補順、元期限内の有界交代、本人の完全再実行・CCU署名 | [独立乱数](consensus/core/src/palw_state_v2/fast_vss/review.rs)、[review受付](consensus/core/src/palw_state_v2/minimal_review/admission.rs) |
| 虚偽CCU拒否・反証・Slash | 共通meter照合と元rootのTerminal／EOS／TopK局所反証を分け、本人の実lotと通常BMR1回収を結合 | [証拠](consensus/core/src/palw_minimal_review_v1/court.rs)、[fault受付](consensus/core/src/palw_state_v2/minimal_review/fault.rs)、[実回収](consensus/core/src/palw_state_v2/bmr1/qf1/minimal_work.rs) |
| 実供給と6時間 | 実openingと必要な実支払receiptからsupply-startを一回認証。適時未決・供給義務・回収pinを保全 | [supply](consensus/core/src/palw_state_v2/minimal_review/supply.rs)、[Court終端](consensus/core/src/palw_state_v2/court6h.rs)、[失敗終端](consensus/core/src/palw_state_v2/minimal_review/failure.rs) |
| 合意weight・確認Work | Court確認後の一意仕事だけをdated receiptへ昇格し、元target・実履歴から再認証。仕事自身の金銭成熟は不要 | [native認証](consensus/core/src/palw_state_v2/gc2_certification/minimal.rs)、[証明型](consensus/core/src/palw_gc2/certificate/minimal.rs) |
| 固定役務料金・5%精算 | 実Matchesの本人へ専用UTXOから払い、元cutoffでFを固定。R=min(P,F)、U=P−Rを一回会計と元payerへ結合 | [fee](consensus/core/src/palw_state_v2/minimal_review_fee.rs)、[確定](consensus/core/src/palw_state_v2/minimal_review_fee/finalization.rs)、[sidecar](consensus/core/src/palw_state_v2/moe3_award/minimal_review.rs) |
| 発行前成熟・C−U | 実Finalから元確認Work／深度のsealed proofを作り、MNRISS02 sourceと直後のAwardを再認証。実出力はC−U | [発行前確認](consensus/core/src/palw_state_v2/moe3_award/gc2_confirmation/minimal_source.rs)、[source処理](consensus/src/pipeline/virtual_processor/processor/minimal_reward_source_v1.rs) |
| 混在時の保存則 | 新sourceのCだけ旧subsidy carve・inclusion・validator原資から外し、別枝／未消費sourceはCを全額除外。通常fee・旧sourceは維持 | [coinbase](consensus/src/processes/coinbase.rs)、[混在回帰](consensus/src/processes/coinbase_minimal_sources_v1.rs) |
| I17・0額・元expiry | 新EXECと実Award／確認証跡を照合して適格I17を一回発行。最小検証の実Final後も元Originalのnoticeとaward dueを維持し、旧G14 anchorの混入を復元時に拒否。C=0は元due indexで未発行予約を解放 | [I17](consensus/core/src/palw_state_v2/moe3_award/exec_credit.rs)、[期限と復元](consensus/core/src/palw_state_v2/qf1_terminal_court.rs) |
| 無人worker・復旧 | 元authorityの用途・金額・回数・bytes内で次Job、乱数、Original、供給、反証、fee、確認証明、sourceを継続 | [worker実装とschema](PALW_MINIMAL_GC2_WORKERS_IMPLEMENTATION.ja.md) |

## 3. 実装判断の要点

### 元契約と版

署名済みT12/P2を最小検証へ読み替えない。新Jobはversion 2、最小GC2 registrationはversion 4を使い、旧marker・署名domain・定足数・expiryを保存する。新しい版だけにoperator認証、独立役務の固定候補、実fee、Court確認、C−U発行を結合する。

価格quoteは元Jobのsource anchorへ固定する。Ready、EXEC close、Original、暫定Final、Court確認、経済成熟は別々の実受理点を持つ。native accepted linkと所有された履歴stateで元価格・元責任・元確認仕事を認証し、予測hash、ローカルJSON、現在の価格を代用しない。

### 暫定受賞・合意credit・実発行

両席の正当な再実行承認は暫定FinalとTicket一回消費を認める。合意weightと確認Workへの寄与は実資料受渡しから6時間が満了し適時未決が無い後とする。さらに元manifestの確認仕事量と異なるEXEC anchor深度、実料金確定を照合して通貨sourceを作る。確認Work自身の金銭支払いを先行条件にしない。

CCU由来の名目額C、Panel枠P、元payerの実費F、精算R、未発行Uを別に保持し、C=(C−U)+U、P=R+Uを検査する。固定役務料金を二重に払わない。取引fee・5%超過分・不成功Jobの費用は元payerの署名上限に従う。

旧block scheduleの上限や92/8等のcarveをCCU報酬Cへ重ねると新仕事を不当に拒否・減額するため、新sourceだけ元JobのCCUと予約を金額権限とする。通常fee、旧source、T12/P2の経済規則は保存する。新sourceを別枝へ置いても通常subsidyを追加取得できない。C=0で非ゼロ額へ切り上げず、source／Awardを作らず元期限の未発行予約解放へ進む。これは新しいI17発行権限ではない。

### 虚偽CCUと資料保全

再実行不一致や通信失敗だけでSlashしない。元Miner／実役務者の署名、四Root、局所opening、meterとfactsを照合し、成立した客観証拠だけを本人の実責任lotへ対応付ける。回収は既存BMR1の一回debitと49/51処理に従う。TopKのcommitmentは既存TIR validatorですでに必須であり、この前提を回帰試験に固定する。

fault／failureのmetadata枠は通常のVSS・Job・fee行が使い切れないよう元lease内に留保する。未払い役務の債務は元payer・元上限を保持するが、その債務だけで全Court資料と全ROLE枠を無期限延長しない。元締切後の追加請求でFやRを増やさない。

## 4. 実行が必要な検証

| 組 | 合格条件 |
| --- | --- |
| 正常系 | 通常CLI／workerで同一ClaimのJob→実Original→独立二席→Final→実供給→6時間→確認Work／深度→C−U発行→payer精算→POSITIONを照合 |
| CCUと反証 | 過少・過大・別facts・両席虚偽・別Claim／meter／role流用を拒否。第三者の実openingで本人署名の虚偽を裁定し、実lotを一回回収 |
| 費用・整数境界 | F=0、F<P、F=P、F>P、cutoff直前／同DAA／後、遅延fee、0額報酬、二重receipt、別payer／sourceを照合 |
| 容量・失敗 | shared枠満杯、fault専用枠、失敗保存枠、MNRJOB未提出、無応答、供給未成立、料金不足、元expiryで有限終端し他Jobが継続 |
| 履歴・一回性 | 同一選択親4台、再送、restart、異常終了、reorg、archival／pruned IBD、bulk資料解放後の再認証で資産・元責任・Ticketが一致 |
| 旧新混在 | 旧P2の署名・原資・expiry・確認仕事と新C−U sourceが同居しても旧結果が変わらない。coinbase構築と比較が一致 |
| 無人運転 | 実鍵・資金・役務者・容量を明示設定後、24時間144周期と7日1,008周期を別途観測。空振り、失敗、Final間隔、手動介入、実資金再投入を記録 |

## 5. 実行制約と次工程

[AGENTS.md](AGENTS.md)の「testnet-12 有償Claim・G14・Final Goalの実行規則」と「PALW自律採掘のRFC改訂・実装」は、全実装・試験準備を統合し、対象commit・変更範囲・build対象を示した後の明示的build許可を要求する。cargo check、cargo test、直接rustcにも同条件が適用される。二つの設計採択はRFCとソースを進める承認として反映済みである。

package・feature・実行順・既存cache・対象回帰は[一括検証範囲](PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md)に固定する。重い処理は主担当が直列実行し、ログはcheckout外へ保存する。公開配備・Fence発効・実鍵署名・台帳操作はこのsource固定・build準備の実績に含めない。

## 6. 固定版の静的確認

2026-12-10 02:08 JST、全code担当の編集を終えて固定した。Git差分192ファイルのうちRustは173ファイルで、主担当が全173ファイルをまとめてparse-only確認し、173/173成功・前後SHA256不変だった。`git diff --check` は終了0。これはコンパイルや試験実行の件数ではない。

非MarkdownのGit可視入力10,979ファイルを収めたsource manifestのSHA256は `3e8cf21dc7e58943083a7c90f1cd25a447bf5b4b357c51dc33a1670c92a5bad9`。全変更ファイルとbaselineの対応、検証手順、各証跡は[一括検証範囲の固定記録](PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md#6-固定記録)を参照する。
