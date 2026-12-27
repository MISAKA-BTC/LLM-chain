# T13 市場クライアントの署名原本・資産・出金の照合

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
