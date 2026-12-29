# LLMarket 初回公開計画

基準 `6b36a0f47050822e6c118b89f47ee4a0a238ea56`、独立ブランチ `codex/mainnet-initial-1220`。以下は共通採択・MOE3の新規契約を対象とする。Testnet12のTB1復旧、公開鍵運用、4台の照合、Linux配布版、配備とFenceは公開担当と合流後に実施する。公開資産やDBを開発用に使用しない。

| 初回必須 | 設計採択 | 実装 | 隔離実証 | 公開Testnet | Mainnet発効 |
|---|---|---|---|---|---|
| RFC-0012 初回配賦保護 | 要件決定 | 試算・署名保留・再配賦と署名時の世代照合を実装 | 未発効時の保留のみ確認 | 未実証 | 未発効 |
| RFC-0015 低活動時の成熟・拘束回復 | 要件決定、原契約を維持 | GC2用後続Jobの保留・再開条件を追加 | 未実証 | 未実証 | 未発効 |
| RFC-0001・0015 固定署名 | 方式採択、suiteと境界は未設定 | 口座登録・支出・受付、隔離設定とCLI | [発効前4台の旧DB再開とオフライン署名](#account-carrier)のみ確認 | 未実証 | 未発効 |
| RFC-0016 上場・連続市場 | 15分×40回と10合意時間後の連続注文板を採択 | [隔離v6の実装とローカル照合](listing-clob-1220.md#v6) | 未実証 | 未実証 | 未発効 |
| MDC-24 | [Mainnet v4の経済条件を採択](../rfc/0016-position-market-and-rewards.md#mdc24-mainnet-v4) | Court・P2・移行履歴の照合を接続。実網の移行原本は未承認 | 未実証 | 未実証 | 未発効 |
| RFC-0018 同期・旧DB | 初回経路決定 | 既存経路を再検査 | [4台の短いDB再開](#four-reopen)を確認、両IBD・長履歴は未実証 | 未実証 | 未発効 |

## 通常経路と検証順序

| 遷移と入口 | 事前検査と依存 | 保存・復元と合格条件 |
|---|---|---|
| Genesis・ROLE → MAD2 → 採掘認可 → 配賦 | 選択親のBFT決定、停止、bond所有者、通番、上限、既存pending、全対象Job。CLI bond assign-capital → op 227 → 手数料署名 → tag 140 | 期更新前に assign せず、通常tick後に受付。budget差分190/191とcarriage 0xEFを再生。初回の直前・当期・直後、第三者先行、部分成立、置換、再編、7モデルの枠と既予約を照合 |
| 有償Job → Ticket → Claim → G14 → Final → 自然受賞 → 拘束 | 元契約の役務と原期限、TB1・ROLE世代、Mass・資料・Court枠、独立した後続費用と支払権限。落選・係争中の自動増額なし | moe3-award、受賞UTXO、公開反証・Court、未決元本を追跡。新旧の認証を混ぜない |
| 認証不足 → 後続Job → 成熟 → 決済 → 予約解放 | 通常workerで実需・所有者の件数/金額/期限・担保外UTXOと手数料を再確認。資料欠落時は探索再開。新規発行に依存しない適格仕事を優先 | 署名journalと選択枝を照合して再送。advance_deferred_maturity_with_gc2、支払先・frontier・出力・消費を突合。応答消失、再起動、reorgをまたいで一回だけ。時間のみの解除なし |
| 鍵登録 → 通常取引 → 注文・取消 → 予約・清算 → 残余返却 | 既存管理両署名と所持確認、世代・nonce・独立復旧。通常EVMはFalcon-padded-512、UTXOはML-DSA-87。注文の指値、期限、実在庫、seed、所有者別競合を検査 | ウォレット、RPC、mempool、ブロック、口座と市場journalで照合。高保護・旧履歴と新規受付を分離。上場各回の600秒、受付終了、900秒と10時間の切替前後で価格・約定・手数料・資産保存を照合 |
| 確定かつ成熟したBurn → Credit → 原資予約 → 発行 → MOE3 | 採択値は4/5、120合意秒、720期、5倍、7合意日基礎7M LMC。P2起点のRateClock、未消化失効、履歴から既債務と累計を引継ぎ。個別Courtの40/60もP2以降の新規責任に固定 | 明細ID、世代、残額、失効、予約と発行を同時復元。正常参加との差を共謀、価格、検閲、再編で比較。正の差と原因を保留条件として記録 |
| 復元・同期 → 後継運転 | 認証済み起点、同一profile、旧DB、Pruned/Archival、未決資料と署名journal | 再編前後にroot・残高・元期限・二重払い防止・次Job・次ROLEを照合。統合commit・設定・実行物・実測を公開担当と共有 |

Testnet固有の債務はTestnetで追跡する。Mainnet引継ぎ対象の明細は未確定。引き継ぐ場合は受取人・残高・原期限・責任・一回決済を元契約ごとに照合し、旧認証が生成不能なら版付き移行の実証まで発効保留。MODEL_RULE_UPDATEとGenesisからの全Work再実行同期は将来候補。

<a id="checks"></a>
## ローカル検査と運転条件

macOS arm64、Rust 1.93.0。外部の専用target、並列数3、dev/testのdebug情報とincrementalを無効化。メモリ・ディスクの制約からローカル検証用にconsensusとconsensus-coreの最適化を0にした。配布用の性能測定に使わない。すべて実行前に `utils/tests/build_commit.py` でHEADの40桁と埋込予定値を照合。通常・detached・linked・packed refsのfixture、空欄と不一致の拒否も確認。証跡は作業ツリーの隣の `../checks/` に保存。

| 版 | 対象・コマンド | 結果 |
|---|---|---|
| `bafbef417e` | `cargo test --offline --locked --config 'profile.test.package.kaspa-consensus-core.opt-level=0' -p kaspa-consensus-core --lib --features evm,private-integration-config -- palw_bond_budget_v1::preflight:: --test-threads=1` | 5件合格、終了0、allocation.log |
| `4f69b74cbd` | 上記に `palw_state_v2::moe3_award::` を追加 | 64件合格、終了0、phase1.log |
| `4f69b74cbd` | `cargo check --offline --locked --config 'profile.dev.package.kaspa-consensus-core.opt-level=0' --config 'profile.dev.package.kaspa-consensus.opt-level=0' -p misaka-cli --bin misaka -p kaspa-rpc-service --lib --features misaka-cli/paid-devnet,kaspa-consensus-core/evm` | 終了0、cli-rpc.log |
| `12aa7bf3e6` | `cargo test --offline --locked -p misaka-pq-auth --lib -- evm:: --test-threads=1` | 2件合格、終了0、falcon1.log。旧V1、試験用suite、登録、固定長、期限、異実装検証 |
| `12aa7bf3e6` | 上記checkに `-p kaspa-consensus -p kaspa-evm` を追加し `kaspa-consensus/evm` を指定 | 終了0、evm-check.log。CLI・RPC・ブロック・実行ライブラリ。実ノード間の中継は未実証 |
| `0826e82767` | 上記64件のfilterに `palw_model_market_v1::moe3:: pq_accounts::` を追加 | 93件合格、終了0。markets.log、実行469.55秒。独立復旧7席と巻戻しを含む |
| `0826e82767` | `cargo test --offline --locked -p misaka-cli --bin misaka --features paid-devnet,kaspa-consensus/evm -- paid_submission::follow_on:: paid_submission::capital:: paid_submission::miner_series:: paid_submission::registration_resume:: wallet_auth:: --test-threads=1`（coreとconsensusをopt-level=0） | 38件合格、終了0、cli-tests.log |
| `4d3c6c7a14` → `d30ec320d3` | EVM構成のcheckに `--tests` を追加 | 初回101、関数の可視性とレシートの可変長入力を修正。再検査0、wirecheck2.log |
| `8b6c442f48` | marketsの `pq_accounts::` を `pq_accounts::falcon:: palw_state_v2::moe3_order::` に限定 | 84件合格、終了0、journal.log。注文→取消→再注文→清算→成熟→次期Credit、巻戻しと再適用。既存の受賞経路とは個別試験 |
| `8b6c442f48` | 同じ実行物で `fork_id_v1::tests:: palw_gc2::minimal_activation_v1::tests::` | 24件合格、発効点一覧を巡回する検査2件失敗。新しい設定を検査側の生成表に追加、fork8.log |

### 運転者が確認する値

- 配賦の読取専用入口は `misaka bond capital-preflight --request <JSON>`。op 227の `capital-preflight` にbond、primary、amountSompi、sequence、continuityを指定する。各対象にmodel、splitSompi、rewardSompi、blockUnits、userEscrowを設定する。splitSompiは単独案を保留した場合にその対象へ移す許可額。主対象には0を指定し残額を配賦する。`assign-capital --continuity <配列JSON>` と手数料側termsの対象を一致させる。次期収入を見込まないため期首の発行原資不足は保留になる。利用者負担の仕事は別途エスクロー残高と役務を確認する。
- `mining mine-paid-series` のfollow-onは元Original・claim・until_daaと各Jobの公開許可を固定する。探索途中、係争、元証明書なし、既発注未決のいずれかなら署名しない。元のGC2探索が一巡して認証不足の間だけ別原資・役務・容量を検査する。時間とJob数は支出制限。成熟は台帳の元規則が判定する。非対応の旧契約、最終Jobに新規発行を伴わない適格な実需を継続確保すること、全予約の一回解放までの実動は未完。
- `wallet falcon generate` は0600の専用鍵を新規作成。`prepare` は選択親の管理用digestを表示し、`register` は両署名・新鍵所持署名と独立手数料を検証して登録packetを保存する。`call` はnonce、expires、destination、32バイトのvalue、gasLimit、maxFee、priorityFee、calldataを受け取り、明示的な `--submit` でeth_sendRawTransactionに送る。鍵の登録開始DAAと取引切替DAAを分離し、suite・policy世代・genesisをprofileに結合する。旧登録の巻戻し、未登録での通常V1復帰を認めない。鍵は暗号化されていないため保管先を保護する。
- [隔離第6版の注文と照会](listing-clob-1220.md#v6)では `palw auction-status --model MODEL` から得た `signedPeriod` を使う。市場別時計と段階を署名に結合し、旧版の回番号を流用しない。

### 旧6分版の隔離試験手順（互換確認用）

- `palw position-limit` と `palw position-cancel` は通常のML-DSA-87支払鍵を使う。periodは発効点からの合意経過ミリ秒を360000で切り捨てた回番号。nonceは対象市場の次通番。tickは価格刻み、lotsは整数ロット、max-fee-sompiは市場手数料上限、expires-msは同じ合意時計の期限。別に受付用のDAA期限と通常の搬送費を確認する。価格刻み上限、1ロットの原子数、注文・数量上限、時計の前進上限は隔離実測後に決定する。
- 隔離専用の市場試験はprivate nodeとCLIの `--minimal-gc2-activation FILE SHA256` に同一ファイルを渡す。第4版のJSONは `version` を4、`release` を従来の第2版または第3版の完全な設定、`market` を `activation_daa, max_step_ms, lot_atoms, max_tick, max_orders, max_lots, mdc` とする。MinimalGC2、provisional TX、売買burn、清算の境界を揃えた新規のpaid Devnet専用。公開設定への上書き不可。Nodeの起動要約でmarketTrialとparamsId、scheduleIdを照合する。保護済み祖先は市場出口と同じ選択Work・深さを用い、祖先と同DAAを除外する。
- [隔離第5版の長期会計と照会](mainnet-market-1220.md#mdc-rolling)ではMDCを必須とし、`max_events=0` を使う。
- 第4版の `market.mdc` は無効ならnull。試験値は `base_7_days`（sompi）、`supply_limit`（sompi）、`max_events`（1〜4096）、`maturity_daa`（正）を明記する。短時間試験では原資の予約・実発行を同時処理し、既存の正規受賞上限にも従う。発行枠超過時は拒否。イベント履歴の上限で検証を停止するため、長期運転には使用しない。旧補助金の全置換、競合原資の有効額、発効前7合意日分と既存債務の移入、長期履歴の集約、総発行量との突合は残る。MinimalGC2の現行pruned import制限を解除していない。
- MDC案の経済試算は `python3 scripts/sim/palw-mdc24-sim.py` で終了0。仮定と算例は[提案§5](../rfc/proposals/RFC-LLMarket-Dynamic-Coinbase.ja.md#mdc24-risk)。価格の外部利用、初回収録の遅延、別Workへの再編で増益する条件が残る。既存の逐次売買の感度分析と新バッチの清算試験を区別する。数値は2026-12-27採択。全会計の合格とMainnet発効は保留。
- 共有変更は `consensus/core` の照会・配賦・受賞・口座・市場、`consensus/src` の選択状態と受付、`rpc/core`・`rpc/service` のop 227、`crypto/pq-auth`、`misaka/evm/core`、`misaka/apps/cli`、`misaka/pq/validator-core`、Cargo.lock。TB1側の同じファイルと新しいprofileを統合前に照合する。旧profileを切り替えずに旧履歴・既存DBの読込を先行し、新規kernel行の保存とundo/redo・IBDの往復を別途照合する。

### 統合検査と比較試験

Mac arm64、独立worktree、`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 RUST_MIN_STACK=67108864`。先に `utils/tests/build_commit.py` で期待する40桁と実際のビルド用commitを照合。ログはcheckout外の `../checks/` に保存した。終了コードはテストの実行結果を示す。配布物のSHA256、実DB互換、公開4台一致の証跡は別に採取する。

| ソース | 対象 | 結果 |
|---|---|---|
| `8e9943467f4ca2608b83505ece7cbee281e3918e` | private node、CLI、RPC、consensus、EVM、テストを含む型検査 | 終了0、172.86秒、trialcheck.log |
| `d0444a2d626b86dccc6a8c926cb89b706a7a35cf` | 下記core回帰 | 終了0、129件合格、実行5.87秒、intcore.log。発効点2件の再検査を含む |
| 同上 | docs/maintenance/check_design_docs.py | 終了0、20 RFCと20 ADR、リンクエラー0、design2.log |

```sh
cargo check --offline --locked --config 'profile.dev.package.kaspa-consensus-core.opt-level=0' \
  --config 'profile.dev.package.kaspa-consensus.opt-level=0' -p kaspad --bin misaka-rfc12-private-node \
  -p misaka-cli --bin misaka -p kaspa-rpc-service -p kaspa-consensus -p kaspa-evm --lib --tests \
  --features kaspad/private-integration-config,misaka-cli/paid-devnet,kaspa-consensus/evm
cargo test --locked --offline --config 'profile.test.package.kaspa-consensus-core.opt-level=0' \
  -p kaspa-consensus-core --lib --features evm,private-integration-config -- \
  palw_bond_budget_v1::preflight:: palw_state_v2::moe3_award:: palw_model_market_v1::moe3:: \
  pq_accounts::falcon:: palw_state_v2::moe3_order:: fork_id_v1::tests:: palw_gc2::minimal_activation_v1::tests:: \
  config::ibd_checkpoint:: a_pruning_point_carriage_round_trip_completes_the_group \
  rfc23s2_checkpoint_pruned_import audit_a_reorg_and_an_ibd live_fold_da_while_valid_survives_void_retire_and_ibd \
  pruned_schedule native39_archival --test-threads=1 --nocapture
```

#### 旧6分清算とMDC-24の増益比較

`mdc24/tests/risks.rs` は初期プール、売買後の保有量、評価時点、利用可能な仕事量を揃えた小口の感度分析。登録者と売買両側を合算し、creator分は内部移転として相殺する。通常側は10ロットをtick 100で約定させ、正規の整数手数料と720周期の追加発行を通す。各操作で変わった追加枠がすべて対象者へ配分される場合を上限例とした。数値はsompi単位の「操作時の純利益 − 対応する通常参加の純利益」。

| 条件 | 増益 | 判定の範囲 |
|---|---:|---|
| 共謀者同士でさらに10ロットを売買 | −1,940 | 追加枠を全額回収しても負。手数料以外の追加費用は0 |
| 価格を1 tick引き上げる | −20 | 取引所内の差額のみ |
| 同じ価格操作に外部契約を加える | +168 | 価格差94を2単位の外部契約で受領。価格参照を含む場合は要再評価 |
| 同一清算の収録を1バッチ遅らせる | +28 | 最終3周期だけ追加枠を受け取る場合。費用5を控除 |
| 保護前の別枝で第1周期の受取人が交代 | +5 | 追加枠だけの増分から費用5を控除。基礎報酬差・成功率は未算入 |

外部契約、遅延、再編で増益する条件がある。価格を外部で使う場合の前提、実際の役務別の配分、検閲期間、再編成功率と費用を変えた評価が必要。数値採択と発効を保留する。支払いや認証を重複計上した場合は利益の正負にかかわらず不合格とする。

同じ `d0444a2d62` のEVM・ウォレット試験は下記の組合せでリンク。Cargoはリンク後に実空きの監視で中断（intwallet.log、SIGINT、子終了−2）。CLIとEVMのテスト実行物を `codesign --verify` で確認した。下表の各フィルタを同じ実行物に直接渡して実行し、すべて終了0。Cargo全体の終了0とは区別する。

```sh
cargo test --offline --locked --config 'profile.test.package.kaspa-consensus-core.opt-level=0' \
  --config 'profile.test.package.kaspa-consensus.opt-level=0' -p kaspa-evm --lib -p misaka-cli --bin misaka \
  --features misaka-cli/paid-devnet,kaspa-consensus/evm --no-fail-fast -- \
  falcon_cutover pq_positive_tip paid_submission::follow_on:: paid_submission::capital:: \
  paid_submission::miner_series:: paid_submission::registration_resume:: wallet_auth:: palw_position:: --test-threads=1
```

| 対象 | フィルタ | 結果 |
|---|---|---|
| CLI bin | 上記のpaid_submission、wallet_auth、palw_position | 43件、clilive.log。発効境界と購入預託額を含む署名付き注文 |
| CLI lib | miner_funding_tests、assignment_intent_tests、post_final_quote_bounds_tests | 19件、funds.log。原資、署名権限、手数料、期限制約 |
| EVM | falcon_cutover、pq_positive_tip | 2件、evmlive.log。登録済み行から同じ口座を再開。nonce、残高、重複、登録取消後の拒否と再適用 |
| EVM | pq_、上記の重複を除外 | 4件、evmpq.log。受取権限、trace、未許可の作成拒否 |

EVMテスト実行物のSHA256は `c9750eb107a5fed71b30a4eb031a836b55585ed012e3e9b1c4487b81ab742e33`、CLI binテストは `2b7b004562ad98b2ab6864341a42ad3829436089edddfcbe645cb1dc42b82905`。試験用の実行物を配布しない。中断時の使用済みオブジェクトと保管用圧縮の記録はcleanup.log。公開のDB、鍵、プロセスには変更なし。

最新の読取入口は `palw auction-status --order <注文ID>`。選択親、root、回番号、成立・取消、約定量、残余、清算価格、手数料、MDC試験会計を照合する。巻戻し直後は未確定の最新観測として取り直す。`wallet falcon register --submit` は署名済みpacketを保存してから同じバイト列を一度送信する。応答消失時には保存した取引IDと選択枝を照合する。公開T12のPQ有効化には依然として選択親で認証した移行・復旧inventoryが必要。

先行版 `9d5ade68d93c30545c37bd149706f56112a2c486` で上記core検査130件合格（終了0、signedcore.log）。管理両署名からの登録・配信行復元・巻戻しを含む。scripts/drills/testsの有償復元、GC2、決済照合、再送、Pruned保全と通常取引のfixture計65件も終了0（recover.log）。[市場の8項目](mainnet-market-1220.md)を追加。

### 後続Jobの費用上限

`040bba0cd117a6a0d4ae41ecfa663ec15399dd7a` の `mining mine-paid-series`。既存の `follow_on` に任意の `funding_limits_sompi` を追加。配列順は `assignments` の順。全Jobに1つずつ正の整数を設定し、合計はu64以内。所有者が定めた上限を正規の許可額からさらに絞る場合に用いる。省略時も元の各入力・目的・署名の制限を維持する。値は本番profileに追加しない。

- 登録、採掘、Panel方向指定、供給者の公開、PLAN6、DEAL2、C1のキャリアは個別の許可額と入力額の小さい方。GC2役務用の入力元本は全額を1回。資料応答は再利用される釣銭も含む供給者の総許可額を1回。採掘報酬、未払い資金、将来の入金、販売見込み、既存の担保は原資に加えない。これは既知の費用と役務入力の保守的な合計で、実際の支出額とは区別する。役務担当者の別許可や担保拘束の総額は対象外。
- `--quote` の `fundingLimitSompi` が設定時の総上限。`jobs[].prerequisites.fundingEnvelope` は既知の合計・不足額、Court予約、未入手記録、再開条件を返す。未入手分を無料扱いしない。上限超過時、資料応答に既に予約された入力、未入手の役務記録があれば新しい登録署名を保留する。正規の契約判定、観測した役務枠、登録見積と最終署名前検査も必要。
- 各枠はmanifestのSHA256と元の位置に固定し、未消化分を繰り越さない。公開許可の読み直しで内容が変わったら停止する。成立可能なJobで `.follow-on-funding-bound.json` を費目・原本とともに保持する。署名済みの再開には既存の登録・Originalのjournalを使う。この制限は新規登録前のMiner側の検査であり、他の役務担当者が既に支出した費用の取消や独立した署名権限を与えない。
- 旧manifest、供給者応答、同一入力の重複拒否、上限ちょうど・1 sompi超過・未使用枠非流用・桁あふれを試験項目に追加。当時のCLI再リンクは[隔離第6版の対象試験](listing-clob-1220.md#v6)で実施。独立実需での後続認証・成熟・一回決済・担保の解放までの実動は未達。[同一候補の検査範囲](mainnet-market-1220.md#round-checks)を参照。

<a id="four-reopen"></a>
## 初回配賦と短い履歴でのDB再開

市場ブランチのRust `951c0da491c9e73a860bae5af343c8dfe8c401b3`、市場履歴照合器 `49060a24ba`、隔離起動器 `d1973928cc`。ログの指紋・完全な検査引数・各回の観測値は[検査記録](../evidence/palw/mainnet-four-1220.json)に収録。対象はmacOS arm64のローカル診断。

### 署名する世代の照合

選択先端Hに固定したop 227はHを適用した予算を返す。op 243でHのヘッダーから認証できるのは親の台帳なので、そのまま比較すると通常の予算加算でも保留になる。所有者側の `bond assign-capital` と後続処理の手数料署名前に同じ `mad2_intake_carriage` を使い、親・選択ヘッダー・所有者・担保を確認する。親だけでも許可範囲の配賦が成立することを確認し、同一配賦期に限り複製した予算に正規の補助金と役務分を反映する。配賦案の一致と、更新後の全試算とop 227の一致を要求する。期境界、第三者の先行配賦や予約による試算変更、選択先端変更は再取得する。Hの全取引の再実行ではない。既受理の予約、合意受付、RPCの形式、DBの形式は変更しない。

### 再現条件

Rustの固定ソースで `utils/tests/build_commit.py` によるHEAD照合、Cargo.lockとtoolchain確認後に実行する。検査の引数はJSONの `tests` に記載。試験実行物は配布対象外。下の起動器は別の作業ツリーで取得した固定実行物も指定できる。既存ディレクトリと公開設定を使用しない。

```sh
export CARGO_TARGET_DIR="$(cd ../checks && pwd)/target"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export RUST_MIN_STACK=67108864 RUSTY_KASPA_EXPECTED_COMMIT=951c0da491c9e73a860bae5af343c8dfe8c401b3
cargo build --offline --locked --config 'profile.dev.package.kaspa-consensus-core.opt-level=0' \
  --config 'profile.dev.package.kaspa-consensus.opt-level=0' -p kaspad --bin misaka-rfc12-private-node \
  -p misaka-cli --bin misaka --features kaspad/private-integration-config,misaka-cli/paid-devnet,kaspa-consensus/evm --timings
```

macOSのdebug版では既定のスタックでGenesis表示時に異常終了したため、親シェルのスタックも拡張した。起動器のある版で以下を実行する。`NODE` と `CLI` は事前にSHA256と埋込commitを確認したファイルのパス。今回の診断に使った実行物はJSONの `diagnosticArtifacts` に記載。

```sh
ulimit -s 65520
ulimit -c 0
env -u PYTHONOPTIMIZE python3 -B scripts/drills/paid_devnet_checkpoint_four.py \
  --node "$NODE" --cli "$CLI" --commit 951c0da491c9e73a860bae5af343c8dfe8c401b3 \
  --directory "$NEW_DIRECTORY" --port-base 41350
```

`devnet-1` の短縮Courtと新規Genesis、隔離鍵、専用DBを使う。初期経済条件のみ同梱の `t12-24618.json` を参照する。1・3号はArchival、2・4号は既定のPruned。外部自動接続を無効化し、同一ホストのloopbackで2〜4号から1号へ接続する。初回の `--connect` 指定は隔離構成で拒否されたため `addPeer` を使用した。起動待ち70秒で不足したため、各待機に最大900秒を設定。1号のHeartbeatが伝播したら1号を採掘なしで開き直す。全4台で採取後に3・4号を同じDBで再起動する。再取得時のpeer ID、選択ヘッダー、認証済み親の全ページ、UTXO commitmentと初期資金の9出力を照合する。終了時に子プロセスを停止する。秘密情報、起動引数一式、鍵を含み得る作業ディレクトリは共有しない。

### 検査の範囲と残件

- core 207件合格、個別指定3件。保存済みのDAA 22933の認証済み入力を指定し忘れた初回の移行試験は終了101。同じ実行物に `PALW_MARKET_CARRIAGE` を渡して1件合格。MDCの60日分も別に1件合格。負荷測定用2件は今回未実行。Pythonは181件から履歴再取得と隔離起動器の検査を追加し、最終版185件合格。
- 連結時の一時ファイル増加で実空きが12,290,616 KiBまで低下し、容量監視がCargoを停止した。終了−2、243.01秒。停止後12,838,088 KiB。リンクされたノードとCLIのコード署名・SHA256・埋込commitを照合し、隔離診断だけに使用した。配布ビルドは未合格。作業前の実空き13,554,360,320 B。用途終了済みの試験中間物を整理し、使用していない型検査用242件とライブラリを検証付きで圧縮保管。対象は専用target内で、記録は `../checks/cleanup.log`。起動器の再試験開始時13,787,028 KiB。ノード内部の履歴保持容量警告もあり、長期運転の性能判定から除外する。
- 4台の実ノードで試作版と起動器版を別Genesisで実行。いずれもBlue 1、DAA 0、親はGenesis。各回の再開前後に4台で42,727 Bの親状態と9出力の合計999,999,920,000,000,000 sompiが一致。3・4号だけpeer IDが変化した。試作版では別にCLIから担保8件751,250,568,008,320 sompiと担保外1件999,248,669,431,991,680 sompiを照合。起動器は終了0、子プロセスと待受の終了を確認。終了時の実空き13,729,052 KiB。
- 初回の実CLIで `capital-preflight` は未発効により保留、`auction-status` は市場状態なしで終了1。`palw budget` は隔離CLIの対象外。このGenesisで有効な配賦・上場注文・支払いを実証した扱いにしない。Heartbeatは通信・保存の確認だけに使用。経済的成熟、後続Job、署名発注、再編、pruning pointをまたぐIBD、Archivalの長期履歴、旧DBの現物復元は別試験。公開配備とFence操作なし。

<a id="falcon-trial"></a>
## 新規paid DevnetのFalcon設定とウォレット照合

[ビルド、試験コマンド、設定、4台の観測とハッシュ](../evidence/palw/mainnet-falcon-1220.json)。RFC-0001 §10.5・RFC-0015 §9.2。ソース `15845020c1230a955c246bceb47a582635de5a2e`。この検査の対象は設定の識別、発効前の選択親の復元、オフラインの口座コマンド。実口座の発効後の受理を含まない。

### 境界と互換性

- `consensus/core/src/config/paid_falcon.rs` は隔離用の新規 paid devnet-1 専用。ノードとCLIで `--paid-falcon FILE SHA256` を指定。16 KiB以内の絶対パス。元のGenesis、paramsId、scheduleIdが一致し、従来の復旧・EVM・共通規約の開始点に達した後に有効化する。元設定からGC2、ROLE、TB1を重ねる場合はFalcon設定後の識別子に合わせる。復旧席の順序も固定する。単一プロセスに別の復旧鍵集合を後付けしない。
- `config/params/identity.rs` はFalcon設定時に登録開始と支出切替をscheduleIdに含める。未指定時の従来のID形式は維持する。既設の隔離DB識別ファイルは完全なparamsIdを照合する。旧口座・コントラクトの予約を持たない新設台帳に限定。既存DBへの適用、旧債務の消去、公開profileの変更は行わない。公開RPCと保存形式に追加なし。
- `kaspad/src/bin/misaka-rfc12-private-node.rs` と `misaka/apps/cli/src/{main,paid_submission/falcon}.rs` が共通設定を使用。`wallet falcon status [--owner OWNER]` は同期済みの選択ヘッダーと親状態を照合し、世代と受付段階を返す。所有者指定時の保護方針と鍵登録の照会は残高・nonce照合とは別。隔離EVM送信先は数値のloopbackに限定。
- 試験値は `activation_daa=41, register_from=42, spend_from=48, generation=4, suite=42, slh_verify_gas=500000, recovery_generation=1`。これに `recovery_roster` としてこの会期用のSLH-DSA-SHAKE-256s公開鍵4本を席順に各128桁hexで格納したJSONがTERMS。鍵は同じMacで別々に生成した。独立した管理者による保管・承認は未実証。これらの値は公開採択していない。起動器が元設定からversion 1と3識別子を補って `paid-falcon.json` を作る。

### 再現手順

実行物はmacOS arm64の隔離dev用。Rust 1.93.0、オフライン、固定Cargo.lock。実空き12 GiBを監視し、ディスク消費抑制のためこのビルドは並列2、最終実行物のシンボルを除去。既存の署名・source digest・EVM・検査条件を維持。旧診断用の実行物とcore試験実行物を圧縮してハッシュ照合し、空き14,121,820,160 Bから14,869,856,256 B。以前のcore中間物の旧圧縮控えだけを参照・使用状況を確認して整理し、14,563,684,352 Bから14,751,977,472 B。最低空き13,377,675,264 B。Cargo終了0、310.37秒。両実行物の署名、埋込40桁、SHA256を照合。配布版や性能判定には使用しない。

ソース版のクリーンな専用checkoutを使用。CHECKSはcheckout外の専用領域、PROBEは同じutils/build.rsから作成済みの検査用実行物、RUNは未作成の絶対パス。TERMSのSHA256を独立に固定する。後半の追加検査は `c40199e0cb` のPythonから同じ実行物を参照する。

```sh
set -eu
export CARGO_TARGET_DIR="$CHECKS/target" CARGO_BUILD_JOBS=2 CARGO_PROFILE_DEV_DEBUG=0
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 RUST_MIN_STACK=67108864
export RUSTY_KASPA_EXPECTED_COMMIT=15845020c1230a955c246bceb47a582635de5a2e
python3 utils/tests/build_commit.py --source . --build-script "$PROBE" --expected-commit "$RUSTY_KASPA_EXPECTED_COMMIT"
cargo build --offline --locked --config 'profile.dev.package.kaspa-consensus-core.opt-level=0' --config 'profile.dev.package.kaspa-consensus.opt-level=0' --config 'profile.dev.package.kaspad.strip="symbols"' --config 'profile.dev.package.misaka-cli.strip="symbols"' -p kaspad --bin misaka-rfc12-private-node -p misaka-cli --bin misaka --features kaspad/private-integration-config,misaka-cli/paid-devnet,kaspa-consensus/evm --timings
ulimit -s 65520
ulimit -c 0
NODE="$CARGO_TARGET_DIR/debug/misaka-rfc12-private-node"
CLI="$CARGO_TARGET_DIR/debug/misaka"
python3 -B scripts/drills/paid_devnet_checkpoint_four.py --directory "$RUN" --port-base 41450 \
  --commit "$RUSTY_KASPA_EXPECTED_COMMIT" --node "$NODE" --cli "$CLI" --falcon-terms "$TERMS" "$TERMS_SHA256"
python3 -B scripts/drills/paid_falcon_profiles.py --node "$NODE" --directory "$RUN" \
  --economics "$PWD/misaka/apps/dnsseeder/tests/t12-24618.json"
python3 -B scripts/drills/paid_falcon_wallet.py --cli "$CLI" --openssl /opt/homebrew/opt/openssl@3/bin/openssl --scratch "$CHECKS"
```

### 検査範囲

- `f9301ccf6d` で同一実行物の通常の設定読込を14通り確認。元の設定、登録開始だけを41にした設定、支出切替だけを49にした設定、復旧席の逆順の4件で同じGenesisとUTXO commitmentを確認。時点変更で両IDが変わり、席順変更ではparamsIdだけが変わった。別Genesis・元paramsId・元scheduleId、登録・支出順序、suiteゼロ、重複席、ゼロ鍵、未知フィールド、SHA256不一致の10件は各々期待理由で終了1。検査全体は終了0。
- `3e0a8b96bb` でOpenSSL 3.6.3と実CLIを相互照合。試験専用の別ドメイン、新規の一時鍵を使用。Falcon公開鍵897 B、秘密鍵ファイル0600、既存ファイル上書き拒否。口座登録・交代・復旧の署名対象を独立に再計算し、従来の管理鍵と後継鍵の署名を `wallet auth assemble` で検証した。世代0・1・2、元の所有者を維持し、交代時に両署名保護を有効にして復旧にも維持。登録37,149 B、交代74,224 B、復旧69,597 Bの全バイト一致、別ドメインは全て拒否。送信なし。通常Falcon支出の署名検査とは別。
- 当初のPython回帰190件、[市場の順序照合](listing-clob-1220.md#priority)を追加した版193件、いずれも終了0。後者は前者を含む。
- 新規短窓devnet-1、同一MacのloopbackにArchival 2台とPruned 2台。ノード1で通常のHeartbeatを1件選択した後、採掘を止めた同じDBで再開。自動再接続後に4台のCLIを照合し、さらに3・4番を再起動して再照合。両観測でBlue 1、親DAA 0、同じ選択ヘッダー、PALW親状態、UTXO commitmentと初期資金9出力（合計999,999,920,000,000,000 sompi）が一致。全8回の `wallet falcon status` が同じ `before-pq` を返した。ローカル保存の余裕がノードの保持目標を下回る警告あり。12 GiBの停止基準は維持。長期保管、剪定点を越える同期、実際の再編や低活動時の成熟をこの検査に含めない。
- 次の受入条件は通常口座の署名済み `LMCAUTH1` を手数料原資付きでRPC送信し、EVMアカウントと入金ロックの予約済みアドレスを除外、選択親の既登録口座からFalcon登録、発効後の通常支出、旧履歴と高保護、凍結下の独立復旧まで追うこと。口座のアドレス、残高、nonce、各世代、発効点でのmempool再判定と再編後の再実行は未実証。

<a id="account-carrier"></a>
## 隔離口座の登録・鍵交代と旧DBの照合

基準 `a0e31990db`、本体 `cad21c2d1fcaa70b4ee550264c1ca563b51d72d7`、検査 `91d667e0afe020464ea045f1a4056380f7f5cbe5`。[実行条件・結果・SHA256](../evidence/palw/mainnet-account-1220.json)。公開設定、保存形式、既存の口座署名条件に変更なし。

- `consensus/core/src/{api/mod,palw_state_v2,pq_accounts,pq_accounts/wallet}.rs`、`consensus/src/consensus/mod.rs`、virtual_processorの `processor/pq_enrollment.rs` と `rpc/service/src/service.rs` が共有箇所。既存のgetPalwFenceScheduleに隔離用の `paid-pq-account-v1` を追加した。選択先端と所有者をコロンで区切り指定する。先端変更、発効前、親の不一致、欠落は拒否。残高がゼロの既存EVM口座も使用済みとし、入金拘束、POSITIONと決済の予約も照合する。取得結果を親ヘッダーの認証や管理署名の代用にしない。
- CLIの `paid_submission/falcon{.rs,/account.rs}` と `paid_hex64.rs` が手数料支払元・署名・再開の照合箇所。前節と同じ隔離設定で `wallet falcon status --owner OWNER`、`wallet auth assemble`、`wallet falcon account --owner OWNER --operation register --payload HEX_FILE --funding INPUT_JSON --out NEW_FILE` の順。交代時は `rotate`。管理両署名と独立した未登録ML-DSA-87の手数料入力が必要。既存の登録済み支払元の追加証人や凍結中の管理復旧にこの経路は使えない。送信には `--submit` が必要。応答消失時は選択状態と既存の取引を確認し、同一引数に `--resume` を付けて保存済み取引を再検証する。新しい手数料署名を生成しない。
- `paid_autonomous_four.py` ではmanifestとtopologyに同じ `paidFalcon`（絶対pathとsha256）を置く。node、CLI、初期検査、後続workerで共通の指定を使う。ROLE・TB1の指定より前に適用する。

### 再現と検査結果

前節の条件で本体のCargo buildに `--test paid_falcon_account` を追加。最初のリンク中に容量監視で終了−2。12 GiBを維持し、この作業の旧生成物を整理後、同一設定で再開して終了0。署名と埋め込みcommitを確認。初回の合成入力は鍵交代で100万sompiの試験上限を超え、手数料署名前に停止した。試験のみ正規の未署名見積額を上限とし、Cargoの依存指紋が一致する上記本体のライブラリにrustcで再リンクした。再現時は検査版から同じCargoコマンドでテストを作成できる。新規に作ったバイナリにはそのソースのcommitを指定する。

```sh
python3 -B scripts/drills/paid_falcon_wallet.py --cli "$CLI" --openssl /opt/homebrew/opt/openssl@3/bin/openssl \
  --scratch "$CHECKS" --native-test "$ACCOUNT_TEST"
python3 -B scripts/drills/paid_devnet_checkpoint_four.py --node "$NODE" --cli "$CLI" --commit "$BINARY_COMMIT" \
  --directory "$NEW_RUN" --port-base 41550 --falcon-terms "$TERMS" "$TERMS_SHA256" --reopen-falcon "$RUN"
```

| オフライン署名 | 本文B | 手数料sompi | compute | transient | storage |
|---|---:|---:|---:|---:|---:|
| 登録 | 37,149 | 691,875 | 55,350 | 178,560 | 278 |
| 交代 | 74,224 | 1,155,312 | 92,425 | 326,860 | 467 |

- 実CLIとOpenSSLによる一時鍵の署名、合成支払入力での見積額ちょうどの成功と1 sompi不足の拒否、取引の復号、改変拒否、口座の世代0→1、登録済みと再利用の拒否、復旧の凍結前拒否、行の符号化・逆適用・再適用を確認。Rust 2件、Python 195件合格。試験中に署名した支払入力は実台帳には存在しない。
- `15845020c1` の停止済み4台の短いDBを別ディレクトリへ複写し、元のファイルと全件照合。鍵をコピーせず、採掘なしでArchival 2台・Pruned 2台を起動。Blue 1、DAA 0、初期9出力、親状態と両commitment、4件のCLI状態が一致。全台で形式不正とPQ未発効を別々に拒否。終了0、待受停止確認。
- 発効後の登録と通常支出のRPC・mempool・ブロック受理、応答消失、実再編、凍結下の独立復旧、長履歴のIBDは未実証。公開TestnetやMainnetの発効判定に使わない。
