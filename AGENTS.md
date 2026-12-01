# MISAKA — agent instructions

## リポジトリ共通の開発規約

この規約はサブディレクトリを含むすべての開発作業に適用する。作業範囲と承認はユーザーのGoalで確認する。対象と合格条件は [GOALS.md](GOALS.md)、手順・証跡・進捗は [PLANS.md](PLANS.md) に記録する。

### 仕様と変更範囲

- 着手前に [設計原則](docs/PRINCIPLES.md)、対象profileで有効な [ADR](docs/adr)・[RFC](docs/rfc)、有効化境界、通常の入口から到達する実装と呼び出し元を確認する。後続決定が改定した範囲を特定する。旧実装に合わせた仕様の書き換え、未規定のプロトコル・合意経路・例外・経済制度の追加を禁止する。矛盾や未定義事項は該当箇所と影響を示す。
- 正規経路で根本原因を修正する。共通の判定は再利用し、並行する経路、過剰な抽象化・互換層、大規模な書き換えを避ける。障害修正と無関係な統合・整理は別差分にする。他者の変更を保存し、失敗原因を追跡できるエラーとログを残す。

### 合意とBFTの責務

- モデルBFT（MAD2）を正規基盤とし、採用・停止・解除・廃止の検証を共通化する。操作別の権限、署名domain、対象、case、世代、前提状態を照合する。旧DNS/BFTを独立した合意経路にせず、旧認可・抽選・報酬処理へのfallbackや決定recordの迂回を禁止する。[モデル採用](docs/rfc/0007-bft-model-admission.md)・[停止と廃止](docs/rfc/0017-model-stop-and-retirement.md)
- 台帳finality、reorg veto、DAG選択、ブロック生成をBFTの権限に含めない。モデル認可、G14 Panel、Court、Final、Ticket、DAG選択、報酬決済の入力と責務を分ける。現行profileのG14選出一席による完全再実行を維持する。旧Panel多数決による代替や、任意の対話補助を正常承認・直接反証の必須条件にすることを禁止する。[合意credit](docs/rfc/0011-gate-c-and-consensus-credit.md)
- RFC-0007の人数定足数は `n = 3f + 1`、`f ≥ 1`、`q = 2f + 1`。投票開始前にrosterとcommitmentを固定する。同じ投票中の署名者除外・復帰・定足数変更を禁止する。相異なる適格署名者を数え、重複・矛盾投票、roster外署名、古いwitnessの不正再利用を拒否する。署名journalと不正投票の証拠を永続化し、世代更新・除外・復帰は該当仕様に従う。無応答や人数不足で安全条件を緩和しない。

### 決定性、資産、履歴

- 同じ入力、selected parent、merge-set、合意上の受理順序、プロトコル条件から全ノードが同じ状態を導出する。ローカル時刻、実行環境、並列処理の完了順、キャッシュ状態に合意結果を依存させない。
- PALW root、UTXO commitment、署名、hash、定足数を検証する。固定値、強制書換え、特例、検証skipによる不一致の回避を禁止する。旧契約は成立時の証跡と適用境界で識別し、新契約に必要な状態の欠損・不一致を検出する。
- 二重消費・二重返却・二重報酬、元本の消失・増加を防ぐ。restart、reorg、IBD、履歴再生で拘束・決済とcommitmentの整合を保つ。合意変更ごとに適用境界、既存履歴・DBの互換性、旧新混在可否を確認する。

### 廃止経路の整理

- 廃止が作業範囲に入る場合は生成器・検証器、worker・scheduler・状態遷移、P2P・RPC・CLI、設定・feature flag・環境変数、fallback、到達不能コード、未使用の型・関数・依存、専用テスト・fixture、コメント・文書まで参照元を確認する。無効化フラグだけで削除完了としない。廃止した実装はGit履歴で追跡する。
- 既存契約の精算・署名検証、未決責任、IBD、履歴再生に必要な処理は保存し、その理由、到達条件、削除可能条件を記録する。共用部品は現行の呼び出し元を確認して扱う。

### 検証と障害調査

- 変更範囲に応じてコンパイル、単体・境界・異常系・回帰・統合テスト、releaseビルド、実ノード検証を行う。合意・資産・モデル認可・Court・報酬の変更では影響する経路について実台帳リプレイ、restart、異常終了、reorg、隔離IBD、複数ノードのcommitment一致を検証する。
- 実障害ではRPC、ログ、ブロックhash・DAA・selected parent、前後のcommitment、実行中digestを保存する。直接の拒否理由、根本原因、発生条件、影響範囲、既存状態、修正後の差分を区別する。資源・参加者不足は観測値で判断する。再登録・再承認・上限緩和や条件変更で障害を隠さない。
- 実データとfixtureを区別する。テストを通すための期待値・assertion・対象・安全条件の緩和を禁止する。TODO、仮実装、mock、stubの存在を実経路の完成と数えない。

### 運用、リリース、完了報告

- SSH接続・操作・配備はユーザーが許可したノードと工程に限る。配備前に稼働バイナリ、systemd設定と実効引数、DB、RPCの同期状態、旧新混在可否を確認する。旧バイナリと整合したDBの復元手段を確保し、修正版のSHA256を照合して交換する。本番DBの無条件削除を禁止する。必要性を確認して正規の復元・IBDを行う。交換後は実行中プロセスのdigest・RPC・ログ・同期を照合し、復旧範囲を明示する。
- commit・push・Release公開はユーザーが指示した範囲で行う。mainへのforce pushを禁止し、ブランチ保護時はPR・merge手順を用いる。秘密鍵、認証情報、実環境の環境変数・非公開情報、DBをcommitしない。Releaseのソースcommit、バイナリ、SHA256SUMS、修正・テスト結果、DB互換性、IBD要否、旧新混在可否を記録し、配備済み実体とRelease assetのdigestを照合する。
- Goalの合格条件に達するまで実施可能な工程を続ける。エラーは原因を切り分けて修正・再検証する。権限・必要データ・安全条件の不足や重大な仕様矛盾で止まる工程は、不足条件と再開条件を示す。実台帳・実ノード・配備を含むGoalには、それぞれの実測証跡が必要である。
- 最終報告に根本原因・修正、関連ADR・RFC、変更・削除ファイル、維持する旧経路と理由、ビルド・テスト・実台帳・実ノードの結果、commit・digest、未完了事項とリスクを含める。成功・失敗・未実施・確認不能を区別し、仕様、実装、試験、稼働経路を証跡で結び付ける。

## 2026-11-27 ユーザー決定（新規profileの合意credit）

RFC-0011・ADR-0011を適用する。新規claimはG14選出1席の完全再実行、選出外にも開かれた資料要求・反証、元期限とCourtの解決を必要とする。独立Gate Cは旧claimの受付時契約に限る。Panel役務は5%、BFTは5%。個別Courtの実回収額の49%枠は選出外を含む適格な立証者へ、残差はburn。下記の旧Gate C必須記述は新規profileではこの決定が置き換える。


This file is read automatically by coding agents (Claude Code reads `CLAUDE.md`, Codex reads `AGENTS.md`). The design premise above all ADRs/RFCs is [docs/PRINCIPLES.md](docs/PRINCIPLES.md).

## 暗号学的な計算証明を使わない — 2026-10-15 ユーザー決定(恒久)

**MISAKA は、LLM・モデル計算の正しさを暗号学的に証明する仕組みを一切使用しない。今後も使用しない。**
ZK などで LLM の計算を証明することは不可能である(ユーザー判断)。

- **禁止:** zero-knowledge 証明、zk-SNARK / zk-STARK、zkVM・zkML、多項式コミットメント(PCS)等に基づく succinct argument / validity proof、再帰証明・proof aggregation、その他「計算の正しさを暗号学的に証明する」方式。設計案・RFC・ADR・実装・将来計画・研究項目のいずれでも採用候補に挙げない。
- **MISAKA の検証方式は不可侵原則のとおり:** 確率的に検出する(サンプリング再実行、決定論的な再計算、Freivalds などの代数的スポットチェック)、公開証拠で局所化する、決定論的に裁く(court・再実行による反証)、経済的に抑止する(bond・slash)。合意 credit の認証(`SecurityCertified`)は、抽選された検証者の承認を「正直な割合」の明示的な前提の下で用いる。
- **使ってよい暗号:** ハッシュ、デジタル署名(ML-DSA 等)、Merkle などの commitment と opening、VRF・beacon などの乱数。これらはデータの同一性・作成者の認証・乱数のためであり、計算の正しさの証明ではない。
- **既存文書:** ZK・succinct proof・compact proof を「将来」「研究」として挙げている箇所(例: `docs/design/palw/consensus/rfc9-l2-fork-choice.md` 案 C、RFC-0015 §10、`docs/evidence/palw/implementation-records/rfc-0009-remote-record.md`)は本決定により除外する。過去の記述は履歴として残す。
- **エージェント(Claude Code、Codex など)へ:** 設計・実装・レビュー・提案で上記の暗号学的計算証明を持ち出さない。既存の記述を見つけたら、除外である旨の注記を付ける。

## MISAKA の作業規約(Codex 317033a56 の版、統合時に併記)

### 恒久決定（2026-10-15、ユーザー）

MISAKA は LLM・モデル計算の正しさを暗号学的に証明する仕組みを一切使用せず、今後も使用しない。
この決定は設計案・RFC・ADR・実装・将来計画・研究項目のすべてに適用する。

- zero-knowledge 証明、zk-SNARK / zk-STARK、zkVM・zkML、多項式コミットメント（PCS）等に基づく succinct argument / validity proof、再帰証明・proof aggregation を採用候補に挙げない。
- 検証は確率的検出（サンプリング再実行・決定論的再計算・代数的スポットチェック）、公開証拠での局所化、決定論的裁定、経済的抑止で行う。
- 合意 credit の認証には、抽選された検証者の承認を、正直な割合の明示的な前提の下で用いる。検出率・参加率・取得可能性を仮定なしに保証したと扱わない。 楽観的な Final または一致した local replay は、その承認を代替しない。
- ハッシュ・署名・Merkle commitment・VRF/beacon はデータの同一性・認証・乱数に使用できる。計算の正しさの証明として使用しない。
- GKR や producer の証明 transcript を使う計算 validity argument へ迂回しない。代数的スポットチェックは直接の確率的検査として扱い、その検出範囲・費用・前提を明示する。
- 旧 wire tag や履歴の読み取り互換性を保存する場合も、禁止した方式を新規生成・受理して計算 credit の根拠にしない。既存 ID の意味を新しい方式へ黙って変更しない。

詳細と優先順位は [docs/PRINCIPLES.md §8](docs/PRINCIPLES.md#8-モデル計算の暗号学的証明を使用しない2026-10-15ユーザー恒久決定) に従う。

## MISAKA instructions (English, Codex workspace-rfc02 version, kept at merge)

### Permanent user decision — 2026-10-15

MISAKA does not use, and will never use, cryptographic proofs of the correctness of LLM or model computation. Do not propose or implement zero-knowledge proofs, zk-SNARKs, zk-STARKs, zkVM, zkML, PCS-based succinct arguments or validity proofs, recursive proofs, or proof aggregation for this purpose. This restriction applies to RFCs, ADRs, designs, implementation, future plans, and research items.

Use probabilistic detection through sampled deterministic re-execution and algebraic spot checks, public evidence localization, deterministic adjudication, and economic deterrence. Consensus credit authentication uses approvals from randomly selected validators under an explicitly stated honest-fraction assumption. An optimistic Final or matching local replay does not replace that approval.

Hashes, signatures, Merkle commitments, and VRF/beacons may establish data identity, authentication, and randomness. They do not prove computation correctness. See [the governing principles](docs/PRINCIPLES.md#8-llm計算の暗号学的証明を使用しない--2026-10-15ユーザー決定).

---

<!-- English version (Codex, 2026-10-15) -->
## MISAKA Working Rules (English)

## Permanent Decision: Model Computation Verification

User decision, 2026-10-15: MISAKA does not use, and will not use,
cryptographic proofs of correctness of LLM or model computation.

- Do not introduce or propose zero-knowledge proofs, zk-SNARKs, zk-STARKs,
  zkVMs, zkML, polynomial-commitment-based succinct arguments or validity
  proofs, recursive proofs, or proof aggregation. This applies to designs,
  RFCs, ADRs, implementations, roadmaps, and research candidates.
- Use probabilistic detection (sampled re-execution, deterministic
  recomputation, and algebraic spot checks), localization using public
  evidence, deterministic adjudication, and economic deterrence.
- Authenticate consensus credit through approval by selected verifiers,
  stating the assumed honest proportion explicitly.
- Hashes, signatures, Merkle commitments, and VRF/beacons may authenticate
  data identity or provide randomness. They do not establish correctness of
  model computation. A local adjudication witness is not a succinct
  cryptographic validity proof.

See [docs/PRINCIPLES.md](docs/PRINCIPLES.md), especially section 8. Do not
reinterpret legacy terminology as permission to violate this decision.

## 凍結前提: モデルの二階層、モデル単位の検証は不採用 — 2026-10-15 ユーザー決定

- genesis と年次フォーク(年 1 回程度のソフト/ハードフォーク)で指定されたモデルは **1.0**。
- 後から登録したモデルは、**登録した時点から審査なしで 0.3 に固定**。昇格・更新・失効・試行手数料はない。**1.0 になる経路は年次フォークでの指定だけ**。
- **モデル単位の検証・審査は不採用。** モデルに対して検証を行うと、その検証において何を信頼するかの問題が発生し、解決しないため。モデルの公開状況・保持者数・取得可能性をチェーンで審査する仕組みを提案・実装しない。
- 係数は配分重みに一度だけ(`A_m = c_m · S̄_m^1.5`)。登録モデル全体の発行上限で多数登録の迂回を防ぐ。
- **claim 単位の検証(court、Gate C / `SecurityCertified`、claim ごとの抽選検証者認証)は全モデルで維持する。** 未認証 claim はどの階層でも fork choice・決済を進めない。
- 詳細は `docs/PRINCIPLES.md` §9。これは凍結した前提で、エージェントは再審・代替案の提案をしない。

## 2026-11-11 ユーザーの後続限定改定

[PRINCIPLES §9](docs/PRINCIPLES.md)と[RFC-0053](docs/rfc/0053-additional-model-burn-pause.md)／[ADR-0221](docs/adr/0221-additional-model-burn-pause.md)を適用する。追加登録モデルだけに、誰でもburnで停止、登録者だけがburnで解除する制度を採択。genesis・年次fork指定モデルは対象外。取得可否証明・第三者検査・多数決・定期可用性認定は廃止し、旧一般規則はこの可逆な稼働停止に限り明示改定する。モデル品質審査、class取消、tier変更は行わない。claimの反証・責任・原期限を維持し、設計採択を公開有効化としない。

## 2026-11-21 ユーザー改定 — 新規採掘の MAS1

新規採掘に限り [RFC-0065](docs/rfc/0065-model-admission-screening-and-bft-stop.md) を優先する。登録・既存係数・市場、旧 claim の責任と原期限を維持する。新規採掘の検査・停止は MAS1、Qwen3 の実行形式は [RFC-0066](docs/rfc/0066-qwen3-fow1-execution-and-readout.md) に従う。公開有効化は別途決定する。

## testnet-12 PALW 実証

本作業には[複数担当の開発・検証規約](AGENTS_PALW_ADDENDUM.md)を適用する。設計の正本は現行 RFC・ADR 各20本とする。

## 配布用releaseの集約とビルド管理

- 担当者は個別worktreeで実装、不要経路の削除、対象crateの `cargo check`・テスト、必要な隔離実行を進める。主担当は差分を統合し、現行ADR・RFCの正常経路との接続、未採択の仕様、参加者・資源の不足を区別して記録する。統合・対象試験後にソースを固定し、配布用releaseは原則1回作る。最終試験で修正が必要なら、影響範囲を再検証して作り直す。
- 本体をコンパイルする前に、実際のビルド環境で `utils/build.rs` が生成する40桁のcommitを期待値と照合し、空欄・不一致で停止する。取得処理はGitが解決したHEADを使用し、通常ブランチ、detached HEAD、linked worktree、packed refsを小さなGit fixtureで試験する。HEAD・ref・packed refs・関連環境変数の変更で再取得されることも確認する。
- ソースcommit、作業ツリーの差分、Cargo.lock、toolchain、target、features、profile、flagsを確定し、ビルド中のcheckoutを固定する。ログ・監視出力はcheckout外に保存する。完成した実行ファイルの埋め込みfull commitとSHA256を照合し、package version・短縮hash・文書や検査スクリプトのcommitと区別して記録する。
- 主担当が重いLinuxビルド・テストを一元管理する。同じtarget-dirへの重いCargo処理は直列化し、同じ環境・キャッシュ・テスト実行ファイルを再利用する。文書やPythonドリルのみの変更には既存バイナリを使う。テストfilterで短くなるのは対象テストの実行であり、テストバイナリ自体のコンパイルとは区別する。
- package、binary、必要なtarget・featuresを明示する。ノード用の基本形は `cargo build --locked --release -p kaspad --bin kaspad --timings` とし、対象環境で必要なEVM等の指定を維持する。CLIは更新が必要な成果物だけを追加する。予定したビルドでtimings・CPU・メモリ・I/O・ロック待ち・再コンパイル対象を記録し、実測から改善を選ぶ。
- キャッシュ削除やcompiler・linker・flags・profileの変更は理由を記録する。`RUSTC_WRAPPER` や `sccache` の導入前にSource profileの受理条件を検証する。source digest、署名・commitment検証、EVM、overflow-checksを維持する。
- 廃止経路は生成・受付の入口、実行本体、worker、設定、module宣言、専用依存まで調べて除去する。現行の共通部品、既存債務、undo/redo、履歴再生・IBDは維持する。製品ライブラリ内のテスト支援コードは呼び出し元を確認して分離する。
- 進行中の候補ビルドは進捗・用途を確認して隔離試験に再利用する。最終成果物で実台帳・restart・reorg・IBDを確認し、OS・CPU・ABIが互換のノードに同じSHA256のバイナリを配布する。実testnetでのClaim・報酬決済・POSITION売買は配備後に確認する。個別のcommit、digest、DAA、ホスト、試験結果はGOALS.md・PLANS.mdに記録する。
