# T13　外部Jobの配送計画、原本の復元と選択履歴の再照合

2026-12-28　Codex③ clients72。専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)・[原則](../PRINCIPLES.md)・[全20組のRFC・ADRと入口](t13-client-completion.md)・[前回](t13-client-certified-attempts.md)・[Studio手順](../../../MISAKA-Studio/docs/ledger-observations.md)。今回の追加はクライアントの運用検査、読取、手元の原本復旧に限定。合意、発効、支払権限、原期限は変更していない。

|リポジトリ|作業の基点|統合担当が取り込む実装先端と内訳|
|---|---|---|
|LLMarket|79663c7f69 → 1c46c0d756。専用側 a24b11e604 で統合41125a0d82の配送と選択注文の依存を取り込み|**f29b2f7487**。注文 b23858b2ac、配送 6a737648ed、役務原本 f29b2f7487|
|MISAKA-Studio|4a7c01ef3b → b18128a。73a8655で統合fc163c2の売却受領表示と旧序数制限を維持|**3b10ab9**。Falcon 7ba1b3b、注文 c989f14 と競合解消73a8655、役務3b10ab9。手順2fc16b1|

単体の c989f14 は使わず、競合解消を含む先端を用いる。統合側の seller receipt 実装を保持した。統合元のcheckoutには書き込んでいない。以下はコードと回帰定義の静的照合。試験成功、独立監査、全機能完成、公開有効化の判定は行っていない。

## 通常の入口と復元後の観測

[RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md) §§1〜7・9〜11と[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md)の読取と診断を共通に適用。旧応答と現契約を混ぜず、元の受付時点で有効なprofileと履歴を使う。

|対象契約と入口|入力、保持と再開|期待する結果と回帰定義|
|---|---|---|
|0004・0008・0010・0011。remoteの [Schedule](../../misaka/palw/remote/src/review_delivery.rs)、CLI [review-job-delivery](../../misaka/apps/cli/src/minimal_services/delivery.rs)|固定親に準備したv2 offer、候補DAA、ローカルの配送全量。候補再読と同じ接続・sinkを照合。交代、再送、他Job、後工程の時間と共用回線を含める|各担当の全区間、終端と供給窓を確認。別Jobや重複で欠落を埋めない。retries_overlap_and_competing_jobs_do_not_cover_a_missing_interval、all_replacements_and_supply_must_fit_strictly_before_the_original_deadline|
|0010・0015。CLI [sign-review-job](../../misaka/apps/cli/src/minimal_services/job.rs)|設定時は鍵を読む前に同じ検査を実施。見積後の予約前と送信前にもファイルを再照合。Unixの既存入力予約と署名記録にSHA-256を結合。未設定時は従来の記録形式を維持|不足・制限不明・差替えでは進めない。実測不足は独立。reviewed_inventory_cannot_be_swapped_or_partly_configured、planned_consent_is_distinct_but_unconfigured_recovery_keeps_original_bytes|
|0001・0015・0019。Unix [restore-service-packet と service-receipt](../../misaka/apps/cli/src/paid_submission/manual_job/dispatch/recovery.rs)|原本と同名の .job-signatures からscope、intent、完了記録、宛先、送信記録を照合。元のgenesis、正規バイト、取引IDを確認。欠けた出力だけを排他的に復元|未完了、宛先欠落、矛盾、上書きは拒否。全送信記録欠落は signed-no-dispatch-evidence。送信権再作成・鍵読取・再送なし。completion_before_handoff_recovers_only_the_packet_and_never_infers_dispatch|
|0008・0015・0019。Studio [役務の照会](../../../MISAKA-Studio/crates/misaka-studio-runtime/src/api/observation/wallet.rs)|ローカル設定 service_packet と公開subject ID。原親、取引・署名ハッシュ、選択受理、直後の子ブロックが確定する原本を区別。保存は公開IDと識別子の照合用ハッシュを個別選択|子待ち、履歴不足、原本未観測、同一offer又は登録の成立、撤回を分離。service_packet_uses_only_the_configured_original_without_writing_or_restoring、selected_service_acceptance_requires_the_same_job_or_enrollment_and_committing_child、ledger-browser.tsx の再接続|
|0015・0016・0019。SDK [read_order_payment_review](../../misaka/palw/sdk/src/moe3_settlement/payments.rs)、CLI order-settlement --include-refund・position-receipt、Wallet/WASM observeMoe3OrderUpdate|主注文と差替え前の注文、受領先、費目、個別明細を同一の先端・DAA・取込世代・公開世代に結合。途中変更時は再照会。単体照会では以前の注文位置があっても支払履歴は previousKnown=false、matched=null|同額の改善分と取消残額を区別し、同一の出力を一度だけ数える。履歴不足は complete=false。improvement_and_cancelled_remainder_are_distinct_even_at_one_recipient_and_amount、replacement_payment_checkpoints_follow_the_outer_wallet_publication|
|0016・0019。Studio [単体注文](../../../MISAKA-Studio/ui/src/lib/order-settlement.ts)|既存の売却受領またはモデル移動と、任意のpaymentComparisonを照合。明細から再集計。部分読取で以前の入金を今回の受領に足さない。旧版の比較情報は不明|世代不一致、件数不一致、別の過去履歴を拒否。部分読取は入金比較のハッシュを新規確定しない。standalone credit coverage binds unique outputs、order_review_never_joins_another_generation_or_order|
|0001・0019・0020。Studio [Falconと役務](../../../MISAKA-Studio/ui/src/lib/wallet-observation.ts)|元の識別子の照合値を接続ごとに明示保存。Falconは操作再照会と同一世代のowner状態、受理中ならその位置の履歴を確認。元操作の移行・拒否行だけを比較|再起動後の別原本、過去の非同期応答、別世代は表示更新不可。世代欠落は不明。a Falcon slot fingerprint pins the original、Falcon review joins only the selected operation log、a selected service carrier needs the exact original|

## 外部配送の入力と再現手順

1. prepare-review-job の出力を使い、同じ接続設定で `palw review-job-delivery --pinned-block BLOCK --offer FILE --json` を照会する。最初の時刻、応答窓、役務数、開始余裕、元期限は合意時計の絶対msとその差。ローカル実時刻で転送を許可する値ではない。
2. [統合82](t13-delivery-preflight-82.md)と同じ `plan`、`turns`、`cold_bytes` を4 MiB以内の通常ファイルに置く。外部のscopeは `external-review-v1/<genesis>/<profile>`、対象jobは準備済みoffer ID。各対象転送は `[役務順,開始byte]`、競合転送はnull。各役務は同じ受取先で全範囲を満たす。共有ホスト、経路、他Jobと保護義務を差し引いた残制限を含める。
3. 同じ照会に `--delivery-plan PLAN` を加える。十分性は運用者が申告した範囲の必要条件。sign-review-job で使用する際は `--delivery-plan PLAN --delivery-plan-sha256 DIGEST` を揃える。計画なしは未確認のまま。計画のSHAは台帳の署名対象を変更しない。実測なし、転送完了、供給権、報酬の状態は別判定。
4. Unixで完了記録の保存直後、出力前、応答消失時を個別に再現する。出力だけが欠けた場合に限り `palw restore-service-packet --packet ORIGINAL` を使う。配送計画や鍵を再度必要としない。`palw service-receipt --packet ORIGINAL` とStudioで受理位置を再読。送信履歴なしは未送信と断定しない。比較位置の保存は従来通りCLIの明示操作のみ。
5. [46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は今回全て未実測。Devnet会期なし。担当会期で46行を事前作成し、B04・B05・B08の同時負荷、C01〜C07のFinal、自然当選、報酬拘束、成熟、UTXO決済、再投資、無人後続Jobと再編をそれぞれ追う。D01〜D04は混在市場、D07は凍結・復旧と旧資産、D09はメタデータ、D10・D11は同じ原本を外部クライアント各入口と各網の採択済み契約で比較する。別会期の結果を加算しない。

## 残件と検証範囲

[前回の4群](t13-client-certified-attempts.md#未接続と再開条件)を更新。今回の外部署名前検査は接続した。選出後の実在庫・共有回線と元の消費量による再構築、別ホームの競合、提供者の現在受領と同じ依頼の照合には実際の保護台帳が必要。次は配送実行記録と当初の割当区間を照合する。モデル決議と数値規則の世代別発効、公開独立復旧・後継の認可と旧権利全件、選択履歴に個別の行がない混在注文は引き続き本体・復旧・契約担当と接続が必要。欠落を残高や現行世代から推論しない。新しい保管域の排他や全モデルの通常運転を実証した扱いにしない。

Rust・TypeScript・JavaScriptの構文、差分、統合候補の競合のみ静的確認。ビルド・型検査・回帰実行・実DB・署名・支出・公開操作・配備・pushは未実施。REVIEW_HOLDを維持。

## Agent Graph

合成入力のプレビューと送信SHA256を照合。gpt-6.3-astra high、3件completed。入力420、出力16,570（推論4,137を含む）、計16,990、推定0.666160 USD。同内容の再送や生成コードの自動実行なし。APIは独立監査に含めない。

|担当・工程|SHA256|入力／出力（内数の推論）|採用した範囲|
|---|---|---|---|
|主担当 review|bc8525c41395ec6551c74d605740b0f66977645361bc874a82565fb528baed01|157／6,744（434）|計画、実転送、署名原本復旧の分離。重複区間を除いた全範囲と他Job負荷|
|POSITION tests|0800a3443a02fe0bee6366d181a06ed927377918b4e692eaf1c489bc3a11008d|128／7,628（2,901）|別イベント、混在支払、旧序数、受領先と履歴欠落|
|Studio review|b49657ab5aa384f2f0ba04e7ae4f6a9ee39d275a6302ab42b684125e8da25c53|135／2,198（802）|公開世代、当時の原本、現権限と証跡欠落の区別|
