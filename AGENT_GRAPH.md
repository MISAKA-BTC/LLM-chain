# LLMarket Agent Graph — 自律開発・検証規約 v1.0

対象: Testnet12のP0構造問題、Testnet13候補。実装経路ではなく開発管理の規約。採択・公開発効を宣言するものではない。

## 1. 基本構造（最小構成）

常設1 Agent（主担当、唯一のwriter）。独立監査が必要な場合だけ短命の読み取り専用Agent1名。総同時数2以下、ネストなし。調査、設計、実装、テスト、運用は別AgentではなくGraphの工程。テストの並列実行はAgent委任とは別。監査が必須で実施不能な場合、該当ゲートのみBLOCKED。主担当が他の作業を続ける。

```mermaid
flowchart TD
  A[BASELINE] --> B[DISCOVER]
  B --> C[DESIGN]
  C --> D[DESIGN_REVIEW]
  D -->|PASS| E[IMPLEMENT]
  D -->|FAIL| C
  E --> F[STATIC_VERIFY]
  F -->|PASS| G[FREEZE_BUILD]
  G --> H[PREFLIGHT]
  H -->|PASS| I[ISOLATED_VERIFY]
  I -->|PASS| J[INDEPENDENT_AUDIT]
  J -->|PASS| K[AUTHORIZED_LIVE_VERIFY]
  K -->|PASS| L[FINAL_ACCEPT]
  F -->|FAIL| M[DIAGNOSE]
  G -->|FAIL| M
  H -->|FAIL| M
  I -->|FAIL| M
  J -->|FAIL| M
  K -->|FAIL| M
  L -->|FAIL| M
  M -->|仕様| C
  M -->|実装| E
  M -->|試験・環境| H
  M -->|観測不足| K
  M -->|権限・安全条件不足| N[BLOCKED]
  N -->|新しい証跡・承認| B
  L -->|PASS| O[DONE]
```

Graphの遷移を状態フォーマット `agent-graph.json` と照合する。これは外部実行器を必要としない仕様である。Graphの次工程判定は証跡と状態値に基づく。LLMの自己評価のみでは進めない。

## 2. Stage契約

| Stage | 入力 | 成果物／PASS条件 |
|---|---|---|
| BASELINE | 現行worktree、実効AGENTS、GOALS、PLANS、PRINCIPLES、RFC/ADR、公開／隔離の承認 | HEADのfull SHA・dirty diff保存、profile・Fence・稼働digest・作業範囲、既存テスト証跡の版を確定 |
| DISCOVER | 通常入口・既存ログ、P0一覧 | 全体状態遷移表、依存関係、根因・再現手順・影響範囲。現状と未採択提案を明示 |
| DESIGN | 根因、規範、既存経路 | P0横断設計、状態・時計・資源・失敗・復元の仕様、代替案、安全性前提、旧契約移行。RFC/ADR差分案 |
| DESIGN_REVIEW | 設計差分、証跡、攻撃・故障モデル | 安全性・活性・資産・ランダム性・合意互換を評価。採択権限を確認。必要時のみ独立監査／未採択は隔離限定 |
| IMPLEMENT | 許可された設計、影響表 | 正常入口から永続化・再開・Court・会計・観測まで垂直接続。限定的差分、回帰試験。既存義務維持 |
| STATIC_VERIFY | 統合差分 | 型検査、lint、文書・参照、境界・異常系・対象回帰、既存25項目Preflightの静的部分、依存表を確認 |
| FREEZE_BUILD | 合格した候補 | full commit、差分、lockfile、toolchain、features、profile、生成物digest・埋込commit・ABI照合。ビルド中変更禁止 |
| PREFLIGHT | 固定成果物、試験契約 | 実効設定・権限・原資・容量・時計・互換性・保持・停止条件を一括確認。診断と原子的予約を区別 |
| ISOLATED_VERIFY | 同一版と隔離契約 | 正常入口、障害注入・実台帳・restart・reorg・IBD、複数ノード照合。未採択案は公開へ進めない |
| INDEPENDENT_AUDIT | 固定版・設計・実証 | 別担当が根拠と再現性を監査。重大指摘が未解消ならFAIL。必須監査が取得不能ならBLOCKED |
| AUTHORIZED_LIVE_VERIFY | 採択済み契約、発効・作業承認、隔離合格 | 正規の公開T12権限内のみ。4ノード同一選択点で一致、実Claimから決済・次Jobまで観測。未配備／未実測を区別 |
| FINAL_ACCEPT | 全必須ゲート・証跡 | Goal表全行PASSまたは根拠付き非該当。未達・前提・候補digestを明記。Mainnet開始は別判断 |

## 3. P0共通契約

先に全体の状態機械を確定する。ライフサイクル: 役務鍵／ROLE → VSS → Ready → EXEC freeze/release → Job/Original → PANEL release → G14／適用profileのGate C → Final → 自然受賞 → 公開Court → 成熟・決済 → 次Job／次世代。並行／失敗／キャンセル／旧契約継続も表にする。

各edgeの必須項目: 発火イベント、canonical selected state、Blue/DAA等の時計種別、原点・下限・上限、先行条件、署名者とdomain、資金・Bond・容量の所有者、予約ID、一回性キー、永続化とundo/redo、失敗コード、復元手順、外部観測点。将来の自然当選・役務応答・包含を保証しない。時計停止中の安全停止とライブネスの前提を区別する。

### P0-1 TB1日程
- RFC-0006・0014と既存GC2世代・共有calendarを適用版ごとに確認する。Blue/DAAの固定換算とlocal wall clock依存を排除する候補を比較する。
- 各段階の開始条件を正規受理イベントに結び、元契約のhard deadline・freeze・release順序・最初の正直share以前の固定を維持する。許容範囲と選択規則は乱数公開前に固定する。
- 速い／遅い／停滞／飛び／reorg／同時候補／遅延share／容量不足を履歴リプレイと隔離実ノードで検証。必要条件成立後は通常経路で進行、成立不能は明示的な安全停止。原期限延長・再抽選で救済しない。

### P0-2 自律復旧
- 通信再接続・永続journalから再開 → 事前認証後継への交代 → 全世代失効時の新規世代再構築、を比較する。第3段階は未確定の仕様として安全性・新規認可根拠を設計レビューする。
- 旧世代の責任、未決Court、署名済みデータ、原資、原期限を保存する。復旧で初回権限を再使用しない。旧seed再設定、二重世代起動、矛盾署名、BFTの台帳finalityや任意の復旧権限拡大を禁止。
- 1役務失敗、全世代失効、長時間停止、ネット分断、署名結果不明、restart/reorg/IBD、後継競合を試験。定足数・独立性・正規認可を満たさない場合はSTOP/BLOCKEDを正解とする。可能な独立工程には波及させない。

### P0-3 原子的なJob受付予約
- RFC-0012・0014・0019を照合。静的適格性、preview診断、選択台帳での正規受付を分離し、通常の共通validator/台帳writerで一回の原子deltaを検討する。
- 対象: model・profile・Job、報酬枠、元本と責任lot、手数料UTXO、TB1/G14/GC2（適用版のみ）、保持・配送・Court保護容量、期限・Mass、終了／返金／解放。
- 同じ資源に競合する2 Job、受付途中の停止、選択枝変更、期限直前、キャンセル、資料不供給、予約不足、IBD・undo/redoを試験。全成功または合意上の効果なし。二重予約・解放・支出は禁止。予備枠からの無断借用禁止。
- 重い推論開始は有効な予約の後のみ。予約成功は将来の応答・採掘成功保証ではない。

## 4. Evidenceと再開

PLANS.mdにGoal専用journalの場所を追記し、以下を各行に保存: goal_id、stage、run_id、source_sha、dirty_digest、rfc_revision、profile、genesis、artifact_sha、node_ids、selected_point、DAA/Blue、fixture/live区分、入力・結果・合否理由、証跡パス、依存条件、試験時間、未成立条件、次のedge。秘密鍵、未秘匿の認証情報、秘密端末ログは含めない。公開用記録と内部証跡を分離する。

状態 `PASS` は明示した受入条件を満たす証拠がある場合のみ。FAILは試験が不合格。BLOCKEDは前提・認可・環境不足。UNMEASUREDは未試験。NOT_APPLICABLEは元契約上対象外で理由を記録。手動介入した運転は診断扱い。全会期・同一版の要求を別々の会期で寄せ集めない。

再起動時は最後のjournalと現行checkout、実プロセス、選択台帳、署名済みデータを照合し、進行中の実行を重複起動しない。署名・送信が不明な場合は実体照合まで停止。Graph状態の保存は合意状態の書換えではない。

## 5. 失敗分類・ループ制御

| 根因 | 戻り先 | 無効化する証跡 |
|---|---|---|
| 規範不整合・安全性欠陥 | DESIGN | 変更された契約と下流 |
| 実装・接続不足、再現可能な製品バグ | IMPLEMENT | 該当ソース・成果物と依存試験 |
| ビルド環境・コンパイラ・ハーネス・設定 | FREEZE_BUILD又はPREFLIGHT | 影響する成果物又は環境試験のみ |
| 観測量不足・自然落選 | ISOLATED_VERIFY又はAUTHORIZED_LIVE_VERIFY | 不足試験だけ（設計は無効化しない） |
| 運用障害・通信断 | PREFLIGHT | 回復後の環境確認・該当実証 |
| 承認・定足数・資料不足 | BLOCKED | 下流を保留、独立工程は継続 |

同じ根因fingerprint（失敗stage、エラー、対象profile・契約、入力状態、原因）で新証拠のない自動再試行をしない。暫定運用値: 同一仮説の再現2回でDIAGNOSEへ、根因不明の同一問題が3回ループしたら証跡付きBLOCKEDまたは独立監査を選ぶ。安全停止条件は回数に優先。ユーザー指定の会期・予算・実行上限を超える自動延長はしない。既存の監視延長規約は維持。進捗がないときだけ停止し、新しい証跡・修正・承認で再開する。

## 6. 変更管理、リリース、Agent数

既存AGENTSの適用を維持。重いビルドの集約、同一target直列化、VPSの停止／復帰、DBバックアップ、既存成果物再利用、公開ユーザー承認、PQ/Fence、MAD2初回発効の独立性を守る。実資金・第三者同意・Mainnetへの権限拡大なし。

独立監査者は設計案・固定diff・指摘・証跡だけを読み、P0安全性、互換性、実動証跡の反証を行う。成功を推定で付けない。Agent追加による非決定的な合意判定は作らない。複数Agentの意見は仕様の採択票ではない。

Graph改善は任意の観測値（根因再発／ビルド回数／証跡再利用／介入数／所要時間／失敗から復旧まで）を比較し、プロセスだけを改善する。合格規則・経済・認可の弱体化は禁止。

## 7. 適用

GOAL_T12_AUTONOMY.mdを選択したCodex Goalで、既存の正本文書に準拠し、このGraphを実行する。Graph JSONはルールと遷移の機械可読表であり、実行ランタイムそのものではない。現行プロジェクトのツールで工程を実施し、追加のAgentフレームワークを必須にしない。
