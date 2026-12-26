# 6分市場の実行・比較計画

[RFC-0016 §11.6](../rfc/0016-position-market-and-rewards.md#batch-performance)と[指示書](mainnet-market-optimization-codex.md)を適用。基点 `7c4b7c7ddd2ac8172ca257546fba7502de418a36`、先行実装 `9d5ade68d93c30545c37bd149706f56112a2c486`、統合 `4e1c296b24`、専用worktreeの `codex/mainnet-market-optimization`。署名境界、6分、手数料、PALW原期限を維持。未発効の隔離市場だけに新しい行を追加する。稼働中の旧市場とTB1には適用しない。

| 必須 | 通常入口・変更 | 保存・復元と検査 |
|---|---|---|
| 1 専用実行 | position-limit、position-cancel → EXEC_TX → moe3_order/batch | 選択枝のclock、OPEN、CANCEL、FILL、CLOSE。空回、停止、再編、auction-status |
| 2 差分集計 | 受付と取消で指値別に売買を加減 | 原本から再集計。欠落・過剰な索引は拒否。期限外分を除外 |
| 3 高速清算 | auction::Book → 単一価格 → 個人配分 | 全価格の独立計算とClearing全項目を比較。全同値、曲線境界、部分約定、端数 |
| 4 検証キャッシュ | 署名済み注文のP2PKHとFalcon検証 | 成功のみ。鍵・署名・対象・チェーン・規則・用途を照合。毎回の資産と権限検査、失効、再起動 |
| 5 予約集約 | 買付原資はUTXO、売却は所有POSITIONから控除 | 個別注文と所有者の通貨合計・市場別持分を照合。取消、競合、残余返却 |
| 6 DB一括 | native journal → 選択ブロックのWriteBatch | 差分・undo・root・UTXO。確定前中断、確定後再開、再適用 |
| 7 上限 | profile、注文枠、最悪時の返却・作業量・検証数 | 全市場の合計で受付前に判定。上限と1件超過、ローカルの有界キャッシュ |
| 8 同時負荷 | PALW単独・全価格併走・高速版併走 | 同一履歴のp95/p99、CPU、RSS、検証数、DB量、滞留・期限・PALW処理量を比較 |

## 測定前に固定する隔離試験条件

2026-12-20、Mac Studio M1 Max、10 CPU、32 GiB、Darwin 25.6 arm64、既存SSD、実空き12 GiB停止。Rust 1.93.0、coreテストopt-level=0、PALW 1スレッド、市場1スレッド、DB並列1。標準ノードの要件を変えない。隔離の開発検査用の候補値であり、公開閾値は標準ノードでの本試験前に別途採択する。

- seed 1220、120回連続、各回64注文、上限ちょうどと超過1件。単一市場と4市場同時締切を交互にし、3回に1回は4分の3を取り消す。最大512 tick、1ロット1原子、全市場の注文上限64、各市場4096ロット。全価格参照版は各tickで注文を走査。各条件で同じ価格列、所有者、時刻、署名反復を用い、毎回コールドから再検証する。
- PALWは本体のdecode_token_select_v2で1024候補からの選択を連続実行。計測中の1回当たりの期限を250 ms、処理量低下上限を20%とする。フルモデル推論とG14を含む実ノードの挙動は別試験とし、この測定から推定しない。
- 開発試験の受付・取消p99各5 ms、締切p99は1回の全市場合計100 ms以内かつ参照版より短いこと、DB反映p99は50 ms以内。RSS 512 MiB以下、平均CPUは合計2.5コア以内、DB論理書込は各回2 MiB以下。期限逸失・未処理持越し・会計差・不一致0件。実時間は合意判定に使用しない。
- 本番相当の署名全件、同時負荷中の4台のPruned IBD・Archival、復元・再編、旧DB、受賞・決済は別枠で観測する。未測定が残れば初回公開保留。

同一テスト実行物で3条件を別プロセスで実行。ML-DSAとSHA3、intrinsicsは両版ともopt-level=3。大量の署名準備と検証費を配布構成に近づけ、coreは既存の開発検査設定を保つ。全9,600件の市場操作ごとに個別の固定テストメッセージを署名し、2回の検証要求でコールドと反復を比較する。署名準備は計時外。測定専用の署名は送信しない。DB量は各回の個別結果、差分とfrontierの同期WriteBatchの論理bytes。CPUはプロセスuser＋system、RSSはプロセス最大値。単独条件は8秒、各併走は120回分。前版のノード・CLI・EVM型検査は9d5ade68d9で終了0（signedcheck.log、166.79秒）。

## 変更した通常経路と互換性

対象は隔離用の第4版設定。CLIとprivate nodeは同じJSONとそのSHA256を使う。[先行版の起動・注文手順](mainnet-initial-1220.md#運転者が確認する値)を引き継ぐ。市場有効時のparamsIdとscheduleIdに `palw/auction/6m/indexed/v2` を使用する。索引なしの試験用v1を途中で差し替えない。既存の公開profileでは新市場の発効は引き続き未設定。T12の共同作業箇所は特に template.rs、utxo_validation.rs、processor/palw.rs、params/identity.rs と手数料入力の認証を統合時に照合する。

1. 受付・取消で全市場の再構築を廃止。注文IDと変更対象の集計行を直接参照し、合意時計で回が変わったときに限り未決注文をグループ化する。空回の飛越は1回の時刻更新。
2. 同じtable 212の `MOE3/batch/v1/i/` 以下に全体件数、モデル別総数、価格別売買、所有者別の数量と持分、全市場の買付金額を格納。OPENから再集計して欠落・過剰・不一致を拒否。清算では注文原本に対応する価格別残高を照合し、失効・対象外分を除く。Bookの直列化は注文原本のみ。復元時に索引を作り直す。
3. 需要と供給が一定の区間ではプールの売却可能数量は価格について単調増加、購入可能数量は単調減少。端点の最大数量が正なら、同じ数量を維持できる曲線に近い端を二分探索する。0なら曲線に最も近い許可価格を取る。全候補を数量、利用者間数量、価格差、低い刻み順に比較する。独立参照版は全価格で原本を走査し、積の不等式から数量を求める。
4. ML-DSA-87の入力スクリプトと市場の支払人検査、Falcon-padded-512の通常支出で成功だけを共有。256スロット、完全一致、競合時は再検証。署名操作の計上は従来どおり。権限、期限、nonceや残高の判定はキャッシュから取得しない。
5. 買付は正規に消費された預託UTXO、売却は残高から即時控除したPOSITIONを使用。所有者の入金と返却を集計し、購入返金の出力は元注文IDごとに保つ。auction-statusで未決の所有者別金額と対象モデルの予約原子数を返す。
6. 差分はTransitionBuilderから既存の選択ブロックのWriteBatchへ流す。索引専用DBや後追い更新は設けない。RocksDB試験は4個の独立した一時DBに同じjournalを投入し、書込前の破棄、同期書込、再起動、巻戻し、再適用を照合。プロセス強制終了、P2P伝播、4ノードの独立計算はこの試験の対象外。
7. 隔離候補の注文1件に16 KiB、32キーを仮予約。64件なら差分1,048,576 B、作業領域1,114,112 B、価格探索20,672単位、受付・取消128検証枠。署名の実際の入力数・Massとnative書込予算の検査を維持。TX側の上限と予約枠が不足した設定を起動前に拒否。これらの論理見積りに本番の実測保証はない。
8. 以下の3条件での比較は市場関数とPALWのトークン選択関数を対象とする。全市場からの伝播・競合や有償推論スケジューラに対する影響は別に実測する。

## 再現手順

実装コミットを固定し、専用targetとcheckout外のログ領域を利用する。実行前に実空き、commit検査、差分なしを確認する。macOS arm64、Rust 1.93.0で実行。下記の `CORE_TEST` はこのcargo testが表示したテスト実行物のパス。`OUT` は新規の証跡ディレクトリ。署名とDBはテスト専用で公開送信しない。

```sh
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 RUST_MIN_STACK=67108864
export RUSTY_KASPA_EXPECTED_COMMIT=$(git rev-parse HEAD)
python3 utils/tests/build_commit.py --source . --build-script "$PROBE" --expected-commit "$RUSTY_KASPA_EXPECTED_COMMIT"
cargo test --locked --offline --config 'profile.test.package.kaspa-consensus-core.opt-level=0' --config 'profile.test.package.libcrux-ml-dsa.opt-level=3' --config 'profile.test.package.libcrux-sha3.opt-level=3' --config 'profile.test.package.libcrux-intrinsics.opt-level=3' -p kaspa-consensus-core --lib --features evm,private-integration-config -- palw_bond_budget_v1::preflight:: mldsa87_primitives:: palw_state_v2::moe3_award:: palw_model_market_v1::moe3:: pq_accounts::falcon:: palw_state_v2::moe3_order:: fork_id_v1::tests:: palw_gc2::minimal_activation_v1::tests:: config::ibd_checkpoint:: a_pruning_point_carriage_round_trip_completes_the_group rfc23s2_checkpoint_pruned_import audit_a_reorg_and_an_ibd live_fold_da_while_valid_survives_void_retire_and_ibd pruned_schedule native39_archival market_external_v1:: market_external_v2:: palw_state_v2::external_lock:: palw_state_v2::external_payout:: palw_state_v2::moe3_migration:: palw_tx_profile:: palw_state_v2::tests::model_benefits:: palw_kernel_route_v1:: --test-threads=1 --nocapture
python3 -B scripts/drills/compare_market_load.py "$CORE_TEST" "$OUT"
cargo test --offline --locked -p misaka-pq-auth --lib -- market_cache:: evm:: --test-threads=1
cargo check --locked --offline --config 'profile.dev.package.kaspa-consensus-core.opt-level=0' --config 'profile.dev.package.kaspa-consensus.opt-level=0' -p kaspad --bin misaka-rfc12-private-node -p misaka-cli --bin misaka -p kaspa-rpc-service -p kaspa-consensus -p kaspa-evm --lib --tests --features kaspad/private-integration-config,misaka-cli/paid-devnet,kaspa-consensus/evm
(cd scripts/drills/tests && python3 -B -m unittest -v test_fast_paid_restore test_gc2_rolling_genesis test_paid_mature_checkpoint test_paid_model_settlement test_paid_post_relay_resume test_paid_replay_publication_recovery test_pruned_retention_cycles test_moe3_ordinary_trade_readback test_compare_market_load test_paid_cycle_capacity test_measure_pruned_market_failure test_paid_end_reply)
(cd scripts/drills/tests && python3 -B -m unittest -v test_auction_four)
```

### 隔離4台での受入検査

通常の有償Devnetで同じgenesis、ROLE、GC2とその容量、発効規則を固定し、各プロセスの独立したDBと両RPCポートを記録する。TB1の既存会期の鍵、台帳、委任は移さない。独立の所有者2人から同一市場・同一回の売りと買い、別の取消対象を通常CLIで収録する。第4版のmarketは、上記の価格・数量・限度に加え `activation_daa` をreleaseと同じ値に、`max_step_ms` を対象の合意時計に合わせる。MDCなしは `mdc: null`。未採択値を既存網に設定しない。売りは既得のPOSITION、買いは使用可能な独立UTXOが必要。CLIは選択親で予約・反対注文・nonce・支払余力を再検査する。売り・買いの限界注文、取消、空回、再編前後について、元の注文ID、前後の残高、手数料と状態rootを保管する。

下記は正の約定があった1注文の読取例。4組のポートは各ノードのBorshとJSONを順に指定する。必要な場合は同一の `--common-role-release-v2`、`--tb1-generation-rules` も渡す。4台の同一選択枝・同期世代内で取得できなければ照合をやり直す。

```sh
python3 -B scripts/drills/auction_four.py --cli "$CLI" --order "$ORDER" --genesis "$GENESIS" --params "$PARAMS" \
  --paid-devnet-profile "$MANIFEST" "$MANIFEST_SHA" "$ECONOMICS" \
  --gc2-isolated-profile "$GC2" "$GC2_SHA" --gc2-capacity "$CAP" "$CAP_SHA" \
  --minimal-gc2-activation "$POLICY" "$POLICY_SHA" \
  --peer "$B1" "$J1" --peer "$B2" "$J2" --peer "$B3" "$J3" --peer "$B4" "$J4"
```

照会器は選択親・設定・P2P ID・取込世代、清算レシート、MOE3の8桁数量、在庫・保有・廃止・発行と実準備金を確認する。両側の取引、売却代金・返金のUTXOと未確定の責任は別途照合する。4台のJSONが一致しても決済済みprefixへの収録、G14、報酬成熟、実出力までは認定しない。MinimalGC2の既存隔離運転はArchival限定のため、Pruned取込の認証条件は別に満たす。

## 実測と合否

固定ソース `3cfba080aac0434a21afd1d5a734840e15344e81`。初回比較 `c2e6c67153` の後、CLIの署名前検査を選択状態の予約台帳につなぎ、RFC-0010の期限fixtureを修正して同一条件で再測定した。全価格を毎回再集計する参照実装と高速実装を同じテスト実行物に収録。実運転中の旧版ノードとの速度比ではない。

| 指標 | PALW選択単独 | 全価格参照版と併走 | 高速版と併走 |
|---|---:|---:|---:|
| 受付 p95 / p99、ms | 対象外 | 0.274084 / 0.286708 | 0.141708 / 0.149833 |
| 取消 p95 / p99、ms | 対象外 | 0.276667 / 0.286375 | 0.143042 / 0.149834 |
| 締切 p95 / p99、ms | 対象外 | 6.035125 / 6.077333 | 0.515333 / 0.545417 |
| 同期DB反映 p95 / p99、ms | 対象外 | 0.261667 / 0.271750 | 0.228125 / 0.249708 |
| PALW選択回数/秒 | 2,857.15 | 2,778.34 | 2,783.47 |
| 計測区間、秒 | 8.005 | 2.996 | 1.405 |
| CPU秒、プロセス全体 | 8.064 | 6.049 | 2.869 |
| ピークRSS、MiB | 72.84 | 85.38 | 87.59 |
| 暗号検証 / 再利用 | 0 / 0 | 19,200 / 0 | 9,600 / 9,600 |
| DB論理書込、合計 / 最大回、B | 0 | 820,992 / 12,147 | 820,992 / 12,147 |
| 未処理持越し / 選択の期限超過 | 0 / 0 | 0 / 0 | 0 / 0 |

[生の比較結果](../evidence/palw/mainnet-market-load-1220.json)。締切p99を91.03%短縮。高速版のPALW選択処理量は単独比2.58%低下。ピークRSSは参照版より2.22 MiB増えた。集計結果のdigestは一致し、開発用の事前基準をすべて満たした。3条件は同一Mac上の別プロセスで順次実行した。他作業のコンパイラも動作していた。小さな差の有意性や本番での低下率はこの単回測定から判断できない。

受付・取消の時間にはテストメッセージの署名検証とBook操作を含む。計測用の2回の検証要求は同一スレッドから直ちに繰り返すため、実網のヒット率は別に測る。各回の全注文の終端数を検査し、同期書込が終わってから次回を開始した。非同期キューの滞留、OSの物理書込量、実DBの圧縮、全量のML推論、4台の同時負荷は未測定。測定の120回は合意時刻を指定して再生しており、12時間連続実動の証跡には使わない。

### 回帰と未達

- 初回 `0521d77864` の測定コードは固定長配列とVecの連結で型不一致、終了101。スライスに統一し、`c2e6c67153` のcore 136件と署名3件、型検査は終了0。追加の旧経路検査は59件合格、1件失敗、1件未実施。RFC-0010で排他的な期限100に対応する格納値99を引数としていたfixtureを修正。保存処理と判定規則は維持。
- 固定ソースではcore 196件合格、失敗0、45.78秒（marketfinal.log）。除外指定の3件は署名準備、併走比較、旧台帳の移行。3件とも個別に実行し終了0。注文原本による復元、全価格照合、両署名による口座登録、再編、受賞・決済、チェックポイント・PrunedとArchivalの対象回帰を含む。初期5項目の別版の件数とは合算しない。
- [DAA 22933の4台の取得記録](../evidence/palw/testnet12-palw-market-precut-22933.json)と同じ3,106,829 B、SHA256 `0c21b5dc423e87d40b5297df2b3ebb8759d276e56ed66f900ace338c7b47281e` の保管用原本を使用。Qwenの旧名義10,000単位の移行、base 198単位・未決21件の保全、18件の差分の逆適用と再適用、root一致を確認した（migration22933.log）。旧DB全体の再起動試験は未実施。再現には `PALW_MARKET_CARRIAGE` を照合済みの原本に指定し、`"$CORE_TEST" --ignored --exact palw_state_v2::moe3_migration::tests::testnet12_existing_qwen_and_base_migration_journal --test-threads=1 --nocapture` を実行する。
- 署名ライブラリ3件、Pythonの回帰80件、private node、CLI、RPC、consensus、EVMとテストを含む型検査は終了0。[実行結果とログ指紋](../evidence/palw/mainnet-market-checks-1220.json)。4台の照会器の模擬応答3件は別に実行。公開署名、配備、Fence変更はいずれも行っていない。

### 判定を保留した項目

本番の数値採択、業務全体の最悪資源量、運転中のキャッシュ競合・キュー・CPUと実I/O、4台での清算・再編・起動中断・同期、既存DB本体、実モデルの併走を未達とする。Macの実空きは11:42に13,236,888 KiBで12 GiBの下限まで約639 MiB。先行版でcoreのrlib 557 MiBとrmeta 186 MiBを実測し、この2ファイルだけで残りの作業領域を超える。CLIリンク後にも低容量監視が作動した。今回の隔離ノードとCLIの新規リンク・運転はこの作業領域では未実施。テスト実行物は配布しない。MDCの数値、長期会計と誘因評価、独立原資からの終端可能な実需、Falconの移行・復旧台帳の課題は[初回公開計画](mainnet-initial-1220.md)で引き続き追跡する。

## 清算と支払の4台照合手順

基点 `078902c4a3`。この節は上記単件照会に全注文の再計算と入金確認を追加する。対象は隔離Devnetのv4、単一市場、無関係な注文・送金・内部購入を並行させない会期。全注文で元の受付期限を守る。初回の検査では支払行を特定するため、市場の先頭のmoveがこの清算になるようにし、他の報酬と同じ宛先・金額になるケースを避ける。別市場と同時締切の性能比較は別手順で行う。

- `f7c766d6b9` の `palw auction-status --round --order ID --order ID` は同じ認証済みstateの時計、全要求行、予約と清算を返す。重複ID、空集合、profileの注文上限超過は拒否。MDC試験会計は一回だけ復元する。
- `cbe80f4d09` から `selected` は状態のブロック、`committedBy` はそれを認証した子ヘッダー。op 243はピン留めした子の選択親を復元し、getMoe3Positionは照会時のsinkを要求する。先にsinkで残高を読み、次の子を待ち、`--commitment-block` にその子を渡して同じ状態を検査する。ヘッダー指定だけでは選択枝所属を保証しない。照会器は4つの異なるP2P ID、選択枝、親子関係、取込世代、paramsId、rootを照合する。注文署名前にもヘッダーが認証した親と現時点のnonceを照合する。指値では残高とプールの更新にも追従し、更新を認証できるまで保留する。
- `b0e01f31ca` から `--verify-payments` は過去の清算行から、買いの返金と所有者別売却代金のキューキーを導出する。1ブロックの先頭8件、宛先、金額、Coinbase出力の重複度、受理ブロックと消費後のキュー、op 246の未使用出力を照合する。発行者分は手数料と資産保存まで検査する。発行者・寄与者・改善プールへの実分配、外部出金、使用後の追跡は含まない。

次は各注文が未決の間、清算後、支払受理後の順に実行する。各出力の終了0を確認してから次に進む。実行ごとに未使用の保存先を指定する。追加の注文はすべて同じ引数列に加える。取消済み注文は別に単件照会する。ここで使うファイル・ポートはすべて隔離会期のものに限る。

```sh
observe_market_round() {
  python3 -B scripts/drills/auction_four.py --cli "$CLI" --genesis "$GENESIS" --params "$PARAMS" \
    --paid-devnet-profile "$MANIFEST" "$MANIFEST_SHA" "$ECONOMICS" \
    --gc2-isolated-profile "$GC2" "$GC2_SHA" --gc2-capacity "$CAP" "$CAP_SHA" \
    --minimal-gc2-activation "$POLICY" "$POLICY_SHA" \
    --peer "$B1" "$J1" --peer "$B2" "$J2" --peer "$B3" "$J3" --peer "$B4" "$J4" \
    --order "$BUY" --order "$SELL" "$@"
}
observe_market_round --capture-open > "$RUN/open.json"
observe_market_round --verify-close "$RUN/open.json" > "$RUN/closed.json"
observe_market_round --verify-payments "$RUN/open.json" "$RUN/closed.json" > "$RUN/payments.json"
```

締切前の全注文、元の予約とプールからBorshの順序で入力を再構成する。全価格で成立可能数量、実準備金、所有者按分・端数を独立計算し、注文別の約定と返却、所有者別の代金、手数料とBurn、在庫・持分、入力と配分のハッシュを照合する。締切後の観測までに期限を過ぎて適格性を特定できない場合は判定を保留する。入金照合は受理後かつ出力の使用前に行う。対象の選択枝が外れた場合、保留された結果を引き継いで合格としない。再編後の選択状態で採取し直す。上記は実施手順であり、4台での実測は未達。

<a id="round-checks"></a>
## 読取拡張後の再検査

固定版は `040bba0cd117a6a0d4ae41ecfa663ec15399dd7a`。coreの変更は `f7c766d6b96f6b2219f239c56be07e541798d470` まで。以降の差分をCLI、Python、PLANSに限定したことを確認した。TB1との共同変更がある先行版と合わせる際は、特に `misaka/apps/cli/src/main.rs`、`palw_position.rs`、`paid_submission`、`paid_hex64.rs` を照合する。この追加分の合意、DB行、RPC wireに変更なし。CLIのJSONでは、旧候補の `selected` の意味を親状態のブロックに修正したため、照会器も同時に更新する。

| 検査 | 実測と判定 |
|---|---|
| core | 上記の同じcargo testでリンク後に実空き監視が作動しSIGINT（子終了−2）。生成済みの実行物をcodesignで検査後、同じフィルタと引数を直接指定して196件合格、失敗0、除外3、45.42秒。SHA256 `40f2491174489e197089738cf7e77ca2887f7d172ebd34d6a83e167010e83d61`。Cargoの終了0とは区別する |
| 除外3件 | 同じ実行物でDAA 22933の旧台帳移行1件、署名準備、同時負荷の単独・参照・高速3条件を個別実行し全て終了0。保管した既存carriage原本のSHA256も再照合 |
| 6分清算 | [Rustの実測行](../../scripts/drills/tests/auction_round_native.json)を直接保存。359,999 msの未決2件から360,000 msの約定1ロット。価格9,500、買いの預託20,000、返却10,000、売りの受取9,025、Burn 975、発行者0 sompi。購入1ロットと売却1ロット、実準備金不変。別計算の入力・約定・受領ハッシュが全て一致 |
| Python | 157件合格。4台のRPC、キュー、Coinbase出力、未使用残高の応答は模擬。4台同一の改変、先端・同期世代の変更、選択枝の交代、上限8件をまたぐ9件のキュー、同額の別返金、二重出力、再受理、消費済み行の再出現を含む |
| 署名前の後続Job上限 | 実装ファイルを単独でRust試験し2件合格。CLIの署名・送信・復元の全経路は型検査まで。ユーザー指定の合計上限はmanifestの各枠の総和から求める |
| 型検査 | 上記cargo checkを固定版で実行。ノード、CLI、RPC、consensus、EVM、各試験の型検査は警告あり、終了0、154.75秒 |

[検査記録](../evidence/palw/mainnet-round-checks-1220.json)と[同一機材の再測定](../evidence/palw/mainnet-round-load-1220.json)。前回と同じ9,600件の署名原本のSHA256、入力、120回の集計、合格条件を確認した。再測定は上記比較器のrunとevaluateを直接使用し、ビルド元と検査中のcheckoutを区別した。清算p99は5.811875 → 0.477000 ms、91.79%短縮。PALWトークン選択は単独2,950.88回/秒、参照併走2,868.63回/秒、高速併走2,866.33回/秒。単独比2.87%低下。高速版のRSSは87.77 MiB、参照版85.59 MiB。締切超過・持越し0件、出力digest一致。実モデル推論、有償Job、4ノードの同時負荷は含まない。

再現には上記のcore試験、型検査、旧台帳検査、比較器を使用し、次を追加する。OUTはcheckout外の空ディレクトリ。単体の算術検査は製品のソースを直接参照する。

```sh
printf '#[path = "%s"]\nmod limits;\n' "$PWD/misaka/apps/cli/src/paid_submission/follow_on_limits.rs" > "$OUT/test_limits.rs"
rustc +1.93.0 --edition 2024 --test "$OUT/test_limits.rs" -o "$OUT/test_limits"
"$OUT/test_limits" --test-threads=1
(cd scripts/drills/tests && python3 -B -m unittest -v test_fast_paid_restore test_gc2_rolling_genesis test_paid_mature_checkpoint test_paid_model_settlement test_paid_post_relay_resume test_paid_replay_publication_recovery test_pruned_retention_cycles test_moe3_ordinary_trade_readback test_compare_market_load test_paid_cycle_capacity test_measure_pruned_market_failure test_paid_end_reply test_auction_four test_auction_round test_auction_payments test_paid_autonomous_four)
python3 -B docs/maintenance/check_design_docs.py
```

実空きは検査前13,128,592 KiB。自身のRocksDBビルドの3ディレクトリで.a内とバイト一致した未使用の単体.oを整理し、前回の試験実行物はSHA256一致を確認して圧縮保管、13,676,116 KiBに回復。中断した非増分ビルドの未使用オブジェクト17件はリンク・署名確認後に整理し、13,315,268 → 13,838,508 KiB。各対象とlsof確認はcheckout外のcleanup.logで管理。再測定後は13,641,240 KiB、12 GiB下限まで約1.01 GiB。ノードとCLIの同時保管、実DBの起動・4台運転を実証できる作業領域を確保できていない。公開設定、鍵、DB、配備、Fenceに変更なし。

<a id="mdc-rolling"></a>
## 成熟Burnと30日発行窓を長期間保つ隔離試験

実装は `4cb13cbe74eca8f9ee0c9d078967f4147f46e0bf`。第4版のMDCは累計1〜4,096件を再生する短期用であり、記録上限を超えると新たな決済を進められない。第5版は専用の新規paid Devnet向け。既存の第4版や公開履歴の途中で置き換えない。Mainnetの起算時点、既存発行・債務の持越し、報酬単価と経済条件は未採択。試験版は従来の仕事・担保・発行原資の上限を保ち、未消化の追加枠を別の支払権に変換しない。

1. 先行手順の `--minimal-gc2-activation FILE SHA256` に渡す外側の `version` を5、`market.mdc.max_events` を0にする。内側の `release` は第2版か第3版を維持。0は第4版で無効だった識別値。第5版ではMDC必須。署名・発効前に元のMinimalGC2、provisional TXと市場の発効DAA、genesis、SHA256、paramsIdとscheduleIdを全台で照合する。両IDには `palw/mdc24/rolling/v1` を追加した。第4版の符号化とIDは維持。公開preset、RPC wire、外部の注文形式を変更していない。
2. 64注文の場合は従来の上限の内側で作業領域1,638,400 Bとカウンタ4,096 B、差分1,441,792 B、変更キー2,328、探索25,672回と検証128件をあらかじめ照合する。TX側の許容量に収まらない候補は設定時に拒否。未成熟Burnと未決注文の合計は256以下。全市場で1つの枠を使い、足りない場合は新規受付を止め、保護と成熟を待つ。既予約は取消・清算できる。
3. 選択枝の6分清算で実際に記帳した売買Burn以外は加算しない。全市場で共有する端数を保持し、同じ清算回で同じ原DAAの明細をまとめて処理する。保護済み祖先のDAA未満かつ指定成熟差以上が必要。最終計上回を過ぎた明細だけが対象。時刻だけでは認証も成熟も進まない。
4. kernel table 212の `MOE3/batch/v2/mdc/` 配下で世代と端数をhead、発行時刻別の前後累計をtime、原資別の累計位置をsource、基本分と世代別消費をsplitに保存。予約と発行が同時の契約に限定する。30日前以下の最終累計を引き、時計飛越時も1回の更新で古い時刻を最大4件整理する。過去の受賞明細・清算記録は保持するためDB全量が一定になるわけではない。復元時には時刻ごとの連続性、元の受賞行・Work・予約・受取人、消費額、計上・未計上の清算と総額を検査する。履歴の検査は件数に比例する。
5. 最初の対象売買で、先行手順の `--capture-open` と `--verify-close` の結果を保存する。締切後で未成熟の状態を確保し、次の対象売買を行わずに `--verify-credit OPEN.json CLOSED.json` を同じCLI、全注文ID、4組のポート、設定・pinで実行する。最初の計上前後、翌120合意秒以降、720期経過後に再取得する。観測中に再編・同期世代変更があれば選択枝から再取得する。対象の初期Creditと端数がゼロで、対象Burnが1件だけの会計比較。保護条件を独立に再計算するものではなく、各ノードが受理した枝とヘッダーに依拠する。実際の受取出力は引き続き `--verify-payments` で別途検査する。

### 第5版の実測と引継ぎ

[回帰結果とログ指紋](../evidence/palw/mainnet-rolling-checks-1220.json)と[同一機材の再測定](../evidence/palw/mainnet-rolling-load-1220.json)。ソースは上記Rust版に対し、`43a3b7d631` と `df5579fc6a` で照会器とテストのみを追加。対象ホストは前回と同じMac Studio。実行前にcheckoutがcleanであることとbuild.rsの40桁commitを照合。前回のcore試験実行物を使用者なし・SHA256一致を確認して個別に圧縮保管し、実空き13,542,972 → 13,853,700 KiB。生成物の識別子はcheckout外のcleanup.logに記録。実空き12 GiB下限は変更していない。

| 試験 | 実測 |
|---|---|
| 上記のcore検査 | 201件合格、失敗0、除外3、158.24秒。除外した移行1件と負荷準備・測定2件も同じ実行物で別途実行し終了0。DAA 22933の既存台帳からQwen 10,000、base 198、未決21件と18差分の復元。旧版の清算JSONが全項目一致 |
| MDC-24 | 合意時計60日分の43,201時点を全履歴実装と比較。最大721世代、5倍、時刻飛越、期限失効、破損を検査。4,200件の発行、同時刻合算・左端除外・逆適用・再適用、別試験で4,352件のBurn明細と受付余力の回復。これらはローカル生成データであり実受賞件数に含めない |
| 清算・再起動 | 第4版と第5版の通常状態遷移で予約・取消・締切・成熟を比較。独立した一時RocksDB 4個で清算までのjournalを再オープン。成熟後の差分はメモリ上で直列化し逆適用・再適用 |
| 型検査と照会器 | 同じprivate node、CLI、RPC、consensus、EVMと各テストの型検査は終了0。Python初回は既存のMockが未指定モードを真として扱い2件エラー。明示選択に修正して4台不一致試験も追加し、再実行164件合格。4台のRPCは模擬 |
| 同時負荷 | 同一SHA256の署名9,600件、120回。参照版→高速版のp99は受付0.296→0.153 ms、取消0.299→0.150 ms、清算6.180→0.628 ms（89.84%短縮）、DB同期0.352→0.416 ms。高速版の最大RSS 88.41 MiB。出力digestと論理総量820,992 Bが一致、期限超過・持越し0。PALW選択処理は単独2,771.58回/秒と高速版併走2,784.79回/秒。他のコンパイラの稼働あり。差を本番の向上率と解釈しない |

再現には上記のcore検査・型検査と `compare_market_load.py`、保存原本を指定した移行検査を使う。Python検査には次の対象を使用した。

```sh
(cd scripts/drills/tests && python3 -B -m unittest -v test_fast_paid_restore test_gc2_rolling_genesis test_paid_mature_checkpoint test_paid_model_settlement test_paid_post_relay_resume test_paid_replay_publication_recovery test_pruned_retention_cycles test_moe3_ordinary_trade_readback test_compare_market_load test_paid_cycle_capacity test_measure_pruned_market_failure test_paid_end_reply test_auction_four test_auction_round test_auction_payments test_paid_autonomous_four test_auction_mdc)
```

開発用の性能基準は全項目合格。市場の部品比較にはMDCの長期台帳や実モデルの推論を含めていない。実際の有償Job・4ノード・Pruned IBD同時負荷は未実証。MDC経済試算の外部価格連動、収録遅延、再編の正の差が残り、公開の数値採択は保留。公開Testnet配備・Fence発効なし。
