# Testnet-12 モデル別の600秒周期に向けた処理容量

2026-12-12。公開候補で600秒の推論開始周期を維持できるモデル上限は未確定。隔離実走版 `1c2f9459d` のSmolLM2-1.7Bは、有償推論が17.147秒、同じ版の固定入力保存fixture 3回が13.860～17.102秒（中央値14.095秒）、archiveが各343,216,384 Bだった。Qwen3-8B は短い入力で独立再実行まで観測済み。解像度の異なる実測を同じ公開契約の容量として合算すると、必要な時間と保存量を見誤る。[RFC-0020 の合格条件](../rfc/0020-devnet-release-and-migration.md#capacity-optimization-acceptance)

## 既存の実モデル測定

生成・再実行の秒数は各原本の区間。RSS、OSによる物理フットプリント、worker予約量は各々の定義を保持した。空欄相当の「未計測」は当該区間の原本に値がない項目。

| モデル・入力・実行条件 | Miner相当 | 独立再実行1回 | 資料・RAMと証跡 |
| --- | ---: | ---: | --- |
| SmolLM2-135M-Instruct、ローカルHEX64、CPU生成／Metal Panel、102入力・出力最大8 | 56.373秒 | 39.023秒 | ピークRSS 228,098,048／134,119,424 B。局所開示1520 Bの例。全タイル保持・公開枠は未計測。[原本](../evidence/palw/pgm1-common-runtime/runtime-review-dense.json) |
| SmolLM2-360M-Instruct、ローカルHEX64、CPU生成／Metal Panel、102入力・出力最大8 | 99.979秒 | 54.623秒 | ピークRSS 497,729,536／186,122,240 B。局所開示1520 Bの例。全タイル保持・公開枠は未計測。[原本](../evidence/palw/pgm1-common-runtime/runtime-review-dense-360m.json) |
| SmolLM2-1.7B-Instruct、公開T12 DAA 22933の実artifact、Macの別プロセス照合、フレームを付けた97入力・2出力・98 forward positions、合成attempt | 11.157秒 | 11.144秒 | モデル1,866,691,136 B。プロセス起動込み。通常paid inventory走査、タイルarchive、永続journalを省いた測定。RSS未計測。[artifact](../evidence/palw/t12-smollm2-instruct-local-replay-2026-12-02.json)・[フレームと一致した四Root・Ticket](../evidence/palw/testnet12-smollm2-framed-replay.json) |
| SmolLM2-1.7B、同じ短い仕事、固定版 `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` の保存fixture | 生成役務未計測 | 125.474秒 | inventory 2.940秒を含む。認証タイルarchive 343,216,384 B。別の保存fixtureでも132.926秒・同じbytes。両方ともRSS、独立2席の同時負荷、物理回線は未計測。[新しいログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/smol-offline.log)・[先行ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/registered-smol-replay-y4mlk_c4/replay.log) |
| SmolLM2-1.7B、固定版 `1c2f9459d`、短い入力 | 17.147秒（実台帳、自然落選） | 同版の固定入力保存fixture中央値14.095秒 | 保存fixture 3標本。選出Panelの実役務と同時負荷は未到達。[保存fixtureと3本のログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/private6/retained6.json) |
| Qwen3-8B、固定scaleのQF1ローカル実行、33入力・2出力・34 positions、Metal生成／CPU完全再実行 | 73.024秒＋open 32.624秒 | 194.836秒＋open 31.063秒 | Original論理229,377,338 B、fs割当229,408,768 B。worker予約ピーク1,797,636,927／1,771,155,112 B。別のMetalプロセスでは同じTicketの2回完全再実行各81.157／81.086秒、初回open 49.842秒。各回のOS lifetime peak footprint 153,584,504／157,401,976 B。[CPU完全再実行](../evidence/palw/pgm1-qf1-runtime/33-token-original.json)・[Metal完全再実行](../evidence/palw/pgm1-qf1-runtime/33-token-warm-panel.json) |
| Qwen3-8B、移植可能な残差タイル、HEX64付き、6つの固定attempt、7～8出力 | 241.166～327.044秒 | 237.818～426.594秒 | 約206～210万TRACE entries。4試行は技術試験の判定accepted。残る2試行は設定した応答評価を満たさなかった。これらの所要時間も範囲に含めた。RSS、通常配送時間は未計測。[原本](../evidence/palw/pgm1-common-runtime/qf1-portable-framed-replays.json) |
| Qwen3-8B、私設QF1の最大結合8192 positions、7169入力＋1024出力、M1 Maxで他作業と並行 | 33,084.874秒＋open 32.323秒 | 45,932.520秒＋open 32.522秒 | 同じ四Root・Ticketを完全照合。spool 22,142,580,971 BとKV 1,207,959,552 B。worker予約ピーク3,535,878,231／3,535,811,968 B、生成主プロセスのOSピーク物理フットプリント839,386,432 B。単一役務で600秒の約55／77周期を要した。[原本](../evidence/palw/pgm1-qf1-runtime/max-combined-8192.json) |

SmolLM2の短い通常保存fixtureは、実artifactのinventoryを照合したうえで、通常CLIの `infer`、archive・journalの保存関数を実行する。出力、四Root、Ticket、先頭と末尾位置のタイルRootが一致した。固定版 `03c6a519d` のモデル初回取得＋キャッシュ照合は別試験で37.696秒、公開側準備は7.347秒。loopback HTTP・Range 206で、物理回線の搬送時間は未計測。現Macは `Mac13,1`、32 GiB、Darwin arm64。上表は各原本の機材・ビルド条件に基づき、当該Macで全測定を再取得したものではない。[通常保存fixture](../../misaka/apps/cli/src/paid_hex64/retained_replay_test.rs)・[初回取得](</Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/checked-registration-model/result.json>)

## 600秒周期と保存量の暫定境界

- 600秒は開始間隔と平均自然当選の目標。生成・再実行・通信・TB1のそれぞれに実役務窓を割り当て、継続流入下の並行実行、待ち、失敗、再送も計上する。旧P2の4台を600.010秒監視した記録でも開始イベントが存在せず、開始間隔と自然当選率は未判定だった。[受動監視原本](/Users/wata/Downloads/palw-testnet-work/rdc-600s-runtime-execution-20261210T0323Z/RDC_600s_runtime_observation_20261210.ja.md)
- 1.7Bの97入力、出力上限2、Readout幅2048を現行HEX64の計数式へ代入すると、Originalと四種のleaf preimageは25,482 B。ローカルの全タイルarchive 343,216,384 B、モデルartifact 1,866,691,136 B、Court資料・index・再送・受信コピーはそれぞれ別の容量を消費する。1コピーのarchiveが600秒に1件、6時間で36件積み上がる例では12,355,789,824 B（11.51 GiB）。旧契約、未決pin、一時ファイル、同時受付上限、コピーごとの保存先を加えたピークの実測が必要。[HEX64の計数](../../consensus/core/src/palw_qf1/decoder_spec.rs)・[公開容量の関連計算](testnet12-public-capacity-evidence.md)
- 上表のQwen3-8Bは短入力の実行可能性と長入力での資源不足を両方示す。公開SmolLM2と同一のモデル採択・契約版・Runtime・入力上限に揃えた測定は未実施。135M、360M、1.7B、8B間の数字からパラメータ数だけで上限を外挿できない。実効上限は発効した登録上限、フレーム込み入力、出力上限、EOS/LIMIT、独立役務ホストの能力、保存・搬送を同時に満たす組合せとして判定する。QF1の `REVIEW_HOLD` は別途承認事項。

## 公開判定で残る測定

| RFC試験 | 必要な入力・計測 | 合格の観測点 |
| --- | --- | --- |
| OPT01、OPT05 | 固定候補の通常Minerと選出された各独立席。候補と基準版で同じartifact、入力、seed、最大positions。G14と適用契約が要求する独立Gate C各1回の完全再実行 | 実CCU、四Root、Ticket、通常Nodeの公開局所裁定、予約・収録・会計を4台で照合 |
| OPT02～OPT04 | 全並行Job、未決旧契約、交代、最遅反証、通常枠と同一親の全資源予算 | Mass、検証量、I/O、搬送、保持の各軸で境界と超過を観測。4台の受付・待機・原期限・root一致 |
| OPT06～OPT08 | 各役務先のcold取得・warm・失敗再開、最大展開、同じblobの共有、最大仕事の実転送 | 単調時計秒、wire bytesと受信者数、RSS・物理フットプリント・device・予約量、実占有とtempを記録。cacheと永続保存、共有物と各Claim参照の会計を追う |
| OPT09以降 | 通常実時間の6時間境界、期限後のpin解放、再送、restart、reorg、Pruned／Archival IBDと後続周期 | 原契約の責任と精算を維持し、4台同じ状態へ復元。無人運転で実推論開始間隔と件数、自然当選と正規Finalを採取 |

公開releaseの測定行には、実行commit・binary SHA-256、genesis・profile・selected parent、役務・Claim・cycle ID、入力と出力形状、cold/warm条件、実UTC・単調時計・process/boot IDを残す。本調査は既存ログとソースの照合を実施し、中央Cargoと負荷を競合させないため追加の推論や保存負荷はかけていない。

## Qwen3-8Bの最大入力・出力で毎周期に1・2・4件が発生する場合

M1 Maxの私設QF1試験で計測した8,192位置を固定し、600秒ごとに同時に1、2、4件が発生する1008周期（7日間）を計算した。初期負荷はゼロとした。生成1回33,084.874秒、独立したMetal席の完全再実行1回45,932.520秒を各役務に個別計上した。artifact openの32.323／32.522秒、搬送、待機、障害、再送は実行時間に足していない。生成1席・検証1席ごとの上限は600 worker秒/周期。元試行の再現結果には同じ四RootとTicketの一致がある。[計算入力](../evidence/palw/testnet12-cycle-capacity-qwen8b.json)・[Python計算](../../scripts/drills/paid_cycle_capacity.py)・[元測定](../evidence/palw/pgm1-qf1-runtime/max-combined-8192.json)

| 項目 | 1件/周期 | 2件/周期 | 4件/周期 |
| --- | ---: | ---: | ---: |
| 生成の需要（worker秒/周期） | 33,084.874 | 66,169.748 | 132,339.496 |
| 独立再実行の需要（worker秒/周期、1役務分） | 45,932.520 | 91,865.040 | 183,730.080 |
| 7日後に単一の生成席に残る仕事（worker秒） | 32,744,752.992 | 66,094,305.984 | 132,793,411.968 |
| 7日後に単一の再実行席に残る仕事（worker秒） | 45,695,180.160 | 91,995,160.320 | 184,595,120.640 |
| 合計処理量だけで計算した最低worker数（生成／独立再実行） | 56／77 | 111／154 | 221／307 |
| 発生時に全件を即時開始する場合の同時worker数（生成／独立再実行） | 56／77 | 112／154 | 224／308 |
| 上の即時開始時のhost予約ピーク算例・生成（B） | 198,009,180,936 | 396,018,361,872 | 792,036,723,744 |
| 上の即時開始時のhost予約ピーク算例・独立再実行（B） | 272,257,521,536 | 544,515,043,072 | 1,089,030,086,144 |
| 各完了jobのbody spoolを6時間1コピーずつ保持した場合の割当（B） | 797,132,980,224 | 1,594,265,960,448 | 3,188,531,920,896 |
| 各jobの論理bodyを1コピー送る場合のデータ量（B/周期） | 22,142,580,971 | 44,285,161,942 | 88,570,323,884 |
| 上の1コピーを周期で均した場合のペイロード速度（MB/s） | 36.904 | 73.809 | 147.617 |

計算は、単一席に残る仕事が `(件数 × 実行秒 − 600) × 1008`、合計処理量の最低worker数が `ceil(件数 × 実行秒 / 600)`、即時開始の重複数が `件数 × ceil(実行秒 / 600)`。host予約は即時開始の重複数に当該workerの予約ピークを掛けた算例で、1役務当たり約3.536 GB/worker。生成のOS実測ピーク物理フットプリント839,386,432 Bと実行終了時RSS 578,437,120 Bは1プロセスの観測値。予約量、Metal予約4,194,304／8,388,608 B、OS観測値を合算して総RAMとは扱わない。実ホストの同時役務による実占有と処理時間、warm sharingを測るまで並列台数での収容は未確認。独立再実行が2役務の場合は同じ計算需要が各役務にかかる。worker数の算例で役務独立性や元期限内の完了は判定できない。

6時間保存の算例は `22,142,582,784 × 件数 × 36`。元のbodyは一時spoolで、同時に割り当てたKV 1,207,959,552 Bを含む1 jobの作業ファイルは合計23,350,542,336 B。6時間算例は完了後に一定流入で全bodyを保存する仮定であり、実際のtemp並行数、未決義務、コピー、現行Courtの必要資料を含まない。搬送は論理body bytesを600秒で割った条件付き算例で、1コピーで約295／590／1,181 Mbit/s。元試行はローカル実行で、実TCP/wire、圧縮率、公開役務の必要payloadとその回線供給には値がない。算例上は生成と完全再実行の両方が毎周期1件から単一席の処理量を超える。公開Testnet-12の通常契約の最大ケースには、その契約の入力と実測を適用する。

## 隔離候補の実プロセスメモリ

先行候補 `d2aab30c4` でSmolLM2-1.7Bの固定保持試験を直接起動し、`/usr/bin/time -l` でテストプロセスを観測した。inventoryと保存付き再実行は13.582秒、archiveは343,216,384 B。最大RSSは2,198,880,256 B、OSのpeak memory footprintは318,867,976 B。共用モデルのmapped pagesを含むRSSとOSの課金単位は別の測定である。最終候補の起動予算には同じ測定を当該バイナリで再取得する。[実行ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/retained-memory-direct.log)
