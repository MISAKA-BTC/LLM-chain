# T13 採掘・決済・再投資の引継ぎ　Codex②

2026-12-28。`codex/t13-mining-cycle` は `codex/t13-integrated` の `854591eeab602e74de3bd04ec05666e407a0edf2` から作成。`37691243a52ed5304d6edfd0d2417ec96ff8329e` と `083cac286c` の祖先関係を確認。作業場所は `/Users/wata/.codex/worktrees/llmarket-t13-mining-cycle/LLMarket`。この表の実装対象は下記の各コミット。実動の合否はすべて未判定。

[担当指示](t13-codex2-mining-goal.md)・[原則](../PRINCIPLES.md)・[RFC](../rfc/README.md)・[ADR](../adr/README.md) 0001〜0020・[既存の実装表](t13-rfc-implementation.md)・[起動条件](t13-mainnet-startup-handoff.md)を併読する。Devnet・Testnet・Mainnetで同一のworkerを使い、受付時のネットワーク、発効表、profileと元契約を固定する。短窓設定は隔離専用。MWA1は未採択。Mainnetの実値、公開発効、QF1 REVIEW_HOLD解除の決定は含まない。

## 起動前と選択台帳での確認

- 既存の常駐holder構成を使用する。独立Jobの並列起動は `minimal_services/authority/parallel_jobs.rs` の契約に従い、holderごとに異なる鍵・原資・保存域と認可済みテンプレートを用意する。1ノードの `--palw-tb1-holder-dir` に1つの運転設定。全6有償モデルを同時運転する場合は各モデルに対応する設定が必要。全7モデルの認可を同じ台帳から読む。台数・モデルID・当選を固定しない。
- 初期設定で `resident-mining-publication-v2.json` に必要な用途・lease・件数・保存量・手数料上限を入れる。新規の受賞用途は `{"award":{"max_requests":N,"session_max_requests":S}}` の形で、NとSはそれぞれ予約単位・会期単位の正のu16。全体の上限も有効。設定IDはparams・scheduleを含む。支払者が承認した `common-fees.json` の `ordinary-policy` / `resident-mining-group-v2.packet` のassignmentと一致させる。旧Final用の署名では追加用途を許可しない。運転途中で設定を差し替えず、後継者の範囲・支払者署名・使用済み額を引き継ぐ。
- 受賞担当は同一kaspadで `--palw-produce`、BASE鍵、必要なbond、riders 0、`--palw-heartbeat-miner-address`、`successor-peers.json` を使用。`MISAKA_HEARTBEAT_PALW_PACKET` はholderのpacketNameと同じパス、`MISAKA_MOE3_SOURCE_REQUEST` は専用キューの既存ディレクトリにする。`--palw-moe3-source-only` も利用可能。`MISAKA_PRIVATE_SOURCE_ONLY` との併用は不可。設定は通常の初期認可で完了し、個々の要求、署名済み取引、再送ファイルはworkerが生成する。
- 静的検査は `daemon` → `resident_preflight::inspect` → `Worker::open` → `require_operation_policy`。選択時に候補DAA、選択親、state root、import epoch、publication generation、発効・停止、実UTXO、ロック、元期限を再検査。IBD移行中、読取不能、観測点の変更時は該当判断をやり直す。未選出の役務、応答、伝播、自然当選、後続Workは運転開始前に確定できない。

## 通常経路と復元

パスの起点は [holder](../../kaspad/src/palw_tb1_holder/successor_exchange/)、[報酬](../../consensus/core/src/palw_state_v2/moe3_award.rs)、[履歴](../../consensus/core/src/palw_fast_worker_v1/minimal_review/award.rs)。節番号は対応するRFC。

| 項目と根拠 | 処理入口・入力・永続化 | 不成立時の処理と外部確認 |
| --- | --- | --- |
| B01〜03　0007 §§1–3,5–7,11–14、0012 §§1,3、0014 §§2,7 | `fast_cycle/jobs/models::eligible` が `class_ids`、GenesisまたはBFT YES、共通停止、artifact、descriptor、tokenizer、TIR、MOE3、W上限を照合。署名済みテンプレートで `funded_fast_job` の既存の配賦・予約・価格検査へ進む。 | 停止した対象の新規作成を保留し、復帰時に再評価。既認可の仕事を再投票しない。`selected Job models`、offer ID、初回と通常配賦、使用済み予約を選択親で照合。 |
| B04〜05　0010 §§8,10、0015 job-pipeline、0018 §§4,9 | `fundable_once` が保留、署名済み、未署名の順番を保存。v1も復元。`job_preflight` と `funded_resident_group` は選択・virtual、pool、bond、手数料、資料・収録容量、3種類のMass、原本保持量と検証枠を検査。`Policy` と `fee_scope/debits` が組の全入力を照合して予約。 | 競合・枯渇時は独立原資を巡回。失敗した書込みは再照合まで保護。`action`、`binding`、入力、署名済み原本、支払台帳を照合。選択台帳側でも競合する受付は一回に限る。 |
| B06〜09　0004 §§4,5,12、0006、0008 §§2–5,7,9、0009、0011、0017 | 準備済み回を `funded_fast_cycle`、`resident_mining::next_plan`、`original_turn` で消費。原EXEC・slot・署名済みJobから推論、Original、Claim、`funded_minimal_review`、資料提供・反証、Court、Finalへ。`resident-mining-group-*`、action原本・送信履歴、役務割当、公開資料と原期限を保持。 | G14は選出席の完全再実行を要求。最小検証GC2は元契約の独立Gate Cも要求。標準G14・旧契約を混同しない。停止時は正規の代替、応答期限、事前認証済みの回復権に従う。親変更や署名後停止では元のgroupと署名バイトを照合。露出済み資料を次の試行に流用しない。 |
| C01〜02　0004、0015 §§2–6,10,11.2とt13-source-clock | `Lane::Award` → `AwardWorkV1::read` → `palw_minimal_reward_source_quote_v1`。選択Final、元審査・Court、4 roots、Work、Attempt、Ticket、登録文脈、凍結target、EXECと予約の早い方の期限を再検査。支払者の3取引を事前見積。BASEが同じ親・候補DAAで準備済みなら要求枠を記録し `{parent}.json` を公開。 | Final、要求、自然当選、選択済み原資、受賞を別判定。落選は元の有限枠で巡回。`.session-*`、`.source-*`、`resident-award-slot-*` の既消費を引き継ぐ。親別要求を上書きしない。選択coinbaseのClaim・subsidy・宛先が一致した直後の子で実予約し、marker・登録参照・Work開示をheartbeatで提出。`moe3_award_owns_consumption` で一回性を確認。 |
| C03〜04　0015、0016 §§4,5,9,10,12、0017 | 固定手数料契約は暫定Finalで権利を拘束。Court、後続正規Work・異なるEXECの深度、費用確定を経て発行。旧繰延は受賞後もLockedを維持し成熟時に解放。`moe3_award::apply`、`check_moe3_funding_headers`、`check_moe3_maturity_utxos`、`ImmediateCustody` で原資・残余・受取席・支払と未払を突合。 | heartbeatと経過DAAでWorkを加算しない。原資ブロックと受理子を区別。50/20/20/5/5は元契約の整数配賦。購入予算を一度だけ内部購入に使い、POSITION、LP、端数、役務、返戻、未発行、Burnを別集計。`reward claim=`、`moe3_gc2_award_observation`、決済位置と実UTXOを照合。 |
| C05　0015 low-activity-settlementとjob-pipeline、0016 | `funded` → `observe_income` → `observe_reinvestment`、`observe_spends` → `income_job::observe_job_payment`。`service_income` の受取人、開始ブロック、額、出力数、用途、成熟を確認し通常のJob支払に使用。`confirmed_change` は別の認可と深さ制限。 | 合算出力は1入力。原Claim別持分、実支出、手数料、釣銭、後続offer、正確な署名済み取引と受理子を追う。`autonomous-job-payment-{id}.json` の `accepted` と同じ選択親・epoch・世代を照合。`matchingClaims` で同一モデルを区別。独立原資での再開はB05。 |
| C06〜07・D11　0018 §§4,9,10、0019、0020 §4 | `qf1_source_inventory_page` で未決Courtに加えて未使用の受賞権に必要なOriginal・EXECの位置を保持。pruning、checkpoint、IBDで検査済み資料と支払履歴を復元。ローカルの支払認可と署名原本も必要。 | 選択枝が変われば再観測。受賞を残して支払が戻っても `unconfirmed`、履歴待ちは `unavailable`。過去の観測から支出権を再生しない。閉じたCourtの不足資料は元の2位置から再取得。進行中のCourtは元の必須資料を要求する。 |

## 変更コミットと回帰の入口

| 対象 | コミット（同じ行の左から順に関連変更） | 主な回帰名 |
| --- | --- | --- |
| モデル・次Job | `3984d7b612` `5bb0e6c10e` | `selected_models_keep_one_holder_per_authorized_template_and_resume_after_pause`、`repeated_signed_offer_yields_one_unsigned_probe_across_restart_and_intake_pause` |
| 支払・排他 | `af68fe5a63` `37fbd12070` `7d68ffa7f8` | `resident_group_checks_both_views_and_propagates_payment_read_errors`、`independent_journals_contend_as_whole_groups_and_reopen_only_exact_debits`、`independent_process_refuses_duplicate_debits_and_restores_after_exit` |
| 原本・期限 | `ec2b421ed2` | `every_publication_stops_at_either_exclusive_clock`、`same_payload_id_cannot_hide_a_changed_fee_signature_in_the_outbox`、`replay_keeps_signed_duty_and_inputs_without_sealing_other_jobs` |
| 受賞候補・元契約 | `aa2bc87725` `ba5c5ee3fd` `c1888f5a16` | `award_cannot_outlive_either_original_deadline_or_borrow_a_sibling_window`、`missing_selected_job_cannot_trigger_history_or_source_requests` |
| 永続要求枠 | `b0fdf301d1` `704ba359af` | `cli_source_grants_and_parent_pin_are_shared_across_resident_turns`、`stale_publication_retains_both_kinds_of_partial_grants_without_recharging`、`lost_producer_queue_never_refreshes_payer_allowance` |
| BASE・heartbeat・復元 | `4ba7556837` `d34de6226b` `e199f6a72a` | `request_budget_waits_for_current_producer_readiness`、`award_packet_binds_the_claim_and_requires_embedded_registration_and_work` |
| worker、認可・事前検査 | `0d7b3782c6` `a2f0b6e658` `98e8739142` `2b48d8773d` | `immediate_child_preempts_request_rotation_but_retries_share_the_mailbox`、`signed_final_authority_cannot_create_a_source_allowance`、`source_requires_same_claim_amount_and_actual_destination`、`no_grant_can_make_a_missing_or_incompatible_producer_ready` |
| Court解放後の復元 | `52e32fbcbd` | `award_inventory_keeps_original_locators_without_a_court_body_until_the_signed_due`、`released_award_refills_only_its_two_locators_and_never_repairs_an_active_court` |
| 決済・監視 | `eb7dbc4f2e` `83216c2b6f` | `selected_coinbase_waits_for_child_then_preserves_locked_source_until_maturity`、`deferred_plan_checks_each_seat_and_integer_remainder_before_payout`、`immediate_v2_before_minimal_keeps_the_actual_change_and_no_alternate_burn`、`reward_watch_reopens_at_restored_or_disconnected_award_without_producing_a_spend` |
| 再投資 | `4357c68aba` `f18f09eca1` | `pooled_income_debits_one_slot_once_and_never_repairs_a_missing_or_aliased_receipt`、`direct_job_requires_the_unique_original_carrier_including_witness`、`returned_input_revokes_the_job_while_missing_history_remains_unknown`、`missing_debit_and_seal_cannot_turn_signed_change_into_a_fresh_input` |

## 実装境界と検証待ち

- ②の共有ファイル変更は `jobs.rs` の選定・巡回、`funding.rs` の支払・配信、`ConsensusApi` の選択履歴、通常producer・heartbeat・daemonの受賞接続、常駐認可型の末尾追加。①のTB1・乱数・役務交代・毎秒EXEC・板、③のUI・CLI・Wallet・WASM・外部RPC、④のGenesis・発効表を利用する。最終統合は①。③の `miner_series` と `follow_on*` の割当、署名済みClaim、支出上限を照合し、`continuous_awards` と `series_award_receipts` では同じ選択親・受賞・受理子を別途確認する。これらの実行を常駐workerの前提にしない。
- 追加実装が必要と判明した②の接続箇所は上表で対応。ホスト内排他は64bit Linux/macOSで同一実効UID・同一一時ディレクトリの稼働中の支払台帳を対象にする。OFDロックが使えない場合は新規予約を停止する。別ホスト、別UID、別名空間、停止中の台帳には独立した支払権限を割り当てる。複数ホストの事前確認は全holderの公開設定で行い、最終的な二重受付は選択台帳で拒否する。秘密鍵や台帳を複製した複数ホストの相互排他を保証しない。
- 実値待ちは公開Genesis・発効表、モデル資材、認可済み署名者・支払者・金額・回数・保持量・参加席・独立原資。Minerの受取はPOSITION。現行の最小検証契約で直接再投資できる役務収入は適格なBFT受取分。手数料返戻、未発行分、未成熟分、POSITIONから新しいMISAKA支払権限を作らない。認可や予算を使い切った場合に自動増枠しない。
- 静的確認は `rustfmt --edition 2024 --config skip_children=true --emit stdout` による変更Rustファイルの構文読取り、`git diff --check`、`git merge-tree --write-tree` による競合照合。型・リンク、回帰の成否、実台帳、タイミング、自然当選、公開再現、独立監査は未確認。ビルド、試験、実DB、署名、支払、配備、pushは②の作業外。
- 検証担当は統合版のcommitと埋込み版・SHA256・profile・実値を固定し、型検査、回帰、通常起動時のPreflightを行う。[46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を各会期の開始前から全行記録。初回Final、4ノード一致、6有償モデル、全席停止と回復、6交代と第7世代、同時Job、自然落選・当選、拘束・成熟、受取UTXO、再投資、後続Job選択受理はそれぞれ独立判定する。600秒は推論開始間隔を計測。B04は同一原資・異なる原資の競合、C06は支払のみの巻戻し、D11は同じ入力と履歴での3網の差も記録。手動介入や別会期の実績を合算しない。未実施・部分・失敗には証跡先、理由と再開条件を残す。

## GPT APIの利用記録

共通Agent Graph、GPT-6.3 Astra、公開可能な合成例のみ。担当ごとにプレビューと送信ハッシュを照合。実装案はimplement / xhigh、別会話のレビューはreview / high。全10件completed。入力1,545、出力80,770、うち推論43,302、共通台帳費用合計3.243160 USD。回答の自動実行なし。回帰コードと採否は各担当が手元で判断。独立監査は別途必要。

| 担当・工程 | 入力ハッシュ | 入力 / 出力（推論内数） | 採否 |
| --- | --- | --- | --- |
| 主担当 implement | `81b742944e4497d592a364cac0d4688274dd46c302d2fcc55c44fcd44ee2e1b3` | 106 / 12087（7822） | 原本と観測の分離、有限再試行を採用。追加DBは不採用 |
| 主担当 review | `766cb640fa0f9e23b03ecab063c2fd69de09cd39c27cb3155029c507dba3d499` | 129 / 4643（210） | 部分予約の保持、巡回、世代再確認 |
| activation implement | `176eade4f3d5172efd5aee89d348cf80bec9f60280fa1bdf8a3e3436cfb50682` | 112 / 14023（8706） | 既存記録からのUTXO復元 |
| activation review | `5c2ff1fe14b6036df79785c8a0a1d77077a1f4514a57931670b76ad6f662f196` | 161 / 1387（545） | 未受理coinbase、重複原資、席別端数 |
| activation review | `bc12aed99cf6c90b3127b6cc80551b81d64beecf54c65a93dba8d6f1f7e1453c` | 127 / 1620（321） | モデル世代と停止・再開 |
| genesis implement | `fc4101b7993d357a39f657a9a9c560142c791c4432346907b917b3154a65b284` | 185 / 16400（12310） | 合算UTXOの帰属 |
| genesis review | `f8081a62f8767d8965f7ce6c260cd4e2f97d358054874d44cec444e2a3f2e399` | 219 / 8351（1006） | 原本・再観測・対照条件 |
| registry implement | `41aa0b7b3ed04cc246f9291d26ae1310725ab8189076adc1de65851917f07240` | 141 / 16278（10898） | 巡回と署名原本の固定 |
| registry review | `2bef2c80ba05464030f8db2f3f01edf5d8132ec4eb03180d916dc16236df2629` | 172 / 1060（195） | 台帳のみ残存。回答未保存のため不採用 |
| registry review | `f33bb3ffe45300bdf795df8aff46ed2937f868a2b8aaea856263b388e334a529` | 193 / 4921（1289） | 競合と中断時の回帰、キュー互換 |
