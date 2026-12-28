# Codex②　T13 全モデルの無人採掘と報酬循環の実装Goal

LLMarket T13で、初期設定を終えた通常ノードが、採択済みの全有償モデルについて、Job受付から推論、Claim、G14、Final、自然受賞、報酬の拘束・成熟・UTXO決済、再投資、次のJobの選択枝上での受理まで無人で継続できるようにする。落選・再編・再起動・一部の役務停止でも、旧債務と署名済み原本を保護しながら独立したJobを継続できるところまで、採択済み要件をMainnetの通常経路に実装する。

## 開始と分担

- 基準は /Users/wata/.codex/worktrees/llmarket-t13-integrated/LLMarket の codex/t13-integrated。開始時の確定HEADを記録し、37691243a52ed5304d6edfd0d2417ec96ff8329e と前担当の 083cac286c の両方を祖先に含むことを確認する。以前のGC2専用ブランチから分岐しない。
- 別worktree /Users/wata/.codex/worktrees/llmarket-t13-mining-cycle/LLMarket と専用ブランチ codex/t13-mining-cycle を使用する。既存作業があれば保全して同じ担当の作業を再開する。統合元を直接編集せず、DB・モデル・targetを複製しない。
- AGENTS.md、docs/PRINCIPLES.md、現行RFC・ADR 0001〜0020、特に0004・0006〜0012・0014〜0019、docs/maintenance/t13-rfc-implementation.md と t13-mainnet-startup-handoff.md を照合する。実装済みの通常呼出元、未接続、発効待ち、実証待ちを分け、実装不足を自分で修正する。
- ②が担当する起点は kaspad/src/palw_tb1_holder/successor_exchange/ の resident_mining.rs と同名配下、funding/income*.rs、funding/change*.rs と change/、採掘・報酬向けの通常worker、consensus/core/src/palw_state_v2/moe3_award.rs と同名配下。必要な合意処理・予約・再開・決済処理の呼出元まで追う。
- ①はTB1・独立乱数・役務交代と毎秒EXEC・市場、③はStudio・CLI・Wallet・WASM・外部RPC、④はGenesis・起動・発効設定を担当する。乱数の供給とEXEC生成は①、準備済み回の消費からJobを無人で開始・継続する側は②。MOE3の報酬配分・内部購入の会計と支払記録は②、注文板・約定エンジンは①。③の miner_series、continuous_awards、series_award_receipts、follow_on 系との入出力を照合する。
- 共有の funding.rs、fast_cycle/jobs.rs、palw_state_v2.rs、RPC・CLIなどへの接続が必要なら、担当と対象関数を明確にし、自分のworktreeで必要最小限の接続を独立コミットに分ける。別担当の変更を上書きしない。最終mergeは①が担当する。

## 必須実装

1. モデル認可から有償Jobまで。7モデルの認可状態と6有償モデルの運転を対象に、GenesisとBFT採択済みの追加モデルを共通の選択台帳から列挙する。モデル数やIDを本番条件に固定しない。停止・再開、配賦、成果物、署名権限、原資、期限、資料・検証・収録容量を通常の事前検査と実行時に照合する。既認可モデルにJobごとのBFT承認を要求しない。
2. 未決Jobと新規Jobを分離する。複数workerの競合時は同じUTXO・手数料・担保・容量を二重予約しない。先行Jobの落選・資金不足・係争・資料待ち・期限切れで独立原資のJobを停止させない。受理済みJobの再抽選、署名し直し、露出済み資料の再利用を禁止する。
3. 推論、Claim、対象契約に従うG14完全再実行、公開反証・Court、Final、自然受賞をつなぐ。Final・報酬要求・受賞を別状態で管理する。同一Claim・Ticket・受賞ブロックを選択枝で照合し、落選・応答消失・再送時にも二重受賞や二重支払を防ぐ。受賞を強制しない。
4. 拘束、成熟、解放、受取人別配分、MOE3会計、手数料、Burn、未払額、決済位置、実UTXOまでを突合する。合算出力のClaim別持分と支出可能な出力を区別し、同じ出力を重複計上しない。Heartbeatや経過DAAだけで正規Workを代替しない。
5. 決済済み出力を、既存の明示的な支払認可・額・件数・用途の範囲内で次のJobに自動使用する。元出力、実支出、釣銭、後続Job IDと選択受理を追跡する。独立原資による継続を再投資成功に数えない。未成熟報酬は使わず、低活動時にも原資・役務の復帰で自律再開する。
6. 署名直後の停止、通信断、委員会交代、再起動、reorg、Pruned IBDで元契約・原期限・原本・予約と実支出を再照合する。受賞を残して支払だけ撤回された場合も再投資判定を取り消す。台帳から不在と判明した場合と読取失敗を分け、異常状態で新しい支出権限を作らない。

## 完了条件と納品

- Devnet・Testnet・Mainnetで通常workerと合意処理を共有する。手動ファイル生成、直接DB操作、試験専用の成功分岐、固定当選、期限短縮に依存しない。採択前の仕様、実値、公開発効を仮定しない。
- 独立作業は子エージェントに分担し、各担当がAGENTS.mdの共通予算、送信前確認とハッシュ照合に従ってGPT APIを併用する。公開可能な最小限の合成例のみを送り、利用量・採否を記録する。
- 各遷移の通常入口、選択台帳、永続化、復元、外部観測点、異常系に回帰定義を追加する。docs/devnet/verification-46.md の全46項目を維持し、特にB01〜B09、C01〜C07、D11を実証担当に引き継ぐ。型検査・ビルド・試験実行・実DB操作・署名・資金操作・公開発効・配備・pushは行わない。
- docs/maintenance/t13-mining-cycle-handoff.md に根拠節、対象commit、処理入口、保持状態、失敗・再開条件、回帰名、検証待ち、他担当との境界を記録する。構文・差分を静的確認し、機能単位でローカルコミットする。残る実装、不足する実値、未実測を分けて報告する。観測や補助関数の追加だけで完了にしない。
