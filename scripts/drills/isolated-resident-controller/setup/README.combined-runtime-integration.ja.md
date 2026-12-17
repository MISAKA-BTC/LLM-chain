# Minimal 入力・起動・署名済みテンプレート配置の統合

この統合は Python の入力検証と起動経路を接続する。ネイティブ実行物は引き続き source commit `a243b386b100a4d3d029e5e0b0182f351bcaacff` の固定候補である。後続の Python コミットを、その実行物のソースコミットとして扱わない。

## 統合した境界

- 既存の外部 reader `db92343c…` にある DutyKey、owner/worker/initial-role、公開鍵 export、用途別 channel、通常 fee authority の照合を維持した。新しい型検証は node の bool/float、非 object の行、非文字列の公開鍵・stdout を受理しない。
- controller → reader → packet/ACK の公開モジュール所有権を、実際の相対 component root とファイル・loader・spec の一致で確かめる。5 API のリーダーだけでは署名、投入、採用や独立性を証明しない。
- runtime は、このリポジトリの `activation/minimal_native_launcher_v2.py` を exact SHA で選ぶ。v2 launcher はこの場所の runtime だけを受け入れる。旧 v1 と証跡側 owner の経路は保存され、v2 の代替経路にはならない。
- 署名済み `resident-job-template-v2.borsh` の初回配置先は node-1 の journal 内の同名ファイルだけである。既存の native inspection receipt、元のバイト列、qualified CLI、genesis/profile/initial lease を照合し、通常の read-only native inspect を再検証する。署名や Borsh 原本を Python で生成しない。
- 初回配置は 0600、既存ファイルの置換なし。新規ファイルの inode/device、正規パス、種別、mode、SHA と事後 inventory を照合する。競合や staging 差し替えは成功 receipt を残さず停止する。既に保持されている原本はこの新規配置経路で置換しない。

## 検証と原本

`COMBINED_RUNTIME_SOURCE_PROVENANCE_20261210.json` に取り込み元、SHA、上書き前のSHA、検証 receipt を保存している。証跡は次の append-only directories にある。

- `rdc-c462-completion-evidence-20261210/continuation-external-reader-review-01`: 外部 reader の独立レビュー、92項目、native一次ソースとの照合。
- `continuation-minimal-launcher-connection-01`: launcher の exact owner 接続、独立88項目。
- `continuation-minimal-combined-reader-02`: 最終 a5e32fa reader / 5c069307 runtime で89項目、5 API graph 23項目、実配置 import 8項目が成功。
- `continuation-minimal-borsh-install-01`: runtime拡張の原本・差分・独立67項目。
- `continuation-minimal-combined-reader-03`: 同じ本体を使う macOS の67項目。temporary directory の `/var` alias を `resolve()` したテストだけを追加した。02の初回 fixture failure と元のテストは保存済み。

元の69項目はすべて残し、DutyKey20項目を追加した。Borsh67項目のテストは repo-relative に配置し、変更前 runtime470 の原本は `activation/fixtures/minimal_native_runtime_pre_borsh_v1.py` に保存している。これは AST 差分を確認するテスト用原本で、実行 owner として選ばない。

チェックアウト内のテストは次で実行できる。Borsh の出力先は未作成のファイルを指定する。

~~~sh
python3 -B scripts/drills/isolated-resident-controller/setup/test_minimal_worker_setup_v1.py
python3 -B scripts/drills/isolated-resident-controller/activation/test_minimal_borsh_install_v1.py --out /tmp/minimal-borsh-new-review.json
~~~

## 残る実入力と資格範囲

固定候補の private artifact/source gate と owner CLI12 は完了したが、`allSelectedNativeTestsPassed=false`、`publicReleaseQualified=false`、`runtimeActivationValidated=false` と実際の public 5失敗を保持する。scoped qualification/startup requirements の wrapper は `continuation-a243-private-qualification-01` に保存されている。PASS はその named private scope に限定される。

実機の descriptor/adoption、期限・資金・数値 policy に根拠のある authority、既存キーに束縛された export、署名済み JobTemplate 原本と native inspect receipt、正確な install receipt は引き続き必要である。このコード統合や synthetic replay をそれらの代用にしない。

利用者は4ノード・Miner・Panelの鍵をすべて単独で管理すると明言した。control declaration にはその1 controller/groupをそのまま記録する。lease/setup-only の機能確認と、非Minerの2つ以上の独立 control group を要する resident 正常成立は別の条件である。4つの鍵から第三者独立性を作らない。現在のP2決済はその既存の資格と運用経路を保持する。

この統合で native CLI/RPC、署名・投入、鍵・DB・clock/permit、稼働ノードの変更は行っていない。実際の実行・採用の証跡は root 管理の後続作業で取得する。
