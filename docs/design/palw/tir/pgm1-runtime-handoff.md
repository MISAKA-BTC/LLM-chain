# PALW 共通ランタイム 統合担当 Codex への引き継ぎ

2026-11-28。受け側は `t12-main-recovery` を基準に、まず Llama Dense と Mixtral MoE の既存 worker を署名済み EXEC に接続し、候補モデルを通常の採掘・検証経路で扱えるかを確認する。ランタイムの役割は Miner、選出 Panel、計算検証担当で正規計算を共有し、通常 Node にはモデル非保有で実行できる有界な局所検査を提供すること。QF1 の最大入力試験は完走済み。

## 持ち込む版と境界

| 項目 | 引き継ぎ時の値 |
| --- | --- |
| ランタイム元 | `/Users/wata/.codex/worktrees/pgm1-runtime-pre/MISAKA-testnet`、`codex/pgm1-runtime-pre`。最後の実装・試験コミットは `875840530`。その直後の引き継ぎコミットに本文と最適化ビルドの実測資料を収録 |
| 統合先 | `/Users/wata/.codex/worktrees/t12-main-recovery/MISAKA-testnet`、`codex/public-one-honest-vertical`。確認時の先端は `d677b28c4` |
| merge-base | `b97a4ba750866dc10185f019513ce4cc931cfc6c`。上記の二つの先端から見た固有コミットは元 419、先 925 |
| 重複 | merge-base 以降に双方が変更したパスは 1,736。うち docs 1,696、consensus 23、misaka 12、kaspad 2。件数は実際のマージコンフリクト数とは異なる |

統合先の最新先端と作業ツリーの変更を確認し、その先端から統合作業用ブランチを切る。ランタイムの実装取り込み単位は `misaka/palw/`。この配下でも `remote/src/tb1_exposure/exec_input/` は両側が変更しているので、ディレクトリ上書きを避け、呼び出し元・wire・受付時の規則を突き合わせる。過去コミットを選んで取り込むときは `git show --stat` で範囲外の変更を確認する。合意、daemon、Cargo.lock、RFC/ADR、リポジトリ全体の AGENTS は統合先の正本を基準にする。必要なランタイム資料だけ選択移植する。

以下は同じローカルリポジトリで実行できる読み取り専用の棚卸し。

```sh
src=codex/pgm1-runtime-pre
dst=codex/public-one-honest-vertical
base=$(git merge-base "$src" "$dst")
git rev-list --left-right --count "$src...$dst"
git diff --stat "$base" "$src" -- misaka/palw
comm -12 <(git diff --name-only "$base" "$src" | LC_ALL=C sort) \
         <(git diff --name-only "$base" "$dst" | LC_ALL=C sort)
```

## 再利用できる実測と未判定項目

| 対象 | 保存した結果 | 次に判定すること |
| --- | --- | --- |
| QF1 固定スケール | 1 入力＋1,024 判断、7,169＋1,024、8,192＋1 の独立 Panel 照合が完了。8,192 入力では TRACE 142,084,566 葉、約 9 時間 36 分。HF の元 5 シャードから 8.83 GB のモデルも再生成済み | 現行の採掘・検証期限への適合。公開状態は REVIEW_HOLD |
| QF1 残差タイル候補 | 単一 inventory の候補で別々の challenge を使った 6/6 試行の回答・停止・四 Root・Ticket が一致。品質は 4/6。反対語の 2 件は 8 判断で打ち切り | 必要なら同じ重み・入力で上限のみ 32 に変え、品質への影響を記録。別 class の composite 候補の logits 記録と区別する |
| Llama Dense | SmolLM2-135M と 360M の HF 取り込み、異なる descriptor、CPU・Metal、局所 Readout、再開を確認済み | 採用・発効したモデルで共通 EXEC に割り当て、claim・受賞・決済を照合 |
| Mixtral top-2 MoE | 日本語 tiny Mixtral で同じ worker、選択 expert の局所照合、四 Root・Ticket、再開を確認。短答品質は 0/6 | 同じ EXEC 経路の結合と、候補の品質を明示した BFT 審査 |

[モデル別の完了計画・実行例](pgm1-runtime-completion.md) ／ [Dense・MoE の独立算術再実行](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json) ／ [QF1 全 6 件の入力・生成・再検証](../../../evidence/palw/pgm1-common-runtime/qf1-portable-framed-replays.json)

**速度判定には release の値を使う。** M1 Max、33 入力・2 判断、prefill 幅 1、投影重みをキャッシュ、KV は SSD。8 回すべてで固定 Original を照合した。初回はモデルを開く時間を含む。秒単位。

| 役割 | CPU 初回 | Metal 初回 | CPU 再利用 | Metal 再利用 |
| --- | ---: | ---: | ---: | ---: |
| Miner | 21.95 | 48.39 | 8.76 | 37.63 |
| Panel | 21.48 | 50.55 | 8.54 | 38.46 |

この条件では CPU が速い。非最適化ビルドの速度比を採用判断に流用しない。実行時の外部負荷は制御していないため、期限適合は未判定。幅 32 の比較は途中で一時停止した。同じ Mac では親 PID 39277・子 PID 39512 が停止状態だった。再開・終了の際は PID とコマンドを再確認する。別担当のジョブを停止せず、単独測定の時間を調整する。引き継ぎ時の実空きは約 28 GiB。共有成果物を維持し、実空き 12 GiB の下限を守る。

[release の設定・計測値](../../../evidence/palw/pgm1-qf1-runtime/resident-33-token-release.json) ／ [原ログ](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-qf1-runtime/resident-33-token-release.zip)

## 受け側の作業順

1. **worker 境界を固定する。** 汎用 worker は `misaka/palw/sdk/src/bin/palw-tir-fp-worker.rs`、QF1 CLI は同ディレクトリの `palw-qf1-runtime.rs`。実装と既存 caller を並べ、モデル・descriptor・tokenizer、署名済み割当から得る入力・attempt・target、生成上限、出力・停止・Readout・四 Root・Ticket、Panel の期待値、局所開示、エラー応答の対応を固定する。既存 wire ID と受付済み claim の意味を保持する。
2. **Dense と MoE を統合先で先に回帰する。** 完了計画の `check_decoder_candidate.py` の実行例を使い、SmolLM2-135M と tiny Mixtral で HF 取り込みから CPU/Metal、独立 Panel、モデル非保有 Court まで通す。360M で重み・サイズ違いも確認する。既存の期待値と比較し、固定 target でのローカル試験とチェーン受付を区別して記録する。
3. **短窓・隔離 devnet の通常経路で結合する。** チェーン担当が進める Step 1～5 と合流し、BaseCompatible、BFT_DECISION、発効、実際の EXEC、claim、G14 選出 1 席の完全再実行、受賞と決済を同じ試行で追跡する。資料要求・反証・Court も該当経路で確認する。担当側に汎用 EXEC の接続点が未実装なら、その入出力を具体的に記録してチェーン側で解決する。全モデル係数は 1.0。公開有効化、REVIEW_HOLD 解除、VPS 配備は別承認。
4. **単独性能測定で残る差を判定する。** 判定に使う期限、モデル、入力、バッチ幅、release バイナリ、並列数と資源上限を先に固定し、claim 保存完了・Panel 完了・Court 資料生成の時間と RAM・VRAM・ディスクを記録する。既存の 8,192 入力の正しさ試験は、その経路に影響する変更があった場合に再実行する。

残作業の従来見積もりは統合前で 3～6 セッション相当。優先する完了条件は、正式対応・採用・発効したモデルで、モデル固有の Miner や Panel を増やさず通常経路を通せること。現在、Dense・MoE の本経路での受賞・決済と release GPU の性能目標は未達。元 Goal は一時停止状態で引き渡す。
