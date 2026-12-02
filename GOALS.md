# 開発目標

## testnet-12 PALW 完成検証

今回の新規採掘登録はRFC-0004の当選候補限定Panelを適用する。実LLMからの元Ticketと同じClaimをG14・Court・Final・PALWブロック・一回消費・MOE3決済まで追跡し、4ノードの同一DAG状態とPOSITION配分・実売買を照合する。旧登録の精算は登録時の規則を維持する。

TB1の新規役務はMiner・Panel・Validatorの共通候補から独立ROLEで選出し、既存担保と役務台帳で管理する。新規の耐量子署名はML-DSA-87に統一し、鍵登録・通信認証・VSS・Ready・releaseの全経路で87の長さと署名domainを確認する。切替後の新規受付、既存義務の終端、選出・公開証明の4ノード一致までを検証する。

[開発目標と完了条件](PALW_TESTNET_GOAL.md)に従い、BMR1 復旧後の実台帳で PALW ブロック、報酬、POSITION 決済と売買を追跡する。

最終配布候補を固定する前に、採用済み条件をコード入口・試験・運用表示と照合する。仕様ごとに現行と互換を分け、実行済み試験と未検証事項を[対応表](docs/devnet/palw-testnet-spec-audit.md)から追跡する。新規ClaimにはG14の適格な一席、公開Court、Final、唯一Ticketを用いる。MAD2定足数、モデル配分、Court容量とepochは独立に確認する。

### 公開Finalへ向けた担当Goal

| 担当 | 完了を示す証跡 |
| --- | --- |
| TB1容量・境界 | 既存Courtを保全する段階別Mass・作業・通信・保存枠と有効化DAAの採択記録、初回profileの識別子 |
| TB1後継計画 | 同じ後継計画・採択profileへの元4席中3席の正規署名と、認可が選択枝で一度だけ受理された記録 |
| 有償FOW1認可 | 登録済みモデルの正規委員会・開示・正式投票、選択枝の有効な採択blockとdescriptor・配分行 |
| 主担当 | 各担当の選択枝・境界・署名対象を照合し、同一有償Claimが公開Courtを経てFinalに達した記録を4ノードで確認 |

## 完了した testnet-12 BMR1 修正の記録

直前の同一実台帳から旧版・修正版で障害ブロックを比較し、正当な旧予約の解放と新予約の厳密な検証、資産保存を実証する。関連経路の回帰、restart・reorg・隔離IBD、複数ノードのcommitment一致を確認する。P4の合格と配備承認を別々に記録する。今回の配備対象は管理下の4ノード。停止前に全台でバイナリを照合し、旧状態を復元できることを確認して協調切替を行う。

Hotfix Pre-release の合格条件は、最終バイナリによる障害ブロック受理、資産と履歴の整合、mainへの反映、4台の同期、同一DAG点のcommitment一致、Court・Producerの実測、公開assetと実行バイナリのSHA256一致とする。

実PALWブロック生成からTicket消費・報酬決済までの全経路検証は後続Goalで実施する。正式Releaseには現行ADR・RFCの正常系・異常系・資産会計の検証を、Mainnet Releaseには外部監査と指摘修正後の最終検証を要する。

## 継続するTestnet公開目標

PALW実装完成、Pruned Node対応、Testnet公開準備を進める。保存すべき台帳と実装・検証順序は [PLANS.md](PLANS.md) に従う。
