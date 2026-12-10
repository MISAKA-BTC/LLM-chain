# 統合版の固定artifact作成候補

状態は **外部準備のみ**。source/index/HEAD、Cargo/native executable、CLI/RPC、fleet、鍵、clockは操作していない。
helperを実行してcandidateを作った証拠はまだ無い。

対象sourceは `/Users/wata/Downloads/palw-testnet-work/rdc-wip-c462-merge`、現freezeは
`5b1a53df482a03b225b1490e205d0b046f44edeb`。
candidate plan SHAは `cca989dd08189a993f906647492d28f7621b76a15bf1acdd00dcffccf29d2766`。
別freezeへ流用せず、plan・source・全gateを新しいreviewで束縛し直す。

## 再利用する既存処理

- `run_cargo_serial.py` のSHA `f5e5b2717399c46810f0d07a94f049115aefc6421502b0b6ca659eb2a44abe67` だけをCargo controllerとして許可する。
  旧 `run_cargo.py` のfixture digest loop bugを回避するため、旧controllerを実行・許可しない。
- 既存 `run_integrated_baseline.py` のCargo artifact解析とnative log parserを再利用する。
- 既存final resolverのnative registry parser・suffix解決・既知失敗の選択確認を再利用する。
- pinした旧 `prepare_fixed_candidate.py` からコピー用の `copy_binary` / `copy_bytes` だけを呼ぶ。
  旧helperのmain・old source/status/qualification・旧controllerは呼ばない。
- CLI12はpin済み `cli_owner_preflight_probe.py` をそのまま呼ぶ。新native runner、別CLI test suite、別のowner署名入口は作らない。

## Native evidenceの検証

三つの完了Cargo gate（check/testCompile/build）と実regression summary、二つのartifact SHAをrootが明示する。
全て同じsource/head/sourceDigest/全入力manifestへ束縛する。
testCompile/buildのtarget・feature・argv順序を固定し、serial controllerのdigestと実result/logを照合する。

actual no-run JSONから9targetの実バイナリを復元し、最終runnerの9 `--list` receiptと完全なnative registryを検査する。
歴史1257件・supplemental108 requests・ignored9件、および今回258候補を再解決し、
実際に実行されたexact name集合と一致させる。件数だけでの同一視や欠落・重複・追加ignoreは拒否する。

owner11はhistorical supplementalに含まれる実full nameと実native logから抽出する。
core全体のsummaryをowner11の合格へ置き換えず、11件それぞれの `... ok` と同じ実receiptを要求する。
同じ11件の重複再実行はしない。

公開5件のうち実際に失敗したものは、target/full name/件数を `actualFailedTests` に残す。
一件でも失敗していれば `allSelectedNativeTestsPassed=false`。
原因が同じだと推測せず、xfail/ignore/全体合格へ変換しない。
この5名以外の失敗、未完了、guard停止、source/artifact driftはコピー前に拒否する。
このhelperはどの場合も `publicReleaseQualified=false` とする。

## Metadataの範囲

固定binaryのmetadataは、元のpaid genesis/release profile/isolated P2のpin済みargvだけで読む。
保存base metadata全体の `build.sourceCommit` だけを新HEADへ変更し、実新nodeのJSONと完全一致を要求する。
旧field、root、genesis、params/schedule ID、P2 IDの比較を省略しない。未知fieldを黙示削除しない。

source比較では GenesisManifest::summary と isolatedGc2 object は旧版と同一。
追加 `minimalGc2Activation` と `prospectiveCapacity` は明示inputが存在するときだけ代入され、
今回のlegacy argvではどちらも **absent** が正しい。inactive-null fieldの追加は確認されていない。
詳しいsource根拠は `metadata-schema-source-review.json`。

この検証は旧P2とのbinary互換性であり、新MinimalGC2/capacityのadoption認証ではない。
候補全状態で `runtimeActivationValidated=false`、`sameFourAutonomousProof=NOT_PERFORMED` を保持する。
新descriptor/selected root/明示archival/actual cold startupと同4台実証はrootの後続gateに残る。

## 4段階

全modeで同じ `--inputs` / `--inputs-sha256` を使う。
outputは現在evidence直下の新しいディレクトリとし、既存の結果を上書きしない。
native cache lockとfleet lockを保持し、同時compiler/native regressionがいれば停止する。

1. **review**: 完了済みの全receipt、source、cache artifacts、実node metadata/CLI versionを確認する。binaryのコピー・CLI12は行わない。
2. **assemble**: exact review SHAと同じpreflightを再確認し、同volumeでAPFS cloneを作る。
   別inode・非symlink・SHA一致を検査し0555へ固定。snapshot/summary/inputsはexact byte copy。
   `artifact-copy-receipt.json` と `candidate.pending.json` を保存する。状態は `FIXED_ARTIFACTS_COPIED_CLI12_PENDING`。
3. **probe**: fixed artifactの同じbindingを再検証した後、既存CLI12 scriptだけを起動する。
   stdout/stderr、exit、intentを保存する。失敗・timeout・旧held contextの消失ではpendingのまま。
   `candidate.json` は作らない。
4. **qualify**: actual CLI12 result SHAを明示し、全12case argv/exit/error/side-effect拒否、
   fixedbinary SHA、4台のbefore/after公開state、元hold/input pinsを再検証する。
   全て成立した場合だけ `candidate.json` を新規作成する。
   これは固定private artifactと既存owner gateの資格であり、採掘の無人世代移行完了を示さない。

## CLI12のlive前提

元scriptはheld5565・DAA2782・exact blockを固定する。元protected inputsとheartbeat permit不存在も維持する。
このholdはc462用に予約されていない。他の正規P2処理が進んだ場合、CLI12がstaleとして拒否するのが正しい。
fixed-copy stageはdynamic holdに依存しないため、コピー済み・CLI12 pendingで保持できる。
heightだけのrepin、過去CLI receiptの新binaryへの付け替え、推測の代替probeは実装していない。
current-source negative gateの再導出が必要になった場合は、別の実レビューを要する。

## root実行例（準備段階では未実行）

まず `inputs.template.json` を別の新しい入力fileへコピーして完成させる。
空SHAとREPLACE pathは意図的な未完値で、そのままではhelperが拒否する。
no-run logは実行中にhashを固定しない。完了した新no-run、実回帰、新buildと新artifactから採取する。
check10の成功pinだけはtemplateに実値を記載している。

`HELPER` は本directoryの `integrated_fixed_candidate.py`。
`INPUTS` はrootが完成させた別file、`INPUT_SHA` はその全byte SHA256。
`EVIDENCE` は `/Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210`。

~~~text
/opt/homebrew/bin/python3 -B HELPER review --inputs INPUTS --inputs-sha256 INPUT_SHA --out EVIDENCE/NEW_REVIEW

/opt/homebrew/bin/python3 -B HELPER assemble --inputs INPUTS --inputs-sha256 INPUT_SHA \
  --review EVIDENCE/NEW_REVIEW/review.json --review-sha256 ACTUAL_REVIEW_SHA --out EVIDENCE/NEW_ASSEMBLY

/opt/homebrew/bin/python3 -B HELPER probe --inputs INPUTS --inputs-sha256 INPUT_SHA \
  --assembly FIXED/candidate.pending.json --assembly-sha256 ACTUAL_PENDING_SHA --out EVIDENCE/NEW_PROBE_CONTROLLER

/opt/homebrew/bin/python3 -B HELPER qualify --inputs INPUTS --inputs-sha256 INPUT_SHA \
  --assembly FIXED/candidate.pending.json --assembly-sha256 ACTUAL_PENDING_SHA \
  --cli-result FIXED/cli-owner-negative/result.json --cli-result-sha256 ACTUAL_CLI12_SHA --out EVIDENCE/NEW_QUALIFICATION
~~~

失敗時はpartial directoryとreceiptを保持する。自動retry、既存結果の上書き、node切替、鍵投入、
署名、取引送信、clock/permit書込みは実装していない。

## 準備検査

Python-only synthetic境界試験は実native/CLI/RPCをmockで禁止したうえで実行する。
既知公開失敗の保持、未知失敗、欠落/ignored/重複owner、logとreceiptの不一致、
duplicate/missing/new-ignore、hash変更、symlink receipt、JSON値を保ったformat-only input copy差替えを検査する。
その結果はPython predicateの検査に限り、candidateやnative proofの合格receiptではない。
最終file hashと独立レビュー結果はpreparation manifestに記録する。
