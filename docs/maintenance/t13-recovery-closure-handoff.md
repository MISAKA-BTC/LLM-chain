# T13　Codex②から統合担当への引継ぎ

**2026-12-28 追補**　[統合85の仕様決定](t13-spec-decisions-85.md)を優先する。以下は採択前の引継ぎ記録。②の25件は実装残に移行。全役務終了・全額精算は[RFC-0010 §11](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)に従い接続する。

対象は `codex/t13-recovery-closure`、基点 `8b22eee2546959ab57eea52c2268e6e17d299a8d`。T13の新規Genesisから始める。T12の資産、旧権利、履歴、DB、checkpoint、IBDの移行や目録作成、T12実値待ちは含まない。既存T12の互換処理は保全し、T13内では受理済み契約と未決権利を原期限で復元する。①の担当指定は `5332e14bb7` と `37f6e9dfac` の統合81で照合した。

[5本の要件別集計と全20本の復元](t13-recovery-closure-matrix.md) ／ [未解消ID・入力・担当・再開条件](t13-recovery-closure-open.md) ／ [変更回帰](t13-recovery-closure-regressions.md) ／ [全46項目](t13-recovery-closure-drill.md) ／ [API利用](t13-recovery-closure-api.md)

**採択686件のうち静的な実装確認596件、実装残2件、接続待ち63件、仕様決定待ち25件。** 対象外94件と復元の横断20行は加算しない。未完90件。うち0001の接続待ち49件は隔離ホスト31件と他担当18件。0009の未確定な契約・通知条件、0010の役務精算、0012の端末表示と観測点、0018の共有負荷と上限も各IDに残した。全件完了、無人運転、公開準備完了は判定していない。

## ④・③へ渡す認可と発効の境界

- [0001](t13-recovery-closure-0001.md) の `10.5/事前上限` と `10.5/全入口` を④の `0020/11.2/29` と一緒に確認する。②`4b31ddd968` と④`1a7d318a32` 以降の判定は `pq_accounts::fresh_falcon_profile` に合流。起動・読戻し・CLIの `first_launch_matches` と `uses_genesis_contract` で同じGenesis・採択版・発効境界を読む。T12の既知hashを新規Genesisとは扱わない。未承認の公開設定は補っていない。
- ②`83d78fe046`・`3435bb8fb5`・`d763855246` は元の選択履歴、復旧費と権利、未決の帰属を再読する。通常認可、登録・鍵交代、復旧・取消・失効、後継支出と未決債権は0001の各行を参照。隔離V2の `0e0bdee4ef` は [専用writer](../../consensus/src/consensus/isolated_owner.rs) の `Consensus::replay_isolated_owner` で選択済みの基準親、隔離枝の原本と元のUTXO走査を照合し、登録・進捗・撤回・再開を対象の単一DBに反映する。後継支出は間に操作のないblockを挟む場合も直前の支払を参照する。通常網はこの専用入力を拒否する。31件のうち28件は認証済みの選択履歴・元の資金走査・独立資格・予約の供給元が未接続。3件ではさらに財布やSDKでの登録・backup、通知の受渡し、実原資と4台確認が必要。
- ②`9190f7b388`・`3442356d97` の [RPCとpeer](../../protocol/flows/src/flow_context.rs) の `submit_selected_evm_transaction` から [submit_pq_evm_transaction](../../mining/src/manager.rs) と `checked_pq_admission` へ、raw、世代・import epoch・tip・DAA、ownerとsender、RPC時の残高とnonceを渡す。peerは同じ親のFlatHeadAccount又は選択状態を再読。期限等号は許可し、失効・不活性はInadmissible、過去又は許容幅以上の未来nonceはUnaffordable。RPCの残高検査も維持。世代変更、読取失敗、同じ送信者が検証中、ローカル枠不足はStateUnavailableで再取得する。署名検査と挿入をまたいで予約を保持し、同じ有効な原本の重複で寿命を延ばさない。
- テンプレートの `with_selected_evm_pool` は親のnonce・残高から連続列を選ぶ。`evm_template_fields` は準備済み親で期限と費用を再確認する。②`4d4d957360` の [decode_selected_candidate](../../misaka/evm/core/src/executor.rs) はV1・V2・traceで先行取引の実際の反映後のnonceを使う。V2の重複、署名不成立、gas不足、nonce不一致の従来の分類順を保ち、不一致時にはreceiptとnonceを増やさない。REVERTは通常の消費規則に従う。
- 照合する回帰は `pq_nonce_precedes_verification_on_rpc_relay_and_publication_change`、`busy_pq_sender_is_retryable_without_touching_selected_pending`、`stale_publication_and_lookup_failure_preserve_queue_until_branch_is_known`、`falcon_cutover_preserves_sender_and_nonce_and_replays_once`、`ad2d1dc6db` の `failed_f003_call_pays_before_checking_the_witness`。ノード内の同時検証制限と、採択を要する版別の合意資源上限は別に判定する。

## ①・③へ渡す原本と会計

1. [0009](t13-recovery-closure-0009.md)・[0012](t13-recovery-closure-0012.md) の `f464f4beea`・`e0cf853c0d`・`ced68ddb32` で公開反証、事件と最初の決定、元担保、実回収額、既払分、残額を関連付ける。回収を分割した場合も元版ごとに累積額の差だけを支払う。旧49/51と対象新契約40/60、④のBMR1対象と検証用bond保護を分ける。裁定・没収を戻す時は支払と資格を一緒に戻す。`88f1c741e6` は [分割反証](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/replay.rs) の原期限・受理点・支払とBMR1の最初の証拠を照合する。再開時の支払済み断片、解放後のundo、圧縮困難な最大資料とTB1同時予約の回帰を追加。最大仕事の全条件を同じprofileで通すシナリオは残る。
2. [0010](t13-recovery-closure-0010.md) の `0d72997dc6` でPosterAのR2、`43e22c6194` で参加原資、`956bbba85f`〜`72148dd927` で `prepare_worker_payment_v2` と収録側の実receipt、元予約、未消費R、出力とfeeを照合した。部分精算後に旧Rは再使用できない。`4e4a30d975` と `be7b04bf79` は受取人ごとの支払行、用途別増減、実入力、返金と継続の出力番号、journalの一回更新を受理・正逆再生・再起動の各入口で照合する。**終了・全額の2件は実装残**。[原本別の不足](t13-recovery-closure-0010-terminal.md)に従い、①はA・Case・P・fraud・資本の終端、未払の帰属と消滅条件を確定する。交代時の新規権限Jと残余Uを根拠なしに追加しない。空receipt、期限到達、保存欠落だけでは解放しない。
3. [共有資料と容量](t13-material-retention-handoff.md) の②`ea348bb8bd`・`8b0858e526`・`94141b0c7f`・`562d0032f9` で `delivery::preflight` と明示した `--delivery-plan` の通信前消費を接続。`f6e081b36b` で①の常駐Job予約 `resident-job-delivery-v1.json` と同じ在庫から、`preview_resident_job` → `bind_resident_job` → `recheck_resident_job` → 選択済みEXECの取得と再実行に接続した。実行時計は明示した `.unix-v1.json` で原本と照合。③の外部Job署名は①`95d54742b1`で計画digestの検査と署名journalへの結合を確認した。独立拠点の網羅、実転送量、全資料種別、外部Jobと常駐workerの試行枠の共用は未完。入力欠落と容量不足を分け、実測と配置が揃った時に再開する。別計画の使用量は合算されない。
4. [0018](t13-recovery-closure-0018.md) の `5a44b957cf`・`d73dfe7358` は `palw_with_material_gc_cut_v1` で読者と未決の参照、再編可能な枝、世代を照合する。削除意図が残る場合も原本を取り直して判定する。`0bbe7eb7af`・`d069bfa37c` のMRF1は旧rawを読める。MRF1未対応版に戻す場合は旧形式の保全世代が必要。実割当と実空きの回復は検証担当が計測する。

②`2837933d38` の [初回EXEC観測](../../consensus/core/src/palw_user_status_v1/exec_observation.rs) は `palw_status_view_v1` のModelAllocationから `palw_model_allocation_with_history_v1` を呼ぶ。③は `models[].firstExec.measurement` と `firstExecPool.models[].measurement` の開設Aと専用枠の初回登録Jを読む。同じDAAでも別blockとBlueの順序を区別する。`a801e14285` で [常駐worker](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/measurement.rs) が候補時の親と受付窓、資源待ち、実準備と再読した登録を出力する。①③は同じA・親・offerを突合する。RPC単独では全workerの最初の機会Pは未観測でnull。通常枠先行や原本の保持窓外では消費済みの印だけで初回Jを補完しない。`0012/3.5/測定点` は接続待ち。

## ①へ渡す再開点

- TB1は②`cdb0176585` の [restart_receipts](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restart_receipts.rs) とsplit_dutiesで前任役務・独立回・予約・消費位置を照合する。初代も後継も、通常開始と期限後の復旧が共有する権利は一回限り。欠落時は元世代から再取得する。
- ①`0d85abaf0e` の受付と②`4d7a2180a1` の [check_debits](../../consensus/core/src/palw_state_v2/exec_carrier/restore.rs) でEXECの元hold、消費済みwork・slot、cursorを同じ前後差分から再構成する。PLANと通常受付の同一位置・同一取引は拒否。締切の残枠は元の枝・原期限・全予約で再計算する。
- ②`84ccdeb991` の報酬原本と `dc0a7a2163` の `native_last_round_partial_fifo_restart_and_boundary_reorg` で元Final、未払queue、40回目、部分約定、同時失効と返金を追う。①の将来見込、監視位置、未成熟額は使用可能原資に含めない。再開時に同一root・残高・次の一回消費を再照合する。

## 静的確認と受渡し

実装先端は `88f1c741e60d5cb70e0185c130e092797d5c6fac`。基点との差にあるRust 148ファイルをrustfmtの標準出力モードで構文確認し、`git diff --check` と仮マージで内容が変わるRustの構文確認を実施した。回帰関数は差分から追加61件、変更24件を抽出。台帳の回帰欄のバッククォートで囲んだ7文字以上の英小文字・数字・下線の関数名を3枝の定義と照合した。名前の存在確認は型や実行結果の検証を含まない。

台帳更新後の② `56da1f2eae25ac8467a56b17ed66ce6618e5d9c7` で `git merge-tree --write-tree --name-only <相手> <②>` を実施。下表の後の集計文書は納品先端で再照合する。

| 相手 | 先端 | 仮マージtree | 判定 |
|---|---|---|---|
| ① codex/t13-integrated | `95d54742b165daa0fd70455b12e720858469d66a` | `450875ff1e55a1e252c4160dd247445342cf4457` | 競合なし。②の実装88f1c741e6まで取込済み |
| ④ codex/t13-contract-closure | `61d47d36e91ba879737944708a9b5dc25ca56c81` | `90409d244b8c241ac70666abfd0db14da804556c` | 競合なし |

実マージは①が行う。受渡し先端は `git rev-parse codex/t13-recovery-closure` で取得し、①に既に含まれる変更は再適用しない。統合後に同じ原本と受理順で再照合する。型検査、ビルド、回帰実行、実DB・ノード、署名、送金、実測、独立監査、発効、配備、pushはこの担当の判定外。
