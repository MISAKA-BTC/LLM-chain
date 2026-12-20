# Miner・Panel・Validator 共通 PALW ランタイムの完了計画

Miner・Panel・計算検証担当 Validator は同じ不変のモデル仕様を読み、通常 Node はモデル全体を保持せずに局所検査を行えることを完了条件とする。仕様は重み・tokenizer・入力規則、整数演算、丸め、停止、Readout、TRACE、四 Root、Ticket、局所検査を固定する。CPU/GPU、タイル分割、バッチ幅、GPU・RAM・SSD の配置は実装側で選択する。

### 対象と見積もり

今回を含めて **追加 8 セッション相当**を初期見積もりとする。対象系列は Qwen3 fixed-scale QF1、Llama 系 Dense、Mixtral 系 top-k MoE。後二者は作業対象として選定し、正式対応の判定は全段階の証拠が揃ってから行う。初版の取り込み対象は HF config・safetensors・tokenizer と固定した変換条件。数値形式は整数 TIR（i8 投影重み、i16 活性を初期対象、蓄積・丸めは各 program で指定）。対象 backend は CPU 参照・高速 CPU・Apple Metal。別の GPU は実機で一致と資源制御を確認してから対応表に追加する。

| セッション相当 | 成果と合格条件 |
| --- | --- |
| 1 | Llama・Mixtral を同じ変換・推論入口で動かす。入力、校正、形式を固定して再変換し、CPU と予算付き重み読み込みの結果を比較する。 |
| 2 | 不変 descriptor から入力 adapter、数値・停止、Readout、Trace、検査規則を解決する。サイズ・重みが異なる同系列モデルの追加をデータで扱い、未対応演算は技術適合検査で理由付き拒否。 |
| 3 | Dense と MoE の重い演算・ルーティングを GPU で実行し、参照 CPU と全規範値、同点選択、意味論エラー、バッチ単独の一致を測る。 |
| 4 | GPU 常駐、GPU＋RAM、SSD からの実行を実モデルで比較。重み・KV・TRACE・一時領域を計上し、並列実行、中断・再開、容量不足、長時間運転を検査する。 |
| 5 | 各系列の登録仕様から共通 Miner が実入力で四 Root・Ticket・claim を生成する。独立 Panel と計算検証担当が再実行し、承認用メッセージまたは不一致資料を返す。 |
| 6 | 重みを全保持しない通常 Node で有界な Court 資料を開く。高速カーネルと独立した算術検査、手計算例、改変した中間値・欠落資料・別試行の拒否を各系列で確認する。 |
| 7 | 実 checkpoint と challenge 入力を固定し、各系列の回答品質、速度、claim 生成・Panel 再実行・Court 資料生成時間、RAM・VRAM・ディスクを測定。技術適合、費用、品質、既知リスクと未評価項目を BFT 審査資料へまとめる。 |
| 8 | 別担当のチェーンと隔離環境で BFT 採用・発効、claim、検証、当選権利の消費、受賞・決済を通す。正式な採用・発効と claim ごとの検証を個別に記録する。公開有効化は別途承認。 |

第 8 段階の結合先は RFC-0020 §4 に従い、成熟窓を事前固定した短窓・隔離 devnet とする。各モデルの BaseCompatible、BFT_DECISION と発効を確認した後、選出 1 席の完全再実行、公開資料要求・反証と Court 解決、通常の受賞・決済を担当チェーンの記録と照合する。旧 v9 の有償 close は過去の入出力の照合記録として保持する。実機試験では実空き 12 GiB を確保する。

セッション数は作業量の見積もりで、チェーンの発効や長時間の実機試験の待ち時間で変動する。以下に従来の QF1 工程とそのまま利用できる証跡を保持する。

11 月 28 日の QF1 上限 3 条件の独立照合後、残りを **3～6 セッション相当**と見積もる。最適化ビルドによる役割別の性能・資源測定と実運用条件の確認に 1～2、対象系列の局所検査・品質・正式対応表の最終回帰に 1～2、短窓 devnet の実登録・採用発効・選出 Panel の再実行から受賞・決済までの結合試験に 1～2。最後の工程は別担当の共通 EXEC 受理経路と固定された試行入力が揃ってから実測する。

### 実モデル別の到達点

| 固定した対象 | 生成と再検証で確認した範囲 | 採掘への接続状況 |
| --- | --- | --- |
| Qwen3-8B の固定スケール QF1 | CPU・Metal、低 RAM、四 Root・Ticket、Stop・End の局所検査。最大入力・最大生成・合計位置上限の 3 条件で独立 Panel と一致。 | private QF1 の署名済み EXEC と選出 Panel を三ピアで接続。公開状態は REVIEW_HOLD。 |
| SmolLM2-135M-Instruct | HF 取り込み、CPU 生成と予算付き Metal Panel、四 Root・Ticket、モデル非保有 Court、バッチ再開。 | ローカルの固定 target 判定まで確認。共通 EXEC による採用・発効後の結合試験が残る。 |
| SmolLM2-360M-Instruct | 同じ取り込み・worker・局所 Readout 検査の経路で別サイズを実行。低 RAM での再変換と採掘入力の FP32 比較を実施。 | 135M と異なる descriptor で、Ticket と固定 target の等値による落選・EOS 開示も確認。採用・発効・受賞が未確認。 |
| tiny_mixtral_ja_instruction | top-2 ルーティングを含む CPU・Metal 再実行、選択 expert の局所検査、四 Root・Ticket、バッチ再開。 | ローカルの固定 target 判定まで確認。共通 EXEC の結合試験が残り、短答の品質測定は 0/6。 |

QF1 の残差スケールをタイル別にした composite 候補は別 class として品質測定した。下記の候補試験・品質試験・三ピア実行に、対象モデル・数値形式・入力条件ごとの個別結果を収録する。

### BFT 審査担当に渡すランタイム測定資料

SmolLM2-135M と日本語 Mixtral の候補ごとに、元の HF revision・重み・tokenizer・PALW artifact、正規 descriptor、生成・停止・Readout 座標を固定した。資料は取得元の JSON とその SHA-256、CPU 生成・Metal Panel の観測、Court の局所検査、32 試行の時間・資源・Readout 比較を含む。短答 3 問を各 2 challenge で評価した整数版の正答は SmolLM2 が 4/6、日本語 Mixtral が 0/6 で、同じ入力を使った FP32 版の正答数もそれぞれ 4/6、0/6 だった。未知の試行の予測可能性、妥当な Ticket を得る最小費用、対象ネットワークでの BaseCompatible 判定は UNKNOWN とした。[SmolLM2 の審査資料](../../../evidence/palw/pgm1-common-runtime/runtime-review-dense.json)・[日本語 Mixtral の審査資料](../../../evidence/palw/pgm1-common-runtime/runtime-review-moe.json)

実行資源を記録する場合とチェックポイントを使う場合、共通 worker の `position_counts` は実行した入力位置・追加の decode 位置・復元した位置を個別に数える。日本語 Mixtral の第 32 claim を CPU Panel が独立に再実行した際、81 入力位置と 7 decode 位置を計算して 8 token を生成した。先頭 token は最後の入力位置で決まる。次のプロセスは同じ 88 位置を 32,644 バイトのチェックポイントから復元した。両方で元の四 Root・Ticket・Readout 行が一致した。審査資料の新規実行試験では、報告された位置数を割当の入力長と実際の生成長から照合する。[割当と復元時の計測](../../../evidence/palw/pgm1-common-runtime/assigned-panel-budget-moe.json)

別サイズの SmolLM2-360M も同じ資料生成経路で処理した。artifact・実行仕様・固定 target 付き試行は 360M 自身のものを照合し、同じ質問の整数版と FP32 版は両方 4/6。32 試行の生成側を独立 codec で照合した。全判断の Readout（983,040 バイト）を比較し、496 組のうち生成 ID 列が等しい組は 156、Readout 全体が等しい組は 0 だった。CPU 生成は 2,360.509 秒、独立 Metal Panel の全件再実行は 1,287.371 秒で完走した。3,498 位置・256 判断の提出記録を照合し、最大 RSS は順に 207,863,808 B と 228,753,408 B。独立したジョブから 32 件すべての Input Root を再構成し、モデルなしの検査器で全件の End と位置 101 の Readout 1 タイルを照合した。[連続運転・資源計測と再検査](../../../evidence/palw/pgm1-common-runtime/soak-32-dense-360m.json)[試行別の Readout](../../../evidence/palw/pgm1-common-runtime/core-readout-dense-360m.json)[SmolLM2-360M の審査資料](../../../evidence/palw/pgm1-common-runtime/runtime-review-dense-360m.json)

360M の第 32 claim では CPU Panel を 4 判断目の保存直後に強制終了し、別プロセスの Metal Panel で同じ出力先への再開を確認した。4,330,588 バイトの保存資料から 105 位置を復元し、残り 4 位置を実行して EOS に達した。元の全 Readout 行・生成 ID・四 Root・Ticket に一致し、中断時の一時ディレクトリも回収された。保存済みの 4 判断目の提出 Readout を 1 レーンだけ変えた場合は、復元中に位置 104・レーン 959 の不一致を検出し、Panel の結果を公開する前に終了した。[割当・中断と再開・不一致の記録](../../../evidence/palw/pgm1-common-runtime/soak-32-dense-360m.json)

連続試験の審査資料を再生成する際には、`decoder_review_material.py` の `--soak-panel` に保存した Panel 報告、`--soak-jobs` に割当ジョブ、`--soak-readout` に元の Readout を渡せる。閾値付きの連続試験では `--soak-fixed-target` にそのバッチの割当閾値を渡す。各 Ticket を閾値と比較して再検査し、厳密に下回った件数を記録する。360M の 32 件について、審査側の codec が各 claim の四 Root と Ticket を再構成し、試験集計の試行 ID・生成 ID・停止理由・入力長・Ticket と照合した。

360M の先頭試行を Metal Panel が独立に再実行し、最初の判断で token 504 の logit 272871770 を局所再計算した。重みをファイルから読む資料作成の最大 RSS は 9,256,960 バイト。モデルを持たない Court は、提出値を 1 増やして Ticket を再生成した反証資料から同じ差を検出し、異なる Ticket に対する資料の使用を拒否した。[360M の局所裁定記録](../../../evidence/palw/pgm1-common-runtime/court-projection-360m.json)

候補試験は実行に使った PALW artifact と tokenizer を SHA-256 で再照合し、それぞれのファイル長とファイルシステムの割当バイト数を報告する。生成側・Panel が保存した出力は別計上する。3 候補を同じ方法で測り、SmolLM2-135M は実採掘入力の全記録と Readout を照合して公開時の値も確認した。[モデル別の論理容量・割当容量と公開出力](../../../evidence/palw/pgm1-common-runtime/model-storage.json)

共通 worker の候補試験を実行した後、次のコマンドでローカル測定を対象へ結び付ける。品質、連続運転、Readout 比較の各入力は任意で、省略した測定は UNKNOWN となる。descriptor の正規バイト列・フレーム・生成規則を再構成し、測定資料間の識別子、短答の採点、同じ試行の出力と Ticket、Readout ペア数を照合する。

```sh
p=docs/evidence/palw/pgm1-common-runtime
python3 -B misaka/palw/tir/lower/tools/decoder_review_material.py \
  "$p/quality-suite.json" dense "$p/candidate-technical-trials.json" \
  --quality "$p/quality-dense.json" --soak "$p/soak-32-dense.json" --readout "$p/core-readout-dense.json"
```

### 共通経路の実装と測定

HF キャッシュと同じシンボリックリンク構成で SmolLM2-135M と tiny Mixtral を再取り込みし、両方で固定済み成果物全体の SHA-256 と実行仕様 ID の一致を確認した。tokenizer はファイルから逐次ハッシュする。明示したファイルが欠けた場合と優先リンクが切れた場合は、どちらも既存成果物を保持して変換を終了した。[リビジョン・識別子と試験結果](../../../evidence/palw/pgm1-common-runtime/tokenizer-import.json)

PALWTIR1 の再取り込みは同じファイルシステムで新しいファイルを組み立て、指定された入力の固定条件を再確認してから既存ファイルと置き換える。Llama・Mixtral の fixture で、保存済み chunk の 1 byte を同じ長さのまま変更すると、再変換は失敗し、以前の成果物の digest と他ジョブのファイルを保持した。保存を要求しない chunk は変換ごとの一時領域に置く。保存する場合は同一プロセス内の 8 writer が同じディレクトリに計 64 chunk を並列に書き、全件を読み戻した。

macOS で SmolLM2-135M と日本語 tiny Mixtral の変換プロセスを、chunk 書き込み中と PALWTIR1 組み立て中にそれぞれ SIGKILL した。4 回とも直前に使用できていた成果物を保持した。同じ保存先で再試行すると、終了した変換の一時領域を回収し、固定済み SHA-256 と一致するモデルを再生成した。共有ストアにあった別ファイルも保持した。Unix の回収処理は一時ディレクトリの識別子とロックを照合し、稼働中の変換を保護する。試験の対象はプロセスの強制終了で、電源断は未測定。[中断した段階・回収対象の論理バイト数・再生成結果](../../../evidence/palw/pgm1-common-runtime/import-recovery.json)・[再実行用コマンド](../../../../misaka/palw/tir/lower/tools/check_import_recovery.py)

両モデルの `--keep-chunks` 取り込みでは、保存済みの 4 MiB チャンクの最終バイトを変更した。従来の再取り込みは同じ長さのチャンクを再使用して組み立てで失敗した。現行版は変換した重みと保存内容を小さなバッファで比較し、異なるチャンクを置き換える。再取り込みは SmolLM2 が 15.57 秒、Mixtral が 22.71 秒で完了し、両方とも元と同じ SHA-256 のモデルになった。組み立て時は、開いたチャンクの長さを照合してから最大 4 MiB の領域で読み、アドレスと一致したデータを書き出す。[取り込みの復旧試験](../../../evidence/palw/pgm1-common-runtime/import-recovery.json)

`palw-tir-convert` の出力を `palw-tir-generate` で開き、重み予算を `--weight-budget-bytes`、Metal のバッファ予算を `--metal-buffer-bytes` で指定できる。予算はそれぞれ重みストアとデバイスバッファを対象にする。CPU の通常配置と予算付き配置は同じ推論処理を呼ぶ。`--integer-logits` は全語彙の整数 logits を位置順に i64 little-endian で書き出す。テンソル全体の f32 変換による差の消失を避け、失敗時は直前の完了ファイルを保持する。

```sh
cargo build --locked -p misaka-palw-tir-lower --features node-runtime,metal --bin palw-tir-convert --bin palw-tir-generate
python3 misaka/palw/tir/lower/tools/check_decoder_residency.py target/debug --metal-buffer-bytes 8388608
```

Llama と Mixtral の小規模 HF fixture は 1・3 スレッドの再変換で系列ごとに同一ファイルとなり、常駐・ストリームで生成トークンと全 8 位置の整数 logits が一致した。Mixtral は小さい重みもページングする設定（`--pin-below-bytes 0`）で、専門家の行を 118,346 バイト読み、キャッシュから 2,137 回追い出した。このサイズでは Metal を選択しても GPU コマンド数は 0。[両系列の測定](../../../evidence/palw/pgm1-common-runtime/llama-mixtral-fixtures.json)

学習済み SmolLM2-135M-Instruct の固定 HF revision を変換し、180,336,256 バイトの artifact を得た。CPU は重み予算 74,112,822 バイトで常駐時と同じ 2 応答を生成した。別の 8 位置の照合では CPU、Metal、重みストリーム＋Metal の全整数 logits が一致。Metal は各 1,681 コマンドを実行した。回答例は 12 トークン上限で首都問題は正答、加算問題は最終数値を出す前に上限に達した。採掘 challenge 入力については下の対照試験を実施した。[実モデルの入力・出力・実測](../../../evidence/palw/pgm1-common-runtime/smollm2-135m-instruct.json)

学習済みの日本語 Mixtral（8 層、6 専門家から 2 つを選択）でも、CPU・Metal と重み常駐・SSD 読み出しを組み合わせた 4 構成で、2 問の生成列と 8 位置 × 35,000 語の整数 logits が一致した。Metal は各生成実行でバッチ内の行列ベクトル積を 2,208 回処理した。重み予算 96,164,864 バイトの構成では、生成中に選択した専門家などの行を計 1,682,988,540 バイト読み出した。M1 Max での decode は常駐 CPU 2.20、常駐 Metal 4.10、SSD 併用 CPU 0.88、SSD 併用 Metal 0.99 位置/秒（ほかの処理と同時実行）。校正の遅延読み込み閾値とスレッド数を変えた再変換で artifact 全体が一致した。同じ 2 問を元の FP32 checkpoint で greedy 生成すると、首都・加算ともに整数版と同じ誤答を返した。採掘 challenge を加えた対照試験の結果は次節に記す。[入力・回答・実測値](../../../evidence/palw/pgm1-common-runtime/tiny-mixtral-ja-instruction.json)

Metal の予算付き decoder は `--metal-shared-weights` で、専用のホストページにある投影重みを GPU が直接参照できる。使用には `--metal-buffer-bytes` と `--weight-budget-bytes` を指定する。候補試験では同じフラグを Panel に渡せる。小さいタイルやページの共有条件を満たさない重みは通常のコピー経路を使う。

M1 Max・Metal heap 8 MiB で 2 入力・計 8 位置の全語彙 logits を照合した。SmolLM2-135M（重み 96 MiB）では、共有を有効にすると重みコピーが 849,348,610 B から 2,050 B になり、849,346,560 B を直接参照した。日本語 tiny Mixtral（重み 96,164,864 B）では 847,669,250 B から 589,826,050 B になり、257,843,200 B を直接参照した。両系列とも常駐・予算付きコピー・予算付き共有の全構成で CPU の全整数 logits と一致した。ここで測った削減量は転送バイト数で、採掘速度や SLA の判定には別に所要時間を使う。[配置ごとの転送量・GPU 処理件数と logits の識別子](../../../evidence/palw/pgm1-common-runtime/metal-transfer-counters.json)

`--metal-shared-weights` を指定すると、同じ入力列の中で Metal が専用ホストページの登録を再利用する。登録は GPU の既存予算に計上し、入力列の処理を抜けると解放する。M1 Max・8 MiB の Metal 予算で、各 2 入力・8 位置の全語彙 logits が CPU と一致した。ページ登録の再利用は SmolLM2-135M で 1,678 回、日本語 Mixtral で 342 回。終了時の登録と GPU 履歴の保持量は両方とも 0 B だった。[GPU の予約・コピー・再利用と logits の照合](../../../evidence/palw/pgm1-common-runtime/metal-record-registrations.json)

入力列内で登録を再利用する Metal Panel で、SmolLM2 と日本語 Mixtral の固定採掘入力各 1 件を再実行した。CPU 原本の全位置・生成列・Readout・四 Root・Ticket と一致し、別プロセスのモデル非保有検査器で両件の End を照合した。[GPU 予算・保持量と claim ごとの照合結果](../../../evidence/palw/pgm1-common-runtime/registered-framed-panel.json)

共有ページを使う Metal Panel で、固定済みの CPU 原本から両系列 1 件ずつの HEX64 採掘入力を独立再実行した。どちらも全位置の Trace、生成列、Readout、四 Root・Ticket が一致し、別プロセスがモデル重みなしで End を検査した。[モデル別の Ticket・開示サイズ・転送量](../../../evidence/palw/pgm1-common-runtime/metal-shared-framed-panel.json)

SSD から繰り返し読む投影行は `--projection-cache-bytes` で重み予算内に保持できる。モデルを開いて各重みを認証する走査中に、保持可能な完全な行をコピーする。固定の常駐重み、選択 expert の領域、読み込み中の領域、ステージングを先に確保するため、指定したキャッシュ上限に対して実際の割当がゼロになる場合もある。候補試験は CPU 生成側と Panel にそれぞれ `--producer-projection-cache-bytes`・`--panel-projection-cache-bytes` を指定できる。

8 位置の全語彙 logits 試験で、SmolLM2 は総重み予算 128 MiB のうち 16,777,152 B を保持し、推論中の投影読み出しを 134,217,216 B 削減した。Mixtral は 128 MiB では投影キャッシュへの割当がゼロ、256 MiB では 16,776,960 B を保持して 134,215,680 B 削減した。いずれも CPU の全整数 logits と一致した。数値は executor が要求した読み出しで、物理 SSD の I/O は別の測定値である。[配置予算・読み出しと出力の照合結果](../../../evidence/palw/pgm1-common-runtime/hybrid-decoder-projection-cache.json)

`--record-resources` は worker ごとに OS が計上したストレージの累積読み書きも採取する。macOS は Darwin の process rusage、Linux は /proc の read_bytes・write_bytes を用いる。soak レポートの `storage_read_bytes.interval_bytes` と `storage_write_bytes.interval_bytes` は初回と最終のレコード境界の差で、境界を取得できなければ null になる。モデルを開く前後や公開完了後まで含むプロセス全期間の I/O、システム全体の SSD 書き込み量はこの差からは分からない。

生成側と Panel がローカルの job を公開し終えると、`--record-resources` は `decoder publication` を標準エラーに記録する。`worker_to_publication_us` は引数解析直後から、結果を排他的に配置して親ディレクトリの同期が成功するまでの経過時間。`finish_report_us` は最終レポートの組み立て、`publish_us` はファイル同期・設定された保持予算の確保・配置とディレクトリ同期に要した時間である。チェーンの claim 受付や受賞には別の時計を使う。macOS の小規模 CPU 試験（6 件、408 位置）で、生成側 2.623 秒・Panel 2.549 秒で同期を完了し、公開処理は両者とも約 18 ms だった。[各境界・公開後の OS 観測値](../../../evidence/palw/pgm1-common-runtime/local-publication-io.json)

同じキャッシュ設定を使った実採掘入力の Panel 再実行でも、CPU 原本の全位置、Readout、生成列、四 Root・Ticket が一致した。モデルを持たない検査器で End を照合し、キャッシュが有効なまま両系列の局所検査まで通った。[元の試行、キャッシュ使用量、開示と照合](../../../evidence/palw/pgm1-common-runtime/hybrid-framed-panel.json)

通常推論でも `--kv-host-bytes` と `--kv-disk-bytes` で入力ごとに KV をファイルへ退避できる。`--prompts` の greedy 生成と `--sequences` の全語彙 logits 出力が、採掘ジョブと同じ KV ページャおよび共有予算を使う。SIGINT は終了値 130、`--deadline-ms` の期限切れは 124 を返す。teacher-forced レポートの `file_kv` には、KV を使った入力列数と、同時使用したホスト payload・論理ファイルの最大バイト数が入る。

SmolLM2-135M は CPU、日本語 Mixtral は Metal でホスト KV 16 MiB・ディスク KV 64 MiB に制限した。各モデル 2 入力の生成列の先頭 2 トークンと、別の各 8 位置の全整数 logits が、既存の CPU 常駐実行と一致した。ディスク上限 1 B での拒否は既存出力を保持し、予算を戻すと両モデルとも成功した。[各モデルの識別子・KV 使用量・拒否理由](../../../evidence/palw/pgm1-common-runtime/inference-file-kv.json)

通常推論・teacher-forced 推論・採掘の Metal worker は、`--device-pool-directory` と `--device-pool-bytes` で同じ GPU 予算を共有できる。日本語 Mixtral の通常推論が 8 MiB の枠を予約して入力待ちの間、同額を要求した採掘 worker は結果を書かずに終了した。入力待ちの worker を SIGINT で終了すると、同じ採掘コマンドが 8,688 回の GPU 処理を実行し、過去の CPU 原本の全位置・生成列・Readout・四 Root・Ticket と一致した。[予約競合と再試行の実測](../../../evidence/palw/pgm1-common-runtime/inference-device-contention.json)

GPU 受付・入力パイプの一時保存・KV scratch 予約・公開時の保持容量が不足すると、生成 CLI は標準エラーの `decoder refusal` 行に JSON を出す。`requested_bytes` は今回の追加要求、`resulting_lease_bytes` は予約後に必要な合計額、`available_bytes` は台帳をロックして観測した空き容量である。要求がその優先度の上限に入る場合は `retry_condition=capacity_available`、要求または容量の変更が必要なら `change_request_or_capacity` を返す。取消・期限切れの終了コードはそれぞれ 130・124。

### 外部 wgpu ワーカーで共通 decoder の投影を実行する

`palw-tir-generate` に `--projection-helper /path/to/palw-tir-gpu-helper --projection-tile-bytes 524288` を渡すと、対象となる i8 重み × i16 活性の整数投影を子プロセスへ渡す。対象外の演算は CPU が担当する。生成・teacher-forced・Panel 再実行が同じ入口を使い、レポートの `projection_worker` に実際の adapter、応答済み dispatch 数、往復バイト数を記録する。候補試験では、`--producer-projection-helper`・`--producer-projection-tile-bytes` または対応する `--panel-…` を指定する。指定した役割で実際に GPU 応答を確認し、helper の SHA-256 を保存する。

統合メモリ機ではホスト台帳で helper の転送作業領域を予約できる。external helper の `--device-pool-directory` と `--device-pool-bytes` は独立した GPU メモリのあるアダプタに対する予約で、統合メモリの M1 Max で指定すると起動時に拒否される。M1 Max の Metal adapter でホスト台帳 512 MiB、weight tile 512 KiB とした場合、各モデル 2 入力・8 位置で CPU の全語彙の整数 logits と一致した。応答済み GPU dispatch は SmolLM2-135M が 2,408 回、日本語 Mixtral が 1,856 回。別の障害試験では起動期限切れと投影中の worker 終了で既存の logits 出力を保持し、どちらも子プロセスを回収した。[照合値・配置・転送・異常終了](../../../evidence/palw/pgm1-common-runtime/wgpu-decoder-projections.json)

学習済み日本語 Mixtral の HEX64 採掘入力（81 token）では、M1 Max の wgpu 生成側が 20,416 回の GPU dispatch を完了し、CPU Panel が独立再実行した。8 個の生成 ID、四 Root、Ticket は保存済みの同一試行と一致した。モデル非保有の検査器は End と Readout の開示を確認し、別 Ticket への転用を拒否した。同じ入力・予算で役割を入れ替えても全記録と開示資料が一致した。同時負荷下で、生成は CPU 169.380 秒・wgpu 282.486 秒、Panel は CPU 167.668 秒・wgpu 286.288 秒。外部 helper への送信は生成だけで 9,336,780,288 バイトあり、この構成は双方で CPU より遅かった。[試行と局所検査の記録](../../../evidence/palw/pgm1-common-runtime/wgpu-framed-moe.json)

SmolLM2-135M も 102 入力・8 判断の同一試行で CPU と wgpu の役割を交換し、全記録・四 Root・Ticket・End と Readout の資料が一致した。M1 Max の生成は CPU 407.385 秒・wgpu 505.268 秒、Panel は CPU 436.248 秒・wgpu 488.817 秒。両 GPU 実行で各 32,809 dispatch を確認した。[同一役割の実測と開示座標](../../../evidence/palw/pgm1-common-runtime/wgpu-framed-dense.json)

`--projection-min-weight-bytes` は、指定量より小さい i8 投影を CPU で計算する。比較対象のサイズは executor が渡した連続重み領域で、helper 転送用のタイル分割前に判定する。未指定時は従来の配置を使う。候補試験では役割ごとに `--producer-projection-min-weight-bytes`、`--panel-projection-min-weight-bytes` で指定できる。M1 Max の teacher-forced 8 位置では、SmolLM2-135M（下限 512 KiB）の送信バイトが 25.02%、日本語 Mixtral（下限 1 MiB）が 9.31% 減り、両方で全語彙の整数 logits が常駐 CPU と一致した。Dense で下限を 1 MiB にすると同じ結果を全量 CPU で得た。GPU dispatch はゼロで、この設定は GPU 実績の対象外となる。試行の境界では推論プロセスと helper を個別に観測する。2 件の fixture で helper の RSS は最大 29,032,448 バイト、区間ディスク読み込みは 16,384 バイトだった。[設定別の転送量・GPU 時間標本・整数出力とメモリ観測](../../../evidence/palw/pgm1-common-runtime/wgpu-projection-threshold.json)

日本語 Mixtral の実採掘入力（81 入力・8 判断）でも、生成側の下限を 1 MiB にすると転送は 9,336,780,288 から 8,467,171,328 バイト、GPU dispatch は 20,416 から 16,896 回になった。独立 CPU Panel と全記録・Readout が一致し、End と Readout の局所検査資料は下限なしの試行と同一だった。同時負荷下の生成は 253.916 秒、Panel は 170.557 秒。[同一採掘入力の測定結果](../../../evidence/palw/pgm1-common-runtime/wgpu-projection-threshold.json)

SmolLM2-135M の同一採掘入力（102 入力・8 判断）では、Panel の下限を 512 KiB にすると GPU dispatch は 32,809 回から 19,620 回、要求の転送量は 11,593,955,912 バイトから 8,693,229,600 バイトになった。同時負荷下での Panel 再実行は 488.817 秒と 375.442 秒。全記録、Readout、Ticket、End・Readout の開示バイト列が一致した。1 MiB ではこの入力の Panel は全投影を CPU で処理し、GPU 実行を要求する候補試験はその構成を拒否した。[Panel の転送量・helper プロセスのメモリ・開示結果](../../../evidence/palw/pgm1-common-runtime/wgpu-projection-threshold.json)

### 同じ Llama 系列への別サイズの追加

学習済み SmolLM2-360M-Instruct（32 層・hidden 960・KV 5 heads）も、135M と同じ HF 変換器・4 校正列・128 位置窓・tokenizer・入力フレームで取り込んだ。重みとグラフから固有の decoder digest が得られ、135M の digest を指定した実行は推論前に拒否された。変換器は埋め込みの該当行を直接読み、キャッシュに収まらない密行列は出力行を最大 4 MiB ごと（1 行が大きい場合は 1 行）に読み出して積和を計算する。MoE の expert 軸内をスライスする重みも行範囲のまま取得する。

360M の校正統計 612 箇所と 416.2 MiB の変換済みファイルは、変更前・埋め込み行読み・埋め込み行読み＋密行列分割の 3 実行でそれぞれバイト一致した。後二者はともに 2 スレッド・校正キャッシュ 128 MiB で、変換プロセスの最大 RSS は 747,732,992 B と 184,778,752 B。M1 Max で他のジョブも動作中の実測である。

FP32 の品質比較では、固定した重み・設定と、指定があれば索引および生成設定だけを参照モデルに渡す。共有 HF キャッシュにある別の adapter 設定が読み込まれることを防ぐ。SmolLM2-135M と日本語 Mixtral で採掘入力各 6 件・対照各 3 件をこの方法で再生成し、保存済みの FP32 トークン列と全件一致した。

HF の shard index を使う場合は、通常のディレクトリ、遅延ロード用ヘッダー、range 読み出しの各入口で `weight_map` と実ヘッダーを照合する。名前だけ合っていて割当先の shard が違う場合と、列挙されていないテンソルが含まれる場合は、重みデータを読む前に原因を返す。SmolLM2-360M の固定重みをテンソル名順で交互に 2 ファイルへ分割し、同じ 4 入力で再校正・再変換した。612 箇所の校正統計と 436,395,264 B の `PALWTIR1` は、元の単一ファイルからの出力と全バイト一致した。[分割条件・shard・校正・変換結果のハッシュ](../../../evidence/palw/pgm1-common-runtime/smollm2-360m-shards.json)

分割変換は、チェックポイントの軸を平坦化する前に、宣言された全軸との一致を検査する。同じ行数・列幅になる余分な軸を含む場合も、校正・変換の両経路で重みを読む前に形状不一致を返す。

MoE の行単位変換では、各層・各パラメータの全 expert の形状を初回に検査し、同じチェックポイントからの後続読み出しに再利用する。512 expert の回帰試験で、先頭・中央・末尾の行読みで全ヘッダーを再走査せず、範囲外を拒否することを確認した。99 個の HF fixture で、1 行ずつ・複数行ずつ・全量の各変換が従来のファイルと全バイト一致した。1 行設定では 230,096 ブロック。変換試験全体の所要時間は変更前 550.28 秒、形状再利用時 104.57 秒（debug ビルド、同一 M1 Max 上で他の試験も実行中）。遅延読み出しの重みストアはチェックポイントの借用期間に束縛し、その期間を越えた参照の持ち出しをコンパイル時に拒否する。

別の 24 層・268 MB の BF16 checkpoint を用いた割当計測では、校正と変換にそれぞれ 32 MiB の予算を設定した。校正の追加 heap は常駐読みの 97.5 MiB から行読みの 11.7 MiB になり、変換・組立は最大 16.7 MiB だった。両段階の予算を `streaming_budget` テストで検査する。数値はプロセスの RSS とは別に計測した追加 heap である。

SmolLM2-360M の質問 3 件を challenge なしで 1 回ずつ、別の 64 桁 challenge で 2 回ずつ実行した。整数と HF FP32 は challenge 付き全 6 件で EOS を含む出力列が一致した。採点規則での正答は両方とも 4/6、challenge なしでは 2/3。これは指定した短い質問と 8 token 上限の測定値である。[問い・採点・モデル設定](../../../evidence/palw/pgm1-common-runtime/quality-suite-360m.json)・[全入力と両モデルの回答](../../../evidence/palw/pgm1-common-runtime/quality-dense-360m.json)

分割 safetensors の品質比較では、suite の `source_files` で config、index、全 shard の名前・バイト数・SHA-256 を固定する。インデックスの参照先と固定済み shard 集合も照合する。SmolLM2-360M を 2 shard に分けて元の HF 実装で FP32 推論したところ、採掘入力 6 件・対照 3 件すべてで単一ファイル版と生成 token が一致した。同じ 9 入力で PALW の整数生成と分割元重みの FP32 の品質試験も完走し、採掘入力 6 件の Ticket・停止理由・採点と、対照 3 件の出力が先行試験に一致した。Transformers が要求する空の `metadata` を欠く index は一時ディレクトリで補い、元のファイルと tensor の配置を保持する。品質比較の `--max-fp32-weight-bytes` は重みをロードする前に各 tensor の形状と型から展開量を計算する。単一版と 2 分割版の必要量はともに 1,447,284,480 B で、1 B 小さい指定を拒否した。KV・活性・ライブラリを含むプロセス全体の使用量は別に扱う。[分割モデル用 suite](../../../evidence/palw/pgm1-common-runtime/quality-suite-360m-shards.json)・[入力別の FP32 照合結果](../../../evidence/palw/pgm1-common-runtime/quality-fp32-360m-shards.json)

135M と同じ 102 トークンの HEX64 入力に対して、360M の CPU 生成と Metal Panel の全面再実行が四 Root・Ticket を含めて一致した。重み予算 240 MiB の Panel は重み全体読み込み 0 回、Metal 対象演算 36,192 回。回答は `The capital of France is Paris.` と EOS で、元の HF 重みによる CPU FP32 と全 8 token ID が一致した。通常 Node の検査器は最初の Readout 開示を照合し、異なる Ticket を拒否した。採用・発効・受賞はこの試験の対象外。[取得元と固定 revision](https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct/tree/a10cc1512eabd3dde888204e902eca88bddb4951)・[変換ハッシュ・実行費用・局所検査](../../../evidence/palw/pgm1-common-runtime/smollm2-360m-instruct.json)

### 採掘 challenge 下の回答品質

各モデルの言語に合わせて、首都・加算・反対語の 3 問を用意した。同じ問題で試行値を 2 通りに変え、HEX64 入力 6 件を実行した。対照 3 件は同じフレームから試行値の 64 桁だけを抜いた。生成上限は 8 トークン。整数版は固定 artifact を Metal で実行し、元の HF 重みの FP32 版には同一の token ID 列を渡した。整数版では実際の Trace・Readout を取得し、四 Root と Ticket を独立した codec で照合した。質問と受理表現は実行前に固定している。[質問・受理表現・重みと tokenizer の identity](../../../evidence/palw/pgm1-common-runtime/quality-suite.json)

| モデル・入力 | 整数版の受理表現一致 | FP32 の受理表現一致 | 整数版と FP32 の生成 ID 列一致 |
| --- | ---: | ---: | ---: |
| SmolLM2-135M・64 桁あり | 4/6 | 4/6 | 4/6 |
| SmolLM2-135M・64 桁なし | 2/3 | 2/3 | 2/3 |
| tiny Mixtral 日本語・64 桁あり | 0/6 | 0/6 | 5/6 |
| tiny Mixtral 日本語・64 桁なし | 0/3 | 0/3 | 2/3 |

SmolLM2 の整数版は加算に両試行とも `Two plus three is 5.` と正答した。この表記は事前の受理表現に含まれず、自動集計では両方とも失点する。回答を読むと 6 件すべてが正答だった。FP32 版は加算の結論に達する前に生成上限に到達した。整数版・FP32 版とも各問の出力は 2 試行で同一だった。日本語 Mixtral は全 3 問で試行値を変えると生成列が変わり、首都・数値・反対語を答えられなかった。1 件は `f1` で始まる challenge に `f1、f1、f1` と出力した。いずれも 3 問・短い生成上限での観測で、一般的な品質、計算省略への耐性、採用可否はこの測定から確定しない。[SmolLM2 の全回答と ID](../../../evidence/palw/pgm1-common-runtime/quality-dense.json)・[Mixtral の全回答と ID](../../../evidence/palw/pgm1-common-runtime/quality-moe.json)

QF1 8B の native producer でも同じ英語 3 問を実行した。固定済みの 64 桁フレーム・2 試行・生成上限 8 で、事前の受理表現に一致したのは **0/6**。全 6 回で生成上限に達し、出力を読んでも首都・加算・反対語のいずれにも正答していない。それぞれの質問で試行値によって応答が変わった。入力・回答・Readout の各 Root、計画から導く Trace 件数、Ticket を独立した参照コードで確認した。6 件の Trace 全量の独立再実行、元の浮動小数点重みとの比較はこの集計に含まれない。Metal 実行部は 1 件 241～363 秒、モデルを開く時間は各約 49 秒だった。[QF1 の全回答・固定 ID・時間・資源測定](../../../evidence/palw/pgm1-common-runtime/quality-qf1.json)

```sh
python3 -B misaka/palw/tir/lower/tools/measure_qf1_quality.py "$new_reports" "$tokenizer" --runtime target/debug/palw-qf1-runtime --model "$model"
# 保存済みの 6 件の入力・実行報告・長さ別計画を監査する
python3 -B misaka/palw/tir/lower/tools/measure_qf1_quality.py "$new_reports" "$tokenizer"
```

固定スケールの QF1 8B では、同じ質問に異なる 64 桁の challenge を与えた 3 ペア（各 2 試行）について、Readout の正規値 `z` と生成 token 列を比較した。3 ペアとも双方が異なった。各 `z` を元の Readout Root と Ticket に照合し、同じ質問の他方の `z` へ差し替えた試験は Readout Root の不一致で拒否された。再検査は `measure_qf1_quality.py "$reports" "$tokenizer" --measure-readout` で実行できる。未知の challenge の予測可能性や省略計算の費用はこの 3 ペアからは決まらない。[試行・Ticket・Readout の対応](../../../evidence/palw/pgm1-common-runtime/core-readout-qf1.json)

QF1 の対照では、各問の第 1 試行と同じ試行値・テンプレート・質問・生成上限を使い、入力列から 64 桁だけを除いた。3 問とも上限の 8 token に達し、受理表現一致は **0/3**。出力を読んでも 3 問に正答していない。したがって今回の誤答は challenge の 64 桁を取り除いても再現する。固定小数点変換、入力テンプレート、元のモデルのどこに原因があるかはこの比較では判定できない。同じ測定コマンドに `--without-digits` を付けると、対照の実行または保存済み報告の監査ができる。[対照 3 問の全入力・回答・Ticket](../../../evidence/palw/pgm1-common-runtime/quality-qf1-control.json)

同じ QF1 artifact の量子化済み重みと行スケールを読み、Hugging Face の Qwen3 を FP32 で実行した。質問・token ID・停止規則・生成上限は native と共通。首都・加算は全試行で正答し、事前の受理表現との一致は 64 桁あり **4/6**、なし **2/3**。反対語は答えを言い切る前に 8 token に達した。同じ FP32 計算で各ブロック末尾の残差だけを QF1 の対称範囲（±32767/32768）に収めると、一致は **0/6・0/3** に落ちた。9 入力の prefill では、第 1 層の出力 3,354,624 成分中 9,981、最終層では同数中 3,147,538 がこの範囲を超えた。この範囲制限だけで当該 3 問の劣化は再現する。固定小数点版の他の演算や元の BF16 checkpoint との差は、この実験では個別に測っていない。[全回答・層別の範囲超過数](../../../evidence/palw/pgm1-common-runtime/quality-qf1-fp32-residual.json)

```sh
python3 -B misaka/palw/tir/lower/tools/compare_qf1_residual_quality.py "$model" "$tokenizer" --device mps
```

同じ固定重みへ 64 成分ごとの残差スケールを付加した composite 候補（class `2f16e918…`）を、同じ 9 入力で整数実行した。事前指定の受理表現に一致したのは 64 桁あり **4/6**、対照 **2/3**。首都と加算は 6 回とも FP32 比較実装と停止まで全 token ID が一致した。反対語は 3 回とも `The opposite of **hot** is **` で 8 token 上限に達した。全 9 件で Metal の対象演算が実行され、CPU への引き戻しは 0 回だった。この測定は回答品質の比較であり、この composite class は既存の Court サイズ検査で上限を超えている。[9 件の回答・logits のハッシュと GPU カウンタ](../../../evidence/palw/pgm1-common-runtime/quality-qf1-residual-tiles.json)・[class 別の Court 評価](../../../evidence/palw/mas1-qf1-native-2026-11-21/qf1-native-tile-artifacts.json)

```sh
zstd -dc docs/evidence/palw/mas1-qf1-native-2026-11-21/qf1-residual-tiles.section.zst > "$section"
python3 -B misaka/palw/tir/lower/tools/check_qf1_tile_quality.py "$reports" "$tokenizer" \
  --runtime target/debug/palw-qf1-runtime --model "$model" --section "$section"
```

64 成分ごとの残差スケールを持つ QF1 候補の単一ファイル（8,835,229,568 bytes、class `b1da96d1…`）を通常の `plan`・`replay`・`trace` で扱える。worker は固定した変換 recipe・program・layout・tokenizer・重みの全 inventory を照合する。既存の固定スケール QF1 とこの候補は別の descriptor を持つ。1 入力・1 判断で CPU が保存した Original を Metal が独立再実行し、19,862 件の Trace を含む四 Root と Ticket が一致した。Readout と KV の局所 checker は `--portable-tiles` でこの候補の descriptor を選ぶ。保存した資料だけで Readout chunk と先頭層の K・V の開示を照合し、ゼロに置き換えた K と、別 descriptor の Init を拒否した。ファイル配置はランタイムの選択で、公開のモデル採用・発効はチェーン担当の範囲となる。[CPU・Metal の四 Root とモデル非保有での局所検査](../../../evidence/palw/pgm1-common-runtime/qf1-portable-tile-court.json)・[固定された portable artifact](../../../evidence/palw/mas1-qf1-native-2026-11-21/qf1-native-tile-artifacts.json)

同じ portable 候補に首都を尋ねた 64 桁ありの第 1 試行は、112 入力から `The capital of France is Paris.` と EOS を生成した。独立プロセスで 2,084,052 件の Trace と四 Root・Ticket を照合した。同じ 112 入力を composite 候補の CPU に重み予算 256 MiB で与えると、8 判断すべての全語彙 logits が composite の Metal 報告と一致し、生成 token ID と EOS は portable 候補とも一致した。重み 256 MiB、Metal heap 8 MiB、SSD KV で、モデルを開いた後の生成は 266.355 秒、Panel 再実行は 256.070 秒、GPU から CPU への再試行は両方とも 0 回だった。[入力・回答 ID・四 Root・実行時間](../../../evidence/palw/pgm1-common-runtime/qf1-portable-framed-replay.json)

同じ単一ファイル候補で、首都・加算・反対語の各問に異なる challenge を二つずつ割り当てた。独立 Metal Panel は全 6 試行で出力・停止理由・四 Root・Ticket を再現した。首都は両方とも Paris、加算は両方とも five を含む文で EOS に達した。反対語は両方とも 8 判断の上限で `The opposite of **hot** is **` と途切れ、固定基準での回答品質は 4/6 だった。1 試行あたりの Trace は 2,064,194～2,101,396 葉。保存した入力・原本・認証済み計画・Panel 報告を展開し、実際の入力 ID・attempt と固定品質試験の値、モデル識別子、重みと KV の転送量、GPU 予約、生成スプールも照合した。[全 6 試行と再検査用アーカイブ](../../../evidence/palw/pgm1-common-runtime/qf1-portable-framed-replays.json)

QF1 8B の既存三ピア試験では、登録 tokenizer で元のジョブを復号すると質問は `2 + 2?`、3 個の出力 ID は `[7969, 112865, 88723]`、テキストは `lines打得-paying` だった。選出 Panel の再実行は一致している。このジョブは上記 3 問の集計には含めない。[QF1 の元入力・回答 ID と選出 Panel の記録](../../../evidence/palw/pgm1-qf1-runtime/native-worker-producer.json)

2 回目の私設三ピア試験でも、登録 tokenizer と実際の EXEC challenge から同じ 111 入力を再構成した。固定スケールの Original は `2 + 2?` に対し 3 token で `砧毅力OTO` を生成した。残差スケールを 64 成分ごとに持つ composite 候補では、同じ 3 token 上限で `2 + `、診断用に上限を 8 にすると `2 + 2 = 4.` を生成した。二つの上限で先頭 3 判断の全語彙 logits のハッシュが一致した。チェーンが受け取ったのは固定スケール版の Original である。[回答・実行条件・logits ハッシュ](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

`replay-tiles` は既存の CPU または Metal 指定の末尾に `--weight-budget-bytes N` を付けると、親の重みをその予算で読み、候補の追加重みも同じ予算から予約する。上記の 3 判断を重み 256 MiB、Metal heap 8 MiB で実行し、マッピング実行と各判断の logits が一致した。同じ重み予算で CPU も独立実行し、111 入力からの全 3 判断で logits・生成 ID・停止理由が一致した。最大 RSS は CPU 110,395,392 バイト、Metal 127,074,304 バイト。経過時間は CPU 1,497.77 秒、Metal 345.83 秒で、両方とも別の上限試験が並走した。投影重みの論理読込は双方とも 786,738,708,480 バイトで、全体読込は 0 回だった。重み予算が親の下限 15,372,032 バイトちょうどの場合は、候補用の 1,641,000 バイトを予約できず実行前に終了した。品質試験は `check_qf1_tile_quality.py` に同じ予算を渡し、CPU は `--backend cpu` で実行する。各 backend のレポートは別ディレクトリに保存する。検査器は全 9 入力について、各判断の全語彙 logits のハッシュ・生成 ID・停止理由を固定した測定記録と照合する。既存の Metal 報告を CPU 報告として読み込んだ場合と、生成 ID を保ったまま logits のハッシュを一つ変更した場合は検査に失敗する。

候補の `replay-tiles` でも `--host-budget-bytes N` と `--host-pool-dir DIR` を指定できる。親重みとスケール表を読み込んだ後、各入力の長さと生成上限に合わせて実行用メモリを予約し、ジョブの出力後に解放する。重み 256 MiB、Metal heap 8 MiB、生成上限 1 では、1 入力と 3 入力の実行予約はそれぞれ 1,659,455,364 B と 1,741,637,508 B だった。ホスト上限 2,010,072,964 B で両方が参照 logits と一致し、1 B 少ない場合は短い入力の結果だけを返して次のジョブを開始前に拒否した。同時実行による共有枠の超過でも出力はなく、終了後の予約残数は 0。CPU・重み 64 MiB でも短い入力の logits が一致した。上限とピークは管理対象の予約量を示す。[実行別の予約・結果・拒否理由](../../../evidence/palw/pgm1-common-runtime/residual-tile-host-admission.json) 同一共有枠で CPU の先行ジョブが次の入力を FIFO で待機している間、保持した予約は重み 64 MiB だけだった。別プロセスが同じ入力を実行し、元 logits と一致した。先行ジョブは期限 210 秒で終了し、共有台帳のロック取得待ちでも期限 300 ms に対して 311 ms で終了した。終了後の予約残数は 0。

候補の推論と品質試験の両方で、`--weight-budget-bytes 268435456 --projection-cache-bytes 134217728` と指定すると、同じ重み予算の中で最大 128 MiB の投影行を保持する。上記の 111 入力・3 判断を Metal heap 8 MiB で再実行したところ、全語彙 logits・生成 ID・停止が CPU 参照およびキャッシュなしの Metal と一致した。キャッシュから供給した 15,166,603,264 バイト分だけ投影重みの論理読込が減少し、771,572,105,216 バイトとなった。最大 RSS は 274,644,992 バイト、経過は 363.46 秒で、この並走条件ではキャッシュなしの 345.83 秒を上回った。[実測と比較対象](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

現在の `replay-tiles` は候補の必須重みを先に見積もり、残る予算内で投影タイルとキャッシュを決める。QF1 候補の重み予算の下限は 17,013,032 バイト（親の固定重み 15,359,744、追加重み 1,641,000、投影タイル 12,288）。実モデルで 1 入力・1 判断を実行し、CPU は下限ちょうどで全語彙 logits が従来の 256 MiB 参照と一致し、下限より 1 バイト少ないと重みの走査前に拒否した。同じ下限で Metal を要求した場合、この入力では GPU 処理が成立せず終了した。重み予算 64 MiB、キャッシュ上限 256 MiB では 45,912,064 バイトをキャッシュに割り当て、Metal 3,645 呼び出しで同じ logits を得た。これらは重みに割り当てた容量であり、実行プロセスの総メモリは別途必要となる。[予算境界と CPU・Metal の比較](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

PALWTIR1 の重みと PALWTIRS の追加重みは通常ファイルか、それを指すシンボリックリンクから読み込む。Unix では読み込み用に開いたファイル記述子の種類を確認し、モデル用のパスが FIFO なら書き手を待たずにエラーを返す。Qwen3-8B の両ファイルをリンク経由で読み、Metal・重み予算 256 MiB の 1 入力・1 判断で CPU 参照と生成 ID・全語彙 logits・停止理由が一致した。[ファイル種別の診断と実モデルの測定](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

常駐読み込みの PALWTIR1、追加重みの PALWTIRS、複数 program の PALWTIR2 は、ヘッダーの取得に使ったファイルからテンソルを読む。パスを置換・移動した後も、既に開いたモデルは元の重みを読み続ける。CPU 通常ビルドで SmolLM2-135M と日本語 Mixtral の実重みを読み、各 8 位置の全語彙整数 logits が保存済みの予算付き実行と一致した。[実行ファイル・投影数・logits の照合値](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

Miner・Panel のメモリマップ、予算付き常駐、ストリーム読み込みも、ヘッダーを開いたファイルを共有する。追加重みはセクションのヘッダーと同じファイルから読む。QF1 回帰試験ではヘッダー解析後、重み配置前にモデルを別ファイルへ置換した。三つの配置すべてで実行中の inventory root が元の値に一致し、差し替え先が不正な形式の場合、新規ジョブは読み込みを拒否した。

CPU 常駐実行で重みを実行器の型付き配列に直接読むと、8 位置の全語彙 logits を保ったまま、最大 RSS は SmolLM2-135M で 256.0 → 204.7 MiB、日本語 tiny Mixtral で 380.1 → 327.0 MiB となった。M1 Max・3 スレッドの各 1 実行で、所要時間はそれぞれ 19.356 → 12.146 秒、23.469 → 25.697 秒だった。[修正前後の実行ファイル・RSS・照合値](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

常駐実行の `palw-tir-generate --resident-weight-limit-bytes N` は、ヘッダーから全テンソルの重みバイト数を合計し、予算を超えると重みを読む前に必要量を表示して終了する。この予算は重みのペイロードに適用する。SmolLM2-135M は 180,279,606 B、日本語 tiny Mixtral は 306,159,992 B で、各モデルとも 1 B 少ない設定で出力ファイルを作らず終了した。必要量ちょうどでは 8 位置の全語彙整数 logits が基準値と一致し、プロセス全体の最大 RSS はそれぞれ 211,533,824 B、341,442,560 B だった。[予算境界と実測値](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

常駐重み予算と `--deadline-ms` を併用できる。テンソル読み込み中は最大 1 MiB ごと、推論中は実行器の中断点で期限を確認する。CPU 通常ビルドと node-runtime・Metal 対応ビルドの CPU 経路で、SmolLM2-135M と日本語 Mixtral を検査した。各構成とも 20 ms の期限では重みの読み込み完了前、2 秒では読み込み完了後に終了コード 124 を返し、既存の logits と報告ファイルを保持した。同じ出力先で再実行すると全 8 位置の logits が一致した。経過時間には起動・終了を含み、期限は協調的に検査する。[構成別の終了状態と経過時間](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

通常ビルドの `palw-tir-generate` でも、Unix・Windows の Ctrl-C を実行器の中断点で扱う。macOS の常駐 CPU 実行で logits の一時ファイルが作られた直後に SIGINT を送ったところ、SmolLM2-135M は 1.644 秒、日本語 Mixtral は 1.955 秒で終了コード 130 を返した。両件とも一時ファイルを回収し、既存の報告と logits を保持した。同じ出力先で再実行すると全 8 位置の logits が一致した。[中断と再実行の記録](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

QF1 の `replay-tiles`、`full-tiles`、`export-tiles` は、親の重みを読む前に追加重みのヘッダーを確認する。ファイル欠落、形式違い、途中で切れたヘッダー、通常ファイル以外、別の親 inventory の指定について、各コマンドが対象パスと原因を返し、標準出力に結果を書かずに終了した。推論時には実際に読み込んだ親と追加重みの内容も照合する。[15 件の診断と正常時の出力ハッシュ](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

親と追加重みから単一ファイルを出力する `export-tiles <parent> <section> --weight-budget-bytes 268435456` は、重みを必要な範囲だけ読み、64 KiB 単位で標準出力へ渡す。実 QF1 8B の 8,835,229,568 B を受け手で順次 SHA-256 に入力し、既存の単一ファイルの長さとダイジェストに一致した。macOS の生成プロセスの最大 RSS は 43,630,592 B、全出力の照合まで 132.88 秒だった。予算 1 B では必要な重み容量を表示し、出力開始前に終了した。[低 RAM 書き出しの測定](../../../evidence/palw/pgm1-qf1-runtime/budgeted-full-export.json)・[単一ファイルの参照値](../../../evidence/palw/mas1-qf1-native-2026-11-21/qf1-native-tile-artifacts.json)

同じ QF1 8B の親と追加重みから、単一ファイルを書かずにその登録用 class ID と inventory root を計算できる。`full-tiles <parent> <section> --weight-budget-bytes 17013032` で両識別子と Court 資料のサイズ計算 11 件の集計が従来値に一致した。重み全体をテンソル単位で読み込んだ回数は 0、重みファイルからの論理読込量は 17,651,693,312 B。macOS で 201.92 秒、プロセス最大 RSS は 48,431,104 B。重み予算を 1 B 減らした実行は必要容量を返して出力前に停止した。[予算下限での実測と参照値](../../../evidence/palw/pgm1-qf1-runtime/budgeted-full-identity.json)

固定スケールの親モデルを作る `pack` は、上流の整数重みを 64 KiB ごとに検査しながら未公開ファイルへ書き込む。実際の埋め込み重み 1,244,659,712 B を与え、後続のスケール入力を打ち切った試験で、ピーク RSS は旧版の 1,256,423,424 B から 11,878,400 B に減った。最後の重み 1 B を変えると digest 不一致で終了し、どちらの失敗でも公開先・一時ファイルは残らなかった。別の全面検査では、固定 artifact から復元した整数入力を元 inventory の SHA-256 と照合し、変換器の出力全 909 テンソル（8,833,526,528 B）を既存 artifact と逐次比較した。全バイト一致し、比較器のピーク RSS は 15,482,880 B だった。[取り込みと全面比較の条件・実測](../../../evidence/palw/pgm1-qf1-runtime/streamed-parent-pack.json)

同じ固定整数入力を通常の `pack` に渡した試験では、8,833,559,232 B の PALWTIR1 ファイルを 89.64 秒で生成・保存した。ピーク RSS は 38,993,920 B で、SHA-256 は既存 artifact と一致した。新しいファイルを別の Metal Panel で開き、2 入力・3 判断の生成 ID、76,922 葉の TRACE を含む四 Root、割当 Ticket が一致した。出力ファイルの上限は `pack <inventory.json> <new.palwtir> --output-budget-bytes N` で指定できる。macOS と Linux では書き込み前に出力先ボリュームの空き容量も確認する。[保存と独立 Panel の検査記録](../../../evidence/palw/pgm1-qf1-runtime/streamed-parent-pack.json)

固定 revision の HF Qwen3-8B から 5 個の safetensors を再取得し、シャードと個々の重みを照合しながら同じファイルを生成した。ダウンロード・整数変換・保存が完了するまで 419.56 秒、ピーク RSS は入力変換器 179,503,104 B、Rust の pack プロセス 39,272,448 B。生成したファイル全体の SHA-256 が一致し、別プロセスの Metal Panel は 64.07 秒で同じ 3 判断・四 Root・Ticket を再現した。出力予算を完成サイズより 1 B 減らすと、取り込み開始前に必要量を返した。[固定 revision と実測値](../../../evidence/palw/pgm1-qf1-runtime/streamed-parent-pack.json)

短窓 devnet 用の QF1 モデルを生成する場合は、`pack` に `--keep-free-bytes 12884901888` を渡す。macOS と Linux では、出力ファイルの全領域を予約する前後に、開いているファイルのボリュームで空き容量を確認する。この 8B モデルでは予約前に 21,718,461,120 B が必要となる。実空き 16,852,467,712 B の試験では stdin を開いたまま必要量を返して終了し、一時ファイルは残らなかった。同じボリュームで 12 GiB を残して 1,048,577 B を予約する試験では、実割当は 1,052,672 B だった。実モデルの出力でも、stdin から最初の重みを読む前に 8,833,560,576 B が実割当され、ボリュームには 14,175,567,872 B が残った。入力を閉じると予約は回収され、モデルは公開されなかった。予約後に別プロセスが消費する容量は実走の監視対象となる。

Unix で同じ出力先への取り込みを再試行すると、前回のプロセスが残した未公開ファイルを空き容量の判定前に回収する。2 プロセスが同じ出力先に書いている途中で一方を強制終了した試験では、再試行によって終了側の 8,421,376 B の作業領域を回収し、実行中の側は入力を受け続けた。入力を途中で閉じた後、出力先と作業ディレクトリにファイルは残らなかった。

残差スケールを生成する `pack-tiles` にも重み予算と共有ホスト予算を指定できる。実 QF1 8B では親重み配置に 17,013,032 B、生成する表・最大テンソルの複製・出力バッファに 2,705,960 B を予約し、重みの全体読み込み 0 回で 1,684,480 B のセクションを再生成した。SHA-256 と class・descriptor・inventory が参照値に一致した。重みまたはホストの枠が 1 B 小さい場合と、全枠を別プロセスが使用中の場合は出力前に終了した。予約ピーク 19,718,992 B は管理対象のバッファの値である。[予算境界と競合試験](../../../evidence/palw/pgm1-qf1-runtime/shared-host-model-preparation.json)

モデル準備の `full-tiles` と `export-tiles` は、候補を構築するときに生成するスケール表も共有ホスト予算に予約する。実 QF1 8B では重み配置 64 MiB、スケール表 1,641,000 B、転送バッファ 64 KiB の計 68,815,400 B で class・inventory・Court 上限を再現した。同じ予算で書き出した 8,835,229,568 B の SHA-256 は参照ファイルと一致した。予算が 1 B 小さい場合は転送バッファを確保する時点で診断を返し、標準出力は 0 B だった。この予算は明示的に管理するバッファの合計で、プロセス全体の RSS は別に測る。[予算境界・出力・共有プール競合の記録](../../../evidence/palw/pgm1-qf1-runtime/shared-host-model-preparation.json)

共通 worker の `palw-tir-generate --scalar-cpu` で、SmolLM2-360M と日本語 Mixtral の割当済み claim を各 1 件、チェックポイントなしで Panel 再実行した。スカラー投影はそれぞれ 24,416 回と 8,272 回。生成 ID・全 Readout 行・Trace・四 Root・Ticket が提出資料と一致した。Mixtral の最初の Readout 行を 1 ビット変更すると、位置 80・レーン 639 の不一致を検出し、結果の公開前に終了した。別の全語彙検査では SmolLM2-135M と同じ Mixtral の各 8 位置の整数 logits が保存済みの CPU・Metal 比較記録と一致した。[モデル識別子・割当・投影数・照合結果](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

候補試験の `check_decoder_candidate.py` では、`--producer-scalar-cpu` と `--panel-scalar-cpu` で役割別に参照実行を選べる。SmolLM2-360M は Metal 生成 61.027 秒、スカラー Panel 403.341 秒、日本語 Mixtral はスカラー生成 98.830 秒、Metal Panel 12.246 秒だった。各 1 件・8 判断で、両プロセスの全位置と Readout、以前の割当と同じ四 Root・Ticket を照合し、モデル非保有の検査器で End と選択した Readout の 64 lane を検査した。時間は同じ M1 Max 上で他の試験と並行した実測値。[役割ごとの実行数・メモリ・Court 開示](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

候補試験は Readout 開示の最後の i32 lane を 1 ビット変更し、元の Ticket・Trace 開示・認証パスで再照合する。SmolLM2-360M の位置 101 と日本語 Mixtral の位置 80 の保存資料では、元の 64 lane は一致し、lane 63 を変更すると両件とも Readout root との不一致で終了コード 1 を返した。これは提出資料の破損を示す結果である。認証済みの Trace 値と Readout 値が矛盾する場合の裁定には終了コード 2 を使う。[Dense の開示](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/dense-360m-32-review.zip)・[MoE の開示](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/mixtral-32-review.zip)

QF1 の `replay-tiles --scalar-cpu` は、グラフ演算の融合を切り、連続した i8 重み行 × i16 活性列の投影を移植可能なスカラー積和で実行する。入力 1 token・3 token の 2 件で重みを 256 MiB に制限し、それぞれ 1 判断分の全語彙 logits の SHA-256・生成 ID・停止理由が通常の CPU 実行と Metal 実行に一致した。この照合では投影以外の演算に共通の TIR 実装も使う。[スカラー投影の実行件数と照合値](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

固定スケール QF1 の `trace --scalar-cpu` でも、Qwen3-8B の入力 2 token を重み予算 64 MiB で再実行した。スカラー投影 3,533 回、生成 1 token（ID 43323）、実時間 191.894 秒。GPU helper が位置 1 で CPU に切り替えた保存済みの基準実行と、停止理由・Readout・Trace 葉数 37,206・四 Root・Ticket が一致した。再実行の GPU 呼び出しと重み全体読み込みは各 0 回。この試験はローカルの適合検査で、採掘資格・署名付き claim・受賞は別途検証する。[固定入力・実行予算・照合値](../../../evidence/palw/pgm1-common-runtime/scalar-decoder-replay.json)

QF1 の `replay-tiles --measure` は、親モデルを開いてから推論の準備が整うまで、末尾を除く入力位置の処理、各生成判断の所要時間と各区間のプロセス I/O を報告する。最後の入力位置で最初の生成 token を決める。実行後のプロセスメモリと Metal のメモリ観測値も記録する。 M1 Max で 3 入力・2 判断、重み予算 256 MiB とした場合、CPU の準備／入力処理／生成判断は 49.56／28.42／29.90 秒、Metal は 49.33／5.59／5.90 秒だった。両方で以前の CPU 実装と全語彙 logits・生成 ID・停止理由が一致した。ほかの試験と並走し、OS キャッシュを保持した短い診断入力での測定。[位置数・区間別 I/O・メモリ・全語彙ハッシュ](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

QF1 の `replay-tiles` で `--next-input <入力ファイル>` を加えると、同じ重みと追加重みを一度開いて順番に処理する。生成上限・重み予算は共通で、指定した期限は呼び出し全体に適用する。KV と生成状態は入力ごとに初期化し、完了した報告を入力順に JSON Lines で返す。Metal で 3 入力を A・B・A の順に実行したとき、各入力の準備時間は 55.851 秒、0.015 秒、0.014 秒だった。A・B ともに独立 CPU 実行の最初の生成判断と一致し、A の再実行でも GPU 処理数と投影重みの読込量が一致した。2 件目の入力ファイルが欠けた試験では 1 件目の完全な報告だけを返して異常終了した。CPU では 2 件を返した後、3 件目の入力待ちで呼び出し全体の 210 秒の期限に達し、追加出力をせずに終了した。[入力別の数値と資源記録](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

単独の QF1 タイル再実行には `replay-tiles --job-timeout-ms N` を指定できる。入力待ち、親モデルの読み込みと認証、推論中の演算境界、結果の出力直前で同じ単調時計の期限を確認する。期限に達した job はエラー終了し、部分的な回答を出力しない。実行中の GPU kernel や OS の I/O が戻るまでは停止に時間がかかる場合がある。 Qwen3-8B の入力 111 token・最大 3 token 生成では、重み予算 256 MiB の CPU 推論を 120 秒で中断した後、同じ入力を Metal で最初から再実行した。668.03 秒で得た 3 判断すべての生成 ID・全語彙 logits のハッシュ・停止理由が、以前に完走した CPU 実行と一致した。[期限と再実行の計測](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

品質試験の `--job-timeout-ms` は各 worker の内部期限を指定する。内部期限 200 ms、監視側の上限 600 秒で、加算 1 件が worker の期限エラーで終了し、完了済みの 8 件を保持した。内部期限を 550 秒にすると欠けた 1 件を再実行し、215.93 秒で全 9 件が固定済み測定に一致した。[品質試験の再実行記録](../../../evidence/palw/pgm1-common-runtime/native-worker-repeat-quality.json)

監視側から 1 件の実行時間を制限するには `check_qf1_tile_quality.py --case-timeout-seconds N` を使う。実測では、保存済み 8 件を残したまま 9 件目（64 桁なしの加算）の QF1 worker を 1 秒の期限で打ち切り、未完の結果は出力されなかった。同じディレクトリで期限を 600 秒に延ばすと、その 1 件だけを Metal で実行し、119.50 秒で全 9 件の照合が完了した。再実行した報告の SHA-256 は保存済み測定の `4f48652fb0294302eb59dc998fe4e87888fd38186409dc696e3c4653fe2808de` に一致した。[各入力の固定済み報告ハッシュ](../../../evidence/palw/pgm1-common-runtime/quality-qf1-residual-tiles.json)

品質試験は新規実行が必要になった時点で worker を一度コピーし、各レポートに実行したファイルの SHA-256 を保存する。試験途中で起動元を終了コード 47 の別ファイルに置き換え、実 QF1 8B の Metal で首都と加算の 2 ケースを完走した。両方で worker のダイジェスト、各判断の logits、生成 token、停止理由を照合した。既存 7 件には過去の実行バイナリを推定して記入せず、9 件を再読込した集計は初回と一致した。[実行条件とケース別結果](../../../evidence/palw/pgm1-common-runtime/quality-worker-identity.json)

64 桁の採掘 challenge を含む全 6 ケースは、重み予算 256 MiB の独立 CPU 実行でも検査した。112～113 入力 token、最大 8 判断の条件で、計 46 判断の各語彙 logits の SHA-256、出力 ID、停止理由が既存の Metal 結果とすべて一致した。首都と加算は計 4/4 正答で EOS 停止、反対語は両方とも 8 token の LIMIT で未完となり、全体は 4/6 正答。各ケースの重み全体読み込み回数は 0。保存した 6 件を展開し、`check_qf1_tile_quality.py <展開先> <tokenizer.json> --backend cpu --challenge-digits 64 --weight-budget-bytes 268435456` で独立に再集計できる。これらの CPU レポートはバイナリのダイジェスト記録を導入する前の形式である。[CPU 実行レポート 6 件](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/quality-qf1-cpu-hex64.zip)・[Metal の比較対象](../../../evidence/palw/pgm1-common-runtime/quality-qf1-residual-tiles.json)

同じ CPU 設定で 64 桁を省いた対照も 3 件完走した。対照の全 23 判断を加え、9 ケースの全 69 判断で全語彙 logits の SHA-256、生成 ID、停止理由が Metal と一致した。対照では首都と加算は正答で EOS、反対語は正答の直前で 8 token の上限に達し、正答は 2/3。CPU の二つの ZIP を同じフォルダに展開し、上記コマンドの `--challenge-digits 64` を省くと両群を再集計できる。全件の集計と対照だけの集計をそれぞれ展開後に検査した。各実行バイナリの digest は旧形式の報告に含まれていない。[対照の CPU 報告 3 件](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/quality-qf1-cpu-controls.zip)

対照 3 件は、固定した同一バイナリで Metal・重み 256 MiB・共有ホスト上限 10 GiB を指定して再実行した。48 入力の 2 件で予約ピーク 4,675,291,040 B、49 入力の 1 件で 4,716,382,112 B。全 23 判断が基準の logits・生成 ID・停止理由と一致し、各ケースの Metal から CPU への引き戻しは 0 回だった。全ジョブの終了後に共有台帳の予約は残らなかった。ZIP を展開して `check_qf1_tile_quality.py <展開先> <tokenizer.json> --challenge-digits 0 --weight-budget-bytes 268435456 --host-budget-bytes 10737418240` で再集計できる。[ホスト予約を含む Metal レポート 3 件](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/quality-qf1-metal-host-controls.zip)

再測定にはローカルの HF source・tokenizer・変換済み artifact を使用する。評価器はこれらの SHA-256 を固定値と照合する。測定機は M1 Max、Rust dev build、Rayon と FP32 の CPU はそれぞれ 3 スレッド。QF1 上限試験や他の評価と同じ実機で動かした。6 件の HEX64 生成から報告の公開・プロセス終了までの時間は SmolLM2 が 188.25 秒、日本語 Mixtral が 50.72 秒。FP32 版の測定と対照入力の実行時間はこの値の外にある。

```sh
python3 -B misaka/palw/tir/lower/tools/measure_decoder_quality.py \
  --model dense --suite docs/evidence/palw/pgm1-common-runtime/quality-suite.json \
  --binary target/debug/palw-tir-generate --artifact "$artifact" \
  --source "$hf_source_dir" --tokenizer "$tokenizer_json" \
  --metal-buffer-bytes 8388608 --out "$result_json"
```

同じ配置で採掘入力と対照入力を比較するときは、上の品質評価コマンドに `--weight-budget-bytes` を追加する。両方に同じ重み予算と `--kv-host-bytes`・`--kv-disk-bytes` が適用される。必要なら `--projection-cache-bytes` と `--metal-shared-weights` も指定できる。結果の `placement` で採掘入力と対照入力の KV 使用量、重み配置、GPU 実行件数を照合できる。

日本語 Mixtral の重みを 256 MiB、KV をホスト 16 MiB・ディスク 64 MiB、Metal を 8 MiB に制限して品質試験を再実行した。採掘 6 件と対照 3 件の回答 ID・採点結果、採掘 6 件の Ticket は以前の常駐重みの試験と全件一致した。採掘短答の正答数は 0/6。[同じ配置で実行した対照・採掘 worker の使用量と比較対象](../../../evidence/palw/pgm1-common-runtime/quality-paged-moe.json)

SmolLM2-135M でも重みを 128 MiB、投影キャッシュを 16 MiB、KV をホスト 16 MiB・ディスク 64 MiB、Metal heap を 8 MiB に設定した。採掘 6 件の Ticket、全 9 件の入力・回答 ID、短答採点は保存済みの試験と一致した。採掘入力で整数版と FP32 版は各 4/6。採掘バッチの所要時間は 1185.834 秒で、他の実行との同時負荷を含む。[低 RAM 実行の品質・配置・所要時間](../../../evidence/palw/pgm1-common-runtime/quality-paged-dense.json)

品質検査で全語彙の logits を出す `palw-tir-generate --sequences` は、入力 JSON にある各系列の位置とハッシュを記録し、使う系列だけを読み直す。パイプ入力は `--input-spool-bytes`、logits ファイルは `--output-budget-bytes` で制限できる。予算指定時はモデルの出力形状、数値形式、全入力系列の位置数から必要量を求め、超過した系列番号と残量を KV 予約・推論の前に返す。モデル・入力と同じ出力先は拒否する。小型 fixture の正常な 7 位置で従来の整数 logits がバイト単位で一致した。メモリ測定では 4,097 系列を読み、先頭の語彙外 ID を拒否するまでの最大 RSS が 49,594,368 B から 13,516,800 B に減った。これは入力処理の測定であり、4,097 系列の推論時間を含まない。[入力、logits、実行ファイルのハッシュと最大 RSS](../../../evidence/palw/pgm1-common-runtime/teacher-sequence-input.json)

### Dense・MoE の生成判断と Readout

ローカルの実行規則 `final-layer-carry0-per-decision-i32le-v1` は、最終層の第 0 carry 出力が commit 済みの固定幅 i32 ベクトルであることを検査する。`palw-tir-generate --prompts INPUT --new-tokens N --readout-out ROWS --out REPORT` は生成判断ごとにそのベクトルを一度取り出す。行の順序は入力 record 順・生成 token 順、各行は lane 順の i32 little-endian。最初の行は最後の入力位置で得る。EOS と上限に達した判断を含み、生成数ゼロの record は行を持たない。実行または資料生成が失敗した場合は前回完成した ROWS を保持する。REPORT から program digest、tokenizer ID、producer の層・block・node・slot、幅・行数を取得できる。

学習済み SmolLM2 は幅 576、日本語 Mixtral は幅 640。各 2 入力・計 4 判断で CPU、Metal、重みストリームそれぞれの行データが全バイト一致した。SmolLM2 の重み予算 74,112,822 バイトでは Metal 指定時も GPU コマンド数は 0。予算 96 MiB では 2,101 コマンドを実行して同じ行を得た。小規模 Llama・Mixtral では同一 step の Trace と Readout を整数参照実装の記録に照合した。この規則の FOW1 descriptor への結合、四 Root、署名された元 claim に対する局所検査は後続工程に残る。[実モデルの入力・座標・照合値](../../../evidence/palw/pgm1-common-runtime/decision-readout.json)

### 固定したデコーダでの独立再実行

`--describe-decoder` は PALWTIR1 の program、重み inventory の Root と葉数、tokenizer ID、生成上限、EOS、最終 carry の座標と幅を読む。ローカル規則 v1 の Borsh 符号化を `canonical_hex` で返す。`digest` は domain を鍵とする BLAKE2b-512。入力は token ID 列で、最大 logit が同じ場合は最小 token ID を選ぶ。CPU・Metal・ページキャッシュ・重み予算はこの digest の外にある。tokenizer ID が未設定の artifact は仕様を作成できない。

```sh
palw-tir-generate "$artifact" --describe-decoder --eos 2 --new-tokens 2
palw-tir-generate "$artifact" --expect-decoder "$digest" --eos 2 --new-tokens 2 \
  --prompts input.json --readout-out producer.rows --out producer.json
palw-tir-generate "$artifact" --expect-decoder "$digest" --eos 2 --new-tokens 2 \
  --prompts producer.json --replay-inputs input.json --replay-readout producer.rows --out replay.json
```

再実行者はあらかじめ固定した digest と手元の artifact を照合し、検証者が用意した入力の件数・順序・全 token ID と生成側の report を照合してから再計算する。全生成 token、Readout の全 lane・座標・行数、データの終端を照合する。SmolLM2 と Mixtral で、それぞれ CPU が生成した 4 行を重み予算付き Metal で再実行した。2 件目の入力の最後の判断で lane 5 を変更すると、両系列とも record・position・slot・lane を特定して拒否した。この試験で検証者が照合した入力は固定したローカルの token ID 列である。採掘には署名済み EXEC・attempt・元 claim との結合が残る。[固定仕様・再実行・改変結果](../../../evidence/palw/pgm1-common-runtime/decoder-spec-replay.json)

### 位置別 Trace と Readout の局所照合

固定デコーダの生成と再実行の双方に `--trace-positions` を指定すると、全 prefill・decode 位置の committed TIR 値を slot・lane 順に 64 要素ずつ木へ追加する。葉には位置、producer、dtype、shape、先頭 lane、要素数、規範値を含む。位置別 Root は固定した decoder digest と位置・葉数に結合する。Readout を取った位置では最初の Readout タイルの index も照合する。HEX64 入力を使う場合、次節のランタイムが位置別 Root を一つのローカル TRACE Root へ結合する。

再実行時に `--open-trace-tile RECORD,POSITION,INDEX` を追加すると、選択した 1 タイルと兄弟ハッシュを report の `trace_opening` に出す。検証者は固定した生成側 report と元の Readout に対し、重みを取得せず `python3 misaka/palw/tir/lower/tools/check_decoder_trace_opening.py producer.json replay.json producer.rows RECORD POSITION FIRST_LANE` でその部分を照合できる。FIRST_LANE は 64 の倍数で、最後のタイルは行幅に合わせて短くなる。この照合が扱うのは Readout と Trace の結び付きである。中間演算そのものの正しさは対応する演算 checker で判定する。

学習済み SmolLM2 と日本語 Mixtral をそれぞれ 2 入力・各 5 位置で実行した。CPU と重みストリーム付き Metal で、SmolLM2 の合計 58,260 タイルと Mixtral の合計 38,230 タイルに対する位置別 Root が一致した。各モデルとも 2 件目の position 4、lane 64–127 を選び、12 個の兄弟ハッシュを使って独立した Python checker が照合した。元 Readout の 1 バイト差と兄弟ハッシュの差を個別に拒否した。[各位置の Root と開示資料](../../../evidence/palw/pgm1-common-runtime/decoder-position-trace.json)

### HEX64 試行を使った Dense・MoE の生成と再実行

入力 adapter はモデルの tokenizer で固定した `prefix`、0 から f の順に並べた相異なる 16 個の `hex_digits`、`middle`、`suffix` を持つ。実入力は prefix、32 バイトの試行値を小文字 hex で表した 64 個のトークン、middle、ジョブのトークン、suffix の順とする。adapter と元のデコーダ仕様から求めた digest を事前に固定する。ジョブファイルは各 record に `input_ids` と `attempt` を持つ。生成者と再実行者は同じモデル・adapter を使い、再実行者は手元のジョブから実入力を作り直す。

```sh
target/debug/palw-tir-generate "$model" --attempt-frame "$frame" --describe-decoder --eos 2 --new-tokens 8
target/debug/palw-tir-generate "$model" --attempt-frame "$frame" --expect-decoder "$digest" --eos 2 --new-tokens 8 \
  --trace-positions --prompts "$miner_jobs" --readout-out producer.rows --out producer.json
target/debug/palw-tir-generate "$model" --attempt-frame "$frame" --expect-decoder "$digest" --eos 2 --new-tokens 8 \
  --trace-positions --prompts producer.json --replay-inputs "$panel_jobs" --replay-readout producer.rows --out panel.json
python3 -B misaka/palw/tir/lower/tools/check_decoder_work.py producer.json "$panel_jobs" producer.rows "$digest"
```

ローカル形式 `hex64-work-v1` は入力 token、生成 token、判断ごとの Readout、位置別 Trace と終端レコードを順序付きの四つの木へ格納する。終端レコードは停止理由、実長、生成上限、最終 token と先頭三つの Root を結ぶ。各 Root に仕様と試行値を結び、四つの件数・Root から 32 バイトの Ticket を一つ導く。Python 検査器は固定したジョブ、生成報告、Readout の実バイトから同じ値を再構成する。整数演算自体の全面再検査は別プロセスのランタイムが担う。

共通の `palw-tir-generate --publish-job` と候補試験は、呼出側が固定した 33 バイト big-endian の閾値を `--fixed-target HEX` で受け取る。各試行について QF1 と同じパーサーと閾値型を使い、`ticket < target` と十進の閾値を報告する。Panel は自分に渡された閾値と提出値を照合し、違えば再実行前に拒否する。Python 参照 codec も独立に同じ厳密不等号を評価する。実 Dense・MoE の保存済みバッチで、各 2 件の一方を等値による落選、もう一方を閾値内と判定した。これらは外部指定の閾値によるローカル判定で、登録 EXEC からの導出とチェーンの受賞は次節で扱う。[閾値と各 Ticket](../../../evidence/palw/pgm1-common-runtime/fixed-target-replay.json)

学習済みモデルの試験では同一の外部試行値を与え、CPU 生成・重み予算付き Metal 全面再実行・Python による四 Root と Ticket の照合を行った。試行値は試験で固定したもの。署名済み EXEC からの導出、native での claim 受付、受賞は次節の接続条件に従う。[モデル別の実入力・出力・所要時間](../../../evidence/palw/pgm1-common-runtime/hex64-work.json)

### Ticket から局所 Trace タイルを開く

Dense・MoE 共通の `hex64-work-v1` では、検査者が元ジョブで固定した decoder digest、試行値、Ticket と、調べたい位置・タイル番号を使う。資料を持つ側は、そのタイルを指定した全面再実行の report から `PALWTOP1` ファイルを生成する。検査側で必要な資料は最大 6,519 バイトで、モデル重み、全 Trace、全 Readout は不要。コマンドは成功時に、その Ticket に格納された指定タイルの正規バイトを hex で返す。

```sh
# 生成側。panel.json は --open-trace-tile RECORD,POSITION,INDEX 付きの再実行結果
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json tile.bin
# 局所検査側
cargo build --locked -p misaka-palw-tir-exec --features node --bin palw-check-ticket-tile
target/debug/palw-check-ticket-tile tile.bin "$digest" "$attempt" "$ticket" "$position" "$index"
```

検査器は四組の件数・Root から Ticket を照合し、指定位置のレコードから TRACE Root までの経路と、数値タイルから位置別 Root までの経路を順に検査する。これで元の試行が記録した値を取り出せる。算術裁定にはさらに、登録済み演算と、その入力タイルと出力タイルを同じ試行に結び付けた再計算が必要になる。[実モデル二系列の開示資料](../../../evidence/palw/pgm1-common-runtime/ticket-position-tiles.json)

Court 資料の作成では現行の公開 report と、フィールド順や改行が異なる旧 JSON のどちらでも、バッチを 1 件ずつ読む。SmolLM2 の実 32 件について、最終レコードの End 開示が両形式と従来の exporter でバイト単位で一致し、モデル非保有の検査器で元 Ticket を照合した。logit program 抽出のメモリ試験では、この 32 件を 32 回並べた 26,207,154 バイトの旧形式 JSON を入力した。ピーク RSS は 129,646,592 から 27,181,056 バイトに減り、出力は同一だった。この 1,024 レコードはメモリ測定用の反復である。[開示・出力 digest と RSS の実測](../../../evidence/palw/pgm1-common-runtime/legacy-court-export.json)

### 同一 Ticket の Readout と停止理由を局所照合する

`check-readout` は、決定位置・先頭 lane を指定して、Readout Root が保持する最大 64 個の i32 と、Trace Root が保持する最終層の同じ lane を比較する。デコーダ digest から出力元の block・layer・node・slot・幅を確認し、位置レコードから先頭タイルを取得する。両方の経路が元の Ticket に一致した場合に限り、不一致の先頭 lane と両側の値を返す。資料作成は対象ジョブの Readout を 1 回順に読み、選んだ断片と木の深さに比例するハッシュを保持する。

```sh
# panel.json は対象の Readout タイルを --open-trace-tile で開いた再実行報告
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json trace.bin
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json row.bin --readout producer.rows
target/debug/palw-check-ticket-tile check-readout trace.bin row.bin "$digest" "$attempt" "$ticket" "$position" "$lane"
```

`check-end` は保存済みの生成報告から最終回答 token と終端レコードを開く。固定した EOS・生成上限を読み、停止理由、最終 token、実位置数、回答長、Readout 件数、終端に格納した三つの Root を照合する。先行する全回答に早期 EOS がないことは全面再実行で検査する。どちらの CLI も一致は終了コード 0、資料不備は 1、認証済みの不一致は 2 を返す。通常 Node はモデルや報告全体を読み込まず、対象の開示ファイルだけを受け取る。

```sh
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py producer.json end.bin --end 0
target/debug/palw-check-ticket-tile check-end end.bin "$digest" "$attempt" "$ticket"
```

実 SmolLM2・Mixtral の最終判断で、Trace 側だけ、Readout 側だけを別々に変更して再封印したところ、局所検査がそれぞれ lane 127、lane 64 に不一致を特定した。停止理由の反転も両系列で拒否した。[資料サイズ・検査時間・再封印した各 Ticket](../../../evidence/palw/pgm1-common-runtime/ticket-readout-court.json)

### 生成トークンを上回る候補の局所検査

共通 worker は各判断で提出 token と再実行した token を比較する。回答の不足・余分な token・早い EOS を区別でき、最初に異なる判断の番号と両値を返す。保存済みの判断も復帰時に照合し、不一致の判断を含む新しい Panel checkpoint の保存を拒否する。Trace では位置と相違フィールド、Readout では不一致 lane の両整数値、四 Root・件数では該当する木の名前を表示する。

`check_decoder_decision_dispute.py` は、独立して固定した descriptor・attempt・Ticket、元 claim と Panel のレポートから、最初に選択 token が異なる位置を特定する。まず `--coordinates` で必要なタイルを取得し、Panel の独立レポートに対する opening 再実行にそれぞれ `--open-trace-tile` を渡す。元 claim の数値位置 commitment が一致する場合は、提出された Answer と二つの logit を同一 Ticket へ結び直し、モデル非保有検査器で反証が成立した場合に資料を保存する。位置 commitment が違う場合はその位置の資料を要する。回答が共通の接頭辞を持ち長さだけが違う場合、または停止理由が違う場合は、元 claim の End を検査する。回答途中の EOS は、その token の Answer 開示ひとつで検査できる。どちらもモデル重みやタイル再実行を必要とせず、元 claim に矛盾を確認したときに限り同じコマンドで資料を保存する。SmolLM2 と日本語 Mixtral の実行記録に途中 EOS・早すぎる LIMIT・停止理由の反転を個別に注入し、各 Ticket の反証を検査した。[6 件の固定 Ticket と開示ファイル](../../../evidence/palw/pgm1-common-runtime/terminal-disputes.json)

数値位置の Root が異なる場合は、`localize_decoder_trace.py CLAIM PANEL CHECKER SPEC ATTEMPT CLAIM_TICKET PANEL_TICKET` で、先頭から最初に異なる位置を求める。両者の Trace をそれぞれの固定 Ticket と照合する。位置のタイル構成が同じなら、タイル 0 の開示から開始し、認証済みの兄弟ハッシュを同じ順序で比較して、最も早く食い違う部分木に絞る。資料不足の場合は `needed_from` と次の `coordinate` を返す。指定側のレポートに、そこまでに要求された全座標の開示を含めて再実行する。位置のタイル数や Readout 開始位置が違う場合は、その相違を返す。

特定したタイルが Readout なら、同じコマンドに `--claim-readout readout.i32le --evidence dispute.zip` を渡すと、元 claim の Trace と Readout の間に矛盾がある場合に限り反証を保存する。通常 Node は `check_decoder_decision_dispute.py verify dispute.zip CHECKER SPEC ATTEMPT CLAIM_TICKET` で再検査できる。二者の不一致だけではどちらに誤りがあるかは決まらない。SmolLM2 の 5,826 タイルと日本語 Mixtral の 3,823 タイルで連続した 2 タイルを改変・再封印した試験では、各 8 座標で先頭の相違を特定し、両モデルで元 claim の Readout との矛盾を検出した。[固定 Ticket・開示順・オフライン検査資料](../../../evidence/palw/pgm1-common-runtime/trace-localization.json)

decoder 層の固定形状の演算を調べる場合は、同じ位置特定コマンドに `--layer-model MODEL` を渡す。開示したタイルの同一ヘッダと最初に異なる数値から layer・node・lane を決め、実行仕様に対応する入力座標を返す。`--evidence dispute.zip` を加えると、元 claim に結び付いた値で実際に読んだタイルとパラメータ片を集め、モデル非保有の検査器で算術の矛盾を確認してから保存する。事前の座標一覧はゼロ入力での見積もりで、値に依存する経路で追加資料が必要な場合は実行時の欠落座標を返す。過去位置の commitment が一致する場合は Panel 側の開示を元 claim の Ticket に結び直せる。通常 Node の検査には共通の `verify` を使う。

SmolLM2 の Attention と日本語 Mixtral の expert 出力投影で記録値を各 1 だけ変えて再封印した試験では、それぞれ 22 タイルと 40 タイルから算術の不一致を再現した。Attention の 22 タイルのうち 18 は過去位置にあり、Panel 側の開示を使った。必要なタイルを一つ取り除いた試験、別 Ticket を指定したオフライン検査も実施した。[開示座標・再計算値・検査資料](../../../evidence/palw/pgm1-common-runtime/localized-layer-court.json)

```sh
python3 -B misaka/palw/tir/lower/tools/check_decoder_decision_dispute.py prepare \
  claim.json panel.json model.palwtir target/debug/palw-check-ticket-tile \
  "$digest" "$attempt" "$ticket" --record 0 --coordinates

python3 -B misaka/palw/tir/lower/tools/check_decoder_decision_dispute.py prepare \
  claim.json panel-openings.json model.palwtir target/debug/palw-check-ticket-tile \
  "$digest" "$attempt" "$ticket" --record 0 --evidence decision.zip
```

通常 Node は自分が固定した descriptor・attempt・Ticket を指定し、モデル重みを持たずに同じ検査を行える。

```sh
python3 -B misaka/palw/tir/lower/tools/check_decoder_decision_dispute.py verify \
  decision.zip target/debug/palw-check-ticket-tile "$digest" "$attempt" "$ticket"
```

採掘モデルの実行結果から選択 token を変更し再封印した試験では、Dense は 19,329 B、MoE は 20,408 B の資料で矛盾を再現した。検査器は元の Ticket と照合した上で終了値 2 を返した。[入力・診断・各資料のハッシュ](../../../evidence/palw/pgm1-common-runtime/first-decision-divergence.json)・[Dense の Court 資料](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/dense-decision-dispute.zip)・[MoE の Court 資料](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/moe-decision-dispute.zip)

Panel は独立再実行で見つけた候補 token を指定できる。通常 Node の `check-decision` は、同じ Ticket の Answer Root から生成 token を、Trace Root から生成 token と候補の二つの logit を開く。固定済み TIR program の post block、語彙幅、データ型、位置ごとのタイル配置から両 lane を特定する。候補の整数 logit が高い場合、または同値で候補の token ID が小さい場合は、greedy 選択への反証が成立する。

```sh
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py producer.json program.bin --logit-program "$model"
i=$(target/debug/palw-check-ticket-tile logit-index program.bin "$digest" "$position" "$selected")
j=$(target/debug/palw-check-ticket-tile logit-index program.bin "$digest" "$position" "$candidate")
# Panel の通常の再実行に --open-trace-tile "0,$position,$i" と --open-trace-tile "0,$position,$j" を追加する。
# 同じタイルの場合は一度だけ指定する。panel.json はこの再実行の出力。
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json selected.bin --coordinate "0,$position,$i" --claim-report producer.json
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json candidate.bin --coordinate "0,$position,$j" --claim-report producer.json
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json answer.path --coordinate "0,$position,$i" --decision-token --claim-report producer.json
target/debug/palw-check-ticket-tile check-decision program.bin selected.bin candidate.bin answer.path "$digest" "$attempt" "$ticket" "$position" "$selected" "$candidate"
```

終了コード 0 は指定候補との比較を通過、1 は資料・引数の不備、2 は認証済みの選択矛盾を表す。通常 Node に必要な資料の上限は、各モデルで共用できる program 資料 1 MiB、判断ごとのタイル 2 個（各 6,519 バイト以下）と回答経路 2,048 バイト。全語彙の最大値確認には全候補との比較、または Panel の全量再実行が必要になる。logit を算出した投影演算の正しさは個別の算術検査で扱う。

SmolLM2・Mixtral の各実モデルで、最初の生成 token と別タイルの候補を比較した。両モデルで最初の選択は比較を通過し、同じ logits を保持したまま回答を候補に差し替え、四 Root から Ticket を作り直した事例には終了コード 2 を返した。判断ごとの開示は両系列とも合計 3,806 バイトだった。[四事例の開示バイト列・Ticket・測定値](../../../evidence/palw/pgm1-common-runtime/greedy-decision-court.json)

Panel は一度の再実行で、同じ位置への指定を含め、ジョブ全体で最大 513 個の異なる座標を指定できる。単一指定は従来の報告形式を維持する。複数指定では各タイルの開示を個別に取り出せる。提出物と Panel の回答が異なる場合、Panel は固定した入力と試行から自分で作った報告を再実行に使う。`--claim-report` は decoder・試行・入力と対象位置の Trace レコードが一致することを確認し、その位置の数値開示を提出物側の Answer・Trace 経路へ結び付ける。通常 Node は提出物側の Ticket で最終照合する。対象位置の Trace Root 自体が異なる場合は提出物側の数値開示が必要になる。

同一位置の複数開示では、Panel は保持した木を一度だけ確定し、共通の枝から各タイルの兄弟ハッシュ列を組み立てる。SmolLM2-135M の実採掘入力で、先頭位置の 5,826 タイルから逆順に散らした 513 座標を指定した。すべての開示が従来版と同じ順序・バイト列で、再実行した全位置、生成列、四 Root、Ticket も一致した。[開示座標の再現方法・結果のダイジェスト](../../../evidence/palw/pgm1-common-runtime/shared-trace-paths.json)

数値 Trace の全位置が一致しても、提出 Readout が独立再実行と違う場合がある。`localize_decoder_trace.py` に `--claim-readout` と `--panel-readout` で各 i32le ファイルを渡すと、指定ジョブの行を順に比較し、各ファイルをそれぞれの Ticket の Readout Root に照合する。最初に異なった判断・lane と必要なタイル座標を返す。同じ位置 Root の数値タイルはどちらから取得してもよく、`--evidence` を指定すると提出 Ticket に対するモデル非保有 Court 検査を通した反証資料を保存する。実 Dense・MoE で提出側の最後の判断・lane 64 を変更して再封印し、Panel の数値開示だけから両方の不一致を特定した。[各 Ticket・座標・局所裁定結果](../../../evidence/palw/pgm1-common-runtime/localized-readout-streams.json)

greedy 選択の争点では、選択語と対抗語の logits を提出 claim の開示から取得できる。同じ位置の数値 Root・タイル構成が Panel と一致する場合は、一方の語のタイルを claim、他方を Panel から補って元の Ticket で検査できる。位置の記録が異なる場合は claim 側の開示を使い、欠けた座標は `prepare --coordinates` の `missing` で確認する。学習済み Dense と MoE で両経路を検査し、別 Ticket への転用と、異なる位置 Root の Panel 開示による穴埋めを拒否した。[対象語・座標・再計算結果](../../../evidence/palw/pgm1-common-runtime/decision-opening-sources.json)

2 タイルを取得する全量再実行は SmolLM2 が 32.70 秒、Mixtral が 10.45 秒だった。同じ環境で個別に取得した際の合計はそれぞれ 65.27 秒、19.70 秒。両系列で開示のバイト列が一致し、回答を差し替えた提出物の Ticket に対しても局所検査器が反証を受理した。[測定条件と照合した Ticket](../../../evidence/palw/pgm1-common-runtime/paired-tile-replay.json)

バッチの局所裁定では、`localize_decoder_trace.py` と `check_decoder_decision_dispute.py prepare` が、元 claim と Panel の公開レポートをそれぞれ順に読み、指定 record の Trace を保持する。Readout の開示には他ジョブの回答長も読み、提出ファイル全体の長さと、対象の先頭オフセットを検査する。単一タイルの `export_ticket_tile.py` では `--coordinate RECORD,POSITION,INDEX` を指定すると 1 回の走査で済む。座標を省略して先頭以外の record が指定されていた場合は、末尾の開示情報を読んでから対象を再読する。旧レイアウトでもトップレベルのキー順に従って records を逐次読み出す。

Llama fixture の 96 件・6,528 位置で、最後の record の End・Readout・Trace 開示が従来資料と全バイト一致した。Readout タイルと生成 token を別々に改変して封印し直した claim は、どちらも 96 件目の座標で反証を作成でき、モデルを持たない検査器で各 Ticket に結び付く矛盾を確認した。元の正常な Ticket で同じ反証を検査すると資料エラーになった。同じ正常な claim・Panel レポートの組を照合する Python プロセスの最大 RSS は 3 回の中央値で 36.7 MiB から 27.3 MiB になった。[実行条件・試行・開示のハッシュ](../../../evidence/palw/pgm1-common-runtime/selected-record-court.json)

### 出力投影の 1 語を算術再計算する

`projection-indices` は固定済み program から、post block 内で logits に先行する最後の committed 活性ベクトルの全タイルと、指定語の出力タイルを順に返す。Panel はこれらを同じ試行・位置で開く。モデル保有側の `prepare-projection` は認証された活性を使って指定された 1 語だけを参照評価し、実際に読んだ重み・再量子化パラメータの inventory 片と経路を出力する。`check-projection` はモデルファイルを使わず、同一 Ticket に対する各タイルと不変 descriptor に対する各パラメータ片を照合し、同じ語の整数演算を TIR 参照評価器で再計算する。

Court 資料の作成では、一つの演算が同じ重み断片の複数要素を参照しても、断片を初回に読み出して以後の参照と開示に再使用する。保持上限は 16 断片。実モデルの Dense と MoE で最終活性と出力投影の計 4 件を照合し、パラメータ開示の全バイトと独立検査器の再計算値が従来版に一致した。[対象の位置・計算値・開示ダイジェスト](../../../evidence/palw/pgm1-common-runtime/court-parameter-piece-reuse.json)

モデルを持つ側の `prepare-pre`・`prepare-history`・投影系の資料作成では、同じファイル記述子が指す重みを 64 KiB ずつ読んで必要な枝を収集する。全 inventory 木を保持した方式、開示経路だけを保持して重みを mmap した方式、ファイル記述子から読む方式を比較した。M1 Max 上の最終活性・出力投影の各 2 回の測定で、SmolLM2-135M の資料作成プロセスの最大 RSS は mmap の 190.2～190.5 MB から 8.9～9.3 MB、日本語 Mixtral では 315.9～316.4 MB から 8.9～9.3 MB になった（十進 MB）。すべての開示バイトは従来と一致した。OS のページキャッシュはプロセスの RSS とは別に管理される。[木の保持方式の比較](../../../evidence/palw/pgm1-common-runtime/streamed-court-inventory.json)・[同一モデルでのファイル読出しの比較](../../../evidence/palw/pgm1-common-runtime/file-backed-court-parameters.json)

演算の種類が事前に分からないときは、`--model MODEL` を指定する。元 Ticket に結び付いたタイルの slot、layer、node から pre・layer・post のどこで相違したかを判別し、対応する局所検査を選ぶ。対象入力の追加開示が必要な場合はその座標を返す。算術不一致の資料を保存するときは `--evidence` に新規ファイルを指定する。

Panel は `localize_decoder_trace.py CLAIM PANEL CHECKER SPEC ATTEMPT CLAIM_TICKET PANEL_TICKET --post-model MODEL` で、最初に相違した post 演算の lane に必要な claim タイルを確認できる。開示不足は record・position・index で返す。全入力が揃った時に `--evidence dispute.zip` を渡すと、元 Ticket 上の整数値の不一致を再計算してから保存する。通常 Node の `check_decoder_decision_dispute.py verify` はモデル非保有で最終活性と出力投影の両形式を受け付ける。学習済み SmolLM2 と日本語 Mixtral の各 2 件では、出力を 1 だけ変更して再封印した claim を全件検出した。Dense は入力タイル 9 個、MoE は 10 個を使い、資料は 40,967～139,957 バイト。元の正しい出力については反証を発行しなかった。[各試行の lane・計算値・記録値](../../../evidence/palw/pgm1-common-runtime/post-court-bundles.json)・[モデルなしで再検査できる MoE 出力投影資料](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/moe-post-projection.zip)

```sh
target/debug/palw-check-ticket-tile projection-indices program.bin "$digest" "$position" "$token"
# 上の順で Panel の開示を用意し、最後のものを output.bin、それ以外を配列 inputs に入れる。
target/debug/palw-check-ticket-tile prepare-projection "$model" "$limit" "$eos" frame.bin "$digest" "$attempt" "$ticket" "$position" "$token" params.bin "${inputs[@]}"
target/debug/palw-check-ticket-tile check-projection params.bin "$digest" "$attempt" "$ticket" "$position" "$token" output.bin "${inputs[@]}"
```

計算は最大 4,096 活性 lane、65,536 評価要素、16,384 reduction terms。パラメータ資料は最大 16 片・1 MiB、各タイルは最大 6,519 バイト。指定した活性以外の committed node・履歴・状態・入力 token が必要なプログラムは理由を返して停止する。終了コードは一致が 0、不足・認証失敗が 1、認証済みの算術不一致が 2。正規化済み活性を起点としており、正規化そのものの算術には別の開示が要る。

SmolLM2 は 576 lane から語 504 の logit 533365432、Mixtral は 640 lane と 16 列の補正項から語 1174 の logit −83250127 を再計算し、Metal の記録と一致した。各系列で出力の 1 ビットを変えたケース、活性の 1 ビットを変えて元の出力を残したケースを作り、位置 Root・Trace Root・Ticket と関係する全開示を更新した。4 ケースすべてで終了コード 2 を得た。[計算値・記録値・資料サイズと測定条件](../../../evidence/palw/pgm1-common-runtime/output-projection-court.json)

### 最終層の carry から投影直前の正規化を再計算する

`activation-indices` は post block の入力 carry 0 を実際に書いた直前の block occurrence・ノードを解決する。層番号とスロットを含めて、同じ Ticket・同じ位置の carry 全体と、投影に渡す正規化済みベクトルの指定 lane を認証する。SmolLM2・Mixtral の整数プログラムでは carry の二乗和、平均と epsilon、固定小数点の逆平方根、lane ごとの乗算・丸め・clamp を参照評価する。他の入力を要求する計算は資料不足として終了する。

```sh
target/debug/palw-check-ticket-tile activation-indices program.bin "$digest" "$position" "$lane"
# Panel の再実行で各 index を開き、最後の出力を norm.bin、それ以外を順に配列 carry に入れる。
target/debug/palw-check-ticket-tile prepare-activation "$model" "$limit" "$eos" frame.bin "$digest" "$attempt" "$ticket" "$position" "$lane" norm-params.bin "${carry[@]}"
target/debug/palw-check-ticket-tile check-activation norm-params.bin "$digest" "$attempt" "$ticket" "$position" "$lane" norm.bin "${carry[@]}"
```

最初の生成位置の lane 0 は SmolLM2 が −578、Mixtral が 563 で、Metal の記録に一致した。carry 側を 1 ビット変更して元の出力を残すと計算値はそれぞれ −646、559 になった。出力側だけの 1 ビット変更も両系列で検出した。変更したケースでは位置 Root、Trace Root、Ticket、各タイルの経路をすべて再構成した。検査資料は重み片・program・全タイルを合わせて 39,737／44,351 バイトだった。[正規化の実測値と各 Ticket](../../../evidence/palw/pgm1-common-runtime/final-activation-court.json)

### 各層の Attention 投影と RoPE を再計算する

`layer-vectors PROGRAM DIGEST LAYER` は、固定した TIR の層（0 始まり）を走査し、単一の committed ベクトルとパラメータ・定数・位置から到達できる出力候補を、入力 node・出力 node・出力幅の順に列挙する。候補は有界評価の入口で、演算予算やパラメータ開示の上限は準備側と検査側で実際に評価して確認する。通常 Node は対象の層・入力 node・出力 node・lane を争点に従って指定し、実行仕様の依存関係と、同じ Ticket の各開示を検査する。

```sh
target/debug/palw-check-ticket-tile layer-vectors program.bin "$digest" "$layer"
target/debug/palw-check-ticket-tile layer-indices "$layer" "$src" "$dst" program.bin "$digest" "$position" "$lane"
# 指示されたタイルを Panel が再実行で開き、最後のタイルを output.bin、残りを順に inputs に入れる。
target/debug/palw-check-ticket-tile prepare-layer "$layer" "$src" "$dst" "$model" "$limit" "$eos" frame.bin "$digest" "$attempt" "$ticket" "$position" "$lane" params.bin "${inputs[@]}"
target/debug/palw-check-ticket-tile check-layer "$layer" "$src" "$dst" params.bin "$digest" "$attempt" "$ticket" "$position" "$lane" output.bin "${inputs[@]}"
```

SmolLM2・日本語 Mixtral の第 2 層で、Q・K・V の各整数投影、位置回転後の Q・K を個別に照合した。各モデルの最初の生成位置・lane 13 の計 10 出力が Metal の記録と一致し、同じ 10 出力の 1 ビットを変更して正しい経路・Ticket を作り直すと算術不一致を検出した。正しい Ticket で開いた Q を V 投影の入力に指定した別試験では、規定の正規化済み入力が欠けているため両系列で資料エラーを返した。過去位置の K・V に依存するスコア・文脈ベクトルは別途履歴開示を要する。[開示座標・整数値・再封印結果・費用](../../../evidence/palw/pgm1-common-runtime/attention-layer-vectors.json)

### 過去の K・V から Attention の文脈ベクトルを検査する

`history-targets` は指定した層から、局所再計算で履歴を読む committed ベクトルとその幅を列挙する。対象の層・ノード・位置・lane は争点から固定する。参照評価器が過去の KV を要求すると、検査器は固定プログラムの state・layer から、その行を書いたノードと元の位置を解決する。同じ Ticket で開いた元位置のタイルを検査し、参照された lane を供給する。現在位置の行も同じ計算仕様から得られる。これにより 1 成分を得るための履歴内積、softmax の整数近似、V の加重和と丸めを再計算できる。

```sh
target/debug/palw-check-ticket-tile history-targets program.bin "$digest" "$layer"
target/debug/palw-check-ticket-tile history-indices program.bin "$digest" "$position" "$layer" "$node" "$lane" > coordinates.txt
# 各行の位置・index を --open-trace-tile "0,位置,index" として Panel の再実行に渡す。
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json history.set --record-tiles 0
target/debug/palw-check-ticket-tile prepare-history "$model" "$limit" "$eos" frame.bin "$digest" "$attempt" "$ticket" "$position" "$layer" "$node" "$lane" history.set params.bin
target/debug/palw-check-ticket-tile check-history params.bin "$digest" "$attempt" "$ticket" "$position" "$layer" "$node" "$lane" history.set
```

座標の事前計画は外部入力にゼロを仮置きする。データ依存のアドレスが変わった場合、準備・検査は必要な位置とタイル番号を返して停止する。両方とも数値を得る経路では実際の重みと認証済みの開示を要求する。上限は入力 512 タイル、出力 1 タイル、評価 131,072 要素・131,072 reduction terms。重み資料は最大 16 片・1 MiB。履歴窓と計算予算に収まる争点を扱う。過去位置の K・V を生成した算術は、その元位置で別途争う。

履歴資料を要求する `prepare-history-used` は、入力タイルが未提出の場合に終了値 3 と不足した位置・index を返す。壊れたタイルや Ticket 不一致は終了値 1 となる。局所化ツールは不足分を列挙し、単独 Panel から取得できる位置は `panel_open_coordinates` にも示す。SmolLM2-135M と日本語 Mixtral で欠落と破損を区別し、正常資料の補充後に元のパラメータ資料と全バイトが一致することを確認した。[実モデルでの再取得試験](../../../evidence/palw/pgm1-common-runtime/history-opening-retry.json)

履歴長で形状が変わる committed tensor には、対象位置とブロックの窓幅から求めた各次元を使う。`layer-tensors PROGRAM DIGEST LAYER POSITION` はその位置での形状を列挙する。Llama fixture の履歴追記を明示的に commit する別の program で、位置 1 の形状は [2, 16]、位置 19 では [16, 16] となった。後者の先頭 lane は窓内で最も古い位置 4 の値 6291 と一致した。値を 6290 に変更して Ticket を再構成した資料をモデル非保有の検査器に渡すと算術不一致、別 Ticket を指定すると認証失敗となった。[照合条件と値](../../../evidence/palw/pgm1-common-runtime/window-shaped-history.json)・[モデルなしで再検査できる資料](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/window-shaped-history.zip)

層タイルの形状やヘッダが異なる場合、`localize_decoder_trace.py --model` は Panel の座標を手がかりに、固定プログラムから元 claim のタイル番号・型・形状・データ長を求める。通常 Node の `check-layer-geometry` は Ticket と開示経路を先に照合する。位置 19 で [16, 16] を [8, 32] に変えて再封印した試験では、タイル 0・4・6・7 の順に不一致を絞った。保存資料はプログラムと元 claim の 1 タイルで、モデルと Panel の報告を持たない通常 Node が矛盾を確認した。別 Ticket の資料は認証エラーになる。[構造の反証資料](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/window-shaped-geometry.zip)・[固定 Ticket と試験結果](../../../evidence/palw/pgm1-common-runtime/window-shaped-history.json)

M1 Max の実重みで第 2 層・最初の生成位置の文脈ベクトルの lane 13 を検査した。SmolLM2 は位置 101 で 206 タイル、Mixtral は位置 80 で 246 タイルを各 1 回の Metal 再実行から開いた。元の整数値は 1440 と 4299。位置 0 の V の指定 lane を変更し、出力を維持して位置 Root・Trace Root・Ticket と全開示を再構成すると、再計算値は 1437 と 4284 になり、両方で矛盾を検出した。出力だけの変更も検出した。16 位置窓の小規模試験では窓を超えた位置の再計算と、別位置の真正な開示・欠落・壊れた一括資料の拒否を確認した。[実モデルの値・Tile 件数・費用・各 Ticket](../../../evidence/palw/pgm1-common-runtime/attention-history-court.json)

履歴資料をまとめて取り出すときは、選択した全位置への Merkle 経路を Trace 1 回の走査で作る。争点の claim を別に指定した場合は対象位置ごとに Panel との commitment の一致を確認する。学習済み Dense の 102 位置・206 タイルで資料生成が 28.2 ms から 1.2 ms、日本語 MoE の 81 位置・246 タイルで 18.9 ms から 1.3 ms になった。レポート読込後の梱包のみの中央値。正常・出力改変・過去位置の値の改変で、両モデルとも従来資料と全バイトが一致し、独立した局所検査器が各改変を検出した。[計測値と局所判定](../../../evidence/palw/pgm1-common-runtime/batched-history-export.json)

履歴の反証資料を作る際、利用可能な開示が 1～513 件なら 1 ファイルにまとめて資料作成器に渡す。実際に必要だった開示が全件なら同じファイルを Court に渡し、余分な開示があれば必要な分だけを梱包する。SmolLM2-135M では完了時の作業ディレクトリが 211 ファイルから 5、日本語 Mixtral では 251 から 5 になった。両方式が作った ZIP 内の全ファイルが一致し、モデル非保有 Court がどちらも同じ矛盾と判定した。[対象座標・ファイル数・実割当バイト数](../../../evidence/palw/pgm1-common-runtime/packed-history-preparation.json)

### MoE の expert 選択と中間演算を検査する

`layer-tensors program.bin "$digest" "$layer"` で固定形状を持つ committed tensor を列挙できる。争点の lane は行優先の平坦な index で指定する。上記の `history-indices`、`prepare-history`、`check-history` が各次元も照合する。日本語 Mixtral の第 2 層・位置 80 で、選択された二つの expert ID、route weight、gate、up、activation、product、down をそれぞれ独立再計算した。8 件とも値が一致し、各出力の 1 ビットを変更して Ticket を再封印した 8 件すべてで矛盾を検出した。gate の形状を同じ要素数の `[2,2400]` から `[3,1600]` に変えると資料エラーになった。

この 8 件に必要な同一位置の 54 タイルは 1 回の全面再実行（13.466 秒）で開示できた。以前の 4 回の再実行（計 39.339 秒）と全開示がバイト単位で一致した。同一位置に上限の 513 タイルを指定した別実行でも 513 件すべてを取得し、重複する 54 件が一致した。時間は他ジョブも動く M1 Max での実測。[タイル座標・再計算値・改変後の Ticket と判定](../../../evidence/palw/pgm1-common-runtime/routed-expert-court.json)

### 入力埋め込みの局所算術検査

`check-pre` は、pre block の第 1 carry を生成する TIR ノードを固定済みプログラムから選び、指定位置の最大 64 lane を参照評価器で再計算する。SmolLM2 と Mixtral の対象プログラムでは、入力 token で embedding とスケール値を引き、整数乗算、丸め付き除算、i32 範囲への clamp を行う。入力中の位置では Input Root、生成中の位置では直前の生成 token を Answer Root へ照合する。モデル重みを保有する側は、評価器が実際に参照したパラメータ片と inventory の経路を提出する。検査側は同じ decoder digest に固定された program・inventory と、Ticket に固定された Trace タイルを使う。

Panel は `localize_decoder_trace.py CLAIM PANEL CHECKER SPEC ATTEMPT CLAIM_TICKET PANEL_TICKET --pre-model MODEL --evidence dispute.zip` で、最初に異なるタイルが pre block の第 1 carry の場合に、入力または直前回答の token 経路・数値タイル・参照したパラメータ片をまとめる。元の claim に対する算術不一致を確認してから保存する。通常 Node は `check_decoder_decision_dispute.py verify dispute.zip CHECKER SPEC ATTEMPT CLAIM_TICKET` で照合する。SmolLM2 と日本語 Mixtral の prefill・decode で改変した lane を 4 件とも検出し、別 Ticket は拒否した。正しいタイルからは反証を発行しなかった。[両系列の座標・Ticket・裁定値](../../../evidence/palw/pgm1-common-runtime/pre-carry-bundles.json)・[モデル非保有で確認できる Dense decode の資料](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/dense-pre-carry.zip)

```sh
# 資料保有側。panel.json は指定位置の pre-carry タイルを開いた再実行報告
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json pre-tile.bin
python3 -B misaka/palw/tir/lower/tools/export_ticket_tile.py panel.json token-path.bin --execution-token
python3 -c 'import json,sys; sys.stdout.buffer.write(bytes.fromhex(json.load(open("panel.json"))["decoder_spec"]["canonical_hex"]))' > frame.bin
target/debug/palw-check-ticket-tile prepare-pre "$model" 8 2 frame.bin "$position" "$token" "$lane" pre-sources.bin
# 検査側。上の三つの開示資料と、元試行から固定した引数を渡す
target/debug/palw-check-ticket-tile check-pre pre-tile.bin pre-sources.bin token-path.bin "$digest" "$attempt" "$ticket" "$position" "$token" "$lane"
```

CLI の終了コードは一致が 0、資料不足・別試行・別 token 等の入力エラーが 1、認証済みの算術不一致が 2。有効な開示をすべて確認した場合にだけ、最初の不一致 lane と計算値・記録値を返す。この局所検査の予算は、仕様・プログラム・パラメータ開示を合わせて 1 MiB、最大 16 パラメータ片、計算 4,096 要素・8,192 reduction terms。タイル資料と token 経路は別に、それぞれ最大 6,519 バイトと 2,048 バイト。状態・履歴・他の committed node を要求する演算にはそれらに対応する検査経路が必要になる。[実モデルの再計算と再封印した異常例](../../../evidence/palw/pgm1-common-runtime/pre-carry-court.json)

### ジョブの公開・取消とファイル KV

M1 Max で実重みの SmolLM2 と Mixtral を各一回ずつ、CPU で生成し Metal で再実行した。両役割で 2 位置処理後に SIGINT を送ると、3.42～9.87 ms で終了し、公開先と一時ディレクトリは残らなかった。同じ公開先で先頭から再試行し、常駐 KV で記録した四 Root・Ticket・Readout と照合した。KV ファイルの実割当は Dense が 2,514,944 バイト、MoE が 901,120 バイト。CPU 生成と Panel 再実行の所要時間はそれぞれ Dense が 46.07 秒と 33.95 秒、MoE が 23.78 秒と 32.44 秒だった。同じ実機で QF1 も実行中の測定である。[ジョブ別の計測値と条件](../../../evidence/palw/pgm1-common-runtime/managed-file-kv.json)


ファイル KV を使う共通 worker は `--host-pool-directory DIR --host-pool-bytes TOTAL` で QF1 と同じホスト台帳に参加できる。重みをマップする場合はファイル長、ストリームする場合は配置予算を、モデルを保持する間だけ予約する。各レコードの実行前に KV ページャの生存 window とチェックサムのバイト数を加え、ページャの終了時に返す。完了済みレコードだけの復元は重みの予約だけで実行できる。`host_placement` は worker 自身の予約ピークと実行後残量を返す。これは重みと KV の論理配置量であり、プロセスの RSS・Trace・出力バッファはそれぞれ別に計測する。

既存台帳の優先枠はローカルの管理者が設定する。worker の既定は `new`。継続ジョブは `--host-pool-priority ongoing`、検証用 Panel は `--host-pool-priority panel` で設定済みの枠を継承できる。この指定はローカルのスケジューリングにだけ使用する。M1 Max の試験では、SmolLM2 の生成とストリーム配置の日本語 Mixtral Panel が 315,004,672 B の枠を共有した。Panel 用に残した容量への新規生成の割り込み、使用中の過剰予約、ロック待ちの期限超過を拒否し、生成プロセスを強制終了した後に同じ出力先で完了した。[台帳の予約量・優先枠・Ticket](../../../evidence/palw/pgm1-common-runtime/host-placement-pool.json)

共有 RAM 不足時の `decoder refusal` は、予約用途、要求量、worker がすでに保持する量、台帳で使用できる量、優先枠の上限を返す。2 件の fixture で、重みを保持したまま KV が 1 バイト不足する場合は `change_request_or_capacity`、別の推論 worker が一時的に重み枠を占有する場合は `capacity_available` となった。後者は競合 worker をキャンセルした後、同じコマンドで両 Ticket と全記録を再現し、ホスト予約を全量解放した。[容量不足・競合・再実行の記録](../../../evidence/palw/pgm1-common-runtime/host-capacity-refusal.json)

一時 KV ファイルを使う worker に `--scratch-pool-directory DIR --scratch-pool-bytes TOTAL` を指定すると、QF1 と同じ台帳で一時ファイルの論理バイト数を制限できる。各レコードは実入力長・生成上限・モデルの KV 形状から必要量を求め、ファイル作成前に予約する。レコードの終了で予約を解放し、完了済みレコードの復元では新規予約を消費しない。ファイルシステムでの実割当はブロックサイズに依存するため別に測定する。

SmolLM2 生成の 2,511,360 バイトと Mixtral Panel の 901,120 バイトで合計 3,412,480 バイトの枠を使い切り、3 番目のジョブを空き 0 で拒否した。生成側の強制終了後に再予約でき、両ジョブの全レコードが CPU の記録に一致した。台帳ロックを保持した試験では 5 秒の期限で未公開のまま終了した。[論理量・実割当・期限と Ticket](../../../evidence/palw/pgm1-common-runtime/scratch-pool-jobs.json)

同じ GPU を使う複数の worker は、各ジョブの `--metal-buffer-bytes N` と共に、同じ管理ディレクトリと合計容量を `--device-pool-directory DIR --device-pool-bytes TOTAL` で指定できる。モデルを開く前に N バイトを予約する。容量を超えるジョブには要求量・空き・合計を返す。この枠が扱うのは参加プロセスが管理するデバイスバッファであり、GPU 全体の実測使用量は別に記録する。

M1 Max の 16 MiB 枠で SmolLM2 の生成と日本語 Mixtral の Panel が各 8 MiB を同時に予約した。3 番目の 8 MiB は空き 0 で拒否された。生成側を強制終了し、同じ出力先で再実行すると未使用になった予約は回収され、両ジョブの全レコードが CPU の記録と一致した。台帳を別プロセスがロックしている場合も 300 ms の期限で終了し、途中の結果は公開されなかった。[各ジョブの Ticket・Metal 使用量・期限の実測](../../../evidence/palw/pgm1-common-runtime/device-pool-jobs.json)

macOS・Linux の `palw-tir-generate --publish-job DIR` は、固定 decoder と HEX64 入力に対する一回の生成または全面再実行を扱う。生成時は `report.json` と `readout.i32le`、再実行時は全件照合済みの `report.json` をまとめて公開する。親ディレクトリと同じファイルシステム内の一時ディレクトリで処理し、最後に既存の出力先を置換しない rename を行う。report・Readout・作業ディレクトリを同期してから取消・期限を再確認し、rename 後に公開先と作業元の親ディレクトリを同期する。公開後の同期失敗は公開前のエラーと区別して表示する。複数 worker が同じ出力先を指定しても公開できるのは一つ。成功済みの結果は読み出して再利用できる。

```sh
target/debug/palw-tir-generate "$model" --attempt-frame "$frame" --expect-decoder "$digest" --eos 2 --new-tokens 8 \
  --trace-positions --prompts "$miner_jobs" --publish-job producer --progress-every 8 --deadline-ms 600000 \
  --kv-host-bytes 16777216 --kv-disk-bytes 67108864 --output-budget-bytes 1048576
target/debug/palw-tir-generate "$model" --attempt-frame "$frame" --expect-decoder "$digest" --eos 2 --new-tokens 8 \
  --trace-positions --prompts producer/report.json --replay-inputs "$panel_jobs" --replay-readout producer/readout.i32le \
  --publish-job panel --kv-host-bytes 16777216 --kv-disk-bytes 67108864
```

単独の生成（`--prompts`）と全語彙の logits 測定（`--sequences`）にも `--deadline-ms` を指定できる。node-runtime ビルドがモデル認証から入力待ち・推論まで同じ期限を適用する。

`--progress-every N` は完了した位置数を標準エラーへ出す。SIGINT による取消は終了コード 130、単調時計の期限超過は 124。モデル認証中、位置の処理中、最終公開前に停止を確認する。取消・容量不足・再実行不一致では私有の作業ディレクトリを回収する。チェックポイントを指定しない場合は先頭からやり直す。同じ公開先で再試行すると、終了した worker の作業ディレクトリを回収する。生きている worker の所有権は OS のファイルロックで判定する。

単一レコードのファイル KV 実行では、たとえば生成側に `--save-prefill producer.ckpt --prefill-position 48 --checkpoint-budget-bytes 16777216` を加えると、先頭 48 位置の確定後に私有ファイルを保存する。再開時は保存用の引数を `--resume-prefill producer.ckpt` に置き換え、次の入力位置から実行する。Panel は自身の再実行から専用ファイルを作成する。保存した Trace は再実行対象の同じ位置と照合する。ファイルは固定 decoder・試行・入力列・生成規則・役割に紐付き、固定状態と有効な KV 行だけをページ単位で転送する。検査和は私有ファイルの破損検出に使う。各 worker は自身が管理する保存先を使い、再開が不要になればそのファイルを削除する。[実モデルでの強制終了と再開](../../../evidence/palw/pgm1-common-runtime/prefill-restart.json)

回答の生成中は `--save-decode miner.ckpt --decode-decision 4` で 4 判断目の確定後に保存し、`--resume-decode miner.ckpt` で続行する。生成済み ID、各判断の Readout と Trace 内の位置、固定状態、KV を保存する。Panel は保存直前に Readout のコピーを自身が照合した行と突き合わせ、再開時にも提出資料を照合する。EOS または生成上限で既に終了していれば、追加トークンを生成せず同じ結果を公開する。指定判断に届く前に EOS に達した場合は、その回答が完成し、指定位置の保存ファイルは生成されない。

再開時に新しい保存先と元より後の位置を指定すれば、最初の入力処理から回答の生成中まで複数回に分けて続行できる。CPU と Metal の選択は復帰先で変更できる。単一ジョブの実モデル試験、保存時に提出資料を変更した拒否例、バックエンドを切り替えた試験結果を記録した。電源断時の試験は残る。[回答生成中の強制終了と再開](../../../evidence/palw/pgm1-common-runtime/decision-restart.json)

ファイル KV では、入力長と生成上限から事前に位置数を定め、各 record 専用の一時ファイルを予約する。host 予算の対象は生存中の履歴 window と行チェックサムで、ディスク予算の対象は KV ファイル。出力予算は別に、生成した Readout と JSON の論理バイト数に適用する。重み・GPU の上限は既存のオプションで指定する。実際の予約量・ファイル割当・読み書き量・照合行数は report の `file_kv` に record 順で記録する。

管理 worker は提出レポート、固定入力、attempt frame、Panel の Readout、復帰用チェックポイントについて、入力待ちの間も SIGINT と単調時計の期限を確認する。通常ファイルは開いた記述子から読み、パイプはブロッキング I/O を補助スレッドで行い、最大 64 KiB のチャンクを同期的に渡す。入力側が停止してもジョブ側で予約と作業ディレクトリを解放できる。Panel の判断をチェックポイントへ保存する際には、元の Readout ファイルの同じ記述子を複製し、再実行中の読み取り位置を変えずに対象行をコピーして観測済みハッシュと照合する。パイプからの通常再実行に対応し、判断行を再読して保存する場合は通常ファイルを使う。

2 件のジョブで最後の Readout が 1 バイト不足した状態と、全データ受信後に送信側が EOF を返さない状態の両方から SIGINT で停止した。どちらも成果物の公開前に終了した。別の試験では待機中の Panel が GPU 予算を全て占有し、別 worker の要求が拒否された。取消後に同じ GPU・host・scratch 容量と同じ出力先で再実行すると元の Ticket に一致した。Readout のパスを実行途中で FIFO に差し替えても、開いていた通常ファイルから判断を保存し、そのチェックポイントから元の 2 件を再現した。[入力条件・終了コード・解放後の再実行](../../../evidence/palw/pgm1-common-runtime/interruptible-inputs.json)

### 複数件のジョブの再開

生成側・Panel ともに `--batch-checkpoints DIR --batch-checkpoint-bytes N` を指定できる。DIR は worker のアカウントが管理する専用ディレクトリで、同時に開く worker は一つ。別のジョブを並行実行するときは別の DIR を指定する。各レコードの照合が済むと、生成済み ID、判断ごとの Readout、位置ごとの Trace を保存する。完了済みレコードの KV は破棄する。上限 N はこのディレクトリに保持するレコードの論理バイト総数で、途中位置の保存ファイルや最終出力にはそれぞれの予算を使う。新規レコードが予算に収まらなければ、既に保存したレコードから予算変更後に再開できる。

worker は各未保存レコードについて、推論と KV 予約の前に、Trace・生成 ID・Readout の必須保存量をキャッシュの残り予算と比較する。EOS ありのバッチでは 1 判断で止まる場合を下限とし、実行後は実際の判断数で検査する。途中状態を保存する直前には、固定状態とその時点で有効な KV 行を含む正確な論理バイト数を計算する。予算不足は必要量と残量を返し、その保存の一時ファイルを作る前に停止する。最終ファイルの実サイズも照合する。完了レポートの `batch_checkpoints` には、開始時の既存分、今回書いた分、終了時の保持合計を論理バイト数で記録する。

単独の途中保存で到達が決まっている位置は、実行前に固定状態と、その位置で残る KV 行を含めて保存容量を見積もる。日本語 Mixtral の Panel では入力 80 位置の途中保存に 830,180 バイトを要した。予算が 1 バイト小さい場合は最初の位置を計算する前に終了し、予算がちょうどの場合は保存・再開に成功した。再開後は残りの入力 1 位置と decode 7 位置を実行し、元の四 Root・Ticket・Readout 行と照合した。EOS で到達しない可能性のある 2 判断目以降の保存は、実際に到達した時点で容量を判定する。[途中保存・復元の計測](../../../evidence/palw/pgm1-common-runtime/assigned-panel-budget-moe.json)

単独の途中保存は保存先ごとのリースで書き込みを保護する。書き込み途中でプロセスが強制終了した場合、同じ保存先への次の保存時に、終了した worker の一時資料を回収する。完了済みのバッチレコードは再開に利用できる。[容量境界と強制終了後の回収試験](../../../evidence/palw/pgm1-common-runtime/checkpoint-capacity.json)

保存したレコードは固定 decoder、役割、試行、フレーム済み入力と生成規則から検索する。再実行時は要求された順に各レコードを読み、四 Root と Ticket を再構成する。Panel は再開時にも、手元で固定した入力、提出された Trace・Readout・生成列・work と照合する。Court のタイル開示を指定したレコードは実行し直す。採掘・検証の出力ディレクトリは、全レコードが完了した時点で一括公開する。キャッシュの保持が不要になったら専用ディレクトリ単位で削除できる。

たとえば、生成側が 2 件目の 4 判断目で途中状態も保存するには、通常の生成コマンドに以下の引数を追加する。再開時は同じバッチ用 DIR と、同じ役割で保存した途中ファイルを渡す。レコード番号は 0 始まり。

```sh
# 初回
--batch-checkpoints miner-records --batch-checkpoint-bytes 1048576 \
  --checkpoint-record 1 --save-decode miner-second.ckpt --decode-decision 4
# 強制終了後
--batch-checkpoints miner-records --batch-checkpoint-bytes 1048576 \
  --checkpoint-record 1 --resume-decode miner-second.ckpt
```

M1 Max 上で SmolLM2 と日本語 Mixtral の実重みを使い、各系列で異なる試行と入力を 2 件ずつ実行した。各レコードの生成上限は 8。2 件目の 4 判断目で生成側・Panel をそれぞれ強制終了した。新しいプロセスは 1 件目を保存資料から再構成し、2 件目の残り 4 判断を計算した。復帰から公開まで Dense は生成 3.32 秒・Panel 3.09 秒、MoE は生成 2.43 秒・Panel 3.32 秒。全レコードと Readout を中断なしの Metal 実行および独立 codec で照合した。2 件分の完了レコード保存量は Dense 66,904 バイト、MoE 65,288 バイト。2 件すべて完了済みの場合は KV の RAM・ディスク予算を各 0 バイトにしても復元した。これらは QF1 実行と同じ実機で測った短いジョブの値である。[強制終了・全件復元・並列再開の記録](../../../evidence/palw/pgm1-common-runtime/batch-restart.json)

### 連続する推論と独立再実行の測定

`palw-tir-generate --record-resources` は、管理ジョブの最初の推論前、各レコードの間、最後のレコードを解放した直後に、標準エラーへ `decoder resources` で始まる JSON を 1 行ずつ出す。各サンプルには完了レコード数、総数、生成／Panel の役割、経過時間、OS が観測したプロセスメモリが入る。Metal 指定時はデバイスが報告できる現在の割当バイト数も採取する。OS の値は QF1 と同じ取得処理を使い、取得不能な値は null になる。バッチの最終サンプル取得後に Readout の終端検査と公開処理が続くため、完了判定には worker の成功と公開成果物の両方を使用する。

長時間試験では、品質測定の 6 入力・試行値を先頭に置き、その後は同じ 3 問の試行値を決定論的に変更する。以下は 1 系列を 32 件で実行する例。両系列を並行して実行する場合はそれぞれ別の作業ディレクトリに出力する。

```sh
tools=misaka/palw/tir/lower/tools
python3 -B "$tools/check_decoder_soak.py" jobs "$quality" "$frame" 32 > jobs.json
RAYON_NUM_THREADS=3 python3 -B "$tools/check_decoder_candidate.py" \
  target/debug/palw-tir-generate "$artifact" "$tokenizer" "$frame" jobs.json "$digest" \
  --court-checker target/debug/palw-check-ticket-tile --limit 8 --eos 2 \
  --producer-weight-bytes 104857600 --panel-weight-bytes 104857600 --metal-buffer-bytes 8388608 \
  --kv-host-bytes 16777216 --kv-disk-bytes 67108864 --record-resources > trial.json 2> worker.log
python3 -B "$tools/check_decoder_soak.py" audit "$quality" "$frame" 32 trial.json worker.log > samples.json
```

`quality` は該当系列の `quality-dense.json` または `quality-moe.json`。審査ツールは全件の独立再実行・四 Root・Ticket・End を確認する。監査コマンドは workload とフレームの同一性、既測定 6 件の出力 ID と Ticket、両 worker の観測列に欠けや重複がないことを照合する。メモリの増減と運転時間は測定値として読む。

日本語 tiny Mixtral の同じ 32 試行を Metal 生成と別プロセスの Metal Panel で完走した。以前の CPU 生成と比較し、全 2,806 位置・256 判断の四 Root・Ticket、生成 ID、停止理由、Readout 全 655,360 バイトが一致した。保存資料を展開して割当入力を suite と固定品質ケースから別途再生成し、モデルなしで両報告の全 claim、全 32 件の End と位置 80 の Readout タイルを再検査した。実時間は生成 868.421 秒、Panel 908.653 秒（QF1 上限試験と同時実行）。[照合結果と使用量](../../../evidence/palw/pgm1-common-runtime/mixtral-32-review.json)・[再検査用の両報告・入力・Readout・Court 開示](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/mixtral-32-review.zip)

日本語 tiny Mixtral の 32 件連続試験は、CPU 生成 1,524.217 秒、独立した Metal Panel 再実行 502.053 秒で完走した。2,806 位置・256 判断を処理し、全件の記録・Readout を照合した。四 Root と Ticket は独立 codec と一致し、モデル非保有の検査器で 32 件すべての End を確認した。両 worker の重み予算は各 100 MiB、OS が観測した最大 RSS はそれぞれ 314,015,744 B、346,636,288 B。Panel で Metal の対象演算を 276,936 回実行した。同一マシンで他の試験も並行した測定であり、試験を超える連続運転時間や別機種の速度は未測定。[モデル・入力の識別子、全 Ticket、資源と局所検査結果](../../../evidence/palw/pgm1-common-runtime/soak-32-moe.json)

`--record-resources` の `first_token` は、直前に完了した record の最初の生成 ID を確定した時刻を、record の解析開始と worker のモデルのオープン開始からそれぞれマイクロ秒で記録する。Panel では提出値との ID 照合後に計時する。復帰で取り戻した ID には `restored`、推論した ID には `generated` を記録し、soak 監査が別々に集計する。初期サンプルと出力 ID がない場合は null。各試行の時刻は診断データに含める。

SmolLM2-135M の 32 件では、CPU 生成が 3,137.941 秒、独立した Metal Panel 再実行が 2,277.355 秒で完了した。3,498 位置・256 判断を処理し、全 32 件で四 Root・Ticket・Readout が一致した。モデル非保有の検査器で各 End と 1 件の Readout 開示を検査した。CPU と Panel の最大 RSS はそれぞれ 140,148,736 B、154,861,568 B、Panel の Metal 対象演算は 836,940 回。これらは他の処理と並行した実測値である。初回 Panel の公開ディレクトリは削除前の容量測定が間に合わず、その値は未計測とした。同じ 32 試行を別の Metal Panel で再実行して全件を照合し、保持した公開出力のファイル長は 640,944 B、ディスク割当は 663,552 B と測定した。[全試行・局所検査・メモリ・処理時間](../../../evidence/palw/pgm1-common-runtime/soak-32-dense.json)

候補試験の `core_readout` は、各試行の全判断・全 lane を規定順に並べた i32le の実バイト列を比較する。同じ長さ・SHA-256 の候補はバイト単位で照合する。SmolLM2-135M の 3 問・32 試行では、496 組のうち生成 token 列が一致したのは 156 組、Readout 全体が一致したのは 0 組だった。この標本から他の入力での衝突率や正しい Ticket の生成費用は決まらない。[試行別の判断数・バイト数・Readout digest](../../../evidence/palw/pgm1-common-runtime/core-readout-dense.json)

日本語 tiny Mixtral では同じ 3 問・32 試行を Metal で再生成し、先行する CPU・Panel 試験と全 Readout の SHA-256 および各試行の四 Root・Ticket が一致した。496 組中、生成 token 列の一致は 32 組、Readout 全体の一致は 0 組だった。[Mixtral の試行別結果と先行試験との照合](../../../evidence/palw/pgm1-common-runtime/core-readout-moe.json)

同じ 32 試行で先頭から同一の入力 token が何位置続くかも調べた。SmolLM2 は延べ 3,274 入力位置に対して異なる prefix が 2,974 個あり、同一 prefix の再出現は固定ヘッダで 279 位置、challenge 内で 21 位置あった。Mixtral の 2,582 入力位置では、同一 prefix の再出現は固定ヘッダで 155 位置、challenge 内で 21 位置だった。`check_decoder_soak.py audit` の `prefill_prefixes` で追試できる。この数は因果的な前処理で共用できる入力の範囲を表し、KV を保持する費用や Ticket・Trace の生成時間を含まない。

保存済みのジョブで同じ集計を再現するには、以下のコマンドを使う。指定した decoder と入力に対する四 Root・Ticket を照合してから JSON を出力する。管理形式のレポートは descriptor を別に渡すと 1 回、省略すると 2 回の逐次走査で検査する。FP32 品質比較も同じ検査を行い、判定に使う入力 ID、生成 ID、work だけを各試行から保持する。固定 target 付きの報告には生成時と同じ `--fixed-target` を渡す。

```sh
python3 -B "$tools/check_decoder_work.py" producer/report.json jobs.json producer/readout.i32le "$digest" \
  --descriptor descriptor.json --measure-readout
```

候補試験と四 Root の独立検査は、固定ジョブファイルを 1 件ずつ読み、同じ順序の提出レコードに対応付ける。合成した 8,192 件（各 512 token）の入力読み取り単体では、全 attempt と全 token ID の digest が一致し、M1 Max で最大 RSS は一括読み込みの 248,840,192 B から 20,692,992 B になった。重複検査用の attempt 集合や候補試験の測定記録は件数に応じて増える。[入力読み取りの測定条件](../../../evidence/palw/pgm1-common-runtime/streamed-job-inputs.json)

固定済みジョブから閾値を満たす試行を取り出すには、Miner の提出物を次のコマンドで検査する。全件の Input・Answer・Readout・Trace の Root、Ticket、停止理由、target 判定と末尾までの Readout を照合した後、`Ticket < target` の試行を元の順序で JSON に返す。各候補の元番号・attempt・work を、指定した decoder・target とともに Panel の割り当てに使える。末尾の破損を検出した場合も途中の候補は出力しない。チェーンの claim 受付と受賞は後続の結合試験で確認する。

```sh
python3 -B "$tools/check_decoder_work.py" producer/report.json jobs.json producer/readout.i32le "$digest" \
  --fixed-target "$target" --target-candidates
```

SmolLM2-360M の Metal Miner が 2 件を生成し、閾値と等しい Ticket を除いた 1 件を CPU Panel が独立再実行した。落選した末尾レコードの Readout を 1 ビット変えた試験では、そのレコードの不一致を報告し、先頭の候補も出力しなかった。候補一覧の一時保存と最終出力には `--output-budget-bytes` で上限を指定できる。この実測では 1,223 バイトちょうどで既存出力と全バイトが一致し、1 バイト少ないと候補を一件も出力せず終了した。[候補と照合記録](../../../evidence/palw/pgm1-common-runtime/target-candidates-360m.json)

Panel がバッチ内の特定 claim を割り当てられた場合は、割り当て元で固定した decoder・attempt・Ticket と独立の jobs を渡す。次のコマンドは提出レコードを順に読み、担当 claim の Readout 範囲だけを切り出して四 Root と Ticket を再構成する。成功時に出力する元レコード番号と、切り出した資料内の番号（0）で開示位置を対応づける。残りの claim は推論も認証も行わない。学習済み SmolLM2-360M の 32 件の末尾（元番号 31）をこの経路で Metal 再実行し、全 8 判断と元のレコードが一致した。誤った Ticket と、末尾の Readout 1 ビットを改変した入力は、資料の公開前に拒否された。固定 target 付きの claim では両コマンドに同じ `--fixed-target` が必要になる。

```sh
python3 -B "$tools/stage_decoder_replay.py" producer/report.json jobs.json producer/readout.i32le assigned \
  "$digest" "$attempt" "$ticket"
palw-tir-generate "$artifact" --attempt-frame "$frame" --expect-decoder "$digest" \
  --new-tokens "$limit" --eos "$eos" --trace-positions --prompts assigned/report.json \
  --replay-inputs assigned/jobs.json --replay-readout assigned/readout.i32le --publish-job assigned-panel
```

採掘候補として割り当てる場合は、切り出しに `--require-winner --fixed-target "$target"`、再実行にも同じ `--fixed-target "$target"` を渡す。切り出しは独立に固定した Ticket が閾値と等しい場合を含め、落選した割当を資料の読み込み前に拒否する。当選した割当では元の四 Root・Ticket・target 判定・Readout を再構成してから公開する。日本語 Mixtral の Metal 生成 2 件から 1 件が当選し、CPU Panel の再実行で 8 判断が一致した。モデル非保有の Court 検査器は 1,308 バイトの End 開示から停止理由 LIMIT と実長を確認した。[当選・落選・再実行の実測](../../../evidence/palw/pgm1-common-runtime/target-candidates-moe.json)・[End 開示](../../../evidence/palw/pgm1-common-runtime/target-candidates-moe-end.bin)

割当の切り出しに `stage_decoder_replay.py --output-budget-bytes N` を指定すると、担当する 1 件の report・固定入力・Readout の合計論理バイト数を先に計算する。予算不足なら一時資料を作る前に必要量を返す。SmolLM2-360M と日本語 Mixtral の各 32 件バッチの末尾を切り出すのに必要な容量は 53,565 B と 39,419 B だった。それぞれ 1 B 少ない予算では出力せず、ちょうどの予算では上限を付けない場合と全ファイルが一致した。Mixtral の Metal 生成分について、独立 CPU Panel が切り出した割当から 8 判断を再実行し、元の 32 件目と全レコード・四 Root・Ticket が一致した。[割当と再実行の測定](../../../evidence/palw/pgm1-common-runtime/assigned-panel-budget-moe.json)

割り当てた 1 件の Panel レポートを元のバッチと直接照合するには、`localize_decoder_trace.py` または `check_decoder_decision_dispute.py prepare` に `--assigned-panel --record N` を渡す。N は元の claim 番号で、Panel 側で追加タイルを取得するときの番号は 0。Readout もそれぞれのファイルの対応位置から検査する。SmolLM2-360M の 32 件目で 8 判断・各 960 lane の一致を確認した。別の改変例では Panel の開示を claim に対応付け、位置 101・lane 0 の差（-199828 と -199827）をモデルなしで検出した。[照合記録](../../../evidence/palw/pgm1-common-runtime/assigned-panel-readout-360m.json)・[Court で再検査できる資料](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/assigned-panel-readout-360m.zip)

位置や Readout の照合、または生成判断の検査で単独 Panel に追加開示を依頼できる場合は、結果の `panel_open_coordinates` を worker の `--open-trace-tile` に渡す。取得後は、`export_ticket_tile.py panel.json tile.bin --assigned-panel --claim-report claim.json --coordinate N,POSITION,INDEX` で元の claim の Ticket に対応する開示を作成できる。生成判断の Answer 開示には `--decision-token` を追加し、履歴用の複数タイルは `--record-tiles N` でまとめる。対象 attempt・入力・位置 commitment が一致することを確認してから元の claim の経路を使用する。上記 360M の座標 `31,101,8960` を再出力した 1,807 B は保存済みの反証資料とバイト単位で一致した。

### BFT モデル審査担当に渡せる実測値

審査担当が候補の技術試験を手元で繰り返すには、固定済み HEX64 decoder digest と artifact、tokenizer、入力フレーム、ジョブを次の共通コマンドに渡す。CPU で四 Root・Ticket と Readout を生成し、別プロセスが指定重み予算で全面再実行する。独立 codec が両方の結果を照合し、モデル非保有の検査器が先頭ジョブの初回判断の Readout タイルを検査する。Metal を指定した場合は実際の GPU 処理を少なくとも 1 件要求する。出力 JSON は試験したモデル、実行ファイル、実入力をハッシュで特定する。

審査側で独立に固定したジョブを `--jobs` に渡すと、各 attempt の challenge と入力を正規フレームに並べ、Input Root と入力数を再計算する。固定 target 付き試行では `--fixed-target` で審査側の閾値と照合できる。

連続試験の全 claim を後から再検査する場合は、候補試験に `--review-directory review` を渡す。検査が完了すると、一つのディレクトリに `jobs.json`、生成側の `producer/report.json` と `producer/readout.i32le`、再実行側の `panel/report.json`、局所検査資料の `court/` が揃う。保存先には新しい名前を指定する。途中で失敗した試験はこの名前で公開されない。

検証者はモデルを持たずに保存資料を一括再検査できる。審査対象として固定した suite と、割当元から別途受け取った jobs を使い、生成側・Panel 側の両報告から各試行の四 Root と Ticket を再構成する。両報告の全レコード、Readout の全バイト、全件の End 開示と指定した Readout 開示を照合してから審査資料を出力する。閾値付き試験は割当元の `--fixed-target HEX` を追加する。

```sh
python3 -B misaka/palw/tir/lower/tools/decoder_review_material.py \
  "$suite" "$model_id" "$trial" --review-directory review \
  --jobs "$assigned_jobs" --court-checker target/debug/palw-check-ticket-tile
```

学習済み [SmolLM2-360M の 32 件](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/dense-360m-32-review.zip)と[日本語 Mixtral の 32 件](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/mixtral-32-review.zip)にはこの形式の資料を保存した。360M は CPU 生成・Metal Panel の各 32 件、全 End、位置 101 の Readout を再検査した。別 claim の End に差し替えた場合は対応するファイル名とともに拒否された。下記はリポジトリのルートから実行する 360M の再検査例。入力は保存した報告とは別に固定 suite と品質ケースから再生成する。

```sh
e=docs/evidence/palw/pgm1-common-runtime
tools=misaka/palw/tir/lower/tools
work=$(mktemp -d)
unzip -q "$e/dense-360m-32-review.zip" -d "$work"
python3 -c 'import json,sys; print(json.dumps(next(m["frame"] for m in json.load(open(sys.argv[1]))["models"] if m["id"] == "dense-360m")))' \
  "$e/quality-suite-360m.json" > "$work/frame.json"
python3 -B "$tools/check_decoder_soak.py" jobs "$e/quality-dense-360m.json" "$work/frame.json" 32 > "$work/assigned.json"
python3 -B "$tools/decoder_review_material.py" "$e/quality-suite-360m.json" dense-360m "$work/trial.json" \
  --jobs "$work/assigned.json" --review-directory "$work/review" --court-checker target/debug/palw-check-ticket-tile
```

後から特定 claim の資料を受け取った検証者は、同じ trial と固定 suite に対し `--court-directory openings --court-checker "$checker" --court-claim "$attempt" "$ticket"` を指定できる。attempt と Ticket は検証者が元 claim から固定する。対象の End ファイルを検査し、その claim が trial の Readout 採取先ならタイル・行開示も要求する。結果には元 record 番号と `readout_checked` が入る。trial が指定する開示ファイルが未到着の場合は終了値 3 とともにファイル名・必要バイト数・SHA-256 を返す。受領したファイルの長さ・ハッシュの相違、無効な開示、引数エラーは終了値 1 になる。指定した Court 検査器が Ticket に結び付いた End または Readout の矛盾を確認した場合は終了値 2 とし、該当する attempt・Ticket と検査器の診断を標準エラーに出す。正しい資料の到着後は同じ attempt と Ticket で再検査できる。360M・Mixtral とも末尾の claim は End 1 ファイル、先頭は End・タイル・行の 3 ファイルで再検査した。データ取得や申立の受付、期限、裁定の記録はチェーン側の担当となる。

開示が順不同で届く場合も、受領済みの資料で成立する局所検査を実行する。SmolLM2-360M と Mixtral の各 32 件バッチで、対象 claim の End が未着のまま、元 Ticket に結び付く Trace と Readout の矛盾を検出した（終了値 2）。矛盾が成立せず資料が不足する場合は未着ファイルを列挙する（終了値 3）。360M の正常例では、タイルと行開示の到着後は End だけが未着となり、End の到着後に同じ claim の検査が終了値 0 で完了した。新 profile の選出外検証者もこのローカル検査器を利用できる。期限内のチェーン受付、責任の認定、実回収は別途結合試験で確認する。[公開 Court の受入条件](../../../rfc/0011-gate-c-and-consensus-credit.md)

候補試験に `--court-directory openings` を付けると、全 claim の End 開示と、指定した Readout の Trace タイル・行開示を、検査が成功した後でまとめて保存する。審査側では同じ trial JSON と固定 suite を用い、モデルを取得せずに次のコマンドで再検査できる。各ファイルのサイズと SHA-256 を照合し、外部の Court 検査器に decoder・attempt・Ticket と座標を渡して評価する。結果には実際に使った検査器の SHA-256、End の件数、Readout の検査対象を記録する。

```sh
python3 -B "$tools/decoder_review_material.py" "$suite" "$model_id" trial.json \
  --jobs "$jobs" --fixed-target "$target" \
  --court-directory openings --court-checker target/debug/palw-check-ticket-tile
```

SmolLM2-360M の固定 target 試行を CPU 生成・独立 Metal Panel で再実行し、先行試験と同じ 8 出力・EOS・Ticket を確認した。保存した End 1,520 B、Trace タイル 1,807 B、Readout 行開示 1,210 B を上記の審査コマンドに渡し、モデルなしで位置 101・先頭 lane 0 と End を再検査した。[試行](../../../evidence/palw/pgm1-common-runtime/court-review-360m/trial.json)・[開示ファイル](../../../evidence/palw/pgm1-common-runtime/court-review-360m/openings)・[再検査結果](../../../evidence/palw/pgm1-common-runtime/court-review-360m/result.json)

候補試験の `--readout-sample RECORD,DECISION,FIRST_LANE` で採取するジョブ、判断、64 成分単位の先頭 lane を指定できる。各添字は 0 始まり。2 件の実モデルバッチで 2 件目の第 8 判断を開示した。SmolLM2-135M は lane 512、日本語 tiny Mixtral は lane 576 で、どちらも最終タイルに当たる。元の attempt と Ticket では各開示が一致し、同じバッチの先頭ジョブの実在する attempt と Ticket を渡すと拒否された。保存資料はモデルの重みを使わずに検査できる。ZIP の `samples.json` に `palw-check-ticket-tile` の引数と期待する終了値を収録した。[両モデルの Trace・Readout 開示と再検査用引数](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-common-runtime/batch-readout-samples.zip)

```sh
python3 -B misaka/palw/tir/lower/tools/check_decoder_candidate.py \
  target/debug/palw-tir-generate "$artifact" "$tokenizer" "$frame" "$jobs" "$digest" \
  --court-checker target/debug/palw-check-ticket-tile --limit 8 --eos 2 \
  --producer-weight-bytes 104857600 --panel-weight-bytes 104857600 --metal-buffer-bytes 8388608 \
  --kv-host-bytes 16777216 --kv-disk-bytes 67108864
```

SmolLM2-135M の異なる採掘入力 2 件で、レコード開始から最初の生成トークンまでの時間を測った。開発ビルドで CPU 生成側が 432.9 秒・425.1 秒、独立 Metal Panel が 179.5 秒・175.9 秒。他のジョブが同時に動く環境で各役割の重み予算は 100 MiB。両件とも保存済みの生成列・四 Root・Ticket と一致した。役割と backend を同時に変えたため、この 2 組の値から同一役割の高速化率は算出しない。[入力・worker の識別子と各時計](../../../evidence/palw/pgm1-common-runtime/first-token-dense.json)

日本語 Mixtral の固定採掘入力 2 件でも、開発ビルドの初回生成トークンまでの時間を測った。CPU 生成側は 144.1 秒・143.4 秒、独立 Metal Panel は 50.3 秒・49.2 秒。両件で元の CPU の生成列・Ticket と一致した。[各時計・入力・worker の識別子](../../../evidence/palw/pgm1-common-runtime/first-token-moe.json)

同じ採掘入力で CPU・Metal を役割別に比較するには、最適化した worker と同じ model・jobs・decoder digest を固定し、上記コマンドを 2 回実行する。1 回目は `--metal-buffer-bytes` で Panel を Metal にし、2 回目はそのフラグを `--producer-metal-buffer-bytes` に替えて生成側を Metal にする。共有投影ページは Metal 側に応じて `--metal-shared-weights` または `--producer-metal-shared-weights` を指定する。両回で重み・KV・投影キャッシュの予算と開示座標を揃える。出力の `positions_per_second` は役割ごとの prefill と decode、`producer_seconds` と `panel_seconds` はそれぞれの worker 起動から公開・終了までの実時間である。

Dense・MoE の `metal` 欄は GPU タイムスタンプが得られたコマンド数と合計時間に加え、平均、95 パーセンタイルを含むヒストグラム区間の上端、最大時間をナノ秒で返す。標本がない場合、この三つの時間は `null` になる。`max_command_readback_bytes` は単一コマンドで CPU に読み戻した最大バイト数を示す。

両方の JSON が揃ったら、同じ tools ディレクトリの `python3 compare_decoder_backends.py cpu-producer.json metal-producer.json` で比較する。入力・全 attempt・各位置を含む全 record のダイジェスト、End と Readout の開示資料のダイジェスト、worker 予算を照合してから、同じ役割における CPU 所要秒数 ÷ Metal 所要秒数、および prefill・decode の速度比を出力する。decode の観測値がゼロなら速度比は未測定になる。

wgpu で役割を入れ替えて同じ試行を測る場合は、`python3 compare_decoder_backends.py --backend wgpu cpu-producer.json wgpu-producer.json` を使う。GPU 側の実 dispatch の応答を確認し、helper の SHA-256、adapter、tile 上限、共有プール容量、ホスト作業領域が両試行で一致した場合に、生成側と Panel の速度比を個別に出力する。

最適化ビルドの SmolLM2-135M では、M1 Max で 2 件の同一採掘入力を使って役割を交換し、全記録・Readout・Court 資料が一致した。同時負荷下で 2 件の生成完了まで CPU 243.564 秒・native Metal 153.885 秒（1.58 倍）、独立 Panel の完了まで CPU 123.018 秒・native Metal 150.652 秒（0.82 倍）。各 worker の重み枠 128 MiB、投影キャッシュ 16 MiB、Metal heap 8 MiB。単一の配置で役割によって所要時間の傾向が異なる。[実行ごとの資源・時間と同役割比較](../../../evidence/palw/pgm1-common-runtime/release-dense.json)

同じ最適化ビルドの日本語 Mixtral でも 2 件の採掘入力で全記録・Readout・Court 資料が一致した。生成は CPU 22.135 秒・native Metal 63.889 秒、Panel は CPU 89.638 秒・native Metal 62.616 秒だった。重み枠は 256 MiB。並行負荷を固定していないため、自動選択の基準に用いる単独実測は引き続き必要。[Mixtral の実行記録](../../../evidence/palw/pgm1-common-runtime/release-moe.json)

候補試験でも他ジョブと RAM・一時ディスクを共有する場合は、既存の台帳ディレクトリと容量を `--host-pool-directory`・`--host-pool-bytes`、`--scratch-pool-directory`・`--scratch-pool-bytes` で渡す。生成と Panel の両プロセスで同じ設定を使い、各プロセスのホスト予約ピークと解放後の残量を試験結果の `host_placement` に記録する。

このコマンドの `--producer-weight-bytes` は CPU の descriptor 取得と採掘の両方に適用する。省略時は従来の重み配置を使う。予算は重み配置分であり、プロセス全体の RSS は別に記録する。審査ツールは tokenizer を分割してハッシュ化し、worker の公開 JSON をレコード順に読み、独立 codec で四 Root と Ticket を検査する。Panel の全レコードについて生成側との一致と Court の End 検査を要求する。先頭の Readout 開示用 Trace、ジョブごとの出力要約、公開 JSON の末尾メタデータは保持する。旧配置の JSON は一括読み込みに対応する。独立検証用の `check_decoder_work.py` も、固定済み digest とともに `--descriptor <describe-decoder の JSON>` を指定すると、同じ経路で検査し、末尾の descriptor まで照合する。

SmolLM2-135M と日本語 Mixtral で CPU と Metal Panel の重み予算を各 100 MiB に設定し、従来の候補試験と同じ回答・四 Root・Ticket・Readout を取得した。96 試行・6,528 位置の fixture では全 96 件の End を局所検査した。同じレポートを読み全レコードをハッシュする単独の Python プロセスの最大 RSS は、一括読み込みで 29.0 MiB、逐次読み込みで 24.8 MiB だった。[試験入力と照合結果](../../../evidence/palw/pgm1-common-runtime/candidate-streamed-weights.json)

共通 worker は実行前に全件の attempt・固定入力・指定 target を照合し、検証するレコードだけ Trace を展開する。`--publish-job` では検査済みの出力レコードを非公開の作業ディレクトリへ順に書き出し、Readout と JSON で同じ残りバイト数を使う。最後のレコードや封印時に不一致・容量不足があれば途中のレポートは公開しない。公開 JSON の `records` は先頭にコンパクト形式で格納する。通常の `--out` は従来の整形形式を保持する。

入力をレコード単位の JSON としてメモリ保持した最初の版では、Llama fixture の異なる 96 試行・6,528 位置で、変更前の生成レポートと Panel の完了レコードを読み、全件を照合して公開した。M1 Max の debug ビルドで Panel の最大 RSS は 32.7 MiB から 16.5 MiB、所要時間は 0.257 秒から 0.310 秒だった。別の 2,048 件の模擬入力では最後の固定ジョブ違反を推論前に拒否し、最大 RSS は 433.2 MiB から 258.0 MiB だった。SmolLM2 と日本語 Mixtral の実モデル記録も、各 2 件を復元して全レコードを照合した。さらに各モデルでキャッシュを使わず Miner と Panel を別プロセスで実行し、全位置 Trace・四 Root・Ticket と、生成側 Readout の全バイトが既存の参照記録に一致した。[実入力・模擬入力の範囲と計測値](../../../evidence/palw/pgm1-common-runtime/panel-input-memory.json)

現在の worker は通常ファイルの JSON を先頭から読み、各レコードのオフセット・長さ・BLAKE2b-256 を記録する。提出レポートと独立した固定入力の両方に適用する。事前照合と実行は同じファイル記述子から必要なレコードを読み、最初に記録したハッシュに一致することを検査する。未処理レコードの上書きは該当位置で拒否し、パスを別ファイルに差し替えた場合は元のファイルで継続する。通常ファイルは元の記述子を直接使う。パイプから受け取った提出レポートと固定入力は匿名の一時ファイルに書きながら索引を作り、同じ方式でレコードごとに照合する。両入力の合計には `--input-spool-bytes` で上限を指定できる。超過した場合は推論開始前に拒否する。使用した論理バイト数は `input_spooled_bytes` に記録し、プロセス終了時にファイルを解放する。

共有 scratch 台帳を指定した場合、パイプから受け取る提出レポートと固定入力の保存分も、KV と同じ台帳に実際の長さで予約する。匿名ファイルへの書き込み前に予約を増やし、対応する記述子を閉じると返却する。各 2 件の実モデル Panel では、入力と最大 KV の合計が SmolLM2 で 2,568,552 B、日本語 Mixtral で 948,118 B となった。この容量では元の全レコードが再現し、1 B 少ない容量では KV の予約時に拒否され、提出結果は公開されなかった。別プロセスとの競合試験ではパイプ入力の保持中に他 worker の KV 要求が拒否され、保持側を SIGKILL した後に同じ容量で再実行できた。[容量・拒否理由・両モデルの Ticket](../../../evidence/palw/pgm1-common-runtime/shared-input-scratch.json)

パイプ経由の 40,219,065 B・2,048 件の模擬提出で、最後の固定入力に不一致を入れた。旧版・索引版とも推論前の同じ位置で拒否した。M1 Max の debug ビルドで最大 RSS は 257.6 MiB から 193.6 MiB、所要時間は 3.498 秒から 6.596 秒になった。別の実モデル試験では、Metal Panel が SmolLM2 と日本語 Mixtral を各 2 件、完成済みチェックポイントを使わずに再実行し、元の全レコードに一致した。パイプの保存量はそれぞれ 57,192 B、46,998 B。提出と固定入力の両方をパイプにした fixture 試験でも、合計サイズと等しい上限で成功し、1 B 小さい上限では公開前に拒否した。[比較条件・実モデルの Ticket と測定値](../../../evidence/palw/pgm1-common-runtime/panel-pipe-spool.json)

直前のメモリ保持版と同じ 40,219,065 B・2,048 件の模擬レポートで、最後のジョブの不一致を公開前に検出した。M1 Max の debug ビルドで最大 RSS は 258.5 MiB から 193.3 MiB、事前照合を含む所要時間は 2.869 秒から 4.015 秒。正常な 96 件のキャッシュ復元・照合・公開では最大 RSS が 15.0 MiB から 13.3 MiB、所要時間は 0.286 秒から 0.342 秒だった。[ファイル索引の測定条件・実モデルの照合結果](../../../evidence/palw/pgm1-common-runtime/panel-input-index.json)

出力予算が指定されたジョブでは、推論前に必須の位置 Root 文字列と最短回答の Readout が収まるかを検査する。EOS がない場合は指定した全判断数、EOS がある場合は最初の判断で停止し得る長さを使う。Panel の保存先には Readout を再複製しない。実モデルの 2 件バッチで Dense の下限は生成側 30,720 B・Panel 26,112 B、MoE は 25,856 B・20,736 B。各下限より 1 B 少ない割当では推論位置 0 の実行前に拒否し、公開先は生成されなかった。封印時には JSON と生成 Readout の実バイト数にも予算を適用する。[入力長・割当・結果](../../../evidence/palw/pgm1-common-runtime/output-budget-floor.json)

各 worker の保存予算は候補試験の `--producer-output-bytes` と `--panel-output-bytes` で指定できる。`--record-resources` は各ジョブの境界で、レポートと Readout の論理バイト数、未フラッシュのバイト数、OS がファイルに割り当てたバイト数を記録する。M1 Max で保存予算を各 2 MiB にした HEX64 の固定ジョブ 1 件では、SmolLM2-135M の保存量は生成側 40,644 B・Panel 24,981 B、日本語 tiny Mixtral は 38,896 B・21,207 B だった。割当量は順に 45,056 B・28,672 B、40,960 B・24,576 B。Panel は元の Readout を参照し、保存するのはレポート 1 個。両モデルで過去の固定ジョブの全出力 token と Ticket、Readout digest に一致した。この集計は確定したファイルを対象とし、KV とチェックポイントは別に計上する。[ファイル別の保存量・ジョブ境界の観測値](../../../evidence/palw/pgm1-common-runtime/published-output-storage.json)

保存済みの世代を複数 worker で共有容量に収めるには、同一ファイルシステム上の `--retained-pool-directory` と総量 `--retained-pool-bytes` を指定する。公開の直前にレポートと Readout の確定済み論理サイズを QF1 と共通の保存台帳へ予約し、世代の隠しファイル `.palw-retained-quota-v1` に予約を結び付ける。worker 終了後も世代のディレクトリごと保持し、世代を削除すると後続の予約で容量を再利用できる。コピー先は元世代と別の保存先であり、台帳のリンクを含めた同一ディレクトリの移動と区別する。作成途中の使用量にはジョブ別の `--output-budget-bytes`、一時入力と KV には scratch 台帳が適用される。

検証済みチェックポイント各 2 件から生成・再検証の結果を再公開した。SmolLM2 の生成側は 78,699 B、日本語 tiny Mixtral は 75,441 B を終了後も保持した。その状態で同じ台帳を使う Panel は容量不足で公開前に停止し、試験用の生成世代を削除して再試行すると、それぞれ 41,835 B・34,481 B を保存して元の全レコードを再現した。公開直前の取り消し後に同じ容量と宛先で再試行する試験も実施した。[台帳容量・ファイル内訳・拒否理由・Ticket](../../../evidence/palw/pgm1-common-runtime/shared-retained-output.json)

技術試験は Linux・macOS 上で worker ごとの実時間と OS が観測した最大 RSS を記録する。CPU 生成・Metal Panel の最大 RSS は SmolLM2-135M で 228,098,048 B・134,119,424 B、日本語 Mixtral で 376,995,840 B・226,574,336 B。Panel 内の重み予算と GPU バッファの予約量はそれぞれ別項目に収録する。統合メモリ上の RSS と GPU 予約を単純に足した値を物理使用量として扱わない。

候補試験は、バッチの各回答について、最終 token と停止の開示を Panel の出力から生成し、モデル非保有の検査器で Ticket・停止理由・実長・最終 token を照合する。再起動試験の実記録 4 件では Dense の EOS・LIMIT は各 1,520 B、日本語 Mixtral の LIMIT は各 1,308 B の資料で検査できた。[各回答の開示サイズと検査時間](../../../evidence/palw/pgm1-common-runtime/batch-terminal-court.json)

SmolLM2 と日本語 Mixtral の実重みで試験を行い、従来の参照記録と四 Root・Ticket・Readout が一致した。モデル非保有の検査器は両方で正しい開示を受理し、1 ビット違う Ticket を拒否した。tokenizer を差し替えると推論前に、worker の期限を 0 にすると結果の公開前に停止した。試験の対象は固定入力での技術動作であり、BFT の採用判断と公開発効は引き続きチェーン側で扱う。[各モデルの identity・費用・検査結果](../../../evidence/palw/pgm1-common-runtime/candidate-technical-trials.json)

Llama 系 Dense と Mixtral 系 MoE の対象重み・tokenizer・変換 artifact の SHA-256 と decoder spec は [固定したモデル一式](../../../evidence/palw/pgm1-common-runtime/quality-suite.json) に収録した。次の数値はその重みの測定値で、同系列の別サイズへの外挿はしない。採否・発効・当該 spec に対する native EXEC 受理と受賞は、いずれもこの測定の対象外である。

| 固定した候補 | 入力／生成 token | CPU の四 Root・Ticket 生成 | Metal での独立再実行 | 生成／再実行の最大 RSS | 再実行時の Metal 明示バッファの予約ピーク |
| --- | ---: | ---: | ---: | ---: | ---: |
| SmolLM2-135M-Instruct | 102／8 | 62.571 秒 | 38.914 秒 | 232,505,344／139,591,680 B | 901,120 B |
| tiny_mixtral_ja_instruction | 81／8 | 33.310 秒 | 36.652 秒 | 376,553,472／235,667,456 B | 4,194,304 B |

入力は各モデルの HEX64 ジョブ 1 件。表の時間はプロセス起動からローカル形式 `hex64-work-v1` の生成または照合を終えるまで。GPU は M1 Max の統合メモリを使い、表の Metal バッファは RSS に加算しない。別の QF1 ジョブも同時に動作していた。[各試行の固定入力・Ticket・資源記録](../../../evidence/palw/pgm1-common-runtime/hex64-work.json)

- 局所検査の例として、Attention の履歴を 1 座標調べるパラメータ資料の作成は Dense 1.407 秒／24,360 B、MoE 0.958 秒／25,759 B。対応するタイルの再実行はそれぞれ 33.589 秒、10.728 秒。検査内容ごとに測定し、全種類の Court 資料作成時間の上界は UNKNOWN とする。[履歴の局所再計算](../../../evidence/palw/pgm1-common-runtime/attention-history-court.json)・[出力投影の別測定](../../../evidence/palw/pgm1-common-runtime/output-projection-court.json)
- HEX64 の短答 6 件では、Dense は内容上 6 件正答・事前の受理表現に 4 件一致。MoE は 0 件正答で、元重みの FP32 でも一致 0 件だった。品質評価の対象はこの言語・質問・生成上限に限る。MoE が challenge の先頭を反復した応答も記録した。[Dense の全回答](../../../evidence/palw/pgm1-common-runtime/quality-dense.json)・[MoE の全回答](../../../evidence/palw/pgm1-common-runtime/quality-moe.json)
- 対象 spec での計算省略による利益、衝突の探索費用、別 GPU での期限内の再実行能力は UNKNOWN。採用判断と claim の検証はそれぞれ [RFC-0007](../../../rfc/0007-bft-model-admission.md)・[RFC-0004](../../../rfc/0004-fow1-execution-and-ticket.md) に従う。

### チェーン担当への接続条件

この基準版の署名済み EXEC 入力には `TirByte3` と `Qf1Local` がある。Dense・MoE の共通 FOW1 経路には、チェーン担当から、対象の不変 descriptor、BFT の採用世代と発効・停止状態、固定済み EXEC 入力・target・期限、PANEL の参照、および対応する局所検査規則を受け取る必要がある。ランタイムからは再現可能なモデル一式、claim の四 Root と Ticket、再実行結果、不一致の資料を返す。各系列の統合試験では実際に受理された claim、消費された当選権利、受賞ブロックと決済の識別子を記録する。[現行の EXEC reader](../../../../consensus/core/src/palw_tb1/exec_registration.rs)・[FOW1 の実行契約](../../../rfc/0004-fow1-execution-and-ticket.md)

チェーン担当の隔離有償 QF1 試験では、`PrivatePaidQf1` の実 EXEC close が DAA 32 で保存されている。保存ブロックから `TB1EXC01` を取得し、担当側の reader で carrier の形式・owner 署名を検査した。署名の 1 ビット変更は拒否された。署名済みの artifact root・class・tokenizer・descriptor は、こちらのランタイムが認証した QF1 8B の全 inventory と一致した。元の依頼文を登録 tokenizer で通常 token に変換し直し、6 token の commitment と元テキストの digest も一致した。ここで照合した範囲は EXEC close まで。抽選後の attempt、Original、受賞・決済の検証には、その close からの後続資料が必要になる。[ブロック・登録識別子と照合結果](../../../evidence/palw/pgm1-qf1-runtime/private-paid-exec-binding.json)

同じ有償 close の登録キー・署名済み quote・slot・close hash・DAA から再構成した予約キーは、7 個の異なる tip で保存された計 8 件の Original 前 receipt と一致した。容量停止からの再開後にも 2 件の予約を照合した。計 10 件・8 tip で同じ登録と予約が保持され、再開時の close ブロックの全バイトと owner 署名も照合できた。確認時点の再開記録では署名済み Original は未生成である。元の依頼は 6 token、固定フレームと 64 桁の challenge を含む入力は 112 token。抽選前に `palw-qf1-runtime plan "$model" 112 1 --runtime-config "$config" --max-leaves 67108864 --verify-answer-length 1` を実行し、署名済み上限に TIR 2,009,479 葉と TRACE 1,945,046 葉が収まることを確認した。`--max-leaves` は両方の最大件数を生成上限で検査し、どちらかが超過すると推論前に必要件数を返す。上限ちょうどで成功し、1 葉少ない値で拒否した。回答長が 1 と判明していても元の生成上限を 8 にした対照試験では、同じ上限を拒否した。



Dense・MoE の技術試験で使った `hex64-work-v1` の接続用ベクトルは、固定 decoder digest（64 B）、attempt（32 B）、Input・Answer・Readout・Trace の順に並べた 4 組の「件数（u64 little-endian）と Root（64 B）」を含む。この 384 B を key が ASCII の `MISAKA/PALW/TIR/hex64-work/ticket/v1` の BLAKE2b-256 へ渡す。各モデルの先頭 claim に対して完全な入力バイト列、期待 Ticket、等値で落選・1 大きい閾値で当選となる 33 B big-endian target を収録した。各系列 32 件の生成・Panel 記録で同じ符号化を照合した。結合試験では登録で指定された codec と descriptor を照合し、署名済み登録から導いた attempt と target を使用する。[バイト単位の接続用ベクトル](../../../evidence/palw/pgm1-common-runtime/hex64-ticket-vectors.json)

Rust のランタイム呼び出し元は `misaka_palw_tir_exec::node::decoder_work::hex64_work_ticket`（`node` feature）に descriptor digest、attempt、4 件数、4 Root を渡して Ticket を再計算できる。生成と Court の開示ヘッダー検査もこの入口を使う。件数 0、Input 件数と Answer 件数の加算オーバーフロー、両者の和と異なる Trace 件数はエラーになる。チェーン側の適合試験には上記のベクトルを使える。

## QF1 の実装・検証工程

2026-11-27 時点の見積もりは今回を含む 5 セッション分。各段階の合格条件を満たした時点で次へ進む。上限試験とその独立再実行は早く開始し、実装と並行する。実機容量、独立検証での不一致、別セッションから受け取る native 接続仕様により所要時間を更新する。

| 段階 | 実装・検証範囲 | 合格条件 |
| --- | --- | --- |
| 1. 重み配置と転送 | authenticated artifact を使い、Metal の作業タイルと層キャッシュの読み出しを接続。キャッシュ更新、中断、端数ページ、デバイス上限を検査する。 | 実 QF1 8B の同一入力で転送量を変更前後で照合する。出力、Stop、Readout、四 Root、Ticket が一致し、予算超過がない。 |
| 2. GPU 実行と資源計画 | GPU 常駐、GPU とホストの併用、SSD ストリームの各経路を確認する。重み、packed KV、観測値の読み戻し、tensor の生存期間、fence、host/device の予約を結ぶ。未実装の通常経路を補う。 | 各配置で同じ実 artifact を動かす。常駐対象が複数ステップで実際に device に残ること、離散・統合メモリの会計、上限時の拒否、キャンセル・GPU 喪失時の rollback と意味論エラー順を検証する。 |
| 3. 実行契約と通常経路 | FOW1 descriptor、TB1 EXEC、固定 target、attempt、要求目的を受け取る runtime 入口から、worker の実行・結果封印、別プロセスの Panel 再実行、Court 開示までを接続する。チェーン側の受け渡し条件を別担当と共有できる形にする。 | 元の契約と Original に対し再計算と開示を行い、異なる契約・入力・期限・Ticket の拒否を確認する。失敗・再起動でも未確定結果の公開や二重確定がない。 |
| 4. 上限実走と性能 | 最大生成、最大入力、合計位置上限の実走を独立再実行と照合する。固定 workload で cold/warm、prefill/decode、転送、KV、封印、実ディスク、host/device peak と期限を記録する。 | 実際の EOS/LIMIT と出力長から導いた TRACE 件数、四 Root、Ticket、KV と資料の容量を確認する。実行可能性と測定した速度を別々に記録する。 |
| 5. 総合回帰と引き渡し | 添付 2 文書の個別要件を実装・試験・証跡へ対応付け、既存互換、部分失敗、復元、短時間の統合試験を最終版で検証する。 | ランタイム担当の全要件に直接の証拠があり、重大な未検証経路が残っていない。チェーン側には必要な入出力と検証結果を渡す。隔離 devnet の受賞・決済と公開有効化は別担当・別承認に従う。 |

上限試験の最初の実行は固定したビルドを使う。後から変更した経路については変更後のビルド、構成、検証範囲を明記する。先行ビルドの結果だけで変更後の経路に合格を付けない。

**第 1 段階の結果**　M1 Max の QF1 8B で、1 MiB と 8 MiB のデバイス予算の両方でキャッシュ経由の共有、正規の値、予算を確認した。中断時の CPU 再実行も合格。GPU 常駐配置は第 2 段階で別途検証する。[転送量と出力の比較](../../../evidence/palw/pgm1-qf1-runtime/projection-io-plan.json)

**第 2 段階の進捗**　M1 Max で QF1 8B の全投影重み 7,568,097,280 バイトを登録し、連続した 2 回の生成判断で保持を確認した。投影重みの実行中ファイル読込はゼロ。この試験の KV はファイル配置。[全投影重みの実測](../../../evidence/palw/pgm1-qf1-runtime/resident-projection-weights.json)

33 トークン入力と 2 回の生成判断で、全投影重みと packed i16 KV を Metal に保持する経路を検証した。各判断で KV の予約は 5,898,240 バイト、明示的な結果読み戻しの最大は 1 コマンド 32 KiB。8 MiB のデバイス予算と KV スピルでも同じ四 Root と Ticket を確認した。[KV 常駐・スピルの比較](../../../evidence/palw/pgm1-qf1-runtime/resident-metal-kv.json)

共有ディスク割当の試験では、実 QF1 8B の 2 入力・3 生成で KV に 589,824 バイト、Original に 22,974,040 バイトを予約した。生成プロセス終了後も 32 MiB の保存枠に Original が残り、次のプロセスは容量不足で拒否された。Stop・End 資料を読み、試験用世代を削除した後の再生成では四 Root と Ticket が再度参照値に一致した。異常終了した未封印世代は復旧で解放できることも fixture で確認した。[共有保存枠と用途別の不足量](../../../evidence/palw/pgm1-qf1-runtime/volume-admission.json)

**第 3 段階の進捗**　SDK の実行ファイル `palw-qf1-runtime` は、実行者が保存した Original から入力を読み、外部から渡された claim と照合して再実行できる。従来の Cargo example も同じ実装を呼ぶ。ビルドは `cargo build --locked -p misaka-palw-sdk --bin palw-qf1-runtime --features metal`。CPU のみの場合は Metal feature を省略できる。

Panel 側では受領した job、attempt、context digest、生成上限、回答件数、TRACE 件数・Root、Ticket を指定する。入力ファイルを別途生成する必要はない。次の例では、保存世代の四 Root が外部 Ticket に結び付くことを確認し、Input 全件を認証してから推論を再実行する。`--job-timeout-ms` の期限には保存世代の読み取りも含まれる。

```sh
target/debug/palw-qf1-runtime trace "$model" "$generation" "$limit" "$leaf_budget" \
  --runtime-config "$panel_config" --job-timeout-ms "$job_timeout_ms" \
  --trace-context "$job" "$attempt" "$context_digest" \
  --verify-original "$answer_count" "$ticket" --verify-trace-count "$trace_count" \
  --retained-input-root "$trace_root"
```

Court の Stop と End の資料は同じ世代と claim から個別に取り出せる。`export-terminal` の標準出力はバイナリで、`check-terminal` はローカル裁定結果を JSON で返す。チェーン側が担う検証者の選定・承認、裁定結果の受理、報酬決済は別工程になる。

保存済み Original の Readout 圧縮を一箇所調べるには、次のコマンドを使う。チャンク番号は 0 始まり。登録済み QF1 の演算グラフから元タイルの TRACE 位置を導き、認証した値と直前のチェーン値から最大 4,096 バイトを再計算する。JSON の `compression_matches` はこの一回の圧縮の一致を表す。外部 context、Root、Ticket、タイルの座標などが違う場合はエラー終了する。実 QF1 の 3 世代で計 21 箇所を検査し、異常系では変更した記録を別の有効な Root と Ticket に封印し直してから不一致を確認した。[局所検査の実測](../../../evidence/palw/pgm1-qf1-runtime/readout-chunk-check.json)

```sh
target/debug/palw-qf1-runtime check-readout-chunk "$generation" "$attempt" "$trace_count" \
  "$trace_root" "$ticket" "$context_digest" "$limit" "$chunk_index" --runtime-config "$court_config"
```

KV の照合には `check-kv-tile` を使う。位置は入力先頭を 0 とし、層は 0〜35、タイルは 0〜15 を指定する。候補ファイルは連続した 64 個の little-endian i16（128 バイト）。登録グラフの該当層で `key` または `value` に書き込む HistAppend の入力を特定し、その TRACE タイルを認証する。`tile_matches` は候補値が Original に記録された履歴の書き込み元と一致したことを示す。元の算術も調べる場合は独立再実行の値を候補に使う。

```sh
target/debug/palw-qf1-runtime check-kv-tile "$generation" "$attempt" "$trace_count" \
  "$trace_root" "$ticket" "$context_digest" "$limit" "$position" "$layer" key "$tile_index" "$candidate"
```

上記のコマンドに `--fixed-target "$target_be"` を渡すと、封印された Ticket が指定した閾値を厳密に下回るかを `trace.ticket_meets_target` に返す。入力は登録時に固定した 33 バイトの big-endian 値を表す 66 桁の hex。ローカル CLI での比較結果は実行者が指定した値に対するもの。native 側では owner の署名済み EXEC 登録から target を取得し、同じ比較関数を使う。

通常の private Panel 再実行では、公開済み Original の署名と receipt を照合してから、回答長・TRACE 件数・Ticket を数値ランタイムへ渡す。件数は preflight、Ticket は封印直後に照合する。その後で全件数・四 Root・Ticket と owner 署名を照合し、native の受付期限と選択中の履歴を再確認して承認署名用のメッセージを返す。

別プロセスを使う場合の Panel 入口は `LocalReplayDraw::replay_published_worker_message`。呼び出し元は native view、導出済み EXEC、選出検証者の公開鍵、`Qf1WorkerPaths`（自分が管理する実行ファイル・モデル・設定）、単調時計の期限を渡す。親が EXEC からフレーム済みトークン・Input Root・登録 identity・固定 target を取得し、選出された Original の回答長・TRACE 件数・Ticket を付けて子を起動する。子は入力をモデル読込前に、descriptor・inventory・class・tokenizer を推論開始前に照合する。正常完了した子からは四件数・四 Root・Ticket だけを受け取る。親は公開済み Original とその署名、選択中の履歴、期限を再確認する。時間超過・異常終了・応答サイズ超過・不一致は署名用メッセージを生成する前にエラーとなる。子が正しく再実行することは、検証者が自ら選んだ実行ファイルへの信頼を前提とする。

選出と署名を含む照合には、既存の三ピア隔離試験 `private_tb1_stable_panel` を使う。`MISAKA_PRIVATE_QF1_FULL` に fixed-scale QF1 8B、`MISAKA_PRIVATE_QF1_TOKENIZER` に登録 tokenizer、`MISAKA_PRIVATE_QF1_PANEL_WORKER` にビルド済みの worker、`MISAKA_PRIVATE_QF1_WORKER_CONFIG` にその TOML の絶対パスを渡す。`MISAKA_PRIVATE_QF1_NO_DISPUTE=1` で、同じ抽選・同じ Original に対する親プロセスの再実行と別プロセスの再実行の署名対象を比較する。既存 fixture を含むビルドには `--features evm` が必要。

```sh
RUST_MIN_STACK=67108864 RAYON_NUM_THREADS=3 cargo test --offline --locked -p kaspa-consensus --lib --features evm \
  private_tb1_stable_panel -- --ignored --nocapture --test-threads=1
```

生成側の入口は `DerivedExecInput::produce_retained_worker_original`。親は署名済み EXEC から導出した入力を渡し、worker は `--worker-retained-original` で封印後の保存世代名と Original を返す。親はその世代を開き直し、四 Root、Init の context・descriptor・生成上限、入力トークン全件、Readout の先頭 opening、Stop と End を検査する。署名済み target に対する判定と native の受付期限を確認した後で、呼び出し元が署名に使える Original と資料の保存先を返す。

QF1 8B の三ピア試験を別の EXEC と PANEL 抽選で再走した。111 入力・3 判断、1,967,418 件の TRACE について、外部 Miner の保存世代と三ピアの Stop・End 開示を受付前に照合した。選出された 2 ピアそれぞれの外部 worker と CPU が同じ署名対象を返し、両応答を DAA 27 に受理した（抽選の公開は DAA 26、期限は DAA 60）。私設・無報酬・異議なしの試験で、全体の実行時間は 5,017.09 秒。再検査は圧縮ログを展開し、`check_real_lifecycle.py LOG class-check.json --undisputed --unverified-expiry --external-workers producer-and-panel` を使用する。検査器は各 worker のピア・actor・Original をそのピアが受け持った duty と対応付ける。[照合結果](../../../evidence/palw/pgm1-qf1-runtime/native-worker-repeat.json)・[元ログ](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-qf1-runtime/native-worker-repeat.txt.zst)

短い実モデル試験 `supervised_worker_replays_reference_original` では QF1 8B を生成用と再実行用の二つのプロセスで動かし、双方の Original が参照値と一致した。保存した Init に異なる context、descriptor、生成上限を渡した場合はいずれも拒否された。三ピア試験では `MISAKA_PRIVATE_QF1_PRODUCER_RETAIN_BYTES` に保存世代のバイト予算を指定し、実 QF1 8B の生成側と選出 Panel 二席の双方を外部 worker で実走した。生成側が保存した Stop 1,494 バイト・End 3,069 バイトを三ピアで元 Original の受付前に確認し、DAA 27 で承認応答が受理された。原期限は DAA 60。期限後の履歴再構成も三ピアで一致した。[照合記録](../../../evidence/palw/pgm1-qf1-runtime/native-worker-producer.json)・[隔離試験ログ](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-qf1-runtime/native-worker-producer.txt.zst)

**第 4 段階の性能試験**　`compare_first_and_warm_qf1_jobs` は、起動後に実 QF1 8B を一度開き、同じ入力・生成上限・target で二つのジョブを順番に実行する。2 回目は認証済みの重みを再利用し、KV と TRACE は新しいジョブとして計算する。各回で参照 fixture の全出力、Stop、Readout、四 Root、件数、Ticket を照合してから時間を出力する。OS のページキャッシュは制御していない。

`MISAKA_PRIVATE_QF1_FULL` に実モデルのパス、`PGM1_BENCH_CONFIG` に比較する CPU または Metal の TOML、`PGM1_BENCH_DUTY` に `producer` または `panel` を指定して下記を実行する。producer は世代を永続化する。panel は外部 Original の回答長・TRACE 件数・Ticket を使う。4 通りを個別プロセスで計測し、`PGM1_BENCH` 行の `pass` が同じものを比較する。測定入力は既定の `PGM1_BENCH_WORKLOAD=three-decisions`（2 入力・3 判断）と `PGM1_BENCH_WORKLOAD=33-token-original`（33 入力・2 判断）から選ぶ。後者で KV をファイルに置く場合は少なくとも 5,013,504 バイトの KV ディスク予算を用意する。同じ workload の行を比較する。初回のモデル読込は `artifact_open_us`、ジョブ開始から封印または全面再実行の完了までは `execution_us` に記録する。

```sh
RAYON_NUM_THREADS=3 RUST_MIN_STACK=67108864 cargo test --locked -p misaka-palw-sdk \
  --bin palw-qf1-runtime --features metal compare_first_and_warm_qf1_jobs \
  -- --ignored --nocapture --test-threads=1
```

上限試験の出力は Python の QF1 参照実装でも照合する。実際の回答長を `--verify-answer-length` に渡した `plan` と、生成側の JSON を用意して下記を実行する。入力・回答・Readout の Root と Ticket を参照 codec で計算し、停止理由・実位置数・Readout chunk 数を検査する。TRACE 件数には対象 program の plan が返した body tile 数を用いる。`--replay` を渡すと、別の全面再実行で得た TRACE Root を含む四 Root と、モデル・tokenizer・出力も照合する。

```sh
python3 -B docs/design/palw/models/qf1/check_runtime_original.py \
  "$input_ids" "$producer_report" "$actual_length_plan" --replay "$verifier_report"
```

モデルまで照合する場合は、検証者が手元の固定 artifact に対して `plan --authenticate --verify-answer-length` を実行し、その計画を参照検査器へ `--require-authenticated-plan` とともに渡す。生成・全面再実行それぞれの artifact root、class、tokenizer、local descriptor、inventory の葉数を計画の値と比較する。現行の認証済み plan は演算グラフの Root とテンソル配置の digest も固定する。7,169 入力・1,024 判断の保存済み報告で両方が一致し、生成側と Panel 側の同じ欄を同時に改変した場合も拒否した。これらの欄を持たない旧 plan は `graph_and_layout_compared_to_plan: false` と表示する。従来のヘッダーだけの容量計画を使った検査は `authenticated_plan_compared: false` と表示する。

Panel は担当 claim の割当元から得た値を `--attempt HEX --ticket HEX` に指定できる。固定 target のある割当では `--fixed-target HEX` も渡す。参照実装は生成・再実行の両報告を割当値と照合し、33 バイト big-endian の閾値に対して `Ticket < target` を再計算する。実 QF1 8B の 1 入力・1 判断で四 Root と Ticket が一致し、Ticket と閾値が等しい場合は両者とも落選となった。提出者が閾値と勝敗を同時に変更した報告も拒否した。[割当値と全面再実行結果](../../../evidence/palw/pgm1-qf1-runtime/assigned-original-replay.json)

割当の EXEC context と登録 descriptor も確認する場合は、上記の参照検査コマンドへ `--attempt "$attempt" --ticket "$ticket" --init-opening init.json --context-digest "$context" --instance-descriptor "$descriptor"` を加える。開示元では `open-original "$generation" "$attempt" "$count" "$trace_root" "$ticket" trace 0` の出力を保存する。検査者が割当元から得た値、再構成した Input Root、入力長、生成上限から Init の正規バイトを作り、TRACE の先頭葉として Ticket に結び付くかをモデルなしで検査する。実 QF1 の 1 判断で全面再実行と同時に通過した。報告と期待値の context を同じ別値にした場合、異なる葉番号、兄弟ハッシュの変更、Init 本文の変更はそれぞれ拒否された。[実際の開示](../../../evidence/palw/pgm1-qf1-runtime/assigned-trace-init.json)・[元の割当と Ticket](../../../evidence/palw/pgm1-qf1-runtime/external-trace-context.json)

重みを予算付きで読み、KV をファイルに置く Metal 全面再実行では、同じ物理設定の plan と `--replay` に `--check-streamed-metal-replay` を加えると、四 Root・Ticket の照合に加え、ホスト・Metal・KV の予約量と上限、KV のページ・検査行・読み書きバイト数、投影重みの読込・キャッシュ供給量を照合できる。GPU を必須とし CPU 再試行のない測定を対象とする。投影タイルとキャッシュの配置を plan と比較し、重みの全体読込が 0 回であること、開始時と実行時の読込量が総量と一致すること、実行時の読込量が投影・gather・route の合計と一致することも検査する。Panel が生成側の一時領域や保存 Original を報告すると拒否する。QF1 8B の 1 入力・1,024 判断で認証済み plan と照合し、KV の論理読込 77,233,913,856 B、投影重みの論理読込 7,749,731,614,720 B が計画値と一致した。これらはストレージ装置で発生した物理 I/O の測定値とは区別する。[最大生成の独立再実行と資源計測](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)

QF1 の終了レポートには終了時の backend、重み配置、入力長に合わせた prefill バッチ幅を記録する。Panel が実モデルを開いてから試験用のモデルパスを 14 B の別ファイルへ置き換えたところ、元のモデルサイズ 8,833,559,232 B を報告し、2 入力・3 判断の四 Root と Ticket が既存参照値に一致した。要求バッチ幅 4 に対して実際の幅は 1 だった。レポートの backend を CPU、または実行幅を 4 へ変更すると、資源照合で拒否した。別の Panel 試験では入力 FIFO の書き込みを 2 秒遅らせ、開いた直後に試験用のモデルへのリンクを削除した。モデル読込 51.306 秒、実行 25.868 秒に対し、受付から照合終了までの `job_elapsed_ms` は 79.187 秒で入力待ちを含んだ。保持したファイルのデバイス番号と四 Root・Ticket も確認した。この時間にはチェーンへの送信・受付を含まない。[実行条件と照合結果](../../../evidence/palw/pgm1-qf1-runtime/held-model-replay.json)

生成側の同じ検査には `--check-streamed-metal-producer` を指定する。Root のみを返す Miner と Original を保存する Miner で、それぞれのホスト予約、TRACE 本文の一時領域、保存ファイルとの共有を照合する。7,169 入力・1,024 判断の Root 生成では本文 22,142,580,971 B を一時保存し、ホスト予約ピークは 3,535,878,231 B。1 入力・1,024 判断の Original 保存では本文 3,369,990,379 B を保存ファイルと共有した。両方で KV のページ数・論理 I/O、投影重みの読込・キャッシュ供給量が計画と一致した。[合計位置上限の生成記録](../../../evidence/palw/pgm1-qf1-runtime/max-combined-8192.json)・[保存付き最大生成の記録](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)

8,192 入力・生成上限 1 の実 QF1 8B は、M1 Max で 1 トークンを生成し LIMIT で停止した。実行時間は 7 時間 1 分 45 秒、うち Merkle 封印は 85.45 秒。実行時のホスト予約ピークは 3,523,695,396 バイトで、KV ファイルの実割当は 1,207,959,552 バイト。参照 codec で入力・回答・Readout の三つの Root と Ticket が一致し、TRACE 142,084,566 件は実長からの計画と一致した。独立 Metal Panel も全入力を処理し、出力 ID 88630、LIMIT、Readout、TRACE を含む四 Root と割当 Ticket が一致した。Panel の推論・検証は 9 時間 35 分 36 秒、GPU kernel は 14,708,418 回、CPU 再試行は 0 回。認証済み計画とモデル・グラフ・配置、重みと KV の読書量、ホストと GPU の予約も照合した。[8,192 入力の実測](../../../evidence/palw/pgm1-qf1-runtime/max-input-8192.json)

7,169 入力・生成上限 1,024 の実 QF1 8B は、8,192 位置を処理して 1,024 token を生成し、LIMIT で停止した。M1 Max で生成・封印に 9 時間 11 分 25 秒を要した。Python 参照実装で Input・Answer・Readout の三 Root と Ticket を再構成した。実長から求めた TRACE は 144,656,389 件で生成側と一致した。生成に使った版の plan には内訳がないため、同じ artifact・長さで後続版の plan を使い、両バイナリのハッシュを記録した。別の数値再実行プロセスでも 8,192 位置を完走し、モデル識別子・全 1,024 出力 ID・Readout 値・停止理由が生成側と一致した。Metal で 14,861,868 回の kernel を実行し、CPU 再試行は 0 回、実行時間は 10 時間 56 分 35 秒。独立 Panel の全面再実行も完走し、全 1,024 出力、Readout、144,656,389 件の TRACE Root を含む四 Root と Ticket が生成側に一致した。ホスト予約ピークは 3,535,811,968 B、Metal heap 予約ピークは 8 MiB。外部指定 Ticket と認証済み plan を使い、生成と再実行の KV・投影重みの論理 I/O も照合した。[入力・生成・再実行・plan の再検査用ファイル](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-qf1-runtime/max-combined-8192-replay.zip)[合計位置上限の計測値と照合結果](../../../evidence/palw/pgm1-qf1-runtime/max-combined-8192.json)

低 RAM 構成（host 2 GiB、重み 64 MiB、Metal heap 1 MiB）の旧ベンチマークでは、生成側・Panel、CPU・Metal、初回・再使用の全 8 実行が同じ参照値に一致した。この測定は要求バッチ幅 4 でレイヤー単位のキャッシュを選んだ。通常の CLI は 2 入力で実行幅を 1 に絞り、固定の投影キャッシュを選ぶ。現行ベンチマークは入力長から通常経路と同じ幅と配置を選択する。以下は旧配置での計測値である。2 入力・3 生成の短い測定で、生成側の初回は CPU 67.53 秒、Metal 18.61 秒、重み再使用時は CPU 57.75 秒、Metal 19.29 秒。Panel の重み再使用時は CPU 76.84 秒、Metal 17.21 秒。別試験が同じ実機で動作しており、GPU 自動選択を有効にするための単独性能試験は別扱いとする。[実行別の計測値](../../../evidence/palw/pgm1-qf1-runtime/first-warm-streamed.json)

通常 CLI と同じ投影キャッシュ配置で低 RAM 試験を再実行した。2 入力・3 生成、要求バッチ幅 4、実行幅 1、固定投影キャッシュ 32 MiB で 8 実行すべての四 Root・Ticket が一致した。初回のモデル読込と実行の合計は Miner が CPU 119.64 秒・Metal 66.61 秒、Panel が CPU 106.73 秒・Metal 67.13 秒。開いたモデルを再使用すると Miner は CPU 59.09 秒・Metal 17.42 秒、Panel は CPU 56.16 秒・Metal 17.41 秒だった。各 Miner は Original を保存し、各 Panel は元 Ticket と TRACE 件数を独立照合した。同時負荷を含むローカル計測である。[8 実行の時間・資源・条件](../../../evidence/palw/pgm1-qf1-runtime/first-warm-streamed-effective.json)

Python 3.11 以降では `python3 docs/design/palw/models/qf1/compare_runtime_timings.py <8実行のJSON> <参照OriginalのJSON>` で同じ条件の速度比を再計算できる。各役割の初回はモデルを開いてから生成結果の保存または Panel 照合まで、再使用時は開いたモデルへのジョブ割当からの時間を比較する。比較器は入力・生成・実行位置の件数、参照 Ticket、target、両バックエンドの重み・ホスト予算、各役割の保存条件を照合する。新しいベンチマークはモデルと descriptor、停止理由、生成 ID、投影重みのキャッシュ容量と各ジョブで実際に読み出した量も記録する。旧測定で記録のない実行幅や重み配置は null と表示する。

Original 生成側は、停止後にファイルから TRACE を読み戻す際、最大 64 KiB の読込単位でチェックサムを更新する。実 QF1 8B の 2 入力・3 判断では、初回と重み再利用時の両方で 12,492,197 B を 191 回に分けて読み、全四 Root と Ticket が CPU 参照値と一致した。初回の本文再処理 110.05 ms のうちファイル読込は 1.06 ms、チェックサム更新は 12.67 ms。ファイル読込時間には OS キャッシュからの取得も含む。[設定と両実行の計測](../../../evidence/palw/pgm1-qf1-runtime/producer-spool-io.json)

組み込みの Miner・Panel は、起動時に固定モデルを一度 bind し、割当ごとに `model.for_job(control)` を呼べる。実行計画・重み・容量プールを共有し、期限・キャンセル・進捗通知は各ジョブに設定する。小規模 fixture で期限切れ、Original 保存直前のキャンセル、別入力・別試行の生成を同じモデル上で順に実行した。キャンセル時の未公開資料は回収され、次の生成の四 Root・Ticket は新たに bind した検証側の値と一致した。外部 worker をジョブごとに起動する構成では、モデルの読込時間が各プロセスにかかる。

33 入力・2 判断の実 QF1 8B では、重み 256 MiB、Metal 64 MiB、host 3 GiB の設定で同じ Panel が 2 回全面再実行した。初回の artifact 読込は 49.84 秒、読込後の再実行は初回 81.16 秒、重み再使用時 81.09 秒だった。両方で全 594,728 TRACE の Root を含む四 Root と Ticket が参照値に一致した。同時負荷があるため、この 2 回から速度向上や期限適合は判断しない。[実行条件と実測値](../../../evidence/palw/pgm1-qf1-runtime/33-token-warm-panel.json)

全投影重みを置ける構成（host 22 GiB、重み 10 GiB、Metal heap 8 GiB、KV はファイル）でも全 8 実行が同じ参照値に一致した。重み再使用時、生成側の保存完了まで CPU 114.09 秒・Metal 8.02 秒、Panel 全面再実行は CPU 69.63 秒・Metal 8.43 秒。実行中に Metal が予約した heap のピークは 7,568,130,048 バイト。ほかのジョブの同時実行と、2 入力・3 生成という短い workload を含む測定条件である。[常駐構成の実行別記録](../../../evidence/palw/pgm1-qf1-runtime/first-warm-resident.json)

同じ常駐予算で 33 入力・2 判断、各役割・backend を別プロセスで 2 回実行した。開発ビルドの重み再使用時は Miner の保存完了まで CPU 413.40 秒・Metal 64.84 秒、Panel の照合完了まで CPU 410.43 秒・Metal 61.92 秒。モデル読込を含む初回はそれぞれ 689.78 秒・115.25 秒、483.62 秒・112.26 秒。全 8 回の出力・停止・四 Root・Ticket・局所開示は固定 Original に一致した。CPU と Metal とも要求バッチ幅 1。初回 CPU Miner と同時に別ジョブと Rust コンパイルが動作し、このビルドでは実行幅・重み配置の実測欄がない。最適化ビルドと用途別期限は個別に検査する。[各回の測定・環境とログ](../../../evidence/palw/pgm1-qf1-runtime/resident-33-token-timings.json)

## 実行結果と残る受入条件

| 添付仕様の受入条件 | 確認できた範囲 | 残る確認 |
| --- | --- | --- |
| CPU・GPU・低 RAM で同じ Original を得る | QF1 8B の 33 入力・2 判断で Metal が生成した Original を独立 CPU プロセスが全面再実行した。[入力・出力と照合結果](../../../evidence/palw/pgm1-qf1-runtime/33-token-original.json) | 合計位置上限と最大入力も Metal Panel が全面再実行し、TRACE Root と Ticket が一致した。[8,192 入力の独立照合](../../../evidence/palw/pgm1-qf1-runtime/max-input-8192.json) |
| position の中断・再実行、資料の保持 | QF1 8B の Miner・Panel とも、Metal 投影タイル 4,000 回の後にコマンド失敗を注入し、位置 1 から CPU で復帰した。Panel は外部の 37,206 葉と Ticket を照合し、一致時は結果を返し、Ticket の 1 ビットを変えた場合は照合段階で終了した。保存途中の強制終了後には確定済み資料を開示できた。[Metal 再試行](../../../evidence/palw/pgm1-qf1-runtime/metal-position-retry.json)・[保存世代の復旧](../../../evidence/palw/pgm1-qf1-runtime/restart-recovery.json) | 上限実走の結果と短時間の障害注入試験を個別に評価する。 |
| 最大生成と最大入力 | 1 入力・1,024 判断は独立再実行済み。8,192 入力・1 判断も独立 Panel が四 Root と Ticket を照合済み。[最大生成](../../../evidence/palw/pgm1-qf1-runtime/max-decode-1024.json)・[最大入力](../../../evidence/palw/pgm1-qf1-runtime/max-input-8192.json) | 7,169 入力・1,024 判断は独立 Panel が四 Root と Ticket を照合済み。3 通りの上限試験が完走した。運用期限への適合は用途別の性能測定で判定する。 |
| 元 claim に結び付く Court 資料 | Stop と End は独立プロセスで開示・検査し、改変した資料、異なる Ticket、期限切れを拒否した。[開示結果](../../../evidence/palw/pgm1-qf1-runtime/terminal-disclosure-export.json) | 別試行・異なる D・異なる位置の opening 拒否も確認した。固定 QF1 の StateMap 全 37 役と KV の書き込み元を照合し、誤った StateMap・KV・Stop・TRACE 件数を再封印した世代で検出した。公開 Court での受理・裁定はチェーン担当の検証範囲。[再封印した各ケース](../../../evidence/palw/pgm1-qf1-runtime/registered-kv-and-state-map.json)[試行間の検査](../../../evidence/palw/pgm1-qf1-runtime/cross-attempt-openings.json) |
| 選出された Panel が元の EXEC と Original を再実行 | 三ピア試験で選出された 2 ピアがそれぞれ外部 worker を起動し、111 入力・3 判断の同じ Original を再実行。両ピアとも CPU と署名対象が一致し、応答の受付は DAA 27。[照合結果](../../../evidence/palw/pgm1-qf1-runtime/native-worker-panel.json)・[実行ログ](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/palw/pgm1-qf1-runtime/native-worker-panel.txt.zst) | 生成側も外部 worker で実行し、保存世代と Stop・End 開示を三ピアで確認済み。この試験の範囲は異議なしの private QF1。[生成・再実行の試験結果](../../../evidence/palw/pgm1-qf1-runtime/native-worker-producer.json) |
| 実用速度と自動 GPU 選択 | M1 Max の producer と Panel で、常駐・低 RAM の初回・再使用を測定した。[常駐](../../../evidence/palw/pgm1-qf1-runtime/first-warm-resident.json)・[低 RAM](../../../evidence/palw/pgm1-qf1-runtime/first-warm-streamed-effective.json) | 同時負荷のある短時間測定から用途別期限への適合や他の機材の性能を確定しない。 |
