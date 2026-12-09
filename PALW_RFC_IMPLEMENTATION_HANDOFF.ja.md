# PALW RFC改訂と実装の引き継ぎ

## 2026-12-10 JST 更新

利用者が採択した最小検証GC2の5項目と固定役務料金の5%精算をRFCへ具体化し、通常のNode／CLI／worker、native保存・復元、実CCU反証・BMR1回収、発行前成熟とC−U発行のソースを統合した。最新の対応と未実行検証は[実装記録](PALW_MINIMAL_GC2_IMPLEMENTATION.ja.md)、署名authorityと無人workerは[運用実装記録](PALW_MINIMAL_GC2_WORKERS_IMPLEMENTATION.ja.md)、固定対象と許可が必要なbuildは[一括検証範囲](PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md)を参照する。型検査・Rust回帰・候補ビルド・同一Claimの4台実証は今回の差分では未実施である。

以下は初期引継ぎ時点の対応表と検証基準である。基点のGitHub `pre` は `8003df0f8`、統合ブランチ `codex/rdc-integration-20261209` のHEADは `c9dfe91db`。当時のRust 215ファイルの構文解析結果は基点統合の証跡であり、今回追加した未コミット差分の型検査・試験結果には流用しない。既存T12/P2の容量問題と、後続の版付き最小検証GC2・CCU・無人運転を区別する。

## 実装基準になった設計

| 領域 | 採用する規則 | 根拠 |
| --- | --- | --- |
| 採掘・難易度 | 開始周期は600秒。試行前に登録した `Ticket < モデル別target` で自然当選。グローバル基準targetは全体で平均600秒に1件を目標に調整する。周期内0件・複数件を許容し、Finalの最大600秒保証は撤回済み。 | [設計原則](docs/PRINCIPLES.md)・[RFC-0004](docs/rfc/0004-fow1-execution-and-ticket.md)・[RFC-0014](docs/rfc/0014-exec-schedule-and-capacity.md) |
| 最小検証 | 対象モデルのG14 1席と独立Gate C 1席が各1回完全再実行する。両席の承認で暫定承認へ進む。新規契約のP2多重予約poolは廃止し、有限の役務枠、局所反証容量、既存Courtの保護枠を確保する。 | [RFC-0008](docs/rfc/0008-g14-panel-and-verification.md)・[RFC-0011](docs/rfc/0011-gate-c-and-consensus-credit.md) |
| 計数・報酬 | 登録時にBFTが共通CanonicalWork meterで導出した基準CCU・最大CCU・難易度係数を承認し、Nodeが再導出する。G14とGate Cは通常の再実行でCCUも照合する。登録時のモデル別targetと、同一モデル内の `floor(R_base × W_actual / W_ref)` を分け、難易度係数を原資に重ねて掛けない。 | [RFC-0007](docs/rfc/0007-bft-model-admission.md)・[RFC-0013 §10](docs/rfc/0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬)・[RFC-0016](docs/rfc/0016-position-market-and-rewards.md) |
| 虚偽CCUの拒否 | Nodeの再計算に対し、両席が同じ元Claim・meter版・四Root・計数事実を署名し、各CCUが一致することを検査する。過少・過大とも拒否する。両席が同じ虚偽事実を承認した場合も、第三者が元commitmentの局所資料から反証し、帰責された役務者をSlashできる。 | [RFC-0013 §10.4](docs/rfc/0013-model-work-accounting.md#104-g14gate-cの虚偽ccu申告を拒否する規則)・[RFC-0009](docs/rfc/0009-court-and-claim-final.md) |
| 反証・決済 | 両席の有効な一致承認と資料供給条件の認証後に6時間の公開窓を始める。適時受理した未決事件は、窓満了後も必要資料・Bond・報酬を保全する。受賞原資の拘束、経済成熟、実払いとPOSITION配分を個別に判定する。 | [RFC-0009](docs/rfc/0009-court-and-claim-final.md)・[RFC-0015](docs/rfc/0015-dag-blocks-and-settlement.md)・[RFC-0018](docs/rfc/0018-storage-pruning-and-ibd.md) |
| 無人循環 | 先行Jobの決済を待たず正規の次Jobを進める。ROLE・乱数・確認Work・Court・決済・実支出できる資金の再投入を継続し、署名journalと台帳receiptから復旧する。 | [RFC-0020](docs/rfc/0020-devnet-release-and-migration.md#最小検証gc2の実装公開判定) |

旧提案の9分開始周期、全当選target、毎周期の強制選出、Finalの固定間隔保証は現在の実装基準に含めない。既受理契約には元のTicket、P2予約、期限、資産、責任・反証・精算規則を適用する。T13のPQ-only化・旧経路削除と移行は別の実装工程である。[RFC案の索引](docs/rfc/README.md)・[RFC-0001](docs/rfc/0001-principles-and-governance.md)・[RFC-0020](docs/rfc/0020-devnet-release-and-migration.md)

## ソース統合状況と、残る実装・接続確認

| 優先順 | 項目 | 統合済みのソースと残る判定 |
| --- | --- | --- |
| 1 | **既存隔離P2のT12決済** | 公開T12用KEY06／PLAN6の受付と復元、有限の後続確認Work、I17、POSITION容量のソースを統合済み。旧4相と新8・12・16相の同居、dealer保護枠、通常見積り、旧新policyを再起動・巻戻しで復元する回帰を用意。容量descriptorは既定無効で、1 GiB等は算術候補。実担当・資金・stage・旧Courtを含むnative quoteで成立する容量値を確認し、同一Claimの成熟・MOE3・POSITIONを実受理で追う。I17は明示有効化した場合に一回発行を確認する。 [T12残実装](T12_REMAINING_IMPLEMENTATION.ja.md)・[容量実装](T12_POSITION_CAPACITY_IMPLEMENTATION.ja.md) |
| 2 | **CCU基盤とモデル別target** | [Canonical CCU](consensus/core/src/palw_canonical_ccu_v1.rs)、[経済式](consensus/core/src/palw_minimal_economics_v1.rs)、[自然当選の調整](consensus/core/src/palw_natural_target_v1.rs) を統合済み。通常のBFT提案・採用・モデル登録から認可済みmeter、`W_ref`・`W_max`・係数導出へ繋がるかを確認する。通常CLI・合意受付から計数事実とtarget snapshotを固定し、観測窓・無当選時の処理・上下限・丸めとreorg復元を確定する。 |
| 3 | **両席のCCU照合と局所反証** | [最小検証の役務・証拠型](consensus/core/src/palw_minimal_review_v1.rs) と[選択枝の状態遷移](consensus/core/src/palw_state_v2/minimal_review.rs) を統合済み。RFC-0013 §10.4に対し、正規のG14・GC2 worker、役務署名、Nodeの再計算、通常受付・暫定承認、Court・実回収までを一貫して照合し、接続漏れを修正する。 |
| 4 | **6時間の反証と報酬** | [Court時計と終端](consensus/core/src/palw_state_v2/court6h.rs)、[資料状態](consensus/core/src/palw_state_v2/court6h_material.rs)、[容量予約](consensus/core/src/palw_state_v2/court6h_job_capacity.rs) を統合済み。起点の認証、適時未決の拘束、共有資料とGC、after-reorgの同一判定を確かめる。暫定承認が合意weight・確認Work・ExecCreditへ影響する時点と不成功時の各consumer処理も確定する。 |
| 5 | **無人の連続運転と公開入口** | [workerの状態](consensus/core/src/palw_fast_worker_v1.rs)、[Final間隔の観測](consensus/core/src/palw_fast_worker_v1/final_gap.rs) 等の開発ソースを統合済み。常駐workerから後続Job・ROLE・手数料・確認Work・決済・資料解放まで通常経路を検証し、initial floatの消費と実支払資金の再投入を区別する。公開profile・発効境界は採択と検証を経て設定する。 |

上表の「統合済み」はファイルの統合を示す。通常経路、全対象model、受理済み状態と復元での合格は、実行証跡に基づき判定する。旧P2の容量拡張を理由に最小検証GC2を有効化したり、既存契約の期限・予約・配分を付け替えたりしない。

## 優先する回帰と実証

- **CCUの受付拒否** — 同じ事実に対する正値・過少値・過大値、片側不一致、両席が同じ誤値、総量が一致しても事実が異なる場合、別Claim・別meter世代・別役務の署名流用を確認する。
- **虚偽事実と事後Court** — 虚偽token数・Stop・MoE稼働Expert・認定済みKVの二重計上を局所証拠で裁定する。算術不一致の拒否と、両席が虚偽の入力を承認した事件の帰責・実Slashを別々に記録する。適時申立てが6時間を越えた場合も、責任と資料の保持を4台で照合する。
- **難易度と原資** — 複数モデルで基準CCUとtargetの決定論的導出、境界・上限、0件／複数件、retarget前後の元snapshot、CCU比の整数丸め、発行・決済の上限と保存則を確認する。
- **T12の実証** — 承認範囲内で隔離4台の同じ選択親から見積り、正規SmolLM2のOriginal・G14・GC2・Final・受賞・Ticket一回消費・確認Work・成熟・MOE3・POSITIONを同一Claimで突合する。restart・reorg・pruned／archival IBDと旧義務を照合する。
- **候補固定と公開判定** — 全差分を固定し、明示許可の範囲で型検査・対象回帰・Mac／Linuxビルドをまとめて行う。最終Linuxバイナリで正規T12の履歴再生・更新・復旧、実commitとSHA256、4台の資産と未決責任を確認する。公開配備・Fence発効は別途判定する。
- **後続の無人受入** — 同一候補で24時間144周期、7日1,008周期を記録し、空振り・Final間隔・失敗・手動操作を含めて評価する。実支出可能な資金の再投入と、保持資料・未決責任の上限を確認する。

## 版と証跡

- `84088d18f` に最小検証GC2とモデル別CCU設計、`52e4ae061` に虚偽CCU承認の拒否・反証、`8003df0f8` に自然当選の平均600秒目標とFinal上限の撤回が入っている。これらは `pre` の文書反映。
- `4a8c8821b` は隔離Gen5のPostFinal受付修正、`c792225b9` は公開T12と後続Work、`415b9e126` は容量実装、`c9dfe91db` は最小検証GC2・CCU・無人採掘を含む統合先端。開発ツリーの原資料は `codex/rdc-minimal-ccu-snapshot-20261209` に保存している。
- 完了を報告する際は、候補commit・feature・バイナリdigest、同一選択親、Claim／Ticket／Final／Award／決済のID、経済成熟・POSITION前後、回帰の実行数と結果を [PLANS.md](PLANS.md) に対応付ける。未実施を合格件数に含めない。
