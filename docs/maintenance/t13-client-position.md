# T13 市場クライアントの署名原本・資産・出金の照合

## 2026-12-29　Codex③　clients81

別支払人の移転と競合する取消・売り差替えを、確定した取消と両端の拘束記録から除外。全口座の再生を維持。 LLMarket 4f53ea8bb3、Studio a7e3840、手順c24bfdd。[通常経路・回帰と再開](t13-client-claim-payments-and-cancels.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients80

旧POSITION移行の撤回後に追加枝の途中で再受理された取引の移行先・受領額・拒否を新しい明細から確認。明示比較との重複を除く。 LLMarket de5ee24035、Studio 671207b、手順64c1bca。[通常経路・回帰と再開](t13-client-journal-and-migration.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients79

別署名者の入金移転と同一通番の注文について、返金先・額・期限・途中の全額拘束を照合。名称や画像の承認が食い違っても検査済み残高を保持。 LLMarket 4b6e4fdb71、Studio f2b3835、手順32cb7c1。[通常経路・回帰と再開](t13-client-locations-and-classes.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients78

返金、売却代金、価格改善分の未受理と複数一致でも、選択経路とcoinbase全出力を照合。本文不足なら債務を保持し進捗を不明に戻す。 LLMarket 98b55c4827、Studio 4d5dac5、手順b37ee1c。[実装・回帰と再開](t13-client-dispatch-and-payment-path.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients77

v7保存点とv6明細で取消・差替え・別署名者の約定位置を照合。補足欠落時は独立に照合した受領だけを保持。 LLMarket bae54a6271、Studio 8fee2dc、手順8b0394a。[実装・回帰と再開](t13-client-pool-and-handoff.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients76

同一受理内の予約・解放・約定のうちローカル再構成とv6応答が一致する操作を保存・再照合。通番書込順、選択子の変更、履歴不足、再編を区別し、決済と外部出金は引き続き別判定。 LLMarket b78576121b、Studio df45e9a、手順c46ba11。[実装・回帰と再開](t13-client-authority-and-receipts.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-28　Codex③　clients75

開設IDと選択世代、5秒表示と非表示、v7取引、同一ブロックの売却代金を照合。 LLMarket 667732ccba、Studio 724d99c。[実装・回帰と再開](t13-client-selected-envelope.md)。型検査と実行は別担当。

## 2026-12-28　Codex③　clients74

取消・差替えの署名原本をWalletとWASMの両カーソルで保持。受理ブロックが変われば原本を再読。市場新版の発効と清算の実測は保留。 LLMarket 06fb2c9d8c、Studio 6f77a61。[変更・回帰・再開手順と残件](t13-client-intent-escrow.md)。型検査・ビルド・実測は別担当。

## 2026-12-28　Codex③　clients73

LLMarket eee119ed44、Studio dbd4e40、手順722ffc4。混在取消の署名原本と返金をCLIとStudioで照合。差替えは旧注文への返金を一度だけ表示。通番、全資産差分や入金の不明を維持。[実装・回帰・再開手順と残件](t13-client-delivery-usage.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients72

同じ先端でも取込世代と公開世代が異なる注文・差替え・受領の混在を拒否。SDK、CLI、Wallet/WASMとStudioで個別の確定出力を重複排除し、部分履歴を明示する。 LLMarket f29b2f7487、Studio 3b10ab9、手順2fc16b1。[変更箇所と再現手順、未接続と検証範囲](t13-client-service-recovery.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients71

上場と同じ受理にある取消・差替えは、取引IDと注文行が両方一致する場合に各予約を追跡。別通番の移転が不明でも対象の明細を保持する。 LLMarket 627472dc6a、Studio 623ced0。[操作別の実装、回帰、未接続と検証手順](t13-client-certified-attempts.md)。ビルド・型検査・実測は未実施。

## 2026-12-28　Codex③　clients70

他の署名者の競合を受理時の原期限と全区間で再計算。Studioの保存比較は再起動後も旧行と支払出力の差を分離する。 LLMarket 3286a9d725、Studio 0e696e6。[実装表、引継ぎと未実行回帰](t13-client-execution-contracts.md)。型検査・実動は未実施。


**2026-12-28 [clients51 の実装と引継ぎ](t13-client-completion.md)**　movementの共通判定はrpc/core/src/market_action/effectに移動。旧SDKから再公開。対応先ではactionPublicationとactionCheckpointを追加し、移転の選択世代も照合する。旧応答の不明を維持。外部提供者の保存記録はCLIとStudioから読取可能。 実行検証は別担当。以下の旧記録は各対象版の時点を示す。

2026-12-27、clients43。LLMarket の HEAD は `56909e71efc5052f6462d2f4ecb2be73b00ad9a4`。比較元は `7713ee77590bc897b4c396756b69edbe231a9558`。既存の未追跡 journal、funding、scan と共有作業差分を保持。Studio の HEAD は `a79f6e5e6c09ea08572041616bb26358af71d4ad`、比較元は `f11b07895d3341028cbd174ff9c8920728421845`。この担当で Studio の変更なし。対象は [原則](../PRINCIPLES.md)、[RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)、[RFC-0016](../rfc/0016-position-market-and-rewards.md)、[RFC-0019 §§4–7](../rfc/0019-clients-rpc-and-diagnostics.md#signed-action-recovery)、[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md)。構造採択と各網の発効を分離する。

## 通常の操作と観測

各コマンドは `misaka palw` 以下。CLI の [trade](../../misaka/apps/cli/src/palw_position.rs) と [送信記録](../../misaka/apps/cli/src/palw_position/journal.rs)、[初回送信](../../misaka/apps/cli/src/palw_position/journal/dispatch.rs)、[選択履歴](../../misaka/apps/cli/src/palw_position/journal/observation.rs) を使用する。新設した position-resume の引数・振分は主担当が main.rs に追加した。

| 受入項目・入口 | 要求・契約と照合 | 記録と再読込、期待結果 | 回帰名（未実行） |
|---|---|---|---|
| D01・D02・D04 auction-status、position-limit、同 --replace、position-cancel | MOE3、採択済み book と listing。モデル、回、nonce、期限、売買側、ロット、tick、手数料上限、取消・差替対象。op 243 が確定する直親と最新口座、板、合意時計を照合。世代・接続変更で取得結果を棄却 | 読取と見積りは署名なし。送信時は下記原本を保存。初回送信の再開でも同じ review_nonce_order を使い、切替後に旧回を流用しない | signing_listing_rechecks_virtual_daa_root_and_market_clock、an_unadopted_listing_cannot_enable_limits_or_fall_back_to_pool_trades |
| C04・C06・C07・D02 order-settlement、position-receipt --operation ID --remember-settlement | 既存の OrderContract、選択親、root、時点、注文ID、前回比較点。差替は新旧両注文を同一公開状態で照合。取消は元注文を照会 | 選択受理の位置と元ブロック・署名列を照合。未約定、部分・全約定、返金、費用、取消の観測は settlement と replacedSettlement。比較点を接続先と操作ごとに保存。欠落履歴や出力失敗時は前回分を維持 | saved_order_checks_the_actual_removed_fill_even_at_the_same_anchor、restart_requires_observed_removal_before_reporting_reacceptance |
| C06・D03 position-transfer、position-approve、position-transfer-from → position-receipt | [SDK read_movement](../../misaka/palw/sdk/src/moe3_position/movement.rs) は GetMoe3Position v1 と任意の settlement 拡張を照合。原本から owner、spender、recipient、bond を復元し、送付元と受取側、代理者の選択先端・市場・root・保護点を照合。元口座を再読 | movement に 8 桁 atoms の整数文字列、allowance、署名nonceと観測nonce、決済情報。--remember-settlement は口座の座標と選択受理のみ保存。署名原本・全受理ID・前後状態が揃った単独操作は下記 clients50 の条件で effectConfirmed を判定 | movement_preserves_large_atom_counts_and_unknown_settlement、movement_comparison_retains_acceptance_without_an_order_snapshot |
| D03・D10・D11 position-receipt、position-resume --operation ID --yes | Unix のローカル署名用。review v2 で送信先URLのdigest、契約、genesis、署名者、元親・root、入力、手数料、注文を束縛。全履歴で元親の選択継続と未受理を照合。先端進行時は最初の子の op 243 で元rootも検査。元期限・新規受付条件・全入力・mempool・同期・取込世代・接続を再検査 | 新規のnonce付き原本のみ、鍵不要で初回送信権を一回消費。受理済み、旧記録、権利不明、送信結果不明、元親撤回、別接続先、契約切替、履歴不足では送信しない。再接続後も最初から照合 | original_endpoint_is_bound_before_signing_and_legacy_digests_do_not_change、resume_command_requires_an_operation_and_never_takes_a_signing_key、no_dispatch_record_does_not_issue_or_restore_a_grant、two_resumers_cannot_consume_the_same_first_dispatch |
| C05・C06・D03 CLI wallet 残高、支出・役務原資 | [ordinary_locks](../../misaka/apps/cli/src/wallet/ordinary_locks.rs) は同じgenesisのローカルPOSITION予約をページ読取後に reserved に含め、通常送信・役務署名と送信の直前にも拒否。破損記録も拘束。本人のPOSITION送信では全入力の予約所有者を照合し、ノードの専用予約は例外なく除外 | 自動解放なし。別のコマンドで同じ入力が選択対象に戻らないことを確認 | ordinary_inputs_exclude_even_a_torn_position_marker、same_parent_and_daa_may_gain_a_lock_between_signing_and_submit |
| D03・D11 [market-payout](../../misaka/apps/cli/src/market_payout.rs) run / status | 発効済み外部LMC P2 policy 限定。4読取先で同じ要求ID・元本・拘束・手数料入力・支払ID・受取先・保護点を照合。同一URLでの再接続と取込世代変化も除外 | [SDK journal](../../misaka/palw/sdk/src/external_fulfillment/payout.rs) の原本・支払記録と照合し、出力0観測と保護済みを区別。既消費後は対応する保護済み支払を要し、生存UTXOを捏造しない。旧 market-lock V1 は隔離用の確認だけ。外部履行は GuardedLedger と提供者の対応する受領証を要する | same_tip_payout_requires_the_original_session_and_import_generation、spent_recipient_requires_protected_acceptance_and_exact_durable_dispatches、tx07_reopen_after_unknown_delivery_and_preserve_receipt_on_conflict |

## 検証担当への引継ぎ

1. 同じ [全46項目](../devnet/verification-46.md) の会期で、同じモデル・口座・回・元手を固定。40回目の締切直前と連続板移行直後に見積りと取消可否を比較。CLI、Studio、Wallet、WASM、外部RPCで同一 order ID と previous anchor を使い、選択・暫定・保護・撤回の座標と約定量、残量、返金を一致させる。未観測は不明とする。9007199254740993 atoms の末尾を丸めず、売却拘束を再加算しない。
2. `~/.misaka-position-v1/<genesis>/<operation>/` の review、署名済み原本、ready、dispatch、attempt、ack の各保存境界で停止を再現。原本を外部へ出さず、保全したID・署名込みhash・選択親・root・入力位置を照合。position-receipt 単独で操作一覧を復元。ready が残り、他の送信証拠がない新規記録でのみ signed-not-dispatched。dispatch を排他的に新規作成し、試行1・残0を保存して ready を消費しディレクトリ同期後に送信する。以後応答を失えば dispatch-outcome-unknown、ID一致の応答後は rpc-acknowledged。旧記録に dispatch がなければ signed-no-dispatch-evidence とする。競合する二つの再開で署名回数が増えず、送信試行が最大1回であることを確認。
3. 同じIDを再読し、選択受理・同一親の公開更新・再編撤回・別ブロック再受理を比較。取込中、欠落履歴、応答遅延、同一URLへの再接続、別ノード、二重使用、原期限超過を個別に再現。D04の性能と4台の再現は本体・復元担当が同一版で計測する。

**未接続・対象外**　外部POSITION償還は現行 PositionSettlement v1 では未発効。同一モデルで複数操作を受理した場合の個別移転成立には、選択枝での txid・受理位置・モデル・nonce・実効移転量・撤回を結んだ応答が必要。既存 GetMoe3Position は現在口座のみ。直接プール売買や旧資産請求には初回送信権の再開を拡張していない。権利消費後かつRPC開始前の中断にも再送を認めない。CLIの既存予約を読む範囲は同一ホーム。別端末、バックアップ巻戻し、Wallet Coreの独立した保存先との原子的な相互排他は未実装。設定の発効、認可、外部提供者の導入は変更なし。

**確認範囲**　ソース差分・呼出元・保存順と空白の静的確認のみ。型検査、ビルド、回帰実行、署名、送金、公開操作、配備なし。CLI 回帰は misaka-cli の misaka バイナリ、SDK 回帰は misaka-palw-sdk の native-rpc 構成。未実測、公開判定なし。

**GPT API**　position 担当、review、GPT-6.3 Astra high。合成例だけを使用。プレビューと送信時の SHA256 は `a00b366eac0ac49fdc013957b3971177f5be5236fa13b85395dca3a6c1760b14`。完答、入力202、出力1,174（推論178を含む）、計1,376、推定0.048576米ドル。証跡は作業ツリー外 `../evidence/clients43/position/{request,preview,answer,meter}`。排他消費、ディレクトリ同期、応答不明時の再発行禁止、同時再開の回帰を採用。ローカル実装は既存の排他新規作成を利用。外部回答は独立監査に計上しない。

## clients50 追補　C06・D03・D11 移転と委任の個別効果

両 HEAD・比較元は冒頭と同一。現物の未追跡ファイルで作業し、既存の共有 service_acceptance と署名形式を保全した。[RFC-0016](../rfc/0016-position-market-and-rewards.md) の8桁、ゼロ移転、手数料と暫定市場の扱いを維持。実装は [CLI の選択履歴読取](../../misaka/apps/cli/src/palw_position/journal/observation.rs)、[受理群の照合](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs)、[SDK の MovementRows](../../misaka/palw/sdk/src/moe3_position/movement.rs)。

`misaka palw position-transfer`、`position-approve`、`position-transfer-from` の返す operation を再起動後に `misaka palw position-receipt --operation ID --remember-settlement` で読む。送信先別の比較点には引き続き選択位置と口座 anchor だけを保存する。以前の効果を次の先端に持ち越さず、毎回以下を再取得する。

1. 既存の原本・手数料入力・署名検証と compact/verbose 履歴を通し、受理ブロック A、直親 P、A の次の選択子 B、元ブロックの位置を特定する。受理時 DAA の admission と現行契約で Order::accepted_for_market を検査する。op 243 を A と B に対して順に検証し、P の適用後と A の適用後の認証済み状態を得る。
2. A の受理ID全件を親の accepted ID root に接続し、署名済み原本、親 coinbase、当該 merge set の本文を照合する。root は ID を整列するため、同一モデルの他の市場操作が受理された場合は適用順を推測しない。現行版で当該 nonce を進める [fold_position](../../consensus/core/src/palw_state_v2/moe3_order.rs) と [batch::apply](../../consensus/core/src/palw_state_v2/moe3_order/batch.rs) 以外の書込みを許す版になれば判定の再審査が必要。
3. signer の署名 nonce から厳密に1進み、元期限内で、送付元 debit、受取先 credit、委任残の減算または承認額の上書きが全て一致した場合だけ movement.effectConfirmed が true。通常口座の自己移転、ゼロ移転、同額再承認にも nonce 消費が必要。bond 残から本人の wallet への移転は異なる行を照合する。完全な証拠で全対象行と nonce が不変なら false。根拠は movement.effectObservation の before、after、prior、accepted。選択上の適用を表し、settlement の保護や外部出金を認可しない。
4. 未受理、B 待ち、照合不能、同一モデルの別操作、再編撤回は null。追加照合の上限は受理 ID 65,536件、元ブロック64件。超過時にも通常受領の表示を残す。元原本・ID集合の矛盾は読取エラー。契約欠落、資料欠落を支出可能額や未適用へ変換しない。現行の選択状態に txid ごとの適用行がないため、複数操作への帰属には適用順と個別の結果を保持する版付き応答が必要。

検証担当は同一会期で受理直後、次の選択子、再起動後、旧枝撤回、別の受理位置を順に記録する。現行 GetMoe3Position のみを受ける他クライアントは同じ選択口座額を表示し、前後の資料を確認できなければ個別効果は不明。SDK の回帰 `transfer_needs_the_exact_nonce_debit_credit_and_window`、`delegated_transfer_debits_allowance_and_consumes_only_the_spender_nonce`、`approval_overwrites_and_zero_or_self_moves_still_consume_a_nonce` と、CLI の `movement_requires_complete_ids_and_one_original`、`same_market_order_or_second_transfer_blocks_individual_attribution`、`movement_group_includes_later_rows_but_excludes_next_page` を追加した。再編には既存の `restart_requires_observed_removal_before_reporting_reacceptance` を併用する。静的照合のみ。回帰、ビルド、型検査、実署名、送金、公開操作は未実施。実測合格・公開発効は未判定。

GPT API は clients50/position 担当 tests、GPT-6.3 Astra high。合成例のみ。プレビューと送信時の SHA256 は `4b0fbb47ce6b3927a327d361052aa086d688949855072dc5b7b8905801e66ef1`。完答、入力126、出力7,874（推論3,311を含む）、計8,000、推定0.315968米ドル。証跡は `../evidence/clients50/position/{request,preview,answer,meter,usage.json}`。隣接状態、同時操作、署名nonce不一致、観測欠落、撤回を回帰条件に採用。合成例が仮定する個別 applied 行は現行 RPC にないため採用していない。回答コードの実行・独立監査への計上なし。

## clients51　混在市場の受理時明細

専用ブランチ `codex/t13-complete-clients` の着手版は LLMarket `79663c7f69693ff20e50f08080cf0cbb59b5d91b`、MISAKA-Studio `4a7c01ef3bcaef6707a5604246c0b8cffc78a7d5`。以前の作業ツリーと試験記録は保存。旧節の「複数操作は不明」は、次の全条件が得られる場合だけ更新する。[RFC-0016](../rfc/0016-position-market-and-rewards.md)、[RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md)、[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md) が対象。公開設定、発効条件、署名形式、合意処理の変更なし。

[CLI の通常受領](../../misaka/apps/cli/src/palw_position/journal/observation.rs) → [選択位置・原本](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs) → [SDK の再公開](../../misaka/palw/sdk/src/moe3_position/movement.rs) → [共通判定 AssetRows](../../rpc/core/src/market_action/effect/assets.rs) を接続。SDK で作成した共通処理は主担当が RPC core に移し、[受理位置を再読するサーバ](../../rpc/service/src/resident_observation/action.rs) も同じ関数を参照する。CLI の `actionCheckpoint` の書出しと Wallet・WASM の再読は主担当、Studio の表示は同担当。既存の署名原本、接続先、送信済み権利、比較点を変更せず、同じ operation を `misaka palw position-receipt --operation ID --remember-settlement` から読み直す。

| 項目・通常入口（misaka palw 以下） | 受理前後で必要な証拠 | 結果・回帰名（作成、未実行） |
|---|---|---|
| C06・D03 transfer 系 `position-transfer`、`position-approve`、`position-transfer-from` | 認証済み同一市場の全候補から、署名者の次回通番の増分を一意に覆う操作を復元。wallet と bond、送付先、所有者・spender別の委任を全行照合。注文が混じれば同じ受理時の注文行も必須 | `movement.effectObservation.assetEffect` の effectiveAtoms は取引単独の移動量。wallet自己移転は0、同一名義のbondからwalletは署名量。委任の上書き・消費は allowanceBeforeAtoms / allowanceAfterAtoms。before / after は集合全体。混在時の従来の effectConfirmed は null もある。混在例 `mixed_approval_transfer_and_sell_need_all_account_rows_and_each_nonce`、自己移転 `delegated_wallet_to_self_changes_allowance_without_moving_atoms` |
| D01・D02・D04 `position-limit`、`order-settlement` | 元状態で新IDが存在せず、受理直後の indexed order に同じID・モデル・所有者・側・tick・数量・契約上の lotAtoms。板に残る場合は署名期限、満了、手数料上限も照合。拘束量は保存された契約の Limit::reservation | `orderObservation.assetEffect` の reservedAtoms または reservedSompi は全量、heldAtoms または heldSompi は受理直後残、filledAtoms は同時点の約定数量。買いの priceImprovementSompi は取消に含めない。以降の約定は settlement の後続観測で追う。`partial_buy_separates_price_improvement_from_cancellation_refund`、`full_buy_consumes_the_hold_without_creating_a_cancel_refund`、`a_mixed_buy_credits_only_a_complete_taker_fill_at_placement` |
| C04・D02・D04 `position-cancel`、`position-limit --replace` | 旧ID・所有者・期間の一致する元の open/resting/partial と直後の cancelled 行の取消tx・受理blockを照合。連続板は累積解放と直前残の差を検算。上場の旧CANCELは照合済み直前OPENがなければ不明。差替は旧注文の解放と同じ売買側の新規拘束、同じ公開世代の新旧読取が必要 | 旧IDは cancelledOrderId、返金債務は refundSompi、売却拘束の解放は releasedAtoms。差替の新規分は orderId と reserved* に分ける。外部受領・支出可能額は別判定。`replacement_requires_exact_old_open_and_new_order_at_both_roots`、`cancellation_effect_does_not_survive_unavailable_publication` |
| C07・D11 同一ID再読、接続復旧 | op 243 の受理直前と直後の state root、原本の署名hashと元block・index、受理blockと次の選択子、受理ID全件、両RPC投影を照合。読取後に注文を再照会し、同じ先端でも応答変更なら全体を再取得 | `observed.importEpoch` と注文の `observed.virtualGeneration` は文字列または null。旧応答・移転の未提供世代は不明。撤回・旧履歴未取得では前回の効果を載せない。`mixed_market_keeps_ambiguous_witnesses_even_after_a_different_key`、`foreign_credits_do_not_consume_the_signers_nonce_or_validate_a_net_delta`、既存 `restart_requires_observed_removal_before_reporting_reacceptance` |

**照合と残件**　assetEffect v1 の数量、nonce、委任額は十進文字列、sourceIndex は整数。未知・非該当は null。元取引は Order::accepted_for_market の既存署名検証を維持。候補から他署名者を除くのは現行の先頭入力契約で canonical な異なる鍵に限る。CLI は同一IDの全出現を調べ、元block・hashの不一致、別の候補となる鍵、欠落時は除外しない。他者が対象残高や委任に影響し得るときは通番と前後残高だけを残す。価格改善と数量は受理時ごとに分ける。移転に混じる買いの約定を注文時の入金として扱えるのは完全な両側の約定索引が全件同一受理blockで当該注文が taker のときだけ。複数の適用順が可能な取引、途中の maker 約定、自己対当防止による解放、同一受理内で元のOPEN行を取得できない取消、旧応答・資料欠落、観測上限超過では該当明細を確定しない。追加の確定には受理位置に紐付く取引別の適用結果や途中の予約変更行が必要。外部出金には従来どおり個別の受領記録が必要。

**再現手順**　検証担当は当該会期の46行台帳で同じ操作ID、署名hash、受理位置、前後root、公開世代を保存する。合成回帰の共通例は買い5 lot、1 lot=3 atoms、tick 100、同時約定2 lot、支払19,700 sompi。新規拘束50,000、残30,000、約定6 atoms、価格改善300、別操作での取消返金30,000を期待。全約定では残0。委任20から9を引き、売り拘束15と直接移転3が混在する場合、集合全体の減少27と個別移転9を区別する。選択子到着前、到着後、切断・再起動、同一URL再接続、先端不変の世代変更、再編撤回と新しい位置への再受理で再読し、CLI・SDK・対応する読取先で同じ明細または不明を記録する。署名や送信を再作成しない。実装と静的照合のみ。回帰の実行、型検査、ビルド、ノード・実DB、実署名・送金、公開操作・配備を実施していない。実測合格・公開発効は未判定。

**GPT API**　clients51/position、tests、GPT-6.3 Astra high。合成例だけをプレビューし送信時に同一 SHA256 `e0d19ea807d0ada31fba5cd1594355fec8edc1229a454e95a4d7c0b05fdac011` を指定。完答、入力128、出力9,471（推論2,481を含む）、計9,599、推定0.379864米ドル。控えは当該 worktree の `git rev-parse --absolute-git-dir` 配下 `clients51/position/{request,preview,answer,meter,usage.json}`。ID・所有者、初期拘束と部分約定後残、差替の両脚、重複nonce、履歴消失の回帰条件を採用。合成の台帳実装は不採用、回答コードの実行・独立監査への計上なし。

### clients52　D01〜D04・D11

[追補と共通回帰](t13-client-continuation.md)。連続板での自己対当防止は新規注文の未約定分だけをv2で分離。同一受理群で直前OPENがない上場取消は、原本2件と一意な通番、直前の非存在と直後の取消行が結び付く場合に対応。元注文v3には閉じた取引IDと当初拘束、残0を載せ、返金は取消・差替側へ計上する。取引途中のmakerの約定、複数の適用順、履歴欠落によって照合できない明細は不明。上記clients51の制限をこの範囲で更新。実測未実施。

### clients53　新規買いへの途中約定と受理子の交代

[再読手順と回帰](t13-client-recovery.md)。前回の途中約定制限のうち、双方の取引索引と注文優先順から一意に割り当てられる連続板の買いを接続。後着の売りによる増加を発注時から使わない。受理自体が残る場合は元の保存点を維持し、新しい子と元の子を区別する。受理撤回時は明細を消し、再送しない。

### clients54　選択時点の売り拘束と受理履歴

[通常経路と回帰](t13-client-publication.md)。既存読取RPCの `moe3-position-publication-v1` で `TIP` と `TIP/MODEL/OWNER` を照会。選択先の `openSellAtoms` と親の `committedOpenSellAtoms` を区別する。口座・モデル表示・受理の世代を再確認し、撤回時はV1・V2両方のページ内を照合。履歴不足、世代変更、照会上限、再受理原本未確認では旧明細を使わない。

### clients55　複数の署名者と同じ受取先

[入口、実効量と回帰](t13-client-mixed.md)。署名者別の通番と各bodyの取引位置で、同じ受取先への入金、先行する入金での売り拘束、許可変更を伴う代理移転を再照合する。所有者更新の後に残る許可と対象移転直後の残額を分ける。順序が定まらず結果が変わり得る場合は明細不明。実行判定待ち。

### clients56　約定の入金時点

[実装、回帰、再開条件](t13-client-execution.md)。他口座の上場注文・取消・差替え、同じ受理内での連続板の買いと後続売り、既存の買い注文への入金を照合。約定両側は一度だけ計上する。順序が不明な入金を送金に充てない。実行検証待ち。

### 2026-12-28　Codex③　clients57

[実装、回帰、再開条件](t13-client-source-order.md)。親・空グループ・直接EXECを含む元のGC2受理順を再照合。別bodyの買い約定で賄う後続移転を追跡。旧応答でEXEC元を取得できない場合は効果不明。実行検証待ち。


### 2026-12-28　Codex③　clients58

同一通番の候補を完全なGC2受理順と前後の通番で照合。曖昧な効果は保留し、非消費原本に返金を帰属しない。[変更順、受入手順と残件](t13-client-ordered-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients59

混在取引の同一通番を注文原本で照合。非消費の買い注文の返金債務と入金を別判定。Studioでモデル承認、失効、未取得を分離。[変更順、受入手順と残件](t13-client-indexed-orders.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients60

非消費の指値買い・差替に対する返金待ちから選択枝のcoinbase受理までを照合。同額の重複、繰越、支払枝の変更を区別する。[変更順、受入手順と残件](t13-client-refund-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients61

取消・差替・上場清算・連続板失効を元注文IDで追跡。累積解放と今回の返金を別計算する。[変更順、受入手順と残件](t13-client-order-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients62

上場売りの所有者単位の手数料、連続板の売買代金と即時解放、同一ブロックで差し替えた元注文の返金を選択履歴に結合。[変更順、検証担当の再現手順と残件](t13-client-trade-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients63

差替前後の共有入金と同一所有者の手数料を一度だけ表示。約定・返金ごとの受理出力を再起動後に比較する。欠落や再受理から旧入金の撤回や支出可能額を推定しない。[対象版、復元手順、回帰と残件](t13-client-restart-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients64

選択口座と同一世代の上場予想・連続板・所有者の部分約定残量を新しい読取に接続。取消候補と親の時計を照合し、履歴から現在の残高を補わない。[適用順、操作、再現手順と残件](t13-client-selected-book.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients65

GC2の全候補列に共通する対象の使用・不使用、取消と約定相手の読取、返金を個別照合。曖昧な他の候補は不明を保持。 LLMarket 4ac9ef44f5、Studio d2f1c32。[適用順、回帰、再開条件](t13-client-target-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients66

GC2で対象移転が確実な場合、他の候補について全ての成立順で実効量、委任枠、最終口座が一致した時だけ金額を返す。不一致・上限超過は不明。 LLMarket 3544f81f28、Studio 0e69b58。[変更先、回帰と再開条件](t13-client-movement-paths.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients67

GC2で複数支払人の競合候補を独立した通番で照合。全経路で実効量、委任枠と最終口座が一致する移転だけを表示し、板の未確定な途中行は保留。 LLMarket 139bc0ad91、Studio 9d72a44。[適用順、回帰と再開条件](t13-client-shared-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients68

競合する買いの注文索引と元取引の全額返金を突合。通番の候補を再評価し、祖先への後退時にも旧効果を破棄する。 LLMarket e931f6df27、Studio 945b343。[適用順、回帰と再開条件](t13-client-bid-refunds.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients69

同じ通番の注文索引と返金、受理DAAでの期限を照合。新しい証拠に受付照会v5と保存点v6を使用。複数の板変更で一意でない額は保留。 LLMarket 722d9d78b8、Studio 10e9de4。[要件、変更先、統合手順、回帰と再開条件](t13-client-acceptance-windows.md)。実行検証は未実施。
