# Codex②　RFC-0001　旧資産の移行と所有者の独立復旧

## Goal

LLMarket T13のMainnetを想定し、RFC-0001 §10.3〜10.6・§11とRFC-0020の採択範囲で、旧資産・未決権利の移行、所有者の独立復旧、費用の原子的な処理、後継鍵での通常支出をノードの通常経路に接続する。所有者、権利、原資、認可世代、nonce、原期限を選択枝から一貫して判定し、中断・再編・再起動・Pruned IBDの後にも、二重移行・二重課金・無権限の支出を防ぐ。既存実装を追跡して不足を修正し、回帰コード、静的確認、引継ぎ、ローカルコミットまで完了する。

## 基点と分担

- 統合元は `/Users/wata/.codex/worktrees/llmarket-t13-integrated/LLMarket` の `codex/t13-integrated`。前回の最終 `4aba33e9cd` と④の `ff16bc15ad` を含む `f97971e70e` 以後の最新コミットを確認し、分岐元の40桁を保存する。統合元の未コミット差分は取り込まない。
- 新規専用worktreeは `/Users/wata/.codex/worktrees/llmarket-t13-asset-recovery/LLMarket`、ブランチは `codex/t13-asset-recovery`。既にあればHEAD、進行中の担当、差分、未追跡ファイルを確認して再開する。前回のJob予約ブランチ、統合先、他担当の作業は保全する。
- ②はノードの認可と資産状態、保存・復元、読取に必要なデータを担当する。①はQF1・TB1・毎秒EXEC・市場と最終統合、③はStudio・CLI・Wallet・WASM・外部RPC、④は[契約別の合意creditと後発反証](t13-codex4-credit-goal.md)。共有部分は編集前に対象関数と担当をPLANS.mdに記録する。市場の照合順、採掘報酬制度、クライアント画面、GC2の合意判定は変更しない。③には復旧中・取消・失効・確定・移行受領・再編撤回の読取型、選択点、既存版との互換条件を渡す。

## 正本と最初の調査

[原則](../PRINCIPLES.md)、[RFC-0001](../rfc/0001-principles-and-governance.md)・[ADR-0001](../adr/0001-principles-and-authority.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md)・[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md)と現行0016・0018・0019を照合する。[既存のPQ-I01〜07](t13-pq.md)、[③のFalconと移行受領](t13-client-restart-credits.md)、[②の予約・復元](t13-job-resources-handoff.md)を再利用する。優先はPQ-I04・05、必要な範囲でPQ-I01〜03の消費側を修正し、PQ-I06・07の依存を引き継ぐ。

受付時のnetwork・profile・発効境界ごとに、採択済み共通処理、隔離限定、旧契約読取、未定義、実値待ちを最初に分ける。隔離用の親目録V1・復旧手数料V1・復旧票搬送V2を公開設定に転用しない。公開契約の定義が足りない箇所では値や権限を創作せず、拒否条件、欠けた仕様、影響範囲を記録し、他の実装を進める。

## 実装の優先順と完了条件

1. **旧資産の棚卸しと一回限りの移行**　[親目録](../../consensus/core/src/config/params/pq_fence/precut.rs)と[EVM資産](../../misaka/evm/core/src/pq_assets.rs)から、EOA残高、預入・出金、reserve、allowance、注文、LP・POSITION、NFT・独自token、管理・proxy権限、session、nonce、未払いの各生成元と消費先を追う。権利ID、所有者、資産、額、基準点、世代ごとに対応を固定する。健全な旧認可と新鍵所持を同じ移行本文で確認し、切替時に選択親で再照合する。移行済み、同意なしで凍結保全、資料欠損による判定不能を分ける。移行と旧契約の精算を二重計上しない。移転不能な権限を残高と同じ扱いで引き継がない。
2. **独立復旧の状態遷移**　[復旧申請](../../crypto/pq-auth/src/account/recovery_window/signed.rs)と[所有者処理](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner.rs)を追う。事前登録済みの独立資格・取消資格、停止決議、後継policyと全鍵所持、専用nonce、待機開始DAA、期限を検査する。申請・取消・失効・確定の競合を正規受理順で解決する。凍結決議、通知、旧鍵だけに所有者の復旧権を与えない。取消・失効で旧方式や消費したnonceを復活させない。適用版の後継鍵で通常支出へ復帰できる入口まで追う。
3. **認可と費用を同時に反映**　[復旧費用の受付](../../consensus/core/src/pq_accounts/native/recovery_fee/acceptance.rs)から通常の生成、mempool、テンプレート、ブロック検査、選択受理と永続化を追う。支払者と所有者の認可、未拘束原資、釣銭、上限、Mass・検証量を再検査する。見積りや収録だけで課金・権限変更を確定しない。再送は一回だけ処理する。隔離V2の票搬送費と決議適用費の違いを維持する。UTXOのML-DSA-87と通常Account・EVMのFalcon-padded-512の用途を混同しない。
4. **再編と復元**　移行境界、復旧申請、確定、初回支出の直前・直後で、選択枝の変更、undo/redo、中断、再起動、Archival・Pruned IBDを追う。元権利・移行受領・拘束・残高・nonce・世代・待機起点・未決義務を一体で復元する。申請が外れた枝に旧タイマーを持ち込まない。旧形式で受け付けた権利の読取・精算を維持する。

各項目に通常の呼出元、保存行、再開条件、観測点、正負・境界の回帰名を対応付ける。既存の共通認可台帳と検証器を使い、補助関数だけで接続完了としない。既に接続済みなら根拠を示し、重複実装を避ける。

## 納品と禁止操作

- 並行できる旧資産、独立復旧、費用と復元の調査・実装・回帰を子エージェントに分担する。AGENTS.mdに従い各担当がGPT APIを併用し、公開可能な最小抜粋・合成例に限る。送信前後のハッシュ、使用量、完了状態、採否または利用不能理由を記録する。
- 専用ブランチのPLANS.mdと `docs/maintenance/t13-asset-recovery-handoff.md` に適用表、実装箇所、受入条件、回帰一覧、残件、①・③への引継ぎを残す。次回隔離試験は[全46項目](../devnet/verification-46.md)を維持し、特にD07、D03、D10、B08の実証手順を記録する。
- Rust構文、差分、最新統合先との競合を静的に確認する。基点、実装末尾、最終コミット、変更ファイル、追加回帰件数、作業ツリー、未確認事項を①へ報告する。実マージは①が行う。
- 型検査・ビルド・試験実行・実DB操作・実鍵生成・署名・資金操作・公開値設定・発効・配備・pushは行わない。独立監査と実機合否は別担当。公開設定や署名条件を緩めない。
