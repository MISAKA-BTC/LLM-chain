## 2026-11-27 ユーザー決定（新規profileの合意credit）

RFC-0011・ADR-0011を適用する。新規claimはG14選出1席の完全再実行、選出外にも開かれた資料要求・反証、元期限とCourtの解決を必要とする。独立Gate Cは旧claimの受付時契約に限る。Panel役務は5%、BFTは5%。個別Courtの実回収額の49%枠は選出外を含む適格な立証者へ、残差はburn。下記の旧Gate C必須記述は新規profileではこの決定が置き換える。

# MISAKA — agent instructions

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

## 保存容量管理とTestnet公開完成条件（2026-11-25）

- 作業目標はPALW実装完成、Pruned Node対応、Testnet公開準備。DAA 8602のS3台帳、実受賞、決済途中の状態と対応する復元世代を保存する。
- 容量はピアのDB、Court journalと差分、期限付き資料、ログ、snapshot世代ごとに計測する。共有extentを含む論理量と実ディスク消費を区別し、低容量時は実走を停止する。キャッシュ削除の反復で実走を延長しない。
- pruning・重複排除・圧縮・世代交代は保存台帳と短時間fixtureで検証する。state root、未決着の資料と原期限、pruned IBD、再起動、reorg時の復元、報酬UTXOと決済frontierを照合する。
- Codex単独でTFO3の残決済、TB1、FOW1、QF1、MAD2、MOE2を順次接続する。同じS3の受賞から残決済を実証し、公開対象の通常経路がすべて接続されてから最終総合試験を実施する。途中で新たな長時間試験を開始しない。
- 公開有効化、QF1のREVIEW_HOLD解除、VPS配備はそれぞれ別途承認を要する。

## Testnet公開準備計画の実装・検証順序（2026-11-27 ユーザー改訂）

`testnet-launch-execution-plan.md` の今回の実装では、主担当が Step 1 と全体の統合を進め、Step 2・3・4 は各 1 体のエージェントが並行してコード実装まで担当する。3 担当ともビルドと試験実行は行わない。主担当は各 Step の実装が済んだ時点で `docs/devnet/palw-release-readiness.md` に変更内容と未検証項目を記録する。途中の短時間検証を求める従来の記述には、この計画に限り本節を優先する。

検証用バイナリの作成と試験実行は、Step 5 までの実装がすべて揃ってからまとめて行う。ビルド前に devnet の実空き容量と必要な作業領域を確認・確保し、同じ実装版で各 Step の短時間試験、統合試験、継続負荷試験の順に行う。結果・終了コード・実測値を各 Step の記録に追記し、該当する合格条件を確認した時点で検証完了とする。
