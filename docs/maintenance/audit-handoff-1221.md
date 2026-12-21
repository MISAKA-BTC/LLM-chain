# Testnet12 監査差分と統合引き継ぎ（2026-12-21 JST）

統合元は `codex/audit-1221-court`。監査の基点は `96187d0c01`。担当2〜6の先端 `d581b04972`、`45f6008d08`、`3395433828`、`a3ca623c3d`、`fd4d974b21` が全て祖先であることを再確認した。今回の追加分は独立枝に保管し、親担当の `codex/t12-next` への反映、ソース固定、Cargo、公開署名・送信・配備、ノードの停止と復帰、実証判定は親担当に集約する。

## 運転記録

- この監査担当からの公開変更、送信、署名、手数料支出、新規運転ジョブはない。QF1 は `REVIEW_HOLD` のまま。公開発効点は確定していない。
- Linux の既存ジョブは seat5 の `t12-regression407.service`、候補 `d153a6f22a`。11時26分の読取では PID 3038890、InvocationID `23731538d41c404c850581a2b390b56f` が稼働中で同居ノードは停止中。再起動・再投入は行っていない。終了、元サービス復帰、同期と公開4台の再照合は親担当が確認する。
- Mac 側の記録は `~/Downloads/t12-audit-1221-cc50b70c2f/`。初回 `cc50b70c2f` の core は378件合格・8件除外、除外中4件は同じ試験実行物で個別合格。次の `af0263139d/run.log` は旧EVM試験2か所で `moe3_burn_only` が不足し、コンパイル終了101。試験は未実行。親担当の `96187d0c01` は当該2か所を旧契約の false に固定した。通常の `palw_accept.rs` は対象DAAのパラメータで同項目を設定する。
- 11時32分には親担当の `96187d0c01/run.log` で core コンパイルを観測した。この監査枝の追加差分は当該ビルドに含まれない。共有targetへの追加ビルドは開始していない。

## 追加差分と判定

| 対象 | 変更 | 確認・残件 |
|---|---|---|
| [市場観測](../../scripts/drills/auction_stage.py) | `cdb12d07b1`、`e397157ce8`、`21d2c852fd`。注文と市場の burnOnly の型と値を照合。両方欠落する過去の観測を保持。再生・決済・Creditの観測で空文字や前後の空白を含まない、互いに異なる4件のpeer IDを要求 | 旧観測と不一致拒否、手数料・資金・順序の回帰を含む。実機や鍵の独立性はこの検査では判定できない |
| [試験専用設定](audit-legacy-1221.md) | `bd11a6403c`。lattice窓の上書きを単体試験とkaspadの開発依存に限定 | Linux配布依存の検査に合格。通常ノードのコンパイルとkaspadの試験ビルドは親担当へ |
| [役務と認可](audit-authority-1221.md) | `f6f31627cd`。委員不在時の認可あり・なし、初回委員登録が閉じた後のG14搬送を別々に試験 | Rust構文確認済み。製品の認可条件を維持。固定genesis行だけで登録済みプログラムの開示を代用できない |
| [旧Validator](audit-tooling-1221.md) | `690c6ebbf7`、`db8be26d8e`。デスクトップ・内蔵CLI両方の旧DNS Validator新規参加を撤去。旧資産照会を維持 | 追加修正 `18372b4a04` で旧役務を正常判定から除外。デスクトップ回帰4件と内蔵画面のNode.js回帰2件合格。ブラウザ・Windows実機・旧債務の実際の回収は未検証 |

`151d278395` でPython回帰375件合格。TB1、初回枠、並列化、4台比較、市場、MDC観測を含む。初回は外部実行を制限する監査スクリプトがローカルのTB1時刻確認CLIも拒否した。対象試験を個別確認後、ローカルの2本の試験用CLIだけを許した一括再実行で終了0。実行内容とログは同じ記録先の `followup.py`、`followup.commit`、`followup-full.log`、`followup-full.exit` に保存。Rust変更4ファイルはrustfmtによる構文確認のみ。

`9e17aa450f` で配布構成の試験用機能の混入検査を拡張。配布グラフ検査3件と運用シェルの回帰3件が合格。`bb05736ea6` は監査実装の統合点。Pythonの375件と合わせ、異なる対象の軽量試験は計387件。市場56件は375件に含む。検査手順は以下のとおり。

```sh
PYTHONPATH=scripts/ops python3 -B -m unittest test_local_webui test_testnet12_release_features
python3 -B contrib/local-desktop-join/scripts/test_desktop_web_retirement.py
node --test misaka/apps/cli/src/setup/ui/setup.test.mjs
CARGO_NET_OFFLINE=true python3 -B scripts/ops/testnet12_release_features.py
```

## 統合担当の確認点

1. 監査枝と統合先の差分を照合し、親側の進行中ジョブ・固定checkoutを保持する。次の一括回帰に [役務試験名](audit-authority-1221.md) と [旧契約互換試験](audit-legacy-1221.md) を含める。開発依存と通常配布依存の分離は `python3 -B scripts/ops/testnet12_release_features.py` で確認する。
2. 新規の旧Validator操作を受け付けず、旧担保の表示、解除、稼働中サービス停止と同期後の画面遷移を維持する。旧APIを呼ぶ導入済み画面は更新が必要。
3. [固定値の未分類458件](audit-repin-1221.md)、[署名移行](audit-sig-profile-1221.md)、MDCの旧債務・発行履歴、Court複数立証者、既存契約の再編・IBD、公開TB1から同一有償Claimの4台Finalまでの実証を別途判定する。監査の局所合格を公開合格に加算しない。

## 第2回監査　発行と原資の復元

担当2〜6の提出後も以下の不足を確認した。これらは親担当がビルドしている `96187d0c01` 以後の別差分。

| 経路 | 判定と検査 |
|---|---|
| MDCの発行と復元 | `9f4af2e26c`。従来の観測検査で基礎枠138,888,888,889、総発行1、追加消費1、残枠0の記録を受け入れることを再現。基礎枠を先に消費し、同じ発行額を追加分に使えない条件を照合する。時刻と既に30日窓から外れた発行累計の逆行も拒否する。Rustでは現在分・過去分それぞれの原資、同一周期での古い世代からの消費を復元時に検査する。 |
| MDCの旧債務 | `dbdd5208f7`。MOE2で決済済みのClaim、Work、予約、試行がMOE3でも消費されていれば、移行と復元で拒否する。新規の認可や発行枠を付与しない。 |
| 複数Jobの原資 | [有限Minerの監査](audit-reservations-1221.md) `a8a9dae842`。PANELの支払承認ファイルをパスだけで再解決する経路を修正した。同一シリーズ内で手数料と別JobのPANEL担保を共用しない。別端末間の実証は残る。 |
| Courtの担保と支払履歴 | [Court復元検査](audit-reward-1221.md) `9f21cdbe7e`。旧49%・新40%ともに同じ担保ロットの同じ消費前連番を複数回使う履歴、保留・旧キュー・新債務の重複を拒否する。支払後に旧キューの負債記録だけが保管期間中残る場合を区別した。 |

`6ef6ebb30e` の市場検査60件合格。旧56件を含む。うち1件は3種類のBurnと各22,322時点で、基礎・追加予算の消費、失効、30日境界を時刻付き支払履歴と照合した。混合窓45,375時点、分割回収32,768組、旧債務索引558時点も再確認した。どちらもPythonの検査である。

```sh
PYTHONPATH=scripts/ops:scripts/drills:scripts/drills/tests python3 -B -m unittest discover -s scripts/drills/tests -p 'test_auction*.py'
python3 -B scripts/sim/palw-mdc24-mixed-check.py
```

統合担当のRust回帰に `mdc24_checkpoint_` 2件、`mdc24_moe2_settlement_excludes_moe3_owners_at_cut_and_on_debt_replay`、`two_months_of_slices_match_full_history_after_every_reopen`、`paid_submission::miner_series::panel_funding::tests` 4件を含める。通常の発行枠と預託済み支払いの区別、承認済みの移行資料、旧発行表からの移行、合流時のUTXO規則は [担当5記録](testnet12-goal5-1221.md) の未決事項を維持する。

第2回の統合点は `ac067defb4`。Court の回帰4件は[試験名と期待結果](audit-reward-1221.md#検査)を参照。追加差分を含むRust型検査、回帰、実台帳復元、メモリ実測は未実施。親担当の候補 `96187d0c01` への追加分で、公開網の操作は行っていない。
