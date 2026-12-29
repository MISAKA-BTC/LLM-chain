# T13-MARKET-1 測定記録の再計算

① `27100e304e` の RFC-0018 §11.1・§11.1.1、RFC-0016 §11.6・§11.7.1 に対応する。② `85e5adf133` の `MarketLimitsV1::T13_MARKET_1` と全14欄を照合した。対象は新規Genesisで同版を明示した市場だけ。旧契約の値は補完しない。① `09f5b18ec7`、④ `556b0d6777` の Python に同名・同版検査なし。従来の `scripts/drills/compare_market_load.py` は部品比較で、この判定に流用しない。

## 担当と判定

- 実機担当は会期の前に4台の標準機材、全入力、固定候補、各閾値、計測方法を決定し、計画ファイルの生バイト列の SHA-256 を独立した試験台帳に保存する。隔離Devnetの場合、同一会期で46項目すべてを扱う。ここで記録する市場条件はその一部である。
- 実機担当は同一会期に実測して原記録とJSONLを保存する。別機材や別会期で欠測を埋めない。改版・閾値変更時には再採択と再測定が必要。下記は検査手順であり、この作業では実測・試験・検査の実行をしていない。
- 再計算担当は試験前の台帳から計画ハッシュを取得し、検査時のファイルから期待ハッシュを作り直さない。標準ライブラリだけを使い、ノードやDBを開かない。出力は新しい証跡先に保存する。

```sh
python3 scripts/ops/t13_market_measurements.py "$PLAN_JSON" "$PINNED_PLAN_SHA256" "$OBSERVATIONS_JSONL" --evidence "$EVIDENCE_DIR" > "$NEW_REPORT_JSON"
```

終了値1の `HOLD` は欠測・不一致・超過等で最初に検出した保留理由を返す。終了値0の `MATCHED_MEASUREMENTS_ONLY` は提出された値の再計算が一致した場合のみ。計画と観測ファイルのハッシュ、各組の集計、比較結果を保存する。入力形式はこの補助ツールのローカル規約であり、ネットワーク・DB・署名形式を追加しない。

**別途確認が必要な事項** は機材と固定版の真偽、観測器の完全性、各入力に対応する全原記録、冷温の作り方、最悪同時点と拒否理由、会計・索引・全rootの再導出、上場40回と連続市場の比較を含むRFC-0016 §11.5・§11.6の実証、独立監査、公開承認。検査は添付物を読んで内容のSHA-256、各試行の入力と同時点の記録を照合する。原記録の作成過程の正しさは別途監査する。未実測、原記録の欠落、上記未確認、異常終了のいずれも公開保留を維持する。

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
| `conditions` | 各条件名をキーに `openedDaa, historySha256, historyBlocks, historySeconds, workloadSha256, sampleCount, counts, palwWorkUnits, palwDeadlinesNs, fulfilments`。1 BPSで秒数とブロック数は同じ。処理数は `admit, cancel, clear, palw` の各正整数。PALW各入力の相対期限は入力順、外部履行は重複のない予定ID配列。復元4条件では実際に履行を含める |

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

## 測定資料と保留判定

② `83712ccc06` 以降、`--evidence` には同一会期の読取専用ディレクトリを指定する。各ファイル名は内容のSHA-256そのものとし、拡張子を付けない。ファイル本体のない旧集計、形式不明、不一致、空ファイル、シンボリックリンク、読み取り中の差替えは `HOLD`。再計算は実行ファイルを起動せず、ネットワーク取得やDB操作も行わない。書換え中の出力先を入力と共用しない。

- `candidateSha256, contractSha256, methodSha256, dbSha256` の原本、全条件の履歴と負荷、必要な収容分析と先行拒否理由、観測の結果・索引・再認証記録をそれぞれ内容アドレスで保存する。`standardSha256` は従来どおり計画内の標準機材から再計算する。成功時の `verifiedFiles` は照合した異なるファイル数。
- 3記録の `traceSha256` は各記録のJSON原本を指す。原本の `planSha256` は事前固定した値、`record` は対応するarmから `traceSha256` だけを除いた全欄。併走2記録には `samples` を含める。各条件の `sampleCount` は固定した正の採取数。欠測を別の時点で補完しない。試行内の `ordinal` は0から連続し、同一ホストの `atNs` は厳密に増加する。
- 各観測点の `axes` は12軸。同じ時点の `ram, disk, ramOther, diskOther, peers, services, ioBytesPerSecond` から集計値を再検算する。全時点で市場分と保護中の他用途を合算し、標準機材内の収容を確認する。`simultaneousPeak` は一つの観測点で全軸の指定値に達すること。`dualBranch` は旧新枝が同時に占有すること。`ibdGcSnapshotPalw` は各点の `active` に実際の併走項目を記録し、同じ時点に `ibd, gc, snapshot, palw` の4項目すべてとIBD・snapshot両方の占有を確認する。異なるホストの単調時計は合算しない。
- `ibdGcSnapshotPalw` の原本の `gc` には管理対象アーカイブの `inventorySha256, planSha256, receiptSha256` を添える。既存のInventory、削除前Plan、最終GcReceiptの実バイトを使う。InventoryのBLAKE2bと解放ID・元Claim・rollback境界・coldコピーを照合し、同じdeviceとinodeの別名は物理量で一度だけ、別コピーは別に計上する。論理パス合計、元割当、残留journal、実際の空き増加を別記する。途中の解放記録、増加の未観測、同じ完了記録の再利用を合格にしない。空き増加の全量を市場の解放量、または次回予約の原資とは扱わない。
- `pruned` と `archival` は同じ開設位置・履歴・履行予定で比較する。各原本の `recovery` に `mode`（条件名）、`generation`（当該復元と同じ世代）、`pendingSha256, restoredPendingSha256` を記録する。未決義務の正規出力を添え、復元前後・4台・両方式で未決、全root、会計、外部履行、索引、結果を照合する。

これはローカル測定記録の受渡し条件である。実測に適用する場合、実機担当が測定器の版と採取方法を固定する。未採取・旧集計のみの状態から測定値や回収量を補わない。独立監査、連続市場との比較、同時処理中の全物理量の捕捉と公開判断を別に残す。

### 保管ディスクの照合

`2b78bfdfef`・`a433ae4ca4` はGCの台帳2種を各65,536バイト、inventoryを4,096バイトまでの元形式で照合する。HotとColdが同一デバイスなら容量を一回だけ数える。別デバイスなら両方の観測を必要とし、Hotの割当がゼロでも構わない。各パスを保存先に対応付け、同じデバイス・inodeは内容と長さ、割当が一致するときだけ一回にまとめる。再現用の回帰は `test_managed_gc_allows_an_empty_hot_volume_but_pins_the_cold_device` と `test_managed_gc_checks_shared_contents_and_journal_bounds_before_retry`。

## 静的確認と引継ぎ

`scripts/ops/test_t13_market_measurements.py` の `MarketMeasurements` に全組・欠測・会期混在・閾値の1 ns差・追加期限逸失・長期未決・別軸先行・分割復元・旧枝会計・重複履行・置換と全軸超過の回帰コードを用意した。構文と差分のみ確認。実行結果は未取得。実機収集と原記録監査は別担当。

担当Bの共通Agent Graph利用は公開可能な合成例のみ。両件は別会話で事前プレビューと送信ハッシュを照合し完了。出力内数に推論を含めた。

| 工程 | 入力SHA-256 | 入力 | 出力（推論内数） | 推定USD | 採否 |
|---|---|---:|---:|---:|---|
| implement / xhigh | `e05f926dbd664d88e7a7bc31656182f0c1d1ff0ad7fe4651201374b943108048` | 100 | 11603（7285） | 0.464920 | 整数順位・各組の比較・ハッシュ固定を採用。例示の固定100件やTSVは不採用 |
| review / high | `cdf43d35502487cb27a3dc0de2b1bc9dbdcf0855f7d5e0356b272eebf63f58bb` | 130 | 6379（207） | 0.256200 | 組の一意性・欠測拒否・超過時の既存義務維持・監査と集計の分離を採用 |

### ②B　追加工程のAPIと回帰

合成例のプレビュー・送信ハッシュ一致を確認。実装とレビューを別会話で完了し、回答を自動実行していない。

| 工程 | 入力SHA-256 | 入力 | 出力（推論内数） | 推定USD | 採否 |
|---|---|---:|---:|---:|---|
| implement / xhigh | `38dddbfef26cb0cef39fba9636f1d965904cde196135049992e0ff24b669133b` | 100 | 16471（11055） | 0.659640 | 原本のバイト照合、同時点のサンプル、欠測時保留を採用。ホスト間の時計一致と自動公開は採用しない |
| review / high | `9404166a767ae8002ec9aebd83a1dbba9f8d1a854189a161394e330fe06b03eb` | 114 | 3962（591） | 0.159392 | 異なる時点の最大値の合算拒否、共有量と実回収の分離、方式間の復元突合を採用 |

今回20,647トークン、推定USD 0.819032。②B累計175,014トークン、推定USD 6.916048。独立監査は未実施。

回帰は `test_missing_replaced_or_detached_evidence_holds`、`test_individual_peaks_are_not_a_joint_peak_or_concurrent_gc`、`test_pruned_and_archival_preserve_the_same_history_and_pending_ledger`、`test_managed_gc_requires_one_allocation_per_inode_and_real_volume_recovery`、`test_complete_grid_per_machine_temperature_repeat_and_condition`。Pythonの構文と差分のみ確認し、検査・回帰・実測は実行していない。
