# 同じ4台の新統合binary / Minimal初期採択 — prepare・review・execute

対象は `mac-devnet-short-court-rolling-three/node-{1..4}`、JSON RPC 38120〜38123。これは外部候補と実行契約であり、採択済みdescriptor・運転許可・worker authorityではない。調査時source HEADは `a7107e62904164e50fddf61761227d8acf54e89e`、check08は別rootが実行中。Rust source、HEAD、index、PLANS、Cargo、実DB、ノード、時計、permit、鍵、署名は本担当では操作していない。

## 1. 既存資材の再利用と不足

| 既存資材 | 再利用できること | そのまま新Minimalに使えない理由 |
|---|---|---|
| switch_held5565_candidate_metadata_v2 / switch_held5565_from_freshness_v3 | exact file refs、実launcher/process照合、4台same stateの前後比較、既存clock/origin/protected input保持 | held5565、旧clock SHA、owner fixture、旧integration checkoutを固定。candidate/source pinを差し替えて既存PASSへ昇格させない |
| restart_same_claim_cohort_freshness_v3.current_context | 実operation→review→prior contextの履歴検証 | same-profile/binary不変。初期は実owner-recovery operationと3子以上の回帰を要求。新binary変更は別adapterが必要 |
| activate_same_claim_capacity_freshness_v3 | exact native first child＋proof child、kernel-aux-v32のparent-state preimage/root検証 | MSKGC2Q1容量descriptor、同一binary/base profile、--gc2-capacity追加だけを許す。Minimal JSON descriptorに読み替えない |
| render_capacity_ten_trials_sixteen_v2 | public native offline command/exit/stdoutの証拠形式、4台profile比較 | capacity専用prospective RPCを使う。Minimal専用adoption-review RPCは現sourceで未確認 |
| 新node --print-paid-devnet-genesis | 実parserによる完全Minimal入力検証、前後params/schedule、activationId/profileId | actual selected-parent/rootのnative採択証拠ではない |
| native_startup_v1 / probe_marker | cold native state・accepted header・import epochを読んだopaque witness後だけmetadata移行 | caller JSONでwitnessを作れない。外部helperがmarker/intentを手書きすることはできない |

限定した公開receipt探索では、SETTLE直下1段のcurrent-context.jsonとtransition.jsonは0件。operation.jsonは `old4a-freshness-operation-01/operation.json` の `held5565-old-freshness-operation-v1` PASSだけを確認した。実owner-recovery/current-contextを準備文書から捏造しない。別の実receiptがある場合はrootがexact path/SHAを指定する。

## 2. 未確定入力 — 値を選ばない

- check08完了後のexact candidate / nodeBinary / cliBinary / gate receipt。source qualificationは同じbinary SHAとfull commitを結ぶ公開wrapper `same-four-minimal-source-qualification-v1` とする。statusを先にPASSにしない。
- actual prior operationとlauncher、現在の4台topology、変更前metadata、保持するbase P2 manifestと任意の既採択capacity。新descriptorのprior params/schedule/identityは実predecessorに一致させる。
- 完全な `IsolatedMinimalActivationV1`。未採択比較案のactivationReady=falseをそのまま採択値にしない。profile/schedule/Court/review/economics/meter/target・料金・容量・actorは本担当では決めない。詳細なフィールド一覧は既存 `pending-minimal-runtime-preflight/MINIMAL_RUNTIME_PREFLIGHT.ja.md` にある。
- actual adoption_anchor(block/blue/daa/native state root)、native next-templateで確認したactivation boundary、排他的beforeBlue/beforeDaaと有限maxWallSeconds、その根拠。
- 変換前の即時衝突review。4台current mempool、実launcher由来local packet、今履行が必要な既存publicationと初期2 empty edgesが衝突しないこと。保持中Court・将来供給・未成熟P2 Claimをゼロにする新条件は加えない。
- 同一clock origin/genesisとprofile.origin_ms、既存DB/journalのdirectory identity、キー/journalの公開inventory receipt、native再開後の4つのmarker intent/endpoint公開copy、actual process/launcher receipt。

入力不足・即時衝突時は変換前HOLD。pool/journalをclearしたり、workerを抑止してemptyを作らない。旧義務を正規経路で処理した後、actual parent/descriptor/preflightを取り直す。元予約/pin/stockはnativeで保持したまま、native adoption predicatesと容量評価を通す。

## 3. prepare

1. rootの固定source/build gateが終わるまで新binary実行を待つ。資格証拠、旧operation/launch/topology、base manifest、origin、保持対象をexact refsで固定。
2. rootが明示的に採用する完全なdescriptorを生成。descriptor JSONはversion1、未知field拒否、MAX_BYTES=65536。network/genesis/base profile・prior fingerprints・native parent・activation boundaryを根拠と結ぶ。genesis public T12は禁止、初回native cycle/schedule追加だけを認める既存native条件を維持。
3. 新binaryの純設定printを前後2回行う。commandは同じactual paid manifest/release profile/base capability/任意既存capacityを使い、後者だけ `--minimal-gc2-activation ABSOLUTE_JSON SHA256` を追加する。bootstrap-source auditを純printへ混ぜてDB等を読ませない。
4. 4台topologyAfterはtopologyBeforeから同じdescriptor引数と明示 `--archival` の追加だけ。DB/appdir/ports/bootstrap・既存worker設定を差し替えない。新resident workerの有限authorityは採択後のactual source anchorから後工程で準備する。
5. rootがpublic preflight receiptを作る。schema `same-four-minimal-migration-preflight-v1` のparent/metadata、4台pool、immediateConflicts、nativeEvidence、publicationReviewを固定する。publication reviewはactual priorLaunchのnodeEnvironmentsとlocalPacketPathsを照合する。未知のpublication状態を空扱いにしない。

## 4. review

候補 `minimal_activation_context_v1.py review --plan PLAN --plan-sha256 SHA --out NEW_REVIEW_JSON` はpublic filesだけを読み、新しいreview JSONだけを書き出す。descriptorと前後native printを照合し、old helper/source/operationは書換えない。実行用planのrequired fieldsは候補のPLAN_KEYSが唯一の定義。未確定値を埋めた実行planは納品していない。

reviewは新binaryと旧stateの互換性の実証ではない。再開はnative probe-marker preflight→cold native state/history/UTXO validation→NativeStartupWitnessV1→metadata intent commitの既存順序で行う。native metadata conversionの前に即時衝突がないことを再確認する。

## 5. execute — root専用の実操作

1. source/build gateの完了と現head、選択親、public preflight、origin、process ownershipを再確認。既存native validation lockとfleet lockを保持する。check08と同じnative target lockなので稼働中buildと競合させない。
2. rootが認証済み4台を同じDB/appdirで新binary＋exact Minimal引数へ再開。現候補はprocess stop/startやDB操作を行わない。nativeがmetadata移行を行い、4台のactual new process mapping、protected inputs、公開marker intent/endpointをrootが記録する。
3. `capture-restart` はread-only4RPCで新configured activationと未採択native state、exact anchor/root、metadata、sync、空poolを確認し、`same-four-minimal-activation-step-v1` を作る。これはruntime contextではない。children=2、普通emptyのみ、local paid packet不可、workerRuntime=null、readyForResidentMining=false。
4. 時計担当の版別controllerがload_activation_step(ref)を呼び、既存clockアルゴリズム/普通permitで2子だけ進める。各辺前にactual next template、全pool、current local packetと即時publicationを確認。値を手動でclockへ書込まず、header/DAAをoverrideしない。各辺後に `verify_activation_edge(step_ref, {block: actualHash}, index)` を呼ぶ。
5. index1 hookは固定4RPCからaccepted direct first child、native configured/adopted activation一致、旧anchorのparent-state proofを検証する。index2 hookはexact二子suffixとsecond headerがcommitするfirst poststateを検証し、そのaux row `gc2/isolated-minimal-activation/v1` のBorsh bytesをSHA3-512(domain || bytes)してnative offline activationIdと一致させる。既存capacity helperのproof_rowsを無変更で再利用する。
6. `mint-context` はrootの実operation receiptとindex1 receiptを検査し、index2を再びlive4RPCで取得してからadoption-only contextをcreate-newする。contextを手書きしてPASSへ昇格させない。

unexpected body・prefix drift・marker部分移行などがあれば実stateを保全してHOLD。native guard通過を偽装しない。immutable Minimal intent生成後は旧configへの自動rollback不可。nativeが認める同一descriptorのcrash-recovery endpointsだけを使う。

## 6. 公開API / controller分界

- `load_activation_step(ref)` → exact review+restart captureを再検証。controllerInputsにinitialParent、metadataAfter、nodeBinary/topology refs、clockLineage(origin/runRoot)、既存2lock、exclusive bounds、maxWallSeconds、allowedChildren=2、allowLocalPaidPacket=false、actual localPacketPathsを返す。
- `verify_activation_edge(step_ref, {'block': hash}, index)` → indexは1か2。controllerが既存2lockを保持した状態で呼ぶread-only RPC hook。入力hashは照合対象でありauthorityではない。
- `load_context(ref)` → `same-four-minimal-runtime-context-v1` の全receipt lineageを検証。常にworkerRuntime=null、readyForResidentMining=false。

有限worker authority/publication設定は実post-adoption anchorが必要であり、初期contextに推測で入れない。rootの後工程で公開installation receipt（source anchor、native finite-authority inspect、通常worker config、producerのpublication configurationId/packet path、4台binding）を別後継contextへ結ぶ必要がある。初期adapterは未認証ready分岐を持たない。通常controllerのworker-ready受付はこの後継validatorが実装・検証されるまでHOLD。

## 7. 根拠と確認の限界

source-api-pins.jsonに実読取source/helperのSHAを記録した。主な根拠は minimal_activation_v1.rs のexact predecessor/adoption条件、probe_marker.rs のimmutable migration intent、native_startup_v1.rs のopaque native witness、resident_observation.rs のactual selected poststate、既存capacity helperのfirst/proof-child検証。新候補を実nodeへ接続していない。構文/純粋な拒否境界だけを確認し、live採択、process切替、worker連続採掘の成功は主張しない。
