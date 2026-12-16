# 7登録のDevnet実動記録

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
