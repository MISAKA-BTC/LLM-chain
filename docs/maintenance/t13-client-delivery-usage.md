# T13　選出後の配送、取消返金、Falcon移行の再読

2026-12-28　Codex③ clients73。[Goal](t13-client-integration-goal.md)、[原則](../PRINCIPLES.md)、[20組の入口・受入表](t13-client-completion.md)、[前回の未接続](t13-client-service-recovery.md)、[統合85の27件](t13-spec-decisions-85.md)に対応。通常の受付時契約とRFC-0019 §§1〜7・9〜11を適用。いずれも実装と回帰定義の記録で、実動判定は別担当。

|対象|開始版|担当差分と統合先|
|---|---|---|
|LLMarket|93385c2195|取消 c5287a0805、計量と外部Job aacba570d4・eb8f4bcf34。統合版 b59b5c2695 を 0df1ca8d7e で取り込み、選択済み役務 2caaec0e1d。統合版 da1662db13 の実測を 5871414ddf で統合し、対象別照会 eee119ed44。統合時はこの最終版までをまとめて使用|
|MISAKA-Studio|2fc16b1|取消 e0612e8、Falcon dbd4e40、操作手順 722ffc4。統合候補 a869dd1 と照合|

## 選出後の実転送と再開

RFC-0004・0008・0010・0011・0014・0019。実行済みの選出を新たに抽選せず、元の有償Jobと役務に限定する。[CLI](../../misaka/apps/cli/src/minimal_review_job.rs)、[対象照合](../../misaka/apps/cli/src/minimal_review_job/artifact_usage.rs)、[配送の実行と照会](../../misaka/palw/remote/src/delivery/runtime/observation.rs)、[提供元と取得](../../misaka/palw/remote/src/bin/palw-evidence.rs)を使用。

|入口と入力|照合・保持|失敗時と再開後の判定|
|---|---|---|
|既存の `palw review-job-delivery`、選出後の `artifact-hook`|合意時計の見積りと元のUnix区間表を分離。担当②の予約、選出したEXEC、元の範囲と試行枠を保持。producer、owner、各readerの行を区別|見積りだけで実転送としない。未選出、区間表や原本欠落は再取得。新規枠を割り当てない|
|`palw review-job-status --pinned-block CHILD --offer FILE --resident-delivery-plan PLAN [--delivery-reader N] --json`|Unixの既存選出記録から同じGenesis、offer、EXEC確定子、class、model root、元の役務を確認。N省略時はproducer。SDKの `resident_job::accepted` が選択子、親の状態、lease、profile、importと接続を再確認。前後の観測が同じときだけ `artifactDelivery` を付す|同じモデルを使う別Job、別の子、役務交代、選択履歴や使用量の変化は結合しない。元のEXEC確定子を再読。確定子が外れた場合は運転を再許可しない|
|同コマンドの独立した取得計画 `--artifact-delivery-plan PLAN`|外部取得用のscopeは `external-review-artifact-v1/<offer-id>`、jobはmodel root。指定時は取得時と同じ `--artifact-kernel-root` を使う。resident計画と排他|未指定はunobserved。単体のモデル取得は各席の資料提供・再実行を立証しない|
|`palw-evidence delivery-usage --delivery-plan PLAN`|従来の全体診断を保持。対象だけを見る場合は `--claim ID --roots FILE` 又は `--network-domain ID --class ID --artifact-root ID [--kernel-root ID]` を追加。選択分は後者に `--delivery-job OFFER [--delivery-reader N]` を併用|個別結果は提供先名を含まず、層別の実測バイト、失敗、不完全、計測できない試行を分離。使用中の行はobservedがnull。消費済み原枠、未消費数を実測量や再試行権に変換しない|
|通常の計量付き `fetch`、`publish`、`artifact-fetch`|転送前の消費を維持し、全チャンク又は全葉の読取確認、公開先からの全件読み戻し、[登録済みコンテナ](../../misaka/palw/remote/src/registered_container.rs)の照合を別ファイルに保持。既存ファイルの再検証もコンテナ確認に含む|転送後に記録が書けなくても検証済みの応答を保ち、勝手に別の提供者へ再送しない。最初に検証した公開manifest IDを現在の複製数、可用性、役務完了や支払の根拠に使わない|

明示再開は元の計画と保存した `--resume-usage DIGEST` を使う。usageDigestは全行の消費表と計画に対応し、実測値と確認記録は別に照合する。元のディレクトリがない明示再開は失敗する。独立計画を初期化できる通常起動との違いに注意。読取りや再開で過去の転送を自動実行しない。時刻、使用回数、対象が開いた時点より戻る場合は拒否する。前回のdigestと保存域全体を同時に失った場合、別ホームの競合、別端末で独立に作った計画の重複はこの局所記録だけでは判定できない。確認記録の欠落は未確認、破損は停止。元の検証可能な一式を復元して再照合する。

## 市場とWallet

- RFC-0015・0016。CLIの[注文原本の照合](../../misaka/apps/cli/src/palw_position/journal/observation/cancellation.rs)とStudioのPOSITIONで、同一ブロックに複数の操作があっても取消元、署名hash、受理位置、注文、支払者、返金キー、前後root、原期限を追う。差替え時は旧注文と新注文が同じ公開世代に必要。別取引による取消は元の操作に付けない。`signedCancellationRefund` は既存の返金への帰属だけを示す。通番、全資産差分、支払UTXO、支出可能額、外部履行は独立判定。旧応答で付加欄がない場合も支払を重複計上しない。
- RFC-0001・0016・0019。StudioのWalletで署名原本から **Check migration and recipient** を選択し、EVMの選択履歴、当該位置のaccount、同じ子が確定した移行記録を照合。受領先とモデルを固定した公開holdingsだけを読み、Genesis、親と先端、両root、DAA、import、公開世代を照合。拒否4、未確定、撤回では受領先を問い合わせない。旧単位は最大500,000、8桁変換。移行時の受領量、現在の保有、売拘束、保護額を加算しない。新規凍結の決議親と将来の発効DAAを区別。独立復旧の受理・料金・後継は根拠がない限り不明。

## 検証担当への手順と残件

1. local fixtureで原計画の消費前、転送中、応答消失、再起動、確認後の提供元消失を比較。使用表消失、古いdigest、計測行の破損、別kernel、別Job、別EXEC子、別のreaderでの混同を拒否する。回帰は `delivery_inspection_and_explicit_resume_never_initialize_missing_or_regressed_usage`、`local_verified_fetch_is_distinct_from_attempts_and_survives_provider_loss`、`publish_receipt_requires_complete_readback_and_does_not_imply_a_fetch_or_current_availability`、`matching_model_without_the_original_offer_scope_does_not_attribute_attempts`、`native_delivery_cannot_spend_a_forecast_or_reset_on_different_exec_or_model`、`selected_review_debits_only_its_own_turn_and_rechecks_four_roots`。
2. D01〜D04の取消、差替え、別の当選取引、支払記録なしをCLIとStudioで比較。回帰は `exact_listing_refund_survives_missing_carriage_without_promoting_the_nonce_or_credit`、`cancellation_refund_rejects_foreign_origins_and_preserves_a_different_winner_as_unattributed`、`replacement_requires_both_orders_and_consistent_allocation_roots` とStudioの `mixed receipts bind the order cancellation to its own signed transaction and selected source`。
3. D07の凍結決議と発効前後、旧資産の拒否、撤回、同先端の別世代、3回目の読取り中断を再現。回帰は `falcon_migration_credit_or_refusal_matches_the_original_and_selected_index`、`Falcon review joins only the selected operation log with the same publication and freeze history`、`Falcon EVM receipt separates inclusion, execution, refusal and credit at the selected index`。D09の承認・失効とD10・D11の各クライアント比較は[従来の受入表](t13-client-completion.md)を継続。
4. 今回はDevnet会期なし。[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全て未実測。検証担当の同一版・同一会期で46行を開始前に用意し、C01〜C07は6有償モデル、初回Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人後続Jobを個別判定。全体完成と公開再現も別判定。

[統合85](t13-spec-decisions-85.md)の新規契約は採択済み・公開未発効。①の市場とEXEC、②の復旧と配送、契約担当の設定を照合する。T13-MARKET-1は開設時の版、発効点、境界判定保留、価格基準と参照清算、5秒境界の表示可否が必要。旧市場・P2 v4だけから選択しない。AUTH_LIMITS_V1と信頼起点の世代、役務交代と原資別の支払、Court終端、元の価格・徴収条件が公開履歴で追えるようになった時点で対応する読取と再開を接続する。新規合意状態をクライアントで作らない。外部履行、独立復旧、複数ホームの排他、全モデルの無人循環は未立証。

変更Rust・TS・TSX・既存WASM回帰JSの構文と差分を静的照合。型検査、ビルド、回帰実行、実DB、署名、支出、公開操作、配備、pushは未実施。公開条件とREVIEW_HOLDを維持。

## Agent Graph

合成入力だけを使い、各プレビューと送信時のSHA256を照合。gpt-6.3-astra、high、全件完了。入力427、出力14,021（推論3,524を含む）、計14,448、推定0.564256 USD。回答の自動実行なし。独立監査には含めない。

|担当・工程|SHA256|入力／出力（推論内数）|採択範囲|
|---|---|---|---|
|主担当 review|bded71b5ffb68c4eaa52a857fae96a390a6880609ee20538f463c5645a274ccf|138／4,781（551）|事前検査、消費、転送確認を分離。保存後に履歴と転送記録を再照合|
|POSITION tests|b0c086ca24ddc97d0ba6c55e5d89a43540e8862a46d282c1d8514ce6d914cadf|148／6,381（2,273）|同ブロック取消、別取引、旧注文と根拠不足の回帰|
|Studio review|4b2052f33fc978ebb209d47f0cd37b74e70460d3f686bb3820f76d0515cefb4d|141／2,859（700）|凍結時点、3照会の世代と対象一致、加算防止、遅延時の中止|
