# MISAKA RFC — 実装設計

**T13の開発者配分（2027-01-02 正式採択・未発効）**　[開発者確認](0007-bft-model-admission.md#developer-fee)・[売買手数料の内訳](0016-position-market-and-rewards.md#developer-fee)・[署名・表示](0019-clients-rpc-and-diagnostics.md#developer-fee)・[受入条件](0020-devnet-release-and-migration.md#developer-fee)

**T13新規GenesisのTIR単独登録廃止（2027-01-02 正式採択・未発効）**　[HF申請とBFT承認](0007-bft-model-admission.md#hf-bft-only)

**T13新規Genesisのモデル登録担保廃止（2027-01-02 正式採択・未発効）**　[初期収録・BFT追加](0007-bft-model-admission.md#model-registration)・[Job原資・予約](0012-bonds-budgets-and-slashing.md#model-registration)・[初回Finalの判定](0020-devnet-release-and-migration.md#model-registration)

**T13新規GenesisのCourt通信（2027-01-01 正式採択・未発効）**　[P2P取得と公開要求](0010-materials-and-funded-delivery.md#court-p2p)・[局所反証](0009-court-and-claim-final.md#court-p2p)・[一括署名・一括精算](0012-bonds-budgets-and-slashing.md#court-p2p)・[帯域計上](0014-exec-schedule-and-capacity.md#court-p2p)・[受入条件](0020-devnet-release-and-migration.md#court-p2p)

**T13新規Genesisの最小GC2・6時間公開反証（2027-01-01 正式採択・未発効）**　[HFと供給](0010-materials-and-funded-delivery.md#gc2-cache)・[モデル停止](0007-bft-model-admission.md#gc2-cache)・[証拠の回収](0018-storage-pruning-and-ibd.md#gc2-cache)・[帯域](0014-exec-schedule-and-capacity.md#gc2-cache)・[原資](0012-bonds-budgets-and-slashing.md#gc2-cache)・[補填](0016-position-market-and-rewards.md#gc2-cache)・[停止後の義務](0017-model-stop-and-retirement.md#gc2-cache)・[受入条件](0020-devnet-release-and-migration.md#gc2-cache)

[既存の6時間窓とWork確定条件](../rfc/0011-gate-c-and-consensus-credit.md#trace-replay)を維持し、下記の専用Hot・Cold保管は初回対象から除外する。[実装範囲](../maintenance/t13-gc2-6h-scope.md)

全TRACEの常時保存を省く検証資料設計（2027-01-01 正式採択・未発効）　[必要原本](0010-materials-and-funded-delivery.md#trace-replay)・[規範実行](0002-tensor-ir-kernels-and-runtime.md#trace-replay)・[大規模モデル](0007-bft-model-admission.md#trace-replay)・[G14](0008-g14-panel-and-verification.md#trace-replay)・[局所反証](0009-court-and-claim-final.md#trace-replay)・[通常Final](0011-gate-c-and-consensus-credit.md#trace-replay)・[容量予約](0014-exec-schedule-and-capacity.md#trace-replay)・[復元・GC](0018-storage-pruning-and-ibd.md#trace-replay)・[受入条件](0020-devnet-release-and-migration.md#trace-replay)

市場とTB1の共通予定表（2027-01-01 正式採択・未発効）　[制御枠の事前予約](0014-exec-schedule-and-capacity.md#reserved-control-slots)・[担当停止と原期限](0006-tb1-randomness-and-release.md#reserved-control-slots)・[市場併用試験](0020-devnet-release-and-migration.md#reserved-control-slots)

少数参加での自律運転（2027-01-01 正式採択・未発効）　[縮退と再開](0014-exec-schedule-and-capacity.md#low-participation)・[常駐役務](0006-tb1-randomness-and-release.md#low-participation)・[供給](0010-materials-and-funded-delivery.md#low-participation)・[予備拠点](0018-storage-pruning-and-ibd.md#low-participation)・[無収入時の原資](0012-bonds-budgets-and-slashing.md#low-participation)・[BFT枠内の最大2%](0016-position-market-and-rewards.md#low-participation)・[配分計画](0017-model-stop-and-retirement.md#low-participation)・[受入条件](0020-devnet-release-and-migration.md#low-participation)

参加者数に依存しない検証資料の保管（2027-01-01 正式採択・未発効）　[第三者取得](0010-materials-and-funded-delivery.md#claim-material-storage)・[通信予約](0014-exec-schedule-and-capacity.md#claim-material-storage)・[完全保持と長期保管](0018-storage-pruning-and-ibd.md#claim-material-storage)・[参加変動の受入条件](0020-devnet-release-and-migration.md#claim-material-storage)

MainnetのBFT決議はモデル追加と停止に限定します。[PALW自律運転の原則](../PRINCIPLES.md#palw-independence)・[公開前の必須7項目](../rfc/0020-devnet-release-and-migration.md#palw-liveness)・[日程・復旧・Job受付の必須3条件](../rfc/0020-devnet-release-and-migration.md#autonomy-gates)

新規Genesis（2026-12-30 設計採択・未発効）　[初代4席の直接起動と連続Job](0006-tb1-randomness-and-release.md#genesis-service)・[起動時間と交代周期](0014-exec-schedule-and-capacity.md#genesis-service)・[連続Finalと二つの時計](0020-devnet-release-and-migration.md#genesis-service)

新規GenesisのTB1容量（2026-12-31 設計採択・未発効）　[初期権限と保管](0006-tb1-randomness-and-release.md#tb1-capacity)・[選択辺別配分](0014-exec-schedule-and-capacity.md#tb1-capacity)・[同時上場](0016-position-market-and-rewards.md#tb1-capacity)・[原本と復元](0018-storage-pruning-and-ibd.md#tb1-capacity)・[受入検査](0020-devnet-release-and-migration.md#tb1-capacity)

TB1専用搬送（2026-12-30 正式採択・未発効）　[初回の権限と予備担当](0006-tb1-randomness-and-release.md#tb1-control-carriage)・[生成間隔と合意時計](0014-exec-schedule-and-capacity.md#tb1-control-carriage)・[受入条件と発効判断](0020-devnet-release-and-migration.md#tb1-control-carriage)

TB1の委員交代（2026-12-30 設計採択・未発効）　[事前準備と予備順位](../rfc/0006-tb1-randomness-and-release.md#role-candidate-intent)・[前任の条件付き認証](../rfc/0006-tb1-randomness-and-release.md#conditional-handover)・[独立復旧](../rfc/0006-tb1-randomness-and-release.md#independent-recovery)・[判断理由](../adr/0006-threshold-randomness-and-custody.md#tb1-succession)・[受入条件](../rfc/0020-devnet-release-and-migration.md#tb1-succession)

現行の設計仕様は **0001〜0020の20本**です。旧71本文・旧本文の複製・RFC-v1/RFC-v2の別体系はこの配布物に含めません。

**Testnet12の耐量子認可とT13移行の入口（2026-12-14、未発効）：** [RFC-0001 §10・§11：PQ-only認可・BFT暗号更新](0001-principles-and-governance.md)と[RFC-0020 §12.7：T12専用境界・移行前精算と復旧](0020-devnet-release-and-migration.md)。コードの存在、試験、公開発効は別に判定します。

各RFCは数式・形式・状態遷移・制約・受入条件を定めます。背景・選択理由・比較した案は[同じ番号のADR](../adr/README.md)へ置きます。

モデル追加は **BFT YES/NOのみ**です。kernel解析・lowering・互換検査は実行準備であり、承認を代替しません。個別claimのG14 Panelと公開Courtは維持します。

共通ランタイム・独自実装の責任はRFC-0002、採用後のモデル別ルール追加はRFC-0007を正本とします。独自実装を禁止せず、客観的な規範違反は元契約で裁きます。計算省略経路に対する追加ルールは、新しい実行契約としてEXEC乱数公開前に固定します。

| 現行番号 | 設計の範囲 |
| --- | --- |
| RFC-0001 | [設計原則・Testnet12耐量子認可・BFT暗号更新](0001-principles-and-governance.md) |
| RFC-0002 | [共通PALWランタイム・実行契約・独自実装の責任](0002-tensor-ir-kernels-and-runtime.md) |
| RFC-0003 | [Job・tokenizer・決定論的生成](0003-jobs-tokenizers-and-generation.md) |
| RFC-0004 | [FOW1実行・Readout・Ticket・仕事の一回性](0004-fow1-execution-and-ticket.md) |
| RFC-0005 | [QF1：Qwen3の具体的実行・Readout](0005-qf1-qwen3-execution-profile.md) |
| RFC-0006 | [TB1：用途別乱数・公開・復元](0006-tb1-randomness-and-release.md) |
| RFC-0007 | [BFTによるモデル採用・モデル別実行ルール更新](0007-bft-model-admission.md) |
| RFC-0008 | [G14 Panel・完全再実行・肯定承認](0008-g14-panel-and-verification.md) |
| RFC-0009 | [Court・単独反証・claim Final](0009-court-and-claim-final.md) |
| RFC-0010 | [モデル資料・共有供給・有限資金契約](0010-materials-and-funded-delivery.md) |
| RFC-0011 | [G14・公開Courtによる合意credit](0011-gate-c-and-consensus-credit.md) |
| RFC-0012 | [用途別bond・予算・Court slash](0012-bonds-budgets-and-slashing.md) |
| RFC-0013 | [MWA1：モデル別仕事量・報酬原資](0013-model-work-accounting.md) |
| RFC-0014 | [EXEC credit・schedule・共通容量・難易度](0014-exec-schedule-and-capacity.md) ・ [T13の時計分離](0014-exec-schedule-and-capacity.md#t13-clock-separation) |
| RFC-0015 | [DAG・PALWブロック・台帳決済](0015-dag-blocks-and-settlement.md) |
| RFC-0016 | [LLMmodel NFT市場（LLMarket）のMOE3・POSITION売買・報酬・永久流動性](0016-position-market-and-rewards.md) |
| RFC-0017 | [モデル停止・解除・BMR1恒久廃止](0017-model-stop-and-retirement.md) |
| RFC-0018 | [状態保存・pruning・IBD](0018-storage-pruning-and-ibd.md) |
| RFC-0019 | [Studio・Miner・RPC・原因診断](0019-clients-rpc-and-diagnostics.md) |
| RFC-0020 | [Testnet12 PQ発効・安定確認・Testnet13移行と旧経路整理](0020-devnet-release-and-migration.md) |

## 最小検証GC2とCCUの設計

[最小検証GC2](0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)はG14・独立Gate C各1席、6時間の公開反証、600秒の開始周期と平均600秒に1件の自然当選を用いる。[RFC-0013 §10](0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬)に、モデル別targetとJob毎のCCU比による報酬原資を定める。公開profileは未発効。

## Mainnet P2 v4（採択・公開未発効）

- [MDC-24の経済条件](0016-position-market-and-rewards.md#mdc24-mainnet-v4)・[個別Courtの40/60発効点](0017-model-stop-and-retirement.md#finder40-mainnet-v4)

## レビュー中の横断RFC変更提案

- [低活動時の報酬成熟](0015-dag-blocks-and-settlement.md#low-activity-settlement)、[初回配賦](0012-bonds-budgets-and-slashing.md#initial-allocation)、[受入試験](0020-devnet-release-and-migration.md#reward-allocation-tests)（提案・未発効）

- TB1の[日程・時計・世代交代](0006-tb1-randomness-and-release.md#tb1-generation-clock)、[初回起動・停止後の自律復旧](0006-tb1-randomness-and-release.md#tb1-autonomous-recovery)、[署名済み取引の共通管理](0019-clients-rpc-and-diagnostics.md#signed-action-recovery)、[受入試験](0020-devnet-release-and-migration.md#tb1-recovery-tests)（構造採択・公開未発効）

- [Ticket・Finalの最大間隔600秒とCourt資料の6時間上限](proposals/RFC-600s-Final-Court6h.ja.md)
- [通常経路で無人循環する採掘ネットワーク](proposals/RFC-Autonomous-Mining-Network.ja.md)

600秒と無人循環の両案は提案時点の資料です。9分周期、最大target、Final間隔の固定保証は提案上の条件です。現在の設計は上記の最小検証GC2と該当する番号付きRFCを参照してください。

[公開T12のGC2共有calendar V2](0014-exec-schedule-and-capacity.md#public-t12-calendar-v2)と[導入・復元条件](0020-devnet-release-and-migration.md#public-t12-calendar-v2-adoption)は2026-12-10採択。公開容量の実値・発効は未設定です。

設計採択、実装完了、試験成功、公開有効化は別です。MWA1（RFC-0013）と新しい認証state map（RFC-0018の提案節）は提案のままです。

[設計原則](../PRINCIPLES.md) · [旧参照の対応表](MAPPING.md) · [文書検査](../maintenance/README.md)
