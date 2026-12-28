# Codex②　RFC-0001・0018　T13復旧履歴の保全と同期後の権限判定

## Goal

T13の同一Genesis内で、通常のFalcon口座と独立復旧の履歴を、選択枝の変更、停止・再起動、Archival再生、Pruned IBDを経ても元契約どおりに復元し、後継の権限、残高、未決義務、専用nonceと費用を一貫して再判定できるよう実装する。採択済みの保存・再生・照合をノードの通常経路へ接続する。認証済みの原本が揃わない場合は復元を保留し、必要な履歴を取得して中断地点から再開できるようにする。実装、回帰コード、静的確認、引継ぎ文書、専用ブランチへのローカルコミットまで完了する。

## 作業開始

- 統合元 `/Users/wata/.codex/worktrees/llmarket-t13-integrated/LLMarket` の `codex/t13-integrated`。基準 `7f4ecb9d43bb16ed07e933a3a62054105abaad2e` は②の `a3e6413d8f`、③の `32c9bff7c5`、④の `62be74fcbe` を含む。最新のコミット済み統合HEADと祖先関係を確認し、分岐元40桁を記録する。旧ブランチ上で続行しない。
- 専用worktree `/Users/wata/.codex/worktrees/llmarket-t13-recovery-history/LLMarket`、ブランチ `codex/t13-recovery-history`。既存の場合はHEAD、差分、使用者を照合する。他担当・旧worktree・統合先の変更とステージを保全する。
- [前回引継ぎ](t13-asset-recovery-handoff.md)、[Pruned復元](t13-gc2-recovery-48.md)、[原則](../PRINCIPLES.md)、[RFC-0001 §§10.5、11.5.1、11.6、11.8](../rfc/0001-principles-and-governance.md)・[ADR-0001](../adr/0001-principles-and-authority.md)、[RFC-0018](../rfc/0018-storage-pruning-and-ibd.md)・[ADR-0018](../adr/0018-bounded-storage-pruning-and-ibd.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md)の採択条件を優先する。

## 実装と受入条件

1. **保存する原本を確定する。** 通常の口座行、Falcon結合、停止決議、資格、申請と取消・失効・確定、支払、後継支出を契約別に整理する。Genesis、元の選択親・受理ブロック・収録順、owner、署名本文と元の適用契約、世代、nonce、原期限、UTXO・変更差分を結合する。正逆索引、重複、欠落、異なる枝の混入と破損を検出する。秘密鍵や未送信の署名journalを同期対象に含めない。
2. **通常の保存と復元へ接続する。** 選択受理、undo/redo、再起動、snapshot復元、Pruned側の取込・昇格とArchival側の再生を追い、既存の認証済みデータから同じ判定を再構成する。保存と会計の一体性を守り、中断・再適用で申請、費用、後継支出を二重消費しない。旧枝由来の待機起点・権限を持ち越さない。署名競合を防ぐローカル記録は巻き戻さない。
3. **不足履歴の取得と再開を実装する。** 採択済みの履歴照会・取込経路、既存の応答上限と保管条件を使用する。ページ境界、応答中の再編、履歴不足、破損、世代不一致、容量不足を区別する。取得時に元のブロックと台帳への帰属を検査する。未解消の依存資料は保全し、欠損を空残高・未登録・復旧済みと扱わない。未採択の通信形式や新しい信頼起点を作らない。
4. **後継権限を再判定する。** [履歴の原本照合](../../consensus/src/model/stores/isolated_recovery_v2/history.rs)、[復元行](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/replay.rs)、[OwnerRead・SuccessorReceipt](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner/read.rs)と通常の口座・資産復元を照合する。申請受理、待機経過、独立資格の有効性、確定、後継Falcon登録、初回支出を別判定にする。複数owner、同一nonceでの鍵交代、確定後に支出だけが撤回された枝を含める。未確定の復旧やnative支出からFalcon権限を推定しない。
5. **回帰と引継ぎを揃える。** 同一履歴での状態root、権限、nonce、残高、未決義務、費用・出力・履歴位置を比較する回帰コードを作る。停止直前・直後、待機境界、失効、二重申請、同じ高さの別枝、破損行、取得途中からの再開を含む。PLANS.mdと `docs/maintenance/t13-recovery-history-handoff.md` に通常入口、保存先、復元後の観測点、回帰名、残る仕様・実装・実証を分けて記録する。次の隔離会期は[全46項目](../devnet/verification-46.md)を維持し、特にB08・D03・D07・D10に復元の合格条件を渡す。

## 境界

- T13は新規Genesis。T12からの資産・履歴・DB・IBD移行や目録作成は対象外。既存環境と既存契約の読取互換は保つ。
- 通常Falconの復元と、隔離V2に限られる独立復旧の保存・再生を分ける。隔離V2の公開受付、公開復旧費、未採択の後継登録、新規の復旧履歴配布契約・公開発効を追加しない。未定義の箇所は必要な決定と呼出先を明記し、既存契約で進められる実装を続ける。ローカル原本の再読だけでネットワーク越しの復旧完了を主張しない。
- ①はEVMプール・再告知・pending RPC、TB1・EXEC・市場と統合、③は利用者向けRPCとクライアント、④は網設定・起動・発効履歴を担当する。②は契約別の履歴保全・同期と復元後の判定に集中する。共有ファイルは関数単位で分担し、他担当箇所への依頼は入出力と呼出先を渡す。
- AGENTS.mdに従い子エージェントと独立作業を並列化し、GPT APIは公開可能な合成例等に限定して利用記録と採否を残す。構文・差分・呼出関係・最新統合版との仮マージを確認する。型検査、ビルド、試験実行、DB・ノード・鍵・署名・資金操作、公開発効、配備、実マージ、pushは行わない。最終報告は基点、実装末尾、統合用末尾、回帰、競合、未接続箇所と再開条件を明記する。
