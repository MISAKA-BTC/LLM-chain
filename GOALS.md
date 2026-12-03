# 開発目標

## 耐量子性の修正・アドレス導出の固定（2026-12-03）

ユーザー指定のEVM預入LMCに対するECDSAアカウント署名を例外として、native送金、モデルBFT、Miner/Panel/Court、UTXO commitment、ウォレット新規生成、TB1の対象実装を修正する。**既存の鍵・アドレス導出、domain、network/account/change/indexの符号化、payload、version、prefix、address codecを一切変更しない。** 既存12語からの復元も同じ鍵・アドレスを返す。

既存UTXO履歴を検証可能なまま、完全な要素をSHAKE256へ入力する版付きcommitmentと全UTXO再計算による切替を実装する。旧状態と新状態を混合せず、restart、reorg、pruning importにも同じ発効判定を適用する。新規ウォレットは256-bitの元エントロピーを必要とする。TB1の実suiteとRFCを一致させ、不正署名・不正定足数・通信の再利用を検査する。

合格証跡は変更前から独立に得た固定値、アドレス非変更の比較、実行したテストとビルドの結果、既存DB/履歴の互換条件とする。公開activationは設定しない。稼働ノードの操作・配備・公開はこのソース修正に含まれない。TB1の量子・適応・並行sessionを含む合成評価やLtHash構成全体の量子安全性を、部品変更や単体試験だけで証明済みと表示しない。

## testnet-12 BMR1修正

直前の同一実台帳から旧版・修正版で障害ブロックを比較し、正当な旧予約の解放と新予約の厳密な検証、資産保存を実証する。関連経路の回帰、restart・reorg・隔離IBD、複数ノードのcommitment一致を確認する。P4の合格と配備承認を別々に記録する。今回の配備対象は管理下の4ノード。停止前に全台でバイナリを照合し、旧状態を復元できることを確認して協調切替を行う。

Hotfix Pre-release の合格条件は、最終バイナリによる障害ブロック受理、資産と履歴の整合、mainへの反映、4台の同期、同一DAG点のcommitment一致、Court・Producerの実測、公開assetと実行バイナリのSHA256一致とする。

実PALWブロック生成からTicket消費・報酬決済までの全経路検証は後続Goalで実施する。正式Releaseには現行ADR・RFCの正常系・異常系・資産会計の検証を、Mainnet Releaseには外部監査と指摘修正後の最終検証を要する。

## 既存のTestnet公開目標

PALW実装完成、Pruned Node対応、Testnet公開準備を進める。保存すべき台帳と実装・検証順序は [PLANS.md](PLANS.md) に従う。
