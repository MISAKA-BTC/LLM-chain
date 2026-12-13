# testnet-12 の Producer・Panel 参加条件

[公開版の適用状況](../operations/releases/release-notes-pending.md)を先に確認してください。12月13日の公開4台では初回復旧とMAD2委員登録が未成立です。以下は参加条件です。現在の役務受付や受賞を保証しません。

1. 対象リビジョンを固定してビルドし、ネットワーク・genesis・スケジュールとノードの同期を確認する。[ビルド](build.md) · [ノード接続](run-node.md)
2. 登録済みの model/class、artifact root、選択枝の採用・停止状態、当該epochの配分枠を確認する。新規モデル採用はBFT決定が必要で、全モデルの係数は1.0。登録済みartifactを準備席や配分不足のために再登録しない。[モデル採用](../rfc/0007-bft-model-admission.md) · [全モデルの市場・配分](../rfc/0016-position-market-and-rewards.md)
3. Producerの採掘bondと、Panelの検証bond・割当・既存責任・手数料入力を対象profileで確認する。新規G14はproducerを除いた適格集合から1席を選ぶ。席の準備数、選出、署名済みの完全再実行はそれぞれ別に確認する。[TB1](../rfc/0006-tb1-randomness-and-release.md) · [G14](../rfc/0008-g14-panel-and-verification.md) · [担保予算](../rfc/0012-bonds-budgets-and-slashing.md)
4. 同じclaimについて資料義務、異議期限、Court終端、成功Finalを選択枝で確認する。旧契約の独立Gate Cは元の署名・期限・未決責任に限り維持する。[Court](../rfc/0009-court-and-claim-final.md) · [合意credit](../rfc/0011-gate-c-and-consensus-credit.md)
5. Ticket当選、実ブロック、他ノード受理、一回消費、役務報酬の決済IDを追跡する。公開有効化と実証状況は対象commitとネットワークの記録で確認する。[DAG・決済](../rfc/0015-dag-blocks-and-settlement.md) · [仕様・実装の照合](../devnet/palw-testnet-spec-audit.md)

旧リリースの起動例・担保額・fenceは[当時の参加記録](../operations/mining/testnet12-join-mining.md)にある。
