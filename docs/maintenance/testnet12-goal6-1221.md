# Testnet12 担当6　市場とAccountの統合試験計画（12月21日）

専用枝 `codex/t12-1221-6`、次回共通基点 `6ba440861628b9420ab12abfb0170c57a97ae126`。
既存の `eccf39b14a` と `9b8e58537b` を継承した。第1候補 `d153a6f22a` は変更対象外。
市場差分 `0047ee711e`、Account差分 `254cccf1c4`。`5db30e146d` で残高観測と移行巻戻しの回帰を補強した。
担当1は統合後の固定commit、features、対象OS、成果物のSHA256、試験名・件数・終了コードを共有記録にひも付ける。
以下のRust・実動・性能試験は未実行。公開発効・公開実証はともに未達。

### 統合時に含める追加差分

| commit | 対象と回帰 |
|---|---|
| `2272ac2f2e` | CLOB計画を適用する際の売買方向の変数を修正。先行の `0047ee711e` と一緒に取り込むこと。 |
| `1e2c87b261` | 連続板のlisting_statusで当該モデルの価格別集計を再利用。受理・部分約定・取消・復元・期限切れ後の全価格段とbestBid/AskをFIFO原本に突合。存在しない価格段、数量矛盾、交差板を拒否。 |
| `8554f61415` | virtual_processorのEVM候補作成で選択親のPqExecutionAuthorityを再使用。切替・登録取消・鍵世代更新・期限切れで候補を除外。読取不能はテンプレート作成を停止。受理時も再審査。 |
| `a844562760` | 隔離4台のCLIで既存のSLH検証gas、登録・支出境界、復旧席数を照合。重複設定や真偽値と数値の混同を拒否。WASMに2^53超のnonce、JSON精度欠落、重複項目、128 bit超のgas総額を追加。 |
| `cb2cceea23` | 隔離native移行台帳のwrite_checkpointとrestore_checkpoint。受理順に保存した収録点と本文digestを、独立した選択履歴、元署名、基準・選択UTXO、権利照会で再検証。二件の順序逆転、切詰め、余剰、改変、誤枝、署名不一致、読取不能を拒否。 |
| `b6da188ade` | `wallet falcon call --owner OWNER --manifest INPUT --quote-only` は選択状態を照合し最大引落額と検証量をJSON表示。`--secret` と `--submit` の併用をそれぞれ拒否する。 |
| `7eb4a826b6` | 隔離v6の市場集計RPCをCLIと4台観測に接続。認証済み親の時計と選択先端の照合を追加。 |

## 市場の経路と期待結果

RFC-0016 §11.1–11.8、ADR-0016。対象は隔離paid devnetのlisting-clob-v1（v6）。
既存の `common_admission` の登録・BFT YESに伴う市場初期化から `venue::opened` が選択ブロックをNEWへ記録し、
`batch::advance` で同じcarrierの合意時計に結び付ける。市場行欠落・空のブロックID・二重開設を拒否する。
ローカル時刻や再起動時刻では開始しない。次回公開に既存市場を含める場合の起算・旧注文処理は決定待ち。

| 対象と試験名 | 固定入力と照合箇所 |
|---|---|
| 時計 `every_boundary_jump_restart_and_missing_draw` | 開設時刻から各回900,000 ms、0〜39回。各回開始、取消停止600,000、初回抽選750,000、回末の直前・同時・直後（±1 ms）と複数回飛越を比較。隔離v6は最初の乱数欠落で受付停止。後続slotの偽締切や欠落を復元時にも拒否する。 |
| 境界 `native_last_round_partial_fifo_restart_and_boundary_reorg` | 36,000,000 msで第40回を一度だけ決済し、未約定を解放してから連続板へ移る。旧periodの注文と取消を再利用できない。新periodの約定、取消、期限切れを確認。直前までundoし再適用してroot、時刻、順位、残高、nonce、支払待ちを照合。BMR1廃止時は旧市場記録で予約だけ戻し、プールを復活させない。 |
| FIFO `full_book_bulk_restore_matches_incremental_fifo_and_releases`、`capped_fifo_prevents_self_trade_and_keeps_partial_priority` | 同値・逆順IDのmakerを保存順から復元。最良価格、受付順位、部分約定の残順位、自家約定防止を照合。8枠使用時に9件目の未約定を拒否し、残枠を消費しない即時約定を許す。対向上限超過・nonce再使用は部分変更なし。previewと適用の同じmaker走査を比較。 |
| 資産 `all_markets_reserve_before_admission`、`cross_market_and_cancel_do_not_net_unsettled_income` | 売り全量のPOSITION、買い上限額を事前拘束。別市場、取消、差替、同一原資の再利用、未決済収入の先取りを試す。選択親ごとに注文、残量、価格段、所有者別予約、支払先、手数料、実消却額を突合。観測した一意のwallet残高と売り拘束量の和はholderAtoms以下。 |
| 復元・実動（担当1） | 同じ入力を4台へ与え、境界前後のDB中断・restart・reorg・Pruned/Archival IBDで選択ブロック、root、板、順位、予約、約定、支払とreceiptを比較。欠落・重複・期限切れ・索引破損を拒否。再実行による二重支払なし。 |

隔離v6ではCLIとRPCを同じ版に揃える。`getPalwFenceSchedule` の `view=moe3-listing-v1` と
`key=TIP/MODEL` で選択先端の仮の市場集計を読む。個別注文や未署名の注文内容は問い合わせない。
`listing_read_requires_only_tip_and_market` は余分なキー・ゼロIDを拒否する。
CLIはPOSITIONの親とroot、paramsId、DAA、開設点、上場回を照合し、認証済み親から再計算した取消停止・受付終了・期限・連続板移行に反する場合は署名前に停止する。
親と先端が異なる回を指すときは後続ヘッダーで新しい回が確認できるまで待つ。未対応RPCでも停止する。選択先端の応答で合意検証を代替しない。
4台観測は各先端の集計と、直後の子ヘッダーから再取得した同じ状態の集計を比較する。
`test_named_orders_and_market_use_identical_witness` と `test_selected_market_must_match_the_committing_child` が対象。
旧記録の再読込には当時の仮の応答を要求しない。

両段階とも `batch::close` / `venue::continuous::execute` → CLOSE receipt → `mdc::enqueue(builder,trial,daa,id,burn)`。
同一journalで実消却済み分を渡す。HEIGHT、leg=0の一意性、保護prefixと成熟後の会計は担当5。発行会計の変更なし。

### §11.6の8項目

| 項目 | 既存経路と今回の確認点 |
|---|---|
| 1 ネイティブ実行 | batch、venue、independentの期限処理・空回と市場別処理。並列度を変え `fifo_and_rejection_match_serial_across_uneven_shards` で逐次結果と比較。 |
| 2 価格索引 | 予約・価格別数量・RANKを差分更新。締切前のverify_levelsと復元時の原本再構築で照合。 |
| 3 清算・連続板 | `same_inputs_banded_auctions_and_sequential_clob` で上場時は全価格、連続時は逐次参照板と個別丸め・会計差分まで照合。 |
| 4 検証キャッシュ | market_cache、ML-DSA-87、Falconの成功時再利用を温冷両方で比較。鍵・ドメイン・署名等の変更時は再検証し、nonce・所有権・期限・検証予算は毎回確認。 |
| 5 予約 | reservationsと決済差分を市場横断で検査。約定後の残枠と受付時の全額担保は別々に確認。 |
| 6 原子書込 | TransitionBuilderの差分とundo/redoをDB反映前後で比較。後続の支払処理も一度限り。 |
| 7 資源上限 | resources、max_orders、max_matches、検証・書込・支払上限の丁度と超過を検査。拒否前後でroot不変。 |
| 8 PALW同時負荷 | 下記比較を両契約で実施。単独、参照、最適化の発行件数・永続件数・最大滞留は順に(0,0,0)、(9600,9600,112)、(9600,9600,112)。終了時滞留・遅延ゼロだけでは合格にしない。 |

既存の部品比較基準はcompare_market_load.pyを使用。p99は受付と取消が各5 ms以内、清算・照合100 ms以内、DB 50 ms以内、
参照版より清算または照合が短く、PALW処理量が単独の80%以上。実機での伝播・収録・通知・決済は別計測。
標準機、負荷、反復数、許容低下、資源上限を先に固定し、同時締切・集中・大量取消・全失効を含める。
p95/p99、CPU、RSS、検証回数、書込量、期限逸失と段階別件数を記録。部品比較で公開性能を代替しない。

## Accountの経路と期待結果

RFC-0001 §10.5.1・§10.6・§11、RFC-0015 §9.2、RFC-0020 §12.7、ADR-0001・0020。
UTXOはML-DSA-87を維持。通常Account/EVMの切替後はFalcon-padded-512固定。管理・高保護の既存二重承認を維持。

| 対象 | 試験と拒否条件 |
|---|---|
| 旧署名・復元 | `binds_call_fields_branch_policy_and_expiry` で有効期限内の同一旧通常署名をDAA 119→120→119で受理→拒否→受理。 `registered_call_cutover_and_external_verification`、`devnet_dual_authorization_to_falcon_carriage_and_rollback` で登録、世代交代、切替、誤鍵・期限・別枝、undoを確認。 |
| 移行 | `precut_native_consent_and_frozen_balance` で旧所有者と新鍵の同意、二重登録、同一移行先2入力の逆順undo、再適用、消費済み・変更・期限・未同意・読取不能を区別。 `pq_fence_checks_the_restored_parent_and_never_relabels_unpaid_assets` で親、実行済みUTXO/EVM、旧市場精算、policyとnative部分を照合。 |
| 設定 | `falcon_descriptor_rejects_rehashed_foreign_schedules`、`normal_t12_config_refuses_unpinned_pq_even_with_matching_params`、`falcon_reader_rejects_an_unapproved_testnet_override` で再ハッシュ後もスケジュール欠落・別genesis・世代違い・境界逆転・未承認を拒否。 |
| WalletとRPC | `paid-pq-account-v1` のviewJsonを元の文字列で渡し、別途固定した選択親、network、DAA、owner、アドレス、鍵世代、通常権限、確定nonce、残高を照合。CLIは非送信時にも照合し送信時はpending nonceも一致が必要。 `selected_falcon_quote_binds_nonce_balance_and_authority` と `account_read_requires_a_consistent_tip_and_vacancy` で2^53超・不足・古い親を検査。 |
| 二重支出 | `insert_duplicate_replace_and_evict`、`failed_replacement_preserves_the_old_tx`、`select_is_contiguous_from_state_nonce_and_prunes_accepted` に加え、実動で同一nonceの競合2件と旧UTXOの同一入力2件を別々に投入し、採用は各1件以下、巻戻し後の残高・nonce・予約・再受付を突合。 |
| WASM | `wasm/tests/t12-falcon.cjs` で隔離CLI鍵と公開鍵897 B、署名666 B、LMC-EVM2、nonce、quoteFalconCallのwire長・intrinsic gas・検証回数・最大引落額を検査。signSelectedCallと既存signCallの署名対象を比較。古い親、権限、世代、nonce、残高不足、gas不足、加算overflow、誤鍵、期限外、二重承認対象を拒否。 |

最大引落額はweiで `value + gasLimit × maxFee` を256 bitで検査する。実行後の請求額とは区別する。
検証単価の新設・公開設定は行わない。選択状態の照合に使うRPC応答だけで承認や鍵の信頼を確立しない。

## 担当1への決定依頼と未接続部分

- RFC-0016 §11.7の公開用乱数源・採用時点・欠落時の確定規則、価格帯・上限、既存市場の移行点、公開性能基準を固定する。v6の欠落fixtureを公開乱数源として扱わない。満板時の受理差があるため旧履歴への遡及適用を避ける。
- `docs/rfc/proposals/RFC-T12-PQ-Precut-Inventory-V1.ja.md` の範囲・符号化、同意の搬送と容量、全権利の読取元・合成root、旧精算、永続journalと復元条件を採択する。今回のreconcile_native_precutはnative限定。PREUTXO1はローカル照合用。合意wireへの採用、Nodeの永続ストアへの書込、取得不能な履歴の代替は行わない。全資産の認証済み選択親目録と通常workerへの接続が必要。欠落を空集合として通さない。
- 承認descriptorとsuite ID・世代・境界・料金規則を確定する。APPROVED_T12_PQ_FENCEはNoneのまま。起動時の拒否と `read_t12_pq_crossing_inventory` の未取得時拒否を維持。公開実証は別途。

## 実行記録と未実行コマンド

担当6の軽量検査は次のとおり。Python 3.14.6で順に53件、4件、5件、32件の計94件合格。市場集計照会に未対応の模擬RPCを更新し、再実行で合格。移行準備の既存コードはzip(strict=True)を使用し、Mac標準Python 3.9.6では32件中1 failure・1 errorとなったため、既設の3.14で再検証した。JSは構文のみ。Rustは変更25ファイルのrustfmt構文読取のみ。

```sh
p=/opt/homebrew/bin/python3
"$p" -B -m unittest discover -s scripts/drills/tests -p 'test_auction_*.py'
"$p" -B -m unittest discover -s scripts/drills/tests -p 'test_compare_market_load.py'
"$p" -B -m unittest discover -s scripts/drills/tests -p 'test_paid_devnet_checkpoint_four.py'
(cd scripts/ops && "$p" -B -m unittest test_testnet12_pq_prepare test_testnet12_pq_migration_inputs test_testnet12_pq_recovery_inputs)
node --check wasm/tests/t12-falcon.cjs
git diff --check 6ba4408616
git diff --name-only 6ba4408616 -- '*.rs' | while IFS= read -r f; do
    rustfmt --edition 2024 --config skip_children=true --emit stdout "$f" >/dev/null || exit 1
done
```

以下は担当1の未実行候補。固定版・features・容量・共有targetを確認して直列実施。署名を伴う試験は許可済みの隔離試験条件が揃った場合だけ実施する。
CORE_TESTは対応するlib試験実行物、SDK_NODEは同じ版から作成したNode用SDK、CLIはpaid-devnetのmisaka。出力先はそれぞれ新規。負荷試験のpにはhashlib.file_digest対応のPython 3.11以上を指定する。

```sh
cargo test --locked --offline -p kaspa-consensus-core --lib --features evm,private-integration-config -- palw_model_market_v1::moe3::auction:: palw_state_v2::moe3_order:: config::params::pq_fence:: pq_accounts:: mldsa87_primitives:: --test-threads=1
cargo test --locked --offline -p kaspa-rpc-service --lib -- listing_read_requires_only_tip_and_market --test-threads=1
cargo test --locked --offline -p misaka-pq-auth --lib -- market_cache:: evm:: --test-threads=1
cargo test --locked --offline -p kaspa-evm --lib -- falcon_cutover_preserves_sender_and_nonce_and_replays_once pq_positive_tip_rejects_the_whole_merge_without_changing_the_parent pq_candidate_and_accepted_trace_match_the_authorized_block --test-threads=1
cargo check --locked --offline -p kaspa-consensus --features evm
cargo test --locked --offline -p kaspa-mining --lib --features evm -- evm_mempool:: --test-threads=1
cargo test --locked --offline -p misaka-cli --features paid-devnet --test paid_falcon_account -- account_read_requires_a_consistent_tip_and_vacancy --test-threads=1
cargo test --locked --offline -p misaka-cli --bin misaka --features paid-devnet -- falcon_quote_never_takes_a_secret_or_submits --test-threads=1
cargo check --locked --offline -p kaspa-wasm --target wasm32-unknown-unknown --features wasm32-sdk
node wasm/tests/t12-falcon.cjs "$SDK_NODE" "$CLI"
"$p" -B scripts/drills/compare_market_load.py "$CORE_TEST" "$LISTING_OUT" --contract listing
"$p" -B scripts/drills/compare_market_load.py "$CORE_TEST" "$CONTINUOUS_OUT" --contract continuous
```
