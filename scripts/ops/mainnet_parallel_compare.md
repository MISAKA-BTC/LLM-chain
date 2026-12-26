# 4台の独立処理負荷比較

[測定計画](../../PLANS.md)と[RFC-0020](../../docs/rfc/0020-devnet-release-and-migration.md#parallel-acceptance)の統合試験用。実測済みの2文書をオフラインで比較する。

```sh
python3 scripts/ops/mainnet_parallel_compare.py baseline.json candidate.json > report.json
python3 -B scripts/ops/mainnet_parallel_test.py
```

終了コードは合格が0、欠測・不一致・回帰が1、基準の不安定による保留が2。比較器は入力した測定値を検査する。生ログの取得・真贋確認やバイナリの実行確認は別途行う。単体試験の合成入力を実測記録に使わない。

## 測定文書

両文書ともJSONオブジェクトで、計数・時刻は非負整数。SHA256は小文字16進64桁、台帳のHash64は128桁。0埋めの欠損値は不可。

- `schema` は `mainnet-parallel-v1`。各版の `commit` は40桁、`binary_sha256` は実行物のSHA256。逐次基準は `d8958f7423206d943c6be9db3f6638ce3a269cbd`。
- `setup` は両版で完全に同じオブジェクト。`arch` は arm64、`cpus` は10、`memory_bytes` は34359738368、`duration_s` は60、`fault_at_us` は10000000、`delay_us` は100000。`nodes` は4台の同一識別名の配列。機材、既存資源上限、profile、計測条件の各原本を `hardware_sha256`、`limits_sha256`、`profile_sha256`、`instrumentation_sha256` で固定する。
- `setup.limits` は各ノードに適用する下記4種類のピーク上限。`setup.parallelism` は各targetの既定最大並列度。これらは測定前に固定し、測定結果を見て変更しない。
- `runs` は各文書330件。各 `target`（tb1、g14、panel、p2p、mining、court、settlement、bft、market、signatures、db）について、`pairs_per_s` は1と4、`fault` は delay、reverse、disconnect、`repeat` は1〜5を全組み合わせで記録する。

## 各runのフィールド

- `parallelism` は逐次基準で1、候補で対象の最大並列度。`input_sha256` と `initial_state_sha256` は同じ対象・負荷で固定する。`fault_schedule_sha256` は同じ障害の反復と版間で一致させる。`evidence_sha256` は試行固有の生記録。`fault_observed` と `recovered` は障害を実際に確認し、通常経路の再開を追跡できた時だけtrue。
- `events` は時刻0から等間隔に投入した各組を遅延側、独立側の順で平坦化した配列。各要素は `[開始までのμs, 完了までのμs, 原期限逸失の真偽]`。いずれも各投入時刻から測る。拒否は両時間ともnull。10秒位置の組で遅延側に100msの待ちを入れ、独立側の待ちを比較する。障害を含め両者の完了が必要。
- `offered`、`rejected`、`completed`、`remaining`、`deadline_misses` は独立計数。残件ゼロまで計測し、`observed_us` は60秒と最終完了時刻の遅い方。`palw_completed` はこの全期間の実PALW完了数。
- `nodes` は各識別名をキーとする4台の記録。各ノードで全区間を計測し、`continuous` と `limits_respected` に欠測なし・既存上限遵守を記録する。
- 各ノードの累積量は `cpu_us`、`tx_bytes`、`rx_bytes`、`db_read_bytes`、`db_write_bytes`。DB値にはDB固有の計数を使う。ピークは `cpu_peak_bp`（1コア10000）、`rss_peak_bytes`、`connections_peak`、`queue_peak`。署名履歴は保管先別に正規順の `journal_root`（Hash64）、`journal_missing`、`journal_duplicates` を記録する。
- 各ノードの `points.drained` に `selected`、`state`、`reservations`、`obligations`、`settlement` をHash64で記録。DB対象では `points.restart`、`points.reorg`、`points.pruned_ibd` も必須。選択点ごとに4台の一致を検査し、保管先別の署名履歴を含め逐次結果と比較する。

## 判定

各反復で追加拒否・追加期限逸失、独立側の原期限逸失、署名の欠落・重複を許さない。各条件5回の中央値で独立側の待ち短縮、完了遅延p95・p99の非増加、PALW処理量の非減少を確認する。分位数は各試行の完了遅延の昇順で切上げ順位を使う。各ノードの計数、4台合計、各累積量の完了件数当たりについてCPU・RSSは2%以内、そのほかは増加ゼロ。基準反復の中央値からの最大偏差も同じ許容幅で検査する。範囲外なら当該比較は保留し、他の確定した不合格を優先する。判定には整数・有理数を使い、報告の中央値配列は基準・候補順の表示用数値とする。

Testnet12 の `t12-parallel-v2`、同一候補の幅比較と次回基点との差分比較には[第4担当の手順](../../docs/maintenance/testnet12-goal4-1221.md)を使う。
