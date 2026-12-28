# T13　中断した支払、取消返金、鍵交代の再読

2026-12-28　Codex③ clients74。[Goal](t13-client-integration-goal.md)、[原則](../PRINCIPLES.md)、[20組の担当表](t13-client-completion.md)、[前回の配送と未接続](t13-client-delivery-usage.md)、[追加契約](t13-spec-decisions-85.md)に対応。通常の受付時契約を保つ。以下は実装と回帰定義の記録。運用合格は別判定。

|対象|開始版|担当コミットと照合先|
|---|---|---|
|LLMarket|69ae8ea45f|P2 471e770562、取消 e76081fcd2。統合版 9955561a5f を 36d1bc4eef で取り込み、検証済み原本の認可見積もり 06fb2c9d8c を追加。統合先の認可資源表が必要|
|MISAKA-Studio|722ffc4|鍵交代 750af9a、P2と取消 bc88b06、手順 83f0571、見積もりと手順 6f77a61。統合版 fde2a10 と照合|

## P2の原本と予約　RFC-0001・0019・0020

1. [SDK](../../misaka/palw/sdk/src/external_fulfillment/payout.rs) は署名意思を永続化した時点から元の取引IDを復元できる。署名済みバイトを出力せず、全件読取の検証済み対応を旧公開配列と分ける。旧配列の並べ替えや削除で対象を取り違えない。
2. [CLI](../../misaka/apps/cli/src/market_payout/dispatch/inventory.rs) は初回ロック署名前に、元の3入力・nonce・経路・登録先を確認し、将来の出力0を[別の予約](../../misaka/apps/cli/src/market_payout/dispatch/inventory/escrow.rs)として確保。署名の試行を消費してから署名に進む。署名後の搬送は同じ取引ID、署名済みハッシュ、元の予約が必要。既存の署名済み原本は従来の引渡し記録と照合。署名意思の段階で中断したものを再署名しない。
3. オフラインで `palw market-payout inspect-inputs --policy ID --journal DIR --request ID` または `--all`。Studio の **List local P2 requests** から **Open input inspection** へ進む。署名不明のロックだけに `lockIntentEscrow` を表示する。元の予約一式を確認できる場合だけ held が true。未確認は null。取引受理、現存UTXO、外部履行、再送許可を導かない。
4. 保護が必要な旧原本は同じ引数で `protect-inputs`。これは永続予約の書込みを伴う。旧結合予約を交換せず、停止したロック意思の出力だけを追加保護可能。既存の保護記録と予約が食い違えば原本一式を復元する。別の経路や出力へ移さない。新規署名なし。既に完了した保護は後続の失敗時も残す。
5. [共有台帳への加入](../../wallet/input-reservations/src/shared.rs) は [CLIの呼出元](../../misaka/apps/cli/src/paid_submission/grant_book/shared.rs) から同じ排他区間で試行記録を調べる。初回は加入元、加入済みなら共有側で署名意思IDと引渡し済みハッシュ、所有メンバー、全キーを照合。残存記録と矛盾する巻戻しを拒否。旧版に記録がない場合は未試行と推定しない。独立に保存した全証跡の同時消失は検出保証外。

## 取消と差替え　RFC-0016・0019

[署名原本の読取](../../misaka/apps/cli/src/palw_position/journal/observation/cancellation.rs) で `palw position-receipt --operation ID` を実行した際、履歴の終点、網、genesis、設定、世代、署名、元ブロックの位置、取消取引、配賦元と金額を確認できれば `cancellationCheckpoint` をローカルに出力。信頼する手元の原本専用。チェックサムは発行元を認証しない。Studio はブラウザへ渡さない。

[OrderUpdate](../../rpc/core/src/market_order.rs) の parse と read_with_refunds、直接の getMoe3OrderUpdate、Wallet の rememberMoe3OrderUpdate と observeMoe3OrderUpdate の入力に使用。取消は旧注文、差替えは新旧の順で指定する。[対応付け](../../rpc/core/src/market_order/cancellation.rs) は同じ受理ブロックと払戻しを再確認できた場合だけ matched。公開世代や配賦が不明なら unobserved。別の取消は differentCancellation、別ブロックで再受理なら differentAcceptance。元のCLIで履歴を読み直す。配賦根拠の矛盾は更新を止める。次の比較用カーソルに出所を引き継ぎ、支払は既存の信用比較で一度だけ数える。部分読取で最後の完全な支払比較を消さない。

## 鍵交代と認可見積もり　RFC-0001 §11.7.2

Studio の **Check account** と **Check operation and account** は [所有者の索引](../../misaka/apps/cli/src/paid_submission/falcon/owner_inventory.rs) の世代、親の権限、公開点、総額、保留、差引を照合。未索引、直接鍵の資産、独立復旧は不明を保つ。EVMの切替とnativeの残高を分ける。

`wallet falcon receipt --owner ID --operation ID` と **Check operation** で[保存済み原本](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt.rs)を検証後、[共通表](../../consensus/core/src/pq_accounts/auth_limits.rs)から[静的見積もり](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt/estimate.rs)を再計算。登録・交代・紐付けの手数料入力を1回だけ加算。Falcon呼出しは外側の1認可のみ。Studio は取引と原本検証結果、方式別の回数・認可バイト・単位、合計を再照合。原本の検証に必要な旧情報が欠ければ不明。内部呼出し、実行費用、発効、枠の確保、受付可否を保証しない。旧署名本文への追記なし。

## 検証担当への引継ぎ

- C01〜C07、D07・D09〜D11。署名直前、保護の途中、署名後、搬送後を別々に復元し、別ホームの同じ出力、加入前後の巻戻し、消費記録と異なる原本を照合。SDK の `interrupted_payout_signing_stays_inspectable_and_never_begins_twice`、CLI の `pre_route_intent_needs_its_own_escrow_without_replacing_funding`、`enrollment_verifies_attempts_in_the_locked_home_then_the_shared_book` と escrow.rs の2件、Studio の P2 input inspection を使用。
- D01〜D04。取消、差替え、別ブロックへの再受理、同一tip再公開、旧接続先、部分支払を比較。RPC の `cancellation_pin_survives_both_cursors_without_a_second_credit` ほか2件、CLI の `signed_cancellation_import_binds_the_verified_source_and_each_order_id`、WASM の t12-wallet-rollback.cjs で両入口の改変拒否を確認。旧版fixtureをT13実績に含めない。
- C・Dの認可と再開。Studio の `rotation_binds_the_native_owner_generation_and_keeps_unindexed_scripts_unknown`、`estimate_requires_an_original_and_an_exact_static_sum`、wallet-observation.test.ts、ledger-browser.tsx で同一公開点と異なる世代、索引外を比較。CLI の `original_authority_estimates_count_the_verified_fee_once_and_never_claim_admission` は登録・交代・紐付け・呼出しの順に 44,294／81,369／45,857／1,563 B を期待。
- 構文のみ確認。Rust は rustfmt の標準出力、TS・TSX は createSourceFile 40件、WASM回帰JSは node --check。両リポジトリの git diff --check と上記統合版への仮マージで競合なし。型検査・ビルド・回帰実行は別担当。実DB、署名、支出、公開発効、配備、push は未実施。隔離会期は開始せず、A01〜A13、B01〜B15、C01〜C07、D01〜D11の全46項目は未実測。次会期は[全件の台帳](../devnet/verification-46.md)を事前作成する。
- [市場86](t13-market-review-86.md) の発効履歴と開設時契約、T13-MARKET-1の価格帯・境界保留・清算は選択履歴での外部照会と突き合わせが必要。AUTH_LIMITS_V1 の発効と全経路合算、独立復旧、別ホーム実動、外部履行、役務交代から原資別支払・全モデル再投資までの無人継続は未判定。担当①の市場、②の復旧、設定・検証担当と照合。初回Final、自然受賞、拘束・成熟、決済、再投資、後続Job、全体完成、公開再現を個別判定する。

## Agent Graph

gpt-6.3-astra、high。合成入力のみ。プレビューと送信時のSHA256一致、全件完了。入力455、出力14,496（推論3,926を含む）、計14,951、推定0.583480 USD。回答の自動実行なし。独立監査には含めない。

|担当・工程|SHA256|入力／出力（推論内数）|採択範囲|
|---|---|---|---|
|主担当 review|9a317dd01f20f1da46d2e9a2775a7a5baa7b8b4a5b174759d5a593c06ce273f8|165／3,265（543）|残存する試行と原本の矛盾、加入元のロック、未知からの再署名禁止|
|POSITION tests|d5b99bc4f3cb12f56c95c3733cdb0c64862cb04854ae266187d1f64588be0a90|145／9,309（3,091）|両カーソルの保持、部分、再編、重複防止|
|Studio review|d351b5f041978a6ed26b4427ed6600ce79a3298efacc437fb11b5c4a2b72f227|145／1,922（292）|旧世代、保留、ゼロと不明、EVMとnativeの分離|
