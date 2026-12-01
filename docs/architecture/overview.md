# LLMarketの構成

設計の正本は[設計原則](../PRINCIPLES.md)、[現行RFC](../rfc/README.md)、[対応ADR](../adr/README.md)。対象ネットワークで実際に通った範囲は、選択親・profile・実行ファイルを特定した[試験記録](../../PLANS.md)で確認する。

| 境界 | 入力と結果 |
| --- | --- |
| モデル採用 | BaseCompatibleと用途別のMAD2決定を検証し、モデルと市場を対応付ける。[RFC-0007](../rfc/0007-bft-model-admission.md) |
| 実行とClaim | Minerが固定されたモデル、入力、数値profileで推論する。FOW1は実行・Readout・四Rootと唯一のTicketを同じ仕事に束縛する。[RFC-0004](../rfc/0004-fow1-execution-and-ticket.md) |
| 乱数とPanel | TB1の用途別の準備・公開条件に従い、受付時に固定した適格集合からproducerを除く1席を選ぶ。Panelが完全再実行して正規のassignmentに署名する。[RFC-0006](../rfc/0006-tb1-randomness-and-release.md)・[RFC-0008](../rfc/0008-g14-panel-and-verification.md) |
| CourtとFinal | 公開資料要求、直接反証、原期限、決定論的裁定を同一claimで追う。Nodeは必要な局所関係を検査する。[RFC-0009](../rfc/0009-court-and-claim-final.md)・[RFC-0011](../rfc/0011-gate-c-and-consensus-credit.md) |
| DAGと決済 | 当選Ticketの一回消費、受賞blockの通常受理と伝播、報酬の包含と決済frontierを照合する。[RFC-0015](../rfc/0015-dag-blocks-and-settlement.md) |
| 市場と責任 | 全モデル係数1.0、モデル別のMOE3市場、8桁POSITION。報酬購入・永久LP・通常売買、Panel/BFT役務、モデル廃止と個人責任で資金源を分ける。[RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md)・[RFC-0016](../rfc/0016-position-market-and-rewards.md)・[RFC-0017](../rfc/0017-model-stop-and-retirement.md) |

画像・動画採掘、モデル改善は延期。MWA1の採否と起動時のprofileは[文書状態](../STATUS.md)で確認する。
