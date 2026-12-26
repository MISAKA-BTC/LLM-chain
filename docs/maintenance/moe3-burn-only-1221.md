# 担当2　MOE3の登録者手数料廃止

2026-12-21の追加決定。基点は次回候補の担当2提出済み `3b5f5b268b`。第1候補の試験結果は流用しない。[原則 §4](../PRINCIPLES.md) と [RFC-0016 §2.3、§6、§11](../rfc/0016-position-market-and-rewards.md) を適用する。採択済みの料率変更と公開発効は区別する。

- 全モデルの通常購入・売却で各grossから `floor(gross/20)` だけをburnし、残額をcurveまたは売り手へ渡す。登録者・owner・contributor・改善poolの新規配分はゼロ。通常のネットワーク手数料、BFTの役務報酬、内部購入とLP、登録者の担保責任を維持する。
- `Params.palw_moe3_burn_only` を受付DAAで評価する。原資の期限後消却、MAD2初回登録とは別の設定。公開値は未指定。全出荷presetは無効で、既存の債務と旧履歴では登録モデルの1%を維持する。担当1が発効点、既存板の有無、全台の設定と互換性を照合する。既存板の途中で変更する設定は拒否する。
- 現物は `palw_accept` から `moe3_order` の見積もり・受理・支払へ接続。登録者の有無と手数料を分離する。板は初回の時計と同じjournalに `MOE3/batch/v2/burn-only` を1件追加して板の開始DAAを保存し、再起動・再編で同じ料率を復元する。旧板には追加しない。注文内の従来の1%配分ビットは新板で常にfalse。取引価格は全モデルで95k。1ロット、k=100の対当売買では買い手10,000、売り手9,025、両側のburn計975 sompi。
- 選択点のRPCでモデルの由来と `tradeBurnPermille`、`tradeCreatorPermille` を返す。新CLIは料率のない旧RPC、未定義の料率、ローカル設定との不一致を拒否する。板は `burnOnly` を確認する。SmolLM2の購入確認では、受取人行が発生しないため手数料の行から移動番号を推測しない。受理前後の市場支払キューとpoolの差を照合する。同時に無関係な市場支払が増えた区間は単独購入の証跡に使用できない。

## 軽量確認

Pythonの市場・注文・観測試験87件が終了0。ネットワーク接続を禁止し、子プロセスは既存のオフライン板深度CLI試験だけを許可した。Rust 28ファイルの構文解析と差分検査を実施した。統合枝 `cc50b70c2f` と重なる7ファイルを一時領域で3方向照合し、競合なし、統合結果の構文解析まで確認した。統合枝への書込みは行っていない。

## 担当1の集約回帰候補（未実行）

固定ソース、共有target、既存の必要featuresに合わせる。以下は対象と絞り込みの指定であり、個別の再ビルドを求めない。

```sh
cargo test --locked --offline -p kaspa-consensus-core --features private-integration-config --lib moe3
cargo test --locked --offline -p kaspa-consensus-core --features private-integration-config --lib scheduled_palw_fence
cargo test --locked --offline -p kaspa-consensus-core --test moe3_ordinary_trade_accounting
cargo test --locked --offline -p misaka-cli --features paid-devnet --bin misaka selected_trade_fees_distinguish_legacy_from_burn_only
cargo test --locked --offline -p kaspa-consensus --features private-integration-config --lib common_model_registration_creates_one_market
cargo test --locked --offline -p kaspad --features private-integration-clock --example tb1-ready-fixture
```

実台帳の購入は既存の隔離用 `MISAKA_PRIVATE_LAUNCH_RETIREMENT_IBD` と `MISAKA_PRIVATE_MARKET_PROBE` の両方を使う検証経路でのみ実行される。通常フィルター通過だけでは購入を実証しない。新規則と旧規則の両方で現物の売買、板の部分約定、発効直前・直後、未払キュー、初回の板記録の書込容量、再起動・再編・IBDと4台一致を確認する。公開発効と実測は未実施。
