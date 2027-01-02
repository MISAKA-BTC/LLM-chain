# ADR — 設計を選んだ理由

**T13の開発者配分（2027-01-02 正式採択・未発効）**　[開発者確認](0007-bft-only-model-admission.md#developer-fee)・[売買手数料の内訳](0016-position-economics-and-permanent-liquidity.md#developer-fee)・[署名・表示](0019-clients-and-cause-preserving-diagnostics.md#developer-fee)・[受入条件](0020-devnet-activation-and-document-governance.md#developer-fee)

**T13新規GenesisのTIR単独登録廃止（2027-01-02 正式採択・未発効）**　[HF申請とBFT承認](0007-bft-only-model-admission.md#hf-bft-only)

**T13新規Genesisのモデル登録担保廃止（2027-01-02 正式採択・未発効）**　[初期収録・BFT追加](0007-bft-only-model-admission.md#model-registration)・[Job原資・予約](0012-role-bonds-budgets-and-slashing.md#model-registration)・[初回Finalの判定](0020-devnet-activation-and-document-governance.md#model-registration)

**T13新規GenesisのCourt通信（2027-01-01 正式採択・未発効）**　[P2P取得と公開要求](0010-public-materials-and-funded-service.md#court-p2p)・[局所反証](0009-bounded-court-and-verification-gated-final.md#court-p2p)・[一括署名・一括精算](0012-role-bonds-budgets-and-slashing.md#court-p2p)・[帯域計上](0014-exec-capacity-and-consensus-clock.md#court-p2p)・[受入条件](0020-devnet-activation-and-document-governance.md#court-p2p)

**T13新規Genesisの最小GC2・6時間公開反証（2027-01-01 正式採択・未発効）**　[HFと供給](0010-public-materials-and-funded-service.md#gc2-cache)・[モデル停止](0007-bft-only-model-admission.md#gc2-cache)・[証拠の回収](0018-bounded-storage-pruning-and-ibd.md#gc2-cache)・[帯域](0014-exec-capacity-and-consensus-clock.md#gc2-cache)・[原資](0012-role-bonds-budgets-and-slashing.md#gc2-cache)・[補填](0016-position-economics-and-permanent-liquidity.md#gc2-cache)・[停止後の義務](0017-model-control-and-retirement.md#gc2-cache)・[受入条件](0020-devnet-activation-and-document-governance.md#gc2-cache)

[既存の6時間窓とWork確定条件](../rfc/0011-gate-c-and-consensus-credit.md#trace-replay)を維持し、下記の専用Hot・Cold保管は初回対象から除外する。[実装範囲](../maintenance/t13-gc2-6h-scope.md)

全TRACEの常時保存を省く検証資料設計（2027-01-01 正式採択・未発効）　[必要原本](0010-public-materials-and-funded-service.md#trace-replay)・[規範実行](0002-deterministic-kernels-and-runtime.md#trace-replay)・[大規模モデル](0007-bft-only-model-admission.md#trace-replay)・[G14](0008-one-panel-independent-reexecution.md#trace-replay)・[局所反証](0009-bounded-court-and-verification-gated-final.md#trace-replay)・[通常Final](0011-independent-gate-c-certification.md#trace-replay)・[容量予約](0014-exec-capacity-and-consensus-clock.md#trace-replay)・[復元・GC](0018-bounded-storage-pruning-and-ibd.md#trace-replay)・[受入条件](0020-devnet-activation-and-document-governance.md#trace-replay)

市場とTB1の共通予定表（2027-01-01 正式採択・未発効）　[制御枠の事前予約](0014-exec-capacity-and-consensus-clock.md#reserved-control-slots)・[担当停止と原期限](0006-threshold-randomness-and-custody.md#reserved-control-slots)・[市場併用試験](0020-devnet-activation-and-document-governance.md#reserved-control-slots)

少数参加での自律運転（2027-01-01 正式採択・未発効）　[縮退と再開](0014-exec-capacity-and-consensus-clock.md#low-participation)・[常駐役務](0006-threshold-randomness-and-custody.md#low-participation)・[供給](0010-public-materials-and-funded-service.md#low-participation)・[予備拠点](0018-bounded-storage-pruning-and-ibd.md#low-participation)・[無収入時の原資](0012-role-bonds-budgets-and-slashing.md#low-participation)・[BFT枠内の最大2%](0016-position-economics-and-permanent-liquidity.md#low-participation)・[配分計画](0017-model-control-and-retirement.md#low-participation)・[受入条件](0020-devnet-activation-and-document-governance.md#low-participation)

参加者数に依存しない検証資料の保管（2027-01-01 正式採択・未発効）　[第三者取得](0010-public-materials-and-funded-service.md#claim-material-storage)・[通信予約](0014-exec-capacity-and-consensus-clock.md#claim-material-storage)・[完全保持と長期保管](0018-bounded-storage-pruning-and-ibd.md#claim-material-storage)・[参加変動の受入条件](0020-devnet-activation-and-document-governance.md#claim-material-storage)

MainnetのBFT決議はモデル追加と停止に限定します。[PALW自律運転の原則](../PRINCIPLES.md#palw-independence)・[公開前の必須7項目](../rfc/0020-devnet-release-and-migration.md#palw-liveness)・[日程・復旧・Job受付の必須3条件](../rfc/0020-devnet-release-and-migration.md#autonomy-gates)

新規Genesis（2026-12-30 設計採択・未発効）　[初代4席の直接起動と連続Job](0006-threshold-randomness-and-custody.md#genesis-service)・[起動時間と交代周期](0014-exec-capacity-and-consensus-clock.md#genesis-service)・[連続Finalと二つの時計](0020-devnet-activation-and-document-governance.md#genesis-service)

新規GenesisのTB1容量（2026-12-31 設計採択・未発効）　[初期権限と保管](0006-threshold-randomness-and-custody.md#tb1-capacity)・[選択辺別配分](0014-exec-capacity-and-consensus-clock.md#tb1-capacity)・[同時上場](0016-position-economics-and-permanent-liquidity.md#tb1-capacity)・[原本と復元](0018-bounded-storage-pruning-and-ibd.md#tb1-capacity)・[受入検査](0020-devnet-activation-and-document-governance.md#tb1-capacity)

TB1専用搬送（2026-12-30 正式採択・未発効）　[初回の権限と予備担当](0006-threshold-randomness-and-custody.md#tb1-control-carriage)・[生成間隔と合意時計](0014-exec-capacity-and-consensus-clock.md#tb1-control-carriage)・[受入条件と発効判断](0020-devnet-activation-and-document-governance.md#tb1-control-carriage)

TB1の委員交代（2026-12-30 設計採択・未発効）　[事前準備と予備順位](../rfc/0006-tb1-randomness-and-release.md#role-candidate-intent)・[前任の条件付き認証](../rfc/0006-tb1-randomness-and-release.md#conditional-handover)・[独立復旧](../rfc/0006-tb1-randomness-and-release.md#independent-recovery)・[判断理由](../adr/0006-threshold-randomness-and-custody.md#tb1-succession)・[受入条件](../rfc/0020-devnet-release-and-migration.md#tb1-succession)

[総合入口](../README.md) · [番号順](INDEX.md) · [分野別](TOPICS.md) · [旧参照対応](MAPPING.md) · [RFC](../rfc/README.md)

ADRは背景、決定、判断理由、比較した選択肢、帰結を記す。実装上の正本は同じ番号のRFCであり、数式・データ形式・状態遷移・検査条件をADRへ重複記載しない。

共通ランタイムを基準に独自実装の責任を定める理由はADR-0002、採用後のルール更新を将来候補とする理由はADR-0007へ集約します。

20本に統合し、旧235本の本文は削除する。旧本文のarchive、履歴コピー、v1/v2別体系は作らない。対応表は過去の参照の読み替えに限る。提案は提案のまま残し、文書整理によって採択・有効化されたものと扱わない。

| 判断理由 | 対応仕様 |
| --- | --- |
| [ADR-0001 設計原則・暗号基盤・権限境界](0001-principles-and-authority.md) | [RFC-0001](../rfc/0001-principles-and-governance.md) |
| [ADR-0002 共通PALWランタイムと独自実装の責任](0002-deterministic-kernels-and-runtime.md) | [RFC-0002](../rfc/0002-tensor-ir-kernels-and-runtime.md) |
| [ADR-0003 Job・tokenizer・生成契約](0003-jobs-and-tokenizer-contract.md) | [RFC-0003](../rfc/0003-jobs-tokenizers-and-generation.md) |
| [ADR-0004 実行依存Ticket・仕事の一回性](0004-execution-bound-ticket-and-work-identity.md) | [RFC-0004](../rfc/0004-fow1-execution-and-ticket.md) |
| [ADR-0005 Qwen3の整数実行・37-vector Readout](0005-qwen3-execution-and-readout.md) | [RFC-0005](../rfc/0005-qf1-qwen3-execution-profile.md) |
| [ADR-0006 閾値乱数・公開規則・custody](0006-threshold-randomness-and-custody.md) | [RFC-0006](../rfc/0006-tb1-randomness-and-release.md) |
| [ADR-0007 BFTによるモデル採用と後続ルール更新](0007-bft-only-model-admission.md) | [RFC-0007](../rfc/0007-bft-model-admission.md) |
| [ADR-0008 G14の1席Panel・独立完全再実行](0008-one-panel-independent-reexecution.md) | [RFC-0008](../rfc/0008-g14-panel-and-verification.md) |
| [ADR-0009 有界Court・反証優先・検証先行Final](0009-bounded-court-and-verification-gated-final.md) | [RFC-0009](../rfc/0009-court-and-claim-final.md) |
| [ADR-0010 公開資料・有限原資・供給者契約](0010-public-materials-and-funded-service.md) | [RFC-0010](../rfc/0010-materials-and-funded-delivery.md) |
| [ADR-0011 G14・公開Courtによる合意credit](0011-independent-gate-c-certification.md) | [RFC-0011](../rfc/0011-gate-c-and-consensus-credit.md) |
| [ADR-0012 用途別bond・予算予約・個別slash](0012-role-bonds-budgets-and-slashing.md) | [RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md) |
| [ADR-0013 モデル別仕事量・報酬・EXECの接続](0013-model-work-accounting.md) | [RFC-0013](../rfc/0013-model-work-accounting.md) |
| [ADR-0014 EXEC・共通容量・難易度・合意時計](0014-exec-capacity-and-consensus-clock.md) | [RFC-0014](../rfc/0014-exec-schedule-and-capacity.md) ・ [T13の時計分離](0014-exec-capacity-and-consensus-clock.md#t13-clock-separation) |
| [ADR-0015 DAG・受賞ブロック・台帳決済](0015-dag-awards-and-settlement.md) | [RFC-0015](../rfc/0015-dag-blocks-and-settlement.md) |
| [ADR-0016 MOE3のPOSITION経済・永久流動性](0016-position-economics-and-permanent-liquidity.md) | [RFC-0016](../rfc/0016-position-market-and-rewards.md) |
| [ADR-0017 モデル停止・解除・恒久廃止](0017-model-control-and-retirement.md) | [RFC-0017](../rfc/0017-model-stop-and-retirement.md) |
| [ADR-0018 有界保存・pruning・IBD](0018-bounded-storage-pruning-and-ibd.md) | [RFC-0018](../rfc/0018-storage-pruning-and-ibd.md) |
| [ADR-0019 クライアント・RPC・原因保持](0019-clients-and-cause-preserving-diagnostics.md) | [RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md) |
| [ADR-0020 devnet・公開有効化・文書管理](0020-devnet-activation-and-document-governance.md) | [RFC-0020](../rfc/0020-devnet-release-and-migration.md) |
