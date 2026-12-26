# Testnet12 運用入口の監査 2026-12-21

担当2〜6統合済みの `cc50b70c2f` を基点とした。対象は [RFC-0020 §11](../rfc/0020-devnet-release-and-migration.md) の02、31、32に関係する入口の一部。全33項目とDEL-10の合格判定は未了。

## 整理済み

- [統合CLI](../../misaka/apps/cli/src/main.rs) から、ヘルプにない負荷生成用の `validator spam` 転送を除去。転送を利用していた外部スクリプトには互換性変更になる。リポジトリ内の運用呼び出しは検出されなかった。`validator_reader` は旧債務の `status`、`bonds` を手元で読み、転送は `keygen`、`unbond`、`balance` に限定する。ヘルプも同じリストを使い、受付のないsetup、bond、runの案内を削除した。旧validator.tomlの読取は維持。
- CLIの `key_roles` は既知値の検査だけが参照する。モジュール宣言を `cfg(test)` に限定し、一括のdead_code抑制を外した。製品鍵の導出には触れず、検査ベクトルを保持する。
- [ローカルWeb UI共通処理](../../scripts/ops/misaka-local-webui-common.sh) に初期化、同期とURL表示をまとめた。fresh-startとredeployは初回環境作成と既存環境点検の違いを維持。旧版からの更新時は共通ファイルも必要。明示トークンがなければOpenSSLで生成し、失敗時と長さ不足時はSSH前に停止する。時刻からの作成は廃止。両方とも旧運用のtestnet-10既定値を保存しており、公開T12の配備には使用しない。
- 外部依存の未使用宣言 `workflow-d3` と `serde_bytes` をルートCargo.tomlから削除した。全124件のCargo.tomlで継承・別名参照がなく、Cargo.lockにも両パッケージは無い。TOML解析で上記2件以外の設定一致を確認。utils内の同名モジュール、実在するワークスペースメンバーとロックファイルは維持した。配布物の依存数削減や容量削減は主張しない。

## 検査と残件

- `python3 -B -m unittest scripts/ops/test_local_webui.py` 3件合格。両入口について明示値、生成、入力欠落、出力欠落、生成器の異常終了を確認。PATHは模擬コマンド専用。3本の `/bin/sh -n` と変更した3件のRust構文読取、差分検査が成功。実際のSSH、ビルド、配備は行っていない。
- `python3 -B scripts/ci/check-repin-enumeration.py` は既存の未分類458件、消失1件（kaspad/src/validator_service.rs）を報告。変更した全Rustファイルで同検査のPATTERNS別の一致列とsplit_parentの帰属が基点と同じことを確認した。未分類を一括許可せず、統合担当が用途と移転先を調べて再分類する。
- 統合担当がmisaka-cliの `validator_forwarding_only_exposes_recovery_commands`、`key_roles::tests` と `validator_reader` の回帰を実行する。通常版・配布featureでヘルプと実際の受付、廃止コマンドが子プロセスを起動しないこと、旧担保の読取・解除を確認する。型検査・実動は未了。
- [旧dispute RPC](../../rpc/core/src/convert/palw_legacy.rs) は既存債務の照会に必要。DNS関連のRPC番号やschemaは、予約番号を再使用せず、T12の接続先・実処理・既債務を照合してから分離する。peer discoveryは維持する。validator単体の負荷生成、Web UIの旧validator設定、CLIの任意evm-send featureと製品ビルド対象の突合せは別途必要。
- ドリル内の版別review-sourcesには重複があるが、過去の運転・固定証跡と結び付くものは現時点で保持。既存のWeb UI運用スクリプトは独立した監査が必要。管理先ディレクトリの置換、公開HTTPとトークンの受渡し、ノード停止・復帰を伴わないビルドがあり、通常のT12更新手順から切り離す。

## 追加確認（統合基点 `96187d0c01`）

- [デスクトップ](../../contrib/local-desktop-join/scripts/misaka-desktop-web.py) は旧DNS Validatorの自動参加、新規Bond、サービス開始をコマンド一覧から除去した。古い画面からの専用POSTは410、汎用ジョブ経由は400で停止する。MacとWindowsの旧参加用起動ファイルを廃止した。鍵・残高照会、ログ、停止は維持する。
- [内蔵CLI](../../misaka/apps/cli/src/setup/ui/setup.html) は既存の担保、鍵、サービスの有無によらずノード同期を完了点とし、ダッシュボードへ案内する。旧参加操作への誘導を外した。旧資産の照会、受取アドレス復元と採掘操作を維持する。これはDNS Validator向けの変更で、PALW Panelの選出や正規検証に影響しない。
- 配布用依存グラフの検査に、`kaspa-testing-integration/private-probe` と `kaspa-wallet-keys/test-utils` を追加した。通常のLinux配布構成で合格し、同名の外部ライブラリ機能と区別する試験、重複する依存行での禁止機能検出、不完全な出力の拒否の3件も通過した。依存の列挙はビルドや実行試験を含まない。
- 旧validator単体の負荷生成は `d213c78332` で撤去した。再固定スキャンの消失1件は [調査記録](audit-repin-1221.md) のとおり整理し、未分類458件は維持した。
