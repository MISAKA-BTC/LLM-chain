# 7登録のDevnet実動記録

**2026-12-16　目標改訂　最小ディスクでの Testnet12 公開前検証**　[必須条件・公開後の一覧](../maintenance/testnet12-release-checks-1216.md#最小構成での公開前判定)。旧目標の6有償モデル同時実動、大規模負荷・Archival IBD・長期保持・24時間・7日運転は公開後に移す。実走は1モデルの連続2新規Claim、4台Final、自然受賞、報酬拘束・決済と無人後継に限定。Linux型検査・回帰、4台起動条件、資産保存・二重支払い防止、Fence、最小復旧、Court・GC2・TB1は必須。既往の例外やDAA到達を合格に数えない。現行RFCの公開条件との未解決事項も同表で管理。未配備。

2026-12-16 JST。基準ソース faba3e2df、公開版の読取元 2b67d21d6。既存の公開切替候補 d423c70c4、固定版573fed011、終了した隔離会期を変更しない。

## 登録別台帳

[公開4台で確認した全IDとroot](../evidence/palw/devnet-seven-1216/registry.json)。選択DAA 30,783、評価30,784。照会の前後で同一の選択hash・import世代・profileを確認。名称は旧配布記録を使用し、IDとrootで照合する。7件すべて採掘認可false、有効なYESなし。現行epoch配賦行は未観測。旧registryのtier値は履歴用で、現行係数の実測には流用しない。

|対象|公開ID先頭|現状|新規有償Jobから決済までの実証件数|自律後継|600秒同時運転|
|---|---|---|---|---|---|
|Qwen2.5-1.5B A16 2M|74c67e63d9c0|旧A16、TIR未登録、Active|0/2|未実証|未実証|
|SmolLM2-135M|7a2616b4b132|TIR・結合済、Active|0/2|未実証|未実証|
|Qwen2.5-1.5B family A16 2K|7d7e3d052324|旧A16、TIR未登録、Active|0/2|未実証|未実証|
|Llama-3.2-3B-Instruct Uncensored|b4a2ba784ae3|TIR・未結合、Active|0/2|未実証|未実証|
|Qwen2.5-1.5B A16 8K|ebf44d0aa09f|旧A16、TIR未登録、Active|0/2|未実証|未実証|
|PALW-BASE-0|f1c5635c6e47|復旧専用、Active|対象外|復旧未検証|対象外|
|SmolLM2-1.7B-Instruct|f7e457115a24|TIR・未結合、Dormant { since_daa: 15000 }|0/2|未実証|未実証|

この件数は新しい同時検証会期で証拠の揃った件数である。公開履歴上のClaim件数とは区別する。BASEはRFC-0020の時計・復旧の範囲に限定する。下記の判定は隔離検証に限り、旧会期や公開候補の時間判定を変更しない。

## 依存関係と通常経路

[通常の処理順](testnet12-cycle-dependencies.md) と[原則](../PRINCIPLES.md)、RFC/ADR 0004・0007・0008・0011・0012・0014〜0017・0020を使用する。

| 段階 | 入口と必要な証拠 | 現時点 |
|---|---|---|
| モデル | 旧ID・artifact・整数実行・tokenizerを照合。TIR inventory・container rootとは別管理。別IDの登録は元IDの受賞に加えない | 非BASE6件のうち3件は旧形式。2件は結合未確認。結合1件も実行未確認 |
| 採択・配賦 | MAD2原期限、委員・BFT票、選択親、BaseCompatible、停止・廃止、現行1.0、MOE3と実効資本、費用UTXO・署名枠を採掘前と提出前に照合 | 公開の旧期限28,714は満了。新たな隔離会期では正規の初期設定が必要 |
| 有償実行 | 通常 mine-paid-series でTB1/VSS、ROLE、EXEC、整数推論、TicketとDAG選択を追跡。未当選・拒否を含め全試行を保存 | 相対後継を初回起動前に解決できない不具合。署名前の割当・先行Jobの照合を実装、実行検証中 |
| 検証 | 選出Panelによる独立完全再実行、G14、GC2、資料・反証・Court、4台の同一ClaimとFinal、自然受賞の同一系列を照合 | 既存会期の再読で代替しない。未達 |
| 経済 | 受賞時の拘束、後続アンカーと元期限、安全な決済位置、POSITION・支払先別の明細、UTXOと会計を追跡。次Jobは先行決済と並行できる | 別系列や欠測を誤集計し得るためinspect-rewardsを修正、実行検証中 |
| 連続性 | 6モデル同時の通常Minerの実推論開始を同じ単調時計で測る。各2周期には3つの開始点が必要。停止・異常・期限超過の間の他5件も追う。再起動・IBD・reorg・世代交代で再照合 | 未達。加速時計による期限検査と実時間を区別する |

## 試験記録

- 14:42、4台の同一選択点で7登録を照合。外部の feedback-1216/devnet7/real01.json のSHA-256は上記JSON内に収録。これは公開側の入力調査である。
- 14:44、tests01.logはGenesis試験のモジュール名誤りで失敗。tests02.logは正しい test_gc2_rolling_genesis を含む30件成功。tests03.logは関連6スイート93件成功。Rust実行試験と無人実動は未判定。
- 前回の plan31 は独立genesisの予約済み、bootstrapのOpenSSLで終了1。今回の check_genesis_openssl は既存の互換検査でHomebrewのOpenSSLを選択した。実鍵の作成・送信なし。旧承認の最大2 Jobを新会期に流用しない。

## 12月16日 15:01 JST の切分け

- [配布ファイルの確認](../evidence/palw/devnet-seven-1216/assets.json)。SmolLM2 135M と 1.7B、Qwen 8K の3ファイルは実サイズ・SHA-256が保存した配布revisionの記録と一致。別のQwen（a8c4e53e…）はgraph-v5@512の旧ファイル。2K・2M・Llamaは同一資材未確認。ファイルの一致は、台帳のTIR結合、技術互換、投票、採掘許可を示さない。
- `config/paid_devnet.rs` のMSKPDV02〜08が受け付けるTIRカードは1件で、固定値は f7e45711。135M用TFO3の別Genesisを混ぜない。1.7Bは[旧I32再実行](../evidence/palw/t12-smollm2-instruct-local-replay-2026-12-02.json)がある。今回は開始前。旧A16からの変換でクラスIDが変わる場合、元の登録に加算しない。
- 新規MAD2CD01は `palw_qf1.rs` のReadoutBindingで残差I16、`decoder_spec.rs` の有償HEX64で最終残差I32が必要。同一値で同時に満たせない。CLIの提案・投票と合意側の登録時照合を維持。既登録TIRのMAD2HX01には別の経路がある。既存契約では未登録のものを既登録として扱わない。
- 3e99c54a4 は4台で共通の選択点とprofile・委員・採択・認可・結合を照合。1c498886c は相対後継の未解決時に待ち、既存の割当・系列・署名済み登録・選択EXEC・Originalを再照合。`successor-of-job:N` は有限のIndividual follow_on専用で、承認済み先行受賞を必要とする。初回のJob生成や無制限運転は未実証。
- 142121c4b はA16のクラスID、inventory、artifact digestを分けて照合。外部pinは出所の独立確認が必要。cc6b97620 は登録者のいない隔離Genesis専用で、既存のtag175の準備だけを行う。登録者署名が必要な場合は拒否。搬送には別の手数料署名と台帳収載が必要。
- 370bd72e2 は `mine-paid-series` の `modelIds` を各Jobの `accepted` と関連付け、4台の有効な決定ブロックを起動時に検査する。任意の `fleetRegistry` は上記registry.jsonのpathとsha256。指定時は有償6件すべてのJob枠が必要。従来の最初の1組で全終了する問題を修正。複数モデルの `--award-report` は各モデル2件を確認して終了する受賞専用観測。後続決済を含む本運転に使う場合はこの早期終了オプションを外す。実動での障害分離は未確認。
- 64b975ded と955f92456 は `testnet12_dag_parallel.py --capture-miners DIR --fleet-review PLAN [--fleet-capture FILE ...]` を追加。PLANは登録7ID、6件のreviews、genesis、network、bootId、sourceCommit、workerSha256、clockMode、windowsを持つ。試験の形式は `scripts/drills/tests/test_paid_fleet_cadence.py` と `test_paid_fleet_slots.py`。半開区間で3つ以上の異なるEXEC開始と600秒上限を測定し、成功した推論の実重複時間を別掲。停止窓の記載だけでは障害発生を認定しない。同一観測点のFILEを照合し、別のEXEC、重複、誤った登録やActorを拒否。未受賞・欠落枠は未確認とする。
- tests04〜11の終了値は順に0。件数は95、125、127、130、134、134、138、139。累計ではない。単体検査はMacで1c498886cのみ、ビルド前空き19,208,396,800 B、独立試験下限14 GiB。実ノードの保持下限24,719,239,750 Bと事前の追加容量検査を維持。旧2 Job会期の事前見積を6モデルに流用しない。新しい性能比較・安全性判定・Fence・公開への反映は未実施。

## 15:14 JST の再調査と次の検証

### 現物の読み取り

既存Mac CLI `55e29f0c293940d027990f9e75ab19ef2a3cb5b9` をSHA-256照合後、`--network testnet-12 --output json model inspect` を実ファイルに対して順に実行した。登録原票の全IDとinventory rootに一致。値は検査時間であり、推論周期や性能改善を示さない。原票とJSONのハッシュは[assets.json](../evidence/palw/devnet-seven-1216/assets.json)を参照。

| モデル | ID / root 先頭 | 終了値 | 実時間 | 結果 |
|---|---|---|---|---|
| SmolLM2 135M | 7a2616b4 / 8e31580d | 0 | 46.74秒 | TIRの静的受付可。30層、語彙49152、context 8192、最終I32。既登録用の正規開示は未照合 |
| SmolLM2 1.7B | f7e45711 / d1d5fad6 | 0 | 52.55秒 | 同24層、語彙49152、context 512、最終I32。旧隔離会期 fresh-eight-exec-window-01 の quorum-observed.json ではDAA 70でYESと市場・採掘認可。現会期と別 |
| Qwen A16 8K | ebf44d0a / 88096dc1 | 0 | 87.46秒 | 8K原本のみ一致。2K・2Mの両方に非該当。HEX64への結合・採択は未達 |

SmolLM2の2件はともにMAD2CD01に必要な36層・語彙151936・全commit tile 64に不一致。旧profileの登録済みHEX64とは分けて記録。公開側の資本・採択状態はこの読取りで更新していない。

### 受賞から決済、再起動、異常時

- `99b0d03f2`。4台が同じ選択点にあるとき `paid_model_settlement.py MANIFEST AWARDS --block HASH --output NEW_FILE` が通常の `mine-paid-series --inspect-rewards` を呼ぶ。各JSON RPCで読んだ現P2P IDを対応するBorshでも要求する。以前の4台のIDは別に記録し、旧tipと各受賞位置が現在も選択されているか確認する。ヘッダーのPALW commitment・UTXO commitment、carriage内部root、同じ受賞へのG14・Final・成熟・市場・POSITION配分が対象。現残高は売買で変わるため決済時と分離。未確定・失効・没収は成功に数えない。個別UTXO支出可否・無人性・後継成立は別途検証を要する。
- `c884edd52`。従来の1記録前提に反し、通常はslotとtxの2記録が順に作成される。再起動注入は両方を待ち、内容、hash、4台のregistrationKeyとregistrationTxを照合。実プロセスでの再開は未確認。
- `81b67c3c1`。6モデル構成で専用Minerの停止を検出した場合、他のworkerと既存役務を継続させ、停止記録を残して終了時は不合格とする。終了38は署名後の期限超過を含むため継続対象から外した。一般異常・容量拒否・共有worker異常からの独立継続は未達。通常の未署名期限切れは既存の次Job処理を維持。
- tests12〜16は143、144、145、147、148件、各終了0。tests15の終了コード分類は独立レビューで不適切と判明し、tests16で修正。署名・送信・資金移動なし。隔離8台での1.7B再現について、旧承認消費のため別途照会。過去の2 Job見積が要求した空き30,969,239,750 Bに対し、15:14のMac空きは約18.53 GB。新会期は未作成。旧会期・DB・鍵・公開切替用の事前コピーを保全した。

## 12月16日 15:47 JST　実行枝・複数モデルの記録

[公開4台の同一履歴と採択照会](../evidence/palw/devnet-seven-1216/history-30804.json)。旧公開版、DAA 30,783の基準ブロックを除いて30,804までの実行枝42件を照合した。全件algo 8のLEGACY_HEARTBEAT。通常復帰、BASEの実際のFALLBACK、自然受賞はこの区間で観測されていない。採掘認可、有効YES、有効epoch配賦、市場は7件ともなし。通常切替の目標は30,835。監査側の指示書は累計26件の版と同じSHA-256（da59aa60…）だった。

- 570796000　従来のalgo 1〜3は旧PoWで、BASEの証拠には使えない。algo 6/9ではRPCのblockKindでBASEとREALを分離。種別不明をまたぐ復旧時間は算出しない。REALヘッダーも受賞の根拠には単独で使えない。
- 0887713ff　6モデルの受賞監視で、起動途中の終了38、個別停止、受賞数不足などを処理終了前に保存する。後片付けで発生した停止を除く。署名後の異常や共有workerの異常では停止を維持する。
- 15207b8b0・9459e20ac　従来は計時起動時のPIDと照合用標準出力が保存されず、停止後に単一ペアを前提にしていた。通常の6モデル用manifest（fleetRegistry付き）と新しい記録先DIRで、paid_autonomous_four.py run の --inference-timing DIR/timing により計時と限定した公開項目を保存する。受賞専用の --award-report DIR/award-report.json は早期終了を伴う。完全決済の観測では外す。停止後は testnet12_dag_parallel.py --capture-miners DIR --fleet-review PLAN を使い、受賞専用時は --fleet-capture DIR/award-report.json を追加できる。PLANは別途照合した全予約・EXEC・時刻窓を含む。先に取得した個別票のprefixと停止後の全記録を照合する。異なるtipは別々に報告し、共通点での受賞や決済を推定しない。
- 755b5410e　途中の別Jobが連続受賞判定を無効にした場合、4台の元の照合を別に保存し、次の組を探す。署名、Ticket、時刻、元予約の破損にはこの扱いを適用しない。失敗票は受賞判定に使わず、残存する計時の解析と分ける。
- Pythonのtests17、18は163、164件通過。tests19は168件中1件失敗。macOSの一時パス /private をテスト用機密値と混同した。専用の値へ直したtests20、再レビュー後のtests21は各168件成功。試験用の合成入力は実動件数に算入しない。公開4台で照合したのは履歴・登録である。新規の隔離署名・有償採掘は未実施。

## 12月16日 16:05 JST　固定ソースと実ファイル

[試験コマンド、入力・実行ファイル・ログのSHA-256、計測と終了値](../evidence/palw/devnet-seven-1216/verification.json)。計時用の試験は自然受賞や無人運転の件数に含めない。

- b59c82f98 は6モデル用起動で市場開設と選択済みepochの配賦を4台から確認する。欠落・型不正・異なるepochや将来の開始位置を拒否する。未適用のblock単位制限はnullのまま扱う。残枠0の観測、配賦レコードの存在だけで当該Jobの予算充足や登録者の実効資本を認定しない。別途、保有者・bond別の経済事前検査と実行時検証が必要。tests22は169件、依存箇所も含むtests23は16モジュール212件すべて通過。
- 先行1c498886cでRust CLI対象25件通過。106253615の統合版はCLI対象32件とA16比較ツール5件通過。CLIは439件がfilter外。保持資料の試験初回replay02はパッケージ指定の不足でCargoが終了101、テストは起動せず。対象を直したreplay03で同じソースの1件を明示実行した。Macの対象回帰であり、Linux全回帰に算入しない。後続b59c82f98まではPython・文書・証跡のみ。各回でCargo.lock、HEAD、treeとビルド前probeの40桁を確認。単体検査用実行ファイルでは埋込みの40桁を確認できず、配布用成果物には使わない。
- SmolLM2 1.7Bは保存済み入力98位置の再実行。生成[34, 2]、Ticket、仕事量、root、全タイルを照合。資料343,216,384 B。旧55e29f0c2はinventory込み13.531秒（inventory 2.651秒）、今回16.726秒（同5.680秒）。各1回、増加23.6%。キャッシュなどの条件差を分離できず、原因の断定や高速化の採用なし。12 Jobの新規実行とは別。
- Qwen 8Kと2Mは配布ファイルのサイズ、SHA-256と登録ID、inventory root、artifact digestを照合。2Mは最初の部分コピーreplay05でSHAが異なり実行を拒否。replay07は全量を読み、8K原本の複製と異なる全チャンクを更新、再読で配布SHA一致後に実行した。8K原本も再照合。2Mの一時複製は終了後に解放した。元の8Kファイルを保持。
- 2Kは8Kの回転位置表をメモリ上で再生成した診断に限り、2Kの公開class ID・inventory rootに一致した。テスト時のgenesis登録はなく、pairs=false。2K原本、独立したdigest、tokenizerファイルは未確認。採掘資格とは区別する。
- 3件とも1入力、prefill 1、decode 2の整数比較でlogits 3/3、内部計算2,031/2,031が一致。旧実装に対応行のないIR側の56箇所/位置はこの比較に含まない。検査全体の実時間は8K 47.71秒、2M 234.28秒、2K診断44.58秒。最大context、通常の抽選Job、600秒周期の実証にはならない。
- Llamaは[保存された変換記録](../design/palw/rfc-completion-audit-2026-10-17/source_evidence.md)でclass ID・inventory rootが一致。上流GGUFの固定revision全2,241,004,096 Bを読み、SHA-256一致。登録用PALWTIR1（5,079,273,984 B）の再取得、再変換、実行は未達。SmolLM2 135Mの旧first-token-dense.jsonも今回とartifact SHAが異なるため使わない。
- 容量対策はfeedback-sdk-1216/pack-fleet01.log。対象は専用ビルドの未使用中の中間物で、各ファイルの生成元・使用中プロセスを調べ、内容SHA・時刻・権限を維持した圧縮で空き15,864,459,264 Bから17,312,710,656 B。公開切替用コピー、鍵、DB、会期、署名記録は変更していない。

### 16:08　同じ入力を使用したオフラインの標準Job

SDKのpalw-attempt-execに、上記DAA 30,804の選択ブロックhashを直接入力した。通常の抽選anchorの導出や稼働中の有償契約を通さないため、原期限、実際の当選、選択枝での受理、G14、配信、資金の検証には使わない。記録の参照はverification.jsonのanchorInputReplay。各資料は1チャンク。

|登録|実行時の指定|実時間|資料サイズ|
|---|---|---|---|
|BASE|既定と登録ID・rootを別々に指定。4つのrootと生成資料の全バイト一致|46.15秒と45.03秒|2,291,417 B|
|SmolLM2 135M|登録ID・rootと配布版TIR|78.89秒|412,326 B|
|SmolLM2 1.7B|登録ID・rootと配布版TIR|54.10秒|408,480 B|

16:11時点の公開側はDAA 30,815。Linux配布用ビルドと移行試験は別管理。seat5停止時DBの現地複製には約39.05 GB必要、実空き約30.63 GB。名前とサイズの事前調査のみで、停止後の検証やv8復元の完了を意味しない。Mac実空き約17 GBに対し、過去の単一モデル2 Job会期でも30,969,239,750 B必要。承認済み会期・復旧用DB・鍵・監査資料は停止、削除、再利用していない。

## 16:27　回帰と登録履歴の再確認

[実行記録](../evidence/palw/devnet-seven-1216/verification.json)のcoreDraw8KとmacSuites。106253615のMac試験実行ファイルで、ignoredも含めRPC 39件、CLIライブラリ30件、CLI本体471件がすべて成功。対象はこの3本。1.7B保存済み資料の再実行はinventory込み13.739秒、うちinventory 2.814秒。前回16.726秒、旧版13.531秒。複数回の時間差があり、高速化は採用していない。

Qwen 8Kは保存したanchorとDAA 6,491をCoreV1に入力。実時間812.84秒は2実装のオフライン比較全体。1,023位置、対応する689,505行、logits 1行、出力ID 62とrootが一致し、比較ツールは終了0。外側の旧記録比較は出力root不一致で終了1。旧記録のIDは220。独立レビューとソース照合で、1a9314489のtb1_legacy_genesis_claim.rsはQwen専用Legacyのプロンプトと出力規則、現比較のpalw-tir-equiv.rsはCoreV1の規則だった。別入力のため同一Job比較は不成立。旧記録の再現には旧規則の全入力と出力の再照合が必要。両者を混同せず、有償Job・自然受賞・周期の件数には加えない。

[4台の履歴](../evidence/palw/devnet-seven-1216/history-30820.json)。16:24の監視は選択点とsinkが異なり不合格。16:26の再取得では選択DAA 30,820で一致。基準DAA 30,783の後の74件は全てHeartbeat。7登録の採掘認可・市場なし。実動0/12、BASE復旧は未達。

## 単一モデルと同時負荷の判定

12月16日16:42 JST、[Mac整理の実測](../evidence/palw/devnet-seven-1216/mac-space-1216.json)。空き17,111,109,632 Bから31,569,899,520 B。ca582676dに取り込み済みのworktree 21件を閉じ、未統合のコミットを強制マージせず、参照を保存した。旧検証用22コピーはGitのsparse-checkoutを使用。再利用時は各コピーでHEADと空きを確認して `git sparse-checkout disable` で再展開する。19コピーの変更のない追跡ファイルをAPFSで共有し、各HEAD・差分・statusの一致を確認。未使用の試験バイナリ6本、旧検証ツール11本、ビルド中間物66件を圧縮し全SHA-256を再検査。圧縮の初回は作業ディレクトリ誤りで開始前に失敗し、修正後に実施。保護中のDB、鍵、公開切替用事前コピーは整理対象外。[手順と復元先](/Users/wata/Downloads/palw-testnet-work/devnet-audit-573fed011-1214/feedback-1216/mac-space-1628/RECOVERY.md)。

1. 直近の切り分けはSmolLM2 1.7Bを第一候補とする。前回の会期とは別の承認、現在の候補と入力での資源審査が必要。通常の新規有償Jobから4台の同一ClaimのG14 Final、自然受賞・拘束、成熟、決済、POSITION配分と次Jobの実推論開始を同一無人記録で追う。後継開始が先行決済に先行しても、それぞれの成立を独立に確認する。落選・未開始・手動介入を成功に数えない。
2. 1件目の決済と後継開始で最初の循環を判定する。連続2件の新規Claim、2件目の決済、さらに次の開始はそれぞれ別に記録する。旧2 Jobの上限を超えて自動延長しない。
3. [RFC-0020 TX-09](../rfc/0020-devnet-release-and-migration.md#tx-09) は通常の公開前に複数の採択済みモデルが同時にCourt・GC2の枠を使う区間を求める。6件全てという指定は当該Goalの追加範囲。2モデルでの負荷、6モデル全体の運用規模、BASE復旧を別々に記録する。初回の循環だけで同時負荷、元のGoal、通常の公開条件の充足を宣言しない。RC1例外の対象は従来の範囲に限る。

## 単一系列の計時と受賞前後の観測

16:48 JST、81366208b。従来は単独の計時に受賞報告が必須で、2受賞でノード群を停止し、片方が落選すると2件の受賞報告を作れなかった。新しい単独経路はモデルIDを明記した1 Miner・2 Jobに限定。起動時に4台で選択済み市場とepoch配賦を照合する。全6件用のfleetRegistry条件は維持。既存の早期終了手順を変更していない。

承認済み運転の起動引数では paid_autonomous_four.py run に `--inference-timing DIR/timing` を渡し `--award-report` を外す。上位の承認済み停止条件を維持する。停止前、同じ4台の選択点で別の読取処理が `paid_model_settlement.py MANIFEST --series-only --block HASH --output NEW_FILE` を実行する。署名なしの診断用で、正常に記録できても終了2、決済合否は未判定。停止後はtestnet12_dag_parallel.pyの --capture-miners で照合する。missRecordedのみでは自然落選を証明できない。2件受賞時の正式な照合には同じClaimの受賞票と決済の検証を要する。停止前の自動取得と新会期での動作は未検証。

tests24は216件、独立レビュー後のtests25は217件成功。後者のSHA-256は97e705679535fdd9f1f7fcd3b503e83f7673d7aae296a4fa94eb34e9f845d4cd。Pythonのみの変更。旧会期・署名・資金・RC1に変更なし。

## 17:04 JST　旧版の切替目標到達と最小試験

[4台の旧版](../evidence/palw/testnet12-fence-30835-rc1/selected-30835.json) で選択 DAA 30,835、Blue 126,290、選択 hash 231d92efd800…、親・親状態・UTXO commitment、genesis、params、schedule と観測前後の各 peer・import 世代が一致。17:03:32〜17:04:08 に再読した [104ブロックの履歴](../evidence/palw/devnet-seven-1216/history-30835.json) は4台同一、30,783の次から全て Heartbeat。7件とも採掘認可 false、有効な YES、現行配賦、market なし。更新版4台の証跡、有償 Job の実行、生成権の実消費には数えない。

- 369ac8722 はモデルと2件制限の再照合。a77428c1b は受賞原資の親、work、attempt、outpoint の重複を検査。00e7d9efc は[運転中の観測](palw-autonomous-four.md#1モデル2-job-の決済観測)を追加。受賞確認中の停止で先に取得した4台の記録が失われる問題も修正。
- devnet7/tests26、27 は237、239件成功。28 は243件中1件失敗。試験 fixture が既に作成した系列記録を未作成と仮定していた。試験入力のみを修正し29 は244件、30 は容量上限の回帰を含め245件成功、終了0。通常版RC1のLinux検査と別のPython検証。実動0/2、性能比較は未実施。
- 保存された model-stop-2110/tx-profile/market-actual-observations/archive-summary.json に適格な実測なし。旧売買の会計一致や孤立した訓練記録から TX-09 の複数採択モデル、保護された出金、生成・売買の最大時間を判定しない。

## 決済観測の固定と停止時の照合

12月16日 17:31 JST。SmolLM2-1.7B の1系列が対象。[実装手順](palw-autonomous-four.md#新しい8台の隔離会期での観測)と[試験・成果物のハッシュ](../evidence/palw/devnet-seven-1216/two-job-1216.json)。

- 258c3cde3 で新規8台用の起動手順に4台の決済観測を接続。独立レビューで、観測用モジュールの固定漏れと、停止後に起動時と異なる系列や観測者を排除できない点を確認。426409d87 で6モジュールを必須化し、two-job-v1 の開始点、同じ順序の2 Job、4台、work、原資、報酬拘束、POSITION・市場決済を照合。f23a1d64a で系列の journal digest も開始時の値に固定。
- devnet7/tests31〜35 は順に249、249、251、253、253件成功。offline-26〜28 は602、604、604件成功。いずれも終了0。同一試験が重なるので合算しない。旧会期から読み取った3テンプレートに対するメモリ上の変換と構文検査も成功。仮の入力による構文検査で、署名付き台帳・起動・実動の証跡には含めない。
- Rust の対象は106253615。既存CLI 55e29f0c2を別途保存し、同じキャッシュで隔離用CLIのみを作成。ビルド前のcommit生成、埋め込み40桁、mine-paid-series の3引数と review-continuous-awards のヘルプを確認。57.96秒、実空き31,960,420,352 → 31,620,960,256 B。性能最適化の比較は未実施。旧実行ファイルの private node は単独の --version では profile 要求で終了。今回の版のノードとの一括起動・同一版の実証は未実施。
- 通常の公開候補 d423c70c4 のCLIに相手指定と系列・受賞明細が不足。隔離用の実行ファイルを公開用に流用しない。以前の1回限りの実走承認は消費済み。新しい会期の署名・原資の承認、起動前検査、実動は未完了。連続2件の実証は0/2。
