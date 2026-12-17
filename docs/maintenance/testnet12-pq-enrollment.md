# Testnet12 復旧名簿・旧資産移行の準備

公開発効は保留中。ここで扱うのは公開記録の照合用データ。署名、鍵生成、登録送信、送金、DB更新、発効予約は行わない。入力票には秘密鍵・seed・パスフレーズ・署名原文・個人情報を入れない。登録済み公開鍵と公開記録の参照値だけを扱う。

## 12月15日以降の手順

名簿、EmergencyFallbackPlan、旧所有者の同意を利用者が手作業で提出する手順は廃止した。以下の旧入力票・キットは過去の記録と任意の照合用。新しい判定では選択親上の登録と移行同意を検査する。資格・計画が存在しない場合は復旧未成立として保留する。既存権利が確認できて同意がない場合は元の所有者のまま凍結保全する。

固定した4台の会計点とその選択子の出力を使い、リポジトリの現行スクリプトで次を実行する。旧キット同梱のスクリプトにはこの機能がない。

```sh
python3 scripts/ops/testnet12_pq_prepare.py --directory "$CAPTURE" --post-directory "$POST" --from-ledger
```

旧POSITIONでは市場・旧所有者の順で保有量と保有開始DAAを保存する。SHA3-512の入力はASCIIの `MISAKA/testnet-12/precut/frozen-whole-positions/v1`、会計ブロック、DAA、Blue、会計後PALW root、行数、各市場ID・所有者ID・整数単位数・開始DAAの順。IDは64バイト、数値はu64リトルエンディアン、開始DAAは不明なら0の1バイト、既知なら1の1バイトと数値。原額を小数8桁の最小単位に直した表示も照合する。

`palw-market-migration-audit --frozen-positions --testnet12` に会計後の `post.borsh` と選択子が認証するPALW rootを渡した出力を、別の検証用コピーの `post-frozen-positions.json` に置くと再計算値を比較する。比較結果の `componentReceiptMatched` はJSONの一致だけを表す。Rustの独立実行には固定バイナリと実行記録を別に照合する。旧2市場の保全候補は全資産の凍結rootや発効許可に使えない。台帳を更新せず、未対応の権利と復旧の確認は未完と報告する。

## 基準点と限界

2026年12月15日 05時35分59秒 JST の公開4台の選択先端は DAA 30,039、Blue 123,089。採取時の `capture.json` の SHA-256 は `8d47129a6abede243e0c460f0c54e1953f08f38477ab5f1b837a751a0751a77b`。先端会計の未成熟報酬68行、18,852,985,889,712 sompi。先端が認証した **親** の PALW 資料 `parent.borsh` は671,889バイト、SHA-256 は `8b34bbfe8d7b424c48295b7811492ea5947cb96dd09ff230a8e484499900fe75`。親の義務関連91行には補助記録も含む。個別Court数とは区別する。先端の決済照会では未処理anchor 15、未認証Final anchor 6。旧注文の未精算件数は別途集計が必要。

親資料の再検査では DAA 30,038 の7モデル行で、同一の旧所有者IDに属する2市場のPOSITIONを確認した。行 `ebf44d0aa…` は10,000単位、`f1c5635c6…` は198単位。各市場の発行量が保有・在庫・償却の和と一致し、実準備金は拘束下限以上だった。残存Claim 83件の内訳は voided 62、receipt_licensed 15、final 6。親のNative支払キューは0件。これらは旧所有権の移行認可やEVM精算完了の証拠にはならない。後続ブロックでの変更も照合する。

この基準点は資料作り専用。先の DAA 30,036 の観測に基づく30,236には発効予約がない。再開時には4台で正規の選択状態、移行を認める期間、旧所有権、nonce、世代を取り直す。別枝・別世代・過去の記録を現在の許可に読み替えない。

## 会計と同じブロックの旧POSITIONを照合する

第2版以降は、会計を読んだBlue 123,089の直後の選択子Blue 123,090が認証する状態を使用する。両者のDAAは30,039で同じ。ブロックID、選択親、PALW root、会計のvestingRootを照合した。4台から二度採取した資料のSHA-256は `3d3b93a0c0cfca73beea96f074034c45832f06152eb8cb32d5b56ca28c0af846` で一致。Rustで再検証した対象ブロックの7モデル行、旧持分2行、保持Claim 83行、Native支払待ち0行は、上記の親資料から変化していない。独立した全履歴の精算検査は残る。

`post/post-market.json` の旧市場について、assetにモデル行ID、ownerに旧所有者ID、quantityに1単位あたり10の8乗の最小単位を使う。入力票には2市場の持分をあらかじめ記入した。権利ID・契約条件の参照・移行先・処置は未記入。同じ旧所有者IDの2行を同じモデルの残高として合算しない。移行しない場合は両側で同じ権利を保存し、処置をfreeze、recipientを当該ownerとする。記入値だけでは台帳の所有権は変わらない。

前回の入力票は保管し、新しい照合には第3版を使用する。`--check` には子ブロックの証跡が必要。旧持分を両側から省いた場合も拒否する。旧市場の全件照合とは別に、他の資産・債務の独立した棚卸しを行う。

## 入力票第3版とNative報酬明細

この基準点では第3版を使用する。旧版は検査履歴として保存する。1行に複数の受取先と準備金があるため、旧版の「1行1権利」という仮定を撤回した。旧資料だけでは、残高がある会計点の `--check` は通らない。

公開4台から取得した2組の親状態を `4b1058125` の照合ツールでそれぞれ復元した。両方の `post-vesting.json` のSHA-256は `e98005335a87122028d1aee02c140284e77f02d9701b55fcf558b9c2d0548a01`。配分は元契約どおり保持し、移行準備だけを行う。

| 区分 | 正の配分件数 | sompi |
|---|---:|---:|
| 採掘者 | 62 | 16,967,687,300,778 |
| 検証席 | 310 | 1,885,298,588,810 |
| 受取人を持たない準備金 | 62 | 124 |
| 合計 | 434 | 18,852,985,889,712 |

68行のうち6行は金額ゼロ。ゼロ行も失効・削除せず履歴に保存する。残り62行の採掘者・検証席は372件、異なる支払payloadは11個。payload数は独立運営者数や所有者数を表さない。旧契約の支払先や条件を変更しない。

1. 認証された `post.borsh` について、通常の市場照合に加え `palw-market-migration-audit --vesting --testnet12 post.borsh 直後の選択子の親状態ルート` の出力を同じフォルダの `post-vesting.json` に保存する。再取得時は独立に復元した出力とSHA-256を確認する。別のブロックの出力は使えない。
2. `source.nativeVesting.payees` の順序で、各 `rewardLinks` のclaim・legIndexを維持し、独立に照合した権利ID、旧所有者、照合記録のSHA-256を `rightId`、`owner`、`verificationReceipt` に記す。索引0は採掘者。検証席は1から数え、同一支払先でも合算しない。支払payloadやBondを所有者IDに代入しない。
3. 移行前後の権利一覧にはこの各明細を1回だけ、同一権利ID・旧所有者・金額で対応させる。ゼロ行と準備金を個人の権利に含めない。準備金は当該契約の保存・会計照合で扱う。移行の承認、署名、旧契約の保全を別途検証する。入力票だけでは受取人と鍵の関係を証明できない。

## 入力票と照合

ローカル配布フォルダでは `SHA256SUMS` に照合用ファイルを列挙した。原本を保管し、作業用コピーで編集する。Python 3.11以降を使用する。リポジトリから実行する場合は `scripts/ops/testnet12_pq_prepare.py` と採取先ディレクトリを指定する。

```sh
shasum -a 256 -c SHA256SUMS
python3 -B testnet12_pq_prepare.py --directory data1 --market data1/market.json
cp -n preparation.json working.json
python3 -B testnet12_pq_prepare.py --directory data1 --post-directory post --gaps working.json
python3 -B testnet12_pq_prepare.py --directory data1 --post-directory post --commitments working.json
python3 -B testnet12_pq_prepare.py --directory data1 --post-directory post --check working.json
```

- `preparation.json` の `source` は変更しない。`row-fields.json` は配列に入れる1行の書式見本。nullのまま提出しない。識別子は明示のない限り非ゼロの64バイトを小文字16進128桁で記す。SHA-256の参照は64桁。参照先の公開記録は独立に入手して検証する。
- `--gaps` は未記入の欄を一括で表示する。空欄なしでも、入力の妥当性や権利の全件性は判定しない。
- `--commitments` は復旧の版・世代・名簿・計画の入力後に、登録記録と比較するための未署名の2値を計算する。計算値だけで登録を証明できない。現物と照合した値を `recovery.roster_commitment` と `recovery.plan.commitment` に記入する。
- `--check` は不足・矛盾があれば終了2。終了0も入力の構造と整合の確認に限る。署名、鍵所持、運営独立性、登録の正規履歴、全資産の網羅、予約の実在は別に検証する。`activationAllowed` と `signaturesVerified` は常に false。
- 再採取にはリポジトリの通常の観測用依存が必要。許可済みの異なる4台へのローカル転送を用いて `--directory 新規保存先 --capture PORT1 PORT2 PORT3 PORT4` を実行する。前後で選択先端やimport世代が変わった記録は使えない。選択子が付いた後に `--directory 新規保存先 --post-directory 子の新規保存先 --capture-post PORT1 PORT2 PORT3 PORT4` を実行する。取得した `post.borsh` と子の親状態ルートでRustの市場照合を実行し、同じディレクトリの `post-market.json` に保存する。次に `--directory 新規保存先 --post-directory 子の新規保存先 --template` で入力票を作り直す。オフライン検査ではRust出力の独立した取得経路とダイジェストを照合する。
- 同じ親の `palw-market-migration-audit --testnet12 parent.borsh 親PALWルート` の出力を `--directory data1 --market ファイル名` で照合できる。親のモデル、旧POSITION、残存Claim、支払キューの確認に限る。EVMの精算・次の子で実行する処理の完了は別途照合する。

## 分担して検査する手順

入力票第3版の各担当は同じ `preparation.json` から作業を始める。検査ツール第3.1版で入力票の書式は変わらない。片方が未記入でも、もう一方の検査を先行できる。

| 担当 | 記入する部分 | 検査オプション |
|---|---|---|
| 独立復旧担当 | `recovery` と `enrollmentEvidence` | `--check-enrollment` |
| 旧資産照合担当 | `assets`、`rewardLinks`、`ownerRecords`、`inventoryEvidence` | `--check-migration` |

```sh
python3 -B testnet12_pq_prepare.py --directory data1 --post-directory post --check-enrollment working.json
python3 -B testnet12_pq_prepare.py --directory data1 --post-directory post --check-migration working.json
```

両者とも `source` と公開網の識別子を維持する。部分検査の出力には対象外の検査を false で記録する。両方の記入後に同じ入力票で `--check` を実施し、証跡の重複を含めて照合する。証跡の内容、実際の署名と所有権、公開台帳の登録状態、発効の可否は別途確認する。

## 停止済みDBでの市場記録の照合

`--directory data1 --post-directory post --archive-pin` が出力するJSONは選択子から確認した会計点の固定値。配布フォルダの `archive-pin.json` と比較する。DBの先端を使って期待値を作り直さない。

1. Linuxでリポジトリの `kaspad` の例 `t12-market-close` を固定版からビルドする。通常サービスにはインストールしない。停止済みのアーカイブと、これに対応する外部profileを用意する。
2. `scripts/drills/testnet12_offline_db_migration.py --market-archive --input 入力JSON --output-parent 独立作業領域` で事前検査する。入力は `backup`、`binary`、`profile`、`pin` の絶対パス、独立に確認した `backupManifestSha256`、`binarySha256`、`profileSha256`、`pinSha256` および `minimumFreeBytes`。作業領域はバックアップと分離する。実行にはLinuxの隔離機能とmount権限が必要。
3. 同じ引数に `--execute` を加える。隔離したネットワークとマウント名前空間で元DBを読取専用にする。初期化書込みは使い捨ての上層に限定する。事前・事後のファイル検査と終了コード、`preserved.json` と `receipt.json` を確認する。先端不一致や履歴欠落で失敗した場合は移行を保留する。
4. 同じ会計点の `market.json` を `--directory data1 --post-directory post --archive-report 結果ファイル` で照合する。親状態の `data1/market.json` とは別のファイルを使う。過去の会計点の成功を転用しない。旧台帳に記録された債務の履行を調べるもので、独立した全注文・EVM会計の検査は残る。

## 復旧担当の登録資料

1. 認証済みの選択状態から `prior_policy`、`crypto_generation`、`roster_generation` を取得する。各席に登録順のseat ID、operator ID、SLH-DSA-SHAKE-256s公開鍵64バイト、所持証跡・独立管理証跡それぞれのHash64を記す。席・運営者・鍵・証跡の使い回しは拒否する。名簿全体の独立検証記録のSHA-256を `enrollmentEvidence` に記す。
2. 事前登録するEmergencyFallbackPlanの制限、凍結時policy、後継policy、後継descriptorの各IDと最低予告幅を記入する。暗号停止後の独立復旧に旧方式の署名を必須としない。参照実装は `crypto/pq-auth/src/governance_draft.rs` と `consensus/core/src/config/params/pq_fence.rs`。
3. 4席は空欄の例。正規名簿を認証された順序・人数で使う。7席中5票は署名だけで595,840 Massとなり、現行の同一ブロック上限500,000を超える。人数・定足数は変更しない。4席中3票でも費用、共有予約、検証量、実際の収録を確認する。
4. `capacity` には実際のフレーム上限バイト数、freeze・activationごとに票断片を除く費用取引全体の一時Massと既予約分を記す。freezeの費用policyは `ML-DSA-87` または `ML-DSA-87 AND SLH-DSA-SHAKE-256s`。V1の分割搬送と限定復旧費用は隔離用。推算残量を公開収録実績には含めない。

## 所有者・移行・凍結資料

1. `assets.inventory` は旧台帳から独立に出力する。`coverage` の全16分類に、該当なしを含め集計根拠のSHA-256を置く。全体の別検証記録のSHA-256は `inventoryEvidence`。権利ID、資産、所有者、条件の各Hash64と最小単位の数量（非負整数の10進文字列）を記す。この票の `reward` はNative報酬の正の受取明細ごとに1件。単位はsompi。別の未払責任は `obligations` にも原契約で記録する。
2. `assets.migration` に同じ権利を過不足なく記し、移行は `migrate`、未移行は `freeze` とする。凍結では旧所有者を維持する。`obligations` は契約・受益者・責任主体・原期限・旧読取規則・金額・状態を両側で維持する。状態は `pending`、`contested`、`matureUnpaid`。
3. `registrations` は移行する旧所有者ごとに1件。旧所有者、新受取人、PQ鍵、同意本文はHash64、旧認可・新鍵所持の署名資料と独立検証記録は各SHA-256。`ownerRecords` の1件に同一本文が認めた全権利IDを列挙し、登録と同じ相手・鍵・本文・検証記録に加えてnetwork、genesis、基準ブロック、nonce、期限DAAを拘束する。公開時には原文・署名・所有者登録台帳を照合する。これらのJSON自体は署名対象や新しい合意形式を定めない。
4. 両側の `market` に旧注文・返金・売却代金・未精算・次の子での精算・繰延返金・手数料の照合記録SHA-256と全件数を記す。未確認はnullのまま保留する。未完了をゼロ扱いしない。
5. RFC-0020 §12.7に従い、旧履歴・新旧規則・境界親・実際の旧資産・復旧・IBD・4台一致と配布物を検証する。公開発効は保留の解除と新たな明示判断を要する。

## 第3.2版の独立照合

同じ選択ブロックとその状態に対する登録・資産・市場の資料をそろえる。入力票は引き続き第3版。配布物の `templates/` は `--independent-templates` の出力を分割した未記入のひな型であり、監査結果は含まない。

|照合ファイル|ダイジェスト欄|根拠|
|---|---|---|
|`inventory.json`|`inventorySha256`|独立した資産・債務棚卸しと支払い、報酬明細の対応|
|`archive.json`|`archiveSha256`|同じ会計点まで復元した `t12-market-close` の出力|
|`market.json`|`marketSha256`|独立に照合した市場の受理履歴、精算履歴と各件数|
|`enrollment.json`|`enrollmentSha256`|登録主体・参照記録・復旧名簿と計画の照合|

各ファイルの原本バイト列のSHA-256を `digests.json` に記録し、この一覧自体のSHA-256を独立した経路から取得して `MANIFEST_SHA256` に設定する。配布物の `SHA256SUMS` は未記入ファイルの整合確認にだけ使用する。作業票と証跡は配布物と分けて保存する。

```sh
python3 -B testnet12_pq_prepare.py --directory data1 --post-directory post \
  --check-independent working.json --independent-inventory inventory.json \
  --recorded-market-history archive.json --independent-market-history market.json \
  --independent-enrollment enrollment.json --independent-digests digests.json \
  --independent-digests-sha256 "${MANIFEST_SHA256:?}"
```

終了0は指定資料間の整合を示す。資料の作成者・運営の独立性・署名・精算成立・台帳上の効力は別途確認する。DAA 24,338の履歴はこのDAA 30,039のキットに代用できない。発効候補の確定時には当該の親状態から再取得する。

## 第3.3版で確認できる親目録の範囲

`--check-independent` が一致すると、`parentInventoryAudit` に会計点・UTXO、復旧登録資料から読み取った暗号方針と世代・名簿・計画、資料のSHA-256、市場の照合範囲を出力する。履歴上の会計点で資料間の差を見つける用途に限る。`parentInventoryReady` は常に `false`。

`missingParentInventoryFields` の各項目は境界直前の正規選択親で再取得が必要。EVM、所有者、鍵世代、移行、凍結、残存契約、市場精算、監査済みコードを照合する。署名者の権限・鍵の所持・署名原文の検証も残る。入力票のハッシュや空値で不足欄を補ってはならない。

## 12月17日　旧報酬の照合

`--from-ledger` は `post-vesting.json` がある場合に各行の原順序と全支払先キーを検査し、`nativeVestingReview` に内訳を返す。欠落時はnull。支払キーはPALWの現行実装に合わせ、producerはClaim ID、seatは支払先payloadを各専用domainでBLAKE2b-512に入力し、先頭バイトをそれぞれ00・feとする。同じ受取先への複数席を別々に数え、キーの種類数と区別する。0額の履歴と受取人のない準備金も照合する。既に移動したキューは別集計。エクスポート自体の真正性・所有者の確認・精算・全目録の確定は別途必要。[実履歴の照合結果](../evidence/palw/testnet12-fence-30835-rc1/native-vesting-1217.json)

### 12月17日　同一台帳からの明細の再出力

DAA 31,195で保存した `post.borsh` と選択子の認証した親PALW rootを使い、Linux 95の既存ツールで `--vesting` を再実行。Macの保存済み明細と全バイト一致。[対象版と各SHA256](../evidence/palw/testnet12-fence-30835-rc1/vesting-replay-1217.json)。同一台帳からの再計算で、別系統の台帳取得ではない。

`testnet12_pq_prepare.py` の `--vesting-replay-sha256` には、別に復元した生出力のSHA256を渡す。既存の報酬行がある場合、`--check-independent` はこの照合がないと不成立。`--from-ledger` だけで読む場合も、指定すれば一致を確認し、不一致なら停止する。未指定での診断は `nativeVestingReplayDigestMatched=false`。同じ明細から作った自己申告値では独立確認にならない。元の実行ファイルと台帳の取得経路、保有者との対応は別に確認する。
