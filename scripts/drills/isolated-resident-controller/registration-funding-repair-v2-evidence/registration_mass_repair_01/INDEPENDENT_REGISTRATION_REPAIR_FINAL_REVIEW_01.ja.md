# 通常登録の資金修復・独立最終レビュー

## 結論と固定ソース

以下の3ファイルについてソース確認と必要な offline 検証を完了した。独立 **131/131 PASS**、禁止 API 呼出し・実 native 実行・実署名・実送信は0。現在の限定的な修復経路に未解消のソース所見はない。実行時の native unsigned quote、実受理、現 source・期限・lock の確認は引き続き必要である。

| 実行ファイル | SHA-256 |
|---|---|
| normal_owner_replacement_v2.py | e7c4a4582d2a67f8df29091cca19fabd97f20c7a9a21a54a6f6e6952def0a0c5 |
| prepare_replacement_pacing_plan_v2.py | 6dd6fc6c97888091ad805f49680686be14d3871ab98f70855080b2beb723e291 |
| normal_replacement_batch_locks_v11.py | 6a73c181b748d42042e2af3ed22c6de8ff2cee70403e0b2a8ef163c5674d87e2 |

## 変更と保持する条件

owner0 の元 funding 受理 `ccfd872e9208867b2ce8bdc0b942694ff5dbf7f4c14e40b4a0eef4444e9fd439` を保持する。追加の通常 top-up は100,000,000 sompi、その coin と元 funding の exact 2 inputs による通常 self-send の output0 は **元担保 +50,000,000 sompi**。各取引の fee cap は従来の5,000,000 sompiで、担保額・420P配分・最大8 active・ROLE blue5750 / release DAA2957 は不変。owner1–3 の新 funding は担保 +100,000,000 sompiとする。

4台の unsigned native quote の source、19-field schema、入力順序・額・所有 script、fee、change、3種類の mass を照合する。maxBlockMass500,000に加え、各 mass に standard上限480,000を要求する。最悪fee5mでも self-send の釣り銭≥50m、owner0登録の釣り銭≥45mとなる。金額の根拠は別保存の source note に記載した。

各修復段階の現 source に対し残操作数12→11→10を使って、最後の操作にも最大16 childrenの余地が残る必要条件を署名前に確認する。実 blue5698 の開始時には `5698 +3×11 +16 =5747 <5750`。この最小予測は完了保証ではなく、DAA を blue から換算しない。

新しい typed repair は、元 funding・top-up・consolidation の原本参照、4台の元 selected acceptance histories、元2 inputsの消費、現在の exact2 outputs、保護対象の参照、native wire ID/bytes を再生する。元 receiptや失敗 batch を書き換えない。register の既存 native sign / accept の関数本体は AST 一致のままであり、新修復 output0への厳密な funding 接続だけを quote に加えた。

新 pacing2 は exact helper を SHA確認して実際に lazy importし、consolidation_review / repair_pending_proof / repair_history を実行する。原3..16 children、元blue/DAA、現在4台の pending bytes・inputs・outputs の検査は維持する。未知の schema・helper・body・source は拒否する。実行後の受理を preflight metadata から推測しない。

v11はv10に対する3箇所の module/path 名変更だけで、逆変換した bytes は元v10 SHA `d30e90be6513f966a9f5ec5109c402bbeb757638bf774870a5d8c64400ca04f2` と一致する。owner0 の実 registration 受理後に、元 funding とその registration の completedPrefix2を用いる。残りはowner1–3のfund/register/capability計9操作であり、repair2操作を旧batchの完了に見せかけない。

## 独立検証

| 検証 | 件数 | 最終 report SHA-256 |
|---|---:|---|
| real repair/source/quote/run/pending/acceptance/registration-prepared graph | 59 | 0f3d41bd5c51bfe2af553a5bf92283d9159801e12bd35352cbd8a240545ab652 |
| actual4 native top-up quotes・standard mass・fee・入力・reserve境界 | 54 | c3c38346b85074ea359cf6740efce8913e8c2fa9044a2a1abac43f437e0ff5b0 |
| real lazy import・repair proof・4 histories・pacing prepareと負例 | 18 | 20aa62d419c953cf11139140db40efc0458d6e8392f71b135c6394f365b5a371 |

使用したテストの SHA は順に `f1d7b97db376951e586e0566d6bf85ce19952d4c5111651cb13ce76ebcf23a2e`、`623accfeecf96a80439eea3588302e0dcf0373ba1298c5e9a0809f9971f07158`、`24d7cd0a3576b294ff9aba826a8e973fd592bc8a4c2248ff308135cd810b4ef4`。

pacing の初回 report01 は、現在runtime e465の immutable JSONが fixtureになかったため停止した。原reportとテストpreimageを保存し、実既存 JSONを読み取りだけで取得して SHA `e465cc7f125721368f251da5cdefd1262b0ea4695bcda3250023a0de199e31eb` を確認した。check_refは保持した。最終report02は18件すべて成功し、各負例はそれぞれの具体的な拒否理由を要求する。初回の失敗を成功扱いしない。

## 証拠の範囲

元受理receipt・keys公開receipt・4 native top-up quotes は保存済み実データである。後続の quote、署名bytes、process応答、選択履歴、UTXO、登録bundle は明示した synthetic transportであり、実署名や実 native 受理を証明しない。既存の認証済み runtime snapshot / Bond collection も明示transport境界で、新しい修復・source・wire・history・保護・reserve・quote判定は実関数を通した。pacing graphでは正しい `__file__` / SHA の新helper objectを読み込み、旧objectで代用しないことも確認した。

原失敗event484（exit33 / storage842105 / sign0）と元受理済みfundingは保持される。本レビューを根拠に native lockを迂回したり、保留中の署名を再実行したりしない。実 native操作はrootの既存手順で1回ずつ行い、曖昧な結果は原本を残して停止する。

source根拠の保存物は `registration_mass_audit_01/NATIVE_SOURCE_EXCERPTS.json` SHA `0e09f5ab4b9c349a10c5066bb23e380bcb9939a275491be0ca5d32b0d8b926c9`、`REGISTRATION_STORAGE_MASS_SOURCE_BOUNDARY.ja.md` SHA `bc620b7a83d1d7305bf26acad3baabc6ec7faaea372b5f11024fd876e7602910`。native sourceは固定a614342e3e1f9f6b894407ab6ae8c76de5f4040aと照合済みである。
