# PALW試験の判定範囲

基準コミットは `7461628a6`。節ごとの正本・実装・テスト対応は[現行20 RFC/ADRの対照表](../../docs/devnet/palw-testnet-spec-audit.md)を参照。この表は、スクリプトやfixtureを実行したとき、どの観測までを根拠にできるかを示す。公開testnetの実行結果は別途、同じ候補バイナリと実IDで記録する。

|現行RFC / ADR|実装と試験入口|確認できる範囲と公開実測に必要な証跡|
|---|---|---|
|01・07・17 モデル・権限|[MAD2登録試験](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs)、[登録モデルQF1試験](../../consensus/src/pipeline/virtual_processor/tests/mad2_registered_qf1.rs)、[BMR1](../../consensus/core/src/palw_state_v2/bmr1.rs)|テストの登録・burn結果はfixture内。testnetは対象モデル・artifact・selected parent、genesis定義または署名済みMAD2決定、現状態を確認。追加モデルの未認可は実行待ち。|
|02・03・05 モデル実行|[A16 conformance](../../misaka/palw/tir/conformance/tests/a16.rs)、[HF onboarding](../../tests/hf-onboarding/summarize.py)|整数経路の適合と、隔離genesisの登録再生を個別に評価。登録・ローカル出力から本番用ClaimやQF1の公開有効化を推定しない。公開実行では採用済みdescriptor、job、モデル、実行時readoutを結ぶ。|
|12・13・14 配分・資本|[通常8Kターン](paid_ordinary_work.py)、[回帰](tests/test_paid_ordinary_work.py)、[producer verdict](../../consensus/core/src/palw_producer_v2.rs)、[モデル配分](../../consensus/core/src/palw_bond_budget_v1/allocation_v3.rs)|補助ターンの開始可否を観測。native拒否、同一tipの配分、次epoch、bondを記録。旧produced数の単純比較、3/7・5席・7席、特定DAA通過を公開合格の代用にしない。ロール時の新配分と実Claim受理を再読。MWA1提案値は公開判定に含めない。|
|04・06・08・09・10・11 ClaimとFinal|[TB1入口](tb1_ready_peers.py)、[terminal試験](../../consensus/src/pipeline/virtual_processor/tests/qf1_terminal_records.rs)、[G14一席](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs)、[Court](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)|TB1 holder・dealerの閾値とG14の選出一席は別の役務。Original、選出席の完全再実行、資料可用性、Court、Finalを同一claimで結ぶ。Court 21/21は容量の観測。旧claimのGate C読取りは原契約の責任処理専用。|
|04・15・16 Ticket・DAG・報酬|[試験決済照合](check_moe3_award.py)、[有償証跡統合](collect_paid_launch_evidence.py)、[リンク回帰](tests/test_paid_award_evidence.py)、[一回決済試験](../../consensus/core/src/palw_state_v2/tests/settlement_once_v1.rs)|fast有償試験は隔離3台。公開は同一claim・Finalのwork/attempt、正規Ticket、受理block、消費・決済記録を4実ノードで追跡。rewardの各脚をsompiで再計算し、POSITIONのatoms、丸め、在庫・供給を照合する。|
|16 POSITION・移行|[注文](../../consensus/core/src/palw_state_v2/moe3_order.rs)、[移行](../../consensus/core/src/palw_state_v2/moe3_migration.rs)、[会計](check_moe3_award.py)|awardの自動購入とは別に、正規アカウントの買い・売り各注文、約定ID、価格、数量、手数料、前後残高を確認。過去MOE2のseed・保留注文・移行償還は履歴保全用。|
|18・19・20 再起動・同期|[候補台帳とrestart](palw_checkpoint_candidate.sh)、[隔離reorg/IBD](palw_isolated_peer_history.py)、[4ノードpin](palw_fleet_pin.py)、[pin回帰](tests/test_palw_fleet_pin.py)|同一selected block・親・state commitment、genesis・schedule・paramsを比較。実分岐コピーでの再選択、空ディレクトリからのIBD、停止再開後の一致を区別。単なるDAA一致・RPC稼働は合格にならない。|

## 互換資料と隔離プロファイル

* [有償checkpoint](paid_mature_checkpoint.py)は古いprofile未記載の署名条件をv9として照合する。新規有償ジョブは短窓fastを既定にし、明示したprofileと既存checkpoint・ジョブの整合を確認する。旧v9の長窓成熟を新規の公開条件に使わない。
* [有償証跡の統合](collect_paid_launch_evidence.py)の旧v9用Gate C lot・旧市場seed再生は、過去の台帳に含まれる実債務の検査。fast用検査は現行G14・MOE3を使う。隔離3台の署名・実行・決済証跡から公開4ノードの経済実証を完了扱いしない。
* [G14旧ドリル](g14_tnode_slice.py)のT18、[旧モデル審査シミュレータ](../sim/misaka-palw-rfc0017-eligibility-sim.py)、[旧登録テスト](../../tests/hf-onboarding/summarize.py)のL0–L4は、各歴史的fixture・設定での検査。公開G14の正常経路、モデル審査制度、BFT認可、旧receipt抽選の採用根拠から除外する。
* [旧receipt支払観測試験](tests/test_protected_receipt_payout.py)は既発行権利と決済を保全する。正規FOW1 Ticketの新規当選には対応するFinal、Ticket、block、消費の実記録を要する。

## CI・シェルとfixtureの接続

|入口|判定の対象|
|---|---|
|[GitHub CI](../../.github/workflows/ci.yaml)のno-compiler job → [fast / palw-boundaries](../ci-gates.sh)|productionのDAG参照とepoch/receiptの履歴writerを検査。通常ターンのnative拒否・配分、短窓genesisと既存checkpoint、報酬丸めと権利の対応、GC中の資料、4者のpin、実分岐からの復旧について、drillsのPython回帰を実行する。公開ノードの実運転とは別に記録する。|
|[mergeset検査](../ci/check-palw-mergeset-access.py)・[自己試験](../ci/test_check_palw_mergeset_access.py)|明示的なcrate/module内側のtest属性を読む。外付けの旧receipt試験がDAGの生データを読む場合とproductionからの読み取りを区別。ファイル名で除外しない。|
|[旧Studio](misaka-studio-economy-e2e.sh)・[旧Studio分岐](misaka-studio-economy-reorg.sh)・[旧マーケット](misaka-palw-model-market-devnet-e2e.sh)|隔離devnetの旧受付・独立receipt支払い、旧市場と履歴分岐の試験。PASSに対象を表示する。現在の経済経路では同じFinalのTicket、MOE3の報酬と実購入・実売却の記録を照合する。|
|[registry](misaka-palw-model-registry-devnet-drill.sh)・[Final](misaka-palw-model-registry-devnet-finals.sh)・[障害復帰](misaka-palw-model-registry-devnet-faults.sh)|旧genesisの席数とprobationを再現する隔離試験。旧ルールへの到達を保持する。現行のMAD2認可やG14一席の公開受付は、規範表に記載した別の入口で検査する。|
|[arming証跡生成](../release/gen_t12_17000_records.py)・[旧ドリルの固定入力](profiles/tfo3)|履歴上の有効化記録と既存fixtureを当時の規則で再現する。旧heightやnumeric gateを現行公開合格に引き継がない。|

今回の実行範囲はローカルのPython回帰、CIのPALW境界・workflow parity・toolchain pin、変更シェルの構文検査。旧有償シェルのフル再走、Rustビルド、GitHub Actions上の全OS、実testnetの経済経路はこの検査の対象外。

## 全追跡ファイルから非Rust試験・設定を探す

[非Rustファイル索引](../../docs/maintenance/index_nonrust_files.py)はGitのindexを読み、各ファイルのパス、探索用の分類、今回実査した判定範囲をTSVで出力する。Rustは[Rust試験宣言索引](../../docs/maintenance/index_test_conditions.py)、Markdownは[Markdown対応表](../../docs/maintenance/markdown-inventory.md)に委ねる。それ以外はファイル名、拡張子、ディレクトリで除外しない。CIの設定、シェル、実行可能ファイル、バイナリfixture、同梱データ、evidence内の版別コピーも各1行で取得できる。

```sh
python3 docs/maintenance/index_nonrust_files.py > /tmp/palw-nonrust-files.tsv
python3 docs/maintenance/index_nonrust_files.py --summary
```

基準 `a36c4b13c` に索引スクリプト自身を加えた追跡状態で、5,287ファイルのパス一致と重複のないことをGit一覧で照合した。内訳はテスト・fixture・vector区画1,997、evidence区画1,185、その他追跡1,170、設定・データ候補588、ツール・入力244、同梱依存76、CI 27。探索用の分類にはディレクトリ名を用いるので、区画の件数をテストケース数や採択数として使わない。

`review_scope` の付いた30件は本表の調査で個別に確認したファイル。fast-ciはCIの検査内容、private-paid-profilesは隔離試験の受付とprofile、award-and-retentionは支払と保持、four-peer-pin-and-isolated-recoveryは4者の状態比較と隔離での復旧、historical-fixtureは旧契約や旧判定の適用範囲を示す。いずれもその範囲に限った実査で、各ファイル全体や全featureの監査とは別に扱う。残る5,257件の `index-only` は追跡を確認した項目で、現行仕様への採否や試験の成否は未確認。個別の実行結果は上表および候補の試験ログで確認する。

### testnet-12 での受賞後の POSITION 残高照合

通常注文の入口は `misaka palw position-buy` と `misaka palw position-sell`。受賞した Miner の残高を取引する場合は同じ bond を `--bond` に指定し、その payout の鍵で署名する。bond 指定を省略すると署名者の wallet 残高を取引する。

購入前・購入後・売却後の各 selected 状態をコミットした child について、4 ノードの `palw_fleet_pin.py` と対応する carriage を保存する。各 carriage で次を実行する。

```sh
tb1-ready-fixture --read-t12-position - testnet-12 "$carriage" "$selected_parent" "$parent_state_root" \
  "$child_palw_commitment" "$award_claim" "$award_attempt" "$trading_payout_payload"
```

出力の `rewardAtoms` は元の受賞額、`bondAtoms` と `walletAtoms` は照合時点での独立した残高。注文の txid と受理ブロック、同じ市場を動かした他の取引、購入時の資金入力・お釣り、売却時の支払先への実送金を合わせて記録する。これにより予約や注文送信だけのケースを約定と区別できる。数量は atoms、cash は sompi で比較し、売買それぞれで inventory・holders・retired の和と issued の一致を確認する。

公開SmolLM2の同一系列の証跡は `t12_smol_order_series.py --help` の4ノード読取入口で収集する。Finalの直後のchildと、売却受理後の状態をコミットするchildを指定する。買い・売りには受賞したbondを指定した注文のtxidとsource blockを使用する。この検査は各注文のsourceが受理ブロックの選択親であるケースに対応する。受賞時の配分と注文の受理を確認し、約定の資産差分、手数料、売却手取りの実送金は上記の前後照合で別途確認する。
