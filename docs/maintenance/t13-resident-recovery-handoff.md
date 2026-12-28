# T13 常駐支払の共有予約と復旧　Codex②

基点は codex/t13-integrated の a450582c8f895d425b3190c9a8d2f35f25f5eb1e。3f6d0659c9 を含む。専用ブランチ codex/t13-resident-recovery。実装前の分担を以下に固定する。

| 担当 | 変更先 | 照合範囲 |
| --- | --- | --- |
| 主担当 | kaspad/src/palw_tb1_holder/fee_scope/debits、successor_exchange/funding/autonomy_policy、minimal_payment、必要な通常接続、PLANS.mdと本文 | 支払原本と共有予約間の中断復旧、認可と支払の再照合、統合 |
| wallet | wallet/input-reservations/src/shared と必要な同crateの接続 | 共有台帳の移行境界、列挙、固定、排他と加入検査 |
| cli | misaka/apps/cli/src/paid_submission/grant_book の加入処理だけ | 通常・最小レビュー原本の加入前検査、対象の固定 |
| signing | successor_exchange/funding/action_journal とその配下 | 署名中断、送信結果不明と再開条件 |

[担当仕様](t13-resident-reservations-goal.md) に従い、実動と公開操作は行わない。各担当が構文・差分を確認し、回帰定義とともにローカルに記録する。
