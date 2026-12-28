# T13　注文原本、返金債務と署名中断からの復元　clients59

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[20組のRFC・ADRと46項目の対応](t13-client-completion.md)、[clients58](t13-client-ordered-writers.md)の追補。両方とも専用ブランチ `codex/t13-complete-clients`。以下の期待値と回帰は検証担当向けで未実行。合意状態・発効条件・公開設定は変更していない。

|対象|統合元 → 直前版|今回のローカルコミット順|
|---|---|---|
|LLMarket|`79663c7f69` → `435e6a70bdb900fefc545d3bd10eea165b64cc81`|注文 `5017d137c1236e6e404b52e26fb16ade5c1b89a3`、登録 `a21e8ad502565b19c383531580ce25452b7405b6`、Falcon `7257b0083d066e18855035c66c0d9ec27c738883`、返金 `8b3a04faf0093227dbfea005cafa5466d1d49e25`、候補再照合 `f7ef80a7cf79197950997656960c20b46494a6dc`|
|MISAKA-Studio|`4a7c01ef3b` → `90d917a932a2cee7c68b8fcda7be5ff7ef614bd9`|注文・表示 `95cb2adb6653a8e8f157a0ef8d79cca60869ad54`、登録 `04abf94baac99edd5d55a678be65729cca9b73a5`、返金 `8f53e0f6f4c01165af8192ff033be991ddb61c07`、競合回帰 `e35858688c000d448846ee5842e821d6d36bfd50`、手順 `de45d197f692897ca41c95a64cfcd15388b61243`|

## 市場・資産　RFC・ADR 0015、0016、0019　C01〜C07、D01〜D04・D10・D11

1. [position-receipt --operation](../../misaka/apps/cli/src/palw_position/journal/observation.rs)で元の署名、格納元と位置、選択受理、子、前後rootを固定する。上場中の同じ署名者に通番5の注文2件、通番6の取消2件、通番7の移転を置く。GC2の正規順で前後から成立列を照合。[注文行](../../rpc/core/src/market_action/effect/assets/sequence/consumed.rs)の注文IDと取消取引が両方残れば、該当する2原本を固定して[全区間](../../rpc/core/src/market_action/effect/order_trace.rs)を再照合する。limitは自身、取消・差替は元注文を `orderRecord.orderId` に結合。欠落は他方が成立した根拠にしない。曖昧、旧順序、過剰候補、途中残高を再現できない場合は個別額を保留する。
2. 買い5ロット・刻み100の50,000 sompiと取消による解放を別々に確認。売りの15 atomsを拘束・解放し、その後3 atomsを移転。初期14なら途中の拘束が成立しない。最終差額だけで受理しない。既存v2の一意な順序は旧digestを保ち、追加の注文行を必要とする場合は行の種類・IDも固定する。
3. [資金付き買いの返金](../../rpc/core/src/market_action/refund.rs)はlimit・replaceの元取引が通番を消費せず、受理直前に債務がなく、直後に同じ取引・受取人の全額が一方の台帳だけにある場合に限る。同じIDで成立後の取消も返金されるため、返金行だけで不成立を推測しない。5ロット・刻み20は10,000 sompi。既存のpending payoutなら `coinbaseQueue`、補助表212のMOE3 v1繰越なら `deferred`。件数と上限、取引ID、受理時blue scoreを照合する。DAAとの混同、二重計上、桁あふれを拒否。受理時点の債務と、現在の未払い・支払い済み・利用可能残高を区別する。
4. [読取RPC](../../rpc/service/src/resident_observation/action.rs)の `getPalwFenceSchedule` に `moe3-funded-refund-v1` を追加。公開Queryと選択履歴の検査は既存と共通。v1・v2の照会に返金行を要求しない。CLIは既存の `actionCheckpoint` と任意の `orderedActionCheckpoint` を保ち、追加の `refundActionCheckpoint` があればこれを再照合する。SDKの [ActionCheckpoint::parse と read_action](../../rpc/core/src/market_action/client.rs)、wRPCの `getMoe3ActionReceipt`、Wallet・WASMの [rememberMoe3ActionReceipt と observeMoe3ActionReceipt](../../wallet/core/src/utxo/context/market/receipts.rs) で同一のローカル原本と別に保持した取引IDを使用。再起動後は保存した参照とIDで読む。候補が競合する通番では同じ候補列と注文行が必須。元の通番が区間外でも追加応答が矛盾したら拒否。新しい原本を旧応答で代用しない。
5. 署名原本とbodyの一致を二度の同一公開状態の照会で挟む。切断、同一URL再接続、同じ先端で世代変更、枝の撤回、原受理の再選択を順に確認する。旧応答で再照会できなければ追加照合は不明。Studioはローカル原本をブラウザに渡さず、金額を整数で再計算し、受取人、受理位置、rootと公開世代を照合。返金UTXOの受領は不明のまま。別の送金、再送、入力解放を許可しない。
6. 回帰は `greedy_positions_agree_with_every_small_serial_subsequence`、`indexed_originals_resolve_listing_ties_and_replay_the_later_debit`、`retained_order_record_is_part_of_the_original_writer_digest`、`refund_journal_and_pending_payout_are_mutually_exclusive`、`skipped_bid_needs_a_new_exact_obligation_at_the_accepted_score`、`refund_pin_reopens_only_the_original_obligation_at_the_selected_root`、`ordered_action_uses_the_same_public_query_and_checkpoint_gate`、`wasm/tests/t12-wallet-rollback.cjs`、Studioの `position-observation.test.ts` とruntimeの原本除去。

## Falconと支払　RFC・ADR 0001、0016、0019　D01〜D04・D09〜D11

- [falcon register](../../misaka/apps/cli/src/paid_submission/falcon.rs)で所持確認を完了し、手数料署名の開始前に中断する。明示的な `--continue-funding` だけが未着手の手数料署名へ進む。所持鍵と `--resume` は併用不可。保存済みの専用権限、既存の口座枠、選択親・root・送信先・条件、手数料操作と入力予約を再照合する。旧形式、権限欠落、既に署名段階に入った入力では開始しない。送信には別に `--submit` が必要。従来の `--resume` は署名し直さない。
- [共有予約](../../misaka/apps/cli/src/paid_submission/grant_book/shared.rs)への参加前と再開時に手数料入力の意図、保存原本と所属を照合。旧記録に入力がなければ原本が必要。EVMの受領照会は `--remember` で保留・包含・スキップ・受理・撤回の観測を保存した後、接続先や送信前の記録が戻っても再送を許さない。読取専用の確認は保存しない。
- 回帰は `falcon_continue_funding_is_explicit_and_never_loads_the_possession_key`、`completed_possession_reopens_only_one_fee_stage_and_never_a_dispatch_grant`、`observed_falcon_delivery_blocks_the_original_ready_marker_after_disconnect`、`falcon_join_checks_fee_intent_before_membership_and_after_reopening_a_shared_book`、`old_carrier_requires_saved_bytes_when_the_fee_point_was_not_recorded`。

## 外部採掘・役務とモデル　RFC・ADR 0004〜0011、0015、0016、0018、0019　C01〜C07・D07・D09〜D11

- [mine-paid-series](../../misaka/apps/cli/src/paid_submission/registration_resume.rs)で後続Jobの登録署名後、送信前後に選択履歴を変更する。別の後続Jobへの差替え、元の準備消失、原期限切れを分離する。予約・見積り・追跡側が別Jobを固定しないこと。待機通知 `registration_reconciliation_pending` で `assignment-detached` と `preparation-absent`、当初期限と再開条件を確認。親、元の割当、登録取引、準備と権限が揃うまで同じ原本を保つ。期限後の再署名なし。
- 再起動後に `--inspect-rewards` の `seriesJobs[].registrationRecovery` とStudioの保存結果を比較する。選択親、DAA、登録取引、元の割当、期限を照合し、次の結果で一時通知を消す。モデルは同じ接続範囲の同一モデルで承認と期限を比較する。失効、未取得、PNG破損、遅れて完了した旧画像を区別し、保有額を残す。BFT承認と画像ダイジェストはノード・CLIに依存する。
- 回帰は `detached_miner_waits_for_both_original_assignment_and_authority`、`signed_registration_watch_is_read_only_across_submission_and_reselection`、`registration_wait_keeps_the_original_deadline_and_never_authorizes_a_signature`、`relative_follower_waits_for_the_target_job_pin_without_writing_it`、`capacity_quote_cannot_substitute_a_successor_or_pin_it_before_mining`、`signed_successor_never_recreates_a_missing_or_different_binding`。Studioは `paid_review` の登録待機と再選択、worker再接続、モデル表示の回帰。手順は同リポジトリの `docs/ledger-observations.md`。

## 残件と検証の境界

- 残らない途中の注文、複数の成立列、返金後の個別入金は、原取引と状態遷移・支払先出力を結ぶ記録がない範囲で不明。本体・復元担当に原本位置、前後root、途中の拘束と解放、payout keyと対応するcoinbase outpoint、選択枝の撤回履歴、Pruned時の世代照合を引き継ぐ。残高増減やキューからの消失を受領に換算しない。
- 独立復旧・一般旧資産は本体の採択と発効、申請・異議・裁定・後継者・制限原資・旧権利別の受領と撤回履歴に依存する。外部履行は [review_delivery](../../misaka/palw/sdk/src/external_fulfillment/native.rs) に保護履歴と提供者の認証済み観測が揃うまで未確定。共有予約未参加の別ホームや全記録同時巻戻しの排他を保証しない。RFC-0013は提案段階。
- 静的確認は差分の空白、祖先、変更したRustの構文読取まで。ビルド、型検査、回帰実行、独立監査、実DB、署名、支出、公開操作、配備、pushなし。隔離会期を開始しておらず[46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同一版で開始前に全行を計画し、全6モデル、6交代と第7世代、BFT全席停止、並列Job、復旧、経済、市場、同時負荷を照合する。初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、無人後続Job受理、全体完成、公開再現は別判定。別会期の実績を合算しない。

## GPT API利用記録

各担当が公開可能な合成入力を確認し、GPT-6.3 Astra highでプレビューと送信時のSHA256を照合。4件完答。各git-dirのclients59に担当別記録。回答の自動実行、独立監査への算入なし。

|担当と工程|SHA256|入力／出力（うち推論）|採否|
|---|---|---|---|
|main review|`7dd23067ff1e21018dd5a90223745df5497afe340f2794264402ee229940a051`|169／7079（558）|確定した注文IDによる全区間の照合と小規模全列挙を採用。部分的な勝者推測は除外|
|position tests|`589a706f85dbc1541c2c8437ce1664e843d5339dba33f0d33008ed4c87071604`|138／3870（1186）|元割当の再選択、競合と原期限を回帰に採用|
|wallet review|`c2b249211a255cd60b3b6db74298248b246ef1306266f2c178ac81e8741d4f19`|142／3759（162）|署名段階の分離を採用。所有移転と再署名は除外|
|studio review|`16323b3c6c32ec3e08e489363c3dfe3106252e7445318015d7b0d4610c9bdd64`|126／3359（144）|遅延表示の破棄と保有額維持を採用。取得失敗から失効を推測しない|

入力575、出力18,067（推論2,050を含む）、計18,642、推定0.727280米ドル。
