# testnet-12 TB1 復旧v1の席別署名（履歴資料）

隔離TB1KEY06の既定日程を使う新規後継割当は[既定日程レビューと鍵登録](tb1_default_schedule.md)に従う。

本手順は既存のv1署名資料を識別・再検証するために保存する。新規の署名依頼・後継計画にはML-DSA-87の共通役務経路を使う。[設計原則](../../docs/PRINCIPLES.md)・[RFC-0006](../../docs/rfc/0006-tb1-randomness-and-release.md)。

保存済みの v1 資料は `tb1_recovery_request.py` で照合する。元の manifest・計画・roster・ruleset・anchor・期間を指定し、`--holder-proofs` に当時の4席分の署名を供給する。元席の認可を確認する場合は `--signature SEAT=FILE` を署名ごとに追加する。検証済みの元席番号は `verifiedOriginalSeats` に出力される。旧 lease の原資・期間・予約は `tb1_holder_lease.py` で確認できる。

現行の初回署名資料は `tb1_common_recovery_request.py` の TB1HCR01 経路で作成する。後継4席の公開鍵を固定し、旧4席のうち3席以上が同一計画を認証する。[初回復旧手順](../../docs/rfc/0006-tb1-randomness-and-release.md)

### 通常版Testnet12の交代に必要なブロック

初回と後継の各ROLE締切から、次の最初のVSS位置までの余裕を別々に検査する。通常ノードが短時間freeze・batch・ROLE公開を順に処理し、鍵登録と世代切替に通常CLIを使う場合、最短でも16 Blueが必要。新しい公開用資料の出力時と未署名の運用検査でこの下限を確認する。合意処理だけの下限14 Blueは、既存資料の読取検査用に維持する。

1. ROLE締切の後、確認3区間とfreeze、batch、公開の各1区間が必要。
2. 役務割当の公開後、次の選択ヘッダーがその状態を認証する。そこから `bind-tb1-keys` で4件を別の子に収録し、前任の証明書をさらに次の子に収録する。ネイティブの投票と照会は4件目の収録先端で可能。証明書の収録は元のROLE期限未満に限る。
3. 証明書を読める選択ヘッダーが出てから `fund-tb1-epoch-start` を実行し、その子以降で切り替える。前任の全公開期限、役務開始、最初のVSS位置までの2 Blue以上の余裕を満たすこと。

この下限は署名収集、混雑、Blueの飛び越し、DAA待ちや追加の状態照会を含まない。全段階をCLIで搬送する場合、batch作成前にもfreezeを含む状態を確認する必要がある。既に署名した日程を付け替えない。

### 後継公開鍵の照合

各候補席が `misaka mining prepare-tb1-keys --existing-only --custody "$CUSTODY"` で公開資料を取り出し、集約者は operator 順の4席（各行に `operator`、`transactionId`、`index` を持つJSON配列）と同順の公開資料を照合する。

```bash
python3 scripts/drills/tb1_successor_key_review.py "$SEATS" "$KEY0" "$KEY1" "$KEY2" "$KEY3"
```

出力の `successorKeyBindings` は、後の署名依頼で同じ4席と鍵を使ったときの値と照合できる。Bondの適格性と鍵の所持は後継計画の台帳審査・鍵登録で確認する。このコマンドは計画や署名を作成しない。

### 現行CLIでの前任3席の認可

初回復旧の `--stage-policy` には[採択済み段階表](../../docs/evidence/palw/testnet12-tb1-stage-policy-ready-replay-candidate.json)を渡す。

署名本文・依頼・証明書を出力する際は、ビルド許可時に保存した4台照合のJSONを `--fleet-boundary "$FLEET_BOUNDARY"` に渡す。ツールは元の観測から発効DAAを再計算し、計画の両境界と旧params IDを照合する。署名時の再観測でこの境界を動かさない。

採択済みprofileを持つノードで署名依頼を準備するときは、`tb1_common_recovery_request.py` の `--review-out` と一緒に `--preview-rpc-port PORT` を指定できる。ファイル出力前に同一の公開packetを選択tipで審査し、成功時には `nativePreview` にそのtip・DAA・assignment・rulesetを記録する。各席は署名直前にも現在の選択枝で審査する。

各前任署名者は、後継4席の公開鍵、容量policy、発効境界、期間を独立に照合して確定したassignment digestと、同じ案の `--review-out` ファイルを使用する。各席の鍵がある端末で、対象プロセスの JSON wRPC ポートを指定する。同じ VPS 上に testnet-12 が複数ある場合があるため、ネットワーク名に加えて選択ブロックと合意パラメータを[4ノード照合手順](../../docs/devnet/palw-testnet-fleet.md)で確認する。

```bash
misaka --network testnet-12 mining authorize-tb1-recovery \
  --local-rpc-port "$JSON_RPC_PORT" --custody "$OLD_SEAT_CUSTODY" --seat "$OLD_SLOT" \
  --review-packet "$REVIEW_PACKET" --approved-assignment "$APPROVED_ASSIGNMENT" \
  --output-signature "$DETACHED_OUT"
```

CLIはローカルノードの同期状態、genesis、合意パラメータ、選択sinkでの復旧previewを照合し、従来と同じ永続journalへ署名対象を固定する。生成物は当該1席のML-DSA-87署名。組立者は異なる旧席の署名を同じassignmentに対して照合し、公開用certificateを作る。署名依頼側に秘密鍵を渡す工程はない。

組立者は署名が届くたび、同じmanifest・proposal・stage policy・後継公開鍵4組・ROLE継続資料を指定した `tb1_common_recovery_request.py` に、`--check-signatures --approved-assignment "$APPROVED_ASSIGNMENT"` と、受領済みの各席の `--signature SEAT=FILE` を渡す。`signatureReview` は同じ本文・専用domainで検証できた旧席番号と、不足する席数を返す。3席以上揃ったら同じ入力で `--check-signatures` を `--carrier-out "$CERTIFICATE"` に替えて組み立てる。4席すべてから届いた場合も全署名を検証し、承認済み手数料で搬送できるよう席番号の小さい3席を収録する。出力の `verifiedOriginalSeats` と `certificateOriginalSeats` で照合する。

### 初回から通常ROLE交代へ引き継ぐ資料

初回復旧のレビューで `--role-continuation` に渡した400バイトの `SCHEDULE_BORSH` を、第1世代の後継認証を担当する各workerのcustodyディレクトリに `initial-successor-schedule.borsh` として用意する。これは公開日程の原本で、選択枝のROLE結果・commitmentとの一致をノードが認証時に検査する。初回の復旧署名が3席分揃っても、このファイルは各workerへ自動配布されない。第2世代以降は選択枝の前任handover receiptから次の日程を導出する。

### 署名済み初回certificateの搬送

testnet-12の初回5取引は `pre@5064a2f35` の指定入力を使用する。復旧1件554,025 sompi、各席の鍵登録は各652,062 sompi、合計上限3,162,273 sompi。各役務端末で下記のコマンドに支払者鍵のローカルパスを渡し、今回の段階用のFUNDINGを生成する。鍵登録の場合は `recovery` を対象のBond番号（`bond-7`、`bond-0`、`bond-5`、`bond-6`）に置き換える。入力が競合・使用済み・拘束中の場合はその取引を止める。釣銭は全額を元の支払者に戻す。

```sh
python3 scripts/ops/tb1_initial_funding.py recovery --payer-seed "$PAYER_SEED" > "$FUNDING"
```

組立済みの `TB1RCV03` と、TB1復旧用として支出が認められた手数料入力を使う。FUNDINGは鍵登録と同じJSON形式。ローカルJSON wRPCと通常CLIのwRPCは同じ選択sinkを参照する。最初のコマンドは、同期済みテンプレートのDAA・blueで前任署名付き証明書を検証し、復旧previewのassignment・ruleset・親状態rootを照合する。指定の手数料UTXOが同じ選択tipで使用可能であれば、手数料入力を署名して提出用packetを保存する。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-recovery \
  --local-rpc-port "$JSON_RPC_PORT" --pinned-block "$SINK" \
  --approved-assignment "$APPROVED_ASSIGNMENT" --certificate "$CERTIFICATE" \
  --funding "$FUNDING" --output-packet "$PACKET"
```

取引ID・使用入力・実費を確認した送信者は `misaka --network testnet-12 --rpc "$WRPC" mining submit-lifecycle-packet --packet "$PACKET"` で提出する。送信時には同期済みテンプレートのDAA・blueと選択親のPALW状態rootを使い、証明書の期限、4席の鍵登録余裕、段階別予約を再照合する。収録後は、復旧block適用後の状態を親に持つ選択blockで次の照会を実行する。台帳に保存された旧席の署名を収録時のDAA・blueで再検証し、後継4鍵のcommitmentと計画が承認済みdigestに一致することを確認する。

`misaka --network testnet-12 --rpc "$WRPC" mining review-tb1-recovery --pinned-block "$BLOCK" --approved-assignment "$APPROVED_ASSIGNMENT"`

実収録の照合では、資金署名時に記録した取引IDを `--expected-transaction "$RECOVERY_TXID"` で渡す。ブロック本体を保持するノードで、Merkle root、唯一のlifecycle取引のID、保存された証明書とのバイト一致を確認する。4台には同じ `BLOCK`・assignment・取引IDを指定し、各出力の `verifiedRecoveryTransaction`、`recoveryBlock`、`dutyAssignment`、`successorKeyCommitments`、`palwCommitment` を比較する。本体が枝刈り済みのノードでは元の照会で状態を確認でき、取引IDの実照合は未確認として記録する。


4台の同じblockで出力を照合する。後続の鍵登録コマンドの `ASSIGNMENT` には、この結果の `dutyAssignment` を使用する。`approvedAssignment` は4席の鍵を含む署名本文のdigestで、独立に照合する。

**初回5件の資金見積もり。** testnet-12の現行CLIで1入力・同一鍵への釣銭1出力、rentなし、置換なしの場合。3署名の復旧certificateは554,025 sompi、後継鍵登録は各652,062 sompi、4席分で2,608,248 sompi、合計3,162,273 sompi。4署名を収録する場合の復旧分は611,875 sompi、合計3,220,123 sompi。各入力額はその取引の手数料を超え、釣銭・storage Mass・成熟等の条件を満たす必要がある。これらは予算算出値で、支出承認や実決済額ではない。VSSの後続取引は別途見積もる。[署名前レビュー](tb1_common_recovery_request.py)・[CLIの算定処理](../../misaka/pq/validator-core/src/palw_carrier.rs)。

**鍵登録後のEXEC・PANEL公開費用。** 4席割当の短時間freezeで、苦情・訂正・再送がなく、各取引が1入力・釣銭1出力の場合の試算。各用途で資格dealer数と同数の席が各dealerのReadyを出し、同数のholderがrelease batchを構成すると仮定した。freeze証明は各用途とも3署名。

| 各用途の資格dealer数 | 整合確認 | Ready | 共同Ready | freeze証明・batch・公開参照 | 取引計 | 費用計（sompi） |
|---|---:|---:|---:|---:|---:|---:|
| 3 | 0 | 18 | 1 | 各2 | 25 | 7,579,650 |
| 4 | 0 | 32 | 1 | 各2 | 39 | 11,744,774 |

苦情がない場合、workerは公開の整合確認を生成せず、各席は私信の照合を経てReadyへ進む。この小計は初回復旧・鍵登録の後に必要な公開制御取引を対象とする。ROLE、試行登録・EXEC close・当選Original・PANEL close・Courtなどの費用と、苦情・訂正・置換は別途計上する。署名前レビューの `publicCarrierMassReview.miningPublicationFees` に段階ごとの件数・単価・小計を出力する。取引数から必要ブロック数や実収録時間は決まらない。

### 現行CLIでの後継公開鍵準備・4席の登録

既存席の棚卸し・復元後の照合では `misaka mining prepare-tb1-keys --existing-only --custody "$CUSTODY"` を使う。保管場所が空・不完全なら失敗し、鍵を新設しない。初回準備では各後継者が自分の端末で `misaka mining prepare-tb1-keys --custody "$CUSTODY"` を実行し、標準出力の公開鍵JSONを初回計画の対応する席に渡す。鍵とstorage.keyは指定した既存ディレクトリ内に保存される。再実行では同じ公開鍵を返す。

初回計画を収録したブロックの次の選択ブロックで、CLIが参照する親状態に初めて役務が現れる。4席の鍵登録を各1ブロックで収録する場合、復旧収録から4席目の収録まで最短5選択区間を要する。署名前のオンライン日程審査はこの1区間を含める。

役務が見えた後、各席が最新sinkを指定し、自分のBond所有鍵と共通役務用の手数料UTXOを使って次の取引を作成する。FUNDINGはpoint、output、accepting_daa、payer_seed、fee_capを持つ既存の有償carrier用JSON。各席の費用には別々の使用可能な入力を用意する。提出時にはノードの `tb1-key-binding-preview` で、同期済みテンプレートのDAAと選択親の状態に対して、同じ署名済み鍵登録を再検証する。既登録の席、異なる後継鍵、失効した役務は送信前に検出する。SmolLM2認可5取引の予算は別用途である。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining bind-tb1-keys \
  --pinned-block "$SINK" --assignment "$ASSIGNMENT" --seat "$SEAT" \
  --owner-seed "$OWNER_SEED" --custody "$CUSTODY" --funding "$FUNDING" --output-packet "$PACKET"
misaka --network testnet-12 --rpc "$WRPC" mining submit-lifecycle-packet --packet "$PACKET"
```

最初のコマンドで取引ID・手数料と保存結果を確認し、送信権限のある担当者が2番目を実行する。4席について、各登録の選択枝での受理を確認してからVSSの準備状況を判定する。

### 後継役務の公開VSS記録の搬送

担当席のworkerは、対象割当の `common-tb1-{assignment}/vss-{round}-{dealer}-{seat}-{phase}-{index}.packet` に署名済み公開記録を保存する。申立てや訂正が発生しない段階では該当packetは生成されない。提出時は該当する用途・段階のファイルを指定する。preceding cutは計画がその段階の開始に定めたblue scoreの選択block。役務端末間で交換する私信や秘密鍵をこの入力に使わない。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-vss \
  --pinned-block "$SINK" --purpose "$PURPOSE" --preceding-cut "$CUT_BLOCK" \
  --signed-vss "$SIGNED_VSS" --funding "$FUNDING" --output-packet "$PACKET"
```

公開packetの種別は complaint（phase 0）、correction（1）、consistent（2）。現行の1入力・釣銭1出力の形状で、各1件の手数料試算は順に288,862、290,512、287,162 sompi。funding に許可済みの費用上限を指定し、出力の round・dealer・sender・phase・feeSompi を照合する。準備したpacketの提出には submit-lifecycle-packet を使う。履歴上の苦情・訂正の対応、重複、実際の収録窓はノードが選択履歴から検証する。

### 後継役務のReady搬送

選択席のworkerが保存した `ready-packet-{round}-{dealer}-{slot}` と、その役務用に支出権限のある手数料入力を指定する。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-ready \
  --pinned-block "$SINK" --purpose "$PURPOSE" --signed-ready "$SIGNED_READY" \
  --funding "$FUNDING" --output-packet "$PACKET"
```

出力のround・dealer・holder・取引ID・手数料を照合し、送信時は上記の submit-lifecycle-packet を使用する。次のblue scoreは受付窓の最速候補を表す。実際の収録位置、VSS終端と署名の対応、Readyの集計は選択台帳で確認する。Ready締切到達後の照会は getPalwFenceSchedule の view に `tb1-successor-ready`、key に `EXEC/selected`、`PANEL/selected`、`ROLE/selected` を指定する。各用途の締切blockが存在し、履歴が取得できた場合に、その用途のdealerごとのReady席を返す。

EXECとPANELの両Ready締切後、同一sinkの両roundで各3 dealer以上が資格を得た場合に、共同Ready取引を準備できる。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-joint-ready \
  --pinned-block "$SINK" --assignment "$ASSIGNMENT" --funding "$FUNDING" --output-packet "$PACKET"
```

出力の2つのcutと手数料を照合し、既存の submit-lifecycle-packet で提出する。収録後は新しいsinkをkeyに tb1-successor-joint-ready を照会し、receiptのplanが同じassignmentであることを確認する。共同Readyの受付にはEXEC freezeより前の収録が必要。

### 当初のcloseに対する短時間freezeとrelease

`mining fund-tb1-release` は対象のpurposeとcloseを指定して各段階の取引を作成する。freezeには前任の復旧署名とは別の当該roundの署名票を使う。完結したfreeze証明書1ファイル、または異なる3席のfreeze票を渡す。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-release \
  --stage freeze --purpose "$PURPOSE" --close "$CLOSE" --pinned-block "$SINK" \
  --files "$FREEZE_CERT" --funding "$FREEZE_FUNDING" --output-packet "$FREEZE_PACKET"
```

提出・収録後、同じclose・roundのfreezeが選択台帳のcarriageに反映されたことを確認する。次のコマンドはその時点の新しいsinkと3〜4席の署名済みreleaseを使用する。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-release \
  --stage batch --purpose "$PURPOSE" --close "$CLOSE" --pinned-block "$NEW_SINK" \
  --files "$RELEASE_A" "$RELEASE_B" "$RELEASE_C" --funding "$BATCH_FUNDING" --output-packet "$BATCH_PACKET"
```

各段階の署名済み取引は submit-lifecycle-packet で個別に送信する。batchの作成時に各holderの署名とqualified dealerの復元を照合する。freezeのnative深度と実際の収録期限はNodeが受理時に検証する。batch収録後は当該purposeの公開参照が別途必要。

EXEC・PANELでは、batch収録後に同じholder packet一式と、そのbatchが収録された選択チェーン上のblock hashを指定する。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-release \
  --stage reference --purpose "$PURPOSE" --close "$CLOSE" --pinned-block "$CURRENT_SINK" \
  --batch-block "$BATCH_BLOCK" --files "$RELEASE_A" "$RELEASE_B" "$RELEASE_C" \
  --funding "$REFERENCE_FUNDING" --output-packet "$REFERENCE_PACKET"
```

4席のbatchには4席分すべてを指定する。CLIはbatch親の状態と現在のcarriageから同じ署名済みbatchを組み立て、当該blockのbodyとcoinbase commitmentを照合する。生成したpacketを提出後、元のcloseに対するcertificateと公開blockを台帳で確認する。ROLEは独立した後継選出手順を使用する。

初回の `mining fund-tb1-role-freeze` には署名前に照合した継続計画の `--terms` を指定する。通常交代後は同じコマンドで `--terms` を省略できる。CLIは固定した選択枝のhandoverと前世代のfreezeを照合し、その世代の候補上限、役務期間、証拠期限を導出する。termsを明示した場合も、資金署名前にROLE保存枠と計画のfreeze commitmentを検査する。

### 通常ノードによる共通役務の手数料搬送

`--palw-tb1-custody-dir=DIR` の共通役務workerは、従来の `successor-peers.json` と共通Bondの席鍵を使う。手数料搬送を委任する運営者は同じディレクトリに `ready-fee.seed` と `common-fees.json` を用意する。設定の `genesis` は対象genesis hash、`maximum_fee_sompi` は1取引の上限。配列 `entries` の各行に `assignment`、`packet`、`outpoint`（txid:index）を指定する。1つの出力を複数の役務に割り当てると設定読込が失敗する。workerが手数料鍵を使う前に実UTXO、担保、成熟、費用上限を検査し、署名対象のpayloadを入力ごとに永続拘束する。

対象のpacket名は共通役務workerの生成名に一致させる。Readyは `ready-packet-{round}-{dealer}-{seat}`、VSSは `vss-{round}-{dealer}-{seat}-{phase}-{index}.packet`、短時間freezeは `freeze-certificate-{round}.packet`、release batchは `release-batch-{round}.packet`、その採択blockの証明参照は `certificate-reference-{round}.packet`、EXEC・PANELの共同資格記録は `joint-ready.packet`、ROLE候補freezeは `role-freeze.packet`、前任による後継認証は `{parent_authority}.packet`、認証済み後継の開始は `epoch-start.packet`。有効な選択親とimport世代を照合したworkerが正規mempoolへ提出する。公開には運営者による資金の指定が必要である。

初回ROLE freezeをこのworkerに搬送させる場合は、初回再始動の署名資料で確認済みの CommonRoleTerms をBorsh形式で `initial-role-terms.borsh` に配置する。後続世代では正規の前任freeze・handoverから導出する。

初回認可の搬送では `approved-{assignment}/recovery-{approvalId}.packet` に旧席の署名を集約したTB1RCV03を置き、そのファイル名を `packet` に指定する。workerは署名済み本文、approval ID、全席の共通Bond、容量、選択枝のanchor、予定受付時計を再照合する。後継席の鍵登録では同じディレクトリに所有者と運用者が署名したTB1KEY02を `duty-key-{seat}.packet` として置く。鍵登録の資金指定は入力ごとに分ける。

### 通常Testnet12の常駐処理による後継鍵登録と世代開始（第2回候補・未配備）

通常版では `resident-duty-key-policy-v1.json` の terms.version 3 に所有者と運用者がそれぞれ署名する。genesis、設定ID、日程ID、初期割当と認証ID、通常版の容量設定、世代数・件数・担保拘束額・期間の上限を照合する。既存の所有者鍵・運用鍵・3通信鍵・保存鍵は各保管先で照合する。署名済みの委任や鍵を他の機器へ移さない。

`common-fees.json` の対象行は assignment に上記の委任ID、packet に `resident-role-publication-v1.packet`、outpoint に `ordinary-policy` を指定する。支払者がこの計画に署名した `autonomous-operation-policy-v1.json` の有効期間と新規受付期間の重なりが必要。隔離v7の世代別入力は使用しない。管理対象アーカイブの受付停止中は署名予定が残っていても新しい鍵登録は進めない。保存済みの署名は原期限・選択状態を再照合する。

前任の3用途の公開期限がすべて過ぎてから、後継の選出済み所有者に対応するworkerだけが、認証済みの世代開始取引を通常の支払い経路へ渡す。前任割当の `epoch-start.packet` に個別の手数料行があればそちらを使う。個別指定、常駐処理のどちらでも[公開網での世代開始確認](../../docs/maintenance/testnet12-palw-sessions-1218.md#incoming494)を別途記録する。

### 隔離v7の通常holderによる有限の世代継続

MSKPDV07の元契約で任意の後継者が常駐するには、各管理者が通常CLIの
`palw resident-authority prepare --kind duty-keys` で内容を確認し、
`palw resident-authority sign --prepared <準備結果> …` で署名する。この隔離用ローカル権限は `version=2`、
`profile=genesis` とし、初回の実assignment・authority、consensus params/schedule、
所有者・worker・3チャネル、世代数、役務・証拠・署名の原期限、支出・記録量を明示する。
署名済み権限はcustodyの `resident-duty-key-policy-v1.json`。対応する既存Bond所有鍵は
`resident-duty-owner-87.seed`、稼働済みworker鍵は従来の `common-87-keys/` に置く。
通常holderの `managed-court-archives-v1.json` で新規資料の受入容量も設定する。
所有者が選ばれ、元の役務・担保・期限が一致すると、その席だけが既存のTB1KEY02に署名する。
元契約が異なる席や期限外の席は、新規署名を行わない。

同一fee planに `assignment=<duty authority ID>`、
`packet=resident-role-publication-v1.packet`、`outpoint=ordinary-policy` の行を入れる。
各世代の役務専用UTXOを `assignment=<同じID>`、
`packet=v7-role-fee-<世代>-<連番>.packet`、`outpoint=<txid>:<index>` で事前指定する。
世代0は初回、世代1は実際に選ばれた直後の後継。後継の鍵登録にも当該後継世代の入力を使う。
`common-fees` の `prepare` が返すplan IDを `operation-policy` のfee_planに記入し、
専用payerが `autonomous-operation-policy-v1.json` に署名する。authorized_sourcesは
世代入力の和集合と一致させ、service_income・confirmed_changeは未指定とする。
既存の用途別行と未消費の資金を保全する。新しい対象期間のために過去のjournalを初期化しない。
選出後は同じholderの通常pollが受理済み前任の履歴をたどり、実入力と受賞前の役務を照合し、
同じ署名journalから再開する。FastFinal向けのversion 1は引き続き既存のKEY06条件を使用する。

### SCHEDULE 候補profileの独立通信鍵と通常worker

選出済み共通Bondのcustodyで、既存の3用途鍵を準備した後に
`mining prepare-tb1-keys --schedule-channel --custody DIR` で第四通信鍵を登録する。
`--existing-only` は鍵と永続commitmentを照合して公開情報を返す。4席のSCHEDULE通信鍵commitmentを
`successor-peers.json` のendpointに登録する。各席は `mining prove-schedule-channel` に
正規状態の `--pinned-block`、Borshの `--plan-body`、自席の `--seat`、
`--custody` と `--output-proofs` を渡す。役務鍵による委任と独立通信鍵の所持署名は
同じネットワーク・cohort authority・roster・席・通信鍵に結合する。
`mining fund-schedule-plan` は同じbody、席順4本の `--proofs`、指定した `--funding` を
確認し `--output-packet` に署名済み搬送候補を保存する。採択ブロックに基づくplan anchorと
profileの選択は外部の手続きに従う。

選択枝と稼働profileのplanが一致すると通常workerがphase期限に従って私設VSS交換、公開訂正、
Ready、freeze投票、署名済みrelease rowを扱う。既存 `common-fees.json` の `assignment` に
planのassignmentを入れる。公開候補の `packet` は
`schedule-vss-ROUND-DEALER-SEAT-PHASE-INDEX.packet`、
`schedule-ready-ROUND-DEALER-SEAT`、`schedule-freeze-ROUND.packet`、
`schedule-batch-ROUND.packet`。ROUNDはScheduleRoundのround_ref。各行に独立した許可済み手数料UTXOを指定する。

### 運用引継ぎと公開API

| 確認事項 | 入口と照合する値 |
| --- | --- |
| 初回後継候補 | `getPalwFenceSchedule` の view `tb1-common-candidates`、key `TIP/EXPOSURE_SOMPI/CANDIDATE_LIMIT`。選択枝のMiner・Panel・Validator、Bond outpoint、役務適格性、未拘束額を照合する。 |
| 署名前の鍵と認可 | 同じRPCの `tb1-key-binding-preview`、`tb1-common-recovery-preview`、`tb1-handover-preview`。署名者が確認した選択tip、assignment、rosterと認可対象の本文を保存する。 |
| 公開済み割当 | view `schedule-publication`、key `TIP/ANCHOR/FREEZE/CERTIFICATE/GENERATION/ROUND/SLOT`。native readerが検証したScheduleIdと当該slotの割当を読む。受理後の状態は `schedule-retained-slot`、key `TIP/GENERATION/ROUND/SLOT` で照合する。 |
| 時計 | view `schedule-rate-clock` に選択親のhashを渡し、`rateClockMs` と `globalSlot` を読む。 |
| 矛盾releaseの検証 | view `schedule-conflict-preview` のkeyに `TIP/FIRST_SIGNED_RELEASE_HEX/SECOND_SIGNED_RELEASE_HEX` を指定する。元の役務への帰属を確認できたときに搬送用payloadが返る。 |
| Creditと責任lot | view `exec-credit-state`、key `TIP/WORK` と、view `tb1-conflict-status`、key `TIP/ASSIGNMENT/SEAT`。対象workの権利状態、違反席の責任と事件の進行を別々に確認する。 |

公開前に `ReserveOpening::commitment()` で対象credit、各purpose、予約条件を確定し、planの
`reservation_intent` に結合する。許可した `ReserveOpening::payload()` を
`approved-{assignment}/reservation-{intent}.packet` に置き、同名と手数料outpointを
`common-fees.json` に登録する。freezeはcredit集合、予約ID、割当policy、未来slot範囲を
同一の選択枝に固定する。候補計画の資金付きファイルを先に作るときは
`fund-schedule-plan --candidate-policy POLICY.json` で審査条件を渡せる。
確定した受理ブロックを `plan_anchor` として選択する工程はその後に行う。

| 署名者 | 必ず照合する本文 |
| --- | --- |
| 共通Bond所有者と後継席 | `TB1KEY02` のassignment、席、operator、Bond、役務鍵と用途別通信鍵。所有者認可・運用鍵所持・各通信鍵所持に固有のdomainを使う。 |
| 元4席のうち3席 | `TB1RCV03` の旧計画、network/genesis、発効条件、後継計画、期間、容量、順序付き後継4席の鍵資料commitment。署名前に同一のapproval IDを確認する。 |
| 当該roundの選出席 | 用途別RoundRef・dealer・送信席・選択枝のphase cut・complaint/訂正/整合確認。Readyは終端・dealer・holderを、短時間freezeは選択枝のcloseと資格を、releaseはRoundRef・QualRoot・FreezeId・担当席とdealer順のshareを固定する。 |
| ROLEの前任定足数 | ROLEの選出結果、前任authority、次世代4席と鍵の開示、次計画を含む同一の後継認可本文。初回の再始動認可と後続の認可は別の署名対象になる。 |
| SCHEDULEの選出席 | `SchedulePlanBody::signing_statement(seat)` に役務鍵の委任署名と第四通信鍵の所持署名を添える。凍結投票はSCHEDULE専用FreezeId、releaseは独立したSCHEDULE RoundRefに結合する。公開batchとcoinbase certificateは実署名と実際の受理座標から再計算する。 |

EXECは採掘のLLM入力を決め、PANELは検証席、ROLEは後継選出を決める。
SCHEDULEは成功Final等から発行したExecCreditを未来slotに割り当てる。
通常workerは同一custodyサービスから、各用途の準備、署名、peer交換、選択枝での検証を行う。
指定した手数料UTXOが使用可能な場合に、署名済み搬送を通常mempoolへ渡す。
ブロック生成とDAG選択は既存のconsensus処理が担当する。[RFC-0006](../../docs/rfc/0006-tb1-randomness-and-release.md)・[RFC-0014](../../docs/rfc/0014-exec-schedule-and-capacity.md)

### 設定の採否と保持

testnet-12の `TESTNET12_INITIAL_POLICY` はcompute Mass 100,000、transient Mass 260,000、
検証作業16,384、論理I/O 134,217,728 B、搬送4,194,304 B、同時保持9,437,184 B（9 MiB）。
既存の役務・Court・証拠の予約と、EXEC・PANEL・ROLEのphase別表を照合する。
SCHEDULEの六次元partition、phaseごとの予約と履歴保持をその内数として審査する。
短時間公開ではfunded duty、署名前に確定したfreeze、選択枝に受理された実定足数、
releaseの下限・上限を照合する。[採択済み容量表](../../docs/evidence/palw/testnet12-tb1-stage-policy-ready-replay-candidate.json)・[ADR-0006](../../docs/adr/0006-threshold-randomness-and-custody.md)

公開profileで確定する項目にはactivation DAA、generation、purpose domain、carrier network、
plan anchor、採択済みのtestnet-12割当policy ID、native RateClockの規則・起点、credit寿命、permit寿命、
公開からslotまでのリード、未来slot・予約変更上限、flow cap、履歴ブロック数・バイト上限、
SCHEDULEのpartitionと計画数審査の上限がある。割当と時計の設定はそれぞれ
`rank_pair_policy_id()` と `SelectedParentTimestampV1 { origin_ms }` を検査する。RateClock は選択親ヘッダーの時刻と起点の差で、controlヘッダーは後継が利用できる次の保護slotを開く時刻条件を満たす必要がある。
非mainnetの `--override-params-file` には、`palw_common_duty` で再始動・winner登録のDAA、
difficulty snapshotと257-bit target、Court期間、Bond policyを指定できる。
`palw_exec_schedule` では `exec_slot_mask` の64 slot周期でEXEC利用可能な位置を固定する。
`carrier_meter` の5行は基本料金、byte、compute Mass、transient Mass、lifecycle取引数を
それぞれ10軸の論理資源に換算する。各値・上限はnetwork fingerprintに入る。署名・資金準備のCLIにも同じ `--override-params-file` を渡し、Nodeのparamsとscheduleのfingerprintを照合する。
実署名、Bond所有者の認可、手数料outpoint、費用上限、公開採択・配備の判断は個別に用意する。
[ADR-0014](../../docs/adr/0014-exec-capacity-and-consensus-clock.md)・[ADR-0020](../../docs/adr/0020-devnet-activation-and-document-governance.md)

旧Holder lease、専用Bond、元期限の報酬・証拠、旧署名とbootstrapの記録は、
有効化前の契約を清算しundo/redo・IBDで検証する際に使う。現行席の確認には
`tb1-common-candidates` と選択枝の共通役務receiptを使う。現行workerは役務鍵、
storage key、公開済みshare、vote/exposure lock、手数料outpointの署名対象を永続化する。
custodyを復元するときは、秘密と対応するjournal・公表済み記録を同じ世代で復元する。
すでにprovisionしたroundで鍵・lock・暗号化secretが欠けている場合は署名を保留する。
矛盾する2通の署名は同一round・資格・freeze・席・dealerに結び付けて提出し、
元の責任lotと期限を検査する。個別Courtの報酬は実回収額Sの
`floor(490*S/1000)` を適格立証者へ配分し、残額をburnする。[ADR-0012](../../docs/adr/0012-role-bonds-budgets-and-slashing.md)

### 許可後の追加試験ケース

| 場面 | 検証する結果 |
| --- | --- |
| 初回登録・再始動 | 実Bond4本と4席の所持証明が一致し、異なる旧席3署名で1回だけ成立。2署名、重複席、違う鍵、再適用を拒否する。 |
| 通常workerの4用途 | 同じnodeで独立した4組のVSSを実行し、正常・complaint・訂正・Ready・freezeを追跡する。別用途の通信鍵、誤ったphase cut、未確定のreservationを拒否する。 |
| 短時間公開と再送 | release下限の前後と期限端で署名を確認する。3席組合せの変更、順序変更、重複受信、再送でseed・ScheduleId・割当が同一になる。 |
| restart・rollback | Ready保存直後、freeze lock確保直後、share公表直後、搬送署名後に再開し、同じ署名対象・公表済み値を復元する。枝から消えた定足数や別のfreezeには署名しない。 |
| 役務交代・Court | ROLE選出と前任3席による後継鍵認証を通す。真正な矛盾releaseを提出し、席・責任lot・元期限、実回収と49/51配分を追う。別の用途・席、単なる再送は証拠として拒否する。 |
| 資金付き搬送 | 指定outpoint・費用上限の候補だけを通常mempoolへ提出し、同じ元本の重複使用、Bondの手数料流用、上限超過を拒否する。 |
| Creditと時計 | 成功Final、予約、未来slot割当、1回の消費、解放・取消・期限を元枝・reorg後の枝で照合する。slot欠落、別branch receipt、未発効設定、他workへの流用を拒否する。slot 0と通常slotでTX・SLICEを同時に準備し、再起動・再送をまたいで一方にだけ署名できることを確認する。 |
| active/staging・IBD | archival/pruned双方で同一freeze、認証済みcertificate、allocation root、creditとPALW rootを照合する。import中・staging切替時の署名を保留し、保持不足時は読取りエラーを返す。 |

### 予約・端末payloadのオフライン準備

`misaka mining prepare-schedule-reservation --request REQUEST.json --candidate-policy POLICY.json --output-dir DIR`
は、既存ディレクトリに未資金の `reservation-{intent}.packet` を新規作成し、標準出力のJSONに
`reservationIntent`、`reservation`、`creditSet`、件数とパスを返す。
REQUEST.jsonは `freeze` と `credits` を持つ。freezeには `network`、`carrier_network`（32個のbyte）、
`policy_generation`、`generation`、`round`、`roster`、`purpose_domain`、
`reservation`、`allocation_policy`、`first_slot`、`end_slot_exclusive` を指定する。
各Hash64は128桁のhex表記。creditsには `{"work":"…","purpose":"Transactions"}` または
`{"work":"…","purpose":"Slice"}` を並べる。workは重複できない。
CLIはwork順に正規化してcredit_setを導出する。freezeに `credit_set` を指定した場合は
導出値と照合する。出力のintentを計画の `reservation_intent` に結合し、承認・資金指定の手順に進む。

`misaka mining prepare-exec-credit-terminal --action release --network-domain NETWORK --policy-generation G --work WORK --reservation RESERVATION --output-packet FILE`
は個別予約を解放する未資金のpayloadを書き出す。`--action cancel` は個別取消用。
取消時に予約が存在する場合はそのIDを指定し、予約が存在しない場合は `--reservation` を省略する。
GにはSCHEDULE policyのgenerationを指定する。台帳は受理時に正規枝の予約状態、slot窓終了、
または失効・無効化の原因を照合する。両コマンドともRPC接続・鍵・署名を要しない。

<a id="schedule-handoff"></a>
### EXEC_TX予約の自動引渡し

同じ `misaka mining prepare-schedule-reservation` で、REQUEST.json の `freeze` と同じ階層に
`automatic` を指定すると同期済みノードに接続する。手動の `credits` と `tx_budgets` は省略する。
`automatic.assignment` は既存の役務割当ID、`automatic.count` は先頭回で使う生成権の件数。
任意の `automatic.following` は追加する回の `freeze` と `count` を持つオブジェクトの配列。
同一世代・同一回の重複は拒否する。`--candidate-policy` には発効済みの日程を指定し、
`--output-dir` は当該Holderの既存の `approved-ASSIGNMENT` とする。手数料計画に当該packetの承認が必要。
このコマンドが作るものは未署名のファイルであり、稼働中のHolderが受理すれば既存の承認範囲で署名と支出が発生し得る。

<a id="exec-reservation-ranges"></a>
#### 予約する生成権の指定

EXEC_TX v2 で承認済みの集合を指定するには、先頭回の `automatic.approved_ranges` または
各回の `automatic.following[i].approved_ranges` を使う。以下は各回の設定の抜粋。
B は同じ予算ID（128桁の16進数）に置き換える。

```json
{
  "count": 3,
  "approved_ranges": [
    {"budget": "B", "first": 0, "end_exclusive": 1},
    {"budget": "B", "first": 2, "end_exclusive": 4}
  ]
}
```

この例では番号0、2、3を予約する。再編で1が空いても代用しない。末尾は含めず、複数予算を
指定しても合計を `count` と一致させる。範囲の重複、別の回との二重指定、計画の上限超過、
承認済みの集合との不一致は拒否する。指定のない回は失効の早い単一予算から順に探す。
ほかの有効な回に明示した生成権はこの自動選択から外す。指定自体に台帳を拘束する効力はない。
オフラインで同じ集合を準備する場合は最上位の `tx_budgets` に同じ配列を指定する。

CLIは承認済みアンカーの全計画と保持履歴を同時に照合する。予約前に元の委員と鍵、
計画の `reservation_intent`、生成権、制御枠を除いた利用可能枠を確認する。
選択先端が変わった読取りは破棄し、次の巡回で取得し直す。再起動時に既存ファイルを置き換えない。
再編で条件を失った回は元の期限内だけ待機する。ほかの回に同じ生成権を流用しない。

| 出力 | 判定 |
| --- | --- |
| `staged` | 当該packetを書き出した。Holderの取込みと署名はこの時点では未確認。 |
| `handoffWaiting` | `waiting` は全待機件数、`awaitingSchedule` は日程待ちの件数。`recheckingRounds`（既存ファイルの再確認）、`awaitingSlots`（枠）、`awaitingPermits`（生成権）、`awaitingReservation`（予約条件）はそれぞれ [世代, 回] の配列。 |
| `handoffComplete` / `handoffPartial` / `handoffExpired` | 全件引渡し又は凍結済み、一部期限切れ、全件期限切れを区別する。`staged` は最終巡回の新規引渡し、`recovered` は同巡回の再確認済み、`frozen` は選択台帳で凍結済み。`handedOffOrFrozen` はその合計。 |

未凍結の回は、凍結する制御枠に続く別の制御枠と、その後の最初のEXEC枠を開く最小時刻から、
公開の制御枠と認証時計の下限を求める。公開の制御枠が対象区間より前で、公開時計から元の先行期間を確保できる回だけを候補に残す。
CLIは使用済みの制御枠を飛ばして次の候補を調べる。Holderの支払前照合には実際に開いている未使用枠が必要で、
署名前に実際の候補のBlue・DAAと元の日程を再照合する。実際の署名・費用はHolderのjournalで確認する。凍結後の公開、割当の使用、EXECの配信と市場の正規取込みは別に追跡する。

### SCHEDULE割当を使うPXE2 producer

役務Bondの通常nodeは、TX候補とSLICE候補について同じnative readerから署名できるroundを読む。
SLICE producerは従来どおり `exec-slices` のintentからroot・index・kernel claimの台帳statementを得る。
SCHEDULEでは用途が `Slice` で、そのBondが対象slotを割り当てられた場合に、
ScheduleId、creditのwork、Bond、slot、anchor、round、index 0を
`MISAKA/PALW/SCHEDULE/exec-slice-permit/v1` で結合し、coinbaseに収録する。
ML-DSA-87のPXE2署名はslice statementと、そのcoinbaseを含むheaderを認証する。
適用済みprofileのTXとSLICEは `palw-round-last-signed.global-slot` を共有し、
署名前に同じslotの予約を永続化する。再起動後もファイルと兄弟の `.lock` を同じ状態で復元する。
許可後の試験では、TXかSLICEの一方を予約した直後の停止、両producerの同時起動、
PoW途中の枝変更、別のanchor・work・purposeのmarkerを確認する。

統合版の `palw_common_duty` は `service_capacity`、`local_evidence`、`split_filing`、`post_final`、`supplier_attribution`、`model_governance` を同じ設定ファイルから読み込む。各欄は採択された値を指定する。省略時は対象ネットワークの既存設定を継承し、未設定の公開経路は閉じたままとする。

初回4席の共通役務に使う `successor-peers.json` は、`tb1_successor_peer_review.py PUBLIC_DIRECTORY --local-bond INDEX --peer INDEX=IP:PORT ...` に4席分の対応を渡すと標準出力に生成できる。指定先は各席の役務鍵を保管するホストで、Bond所有者が別ホストの場合がある。生成時に各席の公開鍵からcommitmentを再計算し、固定された4席の候補bindingsと照合する。EXEC・PANEL・ROLEの共通通信経路は役務署名鍵のendpointKeyで解決する。SCHEDULE専用チャネルを使う時は対応するチャネル鍵の経路も必要となる。既存のlegacy journalがあるディレクトリでは元のlegacy_journal_slotを保全する。生成だけでlistener・firewall・署名workerは起動しない。

事後Courtの設定を配備前に読み合わせる場合は、採択値を入れたファイルを使って次を実行する。

```sh
misaka --network testnet-12 --override-params-file "$PROFILE" config review-paid-profile --daa "$DAA"
```

このコマンドはローカル設定だけを読み、genesis、params ID、schedule ID、指定DAAで有効なpolicy、最大quoteでそのDAAをopenとした署名予定の期限・責任額をJSONで表示する。発効直前と発効DAAで確認し、配備後はNodeの `getPalwNodeStatus` が返す両IDと照合する。モデル認可、実残高、PANEL公開時刻、台帳での受付は実登録時の別検査である。
