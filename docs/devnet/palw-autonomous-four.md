# 隔離ノードの自律採掘を起動して4台で照合する

対象は manifest 固定の devnet-1。通常の Miner、G14、Final、受賞 builder と4台または8台のノードを、同じ初期設定で起動する。受賞の照合には事前指定した4台を使用する。使用する入口は `scripts/drills/paid_autonomous_four.py`。公開有効化や実走合格の記録は別途管理する。

全会期で[必須46項目](verification-46.md)の計画と終了時照合を行う。T13の対象profileでは[市場・報酬の4台または8台照合](t13-market-rewards.md)を併走させる。受賞ペアだけで決済・無人移行を合格にしない。

### 隔離8台用の準備時間を測る

準備時間は会期の開始から原期限までの単調時計で測る。G1の初回共同Readyと有償JobをA02として独立に照合する。G5・G6用の試行をG1の代わりに数えない。起動・再開には[46行の計画と結果](verification-46.md)を使う。

Rust変更に伴う次回の隔離testビルドでは、固定checkoutで [専用設定](../../scripts/ops/tb1-paired-test.toml) を Cargo の `--config scripts/ops/tb1-paired-test.toml` として `build` の前に指定する。従来の `profile.test.package.kaspa-consensus-core.opt-level=0` 指定は外す。対象は `--profile test --locked --offline --timings -j1 -p kaspad -p misaka-cli -p kaspa-consensus-core --bin misaka-rfc12-private-node --bin misaka --example tb1-isolated-split --example verify-paid-devnet --features kaspad/evm,kaspad/private-integration-clock,misaka-cli/paid-devnet --message-format=json-render-diagnostics`。リポジトリ全体の既定や配布設定は変更しない。

- Cargoの標準出力をJSONLで保存し、`python3 -B scripts/ops/testnet12_tb1_profile_report.py "$events"` で実際の合意コアの最適化、feature、デバッグ検査とオーバーフロー検査を照合する。gzipも可。Cargo末尾のprofile表示だけでは個別設定を判定できない。別途4本の埋込版とSHA256を照合する。
- [計測用example](../../consensus/core/examples/time-paid-genesis.rs) は同じ合意コアの `evm,private-integration-config,test-lattice-windows` を使い、`devnet-1 MANIFEST SHA256 ECONOMICS --tb1-generation-rules FILE SHA256` を受け取る。起動ごとに同じ入力の両IDを8台に適用した記録と照合する。実際の見積り、署名、送信、受理、釣銭の再利用は別に測る。
- [プロセス標本の集計](../../scripts/drills/devnet_setup_samples.py) は、対象会期の実行ファイルに限定した `at` 秒と `processes` 配列の `pid`、`name` を使う。隣接する両端で同じPIDと実行ファイルが見える区間について、重複なしの時間と延べ時間を分ける。標本間に終わる処理や、同名でのPID再利用は識別できない。処理の完了件数・合否は原本と選択台帳から判定する。

### 起動時の時計と採掘認可

初期4台の起動記録には `python3 scripts/drills/devnet_heartbeat_report.py "$session" "$journal"` を使う。
`journal` はその会期の `run/progress-*.jsonl` のうち Genesis から始まる1本に固定する。
`--live` は途中経過に限定し、終了判定では事前採掘と `opening.json` の両方を照合する。
`headerElapsedMs` は Genesis ヘッダからの差で、実行時間は `driverElapsedNs` に記録する。
起動前の空白を除く場合は最初の子から最後の子までの `childIntervals`、`firstToLastChildHeaderMs`、`firstToLastChildDriverNs` を用いる。
B15の自然当選周期、D04の通常時計での毎秒EXEC生成・約定遅延はそれぞれ別に実測する。

8台構成の B01 では `paid_model_admission_fleet.py` に `--eight` を指定する。
既定の4台での採掘前検査とは観測台数を区別する。8台すべてのデータディレクトリ・ポート・peer IDの独立性を検査し、
同じ選択点と親状態で全台の7クラスと委員会を照合する。観測前後のノードごとの取込世代の変化、欠落や不一致を合格にしない。
`complete` は登録・認可の観測範囲だけを指す。停止、再開、再同期、6件の有償推論・Finalと決済は別に実証する。

### 初代G1用の資料と原資を照合する

A02の事前検査では [入力作成](../../scripts/ops/testnet12_tb1_paired_inputs.py) の `prepare_first` に新規会期のルート、取込済みの設定、固定manifest、照合済み資材とそのファイル情報、監督側の期限検査を渡す。初回は `isolated-first-final-v1`、SmolLM2-1.7B、Blueの1件だけを扱う。第5・6世代用の `prepare` と承認を共用しない。古い会期用の実行プログラムや入力のパスは引き継がない。

1. 原本は `job-inputs/first-job-inputs.json`、デコーダの応答は `decoded-1.json`。生成した原本のバイト列は会期の監督側で保管する。`recheck_first` で全7ファイル、起動版、実際のモデル、世代の適用規則と費用を再照合する。欠落、余分な入力、期限切れや別会期の原本を拒否する。
2. [資金確認](../../scripts/ops/testnet12_tb1_first_funding.py) の `review` はその原本と独立に固定した分割計画のSHA256、再起動後の8台のID、支払元の公開アドレスを受け取る。再起動前後の状態、175出力、復旧のお釣りと保護対象174出力、49件の予定を突合する。初期設定7件、初回に使用可能なworker 20件と保管者1件、保護する残り21件を分ける。使用可能な額と各費用上限は別に照合する。
3. この処理には署名・送信・起動権限がない。実行時は監督下で原資分割の受理と各回の釣銭、モデル認可、資本、選択枝上の共同Readyと予算の予約を確認する。初代だけで実際の有償Jobが始まった時点でA02を判定する。初回Final、自然受賞、決済は各受理子と別の証跡を必要とする。

#### G1専用の起動前検査と8台再開の対応

- 隔離会期の監督側は全46件の未実施台帳に新規DB、Genesis、固定版、ネットワーク、上限を記録する。初代観測は `scope=isolated-first-final-v1`、`jobs=1`、`paid=[1]`。この1件は第5・6世代の連続2件と別に判定する。全件合格や公開条件は変更しない。
- [初代インベントリ](../../scripts/ops/testnet12_tb1_first_inventory.py)の `stage` は初回接続前に初代入力、資材、16件のbond鍵・3支払元の対応と配分を照合する。監督側は返された原本のバイト列を保管する。台帳と `first-inventory.json` を再生成して途中再開しない。
- 8台の再開では [observers](../../scripts/ops/testnet12_tb1_edge_restart.py) へ `restart=True`、`source_turns=False`、`verification=台帳の絶対パス` を渡す。起動前と8台の同期後で同じ計画を確認し、`runtime/active.json` に記録する。停止前の会期で `prepare` が復旧・175出力と支払元を確認し、未署名の49件を `paid-input-plan.json` に一度だけ書く。
- [資源検査](../../scripts/ops/testnet12_tb1_paired_resources.py) は起動時の役割と実際の8台の設定を照合する。初代はノード1だけに `--palw-produce` と環境変数 `MISAKA_PRIVATE_SOURCE_ONLY=1` を設定する。第5・6世代の連続運転では同じ1台に `--palw-produce`、`--palw-moe3-source-only` と `MISAKA_PRIVATE_FLOOR_PARENT` を設定する。他の7台に生成者の設定は認めない。環境変数・実プロセス・起動記録の一致は [bind_nodes](../../scripts/ops/testnet12_tb1_edge_runtime.py) で先に検査する。
- [worker接続](../../scripts/ops/testnet12_tb1_edge_worker/worker_connection.py) では、49件の受理記録と4台の原資表示から初代用の21件を再抽出し、worker・保管者への実際の割り当て、保護21件、復旧入力と最後の釣銭を突合する。現在の8台の残高確認、役務と予算の予約、専用の起動承認を別途必要とする。運転開始と署名を伴う監督側の統合試験は未完了。

#### G1の監督と終了判定

- [初代の監督](../../scripts/ops/testnet12_tb1_edge_worker/first_authority.py)はGenesis生成前の全46行に `genesis=null` を明記して確認する。監督者と起動ファイルのハッシュを照合し、`first-start.json` と専用の `first-authority` に会期を固定する。生成後の台帳ではGenesisだけを置き換える。[補助プロセス](../../scripts/ops/testnet12_tb1_first_runner.py)は開始、分割、復旧、待機、運転の順に使い、同じ親プロセスと開始時刻を維持する。
- `approve_first` は1件の入力と原資配分を再計算し、起動承認を1回に限定する。原資計画のJSONと、末尾に改行が入るworker用の `approved-paid-plan.json` はそれぞれのバイト列で照合する。保管者6、役務1〜5、採掘者0の順に、コマンド、PID、選択先、起動時刻を検査する。準備3,000秒、運転終了7,155秒、全停止7,200秒の各期限は元の起点から測る。
- 初代の終了記録は `firstObservationComplete=true`、`sessionComplete=false`。8台の共同ReadyからFinal受理子までの[選択枝](../../scripts/ops/testnet12_tb1_first_receipt.py)と、[5段階の受理記録](../../scripts/ops/testnet12_tb1_edge_worker/receipts.py)を突合する。補助プロセス、worker 7件、観測ノード8台の停止を別途確認する。初代の記録だけでは自然受賞、決済、2件の無人運転、公開再現を判定しない。


### 8台の隔離初回Jobで保存した取引・自然落選・資源の確認

`RUN` は当該会期の原本ディレクトリ、`OUT` は証跡先。`BLUE` は保存済みの
`runtime/drive/view-<Blue>.json` の番号を指定する。採掘中の観測は途中経過とし、最終判定では停止記録も確認する。

```sh
export PYTHONPATH=scripts/ops:scripts/drills
# 再起動後の runtime/active.json 確定時に別プロセスで開始する
python3 -B scripts/drills/devnet_mac_samples.py "$RUN" "$OUT/samples.jsonl"
# 停止後に選択済みの受理子を指定する
python3 -B scripts/ops/testnet12_tb1_carriage_audit.py "$RUN" --through-blue "$BLUE"
python3 -B scripts/drills/devnet_resource_report.py "$RUN" "$OUT/samples.jsonl" --through-blue "$BLUE"
# 初回EXECの後に自然落選した単発会期だけで実施する
python3 -B scripts/ops/testnet12_tb1_first_miss.py "$RUN" "$OUT/EXEC.checkpoint" --sha256 "$EXEC_SHA256" --through-blue "$BLUE"
```

- A07/A08。再起動後の選択経路を空ブロックも含めて復元する。親での収録と次の子での受理、取引ID・使用入力の重複を検査する。最後の子自身にある取引は未確定として別掲する。資金移動の照合から連続板の性能や予約解放は判定しない。
- A03。停止後に正規のEXEC保存点と実行時に別途固定したSHA256、選択された証明書搬送、worker出力、2件の試行制御記録、workerの結果が取引0件で保存した選択履歴にOriginalがないことを照合する。未選択枝や送信要求すべての不存在は保証しない。対象は初回専用の50%閾値だけ。監督処理の終了コード、落選、推論の再実行、Finalと報酬は個別判定。再送や再抽選の権限は生じない。
- A05。`scripts/ops/testnet12_tb1_claim_fleet.py` の `observe_winner` で、FOW1のOriginal・G14・Finalの各受理子を選択中に、8台の `getPalwCourtState` と `moe3-award` を読む。`check_winner` で選択点、元のEXECとOriginal、署名済み時計と実際の期限、係争、受賞記録の有無を照合する。`claimHeld=false` でも `winnerCourtContract` が存在し得る。旧Claim契約だけで `observe`、`check`、`compare` を使う。単一親の通常経路、初回の取込世代0、係争なしが対象。前後の採取点一致だけでは一時的な枝変更と復帰を排除できない。保存点で選択履歴、正規の費用と額、終了記録、改変拒否を別途確認する。受理直後の読み取り欠落は未検証。報酬額・UTXOの確認は別に行う。
- 初代単独会期での [三段階の保存](../../scripts/ops/testnet12_tb1_first_court.py) は、受理子ごとに8台を同時に読み、次の時計操作前に `runtime/drive/first-court-{Original,G14,Final}.json` をそれぞれ一度だけ作る。各RPCの前後で同じpeer・取込世代・選択点を確認し、全台の応答を照合する。`runtime/paid-parent-result.json` の `observation.courtPins` は各原本のSHA256。終了時に監督側が選択枝の各受理子と照合し直し、同じ原契約の予約終端・署名済み期間・元の期限とFinal時点の申立期限を確認する。停止後の復元から、運転中に保存しなかった記録を補わない。
- 復元検査では `testnet12_tb1_post_final.final_clocks` でFOW1の `PublicFinalReceipt.final_daa` を収録した親のヘッダーから、`acceptingDaa` を受理した子から照合する。同値と増加の両方を試す。運転中のworker保存点と停止後に作った診断用保存点を区別する。
- 旧互換試験のfirst21ドライバは、次回の新規作業用コピーだけに [時計検査の差分](first21-calendar.patch) を適用する。固定版 `2e6e59fbf5` の初代運転では、後継PANEL開始オフセットが163のGenesisと一致することを検査する。初代の実際の窓、旧G5・G6の162、署名契約、原期限は維持する。新規の固定前にドライバと試験の変更を照合して認可検査の対象ダイジェストを更新し、試験後や再開時に変更しない。
- B14。約15秒間隔のMac観測列から再起動後の同一8台・取込世代・選択経路に一致した隣接区間を使う。欠測・22.5秒超の間隔・CPU累積値の逆行は除外し、停滞を含む実秒を分母とする。CPUは8ノード合計でworker除外。RSSは共有ページの重複を含み得る。Macの追加観測はノードの起動時刻とPIDを照合し、ディスク読書き量、P2P受信・送信、処理Massの全台差分とノード別mempool最大値を記録する。累積値が戻った区間は追加観測の分母から除く。送受信や各ノードでの同一取引のMassは合算して実効取引数に換算しない。直列版との比較と同時負荷は別途測定する。

### 8台が共通の選択点を観測した間の実時間

B15の補助測定には `getBlockDagInfo` を8台で並行して約0.5秒ごとに読み、
先頭行に `genesis`・`peers`・`pids` を持つJSONオブジェクト、以後の各行に8台分の
`[開始単調時計ns, 終了単調時計ns, sink, virtualParentHashesが当該sinkだけか]` を起動時のpeer順で保存する。
読取前に全接続のpeer IDとGenesis、プロセスを照合し、接続が切れたら別ノードで補完せず記録を終える。
固定した選択経路を用い、両端とも8台一致した連続標本で実際の親子数、方式別の件数、DAA増分を別々に集計する。

```sh
PYTHONPATH=scripts/ops python3 -B scripts/drills/devnet_common_pace.py "$SESSION" "$SAMPLES" --through-blue "$BLUE"
```

読取開始から全台の応答まで250ms超、読取完了間隔750ms超、複数親、台間不一致、経路外は区間を分ける。
共通点が後退したら測定を拒否する。発生直後の正確な時刻、伝播遅延、通常時計のEXEC性能、注文から約定までの遅延は判定しない。

### 初回Finalの費用と停止DBの復元

A05では実行中に保存したFinalのSHA256を別途固定する。稼働中の監督記録と比較する場合は以下を使う。
`SESSION` は隔離DBの会期、`CHECKPOINT` は保存点の絶対パス、`PIN` は固定したSHA256。
4台で保存した21原資のUTXOと、5段階で受理した16入力を照合する。
各入力の用途・署名済み取引・釣銭・上限・手数料合計と監督記録の一致が必要。
[RFC-0009の事後申立](../rfc/0009-court-and-claim-final.md)を用いる非繰延・通常Court幅の初回会期では、
`post_final_notice` で固定した経済設定、実際のFinal収録ヘッダー、受理子を読む。
OriginalとG14では受理時の予約終端、Finalでは収録DAAに事後申立幅を足した終端を照合する。
後者が元の予約終端を越える場合は拒否する。hard・責任・資料保持の期限と署名済み時計の変化も拒否する。
繰延受賞と短縮Courtの別契約にはこの検査を適用しない。

初期設定の専用2入力（モデル結合・初回証明書）の合計上限は5,554,025 sompi。
Jobの16入力は各入力・worker・providerの別枠で照合する。原資候補の公開許可数は
署名済み報酬請求の件数、自然受賞、支払先UTXOとは別に記録する。

監督記録が欠落した場合は `--match-supervisor` を省いて履歴だけを再計算できる。この場合の報酬要求件数は不明。

```sh
export PYTHONPATH="$PWD/scripts/drills:$PWD/scripts/ops"
python3 -B scripts/ops/testnet12_tb1_first_fees.py "$SESSION" "$CHECKPOINT" --sha256 "$PIN" --match-supervisor
```

A13・B01・B10・B12・B13の再検査では、macOS上で隔離8台の正常終了を確認し、
別ディレクトリ `OUT` に[全46項目](verification-46.md)の新規台帳を用意する。
会期名はディレクトリ名に合わせ、保存元・対象バイナリ・Genesis・時計・全行の計画を確定する。
`NODE_SHA` は保存元を固定した際のノード実行物のSHA256。出力と原本には別々の絶対パスを指定する。

```sh
python3 -B scripts/drills/devnet_verification.py check "$OUT/verification.json" --ready
python3 -B scripts/ops/testnet12_tb1_restore_fleet.py "$SESSION" "$CHECKPOINT" "$OUT" --digest "$PIN" --node-sha256 "$NODE_SHA"
```

停止原本のSHA256を保存し、専用のAPFSコピーで8台を無接続で再起動する。
全台停止後、新たなコピー1台にGenesisだけの3台を接続し、同期ログ、選択点、親状態、Final、未使用原資、異議、受賞状況、登録と認可を比較する。
`comparison.json` と `recovered.json` が出力され、全プロセス正常終了・原本不変を確認した場合も、短い履歴の復元に限る。
署名主体、採掘、時計の進行は再開しない。長期pruning、再編、二重払い拒否、実決済は別に計測する。
結果と再開条件を全46行に記録して `--close` と `--complete` を別々に実行する。

### A13・B13・C06の実再編

macOSの隔離環境で、初代1 JobのFinalを含む正常停止済みの保存点を使う。
保存元と同じ階層の未使用の会期名を指定する。下の各パスは絶対パスで、保存元の実行物・Genesis・46項目台帳と照合する。
署名者や有償Jobを起動せず、専用DB複製の範囲で通常のHeartbeatを4個まで生成する。所要時間の上限はノード起動から600秒で、停止処理は別に行う。

```sh
export PYTHONPATH="$PWD/scripts/drills:$PWD/scripts/ops"
python3 -B scripts/ops/testnet12_tb1_fork_plan.py "$CHECKPOINT" "$OUT" --digest "$PIN" --node-sha256 "$NODE_SHA"
python3 -B scripts/drills/devnet_verification.py check "$OUT/verification.json" --ready
python3 -B scripts/ops/testnet12_tb1_fork_fleet.py "$OUT"
```

1. 各DBをAPFSの専用コピーにし、鍵と署名者のディレクトリを含めない。8台すべての保存点と21入力を検査する。
2. 4台ずつの独立したネットワークで同一親から1個と3個のHeartbeatを生成する。時刻指示ごとに8台の応答を確認する。各許可は選択親と仮想DAAを固定したCoinbaseだけのブロックに限る。
3. 2組を再接続し、短い枝の4台の選択履歴から1個の撤去と3個の追加を確認する。長い枝との一致、全台の受理履歴、原期限、受賞記録、原資を検査する。Courtの利用状況の照会DAAは各時点の読取時計で照合する。
4. `fork/path-*.json` に各観測者の履歴を、`fork/observed.json` に到達点を、`fork/stopped.json` に全台の終了結果と原本照合を残す。中断時には `$OUT/STOP` を置く。再試験には新しい会期を使う。
5. 8台の選択枝一致、両枝の伝播、両親を含むブロック生成、長期pruning、受賞後の決済巻き戻しを個別に記録する。この試験の許可は単一親に限る。終了・中断時は結果と再開条件を全46行に記録し、証跡を固定して `--close` と `--complete` を別々に検査する。

### 通常テンプレートで両枝を合流させる場合

[通常ノードとの共通条件](network-parity.md)を照合する。前節と同じ新規会期の計画作成に `--native-merge` を指定する。前節の単一親4回の後、8台が両親を認識した時だけ5台目に5回目のHeartbeatを許す。開始前に固定版の機能を検査する。専用許可は通常のテンプレートを両親・DAA・coinbaseのみの本文に制限する。親や取引の差替えはしない。実行上限600秒、支出と新規Jobは0。通常版と同じ検査が通ることを `fork/merge.json`、`fork/merged-path-*.json`、21入力とCourtで照合する。

次節の初期同期では、合流済みの場合は合流先端一つと短枝のヘッダー・本文・取引ID・撤去追加履歴を8台で照合する。手動再搬送との併用は拒否する。元の短枝が単独で自動伝播したかは別判定。保存点と実行物は同じ版・SHA256を維持する。旧版に新実行物を差し替えない。

### 再編後のDB復元と初期同期

前節の原本を停止して46項目を閉じ、証跡と複製DBを含むファイルの一覧を作る。
`FORK` は保存元の再編会期、`CHECKPOINT` はその前のFinal保存点、`OUT` は新会期とする。
保存済みの一覧のダイジェストを照合し、保存元の複製4台と空の4台を使う。

```sh
(set -C -o pipefail; find "../evidence/$(basename "$FORK")" -type f ! -name files.sha256 -print0 | LC_ALL=C sort -z | xargs -0 shasum -a256 > "$FORK/files.sha256")
shasum -a256 "$FORK/files.sha256"
python3 -B scripts/ops/testnet12_tb1_fork_plan.py "$CHECKPOINT" "$OUT" --digest "$PIN" --node-sha256 "$NODE_SHA" --fork-session "$FORK" --fork-digest "$FORK_SHA"
python3 -B scripts/ops/testnet12_tb1_fork_sync.py "$OUT"
```

受信側ごとの同期ログ、選択履歴、受理取引、両仮想親、Court、受賞、原資を照合する。
選択先端の一致後30秒を過ぎても、未合流の短い枝が見えない場合がある。
保存済みHeartbeatの再搬送を別会期で検査する場合だけ計画作成に `--relay-single-heartbeat` を指定する。
全新規台が長枝だけを持つとき、既存の短枝を変更せず1台だけに通常の `submitBlock` で送り、残り3台への伝播を追う。
`sync/unassisted.json` と `sync/delivery.json` を分け、再搬送が必要だった場合は自動同期の合格に含めない。
全台停止と原本不変を確認し、46行を閉じて合格検査を行う。

### 選択履歴の初期同期を途中で停止する

単一の先端を持つ受賞前のFinal保存点、同じ固定版のノードとCLI、原本の全台停止を確認する。`CHECKPOINT` は会期の `Final.checkpoint`、`PIN` と `NODE_SHA` は保存時に別途固定したSHA256、`OUT` は別の新規会期の絶対パス。上記のPython検索パスを使用する。前会期のパスを再使用しない。

```sh
python3 -B scripts/ops/testnet12_tb1_replay_plan.py "$CHECKPOINT" "$OUT" --digest "$PIN" --node-sha256 "$NODE_SHA"
python3 -B scripts/drills/devnet_verification.py check "$OUT/verification.json" --ready
python3 -B scripts/ops/testnet12_tb1_replay.py "$OUT"
```

- 復元4台と、Archival・Prunedの各2台を使う。3・4番は無中断の対照、7・8番は途中で通常停止する。同一DBで再起動し、再接続前に全ヘッダーについて本文の有無を調べ、取得済みの本文と受理履歴を保存元と照合する。接続先はローカルの復元元だけで、ブロック再送や時計書換えは行わない。
- 通常は本文取得中に止める。取得済みの本文が空、全件取得済み、不連続なら途中再開の合格に含めない。再開後の不足数、実処理数、保存済み件数の合計を照合する。
- 選択状態の反映中を試す別会期では計画作成時に `--interrupt-resolution` を指定する。全本文を取得し、選択履歴の処理を完了する前に通常停止する。ログで反映未完了を確認し、再接続前の通信量ゼロ、履歴の再処理、受理取引、全21入力、Court、受賞前の状態を検査する。再接続後の新規本文取得は0を要求する。
- `replay/interrupt-*.json` は停止要求直前の標本であり、永続化済みの境界は再起動後の `reopened-*.json` で判定する。CPU・RSS・ディスクはDarwinの同一プロセス世代、P2Pと処理数はノードのカウンターで照合する。起動時間と再接続後の観測時間を分ける。連続採掘の速度に換算しない。
- 停止コード、原本DB・時計の不変、46件の結果・未達理由・再開条件を記録する。長期pruning、複数GCと資料解放、実再編、直列・並列の比較、通常網での再現は別に実証する。

### 複数世代の役務履歴を初期同期する場合

署名者を起動せず、通常の引継ぎ検査を通した単一親の保存履歴に限定する。
[役務会計の照合](../../scripts/ops/testnet12_tb1_role_replay.py)は、原本の初回入力一式と
選択履歴、役務支払い、最終受理子、支払者別の費用記録を使う。

1. 停止原本の複製2台の選択履歴と受理履歴をGenesisから突合する。
   `check_acceptance` で取引ごとに収録直後の子で一度だけ受理されたことを確認する。
   `fee_ledger` は同一宛先の釣銭、手数料、確認後の再使用、使用済みと未使用の全出力を追う。
2. Archival・Pruned各1台ずつを無中断、本文取得中の停止、全本文取得後の反映中の停止に割り当てる。
   `isolated_prefix` で再起動後の別プロセス、未接続、P2P送受信と新規本文処理ゼロ、
   本文と受理履歴の連続区間を確認する。再接続後の取得数はこの時点の不足数と照合する。
3. 全本文を持つ再起動2台は接続前にも、全8台は同期後に、各交代の開始権と予約、
   `read_coins` の最大64件ずつの全出力を同じ選択先・virtual DAAで照合する。
   各未使用出力の金額、スクリプト、coinbase区分、受理DAAを確認する。
   過去の役務費用の再現は、新規有償Job、実受賞や報酬決済の件数に含めない。

### C01の原資候補と生成ノードの状態

非繰延・初代1 Jobの保存点では、上の復元コマンド末尾に `--inspect-source` を付ける。
再起動した保存元とGenesisから同期した別の1台で、固定CLIの `mining moe3-source-template` を読み取る。
要求ファイルを出力する指定は使わない。両者の選択親、Original、G14、Final、初回slot 0、
予約、専用スクリプト、補助金を `templates.json` と照合する。
復元時の12観測では `producer-*.json` で生成停止とカウンターゼロを確認する。
候補の生成だけでC01・C03を合格にしない。

新規の有償会期では `EdgeDrive` が初回Finalの受理子を観測した時点で、
`first-final-receipt.json` と並べて `first-final-producers.json` を保存する。
8台のうち生成担当は先頭のpeer。前後の同期状態、選択点、取込世代が揃った行だけを当該Finalに対応付ける。
`sourceWait` は選択親の原資要求待ち、`cadence` はBASE生成間隔待ちを示す。
`draws`、`networkLost`、`producedBlocks` は起動後の累計で、個別Claimの受賞証拠には使わない。
初回Finalで終了する会期はそのまま終了する。受賞試験は新規の継続運転で、
同じClaimの公開許可、原資ブロック、受賞取引、正規受理、Ticket一回消費まで照合する。

### 8台・有償2 Jobの自然受賞を追う隔離試験

新規の非繰延会期で第5・6世代のJobを扱う制御部の手順。実ノードでの動作は未実証。
[全46項目](verification-46.md)の計画と実行条件を先に固定する。準備3,000秒、全体7,200秒の内側で
終了処理45秒を確保し、原資要求は合計3件まで。初回Finalで止める運転や署名者のいない復元試験では有効にしない。

**2 Job会期の起動と停止**

[起動処理](../../scripts/ops/testnet12_tb1_paired_trial.py)の `run_reviewed` は、固定した親プロセスから1回だけ呼ぶ。
[監視](../../scripts/ops/testnet12_tb1_edge_worker/paired_watch.py)は準備中も0.5秒ごとに停止要求と実空きを確認する。
手順の1〜4はこの処理が内部で接続する。署名権限・資金と事前の検査を持つ親が必要で、単独で使うCLIはない。

再起動後の `sourceTurns=true` では、親が [監督処理](../../scripts/ops/testnet12_tb1_edge_runtime.py) の
`supervise` に同じ監督者に属する `paired_resources` を渡す。単発用の `prepare` は併用できない。
[準備処理](../../scripts/ops/testnet12_tb1_paired_setup.py)は元の開始時刻から3,000秒以内に、
[8人の役務原本](../../scripts/ops/testnet12_tb1_paired_holders.py)と
[8台の選択点・役務予約](../../scripts/ops/testnet12_tb1_paired_selection.py)を照合する。
役務用128出力、スポンサー用46出力、支出権のない原資要求用1出力を分ける。
`runtime/setup-reservations` と `runtime/setup-wallet` の49件の入力とお釣りを順にたどり、
`runtime/setup-model` の5段階7件について原本・送信意図・応答・選択受理を再読する。
途中で応答が途切れた場合は送信済みの可能性を残し、同じ準備で再送しない。
[資源管理](../../scripts/ops/testnet12_tb1_paired_resources.py)は監督下で8台の起動引数、原資要求専用の1台、
Jobごとの入力、4席の投票用鍵の公開値、2件の予算を照合する。
[送金処理](../../scripts/ops/testnet12_tb1_paired_wallet.py)では親の開始記録、CLIの版、支払元を固定し、
各回の見積もり、予約、実行引数と選択受理を照合する。見積もりに鍵を渡さない。
最後の送金も受理を確認してから全98件のコマンドを再構成し、残高と費用が一致した時点で
`runtime/setup-cli/finished.json` を記録する。原資分割49件の費目上限は計24,500,000 sompi。
初期設定の専用2入力の費目上限は計5,554,025 sompi。
[モデル登録](../../scripts/ops/testnet12_tb1_paired_model.py)と[署名前の検査](../../scripts/ops/testnet12_tb1_paired_review.py)は、
モデル結合・委員登録・提案・投票・資本配賦を原期限内に進め、各段階の原本と送信意図を保存する。
2 Jobの起動時には、40件とPanel用2件の支払元が重複せず、原資要求が0件であることを再確認する。
G5・G6だけの運転からA02の初代共同ReadyとJob開始を判定しない。

- `RETRY_SCOPE=isolated-two-job-award-v1` をPython起動前から指定する。会期専用の非公開ディレクトリに
  全46行が未実施で計画を記入済みの `plan.json` を置く。下記のprofileのうち `genesis` はJSONの `null`。
  `root` は未作成の絶対パス、`build` は埋込commitとノード・CLIのSHA256を別途確認した候補ディレクトリ。
  [実行物の照合](../../scripts/ops/testnet12_tb1_paired_build.py)に使う `release` を事前に親に固定する。
  ビルド時に確定した40桁のcommit、`build.json` と `output.json` の各ファイルのSHA256を
  キー `commit`、`build`、`outputs` として順序を正規化したJSONのSHA256を使う。
  `output.json` には `misaka-rfc12-private-node`、`misaka`、`verify-paid-devnet`、
  `tb1-isolated-split` の4本を登録する。起動対象の自己申告からその場で期待値を作らない。
  [固定候補](../../scripts/ops/testnet12_tb1_edge_worker/paired_candidate.py)には
  commit、tree、Cargo.lockのSHA256、版を記録する。workerと手数料確認も同一のcommitを参照する。
  `preflight(plan, root, build, release=release)` は新規Genesisの作成前に一覧、サイズ、
  実行属性、ファイルの同一性、SHA256、全4本の埋込commitを照合する。
  空の一時ディレクトリで各実行物に `--version` だけを渡し、終了0、名称・版・40桁のcommit、
  標準エラーと作成物が空であることを確認する。検査前後で実行物と一覧が一致することを求める。
  Genesis確定後は原資準備前にそのGenesisで原資要求専用オプションを検査する。
- `run_reviewed` に上記3引数、`release`、`assets`、`base`、`extra_base`、`review` と
  追加の停止確認先 `stop_paths` を渡す。親は事前に別途確認した下記4フィールドを `review` に固定する。
  受け取ったworkerの要求から期待値を作らない。アダプターを差し替えられる内部の `run` は試験用に使う。
  - `root` は今回のDBの絶対パス。`driver` は[監督処理](../../scripts/ops/testnet12_tb1_paired_runner.py)の絶対パス。
  - `files` は[確認対象](../../scripts/ops/testnet12_tb1_edge_worker/paired_authority.py)の
    `review_paths()` が示す各ファイルの絶対パスをキー、確認済みSHA256を値にする。
  - `openingSha256` は `preflight` で照合した計画と実行物、確認済みの `release`、
    `calendar()` の3番目の値、両ポート起点を順に `opening_material` に渡し、
    その結果を `canonical` で符号化したバイト列のSHA256。
- [補助プロセス](../../scripts/ops/testnet12_tb1_paired_metal.py)は開始・分割・復旧・待機・運転の順で
  各1回起動する。会期の `paired-authority` に開始時刻と親PID、各段階の起動意図・準備完了・停止を記録する。
  親の交代、未確認の終了、起動意図の再利用は認めない。運転中の `STOP` と `REVOKED` はその会期を終了させる。
  監視で停止した場合は会期DBの `watch-failure.json` に最初の理由とシグナル、検査時の容量不足値、
  保存時の実空きを可能な範囲で記録する。後続のSTOP検知や定期サンプルだけで原因を断定しない。
  4台停止後に[進捗記録の照合](../../scripts/drills/paired_opening_readback.py)の
  `readback(root, trace)` にDBと起動時の `run/progress-*.jsonl` の絶対パスを渡す。
  `PYTHONPATH=scripts/drills:scripts/ops` を指定する。確認対象は4台の起動記録、役務の準備前の
  選択履歴、初回の未使用出力。中継の試行だけで選択を認めず、復旧取引の受理は別に照合する。
  [観測者だけの再起動](../../scripts/ops/testnet12_tb1_paired_readback.py)をA01で行う場合、
  通常は `runtime` のない停止点を使う。保存余力不足で起動台数0のときに限り、元の準備期限内に
  `retention_pin` で別途確認した `retention-room.json` のSHA256を指定できる。
  先に当該会期の親と補助プロセスの終了、権限閉鎖と8台停止を確認し、元の46行にひも付ける。
  不足記録と空の停止結果以外のファイル、原本の置換、worker・起動履歴、STOPがあれば中止する。
  時計を進めず、署名・生産・支払いを有効にしない。準備の再試行や無人運転の実績に含めない。
  期限は開始から準備3,000秒、運転7,155秒、停止完了7,200秒。原期限の変更や再開による延長はしない。
  [入力準備](../../scripts/ops/testnet12_tb1_paired_inputs.py)の `Assets` にSmolLM2-1.7Bのモデル、
  tokenizer、入力検査専用デコーダ、base、frameの絶対パスを順に渡す。これらのSHA256を起動前に照合する。
  `paired-start.json` を排他的に作成してから、その会期に限定した権限を取得する。
  旧会期の権限、初回専用の7プロセス用入力、延長済みの監督処理は使用しない。
- `trial.json` と `trial-spec.json` を使い、後継の公開窓をEXEC [156,162)、PANEL [162,170)、
  ROLE [284,316)に照合する。MSKPDV09のGenesis再読後、接続前に同じ計画と実Genesisで
  `verification.json` を作成する。結果の追記後も計画・契約・会期の一致を確認する。
  MacではGenesis・世代・上場の各読取時も通常ノードと同じ `node_stack_prefix()` を使う。
  主スレッドのスタック上限に余裕がない場合、子プロセスだけでソフト制限を65,520 KiBに上げる。
  原資分割前に当該Genesisで `--palw-produce --palw-moe3-source-only` の引数を解析する。
  この検査では `--devnet`、署名鍵、時計、接続先を与えず、ノード生成前のネットワーク指定検査で
  予定どおり終了することを確認する。未知の引数、別の終了理由、実行物の変更はそこで中断する。
  本番の隔離運転でこのオプションを外したり、旧環境変数だけで起動したりしない。
  同じGenesisの登録資料と契約でBlue・Greenの2入力を検査し、`job-inputs` に結果を別々に保存する。
  デコーダは入力を読むだけで、ノード・CLIの代用や署名権限の根拠にはしない。2件目が失敗した場合も
  1件目の記録を保持する。どちらかが不一致なら原資分割を開始しない。
- [支払元と役務の照合](../../scripts/ops/testnet12_tb1_paired_inventory.py)は起動処理に含む。
  初回復旧前にGenesisの33公開鍵と委員の割当を復元し、各bondの所有・運営用16鍵を照合する。
  モデル準備と2 Jobの手数料用に3個の独立した会期専用鍵を作る。秘密鍵は会期の外へ出さない。
  `paired-inventory.json` に支払元、各鍵の公開部分のハッシュ、入力・計画・上場内容のハッシュ、
  モデル8項目とworker40項目を記録し、照合用の同じ内容を親が保持する。
  modelBindingを含む計49件を検査し、割当額、支払手数料、採掘報酬を別々に記録する。
- [未署名準備](../../scripts/ops/testnet12_tb1_paired_opening.py)で8候補すべての空の保管先を確認し、
  開始記録を排他的に作る。鍵作成後に `--existing-only` で公開部分を再読する。
  途中失敗時はその会期を保全する。別の鍵で再開しない。初代と後継6世代の要求、保管設定、
  Blue 282の予測計画などのSHA256を `projection.json` にまとめ、親でもそのSHA256を保持する。
- [初回4台](../../scripts/ops/testnet12_tb1_paired_startup.py)は同じ親が起動・停止する。
  親の `heartbeat(watch)` は隔離専用の探索プロセスを返し、退出時にそれを停止するコンテキスト。
  DAA 41とBlue 282・仮想DAA 141で、未使用のGenesis 17出力と4台の選択状態を照合する。
  事前計画と同じ入力で再計算し、役務用41〜44と復旧用40・鍵登録用45〜48の独立性を
  `reserved-inputs.json` に記録する。出力量は分割前の見積で、署名権限と受理は別途確認する。
- 初回の探索プロセスが終了したことを確認し、[初回受付](../../scripts/ops/testnet12_tb1_paired_admission.py)の
  `fund_connected` を親から呼ぶ。固定版、予測計画と予約のSHA256を照合する。
  監督中の4台から選択枝、17出力、未処理取引を再読し、8候補の所有者と役務用の計16鍵と各原期限を
  すべて検査する。各候補の署名前に意図を排他的に保存し、署名後は通常のCLIで8件を再検査する。
- 4入力を1件ずつ16出力に分割し、収録、受理子、手数料とcoinbaseを確認する。
  [初回復旧](../../scripts/ops/testnet12_tb1_paired_recovery.py)では、4台の69件の原資候補と
  受付直前の検査結果を照合する。前任3席の署名を集め、復旧の証明書と4席の鍵を登録する。
  役務順はoperatorに従い、支払元は所有者番号から復元する。送信済みの取引に対しては同じ取引IDと
  署名済み本文を追跡する。不明な結果を再送しない。分割・復旧・後続分割の探索は各段階の終了時に停止する。
- 後続4入力の分割と継続委任の後、`open_after_keys` の資金・役務のSHA256を照合する。
  追加4台での確認後、初回4台を停止してから8台を再起動する。
  A01の停止DBだけを照合する場合は[8台の再読](../../scripts/ops/testnet12_tb1_paired_readback.py)を使う。
  初期準備の時計と3,000秒の原期限を維持し、署名・生成・時計進行を行わず同じ8台のDBを開く。
  24件の委任、委員構成、175出力と残高を照合し、全台の停止記録を保存する。
  この再読の結果を有償workerの運転や推論用の保存容量の合格に転用しない。
- 8台の再起動後、実ファイル、実行前からの参照、二つの読取結果と手数料を再照合する。
  `inventory.prepare(watch, cfg, wire, native, funded, peers, source=source, staged=staged_inventory)` は再検査済みの
  `source` を受け取り、同じ入力と算出した計画を返す。旧会期の固定パスで入力を再作成しない。
  再起動後の8台の識別子と順序、支払元と配賦目的を照合する。欠けた鍵は再生成しない。
  復旧・原資分割の受理記録、各候補の役務承認、保護した174出力を再確認した後に
  `paid-input-plan.json` を渡す。鍵・手数料の準備や記録の保存だけでは入金済みと扱わない。
  `inventory.prepare`、組み込みの `paired_resources.Resources`、`runner.run` は同じ監視と権限を使う。
  親は `approve_pair(bridge=..., owner=...)` で、この会期の範囲を独立に照合し、
  専用ディレクトリと `approval.json` のSHA256を返す。起動前に承認の入口がなければ停止する。
  受渡し後も監督者による `bind`、1回限りの `consume`、継続中の `current`、終了時の `close` が必要。
  承認と消費記録には元の会期・台帳・登録・親・費用・役務の対応を残す。途中で書込みに失敗しても再消費しない。
  [時計の照合](../../scripts/ops/testnet12_tb1_edge_worker/paired_horizon.py)はG5・G6それぞれの
  [受付時の条件](../../scripts/ops/testnet12_tb1_edge_worker/paired_clock.py)に従い、Finalの収録と受理子を区別する。
  起動記録は異なる12 PID、期限前の記録、一貫したファイルと内容を要求する。受賞2件を確認した後も
  `paid-parent-result.json` は暫定結果。Heartbeat、12プロセスと8台の終了、監視の終了、
  元の計画と受賞・停止記録の再確認後にだけ `paired-closed.json` を保存する。
  中断時は既存記録を保持し、新規会期で試す。終了後は必ず全46行を報告する。
  終了記録で成熟、UTXO決済、再投資、並列運転、公開再現を合格にしない。
- `job_plan.paired_preview` はGenesis・資材情報とeconomicsから日程と必要量だけを試算する。
  実行版が違う場合は `sameBuild=false`。この出力は起動・署名・資産操作の権限を持たない。
  実運転の `derive` は候補の版が一致しなければ拒否する。

1. 監督処理の読込前に `RETRY_SCOPE=isolated-two-job-award-v1` を固定する。
   `testnet12_tb1_edge_restart.observers` の8台再起動時に `restart=True, source_turns=True, verification=path` を指定する。
   `path` は会期専用の非公開 `verification.json` の絶対パスを表す `Path`。台帳の `profile` 文字列内のJSONに
   `DB`（会期ルートの絶対パス）、`native`（実行版のcommit）、`genesis`、`jobs=2`、`maxRequests=3`、
   `limits=[3000,7200,45,5554025]` を保存する。最後の値は初期設定の専用上限（sompi）。worker・providerの費目上限も適用する。
   46行の条件と計画、会期名、実行条件を固定し、監督開始時と終了時にも照合する。結果と証跡を追記できる。
   2 Jobの各工程で8台の選択状態、入力のロック・他用途の予約、未受理の先端での使用を再検査する。
   供給者への委任時は現世代の権限を検査し、交代後の受賞手数料は元の契約と費目で照合する。
   各Finalの受理子で、同じClaimの受賞記録・原資出力・引落しが空であることを8台で照合し、
   `runtime/drive/pre-award-<Claim>.json` に保存する。RPC未取得を「受賞なし」に含めない。
2. Final後の空いた選択親で、Heartbeatの許可が閉じ、送信記録が同じ親子を指していることを確認する。
   生成担当1台に限り `run/floor-parent` を最長15秒開く。終了時に新規受付を閉じる。
   要求が未公開なら初回と30秒経過後の確認は6秒、それ以外は0.25秒を目安に待つ。
   0.1秒間隔で確認し、CLIの同一親5秒後の再確認を初回に収める。BASEの残り待機時間が生成機会を超える場合は
   次の選択親へ進める。すでに要求があれば15秒まで監視する。タイマーはすべて元の運転期限内で用いる。
   生成担当が完了権を確保した場合は同じ親のHeartbeatを発行しない。親が動かず完了権もなければ
   `source-turn-<親>.closed` に観測した生成器の状態を残す。時間切れだけでは落選と判定しない。
3. 当選時は会期枠と予約枠、要求の原本、元のClaim・試行・EXEC・slot・予約、生成ログと選択原資を照合する。
   `source-turn-<親>.selected` の直後にその原資を親とする受賞取引を一度だけ搬送する。
   途中で空のHeartbeatを挟まない。終了未確認や親の変更があれば運転を止め、許可・提出記録・ログ・DBを保全する。
   中断した権限の再利用、提出記録の上書きによる復帰、原期限の延長は行わない。
4. 受理子で8台の資金出力、受賞額、仕事・Ticket消費を確認し、`award-<Claim>.json` を保存する。
   第7世代では2件とも選択枝に残り、仕事・予約・原資出力が別であることを再検査して `paired-awards.json` を保存する。
   [会計の照合](../../scripts/ops/testnet12_tb1_award_accounting.py)は通常の非繰延契約に限る。
   受理時と第7世代の両方で、購入費、LP、Panel、BFTの留保、POSITION配分、未配賦額と期限後Burnを最小単位で突合する。
   原資の版に従い、v2では役務費、約定時の準備金または期限後Burn、釣銭のID・額・宛先を追う。
   釣銭も元出力の受理DAAを維持する。両Jobで原資や釣銭の共有を認めない。
   `terminalAccounting` に受賞DAAの決済位置と実UTXOを別々に残す。決済位置や原資の残高だけでは
   採掘者への支払い、成熟、再投資を認定しない。役務ごとの実入金と市場の実取引も別途確認する。
   ここまでの記録はC01の照合用。報酬の成熟・解放、決済UTXO、再投資、無人後続Jobと公開再現を別々に判定する。

5. `paired_parent.Parent` は元の起動記録、動作中のHeartbeat、対象8台、準備中の独立承認を照合する。
   従来の5工程に加え、各Jobの受賞手数料3入力を個別に確認する。第7世代の同一選択点で全10工程と2件の受賞を照合し、
   Heartbeat終了後に12個のworkerの起動順・実引数・終了状態・停止要求を確認する。台帳と原資要求数の再照合を経て
   `runtime/paid-parent-result.json` を一度だけ書き込む。`sessionComplete` の範囲はこの継続試験に限る。
   `qualification`、`settlementVerified`、`publicReproduction` はいずれも偽のままにする。

**認証済み後継と一回限りの開始（A09〜A11・B06・B07）**

RFC 0006 §9.5・9.6の復旧期間を持つ隔離会期で、[観測処理](../../scripts/ops/testnet12_tb1_start_receipt.py)を
各世代の `TB1CHO01` の受理子で実行する。`RoundCapture` が受理済み4件の `TB1KEY02` と
前任3席の `TB1HCR01`、開始取引の本文と受理先を照合した上で、8台の
`getPalwStateProof` から `kernel-aux-v32` の表212を再計算する。署名検証は通常の合意受理に従う。
受理子のヘッダーが収録後の状態を参照するため、次の4時点を使う。認証の受理子が開始ブロックなら同じ開示を再利用する。

| ヘッダー | 確認する状態 |
|---|---|
| 認証ブロック | 対象の後継認証、開始権と次の予約は未作成 |
| 認証の受理子 | 元のROLE結果、4席の鍵、認証者、日程と規則、原期限に結びつく未消費の開始権が1件 |
| 開始ブロック | 同じ認証、同じ未消費の権利、前任の予約。後継の開始記録はまだない |
| 開始の受理子 | 同じ権利を収録ブロックとそのDAAで消費。後継の予約と索引、親、4席、交代記録と現行世代が一致 |

開始時点のDAAを役務開始からの相対値に直し、通常は `[0, normal_until_offset)`、
非常復旧は `[from_offset, until_offset)` で判定する。空白期間と排他的上限以降は拒否する。
後続の費用委任前に `generation-N-restart.json` を保存する。8台の不一致、証跡の欠落、同じ権利の再使用で観測を中止する。
実際のBFT全席停止、非常復旧、再編による権利復元、後続の有償JobとFinalは個別に実測する。

復旧窓を使う会期では第7世代の開始を直接の子が受理すると、同じ運転中の
[RoundCapture](../../scripts/ops/testnet12_tb1_trial_rounds.py) が `generation-7-handover-chain.json` を作る。
第1〜6世代の認証と第2〜7世代の開始権消費・開始記録の計18件を、保存時のSHA256と照合する。
Genesis、8台、各取込世代、直前の役務と後継、受理先、原期限、開始権の一意性を[連続して検査する](../../scripts/ops/testnet12_tb1_start_receipt.py)。
第6世代までの記録と第7世代の最初の鍵だけでは6交代にならない。
`recoveryGenerations` は開始の収録DAAが非常復旧期間内だった世代を表す。
B06の全席停止・鍵と投票RPCの遮断と有償Final、A09の有償処理と次の準備は別の実測を必要とする。

**役務報酬の受取先と支払い（C03・C04）**

2 Jobの第7世代で、[役務支払いの観測処理](../../scripts/ops/testnet12_tb1_service_payments.py)が
`terminalAccounting` の各Claimに `servicePayments` を記録する。対象は通常の有償G14で、
この会期のEXECに受取先3件、承認時に選出1席の責任引受がある契約に限る。
8台の選択点、起動世代、契約と合意済みの本文を照合する。署名の有効性は通常の合意受理に従う。

1. 受理済みのEXECとG14から、承認したactor、同じbond、受取先の指定を照合する。
   受賞ブロックのヘッダーは原資時点の状態、受理子のヘッダーは受賞直後の状態を参照する。
   両方で台帳の表212を読み、元の役務期間と権限、BMR1の期間指定、BFT受取先の順序と端数を照合する。
   元の計画がない場合は留保額を残し、後継の受取人に付け替えない。
2. 各ヘッダーの状態ルートから `pending-payouts-v32` の全行を照合する。
   各ブロックで先頭8行までが支払われ、その後に新しい配分が入る。支払後の同じキーへの再登録と、
   9行目以降の前残高への加算を区別する。配分と同じ宛先への追加額が説明できない場合は照合を止める。
3. 支払ブロックでは、順序付き一括出力の位置が一意になること、受理子の親と受理IDのルート、
   観測時のUTXOの額・宛先・coinbase属性・受理DAAを確認する。2件の受賞が同じ出力に合流した場合は
   各配分を合算し、出力額を超えないことを確認する。受理前の残りは `awaitingAcceptance` に保持する。
4. `allocatedOutputsPresent` は配分済みの役務受取先すべてに対応する未使用出力が観測できた場合に限る。
   `allocatedOutputsCovered` はさらに決済位置が全出力の受理子に達した場合に限る。
   旧契約ではDAAとBlue、退役後は同じ世代のnative safeブロックのDAAが受理DAAより進んだことを確認する。
   支払先の未使用出力が消えた場合は、支出先・再投資を別途追跡する。
   これらの値はBFT留保分、採掘者のPOSITION、成熟、早期・重複支出拒否、全体決済の合格を意味しない。

**保存予約と原資要求の診断（B04・B15・C01）**

再起動時の `runtime/retention-room.json` は既知の1試行分と現時点の実空きの比較で、拒否時も記録する。
起動時の予測消費量を加えない。実行時の必要量はノードが個別に見積もり、未反映の予約も含めて検査する。
監視中は実空き12 GiBの停止条件を維持する。

原資ブロックを選択しなかった区間では、親の一致を再確認して `source-turn-*.closed` を記録する。
`producer.retentionUnavailable` は保存処理の保留を示す。これだけで容量不足を断定できない。
[保存予約の読取処理](../../scripts/ops/testnet12_tb1_retention.py)は、当該プロセスの提示開始から終了時の読取までのログを検査する。
`retention.reservationWarnings` は通常稼働中の予約拒否行数、`stoppingLines` は終了処理中の件数。
`peak.missingBytes` は通常稼働中の最大不足量で、当該試行を含む未反映予約に保護量を加え、実空きを引く。
ログ範囲、SHA256、最大不足行の位置を保存し、元の文字列やローカルパスを転記しない。
区間の上限は16 MiB。途中行、長過ぎる行、差替え、上限超過等は `coverage` を確認する。
警告を個別Jobに帰属させず、警告の件数や不在で落選、受賞、資料の保管完了を判定しない。

停止後の単一ログは次の手順で読み取れる。全体読取は64 MiBまでで、読取が不完全な場合は非ゼロで終了する。
この操作は署名や会期の再開を行わない。

```sh
python3 -B scripts/ops/testnet12_tb1_retention.py "$SESSION/runtime/node-1.log"
```

### 準備中の時計と実時間の記録

上記の2 Job設定でDAA 1454より前の単一親Heartbeatだけに
[時計制御](../../scripts/ops/testnet12_tb1_edge_runtime.py)の `paired_tick` を使う。
仮想DAAが選択DAAより1高い場合、同じ親の初回は1 msの更新要求で採掘者を起こす。
両者が同じ場合は選択ヘッダー時刻に120,000 msを加えた時刻を目安とし、1回の更新を最大120,000 msに収める。
途中の更新後にも8台の応答を確認し、同一親の提出・伝播と許可を再検査する。
時刻の起点、100倍上限、更新回数の上限、各期限、実際のスロットの判定は変えない。
通常の仕事ブロックとDAA 1454以降には既存の更新処理を使う。

選択DAAと仮想DAAが同じ親の初回で、取消可能な空ブロック許可が有効なときだけ、
[隔離採掘者の通知](../../kaspad/src/palw_heartbeat_miner/private_heartbeat.rs)を要求する。
採掘者が当該親と仮想DAA専用の要求を取り除き、新しい `heartbeat-slot.json` を返した場合、
その絶対時刻 `opensMs` が次の1回の上限内に収まれば、同じ親と同じ許可で1回だけ参照する。
未応答、以前の応答、上限外の場合は元の手順を使う。応答と要求の不整合、記録の差し替えは検査で止める。
毎回の更新前に提出済みの子、取消、到着した取引、許可と実時間の上限を再確認する。
通知だけでのブロック生成・採掘許可・時刻変更は行わない。

`pace-*.json` の `pairedClock` は当該制御区間に限った累積値。
完了した更新回数、短い通知回数、中間更新回数、要求した時刻の増分（ms）、上限待ち・8台応答待ち・提出待ち（ns）を残す。
`slotRequests`、`slotReports`、`slotSteps` はそれぞれ通知要求、新しい応答の確認、実際に通知時刻まで進んだ更新の件数。
各区間で仮想時計の進み幅と経過した実時間の両方を選択DAAの増分で割り、残り時間と100倍上限を別々に評価する。
`remainingMeanMsPerDaaExclusive` は準備時間の残り（ms）を目標までの選択DAA差で割るための分子と分母。
この平均未満でも、配賦・署名条件の再確認、worker起動が期限内に収まることを別途確認する。
ヘッダーの時刻差や試算を、実時間の短縮や役務の稼働実績に読み替えない。

`completedSteps` は監督処理の前後の検査を通過した親ごとの累計を示す。新しい要求の有無で
`send` と `quiet` に分け、直前の取引の受理を照合する場合は `+receipt` を付ける。
連続する観測の差を取り、4分類の `count` の差の合計が `steps` と一致する区間だけを比較する。
各値は単調時計のナノ秒で、前提検査、選択子までの進行、収録記録、受理照合と保存、委員会と世代の確認、
支払・準備などの後続処理、観測保存と終了検査の順に
`precheckNs`、`advanceNs`、`recordNs`、`receiptNs`、`committeeNs`、`followNs`、`finishNs` を読む。
`pairedClock` の待ちを含む区間があるため加算しない。親の処理外での準備や未完了の最終処理は集計外とし、
会期全体には元の `elapsedMs` と停止時刻を使う。旧会期の欄欠落は内訳未観測とする。

各観測で8台それぞれに `getPalwStateCarriage` の先頭1,024バイトを要求し、選択親・root・取込世代を再確認する。
ノード側の再利用を調べるときは、対象モジュールのtraceを有効にした区間で
`[palw-carriage] block=… prefix_reused=… total_bytes=…` をノード別・ブロック別に数える。
これは成功応答の内訳で、要求失敗・欠測を含まない。旧ログの巻き戻し件数から再利用率を推定しない。
同じ親でもDB書込・読取元変更・取込・仮想世代変更時には再取得する。GC2を設定した構成（発効前を含む）、履歴確認が必要な契約、
保存点からの復旧、別のページには適用しない。処理時間・機材負荷と全台の結果一致は別に測定する。

受理記録の取得では、8台それぞれの同一照合中に限り、ハッシュ指定で取得したブロックの本文を再利用する。
全取引のID、署名を含むハッシュ、本文ルートを検証してから索引にし、要求された取引ごとに全ページ・全マージ元と
実際の選択先端を確認する。別の親、別の観測者、再読、再起動に索引を持ち越さない。
停止・時計・権限などの文書は毎回開き直し、途中での変更、別名参照、所有者・権限の不整合で停止する。

現状の第5世代の起動にはDAA 1454以降の実配賦が必要。初回用の専用枠は1件限り。
新しい起動手順を固定する前に、連続した `pace-*.json` を `calendar_check.wall_projection` で検査する。
別の時点への試算では採取時の基準を `recorded_prepare_daa` に指定し、記録を書き換えない。見積もりは許可や合格の根拠にしない。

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

### 初代の自然受賞を観測する新規隔離会期

`isolated-first-award-v1` は新しいGenesis・専用原資・全46行台帳に限る。開始時点から同じscopeと `sourceTurns=true` を固定し、初代1件だけの承認・監督・7 worker・8台を照合する。従来の `isolated-first-final-v1` は引き続きFinal受理で終了する。第5・第6世代の配賦を初代に転用しない。

初代Final受理子で5保存点、8台の事前会計と費用を記録する。初代の原期限と役務のまま、ほかの収録予約がない親で通常の生成ノードに排他的に渡す。自然選出と生成ログ、原資の専用出力、受賞3取引、受理子、同一Claimの仕事と予約の消費、8台の残高を再検査する。要求は合計3件以内。会期は準備3,000秒、運転7,155秒、停止込み7,200秒以内。終了時の観測は初代Finalと受賞を分け、成熟・決済・再投資・無人継続・公開再現は別途判定する。停止データを再署名に使用しない。

初代の隔離有償会期で自然受賞まで進める場合、既存の隔離用原資要求キューと `MISAKA_PRIVATE_SOURCE_ONLY=1` を使い、生成ノード1台にだけ `MISAKA_PRIVATE_FLOOR_PARENT` を追加する。固定した隔離ビルドで起動時・実プロセス・支払準備時の検査を行う。FastFinal600発効を要する `--palw-moe3-source-only` との混在を拒否する。公開発効条件、通常の資金確認、乱数、抽選、提出、受理確認は維持する。要求数と実抽選数を分けて記録し、生成待機のまま要求枠が尽きた場合は自然落選に数えない。

初代1件の受賞試験では、原資要求が届いた親の生成待ちを最大180秒とする。2件運転の15秒、要求が無い親の短い確認、会期の運転期限、上限3要求、元の台帳期限、空き・署名・停止の監視を維持する。別の親への再送や抽選の代行は行わない。生成担当の完了通知が届けば直ちに選択枝・原資の検査へ進む。

#### 初代の抽選と受賞取引を終了時に再照合する

初代G14の即時契約では、[終了時の監査](../../scripts/ops/testnet12_tb1_first_award.py)がFinalの受理済み本体から232 Bの参照を復元する。元の試行、EXEC、slot、予約について、生成要求、会期枠、原資枠の3原本と照合する。生成ノードのログは開始時のファイル識別子と開始位置、選択時の長さ・SHA256を使って同じ区間だけ読み直す。後からの追記は含めない。区間の置換、切詰め、他の親の混入、複数の提出を拒否する。

[生成器](../../kaspad/src/palw_producer.rs)は直近64種類の候補について、時刻とnonceを除いて求めたハッシュごとに次の抽選番号を保持する。これはプロセス内の記録であり、再起動と対象外になった古い候補には引き継がない。抽選ログの `template` と `bucket` を組にして記録する。[読取結果](../../scripts/drills/paid_session_rewards.py)の `drawCoordinates` は当該要求の識別できた件数、異なる組の数、重複数、旧形式で識別不能な件数を示す。全行が旧形式の場合は表示しない。この件数から統計的に独立な抽選数は推定しない。

当選、提出、提出完了で候補と抽選番号が一致し、対象の原資ヘッダーのnonce上位42 bitが同じ番号であることを照合する。原資のcoinbaseとその次の受賞ブロック、受賞ブロックの全取引と受理記録を再読し、受理順序と署名済みの取引ハッシュ、専用出力の宛先・金額を確認する。受賞前の会計、受賞、成熟、決済、再投資、次Jobの記録を区別する。旧会期の欠けた記録は補完しない。

#### 初代受賞後の役務入金を確認する

`isolated-first-award-v1` では、受賞を受理した時点の `first-award.json` を固定する。その時点でPanelやBFTへの配分額が待ち列に載っていても、まだ入金とは判定しない。[追跡処理](../../scripts/ops/testnet12_tb1_first_delivery.py)が8台で受取先ごとの繰越額と新規配分額を照合する。1回に先頭8件が支払われるため、最後の対象者が何回目に含まれるかを求める。対象者がなければ先に進めない。元の会期、初代の役務、時計、予算の範囲で通常のハートビートをその回数だけ進める。追加の要求や取引、途中の世代交代、期限超過があれば追跡を中断する。

支払いを収録したブロックと、それを受理した選択枝上の直後の子を区別する。8台で当該出力の宛先、額、受理DAA、未使用状態と決済範囲を照合する。停止後に `first-service-delivery.json` から代表1台の読取応答を順に再生し、保存した選択枝、受賞時点の原本、監督結果との一致を確認する。BFT保留分は入金額に含めない。出力の存在と決済範囲は個別に記録し、支出許可、Miner報酬の成熟、全配分の決済、再投資、後続Jobの合格は別途判定する。

#### 役務報酬を通常workerが原資に選べる年齢まで追う

初代受賞と第5・第6世代の2件を対象とする有償隔離会期では、[原資予約の前](../../scripts/ops/testnet12_tb1_paired_startup.py)に4台の設定を読み、分割後と再起動後の[8台の合流](../../scripts/ops/testnet12_tb1_edge_restart.py)で再読する。各時点で同じ選択先端、仮想DAA、Genesisと設定を確認する。現行の有償隔離設定の基本期間は1 DAA、長期とアンカーなしの期間は600 DAA。これは当該会期用の期待値で、他網や他の契約には適用しない。`opening.json` と前後の `observer-report.json` に `coinbaseSpendPolicy` を記録する。初代Finalだけを観測する旧モードではこの記録を求めない。

通常workerの新規予約は、選択枝上の未使用coinbaseごとに受理DAAと仮想DAAを比較する。アンカーによる短縮を仮定せず、[ノードの設定表示](../../consensus/core/src/palw_user_views_v1.rs)の `getPalwFenceSchedule` で `view=fence-schedule` と空のキーを指定する。`coinbaseSpendPolicy` のGenesis、基本期間、長期期間、両者の最大値を確認する。現行試験はこの項目のある候補を使う。旧記録に不足する値は別網の既定値から補わない。

[初代Finalの観測](../../scripts/ops/testnet12_tb1_first_award.py)は8台の設定を照合し、受理時の仮想DAAに最大期間を足した下限と当期の排他的期限を `first-award-start.json` の `serviceAgeWindow` に残す。期限内に年齢条件を満たせない場合も受賞と入金の試験は続ける。これは到達不能な期間を識別する下限であり、届く見込みがあっても当選・支払い・成熟を保証しない。

[入金後の観測](../../scripts/ops/testnet12_tb1_first_maturity.py)は支払いごとに実際に受理した子のDAAを起点に計算し直す。全出力が確認でき、最も遅い到達点が初代の期限内にある場合だけ、元の監督・時計・予算の範囲で進める。到達済みなら余分なブロックを作らない。未入金、当期外、年齢到達を区別し、出力の再読と決済範囲を8台で照合して `first-service-age.json` に記録する。停止後に保存応答と各子の観測を再照合する。第5・第6世代の2件運転では第7世代の終点で各受賞の `terminalAccounting[].serviceAge` を読む。

年齢条件だけでは支出できない。元の権利、受取人、未使用状態、予約、上限、署名、次のJobでの受理を別に追跡する。繰延契約のCourt終端と経済成熟、決済範囲、実際の再投資は個別に判定する。初代の期限を越える検証は、同じ原資と責任を引き継ぐ複数世代の会期で計画する。初代限定の権限は延長しない。

#### Minimal v2の即時配分から後続Jobの支出を照合する

後続Jobと再投資の[自動照合](t13-market-rewards.md#follow-income)には、同じ会期の未使用時の証跡とSHA256、対象workerのP2P IDを使う。[成熟前から監視](t13-market-rewards.md#live-reinvestment)する場合は、未使用の時点を保存してから支出を追う。`--follow-worker` で後続Offerと後続Claimの両方を省く場合は、単独の予約に対応する署名済みJobから候補を求め、選択枝の受理を照合する。後続ClaimのFinalも確認する場合は `--successor` を指定する。照合に必要な入金記録・予約・署名済みJob・再支出の観測記録は、[4台の観測器](../../scripts/drills/isolated-resident-controller/acceptance/README.ja.md)でも初回検出後に消失や置換がないか監視する。

[入金観測](../../scripts/drills/t13_payment_reuse.py)で同じ会期の4台または8台（`--eight`）に対し、対象Claimと `--service-recipient` を指定する。未使用時と支出後の両方で同じ `--service-custody` と `--worker-policy` を照合する。費用の払い戻しは受取人を指定しない別の照会で確認する。同一人が両方を受けても、役務収入に計上できるのは元のBFT席に配分された分だけである。

[即時配分の照合](../../scripts/drills/t13_immediate_income.py)は、選択された受賞ブロックとその最初の子から配分前後の状態を読み、元の割当期間・権限・席順から受取額を再計算する。待ち列がある場合は最初の子と支払ブロックが異なる。BFT保留分、他人の席、払い戻し、後の市場取引を混ぜない。繰延契約は元の成熟記録で判定する。

支出後は未使用時の記録とハッシュを `--previous` と `--previous-sha256` に、保存したJobと収入原本を `--packet` と `--income-journal` に指定する。受理したJobは `--offer`、その後のClaimのFinalまで確認する場合は代わりに `--successor` で指定する。[再投資の照合](../../scripts/drills/t13_reinvestment.py)で同じ入金出力を予約・支出した記録を確認する。支出権限、無人運転、全配分の決済、MOE3市場の約定は別に実証する。
