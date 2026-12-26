# Testnet12 Linuxノード単体ビルドの計測

次の未固定候補で使う。進行中・予約済みの固定ソースは変更しない。ノードだけを更新できるか、変更ファイル、Cargoの依存先、RPCの互換性、配布物の要件で判断する。変更されたCLI、Seeder、役務ツールなども必要な場合は、それぞれ通常のコミット埋め込みで明示的に作る。一式配布のマニフェストに単体ビルドを流用しない。

## 実行位置

既存のVPSビルド管理下で、元のサービス設定と復帰処理を記録し、対象ノードの通常停止とDB閉鎖を確認した後に実行する。既存のCPU・メモリ・swap・空き容量の監視、排他ロック、終了時の元サービスへの復帰、RPCと選択枝の照合を維持する。下記は監視対象のCargoコマンドを置き換える部分だけで、サービス操作を含まない。

- 固定したソースを読み取り専用で使用する。Gitが解決したHEADと独立に固定した40桁の `PIN` を照合する。使用する `utils/build.rs` 由来の検査実行物を事前に検証し、絶対パスを `PROBE` に渡す。
- キャッシュのある `CARGO_TARGET_DIR` と証跡用の `LOG` をcheckout外に置く。ビルド先・ツールチェーン・flags・機能を固定し、`CARGO_BUILD_JOBS` を停止後の利用可能メモリとCPUから決める。以前の4並列での配布実測がある場合は `release_retry_jobs` を使える。
- Linuxのネイティブなreleaseに限る。初回は `CASE=baseline`。出力先は毎回新規にする。キャッシュの削除は行わない。

```sh
python3 -B scripts/ops/testnet12_build_timings.py \
  --commit "$PIN" --case "$CASE" --output "$LOG" --node-probe "$PROBE"
```

この入口は `cargo build --offline --locked --release --timings -p kaspad --bin kaspad --features kaspad/evm` にJSON出力を追加する。事前・事後にHEAD、作業ツリー、通常のGit検査実行物の出力を照合する。ビルド対象に別バイナリが混入した場合や、生成物のパス、終了結果、`kaspad --version` の40桁が一致しない場合は採用しない。配布前にJSONの `verified_node.sha256` とコピー先を照合する。試験・配備・署名は別工程。

内部スイッチ `MISAKA_T12_NODE_ONLY` はこの入口のCargo子プロセスに限定する。シェル、Cargo設定、全体ビルドに設定しない。このモードではkaspa-utilsのGit欄が空になり、kaspadのbuild.rsがHEADと期待値を検証する。kaspadのログとRPC用SystemInfoに短縮値、ノードの長形式バージョンに完全な値を渡す。Gitの短縮値が奇数桁の場合、完全なIDから次の1桁を足して偶数桁にする。起動ログと getSystemInfo.version の接尾辞、同じ接頭辞をバイト列化した getSystemInfo.gitHash を照合する。完全な40桁は実行ファイルの --version で確認する。通常のCLI・Seeder・WASMと複数対象のビルドは従来のutils経路を使う。

## 次の実測と判定

同じcheckoutパス・同じtargetパス・同じ依存・同じツールチェーンとビルド設定を使う。異なるホスト、別worktree、機能変更や別profileとの比較を分ける。初回切替や通常モードとの往復はキャッシュが更新されるため別集計する。比較名は作業者の区分であり、前後のGit treeと差分を保存する。配布版の不要な再生成は行わない。

| 区分 | 確認事項 |
|---|---|
| baseline | 初回ビルドの時間、再生成対象、メモリ最大使用量、SHA256を保存 |
| same-source | 同じHEADと入力で不要な再生成がないか確認 |
| commit-only | 同じtreeで異なるHEAD。kaspa-utils・kaspa-consensus-core・kaspa-consensusを再利用し、ノードの40桁とRPCの短縮値が更新されること |
| consensus-change | 実際に変更した合意処理とその依存先を再生成し、再利用してよい範囲と比較 |

`artifacts` のfreshと受信時刻、Cargo timings、cgroupのCPU・メモリ・I/Oを対応付ける。専用のLinux cgroup v2では `process_samples` が1秒間隔で最終バイナリのrustcとその配下のリンカを観測する。リンカはrustcの観測と重なる。0回は未観測であり、0秒を示さない。成果物の到着間隔やrustcとリンカの差からThinLTO単独の時間は求められない。releaseのThinLTOや最適化設定は維持する。

`cargo tree --locked --offline -i kaspa-consensus-core -p kaspad --features kaspad/evm -e normal,build` と再生成記録から、変更頻度と影響が大きい依存先を調べる。公開型・シリアライズ・合意条件の変更を伴う分離は互換試験を先に設計する。TIRの `compiler_digest()` はCargo.lock全文に依存するため、ビルド計測だけで依存クレートを増やさない。

## 保存済みの2回分を照合する

同じ環境で取得した直前と今回の単体ビルドのJSONを指定する。比較処理はCargoやノードを起動しない。

```sh
python3 -B scripts/ops/testnet12_compare_node_builds.py "$PREVIOUS_LOG" "$LOG"
```

- 2件とも正常終了し、ノードのバージョンとSHA256を記録済みであること。ホスト名のハッシュ、パス、ツールチェーン、依存グラフ、Cargo.lock、検査実行物、並列数、記録したフラグとコマンドが異なる組は比較から外す。古い形式のログや記録不足は再生成を要求せず別集計する。
- 2件目の区分とGitのcommit・tree・consensus配下のtreeを照合する。同一ソースなら再生成0件と同一SHA256、commitだけの変更ならノード更新と共通3ライブラリの再利用を検査する。合意処理変更では対象クレートとノードの再生成を確認し、実際の変更先を差分と照合する。ドキュメントだけの変更を合意処理変更に分類しない。
- 実行時間は両方を秒で出力する。キャッシュの温まり方、他ジョブの負荷、CPU制限は別途計測する。比較の差をそのまま短縮効果として扱わない。kaspad_lib の lib と cdylib は同じCargoターゲットであり、単体ビルドでも再生成され得る。外部利用とリンク計測を確認するまで crate-type を維持する。

## 軽量回帰

固定toolchainで `python3 -B utils/tests/build_commit.py` と `python3 -B utils/tests/node_revision.py` を実行する。後者は実物の両build.rsとrevision.rsを小さなCargoプロジェクトで検査する。模擬の合意ライブラリとSystemInfoを使用するため、実ノードの起動・RPC・合意回帰の合格には数えない。
