# 同じ隔離4台の後継世代・確認Work観測器

これは読み取り専用の観測器と合成 fixture 試験です。実ノードの世代越え合格証跡ではありません。元の pending-resident-observer、47件合格の親ディレクトリ版、通常 source を保持した revision4 の候補です。統合 root が差分を確認してから使用します。

## 必要な実入力

observer-config.example.json を別名へコピーし、REQUIRED の箇所を最終統合候補の実測・レビュー済み値で埋めます。未記入の例は意図的に拒否されます。新しい profile、authority、資金、期限、permit を観測器が決めることはありません。

- source.fullCommit は full 40 hex commit、source.inputManifest は Git 可視全入力の相対 path → SHA256 map です。dirty overlay を含む実入力集合と全 bytes を開始時・合格直前に照合します。
- binary は実パス、SHA256、build receipt を固定します。receipt の JSON pointer で full commit、binary hash、同じ all-input manifest hash を結びます。短縮 hash、package version、以前のビルド成功で代用しません。
- 4台の初回 PID/P2P ID、loopback JSON wRPC port、DB の実 LOCK ファイル、custody root を指定します。必ず最終 binary を配備した同じ DB の実状態から開始します。旧 P2 binary の同期回復や過去の運転結果は baseline に流用しません。
- 毎巡回、正確な loopback listener から実 PID を再発見し、loaded executable の path/inode、DB LOCK の path/inode、custody root の device/inode を確認します。設定された有限の実行計画と成功した operation receipt が、前後の実 PID/start/parent/group・P2P ID、同じ source/binary/config/DB/custody/public journal を結ぶ場合だけ restart を記録します。同じ DB の PID 差だけでは認可しません。
- plannedRestarts は必須の明示配列です。通常の無介入観測は空配列とし、再起動を禁止します。配列が非空なら全予定 action の4台すべての実再起動と、その後の native worker 受理も合格条件です。新しい再起動を observer が要求・実行することはありません。
- 再起動した台については、前後の選択点が4台の選択枝に残り、認証 native clock が後退せず、最初の再起動後 view より後に新しい通常 worker の実受理ブロックがあることも合格条件です。
- node.configPins は既知の公開 worker 設定の実在集合すべてを固定します。全台に fast-cycle worker/lease policy、singleJobSource の1台だけに V2 Job template と minimal Original producer を要求します。別の Job source の出現、未知の設定差分、immutable journal の消失・改変を拒否します。
- seed・秘密鍵ファイルは読みません。public journal は毎回読み直した device/inode/サイズ/SHA256 と初回・今回の round を有限に記録します。同じ bytes でも inode が置き換われば拒否します。Borsh 本体・鍵・署名を Python で解釈しません。
- getInfo.isSynced=true、stable/idle native import owner、native view の実所有検査を必須にします。false を時計保持だけの影響だと推測して合格へ変換しません。
- 観測開始時に4台で一致した ROLE を baseline とします。次の handover より前に起動してください。観測前に済んだ世代交代は新しい実績へ数えません。
- acceptance.originClaim=null なら既存の通常 cycle/EXEC slot/retained confirmation から Claim を自動発見します。先行 Claim が active lease 列挙から外れている場合だけ正確な Claim ID を指定します。これは Job/Claim を投入する機能ではありません。

## 明示した再起動の照合

通常の無人運転では `"plannedRestarts": []` を使用します。restart を別途実証する場合だけ、root が既に作成・レビューした有限の計画を指定します。次の5 field だけを許可し、将来 PID や未生成 receipt の推測 SHA256 は入力しません。

~~~json
{
  "actionId": "reopen-01",
  "operationPlan": {"path": "/ABSOLUTE/EXISTING_PLAN.json", "sha256": "REQUIRED_ACTUAL_SHA256"},
  "operationReview": {"path": "/ABSOLUTE/EXISTING_REVIEW.json", "sha256": "REQUIRED_ACTUAL_SHA256"},
  "helper": {"path": "/ABSOLUTE/REVIEWED_HELPER.py", "sha256": "REQUIRED_ACTUAL_SHA256"},
  "operationReceiptPath": "/ABSOLUTE/NEW_OPERATION_DIRECTORY/operation.json"
}
~~~

この例は schema の説明だけで、そのまま実行できません。plan/review/helper は観測開始時に実在し、hash が一致しなければ拒否します。operation directory は観測開始時に存在しない必要があります。actionId と出力先は重複を許さず、最大16件を記載順に照合します。

対応する既存契約は `same-claim-runtime-context-plan-v1` の `operation="reopen"` です。review は `same-claim-runtime-context-review-v1`、成功 receipt は `same-claim-runtime-context-operation-v1` で、`contextKind="same-profile-reopen"` を要求します。helper は bytes を固定するだけで実行しません。keyReceipt/keyPlan/feeStage の追加、reload-fees、binary/profile の移行をこの adapter は認可しません。最終統合 binary/profile の実運転 context は runtime 担当が別途実移行を確認し、observer はその配備後に実測 baseline を開始します。

既存 helper は `open('x')` で新規 operation directory の before/after/launch/operation 記録を作り、成功 receipt を最後に保存します。PID が先に変わり receipt がまだ未完成なら未観測として待ちます。intent/starting 記録や PID 差から成功を推定しません。完成後は実 receipt の SHA256/device/inode、child metadata の参照、実際の before/after PID/start/parent/group/P2P ID、保持 checkpoint と source provenance を固定し、以後の置換を拒否します。`root-owned` は実運転担当がレビューして固定した artifact の意味で、OS の UID0 を要求する条件ではありません。

before/after metadata は既存 public 設定・journal の bytes/hash を保持し、新しい worker journal の追加を許します。observer が前に観測した journal はすべて receipt の両側に一致し、current device/inode は observer 自身の読み取りで別途継続確認します。全台の receipt checkpoint と前後の checked native view が選択枝に残り、各再起動後 view より後に新たな通常 worker 受理がある場合だけ、その予定 action を含む最終合格に進めます。

resident-duty-key-policy-v1.json は公開 configPins 集合に追加しました。実在する場合は必ず hash を記入します。resident-duty-key-authority-v1 と resident-duty-key-<policy-id>-<index>.intent/.packet は immutable public journal として追跡します。秘密 seed は対象に含めません。

役務報酬から後続Jobに支払う会期では、`autonomous-policy`、`autonomous-income`、`autonomous-reservation`、`autonomous-commit-v1`、`autonomous-reinvested` と `funded-action` の意図・署名済み原本のメタデータも追跡します。最初に観測した後の消失、同じ内容でも別のファイルへの置換、再起動の前後どちらかの保持記録の欠落を拒否します。記録の追加は許容します。可変カーソル、ロック、一時ファイルは対象外です。保存名から入金や支出の成立を推定せず、[役務収入の自動照合](../../../../docs/devnet/t13-market-rewards.md#follow-income)で同じ出力と受理したJobを確認します。

## 必須 native RPC schema

getPalwFenceSchedule の次の view を使用します。既存 version=1、最終 source/binary pins、要求 field によって schema を固定します。新たな合意 authority や CLI decoder は追加しません。

| view | key |
| --- | --- |
| minimal-resident-state-v1 | TIP |
| minimal-resident-cycle-v1 | TIP/LEASE/SEQUENCE |
| minimal-resident-claim-v1 | TIP/CLAIM |

各 view は selectedBlock/DAA/blue、nativePostStateRoot、importEpoch、genesis、params/schedule、configured/native minimal activation、選択枝の native clock、found/state、readOnly を返します。各要求はその台の現在 tip で独立して行い、要求の前後で import epoch を確認します。全台の live head が同時に止まることは要求しません。

追加 schema の必須点は以下です。

| native field | 用途 |
| --- | --- |
| ROLE.operationalKeyIds[4] | mldsa87_key_id。運用鍵 ID の識別 |
| ROLE.operationalKeyCommitments[4] | permit::owner_key_commitment。lease.operationalKeys と一致する用途別 commitment |
| offer.signingMessageBytes / signingMessageSha256 | 既存 JobOfferV1::message() の native codec による正確な signed-message 長と SHA256 |
| ownCertification.originalBlock / acceptedBlock | 論理 certificate ID と実受理ブロックを区別 |
| retainedSourceConfirmation.confirmations[].originalBlock / acceptedBlock / acceptedDaa | 後続確認 Work の実履歴点 |
| retainedSourceConfirmation.monetaryConsumptionChecked=true | native 一度限りの Work/Attempt 消費検査を通ったこと |

signingMessage は FFJOB002 の native message です。観測器は native 指定長の journal prefix の SHA256 を比較するだけで、固定 Borsh offset、署名長、独自 offer-ID hash を再実装しません。さらに、署名を含む journal 全 bytes の SHA256 とサイズが、getBlock(offer.accepted.block, includeTransactions=true) の実 transaction payload と4台で一致することを要求します。intent は元の template/ordinal journal ID と immutable raw hash で関連付けます。

schema がない旧 binary、空の別 schema、違う profile は preflight または最初の該当 subject query で明示拒否します。まだ Job がない preflight では Job 専用 field を照会できないため、最終 binary/source pins が先行の schema 固定根拠です。field の根拠は親ディレクトリの RPC_SCHEMA_PINS.json、追補成果物の hash は revision4 の MANIFEST.json を参照してください。field 要件は今回変更していません。過去の source hash を、未完成の最終 build/context の実測値へ転用しません。

## 実行

CONFIG、NEW_PREFLIGHT_DIR、NEW_OBSERVATION_DIR はレビュー済み絶対パスへ置換します。出力先は checkout/DB/custody の外の新規ディレクトリだけを許可します。symlink の実解決先も検査します。

~~~sh
python3 -B /Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/pending-autonomous-acceptance/revision4-restart-provenance/proposed/observe_successor_four.py preflight --config CONFIG --out NEW_PREFLIGHT_DIR

python3 -B /Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/pending-autonomous-acceptance/revision4-restart-provenance/proposed/observe_successor_four.py observe --config CONFIG --out NEW_OBSERVATION_DIR
~~~

呼べる RPC は getInfo/getPalwNodeStatus/getBlockDagInfo/getBlock/getPalwForkChoiceOpening と上記3 view だけです。subprocess は git/ps/lsof の読み取り metadata 確認に限り、stdout/stderr は読み取り途中からサイズと時間を制限します。Job 送信、時計更新、permit 更新、鍵生成、署名、ノード起動停止、CLI 反復起動、台帳編集はありません。

config の bounds は全項目を明示します。例の maxRoundCalls は1024、実装上の許容上限は2048です。完全証拠の最大96ブロックについて4台で前後2回の選択枝検査を行うため、予算が不足する場合は完全証拠を省略せず未完了にします。durationSeconds と maxRounds は上限であり、周期ごとに自然当選や Final が成立することを要求しません。

## 合格条件

NATIVE_SUCCESSOR_ACCEPTANCE_PASSED は次の結合を4台の実 native 応答で証明した場合だけ返します。

1. baseline ROLE から連続して観測した handover、元 authority の native successor edge、後継 assignment/authority、4鍵の受理点。各 ROLE が4台に現れた履歴を保持し、一時的な generation の進行差だけでは失敗しません。
2. baseline 後の新 lease。後継 ROLE と用途別鍵 commitment が一致すること。
3. baseline 後に受理された新 Job。通常 worker の新しい intent/signed journal ID と、native codec の message hash、実 accepted carrier の全署名 packet bytes が一致すること。
4. accepted queue、native preparation、Ready の独立 EXEC/PANEL 乱数準備、実 EXEC slot、EXEC close より後に受理された purpose=0 release certificate、その slot の新 Original。使われない基礎 PANEL certificate を post-Original の G14/GateC 独立乱数に代用しません。
5. 固定 candidate set、異なる operator/control group の G14/GateC、独立した post-Original 乱数、実 native replay approval。dualApproval.operators は [miner,G14,GateC] の実 native 順序です。
6. 認証 supply/opening から native clock で21,600,000msの公開窓、ClosedVerified、未決 payload/Court pins なし、実 native Final と正の certified Work、実 fee finalization。Final が公開窓より先に存在しても、それだけで Court の完了を推定しません。
7. 先行 Claim の retainedSourceConfirmation が、この後継 Work を実際に数えていること。元 Final/ownWork/ownCertificate、正の issuance、一度限りの monetary 消費検査、重複しない Work/Attempt、weight 合計、EXEC anchor depth、actual issuance/source parent を照合します。ownCertification と confirmation row は共通の意味 field で比較し、後者だけにある acceptedDaa を混同しません。
8. Job、owner work-facts、ROLE/key、lease、preparation、Ready、EXEC、乱数、replay、供給、Court、Final、fees、issuance、全確認 Work の original/accepted block を列挙します。各 block が4台の現在選択枝に残り、同一 header/受理 DAA/blue であることを前後で確認します。
9. 全イベントより後の実 checked view の block を共通 checkpoint に選び、4台の同じブロックの native opening と innerRoot を比較します。retained confirmation の source parent にも同じ検査を行います。state.state_root / parent_inner_root に対応する innerRoot を使い、別種の committedRoot と同一視しません。
10. plannedRestarts が非空なら、記載された全 action が実 receipt と一致して同じ4台で観測済みであり、各 action の後に native worker の新規受理があること。空配列なら開始後の再起動は認めません。

キャッシュした view は候補発見だけに使い、最終証明は全 subject を4台から新たに取得します。証明の各 view の live tip は進んで構いません。同じ selected block で異なる root/clock、immutable accepted ID の不一致、選択枝から失われたイベント、import epoch の変更は拒否・再観測の理由になります。

旧 P2、旧 profile、local journal だけ、mempool/RPC 送信成功だけ、暫定 Final だけ、zero issuance/期限切れ disposition は正の後続確認 Work の合格に数えません。Job の初期 rewardReservation と EXEC へ移管された phase.reservation は別 ID、originalFeePaid は boolean でなく実 receipt Hash64 として扱います。

## 「無人」の証明範囲

manualJobSubmissionsByObserver、clockWrites、permitWrites、nodeOperations、keyReads、signingOperations は0です。通常 worker の公開 signed journal と実 accepted packet は厳密に対応させます。

ただし、別プログラムが同じ署名 packet を送信した、別の書き手が journal にアクセスしたという可能性を、読み取り observer 単体で普遍的に排除することはできません。summary の externalInterventionExcluded は常に false とし、通常 worker の無人運転全体はこの native 証跡と主担当の controller/運転操作記録を組み合わせて判定します。journal の存在を native 受理へ昇格することはありません。

600秒は採掘開始周期です。毎周期の自然当選・Final や、壁時計での6時間・24時間・7日をこの判定から主張しません。Court の経過は認証 native clock で測ります。

## 結果と保存

| status | 終了コード | 意味 |
| --- | --- | --- |
| PREFLIGHT_PASSED | 0 | 観測前提のみ確認。世代越え合格ではない |
| NATIVE_SUCCESSOR_ACCEPTANCE_PASSED | 0 | 上記 native 結合を同じ4台で実観測 |
| INCOMPLETE | 3 | 時間/round 上限までに完全な証拠が揃わなかった |
| REFUSED | 2 | pin/schema/authority/同一性/保存境界などの不一致 |
| STOPPED | 130 | 中断。合格を推定しない |

observations.jsonl は前 record の SHA256 を束ね、各 append を fsync します。summary.json に最終 chain hash と結合した ID を保存します。空き容量、ファイル数、public journal bytes、RPC frame/回数、lease/cycle/Claim 数、restart 数を制限し、途中までの証拠や保存失敗を成功扱いしません。public journal 本体と秘密鍵は証跡へ出力しません。

## fixture 試験

~~~sh
python3 -B /Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/pending-autonomous-acceptance/revision4-restart-provenance/proposed/test_observe_successor_four.py
~~~

試験件数、結果、log hash は revision4 の python-fixtures.result.json に記録します。既存47件を保持し、明示 restart なし・未実施・receipt 未完成・異なる review/start/P2P・receipt 再利用・同 bytes inode 置換・public duty policy/journal 追跡・再開後の native 受理不足を加えた68件です。再起動実績と新受理を最終 acceptance_round で結ぶ正常系も試験します。毎 read で全 live head が進む正常系、共通 innerRoot 不一致、実 block にない journal packet、isSynced=false、operators の順序、EXEC certificate の逆順、用途の異なる鍵指紋、期限前 Court、自己確認、重複 Work、旧 schema、未確認 monetary 消費、actual acceptance point 欠落の既存試験も維持しています。

fixture は署名、モデル推論、native state の実受理を作りません。この成果物の作成では実 RPC、ノード起動停止、DB/鍵/journal 更新、Cargo 実行を行っていません。
