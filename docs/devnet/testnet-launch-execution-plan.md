# MISAKA Testnet 公開準備 実行計画書（2026-11-28 高速化・短窓隔離 genesis 改訂版）

> **履歴資料（2026-11-28）**。以下は当時のブランチ・profile・5段階試験の計画。現在のTestnet12公開候補は[公開までの残作業](testnet12-release-remaining.md)の3条件で判定する。適用されるGate Cと合意条件は受付profileごとに確認する。[状態遷移・契約対応表](testnet12-lifecycle-contracts.md)

- **対象ブランチ（当時）**: `codex/public-one-honest-vertical`（`t12-main-recovery`）
- **準拠正本**: 本リポジトリ現行 `docs/`（`docs/PRINCIPLES.md` および現行 RFC `0001`〜`0020` / ADR `0001`〜`0020`、`LLM-chain` `pre` 統合版 + 2026-11-27 G14 公開検証移行を反映）。`AGENTS.md`・`CLAUDE.md`・本計画書と `docs/` 本文に差分がある場合は常に `docs/` を正とする。
- **適用ルール**: [AGENTS.md](../../AGENTS.md)（2026-11-27 並行実装・一括検証改訂および 2026-11-28 高速化・スコープ確定改訂）

---

## 0. 当時の Codex Goal 設定テキスト

```text
現行 docs/（RFC-0001〜0020・ADR-0001〜0020）および docs/devnet/testnet-launch-execution-plan.md（2026-11-28 改訂版）に従い、Step 1〜Step 5 の全合格条件（5/5）を満たして Testnet 公開候補判定（RELEASE_CANDIDATE_VERIFIED）を完了する。

- 現行 v9（PANEL 解放 DAA 300,048）の自然成熟待ちは打ち切り、RFC-0020 §4 に従う短窓（数十分以内で自然到達）の隔離 devnet genesis で Step 1〜5 を一気通貫で実証する。
- 新規有償台帳の合格対象は現行正本経路（RFC-0007 BFT モデル追加、TB1、FOW1、G14 1席公開検証、MOE3 50/20/20/5/5・小数8桁 POSITION 一回決済、BMR1 用途別 bond・恒久廃止、Pruned/Archival 同期・再起動・reorg、複数 GC 周期の実ディスク回収）に限定する。
- 廃止済みの旧 Gate C 担保・実未決済負債 0 件の旧 MOE2 市場を新規有償台帳へ混載せず（paid_legacy_duty.py / paid_legacy_market.py の拡張終了）、独立した短時間回帰 fixture のみで互換完了扱いとする。対抗的攻撃シミュレーションは対象外とする。
- AGENTS.md（2026-11-27/28 改訂）に従い、Step 1〜5 の未実装コード接続を先に完了してから 1 回だけ一括ビルドし（Python 変更時は既存バイナリ再利用、Rust ビルドは CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 で容量抑制）、実空き 12 GiB 下限を守って同じバイナリで検証を完走させる。
- 公開有効化、QF1 REVIEW_HOLD 解除、VPS 配備は自動実行せず承認待ちで停止する。
```

---

## 1. 2026-11-28 方針切替（打ち切り事項と集中対象）

### 打ち切る作業（これ以上工数を使わない）
1. **現行 `v9`（PANEL 解放 DAA `300,048`）の自然成熟待ち**:
   - 実測速度（3.49〜5.28 DAA/分）で 40〜59 実日（842 台帳日）を要し、残り時計枠（96.24 台帳日）で物理的に到達不能なため終了。
2. **新規有償台帳への旧仕様混載（`paid_legacy_duty.py` / `paid_legacy_market.py` の追加拡張）**:
   - 旧 Gate C は 2026-11-27 の RFC-0011 で新規 claim 向けに廃止済み。旧 MOE2 は実未決済負債 0 件。どちらも独立した短時間回帰 fixture（既存 Rust/Python テスト）のみで互換完了扱いとする。
3. **対抗的攻撃シミュレーション**:
   - 特定役割の意図的逸脱シナリオ網羅は公開準備トラックから分離し、通常プロトコル経路と決定論的状態遷移・会計の検証に限定する。
4. **Python ドリル変更ごとの Rust 3 バイナリ再ビルド**:
   - Python ファイルのみの変更では既存バイナリを再利用し、ビルド時間と `target/` 容量の浪費を止める。

### 完了済み資産（再実装不要・保全維持）
- `pre` 統合 20 RFC / 20 ADR 同期（`5e50ba636`）と G14 公開検証・独立 Gate C 廃止（`c99cfae5f`, `dbba125ee`）
- RFC-0007 モデル追加と MOE3 市場の原子初期化（`7a22dd593`）
- BMR1 担保 lot・審査定足数・escrow 基盤（`a26d1eff2`〜`08d282d85`）
- G14 公開資料取得・独立再実行・`ReplayVerified` / `Refuted` 状態遷移（`e3759a2e3`〜`72eca65c6`）
- Step 4 廃止後復元 4 地点の実ディスク完走と compaction 実空き回収（`aec784684`）
- 保存 S3（DAA 8602 / 8703）の決済境界 3 ピア一致・APFS 再構築（`d6f94545d`）

---

## 2. 適用する設計規約（現行 `docs/` 準拠）

1. **暗号学的計算証明の恒久禁止（`PRINCIPLES.md`）**: ZK / SNARK / STARK / zkVM / zkML / PCS / GKR validity 等を一切使用しない。
2. **モデル追加（RFC-0007）**: `BFT_DECISION` のみに統一（`KERNEL_AUTO` 自動採用は廃止）。`BaseCompatible` 必須、測定参照は追跡用の任意フィールド（未添付でも票は有効）。
3. **新規 claim 検証（RFC-0008 / RFC-0009 / RFC-0011）**: G14 選出 1 席の完全再実行・選出外にも開かれた公開資料要求/反証・元期限と Court 解決。独立 Gate C は旧 claim 契約限定。
4. **経済・配分（RFC-0016 / MOE3）**: 全モデル係数 `1.0`、genesis を含む全モデル共通管理（新規 `FORK_DESIGNATED` 特別区分・genesis 管理免除なし）、小数 8 桁 POSITION、原資 `C` の `50/20/20/5/5` 配分（Miner 用 POSITION 購入 50%、LP 用 POSITION 購入 20%、MISAKA 永久 LP 20%、Panel 5%、BFT 5%）。
5. **担保・廃止・会計（RFC-0012 / RFC-0017 / BMR1）**: 用途別 bond lot 分離。BMR1 恒久廃止は対象 LP の actual MISAKA・登録者 bond・採掘 bond・未確定採掘報酬を 100% burn、検証用 bond は一律保護（BFT bounty = 0）。個別 Court 回収は実回収額の 49% を適格立証者へ配分、51% を burn。
6. **提案段階の分離（RFC-0013 / MWA1）**: `PROPOSED_DESIGN_NOT_ACTIVATED`。未採択値を公開条件・合意へ組み込まない。

---

## 3. Step 1〜Step 5 の実装・検証と合格条件（5/5）

`AGENTS.md`（2026-11-27 改訂）に従い、**先に Step 1〜5 の未実装コード接続を完了**させてから、**同一バイナリを一括ビルドして Step 1 → Step 5 の順に実走検証**する。

### Step 1：短窓・隔離 devnet genesis の自然成熟と BFT モデル追加
- **実装内容**:
  - [RFC-0020 §4](../rfc/0020-devnet-release-and-migration.md) に従い、`EXEC` / `PANEL` 成熟窓を数十分以内で自然到達できる短窓（例: 数百〜数千 DAA）に事前固定した新規隔離 devnet genesis プロファイル（`fow1-paid-fast-v1` 等）を用意する。
  - 既存の通常コード経路で、自然成熟到達 → TB1 EXEC/PANEL share 配送・certificate 受理、および RFC-0007 の `BFT_DECISION`（`BaseCompatible` + 任意測定参照追跡 + `q YES` 原子登録・MOE3 市場初期化）を接続する。
- **合格条件（1/5）**:
  - 短窓隔離 genesis 上で、事前固定パラメータのまま自然成熟に到達し、TB1 配送・certificate 受理および BFT 承認によるモデル登録・MOE3 市場初期化（拒否ケース・reorg 復元含む）が終了コード `0` で確認できること。

### Step 2：同一有償仕事の FOW1 実行・G14 1 席検証・未確定境界
- **実装内容**:
  - Step 1 の短窓隔離台帳上で、同一の有償 job について FOW1（RFC-0004）有償適格性 → 推論・Readout → G14 選出 1 席の独立再実行 → 申立期限経過後の `ReplayVerified` / 成功 `Final` までを接続する。
  - `Pending`（申立期間中・未決着）の claim が合意 weight・EXEC credit・当選権利・受賞・決済 frontier を先行進行させないことを全 consumer で照合する。
- **合格条件（2/5）**:
  - 同一 claim の垂直経路と `Pending` 非先行性が短時間結合試験および短窓 devnet 実走で通過すること。

### Step 3：MOE3 経済・一回決済と BMR1 担保会計の完全接続
- **実装内容**:
  - `consensus/core/src/palw_model_market_v1/moe3.rs` / `reservation.rs` を通常ブロック受理・報酬決済へ接続し、Step 2 の同一有償受賞から `50/20/20/5/5` 配分・小数 8 桁 POSITION・全通貨残差の `D` 帰属・供給保存・全モデルの売買手数料（5% burnのみ、登録者0%、名目net 95%）・権利一回消費を照合する。
  - BMR1（RFC-0012 / RFC-0017）の用途別 bond 保護・恒久廃止 100% burn および Court 個別回収会計（49% / 51%）の通常残高反映を確認する。
  - 旧 Gate C 担保・旧 MOE2 互換は既存の独立短時間回帰 fixture の通過をもって完了とする（新規有償台帳へ混載しない）。
- **合格条件（3/5）**:
  - 同一有償受賞から MOE3 一回決済・POSITION 配布・永久 LP 更新・Panel/BFT 各 5% 配分・供給保存・reorg/再起動復元および BMR1 会計が終了コード `0` で一致すること。

### Step 4：新設計非空状態での Pruned / Archival 同期一致と複数 GC 周期の実ディスク測定
- **実装内容**:
  - 新規有償台帳に現行正本対象の状態（MOE3 市場、POSITION 残高、永久 LP、用途別 bond、BMR1 恒久廃止と実 burn の記録、未決済 receipt）を非空で揃えた状態で、Archival 1 台・Pruned 2 台の 4 地点（新規 Pruned IBD・コールド再起動・reorg 巻き戻し・再適用）における PALW state root・全仮想 UTXO・保持義務の一致を検証する。
  - 個別 Court の有罪裁定が通常運転で生じた場合はその回収記録も復元前後で照合する。有罪裁定が生じなかった場合は、独立した通常会計 fixture で担保の実減額、適格立証者への 49%、残額の burn、同一裁定の再回収額 0 を確認する。
  - 複数の保持・GC 周期を越えて運転し、共有 extent を含む論理量とホスト実ディスク消費を区別して計測し、期限切れ履歴が蓄積せず実ディスク回収されることを確認する。
- **合格条件（4/5）**:
  - 4 地点すべてで Archival / Pruned の state root・全仮想 UTXO が完全一致し、複数 GC 周期のピーク容量と実ディスク回収量が証跡 JSON と台帳へ記録されていること（実空き 12 GiB 下限維持）。

### Step 5：最終 3 ピア総合試験と Testnet 公開候補判定
- **実装内容**:
  - Step 1〜4 がすべて同じ検証バイナリで合格した状態で、実モデルを用いる短窓 3 ピアローカル devnet 総合試験を実施し、推論 → claim 受付 → G14 独立再実行・`ReplayVerified` / `Final` → 正規 Ticket 当選 → 通常 `submitBlock` 初回受理 → P2P 伝播 → 3 ピア state root 一致 → 権利一回消費 → MOE3 一回決済・確定 → 再起動・Pruned 復元を一気通貫で記録する。
  - 保存 S3（DAA 8602 / 8703）の旧条件決済証跡は、新規 MOE3 総合試験の結果と明確に分離して `docs/devnet/palw-release-readiness.md` へ記録する。
- **合格条件（5/5）**:
  - 3 ピア総合試験の全項目が終了コード `0` で通過し、`docs/devnet/palw-release-readiness.md` に再現コマンド・バイナリ SHA-256・claim ID・ブロック hash・state root・実ディスク空き容量を記録して `RELEASE_CANDIDATE_VERIFIED` を宣言する。
  - **停止ゲート**: 公開有効化、QF1 `REVIEW_HOLD` 解除、VPS 配備は実行せず、ユーザーの別途承認待ちとして終了する。

---

## 4. ビルド・容量・報告の運用ルール

- **ビルド抑制**: Python ドリルのみの変更時は Rust バイナリを再ビルドしない。Rust 一括ビルド時は `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`（必要に応じて `line-tables-only`）を用い、`target/` の膨張を防ぐ。
- **容量保護**: ホスト実空き `12 GiB` 下限を厳守し、低容量時は実走を停止する。S3 台帳と既存 VM は絶対に削除しない。
- **台帳記録**: 各 Step 完了ごとに [palw-release-readiness.md](palw-release-readiness.md) へ、コミット hash・変更ファイル・バイナリ SHA-256・再現コマンド・終了コード・実測値・実空き容量・合格数（`x/5`）を追記する。
