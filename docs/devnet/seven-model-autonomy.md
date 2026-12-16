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
| 有償実行 | 通常 mine-paid-series でTB1/VSS、ROLE、EXEC、整数推論、TicketとDAG選択を追跡。未当選・拒否を含め全試行を保存 | 相対後継を初回起動前に解決できない不具合。署名前の割当・先行Jobの照合を修正中 |
| 検証 | 選出Panelによる独立完全再実行、G14、GC2、資料・反証・Court、4台の同一ClaimとFinal、自然受賞の同一系列を照合 | 既存会期の再読で代替しない。未達 |
| 経済 | 受賞時の拘束、後続アンカーと元期限、安全な決済位置、POSITION・支払先別の明細、UTXOと会計を追跡。次Jobは先行決済と並行できる | 別系列や欠測を誤集計し得るためinspect-rewardsを修正中 |
| 連続性 | 6モデル同時の通常Minerの実推論開始を同じ単調時計で測る。各2周期には3つの開始点が必要。停止・異常・期限超過の間の他5件も追う。再起動・IBD・reorg・世代交代で再照合 | 未達。加速時計による期限検査と実時間を区別する |

## 試験記録

- 14:42、4台の同一選択点で7登録を照合。外部の feedback-1216/devnet7/real01.json のSHA-256は上記JSON内に収録。これは公開側の入力調査である。
- 14:44、tests01.logはGenesis試験のモジュール名誤りで失敗。tests02.logは正しい test_gc2_rolling_genesis を含む30件成功。tests03.logは関連6スイート93件成功。Rust実行試験と無人実動は未判定。
- 前回の plan31 は独立genesisの予約済み、bootstrapのOpenSSLで終了1。今回の check_genesis_openssl は既存の互換検査でHomebrewのOpenSSLを選択した。実鍵の作成・送信なし。旧承認の最大2 Jobを新会期に流用しない。
