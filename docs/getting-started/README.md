# はじめに — LLMarket coin (LMC) testnet-12 参加ガイド

> [!WARNING]
> **Upgrade on hold / RC6への切替を保留してください。**
> At 08:43 JST on 29 December 2026, all four managed public nodes agreed at selected DAA 37,508 on the previous profile. They passed 37,500 without activating RC6. The two profiles reject each other at this height. Do not start or upgrade with RC6 until a new operator notice. If already on RC6, suspend signing and submissions, preserve the DB and journals, and do not downgrade in place.
>
> 12月29日08:43 JST、管理する公開4台は旧設定のまま選択DAA 37,508に一致しました。RC6の復旧規則はこの4台で発効していません。現在は設定の異なるピアと接続できないため、新規起動と切替を見合わせてください。既にRC6を使用している場合は署名・送信を控え、DB・鍵・署名記録を保全してください。既存DBを旧版で開き直したり削除したりしないでください。

**配布時点の記録です。以下の起動・更新手順は保留中です。**

**初めて参加する方は[配布物の検証とノード起動](run-node.md)から始めてください。** Linux x86-64・glibc 2.39以上ではソースのビルドは不要です。同期確認に鍵、入金、モデルデータは使いません。

| 目的 | 手順 |
| --- | --- |
| 公開網に接続する | [RC6の取得](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-tb1-37500-rc6) → [検証と起動](run-node.md#download) → [同期確認](run-node.md#verify) |
| 旧版から更新する | [更新前の保存と設定確認](run-node.md#upgrade) |
| 起動や同期の問題を解決する | [症状別の確認方法](run-node.md#help) |
| 採掘・検証の準備をする | [ProducerとPanelの条件](mining.md) · [G14とモデルBFTの役割](validator.md) |
| 開発に参加する | [ビルド](build.md) · [テスト](testing.md) · [貢献ガイド](../../CONTRIBUTING.md) |

- 設計状態と公開有効化の境界は [docs/STATUS.md](../STATUS.md) を参照してください。
- 画像・動画生成とモデル改善は [当面無効（mainnet 後へ延期）](../governance/post-mainnet-scope.md) です。
