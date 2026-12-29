# T13 クライアント統合引継ぎ　clients51

## 2026-12-29　Codex③　clients81

3台のClaim別比較、再投資の選択点と競合取消の復元を追加。独立復旧と提供者の現在照合は②の引継ぎ待ち。 LLMarket 4f53ea8bb3、Studio a7e3840、手順c24bfdd。[通常経路・回帰と再開](t13-client-claim-payments-and-cancels.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients80

外部履行の保存原本と復元先を照合し、旧POSITIONの再受理と凍結の再読を追加。独立復旧と提供者の現在照合は②の供給待ち。 LLMarket de5ee24035、Studio 671207b、手順64c1bca。[通常経路・回帰と再開](t13-client-journal-and-migration.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients79

選択受理の元ブロック、混在取引、モデル候補と承認の再照会を追加。独立復旧と保護された外部履行の現在照合は②の引継ぎ待ち。 LLMarket 4b6e4fdb71、Studio f2b3835、手順32cb7c1。[通常経路・回帰と再開](t13-client-locations-and-classes.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients78

Walletの送信枠と原資、市場の支払先、Studioの役務再開を照合。Falcon独立復旧と保護された外部履行は②の供給待ち。 LLMarket 98b55c4827、Studio 4d5dac5、手順b37ee1c。[実装・回帰と再開](t13-client-dispatch-and-payment-path.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients77

混在注文、署名原本、送信前の世代、共有支払と後続Jobを照合。独立復旧と外部履行の現在照合は②の引継ぎ待ち。全モデルの無人循環は未判定。 LLMarket bae54a6271、Studio 8fee2dc、手順8b0394a。[実装・回帰と再開](t13-client-pool-and-handoff.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients76

注文の個別明細を再読し、モデルの発効済み権限、資料要求と既払手数料を選択履歴に接続。Falcon独立復旧・外部履行の現在照合は②の引継ぎ待ち。全モデルでの無人循環も未判定。 LLMarket b78576121b、Studio df45e9a、手順c46ba11。[実装・回帰と再開](t13-client-authority-and-receipts.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-28　Codex③　clients75

選択履歴の部分支払、上場版、Genesis参照と後続Jobの予約を追加。規則更新と外部依存を継続。 LLMarket 667732ccba、Studio 724d99c。[実装・回帰と再開](t13-client-selected-envelope.md)。型検査と実行は別担当。

## 2026-12-28　Codex③　clients74

P2のロック署名前の予約、取消原本の引継ぎ、Falcon交代前の保留、認可見積もりを追加。新規発効、全モデルと独立復旧は未判定。 LLMarket 06fb2c9d8c、Studio 6f77a61。[変更・回帰・再開手順と残件](t13-client-intent-escrow.md)。型検査・ビルド・実測は別担当。

## 2026-12-28　Codex③　clients73

LLMarket eee119ed44、Studio dbd4e40、手順722ffc4。統合版da1662db13の配送計測と個別原本の照合を接続。新規27件の発効と実装、全モデル循環、独立復旧、別ホーム排他と外部受領は引き続き別判定。[実装・回帰・再開手順と残件](t13-client-delivery-usage.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients72

外部Jobの事前検査、役務原本の復元、注文支払の重複排除、Falconの履歴比較を通常の入口に追加した。全モデル実測、独立復旧、外部履行は未判定。 LLMarket f29b2f7487、Studio 3b10ab9、手順2fc16b1。[変更箇所と再現手順、未接続と検証範囲](t13-client-service-recovery.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients71

今回の13件中9件はコードと回帰定義を照合。公開復旧、規則の発効、途中注文の明細、提供者と配送の4件は未接続部分がある。 LLMarket 627472dc6a、Studio 623ced0。[操作別の実装、回帰、未接続と検証手順](t13-client-certified-attempts.md)。ビルド・型検査・実測は未実施。

## 2026-12-28　Codex③　clients70

今回の12件中8件を静的確認。規則の発効・能力判定に実装残1件。独立復旧・途中明細・外部受領の3件が接続待ち。全体の完了判定は保留。 LLMarket 3286a9d725、Studio 0e696e6。[実装表、引継ぎと未実行回帰](t13-client-execution-contracts.md)。型検査・実動は未実施。


2026-12-28。Codex③の専用ブランチ `codex/t13-complete-clients`。各基点から実装コミットを古い順に取り込む。ベースは統合版。履歴診断、通常の有償採掘、注文の追跡、画像表示の入口は[操作表](t13-client-operations.md)を継承する。今回の追補を同表の旧残件より優先する。

|対象|基点|実装コミット（古い順）|
|---|---|---|
|LLMarket|`79663c7f69693ff20e50f08080cf0cbb59b5d91b`|`f9653167f6c290d85fc9db54b090cc2603ca4243`、`31863d7cb8793a38be1dfb14b979a76c20455a34`、`f57d1f0fd9d58dbf86201508d6c9fac63d7fa3ed`、`9ef810cbd8c9715f1bc012e254e8c7fdbf5c9b88`|
|MISAKA-Studio|`4a7c01ef3bcaef6707a5604246c0b8cffc78a7d5`|`2416ec83233a17ad5340ab8da76cc7216d60aebc`、`d8f7d8f6ea7f71e9a8a37b18712e99388cb021fe`、`6e40d5c5a8210a33a6854a790f78275f44949390`|

[Goal](t13-client-integration-goal.md)、[原則](../PRINCIPLES.md)、[20組の仕様と実装](t13-rfc-implementation.md)、[Studio](../../../MISAKA-Studio/docs/ledger-observations.md)。現行の受付契約と元の期限が基準。公開プロファイルの発効、運転権限、実機での成立は未判定。以下の「確認」は検証担当の手順で、成功実績を表さない。

## RFC・ADR別の通常入口と受入条件

|番号|入口と観測|依存条件、復元・照合|
|---|---|---|
|0001|wallet falcon、payment-receipt、Wallet Core、Studio Wallet|原本、署名者、発効境界、保全・移行行を確認。[D07](t13-client-pqcli.md)と下記の予約手順を参照|
|0002|mine-paid-series の認可と見積り、RemoteMinerPanel|採択されたクラス、実行profile、manifest、実行環境が一致した場合に限る。実行エンジンは本体担当|
|0003|同一Jobの見積り、保存されたofferと後続Job|Job ID、入力、契約の期限、段階期限を別々に再読。異なるJobへの期限転記を拒否|
|0004|series 原本、受賞確認|Work、Ticket、Claim、受賞blockを照合。別Workへの置換や推定当選を認めない|
|0005|モデル別認可、事前見積り|QF1の公開保留は維持。解除・モデル実走の判定は担当外|
|0006|役務登録、選出読取、reviewDuty|元の選出・任期・公開資料期限に従う。乱数生成と解放は本体担当|
|0007|--inspect-authority、position-holdings、observeModelDisplay|全6モデルでBFT決定・互換性・表示IDを再取得。失効時は旧画像を消す。票の検査はノードに依存|
|0008|review-job-status、資料照会、PaidProgress|選出席・完全再実行・承認は当該受付契約に従う。別Claimや過去世代の応答を破棄|
|0009|同じOriginalの反証・Court・Final|元の期限と裁定を確認。Finalを受賞や支払に転用しない|
|0010|gc2-materials 系、役務確認、提供者journal|親・資料・提供期限と受領記録の不足時は元の保持先から回復。提供者を自動生成しない|
|0011|認証・Finalの観測|標準G14と旧契約、Minimalを区別。旧独立Gate Cを新規条件にしない|
|0012|署名前の資金確認、入力予約、役務支払|担保、専用手数料、受賞元の予約、通常入力を分離。没収・配分は受付契約の本体処理|
|0013|会計表示|提案段階のMWA1は発効条件や配分に使わない|
|0014|palw market-capacity、observeMoe3MarketCapacity、Studio Check capacity|TIP、TIP/CLAIM、TIP/CLAIM/round/ROUNDを厳密照合。供給未観測は不明。EXEC生成・割当は本体担当|
|0015|--inspect-rewards、service-income、WalletとSDK|受賞時点、後続の決済時点、ウォレットでの選択可否を個別に確認。再編で旧表示を撤回|
|0016|auction-status、position-limit、--replace、position-cancel、position-receipt、POSITION残高・出金|注文ID、各脚、約定額、拘束・返金、委任、外部受領を別々に再読。[市場](t13-client-position.md)を参照|
|0017|モデル認可、保有資産、画像の再読|停止・解除・廃止後の採掘可否と未決済の旧債務を分ける。残高差から焼却を推定しない|
|0018|同期状態、履歴診断、Walletの選択履歴カーソル|同期保留、世代交代、資料欠落で観測を破棄。復元担当の同契約のPruned・Archival読取先で再開|
|0019|§§1〜7・9〜10。CLI、Studio、SDK、外部wRPC、Wallet Core、WASM|公開IDと選択枝を照合。秘密鍵はローカル。読取、署名、送信、受理、決済を分離。古い応答を破棄|
|0020|起動profileと保存済み原本|同じネットワーク、genesis、params、schedule、発効条件を照合。別会期・公開網の実績を合算しない|

## 新しい読取契約と復元手順

- 市場の受理明細は `palw position-receipt --operation ID` の `actionCheckpoint` をローカルで保管する。従来の `--remember` は選択履歴の保存に使用する。SDK の `market_action::ActionCheckpoint`、外部 wRPC の `read_market_action` と `getMoe3ActionReceipt`、Wallet Core・WASM の `observeMoe3ActionReceipt` では同じ原本由来の値だけを使う。不明な相手から受け取った値に権限を与えない。Studio は CLI で直接読んだ `assetEffect` を表示する。
- 供給側は `rpc/service/src/resident_observation/action.rs`、`getPalwFenceSchedule` の `moe3-action-acceptance-v1`。既存の位置・注文APIを維持。受理元、索引、ID、署名済みhash、親と子、受理順、前後root、口座と注文行を照合する。SDKの旧movement入口は `rpc/core/src/market_action/effect` を共有する。旧応答、履歴不足、途中の別約定で確定不能な明細は不明。撤回の表示には旧位置の選択解除を確認する。外部送信を再作成しない。
- Falcon は `wallet falcon status --owner OWNER [--at BLOCK]`、`receipt --owner OWNER --operation ID`、Wallet Core・WASM の `observePqAccountAt`。追加の `paid-pq-assets-v1` と `paid-native-pq-assets-v1` は選択先端、owner、対象blockを要求し、同じ公開世代とimport epochの位置・凍結・旧POSITION移行を返す。Studio は通番、受取先、wholeと8桁atoms、拒否を照合する。単なるEVM受理は移行完了にしない。
- `mining mine-paid-series --inspect-rewards` に保存済みcheckpoint、`--service-recipient` と `--service-successor CLAIM=OFFER` を指定。CLI `palw service-income`、SDK、Wallet、WASM、Studio Service income と Paid progress で元の支払outpoint、個別配分、成熟下限、使用可能性、後続offer・予約・受理位置を照合する。`rpc/core/src/service_income/progress.rs` は検査済みの支払と直接消費したJobから再構成する。合算出力を使った別Claimに後続Jobを帰属させない。再投資の署名前は `palw sign-review-job --reinvest-claim` で独立原資と同一モデルを確認。表示は署名許可にならない。
- 旧P2は `palw market-payout protect-inputs --journal DIR --policy ID --request ID`。送信先・送信試行の記録がない旧原本だけを対象に、元入力、手数料、通番、特定済みescrowを一括保護する。鍵や送信は不要。新しい送信記録のある支払は元の4読取先で照合する。
- 外部履行は `palw delivery-receipt --journal DIR --source ID --policy ID --request ID` または Studio の `node.ledger_journals.delivery`。元の要求・保護点と保存済み受領IDを照合する。停止記録は保持する。現在の履行は提供者と同じ保護済み履歴による SDK `reconcile_delivery` が必要。未接続の提供者について完了や失敗は不明。

## Unixの入力予約を移す手順

1. 旧版の書込みを止め、各ホームで元のWallet、CLI、P2、Falconの記録を保全する。旧P2は先に保護する。既存Walletを元の設定で選択先端まで同期し、支払記録v1の原本検査、v2の全行予約、v3の保存を終えてから参加する。競合や欠落があるホームでは移行を中断する。
2. 同一UID、所有者専用、flock・hard link・rename・fsyncを全参加者で共有できる永続領域が前提。単一ホームは既存の `~/.misaka-exec-grants-v1` を使う。複数ホームは新しい絶対パスで一度だけ `palw payment-book initialize --directory DIR --homes 2`。返った識別子を照合し、各ホームで同じ共有先に `palw payment-book join --directory DIR --book ID --slot N`。2〜64枠、0起算。加入ロック内でFalconの全操作枠を読み取る。現行形式で元の予約が欠けていれば、旧形式の予約作成や加入確定に進まない。全参加が完了するまで支払を保留する。
3. `wallet/input-reservations` は署名用途を跨いでgenesisとoutpointから同じ予約キーを作る。CLIとWalletで別所有者の取得を拒否する。Walletのオンライン署名、署名済み原本の初回提出、明示的再開の各入口で検査する。Walletの再スキャン時と役務報酬の表示でも参照する。明確な同一IDの拒否を受けた場合に限り、Walletの記録更新に成功してから同一所有者の予約を外す。応答消失や再編では外さない。
4. 中断後は同一設定と元の番号で再開する。巻戻し、競合、途中のリンク、共有先の消失、v3で予約なしの場合は元の記録と共有先を復元する。送信試行を再発行しない。予約の確定と別ファイルの更新を跨ぐ中断では手動照合が残り得る。旧版の並行起動、共有先そのものの巻戻し、複製ホーム、未加入端末、ブラウザの別origin、非Unix・オフライン署名には共通排他を保証しない。WASMのブラウザ保存は従来のIndexedDBの改訂番号による競合防止を継続する。

## 検証担当への受入表

[46行台帳](../devnet/verification-46.md)は会期開始前に全件作成する。この作業では会期なし。A01〜A13、B01〜B15、C01〜C07、D01〜D11の全行が未実測。対象候補を固定し、各行で同じ操作ID、署名原本hash、接続世代、先端、root、結果と再開条件を記録する。各操作の直後、応答消失、同一URL再接続、同先端の世代交代、再起動、再編、再受理、履歴欠落で同じ入力を再読する。

|項目|検証担当の操作と期待値|回帰コードまたは観測先（全て未実行）|
|---|---|---|
|A全行・B全行、D10|設定から6モデルの登録・選出・Job・資料提供・Court・Finalを各会期で追跡。6交代と第7世代、BFT全席停止、並列、切断を含める。同期保留中や旧セッションの応答を表示しない|Studio `ledger-session.test.ts`、`ledger-browser.tsx`、`paid_quote.rs`、CLI review-job-status。全モデル実走・役務権限・同期先は別担当|
|C01・C02・C07|同一Claim、Work、Ticketと賞の複数slot、元期限、役務待機、未決済債務を再読。受賞とFinalを別判定|`duties_bind_one_original_and_do_not_survive_a_missing_publication`、`minimal_issuance_needs_no_deferred_lock_and_missing_legacy_maturity_stays_unknown`|
|C03・C04|配分と合算出力、拘束、成熟、解放、UTXOの照合。成熟下限を超えても入力予約があれば使用不可|`pooled_income_keeps_share_and_maturity_separate_from_wallet_selection`、Studio `service-income.test.ts`|
|C05・C06|出力消費、指定したofferと後続Jobの受理を分離。合算された別のClaimには期限も再投資も転記しない。再編で古い表示を消す。低活動時の独立資金、無人継続は実走で別判定|`direct_spend_requires_same_job_offer_and_reservation`、`one_claim_keeps_distinct_award_and_service_cuts_and_drops_both_after_reorg`、Studio `service_handoff_requires_matching_claim_payment_and_selected_job`|
|D01・D02|40回の上場オークションと連続板の境界、欠落乱数、差替両脚、部分・全約定、取消を比較。5 lotの拘束50,000、2 lot約定後の残30,000、価格改善300と取消返金を分離|`partial_buy_separates_price_improvement_from_cancellation_refund`、`replacement_requires_exact_old_open_and_new_order_at_both_roots`、`full_buy_consumes_the_hold_without_creating_a_cancel_refund`|
|D03・C06|同一口座への委任移転、売り、入出金、異なる受理元を混在。個別行が不明なときに差額で補わない|`mixed_approval_transfer_and_sell_need_all_account_rows_and_each_nonce`、`accepted_action_requires_exact_source_index_and_id`、`action_checkpoint_binds_both_roots_signature_location_and_exact_atoms`、`action_nonce_and_aggregate_difference_never_create_a_receipt`、`position-observation.test.ts`|
|D03・D07|旧P2、別ホーム、同じ入力、Falcon通番、再開、明示拒否、提供者の応答消失・矛盾を確認|`old_payout_protects_fees_nonce_and_escrow_as_one_hold`、`ordinary_wallet_and_exec_exclude_each_other_across_enrolled_homes`、`wallet_resume_never_recreates_a_missing_hold_or_adopts_another_store`、`enrollment_never_rebuilds_a_missing_modern_account_hold`、`account_restore_never_reinvokes_the_signer_or_renews_an_attempt`、`tx07_reopen_after_unknown_delivery_and_preserve_receipt_on_conflict`|
|D04・D11|3形式の容量キーと旧応答、各profileの同一入力で理由と会計を比較。高速化8項目・4台の再編、IBDは本体・復元担当|`query_is_exact_and_single_source`、`no_synthetic_rate_or_remaining_space`、同期・容量表示|
|D07・D09|登録・交代・発効境界と凍結、旧POSITIONの受領と撤回。モデル画像を失効・再編の前後で再読|`selected_pq_detail_separates_freeze_boundary_from_owner_recovery_and_reorg`、`selected_position_migrations_follow_all_writer_logs_including_other_owners`、`wasm/tests/t12-wallet-rollback.cjs`、Studio `wallet-observation.test.ts`、[画像の既存回帰](t13-client-wallet.md)|
|D05・D06・D08|発効別の経済条件、差益と回収の契約別判定は本体側。クライアントで未定値を補完しない|同会期の該当原票と台帳を照合。合意・経済の検証担当に引継ぎ|

## 残件と境界

- 本体担当には、受理途中で台帳から消える注文、複数の適用順、makerの途中約定、自己対当防止による解放について、前後のroot、受理元・位置、元署名hash、操作順、拘束増減、約定と返金を結合する認証済みの途中行が必要。現行の情報で一意に決まらないときは未確定。
- 独立復旧と旧EOA・token・UTXO等の移行には、owner、後継、元世代、申請・取消・決議、期限、限定手数料、権利ID、原額、受領額、受理・撤回位置を参照できる採択済み状態と発効境界が必要。[D07の残件](t13-client-pqcli.md)を参照。現行の凍結決定と旧POSITION引換のみでは旧資産全体の移行は未判定。
- 外部提供者の認証済みlookupと冪等な履行、現在の保護点を継続検査する稼働先は未設定。外部POSITION償還を有効にしていない。履歴不足には復元担当の原本・選択履歴と同期状態が必要。全6モデルの無人役務と報酬循環、公開再現、独立監査は未確認。

## 確認範囲とAPI記録

両基点からの差分、呼出元、応答、保存・再読経路、`git diff --check` と変更Rustの `rustfmt --emit stdout` による構文読取のみ。依存定義とCargo.lockは手編集。型検査、ビルド、回帰実行、実DB、署名、支出、ノード起動、公開操作、配備、pushなし。実測合格・全体完成とは判定しない。

担当ごとにGit管理領域の `clients51` 以下にプレビュー、送信記録、使用量を保管。GPT-6.3 Astra high。合成入力のみ、プレビューと送信のSHA256一致、全6件完答。回答コードの自動実行・独立監査への計上なし。推論は出力の内数。

|担当・工程|SHA256|入力／出力（推論）|採択した観点|
|---|---|---|---|
|主担当 review|`b1c880bb99a70a49a4c1398cac7d1b370171d4766cb40f59ff5d7f2f24865466`|179／4644（384）|保存済み受領と現在の外部照会を分離。nonceのみの確定を排除|
|主担当 shared review|`d0254399e652e806f35609ed1005a82063db935a6578eaebfbf1047d8ddfe747`|134／2959（427）|加入中断の保留、同期書込と固定枠|
|position tests|`e0d19ea807d0ada31fba5cd1594355fec8edc1229a454e95a4d7c0b05fdac011`|128／9471（2481）|置換両脚、個別拘束、重複nonce|
|wallet review|`7f92c74afd50fe9eedb585eb41bded5819dc3372053d8d42675156a7f729623c`|199／1148（272）|移行受領、凍結と復旧の区別|
|studio tests|`4c8bc770e4239117857f41197ebf4e34604002673aa9573d5c6dc30dc4bcc695`|143／6969（2285）|欠落とゼロ、整数精度、遅延応答|
|income tests|`fce7ab34c017636bc574302dcf19715b7858c99f82f25b3b1db54290619d691b`|115／7088（1788）|合算支払、支払先、指定した後続Jobの照合|

担当別記録と重複加算せず入力898、出力32,279（推論7,637）、計33,177トークン、推定1.298344米ドル。合成のwire形式や台帳は採用せず、現行型に合わせて手元で実装・回帰を作成した。

## 2026-12-28　後続差分

[clients52](t13-client-continuation.md)で、同一群の上場取消、自己対当防止、加入時のWallet原本照合、支払保存中断、WASM再読、採掘監視の再接続に関する上記の制限と手順を更新。適用範囲、対象版、未実行の回帰、外部依存は追補を参照。

### 2026-12-28　Codex③　clients60

非消費買いの返金先出力、外部履行と預託原本、登録の同時リンク欠落について既存の制限と再現手順を更新。[変更順、受入手順と残件](t13-client-refund-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients61

注文の返金先出力、旧POSITIONの現行・撤回受領、系列外の再投資先について照合点を追加。[変更順、受入手順と残件](t13-client-order-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients62

混在約定の支払先出力、同一ブロック上場取消、P2の復元保護、外部Claimと役務の再接続を追加。未加入ホームや履歴の欠落、独立復旧、外部履行は未判定。[変更順、検証担当の再現手順と残件](t13-client-trade-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients63

同じ受理出力の再計上防止、Walletの明示保存、Falcon復旧候補と送出保護、Claimの再送枠、古い通信エラーの破棄を追加。独立復旧、履行原本の欠落、全保存先の同時巻戻しは未判定。[対象版、復元手順、回帰と残件](t13-client-restart-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients64

連続板と所有者の残注文、通常支払の共有消費、Originalの部分送信と役務収入を接続。独立復旧と旧資産移行、履行原本、Pruned保持は認証済み履歴に依存。[適用順、操作、再現手順と残件](t13-client-selected-book.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients65

市場の一部通番の確定、Falconの外部提出、Original再選択、workerの遅延応答を更新。途中行、独立復旧と移行、外部履行、履歴保持は未判定。 LLMarket 4ac9ef44f5、Studio d2f1c32。[適用順、回帰、再開条件](t13-client-target-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients66

混在移転の全経路一致、登録・公開鍵束と通常UTXO、監視期限後のClaimと受賞原資を追加。独立復旧、一般移行、外部履行、履歴欠落は未判定。 LLMarket 3544f81f28、Studio 0e69b58。[変更先、回帰と再開条件](t13-client-movement-paths.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients67

複数支払人の移転、外部履行の復元、PANEL再開とClaim別時計を接続。板の途中明細、独立復旧と一般移行、外部事業者・履歴保持の依存は継続。 LLMarket 139bc0ad91、Studio 9d72a44。[適用順、回帰と再開条件](t13-client-shared-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients68

返金による競合解消、口座履歴、後続Jobと祖先への後退を接続。板の途中明細、独立復旧・一般移行、外部履行・履歴保持の依存を継承。 LLMarket e931f6df27、Studio 945b343。[適用順、回帰と再開条件](t13-client-bid-refunds.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients69

期限証拠、旧資産受領、送出直前の確認、3ピア照合と後続対象を接続。今回追跡した14要件中10件の静的確認、実装残1件、接続待ち3件。全体の完了判定は保留。 LLMarket 722d9d78b8、Studio 10e9de4。[要件、変更先、統合手順、回帰と再開条件](t13-client-acceptance-windows.md)。実行検証は未実施。
