# testnet-12 初回共通 TB1 の容量採択資料

## 採択対象の共通役務は全署名ML-DSA-87

公開鍵2,592 B、署名4,627 B。4席・3用途、1入力1釣銭の取引形状で算出した。送付先、段階のcut、最終3署名、実際の容量予約はこの表からは決まらない。計算元は[共通役務の署名前レビュー](../../../scripts/drills/tb1_common_recovery_request.py)。

| 1件のcarrier | payload（B） | compute Mass | transient Mass |
|---|---:|---:|---:|
| 苦情 | 4,908 | 23,109 | 49,596 |
| 訂正 | 5,040 | 23,241 | 50,124 |
| 整合 | 4,772 | 22,973 | 49,052 |
| Ready | 4,839 | 23,040 | 49,320 |
| 共同Ready | 72 | 18,273 | 30,252 |
| ROLE凍結 | 236 | 18,437 | 30,908 |
| release batch（3席・3 dealer） | 15,147 | 33,348 | 90,552 |
| release batch（4席・4 dealer） | 20,472 | 38,673 | 111,852 |
| 短時間freeze証明（各用途） | 14,277 | 32,478 | 87,072 |
| 前任3席の通常後継認証（ROLE） | 14,292 | 32,493 | 87,132 |
| certificate参照／ROLE割当 | 136 | 18,337 | 30,508 |
| owner・役務・3用途の鍵束縛（1席） | 33,964 | 52,165 | 165,820 |

通常交代の署名票は私信1方向あたり4,698 B、4席間の全12方向に各1回で56,376 B。各席の署名ロック・最大4票・保存証明の論理サイズは1交代33,724 B。双方とも形式から求めた値で、私信の再送、物理ディスク占有、既存Courtの保存義務は別途扱う。

署名前レビューの `reviewedStagePolicy.singleAssignmentCapacity` は、指定した計画1件について、6列それぞれのblue区間の最大予約とDAA区間の最大予約を加算する。期限が隣り合う区間は二重計上しない。輸送できる最小の取引単位と、この合算がpartitionに収まることを別々に確認する。これは初回案の下限で、他世代との重複・未決Courtの延長保管は選択台帳上の予約検査で照合する。以下の旧計測とpruning待機の記録は、短時間profileの公開条件や新しい数値の採択根拠には転用しない。

**短時間方式の日程制約。** 4席release batch用の第6段階と証明用の第7段階は、同じ用途の同じDAA窓を予約する。transient Massの下限はEXEC・PANELがそれぞれ111,852＋87,072＝198,924、ROLEが111,852＋87,132＝198,984。3用途の公開窓が同時に開く計画は合計596,832となり、TB1だけでtestnet-12のブロック上限500,000を超える。2用途でも397,848〜397,908を使い、さらにblue段階と既存の義務の余地を要する。公開窓を順に置く案ならこの3重予約を避けられる。VSSの事前準備まで順番にする必要はない。実際の期限・余裕は対象計画で照合する。

**公開までの時間。** DAA 23,485 までの[連続193ヘッダー](testnet12-tb1-key-registration-clock-23485.json)で、各closeの深度成立後にfreeze証明、release batch、その参照が別々の選択ブロックに最速で収録されると仮定した。Nodeはbatchの親でfreeze証明が既に成立し、公開参照の親でbatchが既に収録されていることを要求する。[検査箇所](../../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs) 1用途の187窓は最短431.529秒、中央値480.255秒、最大550.351秒。EXEC公開と同時にPANEL closeが成立すると仮定しても、連続2用途の181窓は最短885.747秒、中央値951.893秒、最大1,060.346秒で、600秒以内は0件。末尾12窓は観測不足。これは重複窓のヘッダー時刻差で、署名収集、LLM計算、候補受付、実収録遅延は含まない。10分を1用途と2用途通算のどちらに求めるかで、現在の設計の評価は変わる。

### I17 SCHEDULEのfreezeからcertificateまで

上記193ヘッダーから、将来10選択区間を観測できる183個の開始点を比較した。これはSCHEDULE用の独立した試算で、EXEC・PANELの段階別予約へ加算する際には重複する公開窓を別途検査する。各開始点でReady完了とfreeze成立を仮定し、3選択区間後に署名、4区間後にfreeze証明を収録、5区間後に受理する。release開始blueに達した最初のtipでshareを公開できた場合、その後の3ブロックでbatch収録、受理、certificateを順に行う。freeze・releaseの双方で最速収録を仮定した。実署名・通信・保管・混雑・実LLM・Court時間は含まない。[SCHEDULEの時刻検査](../../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule.rs)

| freezeからrelease開始までのblue差 | releaseから排他的期限までのblue差 | 全条件を満たす窓 / 183 | 成立窓の最短／中央値／最大（秒） | 600秒以内 |
|---:|---:|---:|---:|---:|
| 6 | 4 | 147 | 599.260 / 732.263 / 876.553 | 1 |
| 6 | 5 | 163 | 599.260 / 732.263 / 876.553 | 1 |
| 7 | 4 | 167 | 610.780 / 795.673 / 915.360 | 0 |
| 7 | 5 | 183 | 610.780 / 795.673 / 915.360 | 0 |

再計算には開始点からの相対位置を使う。位置3でblue差3以上かつDAA差1以上、release開始までblue差3以上を要求する。位置5のblueはrelease開始未満。位置6以降で初めてrelease開始に届く位置をjとし、jのblueから排他的期限まで4以上、位置j+3のblueが期限未満の窓を数えた。所要秒は位置j+3と開始位置のヘッダー時刻差である。末尾10開始点は全ケースで除いた。

この4候補中、7・5だけが観測した全窓に収まる。判定は重複する過去の窓での最速モデルに限る。これをtestnetの期限保証・10分達成・採択値に使用するには追加の根拠が要る。とくに実際のfreezeがReady完了より遅い場合、同じ絶対期限で使える余裕は減る。

**1用途の期限余裕。** 同じ標本でcloseから公開参照までのDAA・blue差を直接数えた。最速収録の187窓ではDAAが全て＋3、blueが＋6〜7。公開参照のDAAは期限未満でなければならず、この標本を全て含む最小の排他的期限はclose DAA＋4となる。収録がさらに1選択ブロック遅れる仮定では186窓でDAA＋3〜4、blue＋7〜8、600秒以内117窓。2ブロック遅れる仮定では185窓でDAA＋4、blue＋8〜9、600秒以内17窓。両遅延ケースの標本を含む期限はclose DAA＋5。これは最初から公開窓が開く場合の比較で、計画の絶対期限を決めるには各用途の実際のcloseの位置、releaseFromDaa、既存の搬送義務と収録遅延を併せて評価する。

**通常の世代交代に必要な期限余裕。** ROLEの割当確定で後継4席の役務が決まる。各席の鍵登録は別々の選択ブロックを使い、前任3席の認証を載せるブロックは親で4登録すべてを読む。[鍵登録の受付](../../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs)・[後継認証の受付](../../../consensus/core/src/palw_tb1/common_role/handover/authorization.rs)。上記193ヘッダーで、ROLE freezeから割当までを短時間公開の最速収録、続く5ブロックを鍵登録4件と認証1件に使うと仮定した。両端を観測できた182窓でfreezeから認証まで745.737〜1,055.369秒（中央値886.658秒）、割当から認証まで291.517〜525.095秒（中央値417.654秒）。末尾11窓は観測不足。この標本を全件含む排他的期限はfreeze時DAA＋7、または割当時DAA＋4である。実際には前任ROLE期限と前任役務期限の早い方が締切になる。署名・通信・混雑、release開始を待つ時間、認証後の世代切替は含まない。採択する期限の余裕は別途必要になる。

**初回4鍵登録後のVSS開始。** 認可収録から4席目の鍵登録までの4選択区間は、同じ193ヘッダーの189窓すべてでDAA＋2、blue＋4〜5だった。新規準備には4席目が最初のblue cut未満であることに加え、各用途の私信開始時のDAAがその用途の `releaseFromDaa` 未満であることが必要。したがって、この標本の最速収録を前提に3用途すべてを開けるには、各release開始は認可収録DAA＋3以降を要する。これは通信時間を含む期限余裕ではない。署名前レビューの `freshVssStart` は、4鍵が期限内に揃った観測窓について、用途ごと・全用途で私信がまだ可能だった件数を示す。[選択履歴](testnet12-tb1-key-registration-clock-23485.json)・[役務端末](../../../kaspad/src/palw_tb1_holder/successor_exchange.rs)

**初回VSS交換のblue余裕（4席全員、3用途同一の交換締切を想定）。** 現行の共通役務workerは1回のpollで高々1件のVSS私信を処理し、次のpollまで500 ms待つ。1用途につきdealer行12件とcross-check 48件で計60件。各席は他3席との送受信で30件を担当し、3用途すべての正常交換には各席90回の処理が必要となる。最初のpollを即時に実行できても、90回の間には少なくとも89回の待機、合計44.5秒が入る。通信・暗号処理・fsync・再送・投票処理の時間は含まない。3 dealerだけが成立する場合や、用途ごとに異なる締切には、この全員完了条件を適用しない。[役務端末のpoll](../../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[サービスの待機](../../../kaspad/src/palw_tb1_holder.rs)

同じ193ヘッダーについて、各観測blockを認可収録と仮定し、4選択区間後を最後の鍵登録とした。下表の差は「認可blockのblue＋指定値」に初めて達するblockの時刻から4席目の登録blockの時刻を引いた値。DAA側は閉じないと仮定し、4席目まで観測できた189窓のみを集計した。

| 認可blueから交換締切まで | 登録時に既に締切 | 登録後44.5秒未満 | 44.5秒以上 | 締切未観測 |
|---|---:|---:|---:|---:|
| ＋5 | 16 | 80 | 92 | 1 |
| ＋6 | 0 | 9 | 178 | 2 |
| ＋7 | 0 | 0 | 186 | 3 |

この3案では＋7で初めて、締切まで観測できた全窓がworkerの待機時間だけを満たす。これは今後の計画で除外すべき短い日程を見つけるための比較で、＋7でVSS交換完了を保証する根拠にはならない。実際の署名対象には認可の最終収録可能位置、各用途のrelease開始DAA、実通信時間を併せて評価する。[元のヘッダー](testnet12-tb1-key-registration-clock-23485.json)

**既存Court・通常処理との照合。** V11の34,000 BはCourt objectの符号化量に基づき、完了chunkでは過去chunkの再構成量も課金する。通常取引の入力、署名、釣銭のMassは別に発生する。34,000 BからCourtが実際に占めるブロックMassを一意には決められない。仮にCourtの2件が各1入力・1釣銭で、他の通常処理とTB1 blue段階がゼロの場合でも、ROLE公開の198,984 transient Massを確保すると、Courtの2件に使えるpayload合計は最大60,272 B（500,000 − 198,984 − 2 × 29,964 を4で割る）。これは同時収容の条件で、Court契約に適用する制限値ではない。

過去のTIR Court計測の原票は `8b66607a30f3b3878b9ec4c2ae9dcf74c1845c35:docs/evidence/palw/studio-values-2026-10-22/raw/mac13-1-m1max-2026-10-22/court_verify.json` にある。`position_close_forged` のtile 8・16はそれぞれ1,000試行、最大close 33,821 B（fixture）。これを3 Bの外枠と上記の1入力1釣銭で運ぶ場合の試算はcompute 52,025、transient 165,260。仮に同形2本とROLE公開枠198,984を重ねるとtransient合計529,504で、通常処理を加える前に29,504超過する。対象21件の旧BASE契約がこの形状を必要とするかは未確認であり、この値を既存Courtの保護量として採択する根拠はない。

**旧BASEの識別。** IBM の DAA 23,469（照会前後同一 sink `14901c4221465324cee2f84d6c835738c786a71a55bf77643c6070561fdec5a3b78198d823f136c765142112093bac5f895a5f56fee9b49f51712e5972af163e`）で、保存済み21件の共通classを照合した。`getPalwClasses` は `isBaseClass=true`、`held=false`、`registeredDaa=0`、`getPalwClassContexts` は `PALW-BASE-0/rc`、`source=build_ledger`。配備版 `e4da2f2d6` のこのRPCはTIR登録があれば `chain_ir_registration` を返す。合意側の `TirShardCourtAccused` も対象claimのTIR登録を要求する。したがって、このclassの予約を評価する際に、上記TIR専用one-moveの33,821 Bを必須量に算入する根拠はない。旧BASEのshard、checkpoint、sessionについては個別の受付条件と段階ごとの搬送量を照合する。[Court受付](../../../consensus/core/src/palw_state_v2/objects.rs)・[class照会](../../../rpc/service/src/service.rs)

**BASE-0 の close と搬送量の試算。** 保存済み `legacy-audit-replay.log`（SHA256 `8862f6bc08d0b4c88d419021cc7fb0240c433fe4234a4fc9918fe9cc6fe20361`）で13件の execution・trace・output の一致を確認した。全件 `leaves=None`。このログに leaf 開示資料は含まれない。class の admission 試験に記録された BASE-0 の最大 close は52,704 B。仮に申立ての refutation・artifact openings・prompt opening 合計がこの値なら、version 2 B、3 hash 192 B、2 outpoint 136 B、leaf index 8 B、Option tag 1 B、署名長4 B、ML-DSA-87署名4,627 B、外枠3 Bを足した payload は 57,677 B。上記と同じ1入力1釣銭なら transient は 260,672。ROLE の198,984と同居すると残りは 40,344。この試算は1件の想定形状に限る。実 Claim の搬送実測には同じ roots に結び付いた leaf の refutation・openings が必要で、21件の契約の予約上限は未確定。[class の close 試験](../../../consensus/core/src/palw_class_admission_v2.rs)・[申立ての符号化](../../../consensus/core/src/palw_shard_court_v1.rs)

**TB1HCR01 の容量下限。** 1割当で3用途の公開窓を分離しても、予約計算は各資源列のblueピークとDAAピークを足す。blue側には少なくとも訂正1件（23,241 compute / 50,124 transient）、DAA側にはROLEの同一区間に4席releaseと後継認証の2枠（71,166 / 198,984）が必要になる。合計下限は **94,407 / 249,108 Mass**。既存Courtと通常処理に残せるのは最大 **405,593 / 250,892 Mass**。V11 が有効な受付では、上記の 57,677 B を単一の `ShardCourtAccused` として収容する想定を除外できる。この操作は OneMove であり、課金対象は Borsh object 全体。外側の version（2 B）を引いても 57,675 B で、1ブロックの OneMove 上限34,000 Bを超える。1入力1釣銭で上限いっぱいの単一申立てなら payload は最大34,002 B、transient は165,972。TB1 の下限とこの1件を引くと84,920残る。これは session 系操作、通常取引、他世代の予約を含まない。終端後も既存の異議予約を持つ Final は追及可能で、期限だけから義務を消去できない。[操作の分類と課金](../../../consensus/core/src/palw_court_capacity_v1.rs)・[ブロック予算検査](../../../consensus/src/pipeline/virtual_processor/processor/palw_accept.rs)・[Final 後の受付条件](../../../consensus/core/src/palw_state_v2/objects.rs)。この下限は候補の除外用であり、全段階の収容を保証する採択値ではない。[予約区間と加算規則](../../../consensus/core/src/palw_tb1/stage_capacity.rs)

容量の試算は保護量未入力でも実行できる。署名本文・署名者用 packet・公開用 carrier を出力する際は、既存 Court と通常処理を合わせた compute / transient の必要量を `--protected-block-mass COMPUTE TRANSIENT` で指定する。両列とも正の値を要求し、TB1 の全予約枠を差し引いた残りと比較する。入力値の根拠は採択資料で確認する。上記の84,920は残余であり、必要量の実測値には使えない。


**署名済み取引の比較用測定。** 過去のローカルブロックの原票は `8b66607a3:docs/evidence/palw/g14-17000/measurements/M-CAP/raw/native-capacity-preflight-2026-10-26/p64-c6-n1-00.stdout.log`（SHA256 `10f9b722054e6eac2ba48c5190032759f11fb4a6ac89baeab7c0869c0c9aafc7`）。別ブロックに入った単発のsealとfilingは、それぞれobject 4,898／6,244 B、署名済み取引Borsh 12,412／13,758 B。現行1入力1釣銭の式によるcompute/transientは23,101／49,564、24,447／54,948。別の6件同居filingでは296,736 transientを搬送し、裁定は4件。この形状とROLE公開枠を重ねる試算では500,000 − 296,736 − 198,984 = 4,280 transientが残る。搬送件数・裁定件数を区別し、旧BASEの必要最大量は別途確定する。

署名前レビューの `externalBlockMass.outsideTb1Partition` は、ブロック上限から**TB1全体に設定したpartition**を引いたcompute・transient Massを示す。他のTB1世代が使いうる空きを外部資源に二重計上しない。既存Courtと通常処理の必要量をそれぞれの実取引形状から独立に確定できた場合は、`--protected-block-mass COMPUTE TRANSIENT` で合計を照合する。未指定時の `protectedRequirements: null` は未計測を示す。[Courtの課金処理](../../../consensus/core/src/palw_court_capacity_v1.rs)・[ブロック全体のMass検査](../../../consensus/src/pipeline/body_processor/body_validation_in_isolation.rs)

**署名形式の独立照合（OpenSSL 3.6.3、ローカル一時鍵）**。共通Readyの `TB1RDY03`、212 Bの署名本文、署名context `MISAKA/TB1/testnet12/common/Ready/v2` で純粋ML-DSA-87の署名を生成した。公開鍵2,592 B、署名4,627 B、wire 4,839 Bを確認。正規contextでの検証は終了0、旧context `MISAKA/TB1/testnet12/Ready/v1` と、本文のtagだけを旧 `TB1RDY02` にしたケースは各終了1。対象1試験成功。使用した入口はOpenSSLの `pkeyutl`。既存ノードバイナリに新型Readyを測る正規の単体入口を確認できていないため、native検証時間の単価は未測定。[再現する試験](../../../scripts/drills/tests/test_tb1_common_ready87.py)

**共通Readyのnative検証時間（未測定）。** 対象crateのテストに `measure_common_ready87_verification` を追加した。ビルドの許可後に用意する同一commit・同一digestの最適化済みテスト実行ファイルで、次の1件を指定する。実行ログにテスト1件の成功と5組の所要時間があることを確認する。

```sh
"$TB1_TEST_BINARY" --ignored --exact palw_tb1::vss_public::successor_ready::common_ready_tests::measure_common_ready87_verification --nocapture
```

4つの公開テスト鍵で作った異なるReadyについて、選出鍵での受理と別鍵での拒否を計測前に確認する。各組は通常のReady検証関数を64回呼び、経過時間をnsで記録する。署名作成・履歴読取・通信を含まない。この値と他段階の実測を分け、各ノードの壁時計値を合意パラメータに直接取り込まない。

**短時間freeze証明のnative検証時間（未測定）。** 同じ最適化済みテスト実行ファイルに対し、次の対象を指定する。

```sh
"$TB1_TEST_BINARY" --ignored --exact palw_tb1::short_freeze::tests::measure_short_freeze87_certificate --nocapture
```

現行codecの14,277 Bの証明を使用し、通常の `ShortFreeze::verify_packet` で3席分のML-DSA-87署名を一括検査する。計時前に正規証明の受理と最後の署名者の鍵を取り違えた場合の拒否を確認する。各組の所要時間を32で割ると証明1件あたりの時間になる。署名作成・選択枝の確認深度・台帳書き込み・役務端末の通信は計時外。Ready単体との比較には同一実行ファイル・CPUの結果を用いる。

**4席共通役務のrelease復元・証明照合（未測定）。** 上記と同じ最適化済み実行ファイルで、通常のrelease検証が呼ぶ多項式復元と、証明の直接照合・seed導出を個別に計時できる。

```sh
"$TB1_TEST_BINARY" --ignored --exact palw_tb1::releases::tests::measure_four_seat_release_reconstruction --nocapture
```

資格dealer数3・4と公開席数3・4の4通りで、事前に各dealerの復元定数と期待値を照合する。各組の `reconstruction_ns` と `verify_seed_ns` はそれぞれ32 batchの合計。正常なshareを用いた処理時間で、署名・通信・履歴読取・台帳書込は含まない。

公開VSSの最大件数は1用途48／16／16／16件。無苦情で資格dealerが3ならReady最低9件を検証する。1回の選択履歴読取で、payload長×4だけでもブロック上限から署名検証数は段階順に25／24／26／25回以下。公開履歴の再読を数えるときは該当段階の選択ブロック数を掛ける。鍵束縛4席の合計は208,660／663,280 Mass。現行の[台帳適用](../../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs)は初回認可と各席の鍵登録それぞれに、ブロック内の lifecycle 取引が1件であることを要求する。初回認可1ブロックの後に鍵登録4ブロックが必要となる。[workerの新規準備](../../../misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common.rs)は最初のexchange cut未満に限るため、最初のcutを C とすると認可収録時のblueは最大 C−5。これは各選択ブロックでblueが1ずつ進み、遅延なく収録できる場合の上限である。

初回復旧と4席の鍵登録を別々の5ブロックで処理する場合、1入力・釣銭1出力では最大の単一取引が鍵登録（52,165 compute／165,820 transient Mass）になる。各上限500,000から引くと、同じ各ブロックでCourt・通常処理向けに確保できる量は最大447,835／334,180。これは初期5取引の収録に必要な境界値で、実際のCourt需要や採択すべき予約量は別途照合する。署名前レビューの `initialCarrierPacking.headroomAfterLargestCarrier` は指定した保護Massと最大取引の両方を差し引いた残余を示す。

同一DAA窓に4席releaseとその参照を予約すると、1用途の必要量は57,010／142,360 Mass。旧比較と同じくCourtの両枠が各34,000 Bの標準形取引1件という仮定に限り、Court後の395,598／168,072から引いた残余は、1用途で338,588／25,712、2用途で281,578／−116,648、3用途で224,568／−259,008となる。1用途でも同時に1件の訂正を予約すればtransientは24,412超過する。この例は既存Courtの保護量の確定値ではない。

短時間freezeと後継認証を含まない旧87構成では、私信は1用途でdealer 12交換×11,874 B、cross-check 48交換×11,742 B、合計706,104 B、3用途2,118,312 B。含むのはアプリケーションの両方向の正常送達各1回。CPU・ソケット再送は別。1席のファイルはReady 4,839 B、最大release 5,111 B。3用途・1割当の論理保存量は役務のみ94,795 B、冷キャッシュ12鍵を含め125,899 B。2割当が重なる同一レイアウトで鍵再利用なら220,694 B、全鍵更新なら251,798 B。いずれもファイルの内容長で、DB・ディレクトリ・既存Court・枝替えを除く。以前の4ノードの割当済みディスク実測は旧サイズのまま保存する。

**TB1HCR01の保存量（4ノード実測）。** 4 dealerがReadyとなり、EXEC・PANEL・ROLEの公開、前任3席の後継認証を終えた1席のファイル構成を再現した。公開鍵キャッシュ12件を含む131ファイルの内容長は259,369 B（キャッシュ除外時228,265 B）。各ノードの稼働DBと同じデバイス上の一時領域へ同じ長さの模擬ファイルを書き込み、fsync後の割当量を測定した。4台ともファイル712,704 B、今回のディレクトリ構成49,152 B、合計761,856 Bだった。単一枝・1世代のこの構成に対する実測であり、世代重複、reorg、未決Court、DB・snapshotの保存上限は別途必要となる。[席別のファイル内訳と4台の測定結果](testnet12-tb1-hcr01-custody-allocation.json)

**TB1HCR01の2世代同時保持（IBM、2026-12-02 UTC）。** 前任の証拠保持中に次世代の役務が完了した場合を想定し、上記の席別ファイル内訳を2組、稼働中のkaspadが開くSSTと同一デバイスの一時領域に実書き込みした。各ファイルに独立した乱数を書き、fsync後に測定した。各世代をEXEC・PANEL・ROLE・共通資料に分け、channel公開鍵キャッシュを別ディレクトリに置いた。

| 1ノード上の2世代の資料 | ファイル数 | 論理 B | ファイル割当 B | ディレクトリ割当 B | 合計割当 B |
|---|---:|---:|---:|---:|---:|
| キャッシュ12件を共有 | 250 | 487,634 | 1,376,256 | 49,152 | 1,425,408 |
| 世代ごとに別の12件を保持 | 262 | 518,738 | 1,425,408 | 53,248 | 1,478,656 |

この構成で鍵更新を見込む場合、役務端末には1席分で1,478,656 Bを要した。キャッシュ共有行は保存量の比較用。公開鍵の再利用可否は各役務の規則に従う。実際の署名・秘密を使用していない。未決Courtによる追加保持、reorgの競合枝、DB・snapshot・他世代の義務はこの測定に含まれず、合意上の保存上限は未確定。

87の4席共通役務について、実ノードでの段階別所要時間と物理保存上限は未確定。旧65単体検証の計測値を採択の換算根拠には使わない。既測のbootstrap 87試験は対象経路・担保・公開段階が異なる。発効境界は新しい容量profileと既存義務を照合して決める。

---

### 既存取引を維持した短時間公開の試算（DAA 23,484〜23,579）

IBMの選択枝193ブロックについて、各close後に選択親3辺・blue差3・DAA差1が揃った次のブロックから、freeze証明、4席release batch、certificate参照を順番に配置した。各段階は別ブロックを使う。下表の「Massに余裕」は、そのブロックの実取引に対象carrierを追加してもcompute・transientがそれぞれ500,000以下のケース。「coinbaseのみ」は既存lifecycleとの同居も避けるケース。元の取引を動かしていない。close自体の包含、VSS・署名、推論、Courtは計時外。2用途の試算では、最初の公開と同時に次のcloseが成立したと仮定した。

| 段階の収録条件 | 1用途の中央値／最大 | 10分以内（187区間） | closeからの最大DAA差 | 2用途の中央値／最大（181区間） |
|---|---|---:|---:|---|
| Massに余裕 | 7分55秒／11分24秒 | 178 | 4 | 16分25秒／19分40秒 |
| coinbaseのみ | 8分10秒／11分41秒 | 162 | 5 | 16分43秒／19分57秒 |

この観測窓を覆う1用途の排他的期限はclose DAA＋5（Massのみ）または＋6（coinbaseのみ）。後者を初期計画のレビュー下限候補とする。採択時には署名・通信時間、処理すべき他の義務、今後の進行速度の変化への余裕が別途必要。原票は `claims-evidence/tb1-publication-headroom-23484-23579.json`（各closeと3件の収録候補block hash）。

## 履歴資料・旧65共通役務のレビュー

ここから下は旧wireを対象にした測定と計算。この記録は旧契約の照合用に保存する。

ソース基準は `6c74697ce`。目的は有償 Claim 1件の Final と独立 ROLE による継続。現段階で採択できるのは署名前レビューに使う必要量の下限である。公開ポリシーの総容量、安定構成、発効 DAA は未確定。

## Court と通常処理の保護が先決

既存 Court の V11 推定 profile は session を 13 work・34,000 B/block、独立した one-move を 5 work・34,000 B/block に制限する。DAA 23,220の台帳記録は25行、Original 21件、openCourts は全行0だった。0件という観測から、期限内に発生しうる資料供給や裁定に割り当てた枠を解放できない。[Court記録](testnet12-court-reservations-23220.json)・[既存profile](../../../consensus/core/src/palw_g14_values_v1.rs)

容量の競合を数量化する例として、両枠が各1本、各34,000 Bのpayloadを持つ既測定と同じ1入力1釣銭の取引だった場合を計算した。合計はcompute 104,402、transient 331,928。各上限500,000から引くと **395,598 / 168,072** が残る。3用途のreleaseとcertificateの予約窓が同時に開く場合は **155,214 / 363,816** が必要で、例のtransient残量を195,744超える。標準台帳処理分はさらに必要である。Courtの課金bytesは完了chunkの再構成量を含み、carrierのpayloadと一致するとは限らない。上記は競合条件を検討する例で、現行Courtの実際の残余枠の算定ではない。[Court課金](../../../consensus/core/src/palw_court_capacity_v1.rs)・[TB1予約](../../../consensus/core/src/palw_tb1/stage_capacity.rs)

仮定したCourt両枠を確保したうえで、release + certificateを同時に予約する用途数ごとの比較を示す。残余は通常台帳、他段階のTB1、別の役務等が合計で使える最大値である。

| 同じDAAに開く用途数 | release＋certificate合計 compute / transient | Court＋当該窓控除後 compute / transient | この2者のMassのみの判定 |
|---:|---:|---:|---|
| 3（全用途同時） | 155,214 / 363,816 | 240,384 / −195,744 | 超過 |
| 2 | 103,476 / 242,544 | 292,122 / −74,472 | 超過 |
| 1（3窓を完全分離） | 51,738 / 121,272 | 343,860 / 46,800 | 収容可能 |

分離例でも、同時に1件の訂正carrierの青窓を予約すると、他への残余は321,937 / 1,948に減る。この余裕で通常処理が成立するとの確認はない。

**次の判断**は、まず各元契約が許すsession、one-move、資料供給・終端の同時実行組合せを選択親から復元し、実際のcarrier形状と件数で双方のMass上限を算出すること。これに通常台帳処理の保護量を足し、残額で署名前の窓を検算する。3用途を同時に収容できなければrelease窓をずらし、EXEC→PANEL順序、ROLE期限、所属epochを維持する。公開ブロックの平均空きMassは、期限付き既存義務に充当する量の上限にはならない。

## 4席・1割当の必要量

1入力1釣銭carrierの下表は `compute=18,201+payload`、`transient=29,964+4×payload` により算出。各行は1取引の下限。苦情・訂正・整合・Readyの各青窓では、それぞれ最大件数を対象にする。窓内に含み得る選択block数が W のとき、少なくとも表のMassを各次元で ceil(件数/W) 倍予約する。[公開codec・計算](../../../scripts/drills/tb1_recovery_request.py)・[共通計画](../../../scripts/drills/tb1_common_recovery_request.py)

| 段階 | 最大件数／用途 | compute／件 | transient／件 |
|---|---:|---:|---:|
| 苦情 | 48 | 21,791 | 44,324 |
| 訂正 | 16 | 21,923 | 44,852 |
| 整合 | 16 | 21,655 | 43,780 |
| Ready | 16 | 21,722 | 44,048 |
| 共同Ready（EXEC枠） | 1 | 18,273 | 30,252 |
| ROLE凍結 | 1 | 18,437 | 30,908 |
| 4席・4 dealer release batch | 1 | 33,401 | 90,764 |
| certificate又はROLE割当 | 1 | 18,337 | 30,508 |

releaseとcertificateの予約窓は同一であり、1用途につき合計51,738 / 121,272を計上する。3席・3 dealerの成功例は小さくても4席の受理上限を予約する。blue軸のピークとDAA軸のピークを合算し、両軸を換算しない。初回復旧認可と運用鍵取引の包含量も署名前reviewで別計上する。私信は再送なしで1用途547,944 B、3用途1,643,832 B。公開取引のMassへ二重計上しない。

## 保存・検証作業・発効

- **最低構成の実測範囲**。単独1割当を完了したとき、テストファイル107個の論理量は1ノード97,169 B、4台ともディレクトリ込み462,848 B。旧役務の証拠保持が続く間に次ROLEが始まれば1割当分では不足する。[4台の測定](testnet12-tb1-custody-allocation.json)
- **世代重複の追加測定**。上の記録と同じファイル長・件数を2世代分、Darwinの一時領域（4,096 B単位）に乱数で実書込し、通常ファイルのst_sizeとst_blocks×512を合計した。3用途ごとの8種、世代共有4種、12本のchannel鍵を使用。鍵集合を再利用すると202ファイル・170,914論理B・827,392割当B。全12鍵が更新されると214ファイル・194,338論理B・876,544割当B。1世代対照は107ファイル・97,169論理B・438,272割当B。すべてディレクトリを除く。これは2役務が重なった通常例で、未決Court・保持期限を越える証拠・reorg・台帳索引を含む上限ではない。採択前に元義務ごとの同時生存上限と、上限到達時に新規役務だけを停止できることを確認する。
- **検証作業の単位**。既存Courtには、最小測定クラスの時間を基準に各クラスを切上げた整数workへ固定する先例がある。TB1の27窓の6成分にはverifier workがあるが、表のMassだけではworkを決められない。残る最小の計測は、4席の1役務で各段階の最大検証操作（署名、VSS検査、復元、certificate再検証）を列挙し、同じ入力で各クラスを区別して時間・I/Oを採取すること。既測15回の値は独立処理とプロセス全体の値であり、署名1回等の単価には直接換算できない。単位と固定重みはノードで共通に採択し、時計を台帳判定に使わない。[既測15回](testnet12-tb1-resource-baseline.json)
- **境界の条件**。DAA 23,346の観測でpruning点はblue 75,098遅れた。64選択区間ごとの3標本で、同じ距離は69.19、69.78、71.70日相当。EXECが公開可能となってから当選候補集合を閉じ、そのPANELが再度fresh closeのpruningを待つ場合、直近速度への単純外挿は2回で約138〜144日。これは期限の保証でも発効DAAでもない。192区間中1区間でblueが2進み、指定cutの到達も自明ではない。[元の時計測定](testnet12-common-tb1-clock-23346.json)
- **採択順**。通常処理・既存Courtの保護枠、段階ごとの6成分、保持と同時割当上限、3用途の日程を同じ表で照合する。その後に将来の初回復旧・共通役務の両有効化境界、初回base paramsとpolicy digestを確定する。選択親で元roster・期限・資金を再確認し、両境界以後に有効になる同一後継計画への旧4席中3署名を取得する。現行ソースでは両境界と初回容量profileはすべて未設定。[パラメータ](../../../consensus/core/src/config/params.rs)

## 4席の検証操作数と、既測値を使える範囲

以下は共通役務の4席、f=1、公開前の同一roundを対象とする。私信の役務端末合計と、各検証ノードが選択履歴を読む際の費用は別に集計する。暗号操作数には通常のUTXO入力署名検証を含めていない。

| 対象と範囲 | コードから算定した回数 |
|---|---|
| 鍵束縛、4席を1回検証 | ML-DSA-87の所有署名4回、ML-DSA-65の役務鍵4回＋3用途の通信鍵12回。[鍵受付](../../../consensus/core/src/palw_tb1/common_keys.rs) |
| 私信、1用途・正常送達1回ずつ | 送受信両端合計で60セッション（dealer 12＋cross-check 48）。ML-DSA-65の検証120回、ML-KEM-768の鍵生成・公開鍵確認・encapsulate・decapsulateが各60回、確認MAC検証120回、AEAD開封60回。3用途はそれぞれ3倍。再送分は別計上。[通信処理](../../../misaka/palw/tb1-channel/src/lib.rs) |
| 公開VSS、1用途・重複しない受理記録 | ML-DSA-65が1記録1回。苦情最大48、訂正最大16、整合最大16、Ready最大16。訂正で公開した席と整合確認席は同一dealerでは重複できず、訂正＋整合は最大16。受理記録に由来する合計は最大80回という上界を得る。成功したdealerではReadyが最低3席、資格dealerは最低3。無苦情の最小成功例は9 Ready検証。[公開記録処理](../../../consensus/core/src/palw_tb1/vss_public.rs) |
| 共同Ready・ROLE freeze、選択履歴を各1回読む場合 | 共同ReadyはEXECとPANELの2窓を再読する。ROLEのcutは別に1用途。Read時に全該当carrierを走査し、署名確認後にマスクへ反映する。過去の同じ署名を再度検証する箇所を、別途追加する。[cut再構成](../../../consensus/core/src/palw_tb1/vss_public/successor_ready.rs) |
| release組立、1用途・1回 | 組立者は3〜4件の役務署名を確認し、3〜4 dealerの多項式を各1回復元する。batchの組立・事前確認にかかる。公開certificateを検証するノードの計上と分ける。[batch組立](../../../consensus/core/src/palw_tb1/release_batch_carrier.rs) |
| certificate、1用途・各検証ノード1回 | 最大4件のML-DSA-65署名を再確認、最大4回のdealer復元、seed用の直接照合を各dealerの最大4支持点で再実行、計最大16支持点を照合。3席なら行列はdealerごとに9セル（3×3）、4席なら20セル（4×5）。全列合計は最大80セル、順次処理する。復元中の支持点抽出・検算はこの追加16点とは別に復元操作へ含める。[復元](../../../consensus/core/src/palw_tb1/reconstruction.rs)・[certificate](../../../consensus/core/src/palw_tb1/releases.rs) |

**履歴を1回再検証する際の安全側の上界**も算出できる。受理済みReadyと同じ席の再提出でも署名検証が起き、他の段階でも署名検証後の拒否があり得る。よって80は全履歴の作業上限には使えない。現行の選択履歴読取では、1取引が1用途・1段階の読取で到達するML-DSA-65検証は最大1回。dealer不一致は署名前に除外する。公開carrierの固定payload長は段階順に3,590／3,722／3,454／3,521 B。取引全体のtransient Massはpayload長の4倍以上なので、500,000のブロック上限から、署名検証の回数は **各選択ブロックで順に34／33／36／35回以下**。各段階の実ブロック数を乗じて足せば1回のcut読取の上界になる。署名前は署名する4区間のblue幅を各ブロック数の上界に使える。固定部や方針上のrelay上限を無視した保守的な算定で、再読・reorgの回数や走査自体のノードI/Oを含まない。[額面](../../../consensus/core/src/mass/mod.rs)・[署名の前置検査](../../../consensus/core/src/palw_tb1/ready_carrier.rs)・[ブロック上限](../../../consensus/src/pipeline/body_processor/body_validation_in_isolation.rs)

既測15回は全て同一macOS環境での各5回。**Releaseテスト**は7席・6 dealer・ML-DSA-87の署名生成・復元・複数の受理／拒否までを含む0.19〜0.21秒。**多項式テスト**は7席・f=2、99通り＋対照1回の復元等を含む各0.04秒。**私信テスト**は別プロセス起動・鍵準備・loopback・ML-DSA-87のdealer通信1回を含む0.06〜0.09秒。この3ケースは既存の回帰・参考所要時間として再利用できる。4席のML-DSA-65検証単価やVPS上の1役務時間へ割戻すための内訳はない。次の較正に必要なのは4席の公開署名1件、3席・4席のrelease/復元/certificateの個別時間と、対象窓の実際の履歴読取量。私信の送達時間は役務端末で別に評価する。これらの単位を採択して初めて、上表の回数を共通の整数workに換算できる。[既測15回](testnet12-tb1-resource-baseline.json)

### 4席VSSの既存実装による追加実測

Mac（Apple M1 Max）の保存済みdebugテスト `kaspad_lib-275d295895bc5950`、SHA256 `976091e0950cbaf12d2a061c00029ec6d83db351695a0a0aa7378e6960f310f4` を使用した。ローカルの一時ディレクトリとloopbackで、対象1試験を1回実行。終了コード0、1件成功。テスト内の経過8.24秒、プロセス全体の経過8.28秒、user 4.72秒、sys 0.29秒、最大RSS 48,644,096 B。再現コマンドは以下。

```sh
/usr/bin/time -lp /private/tmp/palw-market-typecheck.jEDGgu/debug/deps/kaspad_lib-275d295895bc5950 \
  --exact palw_tb1_holder::vss_exchange::tests::four_enrolled_workers_recover_all_dealer_pairs_and_cross_checks \
  --test-threads=1
```

測定単位は4席、f=1、EXEC・PANELの2用途をまとめた私信交換・保存・復読1回。4 workerが並行してdealer rowとcross-checkを交換する。各用途×4受取席×4 dealerの計32組のrow・columnを復読し、それぞれ他の3席からのcross-check（計96件）を再適用して苦情がないことを確認する。時間にはbootstrap ML-DSA-87、初期化、署名生成、ローカルI/O、10 ms間隔のworker進行と必要時の再送が含まれる。ROLE、公私の混在する公開cut再走査、releaseの多項式復元、certificate検証は測定対象外。2用途を並列に進めるため8.28秒を2で割って1用途の期限には使えない。[実行した試験の処理](../../../kaspad/src/palw_tb1_holder/vss_exchange.rs)

既存のMacテスト実行ファイル群の `--list`、保存済みreleaseツールと動的ライブラリを確認した。共通役務が使う `libcrux_ml_dsa::ml_dsa_65::portable::verify` を既知の1署名に対して反復できる既存の測定入口は確認できなかった。既存の7席多項式試験、4席bootstrapの上記所要時間はどちらも署名単価の算定から除く。次の許可済みビルドでは、当時の4席fixtureでReady署名検証、3席・4席のdealer復元、certificate直接照合をプロセス内で分けて計時すれば、未測の単価を取得できる。

### 旧 ML-DSA-65 Ready の1署名検証

静的アーカイブと既存Mach-Oのシンボルを追加調査し、Macの既存debugテスト実行ファイルから `libcrux-ml-dsa 0.0.10` の `ml_dsa_65::portable::verify` を直接呼び出した。Apple M1 Maxで**1回の署名検証の中央値は5.464 ms**。通常のRust呼出しとは異なり、Pythonから既存シンボルへ渡すFFIの時間も含む。前節で未測だった単価のうち、Macのdebug実装のReady署名に対応する。

| 項目 | 対象・実測 |
|---|---|
| 実行したコード | `/private/tmp/palw-market-typecheck.jEDGgu/debug/deps/kaspa_consensus_core-9a1fb3207421572e`、SHA256 `14e4e473763f7dd63a453ddc4c498e884210529ab28ee0470bbf30a36fdc6440`、arm64。静的アーカイブ `liblibcrux_ml_dsa-53f25238b05daf67.rlib`（SHA256 `3e7aa19ab1c9ea57748b36dc2472ce884d5cbbd6eb02d990602195c1c42e7471`）の同名シンボルとも一致。 |
| 入力 | 一時生成したML-DSA-65テスト鍵。検証鍵1,952 B、署名3,309 B、Ready本文212 B、context `MISAKA/TB1/testnet12/Ready/v1`。OpenSSL 3.6.3でローカル署名・独立検証。これらと鍵生成は計時外。 |
| 呼出し確認 | Mach-Oを `ctypes.CDLL` で開き、`_ZN14libcrux_ml_dsa9ml_dsa_658portable6verify17hb6faf74edb73058dE` を解決。このバイナリのABIで鍵・本文・長さ・context・長さ・署名を渡した。正しい入力で成功、本文の1バイト変更とcontextの変更はいずれも拒否。戻り値は順に4、2、2。これは特定バイナリのRust ABIの観測であり、他のビルドに転用しない。 |
| 測定 | ウォームアップ5回、同一鍵・本文・署名で32回×7群。各群の `perf_counter_ns` の差を32で割った1回平均（ms）は順に5.837、5.498、5.464、5.452、5.557、5.452、5.457。全224回成功。 |
| 適用範囲 | 同じ入力を繰り返した場合の検証関数のみ。4ノードでのrelease性能、公開carrierのデコードや履歴I/O、VSS復元・他の本文長には外挿しない。合意パラメータとして採択する場合には、対象ノード・最終profileで対応するクラスを較正する。[Ready受付](../../../consensus/core/src/palw_tb1/ready_carrier.rs) |

## b41615d69時点の旧公開規則と待機見積もり

以下の69〜72日という外挿の対象は当時の公開規則である。新規TB1HCR01計画の採択審査には、後継鍵の認証と用途別の短時間freezeを定めた[RFC-0006](../../rfc/0006-tb1-randomness-and-release.md)を適用する。

b41615d69で公開経路を照合した。共通holderのreleaseは、closeが選択親のpruning点とnative finality点の両方の祖先であることを要求する。Node側のpublicationは元closeがNativeSettlementSnapshotV1.finalizedの祖先であることを要求する。このfinalizedはnative_settlement.rsの検証済みpruning点から導かれる。holderのpruning検査だけを除いてもNodeのcertificate検証の待機は解消しない。

署名する計画はEXECと、実行・Original集合閉鎖後のPANELについて、この安定化に届く期限を持つ必要がある。既測約69〜72日/回はその時点の進行速度による外挿であり、期限保証ではない。短期公開Finalのために別のnative安定条件を採用する場合、対象profile・新規登録への有効化境界・reorg時の秘密曝露保護・Nodeとholderの同じ検証条件を設計判断として確定する必要がある。ローカル時計や署名多数決で代替する変更は行っていない。

照合元は common/release.rs の公開ゲート、publication.rs の check_finalized_branch、virtual_processor/native_settlement.rs の native_evaluate_at_boundary と native_finalized_readiness。

### 通常ROLE交代の期限と既存取引の競合（TB1HCR01）

DAA 23,484〜23,579の193選択ブロックを使用。各ROLE closeから短時間freeze、batch、割当の順で収録できた位置を取り、続く4席の鍵登録（各52,165 compute／165,820 transient Mass）と前任3席の認証（32,493／87,132）を順に別ブロックへ置いた。両Massに空きがあれば既存取引と同居する場合、coinbaseだけのブロックを待つ場合の双方で182窓が完走し、末尾11窓は観測不足。closeから認証までの最大選択ブロック数は順に14、16。最大DAA差は双方ともcloseから7、割当から4だった。

この標本を覆う排他的期限の下限候補はROLE close DAA＋8、割当時点からは＋5。前任のROLE期限・役務期限の早い方で成立する必要がある。鍵準備・署名収集・再送の遅延は含まない。初回再始動の期限は別に評価する。同期間のblock-massとpublication-headroomから得た各窓のclose、割当、5件の包含先は claims-evidence/tb1-role-handover-headroom-23484-23579.json に保存した（SHA256 11b5fe7419e79b65ecb887d0a9e99c84e01b7daf7463593a440129988f6ddac1）。

### 初回4鍵登録とVSS私信の待機時間を合わせた交換締切

DAA 23,484〜23,579の選択ブロック193件で、既存取引を温存して初回認可を収録できる170の開始点を比較した。各開始点から、既存lifecycle取引のない次の4ブロックを順に鍵登録に使用した。交換締切は「初回認可のblue＋表の差」以上に初めて到達した選択ブロックとし、4席目の登録からそのブロックまでのヘッダー時刻差を求めた。入力2ファイルのSHA256は[鍵登録の既存記録](testnet12-tb1-initial-binding-headroom-23579.json)と照合した。

| 初回認可からのblue差 | 締切前に4席が揃わない | 登録後44.5秒未満 | 44.5秒以上 | 締切が観測範囲外 |
|---:|---:|---:|---:|---:|
| 7 | 14 | 3 | 146 | 7 |
| 8 | 0 | 6 | 156 | 8 |
| 9 | 0 | 0 | 161 | 9 |
| 10 | 0 | 0 | 160 | 10 |

4席・3用途で共通の交換締切を使う場合、**この標本ではblue差9**が、既存取引とworkerの最低待機44.5秒の両方を、締切まで観測できた全開始点で満たす最小の差だった。差9で登録後に残るヘッダー時刻差は最短125.916秒。残る81.416秒に私信送達、暗号処理、永続化、再送が収まるかは未実証。実際のblock到着時刻、各用途のreleaseFromDaa、既存Courtの将来需要も別途確認する。ここで比較したblue差は事前準備の期限案で、公開profileの採択値には含めていない。

### 通常世代の切替を含む最初の交換締切

TB1HCR01の署名前検査が要求するblue差14は、ROLE freezeからすべてを最速収録した場合の下限。実際には前任の公開期限まで切替を待つ。上記193ブロックの既存標本で、既存取引のあるブロックを使わない試算を次の手順で延長した。

1. 前節の `noOtherTransactions` の182窓で、後継鍵登録4件と前任認証の包含位置を引き継いだ。
2. ROLE closeのDAAに下表のoffsetを足して、前任の最終公開期限かつ後継役務開始DAAと仮定した。前任認証はこの期限より前のブロックに必要。182窓すべてでこの条件を満たした。
3. 認証より後で、上の開始DAA以上かつcoinbase以外の取引がない最初の選択ブロックを切替候補とした。そのblue scoreに受付規則の準備余裕2を足し、元のROLE closeのblue scoreを引いた。

| 仮定した切替開始DAA | 切替候補まで観測 | 標本末尾で未観測 | 最初の交換締切に必要なblue差（最小〜最大） |
|---|---:|---:|---:|
| ROLE close＋8 | 178 | 4 | 17〜20 |
| ROLE close＋9 | 176 | 6 | 19〜22 |
| ROLE close＋10 | 174 | 8 | 21〜24 |

従って、前任期限をclose＋8に置く日程案で、完走した178窓すべての切替を許す最小のblue差は20。14では178窓すべてで不足した。20は切替とその後の2 blue分を確保するためのレビュー値である。次世代の実VSS交換に要する通信・検証時間、飛び越されたblue座標での受付、既存Courtの将来の需要はこの数に含まない。EXEC・PANELが後に満了する計画や後継役務開始がさらに遅い計画では、実際の最遅境界を使って再計算する。ここで仮定した相対DAAは公開有効化の絶対DAAを定めない。

入力は `claims-evidence/` の `tb1-freeze-window-20261202T210344Z.json`（SHA256 `e43bdb9c391db48ccdb9f4cc5f1d4fe9f6485821df8f5ec760f85119e531147c`）、`tb1-block-mass-23484-23579.json`（`107e1185660c2f39cdb9da937e1d1fd5cd79b96bedbc889677d4ca202a40818d`）、`tb1-role-handover-headroom-23484-23579.json`（`11b5fe7419e79b65ecb887d0a9e99c84e01b7daf7463593a440129988f6ddac1`）。ヘッダーとMass原票の193件はblock hashとDAAを照合した。

### 通常交代後に最初のVSS私信を処理する時間

前節のROLE close＋8 DAAの案で、世代切替から3用途共通の交換締切までのヘッダー時刻差も計算した。使用した原票3点とSHA256は前節のとおり。182窓それぞれで、切替時のblue＋2が締切以下であることを確認し、ROLE closeのblueに下表の差を加えた値以上に初めて達したブロックの時刻から、切替ブロックの時刻を引いた。

| ROLE closeから交換締切までのblue差 | 切替余裕2を満たさない窓 | 切替または締切が標本外 | 両端を確認し余裕を満たす窓 | その最短時間 |
|---:|---:|---:|---:|---:|
| 19 | 8 | 8 | 166 | 140.011秒 |
| 20 | 0 | 9 | 173 | 145.669秒 |
| 21 | 0 | 10 | 172 | 177.698秒 |
| 22 | 0 | 11 | 171 | 205.401秒 |

差20は観測できた173窓すべてでworkerの最低待機44.5秒を満たし、最短の窓では残り101.169秒だった。これは切替を即時に検知し、最初のpollで処理を始める条件での時間枠である。採択までに確かめる値は、4席での切替検知から必要な私信の検証・永続化が終わるまでの実経過時間。交換が各用途の公開開始DAAより前に完了することも、署名対象の実日程で照合する。

4席で実測する際は、各workerの同じassignmentについて `VSS exchange complete` を席・用途別に集計する。選出と鍵をローカルで照合して新しいassignmentを認識した時点から、当該用途の異なる送受信30件が成功するまでの経過時間が `elapsed_ms`。4席×3用途の観測を揃え、再送を件数に重ねない。`exchange_tip` は最後の転送開始直前に照合したtipで、完了時にそのtipが選択されていたかは別途照合する。再起動をまたぐ区間、異なる枝の記録は連続実測から除く。各席の切替検知までの遅延は、切替ブロックの観測時刻と別に突き合わせる。workerは初認時の `start_tip`、転送成功直後の `completion_tip` も記録する。集計時は各席の `start_import_epoch` と `exchange_import_epoch` の一致を確認し、開始・転送直前・完了の3ブロックが選択履歴上で順序通りか、公開開始DAAと交換締切blueに間に合ったかを照合する。終了時刻の計測にtip照会の時間は含めない。

更新後のworkerは各用途の30件目の転送直後に完了tipのblue・DAAを読み、その用途の交換締切blue・公開開始DAAと一緒に記録する。`sample_usable=true` は、開始→転送直前→完了が同じ選択枝上で順序どおり、完了照合時のtipとimport世代も一致し、完了時点で両方の排他的期限内だったことを示す。完了ヘッダー取得不能や期限到達を含む無効標本は期限内実績へ算入しない。後続reorgの有無と4席分の揃い方は集計時に確認する。

### 初回4鍵の登録後に残る私信搬送枠

上記と同じ193ヘッダーと取引原票のSHA256・全block hash・DAAを再照合した。既存取引を温存し、各空ブロックを初回認可の候補、その後の空ブロック4件を鍵登録に使用した。4件目の登録から最初の交換締切blueに達するまでの選択ブロック間隔数を数えた。私信は既存取引がある間隔でも送信できる。1用途の正常交換706,104 Bをこの間隔数で割り、端数を切り上げた。

| 認可から締切までのblue差 | 締切まで観測できた窓 | 最短の間隔数 | 1用途の必要平均搬送量（B／選択ブロック間隔） | 3用途が同時の場合（B／間隔） |
|---:|---:|---:|---:|---:|
| 9 | 161 | 2 | 353,052 | 1,059,156 |
| 10 | 160 | 3 | 235,368 | 706,104 |
| 12 | 159 | 5 | 141,221 | 423,663 |

これは各用途を同じ幅で予約する場合の標本上の下限である。実測帯域、再送、担当者の検知時間、検証時間を含まない。この比較では公開開始DAAの先着を仮定していない。実際の提案に対する `--timing-rpc-port` の `privateTransportAfterBindings` は、前方へずらした既観測ヘッダー列に対し、交換締切blueと用途別公開開始DAAの早い方までを数える。4鍵成立時に既に閉じていた窓と、観測末尾に達した窓は別に報告する。実計画の採択・暗号処理の完走・通信速度の保証は別途確認する。

### 通常CLIによる初回復旧の交換締切

上表は認可直後の子ブロックから鍵登録できる場合を試算した。通常CLIではその子が確定するまで署名に必要な親状態を読めない。同じ原票の193件でblock hashとDAAを突き合わせ、coinbase以外の取引がない170件を認可収録位置の候補にした。候補の位置を i とし、i＋2以降の空ブロックのうち4件目に最後の鍵を置いた。下表の残り時間はその鍵の収録から、認可時のblueに指定の差を加えた値以上になる最初のヘッダーまでの時刻差。締切までに4鍵が揃わなければ残り0とした。

| 認可から締切までのblue差 | 締切まで観測 | 締切未観測 | 期限内に4鍵が揃わない | 44.5秒未満（0を含む） | 最短残り時間 |
|---:|---:|---:|---:|---:|---:|
| 8 | 162 | 8 | 14 | 22 | 0秒 |
| 9 | 161 | 9 | 0 | 6 | 2.775秒 |
| 10 | 160 | 10 | 0 | 0 | 125.916秒 |
| 12 | 159 | 11 | 0 | 0 | 265.927秒 |

試算した候補のうち、通常CLIで4席×3用途のworker待機44.5秒を全観測窓で確保できた最小のblue差は10。差10では最短窓に81.416秒、差12では221.427秒が通信・検証・永続化・検知に残る。各用途の公開開始DAAが先に到達すると使える時間はさらに短い。次の比較対象は、同じassignmentで4席が実際に交換を終えた時刻と両期限。ここでの初回復旧の見積もりは通常世代の10分サイクルとは別に扱う。

### 公開4ノードに残るVSS完了記録（2026-12-03）

00:25:22〜24 UTCに各VPSでsystemdのMainPIDを取得し、稼働中の実行ファイルをSHA256で照合した。4台ともBMR1 Hotfixの配備digest `c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87` と一致した。各unitの直近24時間のjournalで、本文に `VSS exchange complete` を含む行を集計した。

| unit | journal行数 | 該当行数 |
|---|---:|---:|
| misaka-t12-node0.service | 9,172 | 0 |
| misaka-t12-seat5.service | 8,987 | 0 |
| misaka-t12-seat7.service | 31,484 | 0 |
| kaspad-t12.service | 1,089,967 | 0 |

Hotfix対象commit `e4da2f2d6` のkaspadソースにはこの計測ログがない。席・用途別の完了計測を追加したcommitは `a8924f081`。この4台の同一バイナリで同じログを待っても、差10・差12の日程を比較する完了時間は取得できない。該当行数から過去のVSS活動の有無は判定できない。

完了ログの `transfers_contiguous=true` は、その用途の30経路それぞれの初回成功について、転送直前の選択tipが直前の経路のtipと同じか子孫で、import世代も初認時と同じだったことを表す。途中の枝変更・世代変更・履歴照会失敗が一度でもあれば、その用途の `sample_usable` はfalseになる。各転送の観測点間で発生して解消した枝変更は、この計測の対象外。

### TB1予約と単一取引の同時収容（2026-12-03）

DAA 23,484〜23,579 の既存193ブロックの取引別計測で、transient Mass が250,892を超えた取引は3件。IBMノードの `getBlock` で各ブロックの `isChainBlock=true`、取引ID、payload長を照合した。

| DAA | 取引ID（先頭16桁） | payload bytes | transient Mass | TB1下限249,108を同一ブロックに確保した場合の超過 |
|---:|---|---:|---:|---:|
| 23,493 | aaa2ea8a644e4242 | 56,508 | 255,996 | 5,104 |
| 23,519 | d1579dada2ef29de | 58,773 | 265,056 | 14,164 |
| 23,532 | 0dcfa5c185cd7c50 | 65,509 | 292,000 | 41,108 |

毎ブロックでTB1下限を専有すると、この3件は単独でも残枠に収まらない。3件とも旧registryの席準備資料 `SeatReadinessProvedV2` だった。各段階の予約が重なる区間、ピーク外の搬送機会、旧契約の期限を照合して採択値を決める。

別の条件として、同じブロックに1入力・1釣銭のCourt搬送2件とTB1下限を入れる場合、2件のpayload合計は最大47,741 B（通常取引を含める前）。OneMoveが34,002 Bなら、もう1件に残るのは13,739 B。OneMoveとsessionには別の操作予算も適用される。2件の同時収容を全Claimの必要条件とする根拠はない。

193ブロックの計測表に記録された全48取引について、IBMの `getBlock(includeTransactions=true)` でblock hashと取引IDを指定して照合した。全48件の所属ブロックが選択枝上にあった。配備版の [lifecycle wire](https://github.com/MISAKA-BTC/LLM-chain/blob/e4da2f2d6/consensus/core/src/palw_lifecycle_objects_v2.rs) は先頭2バイトにversionを持ち、その次の1バイトが [Borsh列挙型](https://github.com/MISAKA-BTC/LLM-chain/blob/e4da2f2d6/consensus/core/src/palw_state_v2.rs) の位置を表す。subnetwork 0x4b・version 1を照合した結果は次の通り。

| 取引種別 | tag | 件数 | transient Massの最小〜最大 |
|---|---:|---:|---:|
| SeatReadinessProvedV2 | 50 | 42 | 165,356〜292,000 |
| ReceiptLicensedV2 | 49 | 6 | 49,352〜49,352 |

この標本にはCourt申立て・応答・裁定の搬送例が0件だった。3件の超過は通常トラフィックとの同時収容の制約を示す。既存Court義務の保護量の算出には、旧契約で受理される操作のサイズ・期限と実際の搬送可能区間を使う。観測0件を予約0の根拠には使えない。

### 旧Courtの42 DAAに含まれる搬送機会

IBMの `getBlock` で193ブロックすべての選択枝所属を確認した。DAA 23,579から各 `selectedParentHash` を戻って23,484まで193件が連続する。先頭側のDAAを除き、開始DAAを23,485から23,538とする54個の半開区間 [開始, 開始+42) を比較した。42はV11推定profileの旧sessionの1手の期限であり、実契約別の残り期限は別途確認する。

各ブロックで記録済み取引のtransient Mass合計が84,920以下なら、TB1の下限249,108とCourt搬送1件165,972を足して500,000以下となる。このCourt搬送はpayload 34,002 B・1入力1釣銭を仮定。各窓でこの条件を満たすブロックは72〜75件。最少の窓の一つ [23,532, 23,574) では84ブロックのうち72件だった。DAAをブロック数と同一視せず、同じDAAの異なる選択ブロックを個別に数えた。

この標本上では毎ブロックで最大形状2件を同居させなくても、同じ42 DAAの開始時に揃った21件の搬送に各1ブロックを割り当てる余地がtransient列にある。これは過去の搬送機会の上限評価。実際の予約にはcompute・操作別予算、個別の受付開始と元期限、複数手の先行関係、手数料・包含条件、他のTB1世代・通常処理も含める。将来のサービス保証や21件の実履行としては扱えない。

### 旧契約別の時計と現在の応答義務（DAA 23,689）

DAA 23,220の標本でOriginalだった同一21 IDについて、IBMで `getPalwClaimDetail` の各応答のtipと照会前後のsinkを照合した。[Claim別の記録](testnet12-legacy-court-clocks-23689.json)。全件でclock V2が適用され、turnは42 DAA。Court・DAのsession、pending accusation、dispute record、延長済み時計はいずれも0件だった。

| phase | 件数 | notice期限の範囲 | 延長用の予約期限の範囲 |
|---|---:|---:|---:|
| receipt_licensed | 13 | 24,733〜25,571 | 31,613〜32,451 |
| panel_bound | 1 | 26,041 | 32,921 |
| voided | 7 | 25,503〜25,570 | 32,383〜32,450 |

このtipで既に始まった42 DAAのCourt手番に向けて搬送を待つsessionは0件。21件同時の搬送試算は将来の収容シナリオ。今後の受付では個々のClaimのphaseと元契約を検査する。配備版の `CourtOpened` はterminal phaseを拒否するので、voidedの7件を通常の新規sessionの同時開始数に足さない。予約期限は延長済み期限や実際の係争を意味せず、資料やその他の既存責任の解放判断には別途各経路の終端条件を用いる。

### Court搬送1件の両Mass列と操作予算

上と同じ1入力1釣銭の形状で、34,000 BのCourt objectを運ぶpayload 34,002 Bはcompute 52,203、transient 165,972。TB1下限と同居させた後に既存取引が使える上限はcompute 353,390、transient 84,920。標本内のブロック別既存compute合計の最大は145,663であり、両列を同時に検査しても42 DAA窓の搬送機会は72〜75件だった。両端のDAAを除いた完全な53窓でも同じ範囲になる。

V11推定profileで、課金bytesが34,000以下の単一操作はmemoryが最大272,000 B。OneMoveのwork 5は専用枠5、Opening・DissectionMove・Closeのwork 13・1・11はsession枠13にそれぞれ収まる。完了chunkは過去chunkの再構成量もbytesに加算するため、wireサイズだけでこの条件を判定しない。標本の実取引48件の種別はどれも上記Court操作のworkを消費しない。個別の有償搬送に他の手数料入力が必要な場合は取引形状を再計算する。

この数値で説明できる保護量は1ブロックのCourt搬送1件分まで。通常取引まで含む署名用 `--protected-block-mass` の採択値は未確定。過去の最大通常取引292,000 transientを同一ブロックに追加するには合計707,080が必要になるので、500,000のblock上限では同居できない。既存取引に許す待ち時間と選択枝の包含規則に沿って通常処理分を決める。

### TB1の未使用予約と通常取引のtemplate

後継計画の受付は将来のTB1割当の重なりを `calendar.fits(policy.partition)` で検査する。[段階別予約](../../../consensus/core/src/palw_tb1/stage_capacity.rs)。通常のmempool templateはcarrier laneが空ならblock上限の全量を使い、空でなければ実際に先取りしたcarrierのMassを引いて残りを選ぶ。この処理でTB1の未使用partitionを毎ブロック差し引く経路はない。[template選択](../../../mining/src/mempool/model/transactions_pool.rs)・[通常取引のMass](../../../mining/src/mempool/model/frontier/feerate_key.rs)。

IBMの保存block hashと取引IDで標本48件の `mass` を再照合した。contextual値は0または1で、全件ともtransientがcomputeを上回る。この標本では通常selectorで使用する三列の最大値は各取引のtransientと一致する。

最大292,000の既存取引には、他の選出取引などに使えるMassが208,000残る。前記165,972のCourt搬送も入れる場合は残り42,028。空いている別templateで前者・後者を個別に収容できる。707,080という同時収容の反例は毎ブロックでの通常受付停止を意味しない。標本は確定済み取引の掲載blockのみを含み、mempool到着時刻、競合手数料、再送は観測していない。したがって通常取引の待ち時間上限はこの標本から採択できない。署名前の `--protected-block-mass` は全partition使用時にも同時に確保する量を検査する。

### 通常の送金と釣銭を1件ずつ保護する場合の候補

条件付きの最小案はCourt 1件＋通常送金1件で **71,201 compute／196,284 transient**、通常送金を2件に増やす案は **90,199／226,596**。Courtは上記34,002 Bの1入力1釣銭、送金は空payload・標準ML-DSA-87の1入力・受取と釣銭の2出力とした。いずれも未採択。全TB1 partitionに対する署名前レビューに、各案の前提となるCourtの収容可否と同居可能な送金数を表示する。

通常送金1件の非contextual Massは18,998／30,312。1入力1釣銭の式に69 Bのscriptを持つ出力を1個加えると、直列化87 B、computeに87＋10×71、transientに4×87を加算する。各出力が10億sompi以上なら、storage Massは入力控除前でも2×4×10¹²／10⁹＝8,000以下となり、この形状の通常selectorの最大列は30,312。少額出力や多入力は個別再計算を要する。[MassCalculator](../../../consensus/core/src/mass/mod.rs)・[標準script](../../../consensus/core/src/mldsa87_primitives.rs)

既存193ブロックの全取引を掲載位置に残し、各ブロックにTB1下限94,407／249,108とCourt 1件を加える反実仮想で再集計した。通常送金1件を加えた残りは334,392／54,608、2件では315,394／24,296。保存済みcompute・transient合計が両方の残り以下に収まったブロックは、54個の42 DAA窓でいずれも72〜75件。3件では空ブロックでもtransientが6,016超過する。この条件で2件分を選ぶと、1件分より18,998／30,312を通常処理へ多く配分できる。実計画のpartitionが下限を超える場合、他の義務、総予約量、実際の送金形状とともに再照合する。標本の出典は上記のDAA 23,484〜23,579の原票。

### 通常世代交代を続けたときの採択上限

上記のCourt＋通常送金2件案では、TB1 partitionの上限は **409,801 compute／273,404 transient**。通常送金1件案では **428,799／303,716**。各列について、署名対象の予約量がこの上限以下であり、かつ台帳が必要とする予約下限以上であることを確認する。2件案のtransientは、単一割当の既知下限249,108から24,296しか増やせない。

通常交代の後も資料保持が続く場合の下限は、列ごとに「同時保持世代数 × 各用途の段階8合計 ＋ 前任ROLEの段階6・7 ＋ 後継のblue区間ピーク」。元期限当日に保持が終了する世代は除く。前任ROLE公開中に後継を認証するため、DAA側の3項（保持・release・認証）は同時に必要になる。NodeはblueとDAAのピークを独立に加える。署名前レビューの `rollingRetentionFloor.minimumCombinedResources` で6列を照合し、いずれかがpartitionを上回る候補を拒否する。これは未決事件による延長を含まない必要条件で、署名時の選択枝での全予約検査は引き続き必要。[合意側の加算](../../../consensus/core/src/palw_tb1/stage_capacity.rs)
