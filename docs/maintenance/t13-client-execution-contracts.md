# T13　注文の再読、支払予約、GC2の実行条件

2026-12-28　Codex③ clients70。専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)、[全20 RFC・ADRの対応](t13-client-completion.md)、[前回の14件](t13-client-acceptance-windows.md)、[Studio操作](../../../MISAKA-Studio/docs/ledger-observations.md)。T13の新規Genesisを対象とする。同一網の旧契約と原期限を維持し、T12のDBと資産は引き継がない。

|対象|基点と今回の開始点|適用順|
|---|---|---|
|LLMarket|79663c7f69 → 4a58421d82|ca92b307c1、272182850c、70b9a6fe11、56a8e0549e、a8f473d0d9、4e63821552、3286a9d725|
|MISAKA-Studio|4a7c01ef3b → 10e9de4|562ea8f、e226d18、e99b7ff、手順0e696e6|

統合側のLLMarket 5332e14bb7とStudio ee743abには前回分まで反映済み。今回のコードとそれぞれの統合版を git merge-tree で照合し、テキスト競合なし。統合側の AssetRows の事前確認と discard_inactive、報酬照会の通信世代検査を維持する。統合先は編集していない。

## 2026-12-29　初期Mainnetの対象に関する訂正

[採択範囲](../rfc/0007-bft-model-admission.md)に従い、下表の「0019/11/モデル別規則の更新」の新規決議は初期Mainnetの対象外。当時の12件は実装の静的確認8件、初期対象外1件、当時の接続待ち3件。旧記載を履歴として残す。現行の原契約と選択規則の診断は継続する。[clients76の実装と回帰](t13-client-authority-and-receipts.md)でモデル権限と途中注文の再照合を更新した。

## 操作別の受入表

[正本](../rfc/0019-clients-rpc-and-diagnostics.md)と[ADR](../adr/0019-clients-and-cause-preserving-diagnostics.md)に基づく今回の12件。実装確認8件、実装残1件、接続待ち3件。前回から掘り下げた論点を含むので合算しない。全20 RFCの完了率は未確定。実装確認は通常経路と回帰定義の静的照合に限る。各網で元の採択版が発効した操作にのみ適用する。

|要件ID・根拠節・版|対象と受付境界|入力・権限・時計・上限|通常入口から消費先|保存・undo・再開|観測と拒否理由|未実行の回帰と期待値|実装commit・判定|
|---|---|---|---|---|---|---|---|
|0019/暫定決済/別署名者、0016|現行MOE3と受理DAA|認証済み順序、競合移転・委任・承認の原期限、前後残高・委任額|position-receipt、resident_observation/action → AssetRows::resolve_writers|選択履歴の通番全区間を再計算。別人の通番は本人の記録に入れない|期限外を除いても効果が一意でなければ不明。旧観測は昇格しない|foreign_movement_window_is_checked_at_acceptance_without_borrowing_its_nonce と foreign_delegation_expiry_recomputes_the_suffix_and_preserves_the_grant で後着入金と委任額を照合|ca92b307c1 実装確認|
|0019/履歴/注文比較、0015・0016|moe3-order-settlement-v1、明示保存|注文ID、block、root、公開世代、契約・行・出力の照合値|OrderSettlementPanel → readSettlement → CLI previous-block、previous-root|再起動時は旧行を再取得。同一接続のより新しい比較を優先。切断時は旧応答を破棄|取消・約定の撤回と入金差を分離。旧行なし、世代不明は未確認|order-settlement.test.ts、ledger-browser.tsx で同一売却出力の差替えを二重加算しない|562ea8f 実装確認|
|0019/支払/P2排他、0015|既存の外部P2払出契約|元依頼・通番・3入力、先行ロック出力0、件数・容量の既存上限|market-payout → Journal::open_guarded、dispatch_guarded|送信者ロック内で登録簿と付随記録を照合。ロック意図保存前にも逆向きの競合を確認|異常な旧記録は再利用しない。台帳を新規初期化しない|payout_open_preserves_the_book_when_escrow_would_fund_a_second_request、payout_does_not_store_an_intent_whose_output_another_plan_already_names、payout_inventory_refuses_orphaned_dispatch_and_receipt_sidecars|272182850c 実装確認|
|0019/外部履行/保存比較|旧V1、読取専用|genesis、policy、source、request、2件の保存ID、各16 KiB以内|Wallet compare_external_delivery、WASM compareExternalDelivery → market_checkpoint|同じ接続世代で両方の保存内容とハッシュを照合。停止はどちら側でも保持|受領参照の欠落、競合、元受理、frontier差を区別。時系列・現在履行はnull。再送権限なし|delivery_comparison_never_orders_frontiers_or_clears_a_stop と t12-wallet-rollback.cjs の checkExternalDelivery で左右入替と壊れたIDを確認|70b9a6fe11 実装確認|
|0019/11/新規GC2、0002〜0005・0007|新規登録の候補DAA|選択親、開示済みclass、承認、署名対象preimage、残存期間|paid_registration::prepare_reserved → SDK registered_execution::observe → P2事前登録、予約と署名|選択親ごとにnativeの新規受付を検査。再生には新規受付を適用しない|受付終了、profile未対応、binding不一致を区別。適合しない候補では署名に進まない|identical_decoder_cannot_rebind_a_previous_decision_or_rule で別承認、artifact、graph、layoutを区別。新規受付境界も検証担当が確認|56a8e0549e 実装確認|
|0019/11/未署名見積、0011・0014|native-unsigned-admission-quote|登録key、元期限、seed 64、入力、最大decode、trace、予約byte|mine-paid-series --quote → follow_on → paid_quote → PaidProgress|manifest、選択親、root、候補DAAで再照合。秘密情報を転送しない|初期の応答に該当欄がなければ未確認。最大回答数の全体を収める。予測から予約済みとしない|estimate_cannot_borrow_a_claim_or_another_registration で1葉不足、期限外、2の53乗超の1 byte差を拒否|56a8e0549e、a8f473d0d9、e226d18、e99b7ff 実装確認|
|0019/11/受理済みGC2、0008・0015・0017|元の署名済み版と開示時点の台帳|Original、executionContext、親、root、元登録と現在のYES|--inspect-rewards → series_award_receipts → paid_review → RemoteMinerPanel|再編後は当該Originalの認証から再開。旧契約を新しい承認で差し替えない|3台比較の executionContracts を modelRegistry、支払、報酬から別判定。旧応答・欠落は不明|historical_rule_and_selected_model_are_checked_separately_after_expiry、matching_registry_does_not_substitute_for_the_original_execution_rule|56a8e0549e、e226d18、e99b7ff 実装確認|
|0019/11/モデル別規則の更新|新規・既存の適用版|モデル世代と規則世代、決議・発効点、能力|SDK → Miner・Panel・Studio|元のruleと選択classから算出したruleを区別|MAD2世代を規則世代に転用しない。実推論の適合は RuntimeConformanceUnknown|下記④の情報で発効直前・直後、撤回、旧Claim再開を追加する|実装残|
|0019/認可/初回口座の照合、0001|初回契約に限る。移行用T12を分離|承認済みLaunchRules、Genesis、元の口座、手数料支払人|falcon account → Packet::execute、Review::first_launch → 事前見積と支払直前|再接続時に選択口座と設定を再読。Native専用の隔離契約はReader::Nativeで照合|旧Genesisの付替え、移行pin混在、設定の違いを初回登録に使わない|first_account_requires_the_installed_launch_and_excludes_a_relabelled_migration。統合後は④の網判定と②の復元を併せて確認|4e63821552＋3286a9d725 実装確認。T13発効は別判定|
|0019/認可/独立復旧、0001|元のFalcon受付契約|選択枝の申請、停止・取消・失効・確定、後継支出|OwnerHistory → pq_account、authority|同じ世代で元の資格と支払を再読|公開搬送と後継登録権限の未採択分は対象外。隔離網の実績を流用しない|pq_recheck_never_carries_a_withdrawn_freeze_into_the_current_authority と後継支出の再編を照合|②④の網別判定と履歴に接続待ち|
|0019/暫定決済/途中注文|同一受理内の複数操作|元の注文、予約・解放・約定と出力|注文索引 → market_action/effect|同一受理の前後の間にある明細を要求|一意でなければ保留|foreign_approval_overwrite_cannot_hide_different_allowances_at_the_target。途中注文行は別途必要|①に接続待ち。[C03 の164追補](t13-implementation-finish92-handoff.md#handoff164) 0c547d961f d285d66b40 12164a8f08 / Studio cd09354 28ab79e。[C03 の166追補](t13-implementation-finish92-handoff.md#handoff166) 885064acd5 dddff1f24c 6a1e02d39e 805f0f5d41 Studio 1013f81。[C03 の167追補](t13-implementation-finish92-handoff.md#handoff167) 31dc1c2b28。[C03 の168追補](t13-implementation-finish92-handoff.md#handoff168) ff634b97d5 Studio fbdfcbe。[C03 の169追補](t13-implementation-finish92-handoff.md#handoff169) Studio 59a809a。[C03 の170追補](t13-implementation-finish92-handoff.md#handoff170) b0aaab5bf5。[C03 の171追補](t13-implementation-finish92-handoff.md#handoff171) 69d8709a0f 1d1a8f0efd |
|0019/外部履行/現在照合|元の提供者契約|依頼IDと認証済み受領、保護済み台帳|GuardedLedger → 提供者照会|局所比較だけで停止解除・再送しない|現在受領の未取得を維持|提供者再照会と台帳復元の同一依頼を確認|提供者と②の保護台帳に接続待ち。[C04 の164追補](t13-implementation-finish92-handoff.md#handoff164) 12164a8f08 |

## 引継ぎ

- ①の途中明細は、選択親・root、受理元、処理順、所有者、モデル、注文ID、各予約・解放・約定と支払出力を結ぶ必要がある。②の独立復旧は read_owner_at、last_successor_at、successor_payments_at を同じGenesis・選択親・状態root・世代で認証する。②の4b31ddd968と④の1a7d318a32で fresh_falcon_profile と reader_launch の網判定を調整済み。③の単独版には未統合。④の uses_genesis_contract は既存の網判定を置き換える。③の口座検査はその直前に実行する。④とのファイル単位の仮マージで両方を確認。旧分岐点からの直接マージには別ファイルの競合があるので、①の統合履歴を使い、③は4e63821552と3286a9d725の両方を含む末尾で取り込む。起動、同じ台帳の再読、旧T12、隔離Native、未承認のT13、承認済みの初回契約で結果を比較する。
- ④の署名対象の規則選択には、元の登録参照、規則世代・hash、決議と有効区間、選択根拠、発効前・失効・競合の理由が必要。既存のモデル承認と数値規則hashのみでは確定不能。版別のローカルbackend対応実績も別途必要。Studioの見積が示すのはnativeが開いたデコーダと資源限度まで。
- 共有予約のない別ホームや全保管先の同時巻戻しに対する排他は保証できない。P2の支払実績は保護台帳と実出力から判定し、旧V1の記録とは集約しない。ブラウザ保存は任意の比較用。再取得に必要な履歴が欠けた場合は保持ノードの履歴を復元して同じ原本を再照会する。
- 次会期は[全46項目](../devnet/verification-46.md)を各会期の台帳に新規記載。A01〜A13、B01〜B15、C01〜C07、D01〜D11は全件未実測。検証担当の固定候補で前回手順を継承し、全6モデル、6交代・第7世代、全席停止、並列Job、障害復旧、負荷を維持。C01〜C07で受付前後の規則と3台比較、4台Finalを照合。D01〜D04で上場から連続板への移行、別署名者の期限、保存注文を比較。D07・D09〜D11で旧資産、鍵、支払、供給を確認。全てで切断、再起動、同じ高さの別枝とIBD後に再読する。
- 差分、Rust構文、Studioの変更TS/TSX 39件、CJS構文、仮統合のコードを静的確認。型検査、ビルド、回帰実行、ノード、実DB、署名、送金、公開発効、配備、pushは未実施。初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、後続Jobの無人受理、全体完成、独立監査、公開再現は個別に未判定。

## Agent Graph

合成入力のみ。各担当のgit-dirの clients70 にプレビュー、使用量と採否を記録。gpt-6.3-astra high の4件が完了。入力589、出力17,040（うち推論5,135）、計17,629、推定0.686312米ドル。自動実行・独立監査への算入なし。

|担当・工程|SHA256|入力／出力（推論）|採否|
|---|---|---|---|
|主担当 review|ae521abff3bef57bbcb3eb8935fe87daf33fc81ea222698f81078adcd91602f5|151／4,743（1,494）|元契約と現在の比較、別承認と欠落の区別を採用|
|POSITION tests|3aa850fbfc06bb007a688a341411ade768fef4a2e4644677771fc969ff46740c|143／6,433（2,431）|期限、処理順、後着入金・委任の組合せを採用。別の参照実装は不採用|
|Wallet review|18c27586a5b09301e9fd2c9bc4494ececd3f7e32c3ea1ce65b4214564359ce38|159／4,373（657）|停止維持、時系列を推定しない比較を主担当がWalletとWASMに実装。P2は別に照合|
|Studio review|94f68fca1ae500692403204eb358d29bfd213277dbf37b59f59393fb29edd9e6|136／1,491（553）|中止信号、最新比較の優先、旧行の再確認を採用|
