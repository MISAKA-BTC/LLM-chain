# Codex② 追加Goal　T13 独立復旧と外部履行の現在状態を③へ渡す

T13新規Genesisを対象に、[③の操作別受入表](t13-client-execution-contracts.md)の「0019/認可/独立復旧、0001」「0019/外部履行/現在照合」の2件について、採択済み契約の範囲で、選択履歴と認証済み原本から現在状態を再照合し、③が使える照会経路を完成させる。回帰コード、静的確認、引継ぎ、ローカルコミットまで行う。

## 分岐と分担

- 基準は /Users/wata/.codex/worktrees/llmarket-t13-integrated/LLMarket の codex/t13-integrated。開始時に本書と実装 b79cebac06 を含むHEADを固定する。専用worktree llmarket-t13-client-evidence/LLMarket、専用ブランチ codex/t13-client-evidence を使う。同名の作業がある場合は内容を確認し、既存差分を保全する。[復旧の引継ぎ](t13-recovery-closure-handoff.md)の63ca6b3ba3までは取込済み。T12移行なし。
- ②は履歴照会・台帳照合・SDKの照会部と回帰を担当する。③が先行できるよう、最初に入力、結果型、未確認理由、世代の破棄条件、正常と保留の合成例を専用の引継ぎ文書に固定する。型だけで終えず、実供給元から呼出可能な入口までつなぐ。
- ③はCLI・Wallet・WASM・Studio、登録・事前原資、モデル別規則、注文途中明細の利用、切断時の破棄・再取得と表示を担当する。①は選択ログの独立認証、注文途中明細の供給、共通台帳と最終統合を担当する。②は共有ファイルへの変更を必要最小限にし、③の作業ツリー、全体集計と③の受入表は編集しない。

## 1　独立復旧の状態と後継支出

[RFC-0001](../rfc/0001-principles-and-governance.md)、[隔離復旧手順](t13-recovery-isolated-host.md)と[既存照会](../../consensus/src/model/stores/isolated_recovery_v2/notice.rs)を照合する。OwnerHistory、OwnerRead、SuccessorReceipt と既存の通知を再利用する。

- 網・Genesis、選択世代、tip、native root、DAA、owner、元契約と世代を固定し、申請、停止、取消、失効、確定、後継支出を原期限・nonce・費用とともに同じ選択状態から読み直す。照会後も世代を確認する。同じtipへ戻った場合も旧応答を採用しない。
- 通知は再読の手掛かりに限る。通知単独で支出権を認めない。元の受理順、支払原本や親が不足すれば、理由と再取得条件を返す。再編で撤回された後継支出を現行の権限や合計へ残さない。再起動、Archival再生、Pruned IBD後も同じ判定を使う。
- 通常Falconと隔離V2の受付境界を維持する。隔離専用の通知・原本を一般公開しない。未採択の公開搬送や後継登録権限を新設しない。

## 2　外部履行の現在照合

[RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)と[RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md)を参照する。[review_recorded_delivery](../../misaka/palw/sdk/src/external_fulfillment/native.rs)、GuardedLedger、[隔離P2の供給元](../../misaka/palw/sdk/src/external_fulfillment/isolated.rs)を再利用する。

- 元の依頼ID、提供者契約、sourceとintentの受理位置、保護点、予約と現在の公開世代を固定する。同じ依頼への認証済み提供者照会と保存受領を照合し、応答・保存後に世代を再確認する。照会入口に配送・署名・送金機能を渡さない。
- 現在確認済み、確定的な受領なし、応答不明、元資料不足、保全停止を区別する。通信失敗を受領なしに変換しない。旧受領だけで再送・停止解除・支払確定を許さない。矛盾時は既存journalと停止理由を保持する。
- 隔離P2の対応範囲を維持する。実提供者や独立認証が未接続なら不足する供給元、担当、再開条件を明記する。模擬応答による完了扱いを禁止する。

## 完了条件

1. 正常、期限境界、取消・撤回、同じtipへの再編、別網・別owner・別依頼、照会中の世代変更、原本欠落、再起動・両IBD、応答消失・受領矛盾・二重送信防止の回帰を該当経路に追加する。既存回帰との重複を避ける。
2. docs/maintenance/t13-client-evidence-handoff.md に各IDの根拠節、実装入口、実際の呼出元、保存・復元、③の接続例、回帰名、未接続先を記録する。②の供給、③の利用、実動合格、公開発効を別判定とし、②の復旧台帳78件と重複加算しない。
3. AGENTS.md に従い独立作業を子エージェントと並行し、GPT APIは公開可能な合成例で利用する。送信前後のハッシュ、使用量、採否、利用不能時の理由を記録する。構文・差分・呼出元と①③との仮マージを静的確認し、基点、実装末尾、引継ぎ末尾を報告する。
4. 型検査、ビルド、試験実行、実DB、鍵生成・署名、資金操作、公開発効、配備、実マージ・pushは行わない。REVIEW_HOLDを維持する。次回隔離試験には[全46項目](../devnet/verification-46.md)を同一会期で引き継ぐ。特にA13、B08、D07と対象の決済・クライアント項目に再開条件を残す。
