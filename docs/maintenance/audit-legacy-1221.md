# 12月21日　旧契約の再生と試験経路の分離

基点は担当2〜6統合後の `cc50b70c2f`。対象は Rust の呼出し元、設定と試験用 API。公開設定、発効点、台帳、wire tag を変更していない。参照範囲はリポジトリ内に限る。外部のライブラリ利用者には以下の公開 API 縮小が影響する。

| 分類 | 判断と変更 |
| --- | --- |
| REMOVE | `PalwStateParamsV2::with_test_only_kernel_court_admission_v1` は参照なし。上書き用の非直列化フィールドと分岐も削除。`palw_accept.rs` が読む Court 日程は元の Panel=1 境界以後の固定値のみ。 |
| TEST_ONLY | `palw_state_v2/state_params.rs` の Panel 利得上限の上書き、非直列化フィールドと参照を `cfg(any(test, feature = "private-integration-config"))` に限定。`consensus` のテストは開発依存の `kaspad` が同 feature を有効にする。 |
| TEST_ONLY | `palw_state_v2/private_moe2_settlement.rs` の独立した book と delta を直接変更する試験用入口7個と内部処理2個も同じ条件に限定。外部呼出しは `g14_registration_e2e/moe2_checkpoint.rs` で確認。 |
| ACTIVE / 旧契約互換 | `fold_exec_close_v1` と `fold_exec_award_v1`、親予約、出力照合、履歴参照、delta、GC2 の消費照合は維持。MOE2 名前空間には GC2 と共有の処理があり、一括削除できない。 |
| ACTIVE / 旧契約互換 | `palw_rfc0018_v1.rs` の旧 Gate C は `claim.accepted_daa` と当時の mirror で判定。任意の record を渡す二つの検査関数をモジュール内に限定。通常の検査は固定リストを使う。PRINCIPLES と RFC-0008 の版付き GC2 の独立担当、G14、旧契約の履行は維持。 |
| 旧契約互換 | `palw_bond_budget_fold_v1.rs` は common admission を先に処理し、`roll_epoch_v3` が係数1000で集計する。旧モデル係数の直接指定はクレート内に限定。旧 profile の tier mirror と T12 の過去の固定値は再生用に維持。`palw_model_tier_v1.rs` の任意 record による検査はモジュール内に限定。 |

## 統合時の確認事項

- `git diff --check` と変更した Rust 7ファイルの rustfmt 構文読取を実施。型検査、実行試験、公開実証は親の統合検証で扱う。
- core の `panel_gain_fixture_does_not_change_serialized_params_or_the_court_fence` を追加。`spec1_production_schedule_is_gated_on_the_slice_fence`、`rfc18_gate_c_is_the_identity_below_its_fence_and_on_every_shipped_network`、`the_tiered_roll_is_the_same_after_reorg_ibd_and_restart`、consensus の `g14_kernel_route_e2e` と `moe2_reservation` を含める。配布用グラフで core の private feature が無効かを試験用グラフとは別に確認する。
- `with_test_only_lattice_windows_v1` は core の単体試験と kaspad の開発依存 `test-lattice-windows` に限定。`cargo tree --offline --locked` で kaspad の開発依存込みでは有効、Linux 配布用の kaspad/evm・CLI・DNS seeder の通常・ビルド依存では無効と確認。配布検査に同 feature を含む模擬行を追加すると拒否された。コンパイルと実行試験は統合担当に委ねる。
- MOE1 は core で同名識別子を検出せず。別名経路の不存在や過去全世代の再生は未証明。

## 追加点検　新規モデル採択と単発の有償登録

基点は `422185c4d3`。対象は [RFC-0007 §1–5](../rfc/0007-bft-model-admission.md) と新規有償 EXEC の入口。

- Rust 全体で `KERNEL_AUTO`、`KernelAuto`、`AUTO_APPROVED` 系の識別子は検出しなかった。`common_admission_update` の互換性確認は提案の処理であり、採択には票の確認が残る。`model_authorized_at_cut` の初期 manifest と旧境界、`mad2_profile.rs` の権限区分は維持した。新規 HEX64 には選択枝の決定ブロック、実効 YES、採掘認可の照合がある。別名の全経路や全世代の動作は未確認。
- `kaspad/src/args.rs` の隔離用設定と `palw_g14_gates_v1.rs` の隔離 genesis 判定を確認した。通常の公開設定で試験条件を採用する経路は今回の確認範囲で見つからなかった。設定、合意、履歴再生、IBD は変更していない。
- `RegisterPaidHex64` の `prepare_online` は HEX64 省略時も候補テンプレートを要求していた。旧隔離 QF1 設定で他の条件が成立すると、試験機能のない版でも試験モデルや支払鍵の読取処理を経てから拒否する構造だった。公開受付や署名の成功は確認していない。`prepare` と `prepare_online` で入力を読んだ直後に判定し、試験用定数と artifact 読取を `private-paid-fixture` に限定した。試験版でも指定の隔離 genesis が必須。自動登録と P2 は引き続き HEX64 必須。旧 JSON の復号形式は維持した。
- `one_shot_close_requires_hex64_except_for_explicit_private_fixture` を追加した。通常版と試験版で公開設定、旧隔離設定、旧 JSON の復号、自動登録の拒否を確認する。担当検査は rustfmt の構文読取と `git diff --check` のみ。型検査、両 feature 構成での回帰実行、再生と実動は未確認。

## 配布グラフの試験機能検査

基点 `d805465682`。Linux 配布グラフの模擬入力で、`kaspad/private-integration-config`、`misaka-cli/private-paid-fixture`、`misaka-cli/paid-devnet` と依存先の試験用設定を拒否することを確認した。変更前は `kaspa-consensus` の `g14-t-campaign-merged` と `g14-t-campaign-intended-api` が通常行でも重複行でも検査を通過した。現在の参照先は `virtual_processor` の `cfg(test)` 配下に限られる。製品で試験処理が実行された証拠はない。

`testnet12_release_features.py` のパッケージ別禁止リストにこの2件を追加した。6パッケージの15組の機能について通常行と `(*)` 付きの重複行を試す回帰を追加。`PYTHONPATH=scripts/ops python3 -B -m unittest -v test_testnet12_release_features` は4件成功。`git diff --check` 成功。実際の Cargo 依存グラフと完成バイナリは今回再検査していない。

## 新規モデル採択と旧クラス表示の分離

基点 `752c85aa8a`。対象は [RFC-0007 §1–6](../rfc/0007-bft-model-admission.md) と [RFC-0016](../rfc/0016-position-market-and-rewards.md)。初期 genesis の記録を維持し、新規採択に必要な BaseCompatible と有効な BFT YES 決定、選択枝での採掘認可を区別した。

- 公開閲覧 UI の冒頭に残っていた追加登録直後の係数 0.3 と審査不要の説明を削除した。冒頭と台帳ガイドで `BFT_DECISION` と全採択モデルの係数 1.0 を表示する。参加ポイントの旧クラス集計条件は保ち、`misaka model add` を新規採択手順として案内する記述を外した。
- CLI の初期案内、`model add`、一覧、状態、検査、SDK の技術検査結果で新規採択の要件を明記した。旧レジストリの `Active` や正のシェアから翌期の採掘を案内しない。`misaka.model.add.v1` の `next` は市場開設から読み取り専用の `model status` に変更した。旧係数・状態の照会、検査の JSON 形式と終了コード、合意・署名・登録処理は維持した。
- CLI の有償モデル照会、Studio と参加用 UI・運用スクリプトの確認範囲で、新規採択に `KERNEL_AUTO` や係数 0.3 を使用する経路は見つからなかった。`testnet12_mad2_producer.py` は現 epoch の各行で `commonAdmissionEpoch` と `cPermille=1000` を要求する。旧履歴、試験用設定と fixture は変更していない。

`node --check contrib/misakascan-t12/app.js`、閲覧 UI の `registry`、`model-one-cards`、`attempt-admission` 計21件、`PYTHONPATH=scripts/ops python3 -B -m unittest test_testnet12_mad2_producer` 13件、変更 Rust の rustfmt 構文読取と `git diff --check` が成功した。CLI の旧状態・旧係数の表示と SDK の mine 検査成功時の注記に Rust 回帰を追加した。Cargo、Rust 型検査と試験実行、実台帳、公開画面での確認、配備は未実施。
