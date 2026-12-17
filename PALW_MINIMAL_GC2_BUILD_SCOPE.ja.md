# 最小検証GC2・CCU・無人採掘：一括検証範囲

作成日：2026-12-10 JST。**実行計画であり、build・回帰の成功報告ではない。** [実装記録](PALW_MINIMAL_GC2_IMPLEMENTATION.ja.md)の固定ソースについて、以下の範囲のbuild許可を求める。採択済みの設計を再確認するものではない。

## 1. 対象と許可の根拠

| 項目 | 固定対象 |
| --- | --- |
| Worktree | `/Users/wata/Downloads/palw-testnet-work/rdc-integration-20261209` |
| Branch | `codex/rdc-integration-20261209` |
| HEAD | `c9dfe91db1a66615bd4e34980598cab93c96586d` |
| 差分 | このHEADと、末尾の固定記録に示す未コミット差分。HEADだけを今回のソース版と表示しない |
| 証跡保存先 | `/Users/wata/Downloads/palw-testnet-work/rdc-implementation-completion-20261209T142505Z/` |

[AGENTS.md](AGENTS.md)の「testnet-12 有償Claim・G14・Final Goalの実行規則」は、全実装・試験準備を統合し、対象commit・変更範囲・build対象を示してから、そのbuildの明示許可を受けることを要求する。同条件はMac／Linux、debug／release、cargo check／cargo test／直接rustcにも適用される。二つの設計判断は採択済みとしてRFCとソースへ反映している。

## 2. 今回の実行範囲と順序

Mac Studio上で主担当が直列実行する。ソース変更が必要になった場合は原因と関連修正をまとめ、変更点と検証範囲を記録して影響箇所を再検証する。

| 順 | 内容 | 証跡 |
| --- | --- | --- |
| 1 | manifest、HEAD、Cargo.lock、toolchain、features、空き容量と既存processを再照合 | 実行前digest、不一致時の停止理由 |
| 2 | 既存utils build-scriptによるcommit取得fixtureと実checkout preflight | 通常／detached／linked worktree／packed refs、期待full commitと生成値、script digest |
| 3 | 関連packageのtest targetを一括コンパイル（`cargo test --no-run`） | 通常Node／CLI／RPCを含む型・feature・借用関係、cargo JSON／stderr、test実行ファイル |
| 4 | 下表の回帰を同じtest実行ファイルで実行 | filter・件数・成功／失敗／無該当。空filterを成功扱いしない |
| 5 | 通常Mac Node `kaspad` と CLI `misaka` のrelease候補を作成 | SHA256、埋め込みfull commit、差分manifest、features、timings |

対象packageは `kaspa-consensus-core`、`kaspa-consensus`、`kaspa-rpc-service`、`kaspad`、`misaka-cli`、`misaka-palw-remote`、`misaka-palw-tir-exec`、`kaspa-pq-validator-core`。targetは `aarch64-apple-darwin`、toolchainはcheckout指定の **1.93.0**。parse-onlyに使ったrustfmt 1.98.0を、このtoolchainでの型検査成功と扱わない。

試験featuresは `kaspad/evm`、`kaspad/palw-tir-metal`、`kaspad/private-integration-config`、`misaka-cli/paid-devnet`、`misaka-palw-remote/rpc`、`misaka-palw-remote/private-tb1-tir`、`misaka-palw-tir-exec/node` を明示する。`--all-features` で未統合のintended-api等を有効化しない。通常release候補はkaspad既定EVM＋`palw-tir-metal`、通常CLI既定featureとし、隔離clock・failpointを付けない。

既存target-dir `/Users/wata/Downloads/palw-testnet-work/mac-devnet-2b67d21d6/target` を再利用する。同じtarget-dirの重いCargo処理は並行実行しない。準備時点の空き約26 GiB、cargo／rustc等のbuild processなしを確認した。実行直前に再確認し、既存の容量停止基準を守る。DB・鍵・署名journal・Court資料・現行binary・再利用cacheは保持する。

## 3. 対象回帰

| 対象 | 必須の境界 |
| --- | --- |
| CCU／モデル | 元開示・meter・基準／最大CCU・TopK.commit既存拒否・token／Stop／route・再導出・別世代拒否 |
| target／Job | 元snapshot・空振り／複数当選・丸め・retarget・署名上限・unsignedとsignedの実bytes容量一致 |
| 独立役務／VSS | 同一operator／既知同一支配除外・元候補・別purpose seed・交代枯渇・元期限・authority改変拒否 |
| Court／実供給 | 実opening・実fee receipt・6時間起点一回・適時未決・MNRJOB未提出・fault／failure保護枠・実lot一回回収 |
| 料金／発行 | FとPの大小・元cutoff／同DAA・固定幅slot・遅延fee・C=0・C−U保存則・payer一回精算・二重払い拒否 |
| 成熟／source | 実Final起点・自己成熟待ち循環なし・元Work／EXEC深度・別枝source全額除外・元quote anchor・I17一回 |
| coinbase | 旧配分維持・新Cだけ旧carve除外・normal/finality fee維持・blue／red／nonDAA／round・overflow・構築と比較一致 |
| 復旧／worker | snapshot／delta undo・元expiry・署名journal／同bytes再送・bounded outbox・別parent拒否・保持量・旧P2 |
| T12既存差分 | 旧4相と新8/12/16相・shared Court／dealer保護・元target／確認Work・MOE3/POSITIONの影響範囲 |

実行前の `--list` から実在test名を抽出し上表へ対応付けて保存する。未実行の4台実動や過去の別candidate結果を件数へ加えない。

## 4. コマンド形

`RUSTY_KASPA_EXPECTED_COMMIT=c9dfe91db1a66615bd4e34980598cab93c96586d` と上記 `CARGO_TARGET_DIR` を固定する。CPU・メモリ・I/O・lock待ち・diskを監視し、ログはcheckout外へ保存する。

```sh
cargo +1.93.0 test --locked --no-run --message-format=json \
  -p kaspa-consensus-core -p kaspa-consensus -p kaspa-rpc-service \
  -p kaspad -p misaka-cli -p misaka-palw-remote \
  -p misaka-palw-tir-exec -p kaspa-pq-validator-core \
  --features kaspad/evm,kaspad/palw-tir-metal,kaspad/private-integration-config,misaka-cli/paid-devnet,misaka-palw-remote/rpc,misaka-palw-remote/private-tb1-tir,misaka-palw-tir-exec/node

cargo +1.93.0 build --locked --release -p kaspad --bin kaspad \
  --features evm,palw-tir-metal --timings
cargo +1.93.0 build --locked --release -p misaka-cli --bin misaka --timings
```

準備した実行形であり、まだ実行していない。artifactの埋め込みHEADと未コミット差分manifestを併記する。build完了だけで新しい公開profileや無人運転の成立を報告しない。

## 5. 後続実証との境界

今回求める許可は固定ソースのMac型検査・対象回帰・通常Node/CLI候補buildである。既存4ノードDB・実鍵・実UTXOを使う検証は、採択済みの元契約・明示profile・担当・資金を照合してから行う。不明なauthorityやprofile数値を推測で埋めない。

native Linux x86_64での同一候補検証、正規T12履歴再生、4ノード同一Claim、restart／reorg／IBD、無人24時間／7日、公開配備・Fence発効は未実施として継続管理する。このbuild許可を公開網の切替・push・配備承認とは扱わない。

## 6. 固定記録

2026-12-10 02:08 JSTに全担当のcode差分を固定した。HEADは上記と一致。現在のGit差分は192ファイル（Rust 173、untracked 68を含む）。commit／pushはしていない。

| 確認 | 結果 |
| --- | --- |
| 変更Rustのparse-only | 173/173成功、全対象で解析前後SHA256一致 |
| git diff --check | 終了0 |
| code入力manifest | Git可視の非Markdown入力10,979ファイル。parse監査JSONを除外。文書の追記は別に記録 |
| 型検査／試験実行／build | 未実施 |
| 元ソース保持 | baseline manifestと全変更ファイル一覧を保存 |

[ソースmanifest](../rdc-implementation-completion-20261209T142505Z/source_manifest.json)のSHA256は **`3e8cf21dc7e58943083a7c90f1cd25a447bf5b4b357c51dc33a1670c92a5bad9`**。これを今回のbuild対象識別子とする。開始直前に全entryを再照合し、codeの変化があれば差分を具体化して対象を更新する。

[最終parse証跡](../rdc-implementation-completion-20261209T142505Z/final_rust_parse.json)・[変更ファイル一覧](../rdc-implementation-completion-20261209T142505Z/changed_file_inventory.json)・[静的確認集計](../rdc-implementation-completion-20261209T142505Z/final_static_summary.json)を保存した。個別担当のparse件数を足し上げて重複計数していない。
