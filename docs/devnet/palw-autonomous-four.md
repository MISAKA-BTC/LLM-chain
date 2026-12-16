# 隔離ノードの自律採掘を起動して4台で照合する

対象は manifest 固定の devnet-1。通常の Miner、G14、Final、受賞 builder と4台または8台のノードを、同じ初期設定で起動する。受賞の照合には事前指定した4台を使用する。使用する入口は `scripts/drills/paid_autonomous_four.py`。公開有効化や実走合格の記録は別途管理する。

## 起動manifest

次のキーを持つJSONを隔離環境内に用意する。ファイル参照は絶対パスを使う。digestは一括ビルド後の実ファイルから取得する。

| キー | 内容 |
|---|---|
| `nodeBinary`, `workerBinary`, `topology` | それぞれ `{"path":"絶対パス","sha256":"64桁"}`。nodeは `misaka-rfc12-private-node`、workerは `paid-devnet` featureの `misaka`。 |
| `sourceCommit` | nodeとCLIに埋め込んだ40桁のGit commit。未commit差分を含む作業ツリーは別途ビルド記録に残す。 |
| `genesis`, `manifestSha256`, `consensusParamsId`, `consensusScheduleId`, `releaseProfileSha256` | 隔離genesis hash、genesis manifestのSHA256、paramsとscheduleのID、economics JSONのSHA256。 |
| `clock` | 通常時間は `{"mode":"wall"}`。高速時計は `{"mode":"accelerated","command":"絶対パス","originMs":整数}`。後者はnodeの `private-integration-clock` が必要。既存の時計制御でpermitを使う場合、同じobjectに `heartbeatPermit` と `heartbeatNonceDirectory` を指定する。 |
| `sourceProducer`, `sourceDirectory` | 0始まりのproducer番号と共有ディレクトリの絶対パス。producerのargvには `--palw-produce` を設定し、支出認可と費用入力は事前に固定する。各builderの `operation.source_authority.directory` は同じディレクトリを指す。 |
| `observation_nodes` | 任意の4要素配列。topology内の0始まりのノード番号を重複なく指定する。省略時は `[0,1,2,3]`。この順序で共通選択点と受賞を照合する。 |
| `workers` | 下記の初期認可を並べる。全workerを起動した後の進行条件は選択台帳に従う。 |

topologyは既存の `local-nodes.json` 形式を使用する。`profile` はnetwork・manifestファイル・SHA256・economicsファイルの順。`node` の4行または8行には各ノードの `argv` と `ports` を置く。DBは全ノードで分け、P2P・gRPC・JSON/Borsh wRPC・EVMには全台で異なるloopbackポートを指定する。初期鍵、custody、Court holder、model、producer、fee等のノード設定はこのargvに含める。

- Minerの行には `node`、`command: "mine-paid-series"`、`manifest`（pathとsha256）、`outbox`（既存ディレクトリ）を指定する。seriesには初回・後続の割当と各登録・採掘認可を与える。
- 各担当の行には `node`、`command: "follow-paid-claim"`、`assignment`、`request`（pathとsha256）、`outputPacket`、`watchUntilDaa` を指定する。割当IDまたは `successor-of:<先行authority>` が使える。対象slotごとに各Panel候補のreplay認可、正規Final提出者、受賞builderを事前設定する。署名済みpacketの出力先は各workerで分ける。

## 起動と観測

検証用バイナリのcommitとSHA256の照合後、同じlaunch JSONで次を実行する。

```sh
python3 scripts/drills/paid_autonomous_four.py inspect /absolute/run/launch.json
python3 scripts/drills/paid_autonomous_four.py run /absolute/run/launch.json
```

inspectはnodeのgenesis照会モードを実行し、埋め込みcommit、隔離feature、CLIのrevision・paid-devnetオプション、供給先、Minerと各担当の割当・slotを照合する。runは同じ検査を行い、全ノードのRPC identityを照合し、loopbackのフルメッシュで接続する。同期後、各workerを起動する。builderの親別要求をproducerが同じ場所から読む。署名済み入力・鍵・元期限は各workerが検査する。

ノードまたは異常終了したworkerを検知すると、起動した子プロセスを停止する。復旧時には同じmanifest、台帳とoutboxを使う。途中のworkerの終了コード0には自然落選や非選出も含まれる。連続受賞の確認には `mining review-continuous-awards` で同じ4台と異なる2件のClaimを照合する。時計・ノード間P2Pの遅延・reorgの注入は外部で行う。builderのRPC遅延は下記の起動オプションで注入できる。

## 連続受賞の自動照合

```sh
python3 scripts/drills/paid_autonomous_four.py run /absolute/run/launch.json --award-report /absolute/run/award-overlap.json
```

このモードは各builderの終了時にClaimと受賞ブロックを読み、異なる2件を選択枝上のblue順に並べる。4台が同じtipを観測した時点で通常の `review-continuous-awards` を起動する。workerの申告だけでは結果ファイルを作成しない。4台が共通の受賞・責任・会計の履歴を再構成し、その検査点が引き続き選択され、観測終了時のsinkも一致した場合に、照合結果を新規ファイルとして保存して起動したプロセスを終了する。先端の伝播や第2受賞の状態commit待ち（終了7）は新しい共通tip、または同じtipで10秒経過後に再照合する。会計の不一致等の失敗はその場で報告する。

PANEL closeまでに対象slotのOriginalを選択台帳で確認できなかった担当は、元の受付期限とslotを出力する。受付が閉じた観測だけからMinerの抽選結果は判断できない。全builderが終了しても異なる2受賞に届かなければ、このモードは未達として終了する。

受賞照合では両ClaimそれぞれのOriginal受付直前とG14承認直前の選択状態を取得する。Original本文・EXEC close・G14承認本文から受理された供給同意と席・bond所有者の署名を検査し、2件目の受賞直後の責任lotと照合する。供給者が任意の旧契約では原本に同意がある場合だけ対応lotを要求する。ローカルCourt資料の供給を要する登録は通常のOriginal受付規則に従う。報告の `liabilityUntil` は責任が存続する最終DAA、`liabilityEndExclusive` はその次のDAAである。必要な履歴が取れない場合は照合未成立となる。

## 証明書確定後のMiner再起動試験

```sh
python3 scripts/drills/paid_autonomous_four.py run /absolute/run/launch.json --award-report /absolute/run/restart-awards.json --restart-miner 0
```

番号はmanifestの `workers` の0始まりの位置で、対象は連続Miner。その最初の割当が新規の試行であることを確認する。起動したMinerが署名済み登録とEXEC証明書に拘束された試行記録を保存したら、Original・自然落選の出力前にそのプロセスを一度停止し、同じ引数で起動する。4台照合の2件のうち1件について、登録取引の署名を含むhash、EXEC close、証明書、slotが停止前の記録と一致し、登録と試行記録のファイルdigestも維持された場合に `minerRestart` を保存する。対象が自然落選した場合や停止可能な区間を通過した場合は、この障害試験の合格条件に届かない。通常起動では故障を注入しない。

再起動試験では、復旧後に保存した署名済みOriginalを `review-continuous-awards --recovered-original` に渡す。各ノードの受賞に対応するOriginal本文で、登録slot、Claim、署名を含む全取引と供給者同意の有無を照合する。報告の `recoveredOriginalSha256` は照合に使ったファイルのSHA-256である。

起動前には各workerの実引数に `--inspect-authority` を付けてローカル認可を読み込む。Minerは系列内の全登録について、登録と採掘のslot・owner、手数料出力の支払鍵、登録・PANEL支払・Original・供給応答間の入力重複を確認する。replay・Final・awardは自身の手数料認可を読む。登録とMiner・replayのjob本文、tokenizerとtoken ID列のcommitmentを照合する。Final・awardが既存のtoken ID列で開示する場合は、その列から同じrootを再計算する。この検査は取引に署名せず、台帳の残高・bond・当選席は通常workerが選択状態から検査する。

既存の受賞用topologyに `producerFeeCandidates` がある場合は、初期認可で1件に固定し、同じファイルに `producerPinnedTip` を指定する。runはproducer以外の全台を先に起動し、各台のgenesis・params・scheduleと指定tipを確認する。各台のUTXO照会でaddress、outpoint、金額、script、受理DAA等が認可済み行と一致し、照会後も同じtipなら、その入力を付けてproducerを起動する。保存済みcheckpointと現在のDB先端が異なる場合はそこで停止する。

各workerの認可から支出予定outpointを取得し、起動する全割当の登録・Original、replay、Final、受賞、producer手数料の間で入力を分離する。自然落選でも登録費用は消費される。隔離genesisのPANEL候補から各Minerのexecutorとproducerを除き、残る各actorにreplay認可を要求する。同一割当で別の席が選ばれた場合には同じreplay費用を使える。他の割当や工程の費用との重複は起動前に検出する。実際の当選席・bond・UTXOの存在と残高は選択台帳で照合する。

3件以上の受賞通知が届いた場合、選択枝に残る受賞のうち、先行Originalの後に後続EXEC登録があり、後続受賞DAAが両方の責任期間内にある2件を選ぶ。再起動を指定した場合は、中断したEXEC close・slotを持つ受賞を含める。これらのヘッダと通知は照合対象を選ぶために使い、合格は4台それぞれの過去台帳と署名済み取引の再構成によって判定する。


## 受賞builderのRPC遅延試験

```sh
python3 scripts/drills/paid_autonomous_four.py run /absolute/run/launch.json --delay-builder 1 1500 --award-report /absolute/run/delayed-awards.json
```

最初の数値は `workers` の0始まりのaward担当番号、次は遅延ミリ秒（1〜60000）。対象builderのRPCだけを一時的なloopback中継へ接続する。新規の署名済み受賞パケット保存後、その前から開いていた接続に届いた最初のbinaryフレームを1回保留する。握手、ping、送信方向のデータはそのまま渡す。対象builder自身が受賞を報告し、他Claimとの責任期間の重複と署名済み受賞3取引の包含が4台で一致した場合に `builderRpcDelay` を保存する。報告には対象worker、PID、Claim、実測保留時間、フレーム長、保留時点のパケットdigestが入る。これはbuilderとそのノード間の応答遅延試験で、P2P伝播や送信ACK喪失は別に実証する。

## 先行責任期間中の選択枝切替を確認する

```sh
python3 scripts/drills/paid_autonomous_four.py run /absolute/run/launch.json --require-reorg 2 --award-report /absolute/run/reorg-awards.json
```

番号は旧先端を観測するノードの0始まりの位置。通常worker稼働中にそのノードが選択した先端を追跡する。先行受賞以降の共通祖先から枝が分かれ、後続受賞までに置換枝へ移った場合だけ、責任重複の照合対象にする。4台のpeer ID、旧枝の除去系列、置換枝の最初のブロック、共通祖先と親状態root、受賞照合時の先端が選択枝に残っていることを確認し、報告の `selectedBranchRecovery` に残す。単にブロックが追加された実走では合格しない。このオプションは観測用で、分岐は通常のブロック生成と伝播条件で発生させる。

## 新規Claimの連続受賞を検査する

`run` に `--fresh-awards --award-report /absolute/run/fresh-awards.json` を指定する。worker起動直前の4台共通の選択先端を記録し、2件ともEXEC close、Original、受賞がこの先端より後にあること、その先端が終了時も4台の選択枝に残っていることを確認する。記録は `workerStartBlock`。連続する各Jobの開始時刻を別途計測する。受賞ブロックの間隔だけでは推論開始の周期は確定しない。

同じMac上の通常Minerで周期を実測する場合は `--inference-timing /absolute/run/new-timing-dir` を追加する。空きの新規ディレクトリを指定すること。各Minerが数値計算の直前に記録した単調時計の時刻と、その試行の自然当選Ticketを使い、4台が確認したClaim・Final・受賞に結び付ける。異なる連続2 Jobの開始間隔は `paidInferenceTiming.intervalNs`、600秒以内の判定は `within600Seconds` に保存される。単一ホストの同一boot内の計測である。試験に使ったチェーン時計は `chainClockMode` に記録する。新規の `intervalPolicy=measurement-only` では `within600Seconds` は比較用で、開始間隔の上限は設けない。`wallClockQualification` は実時間プロファイルでの計測を示す。加速時計での機能確認と実時間の公開検証を区別する。旧形式の記録は当時の判定を保存する。

## 未配置の採用モデルを取得する

通常のHEX64 Miner・Panelと、ノードに常駐するMinimal producer・owner再実行・G14再実行・Gate C再実行は、ローカルのモデルが未配置の場合、環境変数 `MISAKA_PAID_ARTIFACT_FETCH_CONFIG` が指すオペレーターのJSON設定を読む。設定には同じ候補版の `palw-evidence` の絶対パス（`helper`）、登録済み資料の提供元（`providers`）、キャッシュの絶対パス（`cache_dir`）、正の取得上限（`max_file_bytes`、`max_memory_bytes`、`timeout_seconds`）を指定する。`providers` は `palw-evidence artifact-hook` と同じ書式を使う。モデルに合わせて容量とメモリを設定する。

HEX64登録requestの `artifact` も省略できる。通常Minerは選択済みMAD2決定から登録classとinventoryを照合し、EXEC close前に取得する。取得後は現在の選択先端とEXEC候補の元期限を再検査する。取得helperの子プロセスは登録時に `MISAKA_ARTIFACT_FETCH_STAGE=paid_registration`、モデル実行時に `registered_execution` を受け取る。

初回取得はnetwork domain・class・inventory rootに結び付け、検証したファイルをキャッシュへ保存する。次回は保存済みファイルを使う。オンライン取得直後は最新の選択先端で実行条件を照合し直す。誤った既存モデルや署名済みの元期限を取得処理で置き換えない。

大きいPALWTIR1を元のファイルのまま共有する場合は、供給元のUnixホストで次を実行する。`NETWORK`、`CLASS`、`INVENTORY` は対象ネットワークの選択台帳で確認した値を使う。`LIMIT` は元ファイルのサイズ以上の有限バイト数とする。

```sh
palw-evidence container-publish --file "$MODEL" --root "$PROVIDER" \
  --network-domain "$NETWORK" --class "$CLASS" --artifact-root "$INVENTORY" --max-container-bytes "$LIMIT"
```

取得側の設定に `"whole_container": true` を追加し、`providers` に `dir:<供給ディレクトリ>` またはそのディレクトリを配信するHTTP(S)のURLを指定する。`palw-evidence serve --root "$PROVIDER" --listen 127.0.0.1:8088` でもローカルHTTPから配信できる。標準HTTP提供元からは4 MiBずつRange取得し、先頭のRange要求に全体を返す静的HTTP提供元にも対応する。取得側は元ファイルの長さ・digest・class・inventoryを確認する。HTTPの取得全体に600秒の上限があり、workerの取得期限が短い場合はその期限で停止する。従来のDA16提供元には `whole_container` の既定値 `false` を使用する。

## 1モデル2 Job の決済観測

通常の `paid_autonomous_four.py run` に `--inference-timing DIR/timing` を付け、早期終了用の `--award-report` を指定しない場合、単一の有償モデルの2件を登録した1 Miner で起動する。全6件の fleetRegistry は従来の別経路。決済観測には CLI の `--expected-reward-peer` が必要で、RC1 d423c70c4 は対応していない。既存の委員・採択・配賦、実プロセス、世代、期限、署名と原資の審査は維持する。

同じ起動時の検査済み引数を使い、Miner の系列記録ができてから4台の同一選択点を読み取る。自然受賞2件の時だけ受賞を照合し、次の観測で選択枝と受賞原資、成熟・決済を再確認する。15秒以上間隔を空け、前回処理中の重複実行はしない。追加の鍵検査・署名・提出を行わない。別の import 世代や起動時ブロックの離脱、先行する登録、受賞の重複は不適格。

`DIR/reward-observations/` に起動情報と状態が変化した観測を保存する。観測本文の上限は256件または16 MiB。到達時は truncated.json を書き、追加の照会だけを停止する。失敗・欠測・打切り、受賞確認前の観測、settledClaims だけで無人合格を出さない。手動操作の有無、連続2件と後継の実開始、UTXO と資産保存は別の証拠も照合する。停止後に観測期限を延ばさない。

### 新しい8台の隔離会期での観測

起動前に、既存のROLE・供給権限の変換後に `testnet12_runtime_imports.pin_timing_profile` で次の3ファイルを固定する。消費済みの会期・署名・証跡を書き換えない。

1. `miner-worker-preparation/prepare.py` で、同じ有償モデルを2件に明記する。
2. `worker-attach/attach.py` で、候補の検査、同じ4台の採択・資本と開始点の再照合、受賞前後の読取を行う。先端移動を確認した場合だけ起動期限内に再照合する。正規の受賞確認結果を直ちに渡して役務の終了待ち中も観測する。読取の完了は元の実行期限より前、対象は DAA 2,034 以下とする。終了境界で診断や次の観測周期を待たない。
3. `run_eight_release.py` で、保管者の終了点でも各ノードで決済時のブロックが選択枝に残り、state root・UTXO commitment と peer・import 世代が一致することを確認する。受賞のみの中間記録は未合格。保持中の義務も別途記録する。

台帳には `paid_inference_timing`、`paid_autonomous_four`、`testnet12_lifecycle_preflight`、`paid_session_rewards`、`paid_model_settlement`、`paid_model_admission_fleet`、`palw_fleet_pin` の7モジュールのパスと SHA256 を固定する。起動前に `--check-observers` と実際の CLI の対応を確認する。停止時は `testnet12_session_verdict.stopped_settlements` で起動情報、元の系列、受賞、使用原資、決済を再照合する。旧会期に決済記録がなければ UNOBSERVED とする。

起動前の4台照合では、検査中の選択点の移動と、同じヘッダーに対する明示的な選択解除を区別する。いずれも先端の変化か未収束を再確認したときだけ元の起動期限内で全照合をやり直す。認可拒否、ヘッダーの不正、peer・import世代の不一致は拒否する。通常の4台起動では300秒の検査期限に達した結果を採用しない。起動後の署名や決済観測にこの再試行は適用しない。
