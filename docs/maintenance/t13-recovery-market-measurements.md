# T13-MARKET-1 測定記録の再計算

① `27100e304e` の RFC-0018 §11.1・§11.1.1、RFC-0016 §11.6・§11.7.1 に対応する。② `85e5adf133` の `MarketLimitsV1::T13_MARKET_1` と全14欄を照合した。対象は新規Genesisで同版を明示した市場だけ。旧契約の値は補完しない。① `09f5b18ec7`、④ `556b0d6777` の Python に同名・同版検査なし。従来の `scripts/drills/compare_market_load.py` は部品比較で、この判定に流用しない。

## 担当と判定

- 実機担当は会期の前に4台の標準機材、全入力、固定候補、各閾値、計測方法を決定し、計画ファイルの生バイト列の SHA-256 を独立した試験台帳に保存する。隔離Devnetの場合、同一会期で46項目すべてを扱う。ここで記録する市場条件はその一部である。
- 実機担当は同一会期に実測して原記録とJSONLを保存する。別機材や別会期で欠測を埋めない。改版・閾値変更時には再採択と再測定が必要。下記は検査手順であり、この作業では実測・試験・検査の実行をしていない。
- 再計算担当は試験前の台帳から計画ハッシュを取得し、検査時のファイルから期待ハッシュを作り直さない。標準ライブラリだけを使い、ノードやDBを開かない。出力は新しい証跡先に保存する。

```sh
python3 scripts/ops/t13_market_measurements.py "$PLAN_JSON" "$PINNED_PLAN_SHA256" "$OBSERVATIONS_JSONL" > "$NEW_REPORT_JSON"
```

終了値1の `HOLD` は欠測・不一致・超過等で最初に検出した保留理由を返す。終了値0の `MATCHED_MEASUREMENTS_ONLY` は提出された値の再計算が一致した場合のみ。計画と観測ファイルのハッシュ、各組の集計、比較結果を保存する。入力形式はこの補助ツールのローカル規約であり、ネットワーク・DB・署名形式を追加しない。

**別途確認が必要な事項** は機材と固定版の真偽、観測器の完全性、各入力に対応する全原記録、冷温の作り方、最悪同時点と拒否理由、会計・索引・全rootの再導出、上場40回と連続市場の比較を含むRFC-0016 §11.5・§11.6の実証、独立監査、公開承認。検査は添付物のダイジェストの形式・対応関係を照合する。ダイジェストだけで元の処理や正しさを認定しない。未実測、原記録の欠落、上記未確認、異常終了のいずれも公開保留を維持する。

## 記録形式

記入例は `scripts/ops/test_t13_market_measurements.py` の `fixture` と `measurement` にある。すべて合成値で、機材・予算・原本・測定の代用には使えない。整数は非負のu64、量はbytes、時刻と期間は原則ns、SHA-256は小文字16進64桁、Hash64は同128桁。キーの重複、浮動小数、整数欄の真偽値を拒否する。

### 事前固定するJSON計画

| 欄 | 固定内容 |
|---|---|
| `profile, genesisContract, bps, limits` | `T13-MARKET-1`、true、1、スクリプトの `LIMITS` 全欄。明示した `activationDaa` 以降の開設だけ |
| `session, network, genesis, version, hosts, repeats` | 会期・網・Genesis・版、異なる標準機4台のID配列、冷温それぞれの反復数3以上 |
| `candidateSha256, contractSha256, methodSha256` | 同一バイナリ、網から市場・日程・取引・Court・P2まで含む契約、原記録の並びと採取方法 |
| `standard, standardSha256` | CPU・記憶媒体の識別子 `cpu, storage`、DB設定 `dbSha256` と `ramBytes, diskBytes, ioBytesPerSecond, peerLimit, serviceLimit`。標準機材のハッシュは Python の `json.dumps(standard, sort_keys=True, separators=(",", ":")).encode()` の SHA-256 |
| `thresholds, palwLossPpm` | 正の上限 `p95Ns, p99Ns, dbP95Ns, dbP99Ns, cpuNs, rssBytes, verifications, dbWriteBytes` を指定。市場p95は250 ms、p99は500 msを超えず、PALW低下許容量は0 |
| `conditions` | 各条件名をキーに `openedDaa, historySha256, historyBlocks, historySeconds, workloadSha256, counts, palwWorkUnits, palwDeadlinesNs, fulfilments`。1 BPSで秒数とブロック数は同じ。処理数は `admit, cancel, clear, palw` の各正整数。PALW各入力の相対期限は入力順、外部履行は重複のない予定ID配列。復元4条件では実際に履行を含める |

条件は最低57件。14欄に対する `欄名/十進値` の直前・一致・1超過、`max_blocks/21600` と `max_blocks/86400`、`singleMarket, allClose, cancelStorm, maxReorg, dualBranch, ibdGcSnapshotPalw, incompressible, simultaneousPeak, cacheFlush, reorg, interrupted, pruned, archival` を含める。追加した条件も全組必須。各条件は単独の1操作に絞らず、共通の正常負荷と境界の入力を組み合わせる。拒否対象は正常処理件数に入れない。

`simultaneousPeak` は独立の収容分析 `capacityAnalysisSha256` で裏付けた同時到達点 `simultaneous` を全12上限軸で指定する。先に別軸が尽きる条件では `blockedBy, blockingConditionSha256` を固定し、原因と位置の原記録を添える。2つの `reserve_*_per_order` は固定係数なので係数を変更せず、置換対象の実量を上下させる。実量が仮予約を上回るだけで新しい注文別上限を作らない。

### 同一会期の観測JSONL

1行は `planSha256, session, host, condition, temperature, repeat, arms`。温度は `cold` 又は `warm`、反復番号は1始まり。各組は1回だけで、最低4台×57条件×2温度×3回の1,368組。各行の `arms` に `solo, reference, optimized` の3記録を同梱する。各記録の `arm` に種類、`session, host, condition, temperature, repeat` に同一組、`standardSha256, candidateSha256, methodSha256, contractSha256, workloadSha256` に事前固定値を記載する。各生記録 `traceSha256` の再利用は禁止。

- 3記録とも `metrics` に `cpuNs, rssBytes, verifications, dbWriteBytes`、`palw` に同量の `workUnits` と `elapsedNs, latenciesNs` を収録する。PALW単独に対し両併走の処理量を整数の交差積で比較する。p95/p99の悪化、期限違反の追加を認めない。失敗数が同じでも新たに遅れた入力があれば保留する。
- 併走2記録の `historySha256, historyBlocks` は計画どおり。各回処理後の未消化滞留 `backlog`、`expired, unexplainedStops` は0を確認する。受付・取消・清算別に `events` の各入力へ `[処理開始, DB書込開始, DB反映, 伝播所要, 正規収録待ち]` を記す。先頭3項は同一単調時計。DB反映から処理開始を引いた時間で昇順第ceil(N×p/100)位を比較する。DB区間は併合して別集計し、伝播と収録は加算しない。最適化版の清算p99が参照版より短いことも各組で検査する。
- `peaks, offered` は各々実使用の最大値と提案負荷。両方とも `max_*` の12軸。窓は全市場・口座共通で、区分衝突、解放前の義務と候補を含める。`changedBlocks` は変更のあった数。`ram, disk` の各ピーク内訳は `COMPONENTS` の13欄を使い、同一実体を一度、別コピーは個々に、分離不能なら全量算入する。`ramOther, diskOther` の `node, materials, court, tb1, mining` を合算し、`ioBytesPerSecond, peers, services` とともに標準機材の上限も照合する。
- `restore` の `generation, checkpointNs, checkedNs, execBudgetNs` は同一復元に対し固定する。`segments` では0始まりの `ordinal`、同一 `generation`、`readBytes, writtenBytes`、`ops` の `OPS` 全欄を再試行も含め累積する。開始から全照合までをmsに切り上げ、短いEXEC期限も適用する。
- 仮予約の条件では `replacement` の各係数に `before, reserved, actual, after, outstanding` を記す。予約時は元量と固定係数、置換後は元量と実量と残義務の和を照合する。
- `stop` は上限内ならnull。超過時は `firstAxis, exceeded, refusedAt, retainedThrough, recheckedAt, resumedAt` と、別軸が先なら事前の `blockingConditionSha256` を記載する。ブロック位置は履歴先頭を1とする。86,400まで未決を維持した `pendingThrough`、原子的拒否の前後 `before, after` 全root、ゼロであるべき `newAccepted, forcedFinal, dropped, duplicateEffects`、継続処理数 `progress` の `control, mining, redemption`、全軸内の `resumeUsage`、旧新枝・原契約・予約・外部履行境界・全root・会計の再認証記録 `recheckSha256` を確認する。
- `roots, restoredRoots` は同じ選択点の `block, profile, state, utxo, evm, accounting`。再編と旧新枝共存では `oldRoots, rolledBackRoots` も照合する。`fulfilments, restoredFulfilments` は計画にある一度限りの全履行ID。`resultSha256` は価格・個別配分・端数・返却・予約と全会計差分、`indexSha256, rebuiltIndexSha256` は現用索引と注文原本から再構成した索引。論理検証数 `logicalVerifications` をキャッシュで割り引かず、同一条件の結果・根・計数を全台全反復と参照版・最適化版で比較する。

## 静的確認と引継ぎ

`scripts/ops/test_t13_market_measurements.py` の `MarketMeasurements` に全組・欠測・会期混在・閾値の1 ns差・追加期限逸失・長期未決・別軸先行・分割復元・旧枝会計・重複履行・置換と全軸超過の回帰コードを用意した。構文と差分のみ確認。実行結果は未取得。実機収集と原記録監査は別担当。

担当Bの共通Agent Graph利用は公開可能な合成例のみ。両件は別会話で事前プレビューと送信ハッシュを照合し完了。出力内数に推論を含めた。

| 工程 | 入力SHA-256 | 入力 | 出力（推論内数） | 推定USD | 採否 |
|---|---|---:|---:|---:|---|
| implement / xhigh | `e05f926dbd664d88e7a7bc31656182f0c1d1ff0ad7fe4651201374b943108048` | 100 | 11603（7285） | 0.464920 | 整数順位・各組の比較・ハッシュ固定を採用。例示の固定100件やTSVは不採用 |
| review / high | `cdf43d35502487cb27a3dc0de2b1bc9dbdcf0855f7d5e0356b272eebf63f58bb` | 130 | 6379（207） | 0.256200 | 組の一意性・欠測拒否・超過時の既存義務維持・監査と集計の分離を採用 |
