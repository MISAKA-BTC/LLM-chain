# Gen5 以後の通常 ROLE／KEY06／HCR／CHO と fee 再読込

この手順は **root が実行するコマンド**。本書の作成では native CLI・RPC・署名・送金・clock・process を一切実行していない。実 owner-recovery 3 children、必要な通常置換、初回61 physical fee の actual receipt が出てから使う。過去の Gen5 署名期限を伸ばさない。

## 1. 固定する helper と実入力

`E=/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`。

| helper | SHA256 |
|---|---|
| restart_same_claim_cohort_locks_v6.py | 522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86 |
| prepare_native_worker_scope_future_v2.py | 138bff702b45c78bf8b8f684181b98da8bfccc6bcca858acfaff60528d341236 |
| advance_same_claim_workers_future_v2.py | 08c34b74caf8fa35d91c2d05c94dc83b9fd619c194eb2fee849aff0bc146f178 |
| prepare_future_empty_plan_v1.py | 8ddb2c7a617f4650b666c57bfb8288cbb8096f128cdab0fc1b6b883852156773 |
| ordinary_fee_coordinator_future_v1.py | e5e2acfeb22f87fe53e617ba70fdc73b4e9c24a9c0acf76357967d7e802a7dc9 |
| prepare_future_cohort_config_v1.py | 50bea537b5cf5f2b1387c1e3cfa6dbcfb02a7b68b489e8e8282607a566ed81d0 |
| prepare_key06_tail_funding_v1.py | e19c3a7f04dd422f52601d29fb3d908368cec030a01f2da2e611bfa674c5e809 |

`RT` は最新の actual current-context.json、`CFG` は同じ runtime を指す実 CohortContext。初回だけ RT は owner-recovery operation.json になり得る。KEY bind／reload／capacity のたびに descendant context に更新する。通常 pacing は context を追加しない。設定の run、初回 target、実 receipt を置換しない。

```bash
E=/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210
PY=/opt/homebrew/bin/python3
h() { "$PY" -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$1"; }
RH="$E/restart_same_claim_cohort_locks_v6.py"
RHS=522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86
FS="$E/prepare_native_worker_scope_future_v2.py"
FSH=138bff702b45c78bf8b8f684181b98da8bfccc6bcca858acfaff60528d341236
FP="$E/advance_same_claim_workers_future_v2.py"
FPH=08c34b74caf8fa35d91c2d05c94dc83b9fd619c194eb2fee849aff0bc146f178
test -f "$RT"
test -f "$CFG"
"$PY" -B "$E/same_claim_cohorts.py" --config "$CFG" review > "$E/future-cohort-review-01.reply.json"
```

review の `review.path` 内が実 calendar。Gen5 の記録値は ROLE preparation blue5750、close blue5908、release DAA2957、HCR開始2978、deadline2989だが、コマンドの入力は毎回 **実 calendar** から取る。

## 2. 空の通常辺／native worker 辺を有限に進める

次の4コマンドを1単位として使う。`TAG` は未使用名、`BB/BD` は実 review に基づく exclusive bound、`MIN/MAX` は1〜256。`MAX` は source.blue + MAX < BB。DAA目標が必要なときだけ `--stop-at-daa 実目標` を plan 作成に足す。現在DAA < 目標 < BD が必要。

```bash
"$PY" -B "$FS" --runtime-context "$RT" --runtime-context-sha256 "$(h "$RT")" --cohort-config "$CFG" --before-blue "$BB" --before-daa "$BD" --out "$E/$TAG-scope"
S="$E/$TAG-scope/worker-scope.json"
"$PY" -B "$E/prepare_future_empty_plan_v1.py" --worker-scope "$S" --worker-scope-sha256 "$(h "$S")" --purpose "$PURPOSE" --minimum-children "$MIN" --maximum-children "$MAX" --out "$E/$TAG-plan.json"
"$PY" -B "$FP" review --plan "$E/$TAG-plan.json" --plan-sha256 "$(h "$E/$TAG-plan.json")" --out "$E/$TAG-review"
"$PY" -B "$FP" execute --plan "$E/$TAG-plan.json" --plan-sha256 "$(h "$E/$TAG-plan.json")" --review "$E/$TAG-review/review.json" --review-sha256 "$(h "$E/$TAG-review/review.json")" --out "$E/$TAG-operation"
```

実 operation が PASS、completedRequestedTarget／proofTailComplete／permitAbsent／floorParentAbsent がすべて true のときだけ次へ進む。空targetでも native worker fee は exact61 scope の範囲で処理する。未知carrier、ROLE close欠落、原期限、4台不一致で停止する。HELD_INCOMPLETEを署名や送信の再試行理由にしない。

**ROLEまで:** 実 role.close+2 をblue目標、BB=role.close+3、BD=role.deadline とする。残りが256超なら MIN224/MAX256の1単位で区切り、実 held parent を読み直す。残り256以下では MIN=MAX=残り。exact close の辺には native role-freeze carrier が必須で、最後の2辺は受理／header proof。完了 receipt の nativeDutyEffects で実 freeze を確認する。

**ROLE publication:** 原 subwindows は release+[0,3) freeze、[3,11) batch、[11,21) ROLE reference、[21,deadline-release) HCR。actual next DAA と native templateだけで進める。ROLE reference の受理+2 proof後、cohort review に selectedSuccessor が現れた時点で止め、先にKEY06を用意する。例えば未到達なら実 release+12 をDAA目標、BD=release+21、BB=実source.blue+257の有限目標にできる。これは速度予測ではなく、実templateの上限。選択がまだ無い場合は同じ原window内の短い追加reviewだけを行う。

## 3. 61 leaf と別の4 KEY06 fee grants

`PHYS` は初回または後続61件が完全に受理された physical receipt。4 unassignedPoolChangesを使う。61 leafから流用しない。

```bash
"$PY" -B "$E/prepare_key06_tail_funding_v1.py" --cohort-config "$CFG" --physical "$PHYS" --physical-sha256 "$(h "$PHYS")" --out "$E/$TAG-key06-funding"
"$PY" -B "$E/same_claim_role_preparation.py" prepare-key06 --config "$CFG" --funding "$E/$TAG-key06-funding/funding.json" > "$E/$TAG-key06-prepare.reply.json"
```

replyの `commands` が実 command manifest。index0〜7はseatごとのproof/ownerペア。**この8件の作成とindex8〜11の4送信の間にselected edgeを挟まない。** 各 `run-key06` は1件ずつ root が実行し、保存receiptを確認する。

```bash
"$PY" -B "$E/same_claim_cohorts.py" --config "$CFG" run-key06 --commands "$KEYCOMMANDS" --index "$INDEX" --execute
```

送信済み4 carrier のtxid／正確なfee／signed packet／同じparentのnative quoteから、rootが future financial plan を作る。schemaは `same-claim-native-worker-future-advance-plan-v1`、minimumChildren3／children16／stopAtSuccessor:true。4 ordinary intentsのnative受理・proofをfuture pacerで確認する。prepared grantだけからtxidを作らない。続くcohort reviewで4 seatのKEY06+consentが実selectedになったことを確認する。

## 4. HCR受理 → successorの61 fee append → predecessor再読込

native workerが原HCR window内に作ったHCRをfuture controllerで受理し、2 proofを保持する。actual selected HCR edgeがあれば、それをfee packet authorityの根拠にする。保存certificateのnative previewを使う場合も実署名bytesと実parentが必須。

初回 cohort6 の `FEEPLAN` には元の ordinary_fee_coordinator.py を使う。新しい future planには future版を使う。ここでの bind は送金しない。

```bash
FC="$E/ordinary_fee_coordinator.py" # 初回plan。future planなら ordinary_fee_coordinator_future_v1.py
"$PY" -B "$FC" --cohort-config "$CFG" bind-cohort --plan "$FEEPLAN" --plan-sha256 "$(h "$FEEPLAN")" --physical "$PHYS" --physical-sha256 "$(h "$PHYS")" --out "$E/$TAG-successor-funding.json"
"$PY" -B "$E/same_claim_cohorts.py" --config "$CFG" stage-common-fees --funding "$E/$TAG-successor-funding.json" > "$E/$TAG-fee-stage.reply.json"
```

stage replyの `review.path` がfeeStage。原4 fee planのprefixをそのまま保持する。Gen5をheldでreloadするplanは `runtimeReview:null`。cohort6以後をreloadするときは、**現cohort**のprepare-runtime receiptをruntimeReviewに指定する。future runtimeの空inbox／absent heartbeat path条件もnative ownerが検査する。

runtime planは実stageから生成する。Gen5なら `RR=-`、cohort6以後なら `RR` に同じheld sourceの実prepare-runtime receiptを指定する。`STAGE` はstage replyのreview.path、`RP` と operationDirectory は未使用名。

```bash
"$PY" - "$RT" "$STAGE" "$RR" "$RELOAD_OPERATION_DIRECTORY" "$RP" <<'PY'
import hashlib,json,pathlib,sys
def ref(p):
 p=pathlib.Path(p).resolve(strict=True)
 return {"path":str(p),"sha256":hashlib.sha256(p.read_bytes()).hexdigest()}
rt,stage,rr,out,plan=sys.argv[1:];s=json.load(open(stage))
assert s["schema"]=="same-claim-cohort-worker-stage-v1"
cal=s["cohortProvenance"]["currentCalendar"];source=s["source"]
r=None if rr=="-" else ref(rr)
assert (cal["epoch"]==5 and r is None) or (cal["epoch"]>=6 and r is not None)
if r is not None: assert json.load(open(r["path"]))["source"]==source
p={"schema":"same-claim-runtime-context-plan-v1","operation":"reload-fees","context":ref(rt),
"parent":{k:source[k] for k in ("block","blue","daa")},"operationDirectory":out,
"keyReceipt":None,"keyPlan":None,"feeStage":ref(stage),"runtimeReview":r,
"boundsEvidence":[ref(stage)]+([r] if r else []),"beforeBlue":s["firstPreparationBlue"],
"beforeDaa":cal["rounds"][2]["deadlineExclusiveDaa"],"maxReopenSeconds":600}
with open(plan,"x") as f:json.dump(p,f,indent=2);f.write("\n")
PY
```

native ownerがactual KEY06/HCR provenanceを再検査してからのみrestartする。

```bash
"$PY" -B "$RH" review --plan "$RP" --plan-sha256 "$(h "$RP")" --out "$E/$TAG-reload-review"
"$PY" -B "$RH" execute --plan "$RP" --plan-sha256 "$(h "$RP")" --review "$E/$TAG-reload-review/review.json" --review-sha256 "$(h "$E/$TAG-reload-review/review.json")" --out "$RELOAD_OPERATION_DIRECTORY"
RT="$RELOAD_OPERATION_DIRECTORY/current-context.json"
OLD_CFG="$CFG"
CFG="$E/$TAG-after-reload-config.json"
"$PY" -B "$E/prepare_future_cohort_config_v1.py" --runtime-context "$RT" --runtime-context-sha256 "$(h "$RT")" --runtime-helper-sha256 "$RHS" --previous-config "$OLD_CFG" --out "$CFG" --receipt "$E/$TAG-after-reload-config.preparation.json"
```

## 5. CHO +2 proof → 実future launcher

fresh future scopeで、accepted HCR openingの firstVssStartBlue／firstReleaseFromDaa をexclusive boundsにする。CHO自身と2 proof childrenがどれもfirstVSSより前に入らなければ、controllerは新liabilityを装って進めない。CHOは原old duty end／serviceFrom以後、原serviceUntil以内のnative windowだけ。CHO+2でそのscopeを必ず止める。

actual successorProofには新calendar／certified opening／committed parent-state proofが入る。そこで61 routesが新assignmentに存在することを確認し、同じheld parentでfuture launcherへreopenする。

```bash
"$PY" -B "$E/same_claim_cohorts.py" --config "$CFG" prepare-runtime --nodes "$ACTUAL_TOPOLOGY" --node-binary "$ACTUAL_NODE_BINARY" --out "$E/$TAG-new-runtime-review.json"
```

fresh cohort reviewのreview.pathを `CV`、上のprepare-runtime出力を `RR` とし、同parentのreopen planを生成する。

```bash
"$PY" - "$RT" "$RR" "$CV" "$REOPEN_OPERATION_DIRECTORY" "$RP" <<'PY'
import hashlib,json,pathlib,sys
def ref(p):
 p=pathlib.Path(p).resolve(strict=True)
 return {"path":str(p),"sha256":hashlib.sha256(p.read_bytes()).hexdigest()}
rt,rr,cv,out,plan=sys.argv[1:];r=json.load(open(rr));v=json.load(open(cv))
assert r["schema"]=="same-claim-future-cohort-runtime-v1" and v["source"]==r["source"]
cal=v["calendar"];assert cal["assignment"]==r["assignment"] and cal["epoch"]==r["generation"]>=6
p={"schema":"same-claim-runtime-context-plan-v1","operation":"reopen","context":ref(rt),
"parent":{k:r["source"][k] for k in ("block","blue","daa")},"operationDirectory":out,
"keyReceipt":None,"keyPlan":None,"feeStage":None,"runtimeReview":ref(rr),
"boundsEvidence":[ref(rr),ref(cv)],"beforeBlue":min(x["blue"][0] for x in cal["rounds"]),
"beforeDaa":min(x["releaseFromDaa"] for x in cal["rounds"]),"maxReopenSeconds":600}
with open(plan,"x") as f:json.dump(p,f,indent=2);f.write("\n")
PY
```

同じRH review/execute後、RTをcurrent-context.jsonへ更新し、future config materializerで新CFGを作る。旧Gen5 launcherにPALW_TEST_COHORT=6を渡す方法は使わない。

## 6. cohort7以後の61／各attemptの27物理fee

初回cohort6 coordinatorは変えない。後続は別future版で、actual current sourceから有限budgetをprepareする。61の既定初期ceilingは20B sompi、27は元45B上限内。KEY06費用4本は引き続き61の残余から別配分。

```bash
FC="$E/ordinary_fee_coordinator_future_v1.py"
"$PY" -B "$FC" --cohort-config "$CFG" prepare --kind cohort --number "$NEXT_GENERATION" --runtime-helper "$RH" --runtime-helper-sha256 "$RHS" --maximum-cohort-float-sompi 20000000000 --before-blue "$BB" --before-daa "$BD" --pacing-mode workers --out "$FEEPLAN"
"$PY" -B "$FC" --cohort-config "$CFG" execute --plan "$FEEPLAN" --plan-sha256 "$(h "$FEEPLAN")" --rounds 1 --pacing-mode workers --pacing-helper "$FP" --pacing-helper-sha256 "$FPH" --scope-helper "$FS" --scope-helper-sha256 "$FSH" --out "$E/$TAG-fees-first-round" --execute
```

実first round確認後に同planの残りを新出力名で最大64 rounds。physical完了後は `physical --plan ... --plan-sha256 ... --out PHYS`。attemptはprepareの `--kind attempt --number 実attempt` で、cohort float ceilingを省く。ordinary source quote/send/protected coin/native acceptanceは元と同じ。CHOで完了したroundは保存し、batchはそこで止めて新runtime/CFG reviewへ戻る。HELD_INCOMPLETE／continuationを元mixed PASSに変換しない。native GC2／paid stageがpendingなら、このTB1-only scopeへ混ぜず、別の正確なadapterで処理する。

## 7. 容量adoptionと1000 DAA成熟の位置

容量は **cohort6以後の実ROLE freeze/selectionがあり、次cohort KEY06未署名** のgapで、native adoption endpointが認めたparentを使う。Gen5契約には追記しない。capacity preparationは次の実contextから行う。

```bash
"$PY" -B "$E/render_capacity_ten_trials_sixteen_v2.py" prepare --context "$RT" --context-sha256 "$(h "$RT")" --context-owner "$RH" --context-owner-sha256 "$RHS" --out-dir "$E/$TAG-capacity-preparation"
```

activationはV6 `activate_same_claim_capacity_locks_v6.py`（SHA6049d212e6f685242869e14357f876b31d47d4b122b11fe5d74452398c5927bf）のexact typed plan→review→execute。actual unsigned anchor、current runtime review、原dealer cutoff、actual next-template DAAのpositive1..10 window、2 empty childrenが必要。first child adoption、second headerのnative aux proofで初めてinstalledCapacityを認定する。actual returned RTからfuture config materializerを実行し、新params/schedule/capacityをCFGへbindしてからKEY06を再見積りする。one-shot16相／2GiBを後から別descriptorへ差替えない。

新Panel3本の成熟は実registration receiptの registeredDaa+1000 と実native Bond eligibilityを両方確認する。その間は各cohortを同じROLE→KEY06→HCR→61reload→CHO+2→reopen手順で継続する。DAAからblueを換算して飛ばさない。成熟しただけでJobを開かず、実sourceの適格Panel／容量／全stage所要のnative quoteと時間評価が揃う最初のunsigned cohortを選ぶ。

contextは通常pacingで増えず、key bind／capacity／reload／reopenごとに1。各新contextで実depthと予定残数を確認し64未満を保つ。Final／award／maturity／MOE3／POSITIONの達成は、この手順から推定せず固定targetの実native receiptだけで報告する。
