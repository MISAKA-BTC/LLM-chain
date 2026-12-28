# testnet-12 の Producer・Panel 参加条件

> [!WARNING]
> **Upgrade on hold / RC6への切替を保留してください。**
> At 08:43 JST on 29 December 2026, all four managed public nodes agreed at selected DAA 37,508 on the previous profile. They passed 37,500 without activating RC6. The two profiles reject each other at this height. Do not start or upgrade with RC6 until a new operator notice. If already on RC6, suspend signing and submissions, preserve the DB and journals, and do not downgrade in place.
>
> 12月29日08:43 JST、管理する公開4台は旧設定のまま選択DAA 37,508に一致しました。RC6の復旧規則はこの4台で発効していません。現在は設定の異なるピアと接続できないため、新規起動と切替を見合わせてください。既にRC6を使用している場合は署名・送信を控え、DB・鍵・署名記録を保全してください。既存DBを旧版で開き直したり削除したりしないでください。

**配布時点の記録です。以下の起動・更新手順は保留中です。**

**2026年12月28日23:07 JSTの公開状況**　SmolLM2-1.7Bの採掘認可と必要額を上回る報酬枠を確認しました。枠は未予約です。TB1の後継役務の認証期限が切れ、復旧用のRC6を配布しています。公開4台は旧版で、RC6の発効、役務の再開、有償Job、Claim、G14完全再実行、Finalは未確認です。参加者の再登録や送金は不要です。

[ノードの同期確認](run-node.md#verify)まではウォレットや担保を用意せずに進められます。宣言ファイルには推論用のモデル本体は含まれません。採掘の受付状況は[更新記録](../operations/releases/release-notes-pending.md)で確認してください。

## 採掘開始前に確認すること

1. 配布版または対応するソース版を使い、ネットワーク・genesis・スケジュールとノードの同期を確認する。[ノード接続](run-node.md) · [ソースからのビルド](build.md)
2. 登録済みの model/class、artifact root、選択枝の採用・停止状態、当該epochの配分枠を確認する。新規モデル採用はBFT決定が必要で、全モデルの係数は1.0。登録済みartifactを準備席や配分不足のために再登録しない。[モデル採用](../rfc/0007-bft-model-admission.md) · [全モデルの市場・配分](../rfc/0016-position-market-and-rewards.md)
3. Producerの採掘bondと、Panelの検証bond・割当・既存責任・手数料入力を対象profileで確認する。新規G14はproducerを除いた適格集合から1席を選ぶ。席の準備数、選出、署名済みの完全再実行はそれぞれ別に確認する。[TB1](../rfc/0006-tb1-randomness-and-release.md) · [G14](../rfc/0008-g14-panel-and-verification.md) · [担保予算](../rfc/0012-bonds-budgets-and-slashing.md)
4. 同じclaimについて資料義務、異議期限、Court終端、成功Finalを選択枝で確認する。旧契約の独立Gate Cは元の署名・期限・未決責任に限り維持する。[Court](../rfc/0009-court-and-claim-final.md) · [合意credit](../rfc/0011-gate-c-and-consensus-credit.md)
5. Ticket当選、実ブロック、他ノード受理、一回消費、役務報酬の決済IDを追跡する。公開有効化と実証状況は対象commitとネットワークの記録で確認する。[DAG・決済](../rfc/0015-dag-blocks-and-settlement.md) · [仕様・実装の照合](../devnet/palw-testnet-spec-audit.md)

## 採掘報酬の受け取り

新規の [MOE3 契約](../rfc/0016-position-market-and-rewards.md)では、Miner は採掘対象モデルの **POSITION** を受け取ります。受賞時に原資を拘束し、適用される反証期間・Court・後続確認などの経済成熟条件を満たし、市場購入が成立した後に、モデルと受取人を特定して残高に加算します。既存の POSITION 保有者への一律配当はありません。fence 通過や Final だけでは支出可能になりません。旧契約は元の決済条件に従います。

| 原資の名目割合 | 用途 |
| --- | --- |
| 50% と通貨の丸め残額 | Miner 等に渡す POSITION の購入 |
| 20% | 流動性プール用の POSITION 購入 |
| 20% | 流動性プールの LMC 側 |
| 各 5% | Panel と BFT の役務枠 |

段階的な移行で予定している Minimal GC2 版2では、支払いの時点が異なります。6時間の公開反証期間が終わっても、未決の Court や必要な後続確認が残る間は報酬を発行しません。Panel 枠からは元の支払者が支払った対象役務料を枠内で精算し、余りは発行しません。この版は公開網で未発効です。

50% は購入予算です。獲得数量は約定条件で決まり、売却時の LMC 額は保証されません。市場購入が成立しなくても Miner 分が自動的に LMC 支払いに切り替わることはありません。公開網での実配分の確認状況は[更新記録](../operations/releases/release-notes-pending.md)を参照してください。

旧リリースの起動例・担保額・fenceは[当時の参加記録](../operations/mining/testnet12-join-mining.md)にある。
