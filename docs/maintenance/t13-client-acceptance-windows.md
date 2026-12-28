# T13 クライアント　受理期限、旧資産の受領、3ピアの報酬照合

2026-12-28　Codex③ clients69。専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)、[全20 RFC・ADRの対応](t13-client-completion.md)、[前版の返金・口座・後続Job](t13-client-bid-refunds.md)、[Studio手順](../../../MISAKA-Studio/docs/ledger-observations.md)。T13は新規Genesis。同一網の旧契約とその原期限を維持する。T12のDBや資産を引き継がない。合意、公開条件、鍵・予算の権限は変更していない。

|対象|分岐元 → 今回の開始点|実装の適用順|
|---|---|---|
|LLMarket|79663c7f69693ff20e50f08080cf0cbb59b5d91b → 93877455333c5909b6156c5483f0e2ad178b0436|7abf375d04 期限、50ed9c171c 旧資産、2b8b27c92d 送信、4198b81062 後続、c8336b8be3 原因、23f1ba4214 世代、8caefbdcfa 3ピア、722d9d78b8 役務支払|
|MISAKA-Studio|4a7c01ef3bcaef6707a5604246c0b8cffc78a7d5 → 945b3431db0f26a2f662079e6a84d6d2643716d7|46ac8b0 期限、0bd9f9b 後続、dac831e モデル、10e9de4 手順|

## 通常操作と再読

### MOE3　RFC-0015、0016、0019

1. CLIの position-receipt と RPC resident_observation/action は、署名済み原本、掲載元と位置、受理ブロック、確定する子、前後root、同じGC2実効順から AssetRows を取得。対象支払人の通番で、注文索引から成功を固定後も複数候補が残る場合だけ `compare_with_windows` を使う。
2. `orderedWriters[].windowRecord` は元の受理DAA、種類、署名期限から不成立を示す。移転・委任・承認は native の売却窓を使い、期限当日と残り4,000は有効、期限超過と4,001以上は除外。指値・取消・差替えでは期限超過だけを使う。矛盾した注文行は保留。全額返金で除外済みの買いには返金証拠を優先する。除外後の通番列と個別資産効果を再計算し、確定できない行は不明。期限から返金、出金、成功額を生成しない。
3. 新証拠が必要なときだけ `moe3-action-checkpoint-v6` で受理DAA、順序、未確定ID、注文・返金・期限を一緒に固定。SDKの ActionCheckpoint と read_action は `moe3-action-acceptance-v5` を要求。旧照会・旧保存点は従来の意味を維持する。Wallet／WASMの rememberMoe3ActionReceipt、observeMoe3ActionReceipt とStudioの position-observation で再読。再編時は元の撤回を確認し、同一先端の世代変更では成功・失敗とも破棄する。金額と期限は整数で扱う。

### Falcon口座　RFC-0001、0018、0019

Wallet Coreの UtxoContext と WASM で `rememberPqAccountAt(contract, owner, block)` を呼び、信頼した契約・所有者を保存点のハンドルとは別に保持する。現在の assetDetail と、異なるブロックであれば migrationAssetDetail を保持。二つの詳細と外枠のためPQ専用の上限を272 KiBとした。通常支払・市場の上限は不変。以前の先端のみの保存点は同じ形式で再読できる。

再起動後に `recheckPqAccountAt(contract, owner, handle, block)`。前回の観測先端が外れても当時の受理ブロックが残り得る。撤回経路、元ヘッダ、元受領の再取得、現行の親と世代を照合する。accountHistory.positionMigrationHistory の retained、withdrawn、added に受取先、creditedAtoms、拒否結果を分けて返す。比較は指定した2ブロックだけで同一取引が別枝で再受理された場合も別の行。期間全件、移行完了、復旧成立、支出権限の判定には使わない。資料欠落時は元のハンドルを保全する。

### 外部採掘・役務　RFC-0002、0004〜0012、0015、0019

- follow-paid-claim のG14・Final・受賞は確保済みの同一送信枠をグループ全件で共有する。Original・PANELの新規枠は送出直前に確保。送信先、親、接続・公開世代、保存原本、署名journal、送信枠と開始記録を再検査する。mempoolで署名・massまで一致する行は送出を省略する。選択受理は別に実効受理列と元ブロックで確認。競合、破損、安全停止を無視しない。非対応の旧mempool照会と型のない応答は肯定証拠にしない。受付拒否文言による再送分岐を除去。AlreadyConsumed は選択履歴を照合し、旧拒否は有界な再読後も未確認なら送信を保留する。
- `mining mine-paid-series --quote` と `--inspect-rewards` は同じ manifest、genesis、元Claim、Original SHA256、監視上限、EXEC credit要否、既存の許可と受賞記録を照合し、新たな認可を作らない。targetWaitReason で原本不足、許可取得不能、許可変更、履歴等の照合不能を区別。親・root、旧受賞と現在の受賞、予約失効、成熟、EXEC creditを別々に表示。Studioは欠落した読取に前回の肯定結果を流用しない。registryAtParent は元契約とは別の現在の登録、YES参照、停止、BMR1、採掘可否。YES参照の欠落を不採択と解釈しない。
- 3ピアの比較は既存の単独照会に追加する。主接続の `--rpc`、`--expected-reward-peer UUID`、`--manifest`、`--manifest-sha256`、`--outbox`、`--inspect-rewards`、`--checkpoint` を指定し、別々の `--compare-reward-peer UUID=ENDPOINT` を2件付ける。役務UTXOには `--service-recipient`、指名した再投資には `--service-successor CLAIM=OFFER` を追加。異なる3つのP2P IDと接続先を固定。運用者の独立性は別途確認する。新しい照会は `paid-series-three-peer-v1`。既存の単独応答は比較用の外枠を追加しない。
- 3接続で独立に同じ原本とcheckpointから読取。各ノードの世代は当該読取内で固定し、数値自体の横比較をしない。先端、親、DAA、root、契約がずれたときは differentSnapshot。各観測の一致はその時点の診断に限る。役務支払は受賞より後の先端を許し、別途UTXOのroot、支払、消費、後続Jobを照合。受賞確認後の支払先端の変化を最大2回再読し、未確認時は支払・手数料・後続を破棄する。4台実証や別の4読取先の外部支払を代替しない。

## RFC-0019 今回の要件台帳

[正本](../rfc/0019-clients-rpc-and-diagnostics.md)と[判断](../adr/0019-clients-and-cause-preserving-diagnostics.md)。下記は今回追った14件。静的に対象経路を確認した10件、実装残1件、接続待ち3件。全20 RFCの完了率を意味しない。各行はT13の現行設定で当該受付契約が有効な場合に限る。§5.1、5.2、暫定決済の公開発効は保留。前版の[操作表](t13-client-operations.md)、[市場](t13-client-position.md)、[支払・認可](t13-client-wallet.md)と併読する。

|要件ID|版と境界、入力・権限・時計・上限|通常入口 → 消費先|保存・復旧、外部観測と拒否理由|未実行回帰と期待値|実装commitと判定|
|---|---|---|---|---|---|
|0019/1/外部認可|有限series、manifest・対象Claim・既存許可|quote、inspect-rewards → observe_target|読取前後の元原本と許可を照合。記録が違えば不能|reward_target_inspection_never_creates_or_replaces_a_series_binding で新規作成なし|4198b81062 実装確認|
|0019/2/受賞後の段階|受賞・成熟・creditと監視上限|Target::observe → paid_quote::target、FollowTargetDetails|旧受賞と選択受賞を区別、枝変更でcreditを消す|target_branch_replacement_never_inherits_credit_or_a_fresh_payout、target_maturity_is_separate_from_credit_and_local_completion|0bd9f9b 実装確認|
|0019/3/提出拒否|応答型、取引ID、有限再読|submit_connected → carrier_recovery|拒否の文字列で再送しない。元の診断を維持|carrier_recovery_is_typed_and_never_promotes_a_legacy_refusal_to_transport|c8336b8be3 実装確認|
|0019/5.1/グループ予約|署名列、送信先、親、原期限、既存の最大4枠|selected_replay → CarrierDebit、Dispatch|部分送出では予約を戻さない。古い完了で上書きしない|predebited_claim_members_share_one_reservation_across_an_interrupted_publication|2b8b27c92d 実装確認|
|0019/5.1/送出直前|各署名済み取引、接続世代、mass|submit_connected → mempool照合、before_carrier|一致行だけ保留。破損や異なる原本で停止|pending_carrier_suppresses_only_an_identical_member_and_never_proves_selection、typed_mempool_fault_preserves_the_cause_and_stops_the_group|2b8b27c92d 実装確認|
|0019/6/選択点の比較|3接続、独立のUUID、同じ審査点|peers::inspect → inspect_one、compare|診断のみ。先端ずれと個別事実の相違を分離|three_readers_require_distinct_identities_and_explicit_targets、peer_clocks_are_local_and_service_may_advance_independently_of_the_award|8caefbdcfa 実装確認|
|0019/9/競合通番|GC2、整数期限、実効順、同じ支払人|AssetRows → read_action、Wallet、Studio|v6で原本と受理位置を固定、旧版の不明を維持|acceptance_window_excludes_only_dead_candidates_and_does_not_create_a_refund、deadline_and_refund_can_jointly_identify_one_of_three_candidates、window_pin_binds_accepting_daa_and_rejects_legacy_or_rewritten_exclusions|7abf375d04、46ac8b0 実装確認|
|0019/DAG/応答世代|同一先端と公開世代|source_hint、observe → read_action_at|履歴不足・破損診断も古ければ再読|stale_publication_discards_success_and_corruption_diagnostics|23f1ba4214 実装確認|
|0019/認可/旧POSITION受領|同一網・所有者、任意の選択2点|PQ detail → Wallet、WASM|前回先端の撤回と受領の維持を分離|pq_migration_rechecks_the_original_even_after_its_observing_tip_detaches、pq_migration_retreat_compares_the_accepted_block_to_the_removed_suffix、pq_migration_reacceptance_reports_withdrawn_credit_and_new_refusal_separately|50ed9c171c 実装確認|
|0019/無人循環/支払世代|役務出力、現行受賞、支払後の親|Review::inspect → successor::attach、close_attempt|当該支払の再検査後にだけ後続を表示|unchanged_award_does_not_certify_a_replaced_service_generation、successor_binding_error_is_reported_only_for_a_stable_payment|722d9d78b8 実装確認|
|0019/11/モデル別規則|現在と受付時、rule世代、発効境界|gc2Execution → Registry、RemoteMinerPanel|原登録と現況を別表示。全runtimeの適合と更新理由の網羅は残る|duty_keeps_original_clock_and_selected_claim_without_inventing_legacy_seats で親違いを拒否|8caefbdcfa、dac831e 実装残。④の発効版と照合|
|0019/認可/独立復旧|発効済み申請、取消、資格、後継支出|本体 → pq_account、authority|同一網の認証済み履歴が必要。凍結から復旧を推定しない|pq_recheck_never_carries_a_withdrawn_freeze_into_the_current_authority。後継支払は未接続|50ed9c171c 接続待ち|
|0019/暫定決済/途中注文|同じ受理内の複数約定、取消、差替え|注文索引 → market_action/effect|一意でない額は保留。途中状態が必要|position-observation.test.ts で合計から補完しない。個別の中間行は未接続|7abf375d04 接続待ち|
|0019/暫定決済/外部履行|依頼別の外部受領と保護台帳|market-payout → 支払照会|外部受領・保護台帳不足は未確認|前版の依頼ID復元と外部受領の再読。提供者との実照合は未確認|[clients67](t13-client-shared-writers.md) 接続待ち|

## 統合時に保全する処理

統合先 `460dfa9ac0ac5d8d507f1114b703262286ad877e` を読取専用で参照。実装末尾 `722d9d78b8c64a476992bda7f23776023c8b090d` との git merge-tree で下記7ソースと PLANS.md、t13-rfc-implementation.md が競合。7ソースをメモリ上だけで次のように合わせ、構文を確認した。実マージなし。両方の管理記録を残す。統合先が進んだ場合は再確認する。

1. `series_award_receipts.rs` と配下 `payments.rs` はこの組合せでの競合部分を③版にする。統合版の confirm_award_cut、close_attempt、保留中の出力の検査を既に反映した。award_daa を引き渡し、clients68の非同期 successor::attach に node、report、view、award_tip、award_daa、import、award_generation を渡す。peers::inspect が結果を出力し、inspect_one は値を返す。
2. `rpc/core/src/market_action/client.rs` は③のv6、v5、v4の順の分岐を残す。統合版の finish_action を反映済み。`effect/assets.rs` は read_predecessor と read_refunds の両方を維持する。
3. `palw_position/journal/observation/movement.rs` は統合先の受理後 → 前の読取順にする。mut after と mut before を使い、before は after.read_predecessor から取得する。各状態を drop する前にそれぞれ read_refunds を一度だけ呼ぶ。後段の重複読取を除去し compare_with_windows を使用する。
4. `rpc/service/src/resident_observation.rs` は ProceedsOrigin、ProceedsPayment と RefundWriters、WindowWriters を両方維持する。`resident_observation/action.rs` は view を渡す③の observe と統合版の post.read_predecessor を併用する。mut rows 作成後に view 別の返金読取と比較を実施する。

## 再現手順と残件

今回は隔離試験を開始していない。[会期台帳](../devnet/verification-46.md)の A01〜A13、B01〜B15、C01〜C07、D01〜D11 は全46項目未実測。実行担当が同じ固定候補で新しい46行を用意し、各IDの下に版、原本の識別子、親、受理・掲載位置、root、世代、元期限、原因、残枠と復元後の観測を保存する。別会期と合算しない。

- C01〜C07。全6有償モデルで同時slot、合流、当落、複数の受賞、拘束・成熟、配分、UTXO、再投資、後続Job、最大責任期間を比較。途中切断、同じURLでの復帰、旧受賞の撤回、支払だけの再編を別々に行う。3ピア照合の先端ずれを再現し、4台実証は独立に判定する。6交代と第7世代、全席停止、並列Job、長期負荷を維持。
- D01〜D04。40回の上場から連続板へ切替。複数注文・取消・差替えと移転の同一通番で、期限同値、1超過、残り4,000、4,001と全額返金の組合せを比較。資産、約定、拘束と解放、未決済、受領を個別に照合し、8項目の負荷、再起動、再編、IBD後に再読する。
- D07、D09〜D11。鍵交代、通常支払、凍結・旧資産受領、登録・画像承認と失効の前後を各クライアントで確認。WASMの t12-wallet-rollback.cjs、Studioの position-observation.test.ts、miner-observation.test.ts、workerReconnect、target_wait_preserves_only_known_causes_and_cannot_carry_a_prior_observation を含める。公開条件・隔離版の差は別記する。

②への依存は OwnerHistory の read_owner_at、last_successor_at、successor_payments_at を同じGenesis・選択親・状態root・世代下で提供する公開用の認証済み読取。隔離用の owner notices だけで資格や支払を確定しない。①の注文別の途中行には受理順、所有者・モデル、注文ID、予約・解放・約定と出力の対応が必要。外部履行は提供者の認証済み照会と元のGuardedLedger、Pruned履歴欠落は保持・再取得が必要。共有されない別ホームや全保存先の同時巻戻しについて排他を保証しない。

実施した確認は差分、参照、Rust・CJSとStudioの変更TS/TSX 38件の構文、仮統合の競合箇所。型検査、ビルド、回帰実行、ノード、実DB、署名、支出、公開操作、配備、pushは未実施。初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、後続Job無人受理、全体完成、公開再現、独立監査はそれぞれ未判定。

## Agent Graph

担当別に公開可能な合成例のプレビューと送信SHA256を照合。GPT-6.3 Astra high、4件完答。入力560、出力11,365（推論3,028を含む）、合計11,925トークン、推定0.459080米ドル。担当別 clients69 に保存。自動実行なし。独立監査には算入しない。

|担当・工程|SHA256|入力／出力（推論）|採否|
|---|---|---|---|
|主担当 review|af394455b03c1b7986df731b1fb93f19f69153468e103b8d71f26749ff26751b|165／1,023（125）|時計別の棄却、返金との分離、版別の固定を採用|
|採掘 tests|178f2a526646132f8d9147f98909d17b999425ae4feeeaf692e198c54dfdc628|127／6,838（2,270）|共有予約と未選択の区別を既存fixtureに反映。別の実行基盤は不採用|
|Wallet review|6b92f459bcc19a30d5261bd1238a07a6080e6b3f059e1995a0e2e6fe1c2ac6ad|151／2,871（528）|複数受領の区別、別ブロックの通番で照合しない条件を採用|
|Studio review|14b752fdfd4aea1680d292b8d5b0bbf6c3c0c34eeeb9fc87c01f6180c5aeefea|117／633（105）|接続・公開世代とrootの照合、古い結果の破棄を採用|
