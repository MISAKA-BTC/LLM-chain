# 同じ隔離4台 — 有限 native clock / permit controller

## 状態と範囲

この候補は既存の private historical clock、通常 heartbeat miner、native worker を接続する外部controllerです。候補の作成・構文検査・synthetic public fixtureによるPython検査だけを実施しています。実ノード、実clock、実permit、nonce helper、鍵、funding、Cargoは操作していません。実データの preparation / execution / 世代越え成功証跡は含みません。実運転は統合rootが所有します。

PALW source、既存SETTLE helper、元clock parserは変更しません。Job、lease、ROLE、鍵、乱数、certificate、Workの内容や署名をcontrollerが作る処理はありません。読み取り時source HEADは 5b1a53df482a03b225b1490e205d0b046f44edeb。source-evidence-v1.json にpublic source/helperのSHA256を保存しました。実source qualificationや既知native regressionの判定は、統合rootの別の実receiptを必要とします。

## 既存経路の不足と対応

| 箇所 | 根拠と対応 |
| --- | --- |
| advance_same_claim_workers.py | epoch 5、blue 5750より前、purpose ordinals 0/1、exact 61 fee points、3～16 childrenという旧契約。後続ROLEへは延長せず、別の明示context / finite planへ結ぶ。旧guardは削らない。 |
| advance_same_claim_current.py | 新resident local publicationの許可を持たない。native heartbeatは通常permitではlocal packetを採用しない。 |
| restart_same_claim_cohort.py | 旧binary / topology / profileのreopen、fee reload、従来4鍵bindingが対象。新Minimalの根拠に旧identityを流用しない。 |
| activate_same_claim_capacity.py | 旧capacity採択の契約。新Minimalはnative startupとfirst child / proof childの実証跡に結ぶ。 |
| resident_miningのpublic envelope | current parentのversion 2 packetだけ、既存requireLocalPaidPacketへ振り分ける。staleならordinary edgeで通常workerの再準備を待つ。 |
| 初代lease | fullreadyより先に通常holderがleaseをmempoolへ送る。実finite authority/通常worker配備を検証したordinary-only lease-setupで進め、accepted lease後にfullreadyを作る。 |
| canonical admission初期設定 | native CLIが作った特定local paid packetを必要とする。exact packet/refに限定したcanonical-setupを設ける。 |
| clock ACK | 旧固定ログをoffset 0から読むと現在の4プロセスを証明できない。actual launch由来log path / inode / 開始offset / clock行fence / PID lstartに元parserを結ぶ。 |

通常lease送信は funding.rs の funded_fast_lease / funded、palw_tb1_holder.rs の Worker::Successor → publish_funded → submit_rpc_transaction(Orphan::Forbidden) が担当します。controllerはこの通常transportに時計と普通のpermitを提供します。

## ファイル

- controller_preparation_v1.py: public refs / context reader / finite boundsを検証し、未実行preparationを作る。
- resident_permit_v1.py: current-parent resident envelopeのroutingと、初期設定時のcurrent local packet衝突検査。
- runtime_clock_ack_v1.py: 変更していないClockAcknowledgements parserを現在4プロセスの実logへ結ぶ。
- pace_minimal_resident_v1.py: 実current runtimeを再確認し、共有locksを保持して有限clock / permit操作をする。
- test_controller_pure_v1.py: synthetic fixtureによる境界、所有permit cleanup、旧ACK拒否の検査。
- input-requirementsの最新JSON: 実入力の必要証跡。金額、鍵、parent、DAA、authority IDの仮値は含まない。

## 認証済み入力ごとの許可

| mode | reader API | 許可 |
| --- | --- | --- |
| activation | load_activation_step、verify_activation_runtime、verify_activation_edge | 明示した2つのordinary empty selected children。local paid packet不可。各子の直後に4RPC native proofを通す。 |
| lease-setup | load_lease_setup_controller、verify_controller_runtime | setupOnly=true、readyForResidentMining=false、workerRuntime=null、実setupRuntime ref。通常mempoolを通し、local packetは不可。 |
| canonical-setup | load_canonical_setup_controller、verify_controller_runtime | setupOnly=true、ready=false、workerRuntime=null。native preparationのexact packetだけをinitial parentで許可し、後続edgesはordinary。 |
| resident | load_resident_controller、verify_controller_runtime | ready=trueと実workerRuntime receipt。指定single sourceの実publisher/authority/environmentに合うcurrent version 2 packetだけlocal許可。 |

初期adoption/reopen contextのworkerRuntime=null / ready=falseでは、resident preparationはBLOCKED_PENDING_AUTHENTICATED_WORKER_RUNTIMEです。readyの手書きや初期contextの流用では通りません。phase間の自動昇格、authority更新、JobTemplate設置、lease/Job投入は行いません。

activationの新runtime ownerは元nativeStepとactual runtime operation/launchを結んだwrapper inputを使います。edge hookのproof.stepは元nativeStepのまま保存し、最終context ownerがwrapperとの対応を検証します。

canonical native commandは mining prepare-mad2-model-proposal --pinned-block P --candidate C --request R --output-packet Q。native common_admission_update / ModelAdmissionPacketTermsV1.check_groupを通した3carriersの実準備receiptが必要です。独立packet-inspect CLIがあるとは仮定しません。canonicalPacket.nativeInspectionはこのnative preparation receiptを指します。readerはstdout.pointとQ.source_parent、Q.pinned_block=P、Q.model_admission、transactions、実producer env、採択profile、有限deadline/fee scopeを照合します。

canonicalPacket projectionは {packet:{path,sha256},nativeInspection:{path,sha256},miningParent:initialParent.block}。pacerは全期間Qのexact SHAを確認し、initial parentだけrequireLocalPaidPacket、次parent以降はordinaryです。child数はsource根拠のある実finite planが決めます。openingの観測はBFT YES/admitted modelを保証せず、fullreadyには後段の実native receiptが必要です。

## 必須projectionと実権限

共通controllerInputsは initialParent {block,blue,daa}、metadataAfter {genesis,params,schedule}、nodeBinary ref、same-four topology ref、clockLineage {origin ref,runRoot}、既存shared lock paths、beforeBlue、beforeDaa、maxWallSeconds、allowedChildren、allowLocalPaidPacket、実localPacketPaths、clockAcknowledgementsを持ちます。

genesis/block/profile/configurationIdはnonzero 128 hex、params/scheduleはnonzero 64 hexです。native edge budgetは1～4096、wall budgetは30～7200秒。実値は資格確認済みplanから取得し自動で広げません。各次templateを4台から取得し、1 selected child、blue/DAAのexclusive境界を再確認します。既存4 seats / RPC ports 38120～38123 / seat 1の単一heartbeat producerを維持します。

resident publisherは {packetPath,journalRoot,configurationId,profile,settings ref,installationReceipt ref,authorityInspections refs}。installationReceiptはworkerRuntimeと同一でなければなりません。全ノードへ同じ設定を複製する要求はありません。指定single sourceのJobSource / Original / publicationを実producerへ結び、他3台のdistinct ROLE / lease / review worker authorityは通常transportを維持します。別local publication pathを無断で落としてreadyにしません。

common-feesのlogical purpose token resident-mining-group-v2.packet と、publication settings.packetNameの実 .json ファイル名は別です。tokenをそのまま実packetPathにしません。

clockAcknowledgementsは {launchReceipt ref,nodes:[4 rows]}。各rowはseat、pid、logPath、device、inode、startOffset、processStart、nativeStartupFence {offsetEnd,lineSha256,kind}。fenceは改行を含むraw native clock-start、またはobserved>=requestedの完全なclock-ack行のSHA256です。新executorのexclusive logはstartOffset=0です。開始offsetを推測せず、旧process部分を読みません。

開始時runtime verifierは same-four-minimal-running-runtime-verification-v1 / status PASS / nodeOperations 0を返し、runtimeOperation / launchReceipt / processProof refsと、完全一致するclockAcknowledgementsを提供します。actual executable、4process/listener、argv/cwd/public envの再確認はnative runtime ownerが行います。pacerも各clock command前後にtargeted /bin/psのPID/lstartとlog device/inode/sizeを確認します。processStartはLC_ALL=C、host timezone、連続空白を正規化した値で比較します。

## 時計、packet、停止

元pace_to.pyの式を保持します。命令候補は min(native slot opensMs+1, last+120000, origin+(host stamp-origin)*100)。さらに明示rate（0より大きく100以下）のwall進行上限と、現在4プロセス全てのACKが必要です。origin.jsonを再作成せず、native params/scheduleを変えません。600秒の仕事開始周期や6時間のCourt規則をcontrollerの別定数で置換しません。各周期の自然当選やFinal成立は保証しません。

permitのdaaはnative virtual DAA、packetの期限判定は実native次templateのDAAに結びます。同parent中も再読しordinaryからrequiredへ昇格できます。旧pace_to.pyを別processで起動せず、単一writerを保持します。stale/期限切れの既知resident packetは保持し、ordinary edgeで通常workerの次parent準備を待ちます。identity不一致、未知・不正envelopeはHOLDです。native stage/fee/signature/funding/合意受理はRust native preflightが決めます。

native/fleet/paceの既存3locksを取得します。開始時foreign permit / floor-parentがあればHOLD。自分のpermit候補bytesをatomic rename前に記録し、rename直後interruptでも所有bytesだけ退避します。違うpermitは削除しません。clock、pool、journalのrestore/clearやautomatic rollbackはありません。SIGINT/SIGTERM/有限wall timeoutはfinally cleanupへ入ります。SIGKILL/OS停止/電源断でfinallyは動かないため、再開時は残ったpermitと所有証跡を統合ownerが照合します。

activationのempty条件は現在pool、当該parentで有効なlocal packet、この2edgeに必要なpublicationとの衝突だけです。旧Court、将来供給、未成熟P2Claimが全て0という条件は追加しません。変換前衝突は旧義務を正規処理してactual parent/descriptorを採り直し、変換後unexpected bodyはHOLDします。worker抑止やpool/journal clearでemptyを作りません。

native heartbeatの既存CPU nonce探索を維持します。node/nonce helperの開始停止は行いません。外部nonce helperを使う場合は統合ownerの別owned-helper receiptが必要です。

## 実行command

/opt/homebrew/bin/python3.14を明示してください。このMacのPATH上のpython3は3.9.6でした。最初のsynthetic test attemptはfile_digest未対応で7ERRORとなりpure-tests-v1に残しています。3.14の再検査はPASS。helperはPython3.11以上、非optimized実行を要求します。

synthetic検査のみのcommand:

~~~sh
/opt/homebrew/bin/python3.14 -B /Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/pending-autonomous-runtime-controller/test_controller_pure_v1.py
~~~

下のRDC_INPUT_PATH / RDC_INPUT_SHA / RDC_READER_PATH / RDC_READER_SHA / RDC_RATEには統合ownerが実review済みreceiptから得た値を事前に設定します。未設定ならshellが停止します。仮値を埋めません。readerは利用modeの最新検証済みmodule refです。

~~~sh
set -eu
RDC_CONTROLLER_DIR='/Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/pending-autonomous-runtime-controller'
/opt/homebrew/bin/python3.14 -B "$RDC_CONTROLLER_DIR/controller_preparation_v1.py" \
  --mode activation \
  --input "$RDC_INPUT_PATH" "$RDC_INPUT_SHA" \
  --context-reader "$RDC_READER_PATH" "$RDC_READER_SHA" \
  --rate "$RDC_RATE" \
  --out "$RDC_CONTROLLER_DIR/prepared-activation-01.json"
~~~

これはpublic inputを検証してPREPARED_NOT_EXECUTEDを作るだけです。印字されたoutput.sha256をRDC_PREPARED_SHAに設定して初めて次を実行します。BLOCKED receiptは実行できません。新規output pathを要求し既存証跡を上書きしません。

~~~sh
/opt/homebrew/bin/python3.14 -B "$RDC_CONTROLLER_DIR/pace_minimal_resident_v1.py" execute \
  --prepared "$RDC_CONTROLLER_DIR/prepared-activation-01.json" "$RDC_PREPARED_SHA" \
  --out "$RDC_CONTROLLER_DIR/run-activation-01"
~~~

lease-setup / canonical-setup / residentはmodeと認証済みinput/reader/output名を変えて同じ2段階で行います。次の有限窓へ進む場合も、実current parentと残存authority scopeに基づく新review済みinputが必要です。

## 出力と完了判定

operation.jsonはsame-four-minimal-finite-controller-operation-v1。成功statusはPASS_FINITE_NATIVE_EDGES、失敗/境界/入力変化はHOLD。prepared ref、実runtime verification、各edgeのnative observationと4台同一body、route、current process clock ACK、元origin、clock前後、所有permit退避を保存します。失敗時もcapturedEdgesとerrorが残ります。

activation-proof-1/2.jsonにはnative hook返値をそのまま保存し、edge-NNNN.jsonのactivationProofから参照します。統合runtime ownerがactual launch / wrapper / nativeStep / operationへ結合してadoption contextを作ります。

finite edges成功は、世代越え採掘・確認Work受理の成功とは別です。同じ4台の通常worker由来のROLE、鍵binding、EXEC/PANEL乱数、次Job、採掘、確認Workが実際に通ったことはnative observer / selected acceptance / 後続確認Workの実証跡で判定します。operation.nativeJobWorkAcceptanceは常にNOT_INFERREDです。
