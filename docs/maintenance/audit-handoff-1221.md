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

## 第3回監査　継続運転と切替時の照合

12月21日11時54分に親担当の統合点 `d00bf57083` が `6600b928e4` までを含むことをGitで確認した。Macの先行実行物 `96187d0c01` はcore 482件合格、9件除外、終了0。同じ実行物で別途、固定した初回枠とBFT前版4件、隔離TB1の世代規則1件、旧市場移行1件が合格。親担当の記録 `c45f72f5f8` と一致する。下記の追加Rust差分をこの数字に含めない。

| 入口 | 変更 | 次の一括回帰・実証 |
|---|---|---|
| [TB1 Holder](audit-tb1-1221.md) | `dbe7b9942f` は隔離用の継続委任で過大な先頭入力を避け、再起動と再送で署名前の原資を照合する。支払操作を待たずに起動時の停止要求を記録する | 運転準備と記録のPython回帰21件合格。Rust試験と無人6世代・次世代準備は未実施 |
| [G14・Final](audit-g14-1221.md) | `f8cca91279` は選択先端の更新を待って重複応答を再照合する。GC2ではOriginalに対応する試行の消費を確認する | CLI・coreの回帰、再起動、同一有償Claimの4台Final照合 |
| [旧発行履歴](audit-mdc-input-1221.md) | `ebdc217cb2` は保存状態と独立再生の照合を追加し、同一候補の合流集合で支払原資が重なる場合を拒否する | 実履歴2系列と支払・未払の全原資、合流時の有効額、旧表切替を確認する。未採択の設定は維持 |
| [署名切替準備](audit-sig-profile-1221.md) | `494684899b` は親の全UTXOから対象出力を抽出する。保持件数と計測結果だけの読取を区別する | 署名移行準備のPython回帰45件合格。停止アーカイブ、実権利、復旧資格、全資産の照合を要する |
| モデル係数 | `6600b928e4` はop 227の `kernel-classes` で候補DAAの共通採用時に全件1.0を返す。CLIの一覧・投稿見積がこの値を読む。旧 `model-tier` と登録履歴の係数は歴史資料として保持。実効の配賦は従来どおり採用済みepochの `model-allocation` で判定する | 配賦検査のPython回帰12件合格。表示のRust回帰は `kernel_class_quote_uses_candidate_admission_and_preserves_old_reads` と `j1_user_journey_text_prompt_to_certified_text_result_on_the_panel_one_kernel_route` |

### 連続売買の速度条件

親担当の `96187d0c01` による上場オークションは全条件合格。連続売買は両群で9,600件を永続化、4,230約定、857取消、同じ出力を確認したが、64注文ごとの約定処理時間合計のp99が基準41,130 ns、最適化版45,206 nsで `faster_match` 不合格。注文単体や通信を含む確定時間には換算しない。

`3f1c39348f` はこの測定後の差分。公開照会の `reservations::continuous_depth` は従来どおり。CLOB内の検査用の価格別数量は読取時に生成し、注文の受理、取消、期限切れで破棄する。初回買い約定に同一金額の計算済み手数料を使い、部分約定後の追加徴収は元の累積差額を使う。両手数料方式、買い・売り、価格4種類、数量1〜32、過去出来高101種類の51,712組でPythonの算術比較が一致。比較ツールのPython回帰4件合格。性能改善の実測は未了。

次の統合版で `depth_after_partial_fills_restore_rejection_and_expiry_matches_both_fee_contracts`、`same_inputs_banded_auctions_and_sequential_clob`、`full_book_bulk_restore_matches_incremental_fifo_and_releases` を実行する。親担当が同じ版のcore試験実行物で `scripts/drills/compare_market_load.py BINARY NEW_DIR --contract continuous` を実行し、同じ判定条件と署名資料のdigestで比較する。旧結果と新結果を併記する。

公開設定、QF1、承認済みの閾値は変更していない。この監査側での公開送信、署名、配備、ノード運転、Cargo起動はない。

## 第4回監査　既存権利の照合と新規依頼の分離

12月21日12時03分 JST。親の統合点 `810b2abd74` に監査枝の `6a2ee36794` までが含まれる。親のMac実行物用の固定ソース `382ddda616` はそれより前。以下の追加Rust回帰をその実行結果に含めない。

| 対象 | 変更と確認範囲 | 統合時の確認 |
|---|---|---|
| [旧債務と確定Burn](audit-mdc-input-1221.md) | `d3ed332662` で選択点以降に進んだ市場時計と範囲外の原資を拒否。`5f0ee6fe14` で旧予約と発行時刻を判明している親の時計までに制限 | `mdc24_import_cannot_retire_debt_ahead_of_selected_carrier`、`mdc24_confirmed_credit_replays_each_slice_after_full_expiry`、`mdc24_cut_excludes_activity_after_selected_parent_even_if_totals_agree`。親の時計欠落時は原履歴との照合が残る |
| [既存モデルの決定](audit-g14-1221.md) | `36368038a2` で現委員未登録でも決定時の委員・署名を照合できる。新規提案・新規投票の要件は維持 | 委員が停止した状態で正規の採掘から同じClaimの4台Finalと決済までを実測する |
| [試験用入力と配布版](audit-legacy-1221.md) | `424dba4fca` で通常版の単発登録が隔離専用入力を鍵と候補の読取前に拒否。`b0df25bd90` でG14試験設定2件も配布検査で拒否 | `one_shot_close_requires_hex64_except_for_explicit_private_fixture` を通常版と試験版で実行し、最終配布の依存関係を再取得する |
| [旧固定値](audit-repin-1221.md) | 検出対象を維持し、公開genesisに依存しない試験入力等4ファイルを確認 | 454ファイルは未分類のため列挙検査は終了2。再生成する設定と保存する履歴を分ける |

監査枝 `c974a49a13` の Python 3.14 で外部接続・外部プロセス起動を禁止し、MAD2原本・連続性・配賦・採掘診断の5組、配布検査と初回枠を合わせて85件合格。先行の74件と配布4件を含む。ログは `Downloads/t12-audit-1221-cc50b70c2f/c974a49a13-integration/` に保管。既存算術検査の混合窓45,375時点、分割32,768組、旧債務558時点は一致。保存済み `linux-tree.txt` の2,496行を拡張後の配布検査で再確認した。実バイナリの検査は別途必要。

新規G14単独契約について、CLIのMiner・Panel起動から `paid_submission.rs` と `paid_hex64.rs` まで、旧Gate Cの承認を要求する分岐は確認されなかった。GC2/P2の責任と旧契約の照合は残す。CLIの静的調査から稼働中のworkerの挙動は判定していない。今回の監査で署名、送信、配備、サービス変更、Cargo起動は行っていない。

### 第4回監査の追加統合

`e6867d5687` までの変更を監査枝に統合した。前回の引継ぎ `422185c4d3` から変更されたRust 12ファイルは構文読取、全差分は空白検査に合格。追加分の型検査と実行試験は未了。

- [Job原資](audit-reservations-1221.md) の `4cf92ac0f7` で、固定Jobと追加JobのSupplier応答用UTXOの競合を選択したJobごとに検査する。再起動後の同一権限の保存済み予約も手数料候補から除外する。次回のremote回帰に `tb1_exposure::minimal_producer::template::tests` を含め、別端末の同時使用は実台帳で確認する。
- [Court回収](audit-reward-1221.md) の `510283c926` で、支払待ちの開示者と元の提出・登録・支払先を照合する。次回のcore回帰に `court_reveals_restore_the_first_commit_and_its_filing_across_reorg` と `producer_finder40_live_verdict_named_award_or_expiry_replays_once` を含める。複数人への配分や新契約の公開発効は未設定。

## 第5回監査　起動期の受付履歴とTB1・最小検証の継続運転

基点 `9a6665e34e`、監査枝の統合点 `db221f5aa6`。3担当の変更を取り込んだ。親枝 `e4f30a682e` との `git merge-tree` で競合なし。親枝の更新、重いCargo、ノード操作、署名・送信・配備はこの担当では行っていない。

- [停止DBでの初回Lead調査](audit-lead-history-1221.md) は `03f4cef5b8`、`72b35bf29a`、`3f97c43d27`。指定区間の受理、Rider、帰属不明、専用振替を区別する。停止DBでの実行・実データの4台比較・区間外の利用確認は未了。通常の有償EXECの報酬予約を代替しない。
- [TB1の巡回](audit-tb1-1221.md) は `00ced723d7`。早期受信後の自席処理を確保し、再送を保留中の後継鍵・ROLEと別入力の役務を分ける。実際の連続運転、再起動、期限内の受理は未確認。
- [最小検証の候補時計](audit-g14-1221.md) は `b09ff710fe`、`16e09d6bdc`。選択席の実開始時刻と応答期限を使い、候補のDAA、Blue、収録時計、取込世代と公開世代を確認する。標準G14の予備交代には発効変更なし。選択後の自動提出、係争、4台Finalは未確認。

Python 3.14の停止DB模擬試験16件と初回枠・TB1運転設定・監査28件が合格。変更Rust 11ファイルはrustfmt構文読取、差分は空白検査に合格。上記3文書の追加Rust回帰は親担当の次の一括試験に含める。型検査とRust試験の合否は未確定。QF1はREVIEW_HOLDを維持する。

## 第6回監査　復元時の照合、提出の検知と参加案内

基点 `752c85aa8a` から3担当と主担当の変更を監査枝 `3030d7ec4b` に統合した。親枝 `16ca53a05c` との `git merge-tree` で競合なし。親枝への取り込みと追加Rust試験は親担当の一括検証に残る。

- [有償提出](audit-authority-1221.md) の `530afb660e` で、常駐入力と運用者入力の両方の更新を監視する。片方が無更新でも別入力のG14・Finalを再読込する。次回は `ordinary_paid_install_is_visible_with_an_idle_resident_and_no_pool_change` と既存の同時更新試験を実行する。
- [市場とMDC](audit-mdc-input-1221.md) の `dcb02efe3f` で、隔離環境の連続売買の約定履歴とBurn算入元の決済記録を復元時に照合する。次回は `native_last_round_partial_fifo_restart_and_boundary_reorg` を含める。保存されていない注文入力の完全な再現と公開移行は未確認。
- [旧登録経路](audit-legacy-1221.md) の `9cd67285c8` で、CLI・SDK・閲覧画面から旧クラスの状態で現行の採掘認可を判断させる案内を除いた。既存の履歴は保持。次回は `registry_state_alone_never_promises_mining` 等を実行する。
- [Falcon登録](audit-sig-profile-1221.md) の `0ba1ab863c` で、起動・取込時に鍵の初期登録条件と緊急凍結の根拠を照合する。次回は `t12_restored_registry_binds_the_original_schedule_and_recovery_roster` と隔離版の復元・巻戻しを実行する。公開用の権利資料の接続とFenceは未完了。QF1はREVIEW_HOLDを維持する。

監査枝の閲覧画面40件、Python運用試験58件、Rust 28ファイルの構文読取、差分の空白検査、設計文書の静的検査が合格した。ログは `Downloads/t12-audit-1221-cc50b70c2f/3030d7ec4b-audit/`。この担当でのCargo起動・公開操作はない。

### 親担当の先行Mac版での測定

`382ddda616795dae1d48e13f21bfa137bdddf78b` の保存ログで対象Rust回帰499件合格、失敗0、通常実行で除外9件。別実行で固定資料5件と隔離世代1件が合格。市場負荷2種の比較判定も合格。4台の認証済み資料を要する `autonomous_t12_selected_preflight` の合格はこの記録から確認できない。

連続売買の64注文単位の約定処理時間のp99は基準版46,332 ns、最適化版30,409 ns。両者で保存操作9,600件、約定4,230件、取消成功857件。RSSは76,709,888 Bから79,593,472 Bへ増加した。公開確定時間や今回の監査差分の実行結果はこの測定に含まれない。

`Downloads/t12-audit-1221-cc50b70c2f/382ddda616/` 配下の比較資料を以下のSHA256で特定する。

| 資料 | SHA256 |
| --- | --- |
| `continuous/report.json` | `8474158acd9d6f986b1544d2d04fc5cdf8c5fdb2491f5c887641945876a74829` |
| `listing/report.json` | `94e0e23856be40418b3ac2c7958eb350cc7b6a1ec9c348a4789aa88554315166` |
