# T13 最小検証GC2の実装範囲

2027-01-01。初回構成は[6時間の公開反証](../rfc/0009-court-and-claim-final.md#最小検証gc2の6時間公開反証)を維持する。反証期間の延長案と分散保管担当への旧Goalは撤回した。終了済みの専用作業枝を復元・統合する指示はない。

- **既存経路を使う。** 実供給開始の合意時刻を T とし、申立受付は [T, T + 21,600,000 ms) とする。適時の未決事件と未履行義務は解決まで保護する。[Workの確定](../rfc/0011-gate-c-and-consensus-credit.md#trace-replay)、後続確認、成熟、支払の条件は従来どおり。期間延長用の新しい契約版、暫定Workの追加集計、満了索引、市場上限の拡張を要求しない。
- **取得と保全。** [HFの固定版と共有キャッシュ](../rfc/0010-materials-and-funded-delivery.md#gc2-cache)、配布元削除時の正規BFT停止、[裁定済みの不要資料の回収](../rfc/0018-storage-pruning-and-ibd.md#gc2-cache)を維持する。専用Hot・Cold、分割保管・自動修復の新規開発は再開しない。旧契約と履歴互換は保全する。
- **Court通信。** [P0の直接取得・正常取得の全体配信除外・局所反証とP1の一括署名・一括精算・係争時の公開要求](../rfc/0010-materials-and-funded-delivery.md#court-p2p)を適用する。[配信範囲と精算の受入条件](../rfc/0020-devnet-release-and-migration.md#court-p2p)で確認する。
- **検証。** [受入条件](../rfc/0020-devnet-release-and-migration.md#gc2-cache)に従い、実供給開始、6時間の境界、適時の係争、再編・復元、実際の決済を分けて確認する。承認済み12時間の会期、全46行とTB1追加6群を維持する。実装・実測・公開可否は別に判定する。
