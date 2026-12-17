# Testnet12 残作業と次のCodexへの引き継ぎ

**現行の無人運転判定（2026-12-16）**　同一ランで新規Claimを連続2件以上追跡し、同一Miner・同一bootの実推論開始イベントを単調時計で記録する。600秒は比較参考値に限る。以下の過去の会期に記載した開始間隔の上限や達成判定は今後の合否に適用しない。元契約の期限、承認枠と安全停止条件を維持する。

12月12日18:07 JST、公開4台の選択先端 DAA 28,701／Blue 118,581 で未成熟報酬68行、未払18,852,985,889,712 sompi、pending anchors 15、決済済みfrontier DAA 18,348 が一致した。旧版DB・候補・再起動・旧版復帰の照合に同じ会計読取を追加した。12月4日の停止DBにはその採取時点の値を使う。[公開会計の照合記録](../evidence/palw/testnet12-public-accounting-28701.json)

17:25 JST時点で、2種類の失敗を固定バイナリで個別再現した。native prefixは親bundleの制御取引を子seedで絞っていた。登録型prefixとtiledの対象では空ブロック生成がworkerの履歴走査を追い越し、判定前に元Claimが選択状態から消えた。親→子の正規署名列、実予約後のworker処理能力に合わせたfixtureを `beec6b7f0` に固定。旧版全回帰の終了後に結果を照合し、残る別原因も統合する。新候補は未ビルド・未実走。[修正版のソース一覧](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/court-fixture-repairs.json)・[native診断](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/inherited-prefix-diagnostic.log)・[登録型診断](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/registered-prefix-diagnostic.log)

## 16:56 JST　旧Court回帰で隔離開始条件を満たさず

固定候補 `86908e665` の `fresh_public_bond_service_native_public_prefix_inherited_convicts_all_custodians` は通常役務の搬送と通報を実行した後に失敗。全回帰は続行中で、失敗理由と件数は終了ログで確定する。修正後の検証と容量検査を通すまで新genesis枠は未使用。[回帰ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/private-regression.log)

隔離会期で検証する固定版は `86908e665`。後続差分 `b7daab75d` に通常CLIの接続別TCP統計と、未解放義務を含む周期容量の集計を保存した。Macの自己所有loopbackで送受信各5 B、再送0 Bの記録を確認した。Linux実接続、Courtの実資料搬送、後続差分を含む最終統合ビルドは未検証。隔離会期の成果は起動票のバイナリに対応付ける。[固定した7ファイル](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/post-session-observability.json)

公開入力で測ったサイズのTB1とCourt 2件が同一位置に重なるとtransient Massが81,052不足する。公開入力193ブロックの再集計を保存し、期限内の複数位置への振り分けを通常の共有予約で検査する。経済容量には運転開始時点の既存拘束と解放時刻を加え、期間内ピークと終端残を分けて評価する。実測したClaim・受賞・拘束額は次会期の台帳と突き合わせる。[公開枠の計算](testnet12-public-capacity-evidence.md)・[経済の観測先](testnet12-cycle-dependencies.md)

## 次のCodexが引き継ぐ無人連続運転の検証

固定版の署名対象と既存証跡を照合する。今回の追加1会期は、下記のビルド・回帰・容量条件を満たしてから開始する。下記の3資料を使い、Minerの配送と次Job、同時Courtと後継VSS、同一支払元の未解放lotを同じ枝で追う。各資源の実測上限と未測定項目を公開判定に引き継ぐ。 [状態遷移と依存](testnet12-cycle-dependencies.md)・[モデル別実測](testnet12-model-throughput.md)・[公開枠と累積義務](testnet12-public-capacity-evidence.md)

管理GCは保持中と記帳済みのClaimをIDで重複排除して累積枠を数え、未完了記録だけを起動時に復元する。元の累積承認枠を使い切ると新規受付が止まる。署名済み世代の切替、稼働中に複数受付が集中する境界、元期限における実解放は実走で確認する。配送並行化と累積枠の修正は `57c0a6aaa` で統合し、現在の検証候補 `86908e665` に含まれる。固定候補のRust回帰・Mac通常版・Linux配布物の結果は個別に記録する。[固定候補の入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/linux/preflight.json)

追加の隔離8ノードは条件付きで1会期承認済み。ソースのビルド・回帰・容量確認後に独立genesisを生成する。最大2 Job、setup 3,000秒、全体7,200秒、新規ROLE V2発効DAA 41、8台ACK・47,500ms・100倍上限。実行枠は未使用。[承認された費目別上限](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/approval.json)

通常運転のPython側は `14cd9b1f423b314255ca804964344bb2982ab3c1` に固定。ROLE descriptorのdigestをPreflight・8台のNode・Miner/Panel/受賞確認に渡す接続を変更し、関連回帰44件（23＋21）が通過。全区間47,500msの時計はsetup 0.920実秒・引継ぎ後0.475実秒。時計のオフライン回帰12件が通過。実走開始は未実施。[固定スクリプトのSHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/drill-profile-source.json)・[接続回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/ordinary-drill-regression-final.log)

先行候補 `d2aab30c4` のNode全回帰は1,199成功・88失敗・1 ignored。CLI 411件・ライブラリ25件は別実行で成功。通常の通知socketは短いtempパスで単独成功した。旧G14・private factoryの発効順、Panel/producerの実装配線監査、Cargo既定メンバーの整合を調査・修正して候補に統合する。新genesis・資金操作は未実行。[Node回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/private-regression.log)・[CLI回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/separate-misaka.log)・[モデル実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/retained-memory-direct.log)

88件の失敗を分類し、旧private/G14 profileの発効依存、実行経路の監査、既定ビルドに必要な2 crateを修正。新候補は `86908e665a50f7816b13d6e531495822007667a8`。短い隔離tempで全対象回帰を開始した。旧G14 FullのDAA 0/40は計費recordがなく拒否される。Fullの正検査は既存recordのある18,400、RouteOnlyは0/40で確認する。公開用記録表の新規発効は含まない。承認済み会期は回帰・実モデル・容量が揃うまで未使用。[固定候補のcommit照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/actual-commit.log)・[一括回帰ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/private-regression.log)

## 2026-12-12 14:55 JST　隔離35932d9e終了、新規Claim 0/2

会期は12:54:47から全体上限7,200秒まで。設定作業は1,363.795秒（上限3,000秒）、資本実効待ちは4,759.245秒。DAA 1452の資本、同一台帳のPreflight（1回目で許可）、通常worker 11本の起動を確認。初回Job `7f2d667a…` の実推論は17.147秒、元Ticketは自然落選し送信取引は0。後継の実推論開始は0。新規Claim・G14完全再実行・4台Final・受賞・報酬拘束は各0。600秒の推論開始間隔は未測定。[通常Minerの計測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/ordinary-workers/timing/events.local-paid.miner-0.5032-86f7ebfa72b759402e4d8cff55ab95de.jsonl)・[起動許可](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/lifecycle-admitted.json)・[セットアップ実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/setup-timing.json)

4台の共通枝にROLE Ready 16/16とBlue 3172があり、同ブロックのROLE freezeが欠落した。指定費用を持つnode-3には署名意図が保存されず、node-1の空heartbeatは親の出現から241 msで同位置を消費した。前回成功時は1.891秒。後継KEY・HCR・EXECに必要なこの遷移を優先して修正・検証する。両EXECの指定Blue 2962→3642の実生成時刻差は761.148秒。隔離の100倍上限下でも、通常heartbeatの120秒＋猶予20秒を62秒刻みで満たすには3刻みを要する。候補の時計見積もりにはこの140秒を使い、固定した処理速度を実走で評価する。[ROLE両会期の比較](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-freeze-3172-comparison.json)・[4台の履歴](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/read-history.log)

最後の資源標本はDAA 1939／Blue 3887。会期は元の時間上限で終了コード1、8ノードは各0で終了しDBを保全した。追加genesis 1回の承認枠は消費済み。旧会期の署名・資金・元期限を引き継ぐ再実行は行わない。ROLE V2は今回無効。次の新規会期は修正版の一括検証後、対象版・発効条件・費用と時間上限を特定して判断する。[会期終了](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/exit.json)・[ノード終了](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/native-close-1797054888127218000.json)

### 14:58 JST　実走後の修正を固定

`d2aab30c4fde020cda2ca446f9ef50d83f469ad3`（親 `96177e8df`）で、正規ROLE・PANEL・EXECの指定Blueの空heartbeat待機、指定holder側の費用確認順、nonceの重複照合、140秒のheartbeat条件を使う隔離時計見積もりを固定した。選択親・必要なReady・元期限を照合し、同じBlueの待機は最大4秒を1回に限る。47.5秒刻みと処理時間20%短縮を合わせた587.454秒は比較見積もりで、実測の合格とは区別する。次の新規会期の時計設定は未確定。

固定版の時計・計測・ROLE台帳・fleetのPython回帰16件が通過し、[実checkoutの埋込commit](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/actual-commit.log)を照合した。Mac候補の[一括ビルド記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/private-input.json)に通常Node・CLIと隔離版の結果を連結する。旧Mac生成物21本の内容と参照を確認して整理し、整理直後の実空きは28,235,952,128 B。[整理証跡](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/retired-executables.json)

## 2026-12-12 13:57 JST　配布前の停止DB照合と次の検証版

Seat5・Seat7の停止DBは2台合計1,903ファイル・13,079,634,641 B。各ファイルの内容が停止時manifestのSHA-256と一致し、照合前後で稼働中の公開ノードのPIDは一致した。[Seat5の照合票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-stopped-db-hash-01/seat5-verify.json)・[Seat7の照合票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-stopped-db-hash-01/seat7-verify.json)。公開候補を用いたDB移行・復元は今後の検証項目。

隔離運転中の `1c2f9459d` を親に、次回検証用ソース17ファイルを `96177e8df6889d615ec69c0062dddb4df3366e29`（tree `f82c4a11b2020b85c5464c7cc74743e6ba680258`）でローカルに固定した。[検証用Gitリポジトリ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/candidate.git)のrefは `refs/heads/codex/t12-release-observation`。4台のROLE台帳行からのroot再計算・再起動後の照合、分岐変更後の計測、署名済み受領記録とTCP接続別バイト数の観測、停止DBの独立コピー照合を含む。PythonのROLE・fleet・計測回帰は合計14件通過。Rust一括ビルド、物理搬送の実測、新規ROLEの実解除は未実施。稼働中の会期は起動時のバイナリ・設定を使用する。

## 2026-12-12 13:15 JST　隔離 35932d9e の初期配賦完了

固定版 `1c2f9459d3fa435eb52ca5c002548467aa8bf708` の追加1回は12:54:47 JSTに開始済み。4席の初期KEYが選択枝に入り、321件の異なる出力を確認した。合計410.615 BILI、分割手数料0.8025 BILI。運転スクリプトが予定の8台のholderへ切り替え、全8台が同じ時計値に応答した。モデル資本実効化、2件の推論開始・Claim・Final・受賞、600秒間隔はこの時点で未確認。[起動記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/launch.json)・[配賦](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/initial-setup/execution/all-321-allocations.json)・[段階記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/stages.ndjson)・[8台の応答](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/active-fresh-eight-ack.json)

次の担当はこの運転の終了記録と通常workerの計測を引き継ぐ。署名前に固定したこのgenesisではROLE解除V2は無効。解除V2の検証には発効済みの契約、元期限前後の4台のrootと拘束額、再起動・IBD・reorg後の照合が別途必要。[固定版の検査範囲](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/private6/offline-verification.json)

Linux配布物と停止DBの移行は[対象バックアップと照合手順](testnet12-linux-db-migration.md)に従う。既存のIBM・host95の停止DBはファイル名とサイズを照合済み。本文の各ファイル内容のSHA照合、候補による移行・復旧は残る。

### 公開前に残る3項目の実行先

| 項目 | 現時点の成果 | 合格に必要な次の証跡 |
| --- | --- | --- |
| [ROLE解除V2](testnet12-role-v2-verification.md) | 次候補の隔離Node・CLI・復旧レビューで同一の発効記述とSHAを指定できるようにした。旧8 BILIはDAA 2033〜2035の4台で照合済み | 固定ビルド、発効済み新規契約で期限前後の解除額と4台のroot、restart・IBD・reorg |
| [Court・共有枠・経済容量](testnet12-public-capacity-evidence.md) | 公開・隔離の計測元と単位を整理。次候補の公開GC2検査CLIでcalendar幅・位置別上限・Minimalサービス間隔を出力する変更を追加 | CLIのビルドと実出力、同じ選択親での競合、実搬送と6時間保持のピーク、実受賞後の会計 |
| [Linux配布・公開DB移行](testnet12-linux-db-migration.md) | IBM・host95の停止DB計1,912ファイルの名前とサイズが目録と一致。先行候補1c2向けLinuxビルドの入力を照合 | 最終ソース固定後に通常Node・CLIをビルドし、DBの各ファイル内容、移行・復旧、配布SHAを照合 |

<!-- t12-fence-sync-72005980 -->
## 2026-12-12 12:27 JST　追加隔離 72005980 の記録

**公開判定は保留。** 別承認の隔離1回を `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で使用。旧台帳と旧8 BILIを保全し、独立した鍵・DB・テスト資金を使用した。8ノードと4観測者はMac Studio上で1人が管理する。初回・後継ともにJoint Readyを選択枝と署名要求で照合。初回の有償推論は1件完了し、Ticketは自然落選した。後継EXECでは同居ノードのheartbeatが指定Blueを先に使用し、最後の受取先手数料の署名前に安全停止。2回目の推論開始なし。Claim・完全再実行・G14 Final・自然受賞・報酬拘束は各0件。600秒間隔は未測定。4台一致のDAA 1818／Blue 3642で8台とも終了。今回の承認枠は使用済みで、再開・署名の使い回しは行わない。次の隔離1回に限り条件付きで別途承認済み。下記の条件が成立するまでは新genesisを作成しない。 [実走と停止の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/result.json)

新規ROLE解除V2を検証用 `de92771df828be922470233c14d0acbacf97d192` で固定し、同じ38ファイルの差分を作業ツリーに反映した。Rust対象483件中480件合格、失敗0件。手動容量計測3件は未実行。旧8 BILIは元の拘束を維持し、公開網の発効DAAは未設定。今回の隔離実走は従来版のためV2の現物検証には数えない。 後継EXECの競合対策を別の検証コピー `86d8a07a676158d26e92893e18ac40f4f1d125e9` で固定し、2ファイルを反映。関連12試験が通過。実ノードでの再検証は未実施。 後継のVSS通信後の待機を含む統合版 `1c2f9459d3fa435eb52ca5c002548467aa8bf708` の同じ43ファイルを元の作業ツリーで照合した。通常Mac版ノード・CLIはROLE版 `de92771df` でビルド済み。統合版は運転スクリプト663件、実装に関連する13件、隔離時計12件、保存済みのMetal 3件が通過した。新genesisでの追加1回はビルド、回帰、実モデルの短縮確認が前提。現時点で未使用。 [検証範囲](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/scope.json)

[初回復旧と321件の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/checkpoint.json)・[実走の段階記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-fence-sync-01/runtime-eight-1797038263820667000/stages.ndjson)

<!-- /t12-fence-sync-72005980 -->

<!-- t12-c320-role-v2 -->
## 2026-12-12 09:26 JST　隔離実走 c320e23a の停止と新規ROLE解除の採択

**公開判定は保留。** 固定版 `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で承認済み新genesis 1回を使用した。隔離8ノードの起動時は4観測者の選択点が一致した。DAA 9／Blue 19で接続を再確立する間に、4台一致を待つ20秒の制限に達した。観測3台へのブロック伝播は採掘側の記録から21.461〜21.540秒後。最終的な4台一致は未確認。273.302秒で8台とも終了し、初回復旧の署名、初期配賦、推論開始、Claimは各0件。600秒間隔は未測定。[停止記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/holder-priority-control-01/result.json)

新規ROLE限定の解除を採択した。旧8 BILIの拘束と全履歴は維持し、発効DAAの設定と公開配備は保留。[実行計画と最新の停止条件](testnet12-resolution-and-release-plan.md)を先に確認する。

<!-- /t12-c320-role-v2 -->

[障害の解決と公開までの実行計画](testnet12-resolution-and-release-plan.md) に、次回の隔離実走、ROLE拘束対策、公開の判定順をまとめた。

## 2026-12-12 08:27 JST　隔離候補 7d6dfb8b1 の検査、実走は未達

**新規Claim 0/2件、実際の推論開始0件。600秒間隔は未測定。** 実走したのは `ead948754250f05a70be3263909ca36e5263e1a1`。4台でDAA 2053・Blue 4119の停止時点を照合。下の[実走記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/two-job-result.json)と[後継交換の集計](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/successor-exchange-counts.json)を参照。個別の起動枠は使用済み。既存の台帳、鍵、DB、署名履歴と拘束を保全する。旧Job・旧資金の再利用、再送、同じ開始票での再開をしない。

修正後の検査用コピーは `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e`（親は `6b5291628a1fc9df33ae8579bc749931d590294c`）。[Mac Studioの統合検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/offline-verification.json) はオフラインで計1,109件合格（Python 663、CLI 410、ライブラリ 25、ノード関連の抽出試験 10、SmolLM2実モデルの別試験 1件。別モデルQwen2.5の拡張試験1件は対象外）。この版での新規genesis・ノード起動・署名・送信は未実施。主作業ツリーの既存差分を維持し、外部へのpush・公開配備は行っていない。

### 判定と再現条件

- 初代の必須位相Blue 2698を欠いた実履歴は、4台が同一のDAA 1466を返した時点で修正後の履歴検査が拒否した。ADR-0060のheartbeatと同居するfloorの送信をノード単位で排他し、直前に選択親・親集合を再確認。ネットワークから受信する分岐や処理の遅延まで排除する保証はない。
- 後継4席のKEYはDAA 1600、1601、1601、1602。HCRは1603、引継ぎの取引は1630。保存名から数えた非公開交換はPANEL 9行＋20 cross、EXECとROLEは各12行＋48 cross。最早のBlue期限から優先し、5回に1回は最長待機の用途に譲る。既存の暗号・期限・転送上限・資格条件を維持する。期限内の交換完了は実走の判定項目。
- TB1の登録は元のBlueとDAAで判定する。登録済みjournalからの復元を優先し、Joint Readyがないままどちらかが閉じた場合は後続Jobに置き換えず停止。委員担保は手数料署名前に照会し、実署名済みパケット、署名後の先端、送信時の担保確認を継続。曖昧な署名後の再試行は許可しない。
- 24ビットのPoWと時計条件を維持。CPUとMetalで探索範囲を分割。[保存済みDevnet入力3件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/metal-devnet-offline/result.json) は元の解と上位範囲の解を全件再検証。実際の推論開始間隔は未実証。
- [ROLE残存の分析](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-local-publish-verification-01/role-sweep-analysis.json) と [期限後の検証](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-local-publish-verification-01/role-sweep-final.json) を参照。旧台帳へ遡って解除処理を加えるとrootが変わりうる。新規適用境界・再生・再編成・IBDの互換性を確認するまで解決済みとしない。
- 次回は追加の隔離1回に関する承認と費目を確認後、独立した鍵、DB、テスト資金、固有のgenesisと対応する2 Jobの原本を作成し、新しいmanifestの照合・初期設定・同一4台Preflightから開始する。初回と後継の両方でJoint Ready、実際の登録・推論開始、完全再実行、G14 Final、自然受賞、報酬拘束、次Jobを追跡する。600秒の判定は同じ実走での2つの開始記録を用いる。公開操作、外部入金は別途扱う。

### 検査した範囲

`--locked --offline -j2` のmacOS private-integration-clock、EVM、paid-devnet のdevビルド。[比較した11ファイルとハッシュ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/snapshot.json)、[コンパイル記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/isolated.log)、[署名前の判定検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/pre-sign-review.json) を参照。CLIの試験はこのビルドの依存ファイルを再利用。最初の試験用コンパイルではCARGOの指定がなくBorshで停止。ビルドと同じCargoを指定して合格。[実モデルでの固定入力再実行](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/smol-offline.log) は今回と同じSmolLM2の実体を使い、出力・仕事量・root・Ticketと保存資料の先頭と末尾の位置を照合した。通常試験で除外された2件のうち、この1件を独立実施。未成立の2 Claimの再実行には数えない。Consensus・P2P・RPC・Cargo.lockに差分なし。コア全回帰、公開release、移行、Linux、restart・reorg・IBDの新規検証を含まない。保存済み資料や旧実行物の削除なし。

| 実行ファイル | SHA-256 |
|---|---|
| misaka-rfc12-private-node | `63ed98245c7aabd25877b5197aeb8267ff4548ac89a0bf203e2e88007bb508af` |
| misaka | `9825622681b820fdda9f829f803ce6baf65b0400ac09f510ac4cd4534ea3d835` |
| palw-evidence | `9c6f66b6bb3a224094320bbbab09f721ffb42880ad291c172450b9c1a3a5e9cd` |

統合検査記録のSHA-256は `3993926286255963702dfe25c785e04e0ad8fe24e5944c5fef82acc67e4fa328`。

## 2026-12-12 07:59 JST　bb5862d1 は全台停止、2 Claimと600秒間隔は未実証

[実走結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/two-job-result.json) は初回起動06:06:36から07:59:21まで6,764.619秒。上限7,200秒以内。初期setupは資本の有効化待ち3,255.025秒を除く1,953.226秒で、上限3,000秒以内。実走版 `ead948754250f05a70be3263909ca36e5263e1a1`、独立DBの隔離Devnet、運用者1人。承認済みの1回の枠は使用済み。終了点は4観測者共通のDAA 2053、Blue 4119。ノード8台は終了コード0、worker 11本と監督プロセスは終了。DB、鍵、署名journal、未コミットの既存作業を保全。既存のgenesisを再起動・再送しない。

初期KEYの4件はDAA 58、61、65、68で成立。委員同意を運ぶ手数料の署名直後に照会が失敗し、初期設定を一度手動復旧した。KEYと委員同意4件をそのまま使い、元の手数料入力・署名対象・上限・未送信を確認後に手数料取引1件だけを再構成した。元のメモリ上のバイト列は未保存で、直接比較できなかった。321出力と分割料は合計411.4175 BILI（上限412.22）。4台のモデル資本201.65333013 BILI実効化をDAA 1452で確認。後継の権限引継ぎも成立した。

旧版のPreflightは共通DAA 1466・Blue 2942で16合格、1条件付き、8実行時判定。07:33:25に通常workerを起動した。初回は同一親の2ブロックが合流して必須のBlue 2698が欠落。PANELのReadyが成立せず、[修正後の履歴検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/preflight-replay-v1.json) では起動前に拒否。後継PANELは[非公開交換の保存名の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/successor-exchange-counts.json) で29/60、入力完備2件。EXEC・ROLEは各60/60。どちらのJobも登録できず、推論開始・新規Claimは各0件。完全再実行、G14 Final、自然受賞、報酬拘束、次Jobと実開始間隔はいずれも未実証。[Blue 2962と3642の採掘ログ差](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/selected-exec-log-times.json) は892.598秒。推論時間の評価には使用しない。

DAA 2038に4台でworker用40出力の全額未使用を照合。[ROLEの12件の証明](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-local-publish-verification-01/role-sweep-final.json) は親DAA 2033・2034・2035で全て一致。係争0件でも8 BILIの拘束が残存した。解除の事前判定が実際の確定経路に接続されていない。経済的精算、責任解放、資料削除を認める証跡はない。既存rootを変える変更や遡及解除は禁止。旧資金の再利用・公開操作・外部入金は実施していない。

## 2026-12-12 06:25 JST　隔離実走 bb5862d1 の初期設定と復旧条件

[追加の隔離1回の承認記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/review/decision.json) に基づき、固定ソース `ead948754250f05a70be3263909ca36e5263e1a1` を独立したDB・鍵・テスト資金で起動した。[元の開始票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/one-shot-start.json) は06:06:36 JST、上限は08:06:36 JST。setup上限3,000秒、合計7,200秒。元の2 Jobと費目上限を維持。既存ランへの書込み、別genesisの追加、公開操作は対象外。

[初期設定の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/review/initial-stop-and-continuity.json) でDAA 53の復旧と58、61、65、68の初期KEYを確認した。委員同意4件を保存後、DAA 71の署名時点と担保照会の一致を確認できず停止。4台の保存点はDAA 72、Blue 145。全8台が正常終了した。分割43件のうち確認ファイルは39件。未確認4件の扱いは4台照合で確定する。委員同意を運ぶ取引は手数料署名後、保存・送信より前に失敗した。初期KEYと同意署名は保全し、手数料取引は元の署名対象と決定性、未使用入力、未送信・競合なしを確認できた場合に限って同一内容を再構成する。

実証対象は同じ隔離台帳で通常経路を通った2件の新規Claim。4台同一選択点でのPreflightを経て、2件それぞれの選出席による完全再実行、G14 Final、自然受賞と報酬拘束、後続Jobを確認する。推論開始間隔はMinerの実イベント2件のCLOCK_MONOTONIC差が600秒以下なら合格。加速時計の機能試験として記録し、公開環境の判定は分離する。

## 2026-12-12 05:45 JST　EXEC修正版のMac隔離ビルド合格、追加実走は承認待ち

**保存済みgenesis eb73ca4e… は終了。再起動不可。** 初期KEYは席0の同一本文の再生成を含め4席とも収録。DAA 1452で資本実効化を4台で確認し、初回起動審査は通過した。setupは2,903.037秒、全体は6,150.605秒で停止。初回EXECはBlue 2962、DAA 1475で収録なし。4台の最終点はBlue 2968、DAA 1478。署名後にPANELが拒否した登録の再署名・再送、次の世代への代替、旧入力の再使用を行わない。初期KEYの承認は別の署名に適用しない。登録・新規Claim・実推論開始は各0件。完全再実行、G14 Final、自然受賞、報酬拘束、次Jobと開始間隔600秒の実証は未達。[元ランの証跡](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/same-genesis-exec-stop-and-validation.json)と[4台の台帳](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/exec-stop-four-wal.json)を保全した。

最終候補は独立した検証用checkoutの ead948754250f05a70be3263909ca36e5263e1a1。[ビルド結果とハッシュ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/offline-verification.json)、[運転状態](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/final-state.json)。元の作業ブランチは 5262e95ee17374b18310115d6e678c88ef8b32a8 のまま。候補の12ファイルが作業ツリーに一致した。元台帳を動かさず既存profile・genesisと8件の保管権限を再検査した。候補での初期設定、実動、署名・送信、公開操作、Linux配布版の検証は未実施。

### 変更の範囲と試験

- 前の実走版 2d2dd1379124f7cb4ed71a446b173f2bbb27c83a からの差分は [10ファイルの一覧](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/snapshot.json) を参照。通常CLIの初期KEYとMiner署名保存、モデルの事前検証、PANEL子の事前接続と証跡保全、EXECの支払先全件確認と各送信前の親照合、空候補の通常再選択を実装した。第一候補 50abef80fa6a のレビューで、MetalがCPU探索中に返した解を切替時に回収し損ねる可能性が判明した。最終候補で更新直前に同じ親と元ヘッダーを再確認し、有効な補助解を優先する。既存のPoW、取引選択、日程、費用、元の権限、確定条件を維持。5件の個別送信に部分受理の可能性が残る。署名または送信の結果が曖昧な場合は再作成せず照合を先に行う。
- macOS devビルドは15分16秒。前候補の中間バイナリは圧縮し復元後のSHA-256を検証した。停止済み実走版と最終候補の実行ファイルは元の形式で保全。[運転スクリプト653件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/openssl36-drills.log) と [更新監視3件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/watch-regression.log) が合格。同一CLIソースで本体408件、ライブラリ25件と実SmolLM2の参照モデル試験に合格。実動の開始間隔は未測定。試験用Qwenモデルを必要とする1件は未実施。変更のない合意コア34件は既存証跡の照合。RFC-0004、0007、0014、0015の判定を変更していない。
- 最終候補のSHA-256はNode 031c691245ca1673dd62b9fcb8995dfcc78dd95e8b0d5701e9e35312b9244010、CLI 86f221e786a30985c4f0b7bf594f579baf5d4994c1c7451909ca6c6196658d14、palw-evidence ce7722a25632a64f5eec9382dab9201fb8726dae0574d1d5e68dc269ac08068f。最終候補のディレクトリは /Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02。過去の開始票・鍵・承認済みの署名を流用しない。

### 次の実動条件

追加の隔離genesis 1回と2 Jobの署名・送信はユーザーへ照会済みで回答待ち。元の1回分は使用済み。追加承認後も、既存のDB、証跡と保持義務はそのまま保全する。新規の独立した鍵・DB・テスト資金、元の2世代の日程と費目別上限で再検査する。確認時の空きは25,260,908,544バイト、既定下限24,719,239,750バイトとの差は541,668,794バイト。実行前に物理空き容量と増加見込みを確認し、既定下限は変更しない。署名上限と同一台帳の4台照合が成立してから通常運転に入る。2件の実推論開始イベントが揃うまで600秒目標の判定を保留する。

## 2026-12-12 05:12 JST　初回EXEC失効後の通常ワーカー修正とオフライン検証

隔離genesis eb73ca4e… はBlue 2968、DAA 1478で停止中。初期KEY4件、資本実効化と起動審査は成立した。旧実行枠は使用済み。新規Job登録、Claim、推論開始はいずれも0件。推論開始間隔、2件の完全再実行、G14 Final、自然受賞、報酬拘束、次Jobを未確認。初回EXECの唯一の受付点はBlue 2962、DAA 1475。既存の署名や契約を巻き戻さない。

[停止・差分・試験一覧](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/same-genesis-exec-stop-and-validation.json) と[4台の保存記録照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/exec-stop-four-wal.json)を再検証した。稼働版は 2d2dd1379124f7cb4ed71a446b173f2bbb27c83a、停止後の修正は作業ツリー 5262e95ee17374b18310115d6e678c88ef8b32a8 の未コミット差分。新規隔離genesisの追加1回を照会済み。明示承認と修正版の固定ビルド、実行ファイルの照合、新しい台帳上の事前審査が揃うまで起動・新規署名・送信を行わない。既存の公衆網、台帳、資金、署名journalと保持資料を保全する。

### 実測と修正内容

- 運転開始から全台停止まで6,150.605秒。setupは2,903.037秒。Blue 2961と2962のノード1のheartbeat出力間隔は407ミリ秒。実際に署名・搬送へ使用できた時間は未特定。推論開始間隔の判定には同一ランの実推論開始イベント2件の差を用いる。高速化したブロックの時刻やプロセス起動時刻で代用しない。
- RFC-0014の元のEXEC受付、RFC-0007のモデル認可、RFC-0004/0015のTicket・受賞条件を維持。CLIはモデルのinventoryとtokenizerを先に検証する。同じハンドルと入力を使い、元の採択、枝、開示、クラス、ルート、葉数、変更検査を受付時にも行う。受付直前の4 Blueでは再照会を20ミリ秒にし、同一実体のネイティブPANEL署名者のRPC接続だけを先に準備する。
- unsigned審査後、最初の署名前にMinerの意図を予約する。PANEL依頼前に登録結果を永続化する。各ネイティブ署名者も最終の先端確認前に署名結果を保持する。全応答の回収・検証と既存の手数料意図の確認が済むまで手数料署名を始めない。個々の資金署名・EXECの各送信直前に先端を照合する。未完了の署名意図は自動再署名させない。外部署名者の既存の単発入出力形式は維持する。
- 通常のheartbeatは空候補のPoW中にpoolへの受理を検知した場合、通常のテンプレート選択・適応で同一親に収録可能な候補を確認すると再構築に進む。発見済みの解、元の採掘資格、既存の許可付き履歴再現経路を保全する。実際の収録は未実証。

### 停止後の検証範囲

Macでキャッシュ済みの依存関係を使ってCLI、Nodeを型検査。CLI本体408件、ライブラリ25件合格。本体初回は試験スタック不足で停止し、32 MiBで再実行。Qwenの指定モデルを要する1件は未実施。署名関連19件は本体と重複。テンプレート監視2件も合格。実SmolLM2の[参照データ再実行](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/panel-r2/model-offline.log)はinventory 6.027秒、保存を含む再実行135.243秒、343,216,384バイトで一致。[2入力のモデル測定](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/panel-r2/model-hot.json)の初回検査とトークン化は5.991秒と2.951秒、同じハンドルでの再照合各20回の中央値は0.169ミリ秒と0.167ミリ秒。これらの値はRPC、PANEL署名、実ブロック収録、今回の新規Claimを含まない。修正版の実走、配布用Linuxビルド、公開反映は未実施。

## 2026-12-12 04:47 JST　初回EXECが原期限を通過、全台停止・再起動不可

初期KEY4席と321件の配賦後、隔離genesis eb73ca4e… はDAA 1452で資本実効化を4台で確認した。[起動審査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/lifecycle-preflight-1.json) は起動許可あり、合格16、条件付き1、実動確認待ち8。setupは2,903.037秒、実効化待ち3,219.337秒を除外。04:47:05に有償運転枠を使用した。初回EXECの唯一の受付ブロックBlue 2962（DAA 1475）を通過。04:47:33にDAA 1478、Blue 2968で4台一致、8プロセス終了。新規Job登録・Claim・推論開始は各0件、600秒間隔は未測定。

[ワーカー0のエラー](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/ordinary-workers/worker-0.stderr)はPANELの支払先承認のgenesisまたは先端不一致。設定と権限上のgenesisは一致し、先端移動が有力。要求した親の記録がなく厳密な失効箇所は未特定。Miner登録のowner、funder、2つの資金入力の署名処理を通過したがパケット未保存。拒否を記録したPANEL子は署名前、並行する他2子は不明。初期KEYの限定許可を適用せず、署名再生成も期限延長もしない。4台の選択枝で運転前から停止まで23ブロックにJob用40入力の使用なし。[停止時の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/stop-obligations.json)ではCourt・資料保持義務の全件解除は未確認。DB・署名記録・証拠を保全する。

元の契約は第3世代への代替を許さない。残りのJob単独起動、既存枠の再使用、旧台帳の巻戻しは禁止。通常経路の修正と試験を進め、新しい隔離genesisの追加承認を得た場合だけ次の運転へ移る。既存2世代の日程・費目上限を守る。

## 2026-12-12 03:53 JST　初期KEYと321件の配賦が完了、資本実効化待ち

[再生成承認](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/review/key-replay-approval.json)の範囲で席0の同一本文を1回だけ再署名した。元の各支払元と鍵を維持し、1席当たり652,062 sompiの取引を1件ずつ確認した。DAA 82、86、89、92で4席すべてを観測した。未確認の配賦2件は元の署名済み取引を再送し、DAA 79で元の14件が一致した。[初期設定の検証結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/same-genesis-initial-setup.json)

DAA 105でモデル採択と採掘許可、109で資本201.65333013 BILIの収録を確認した。DAA 223で配賦321件が揃った。配賦410.615 BILIと分割料0.8025 BILIの合計は411.4175 BILI。後継用208入力、初期未使用61入力とKEY4席の釣銭を照合した。保持者8台のサービスに切替済み。

[監督プロセスの進捗](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/stages.ndjson)と[最初の実行枠](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/one-shot-start.json)を優先する。既存運転に別の起動・署名・送信を重ねない。setupは2,861.761秒消費。DAA 1452への自然な待ち時間だけをsetup集計から除き、全体は05時05分03秒まで。資本実効化、同一台帳での有償JobのPreflight、2件の実測を継続する。

## 2026-12-12 03:33 JST　同一台帳での復旧手順はオフライン照合済み、署名再生成は未承認

[オフラインの検査記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/carry-offline-examination.json)と[現在の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/initial-key-75-status.json)を参照する。初期KEY席0の本文を公開情報で復元し、元の3,045バイトと照合した。同じ取引を生成するには署名計算を再び行う必要がある。保存済み署名の再送には該当しない。ユーザーに対象を限定して確認中。未承認の再署名、追加送金、起動票の更新、時計の変更、別genesisの作成を行わない。

承認が届いたら元の開始時刻と残り枠を先に照合する。03時55分03秒に初期setupの残りは0秒になる。新しい時間枠を自動追加しない。監督プロセスは現在稼働していない。元の検査用コピーは /Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/checkout、実行ルートは /Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01。固定版CLIが対象。後から作業ツリーに加えたjournal修正は組み込んでいない。

初期KEY署名再生成の対象は、確実に未送信かつKEYパケット未保存の当該エラーに限定する。元の本文・鍵・費用入力が一致し、4台の照合で未使用と確認できる場合に限る。手数料は1席652,062 sompi、各席支払い1回。同じ選択枝のDAA 63、67、69、71、75の証跡を確認する。元の12件の受理と残り2件の既署名取引を照合して競合・不明時は停止する。

実行入口は [carry_eight.py](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/review/carry_eight.py)。作業ディレクトリは実行ルート。umask 077、stack 65520 KiB、RUST_MIN_STACK=16777216、OpenSSL 3、/opt/homebrew/bin/python3 -B、FRESH_DEVNET_NEXT_LOCK=/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/next-native-2d2dd1379124f7cb4ed71a446b173f2bbb27c83a.json。引数なしで再検査し、実行は同じcatalogと元の期限内でのみ可能。[carry_keys.py](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/review/carry_keys.py)の承認照合には実際の回答内容を保存した記録だけを渡す。承認の有無にかかわらず4台の実状態を検査する前に有償Jobを起動しない。

## 2026-12-12 03:31 JST　eb73ca4eはDAA 75で全台停止、KEYの署名後に保存が中断

[今回の確認結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/initial-key-75-status.json)。同じ8台の保存DBで復旧した。停止時のDAA 63のブロックを4台で確認し、前任3席の元の承認を保持したまま、手数料554,025 sompiを1回支払った。DAA 69で[4台の復旧確認](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/four-node-funded-recovery.json)、71で[モデルコンテナの結合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/initial-setup/execution/model-binding-selected.json)が成立した。モデル採択や資本の実効化には未到達。

初期321出力のうち14件を送信、12件は出力を確認した。[停止台帳の4台照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/retained-75-wallet-observation.json)では12件がブロックに存在し、次ブロックによる受理の記録は11件。2件は送信済みで未確認。元の署名journalとTxID、4台の選択枝・UTXO・poolを再照合する。同一の署名済みバイト以外で送信せず、結果不明・競合時は停止する。

初期KEYの席0では、通常CLIが署名後の選択先端変更を検出し、パケット保存前に終了した。送信なし。3,045バイトの公開本文は保全され、元の資金入力も特定済み。元署名パケットは保存されていない。署名前の拒否として扱わない。同一署名の再生成は個別の決定まで保留する。全8台の終了コードは0。DAA 75、Blue 151。新しい枠、genesis、旧契約起動は不可。setupは03時05分03秒起算3,000秒、全体の上限は05時05分03秒。停止待機時間も算入する。

作業ツリーでは初期復旧CLIにRPC接続後の先端入力を加え、KEYの署名後の最終RPC前に取引を専用journalへ保存するよう修正した。CLIの型検査と[モジュール試験12件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/binding-regression.log)に合格。起動済み候補 2d2dd1379124 は維持した。修正後のCLIは実走未検証。2 JobのPreflightと実測は未完了。

## 2026-12-12 03時20分 JST　隔離eb73ca4eの初期復旧

[候補の検証](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/all-fixed-verification.json)では隔離向けのNode・CLI・providerをビルドした。新規Python回帰653件、テンプレート3件と旧4トランザクションの再検査が合格した。未変更の合意コア34件は旧証跡を照合した。今回の固定版の公開用バイナリとLinux互換性は未判定。

[起動記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/one-shot-start.json)は03時05分03秒から05時05分03秒まで。初期setupは累積3,000秒。旧プロセスの停止中もこの枠を維持する。初期確認は全8台接続、観測4台が同一台帳。DAA 40以降に初期復旧を3席が承認した。手数料の通常CLIが確認に約2秒かかり、照合中に先端が動いた。16件とも署名前の明示的な拒否。支払パケットと送信は0件。全台がDAA 63、Blue 127の4台照合後に終了した。[署名前の照合記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/stopped-cut-reconciliation.json)

再開できるのは同一の隔離DB・時計・記録・未使用入力と同じ証明書を保つ場合に限る。起点時刻や原期限は変更しない。初期復旧はDAA 103未満、資本の収録は732未満、実効化は1452。今回の2 JobのEXEC期限は1482と1822。新しいgenesisと別のJobを作らない。

## 2026-12-12 02:55 JST　07f13終了、隔離eb73ca4eを1回準備

旧実行枠は使用済み。02時25分04秒に開始し、02時31分56秒に全8台を停止した。観測4台はDAA 1629、Blue 3265で一致した。[追加配賦照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-window-02/funding-reconciliation.json)で新規208出力と既存46出力を確認した。追加分は20.8 BILIと分割料0.52 BILI。全4席のKEYが選択枝に入った。手数料は合計2,608,248 sompi。DAA 1601の同一ブロックに入った3席に登録の効果がなく、1602の単独1席だけが登録された。HCR期限を過ぎ、新規Claimは0件。旧DB、旧journal、署名済み履歴を保全する。旧Jobと旧開始票を再使用しない。[4台の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/07f13-hcr-review-02/four-node-hcr-review.json)

合意規則を維持し、通常テンプレートの初回選択と補充で共通ROLEの登録競合を次ブロックへ送る。実TxIDで[192通りの回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/07f13-hcr-review-02/replay.log)を確認した。作業ツリーの差分を残し、隔離検証用コピーに候補 2d2dd1379124f7cb4ed71a446b173f2bbb27c83a を固定した。

[追加承認](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/review/decision.json)に従い、独立した鍵で[隔離genesis](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/manifest-summary.json)を1回作成済み。再作成禁止。通常の8台構成で同じ選択状態の4台を照合する。新規2 Job、初期setup 3,000秒、起動後全体7,200秒、2世代の原日程と[費目上限](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/unsigned-next-stage-authorization-plan.json)を維持する。初期入力の準備段階。未署名。新台帳の実動Preflight、2 Claimの完全再実行・G14 Final・自然受賞・報酬拘束、次Jobと開始間隔を別々に判定する。公開操作、旧資金利用、外部入金は禁止。

## 2026-12-12 02:26 JST　隔離07f13で追加配賦を開始

累積setup 3,000秒と新しい実行枠1回をユーザーが承認した。[時刻の変更記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-window-02/setup-authorization.json) と [開始票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/execution-02.started.json) を固定。前回は停止まで240秒、既消費合計1,292秒、今回のsetup残りは開始時点で1,708秒。開始は2026-12-12 02:25:04.911266000 JST、setup期限は2026-12-12 02:53:32.911266000 JST、絶対停止は2026-12-12 04:25:04.911266000 JST。旧開始票と署名履歴を保存し、元のDAA・Blue・資金上限を維持する。対象は同じ新規2 Jobまで。追加起動・再配賦は禁止。

固定e8、8 DB、8候補、2入力、既存署名と未使用journalを照合し、オフライン31試験が成功。8台の新しい時計応答と完全接続、元の4台のDAA 1498／Blue 3003を照合。[原資4本・Job40本・provider2本の同一選択点](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/funding/initial-46.json) で競合なし。2時26分に追加配賦を開始した。[実行履歴](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/owned-events.ndjson) と [署名済み配賦の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/funding) を確認してから次の判断を行う。

## 2026-12-11 22:43 JST　07f13 新2 Jobの承認と、追加配賦前の停止

ユーザーは隔離の1〜5を承認済み。以前の「未承認」は提案作成時の状態。承認は [next-series-07f13-1to5/approval.json](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5/approval.json) に保存した。新規208本の配賦と分割上限は合計21.84 BILI、追加ROLE責任4と2 Claim合計責任71,533.22890026は別枠。公開更新は対象外。

- 開始票は [new-series-01.started.json](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/new-series-01.started.json) の1件。12月11日22時34分12.733590秒に起点を固定し、絶対終了は12月12日0時34分12.733590秒。旧1052秒を含む累積setup上限1800秒は起点後748秒、12月11日22時46分40.733590秒まで。承認待ちも経過に含む。別の開始票を生成しない。
- 旧321件の配賦journal、署名前拒否15件、Job40本とprovider2本の未開始記録、4原資、追加宛先208本、追加8枠を照合した。最初の起動はメインスレッドのOSスタック不足で8台とも異常終了。旧ランのソフト上限65,520 KiBを親シェルで復元し、Rustワーカー16 MiBで復旧した。全8台の新しい時計応答・完全接続・4観測台の同一ブロックを確認した。
- 資金処理が開始票の元プロセスIDを要求し、復旧プロセスを拒否。新規の資金署名・送信前に停止。選択点はDAA 1498／Blue 3003、元の選択親・状態root・UTXO commitmentと一致。時計の指示値も不変。8台ともexit 0、残存0。新配賦0、Claim 0。全債務清算や資料解放は判定していない。
- [停止照合結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5/closed-01.json)、[4台の停止点](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/last-cut.json)、[全8台の接続](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/evidence/stack-recovery/live-ready.json)、[試験31件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5/tests-closed-01.log)。復旧時に開始票・直前の終了記録・所有PID・排他ロックとコードのハッシュを連結する変更を準備。オフライン検査は合格、実運転の復旧確認は未了。
- 次は累積setup枠の判断。延長は適用していない。元の時計・開始記録・期限を保全し、残時間が不足するときは送信を始めない。再開できた場合も4原資＋40 Job＋2 providerの未使用・競合を4台の同じ選択点で照合し、各段階の正規認可後にのみ進める。旧1482、E9、別の準備中の実行コードからの重複起動は禁止。実親のHCR・新権限、正式Preflight、2件の完全再実行・Final・自然受賞・報酬拘束と実間隔は未確認。

## 以前の確認記録

**2026-12-11 22:12 JST、Remote DesktopのMac Studioで確認。公開Testnetは未更新。新規Claim 2件を同じ無人ランでFinal・自然受賞・報酬拘束・次Jobまで通した合格実績は0件。** 隔離devnetの旧ランとLinuxビルドは終了している。確認時にMac上の対象ノード・Cargo・Rustコンパイラは稼働しておらず、隔離ランの排他ロック保持プロセスもなかった。

作業元は [t12-release-acceptance checkout](/Users/wata/.codex/worktrees/t12-release-acceptance/MISAKA-testnet) の `codex/t12-release-acceptance`。確認時のHEAD・リモート `pre` は `5262e95ee`。作業ツリーにはRemote Desktop側のPython修正、関連試験、PLANS.md、残作業文書の未コミット差分があるため、チェックアウト変更前に保全する。固定Rustソースは `e8e76898e4161511c4fa43d4c128ee62d721629c`。以前のGoalは解除済み。新しい実行は次のユーザー指示と個別の承認範囲に従う。

## 確認済みと残作業

| 項目 | 確認済み | 残り |
| --- | --- | --- |
| 同一固定版の検証 | 通常・隔離ノード、CLI、補助ツールのMacビルド。Rust 28グループ、公開GC2・旧契約34件、Python 650件 | 保存済み回帰を再利用し、次回の通常Miner→同一選択点Preflightを実台帳で確認 |
| 隔離初期セットアップと資本 | 同一genesis `07f13d25…` の321配賦、4 KEY、モデル採択・市場・採掘許可。DAA 1452で実効資本201.65333013 BILIを4ノードで照合 | 元の合意条件を満たす次のROLEとJobの入力・資金・権限を実台帳で照合 |
| E9の実走 | 16 MiBのRustスタック環境で通常holder 8台を起動。元EXEC締切DAA 1482を超えたため、Preflightが開始を拒否。DAA 1498／blue 3003で停止し、8台とも残存なし | 元Job0を失効したまま保持。正規後継を使う新契約を承認・固定・実行して無人合格を確認 |
| Preflight修正 | 重複する前段のworker inspectionを減らすPython差分を作業ツリーに適用。固定資料・fixtureの検査33件が成功 | 同じ修正と予定する入力が、次の承認済み運転の通常経路で元期限内に成立することを確認 |
| Linux配布 | 固定e8の通常Linux x86_64 musl `kaspad`・`misaka` をビルド。Seat5へ一式を静的転送し、現在の公開profileを使った隔離新規DBで起動・確認・終了を実証 | 起動確認と同じ環境設定を最終4台向け配布案と照合。必要な公開前の実走、配布構成固定、適用承認を完了 |
| 公開更新 | 読み取りで現行公開profile・バイナリ・起動構成を調査。候補e8を使う4台向け案を準備 | 公開配備・サービス切替・必要な発効の承認と適用。公開Testnet自体の更新は未実施 |

E9は `startAuthorized=false`、`signing=false`、`submission=false` で通常Claim worker未開始。停止時のClaim候補は0件。停止時の義務記録は部分証跡であり、全決済・全Court案件の終了や資料削除を認める証明には使わない。

## 次のCodexへの実行指示

1. **元の作業と停止状態を確認する。** `AGENTS.md`、[設計原則](../PRINCIPLES.md)、[状態遷移・契約対応](testnet12-lifecycle-contracts.md)を読み、HEAD・未コミット差分・リモートpre、保存済み台帳・ロック・実プロセスを再確認する。差分・鍵・署名journal・one-shot・DB・時計・資金・資料・未決義務を保全する。旧E9を再起動する前に別の作業が始まっていないか確認し、二重起動・二重ビルドを避ける。
2. **期限を過ぎた旧Job0は再開しない。** 旧EXEC締切DAA 1482より後のDAA 1498で停止済み。旧ランの壁時計上限は **2026-12-11 21:48:34.753913 JST** で終了。旧契約・旧承認を変更して延命しない。新ランの時刻原点・絶対停止時刻・上限は新契約の承認時に固定する。新案は新launchから最大7200秒を提案している段階。
3. **新しい同genesisの2 Job案を、署名前に具体化する。** 最新の案は `UNAPPROVED_UNSIGNED_NOT_EXECUTABLE`。まず元の正規ROLE選出・4選出席のKEY・前任3/4のHCRが **DAA 1629未満** で成立する必要がある。実第1後継authorityを使うJobのEXEC締切候補は **1822**、実際の第2後継を使うJobは **2162**。次のHCRの元期限は **1969未満**、元のdrain候補は **2374**。実選出が未観測の段階では席とauthorityを決め打ちせず、元ScheduleOpeningから導出された期限をnativeの見積もりで照合する。
4. **新規資金・権限の範囲を承認に結び付ける。** 記録上の元Job用40出力は同用途再利用候補。新第2後継候補への208出力は20.8 BILI、分割手数料上限1.04 BILI、合計最大21.84 BILI。選出4席分の役務料上限0.728 BILIは配賦の内数。追加ROLE責任4 BILIと2 Claimの責任枠71,533.22890026 BILIは別項目。4台同一cutのUTXO・金額・script・宛先、既存journalの状態を確認し、追加世代、資金元、対象、期限、運転時間を含む具体的承認を照合してから進む。旧genesisや旧ランの許可を転用しない。
5. **実走の前処理を済ませてから時計を進める。** モデル、資料、8候補と観測4台、持続容量、Preflight入力、source、元の契約と署名権限を事前に検査する。修正済みPythonと候補バイナリを固定し、予定済み運転に実動検査をまとめる。最終同一cutで通常Minerの見積もり、実効資本、支払元、予約容量、Mass、検証量、受付時の期限を照合し、合格したら通常Miner・Panel・Nodeを無人起動する。連続する新規Claim 2件それぞれで選出Panelの完全再実行、4ノードG14 Final、自然受賞、報酬拘束、次Jobを確認し、実際の推論開始時刻と間隔を記録する。手動介入した会期は無人合格に数えない。
6. **停止時は保存済み状態から復旧する。** 最初の障害、最後の共通cut、実行意図・署名済みbytes・TxID・確認済みUTXOを記録する。署名前失敗・送信結果不明・確認済みを区別し、元の署名を保全する。再送の判断は元入力・同一TxID・選択枝・mempoolの4台照合後に行う。停止条件や元期限を変更せず、期限超過やROLE引き継ぎ不成立は記録して止める。初期セットアップ済みの321件・モデル資本などを繰り返さない。
7. **Linuxは確認済みの成果物を再利用する。** Seat5の合格範囲は固定e8、現行公開profile、隔離genesis新規DB、`RUST_MIN_STACK=67108864` と観測済みOS制限の組み合わせ。既存の各公開サービスの新設定・4台切替・有償運転は未適用。最終配布同一性と起動設定を照合し、公開前の3条件が揃って具体的な配備・有効化の承認がある段階で更新する。独立operator、第三者反証、24時間・7日間、長期の経済・障害の統合実証、RFC完全適合の最終認定は公開Testnetへ持ち越す。

## 22:29 JSTの実行準備追記

新契約の承認回答待ち。`next-generation-execution-e8-b5mpaqwg` で、未起動のdriver・208出力配賦・通常2 Job／Preflightの実行コードを準備している。必要段階が未実装のまま時計を進めない。旧entrypointのconsumed markerや失効期限を迂回せず、新しい承認記録・コード封印・1回限りの時刻原点と停止時刻を先に照合する。

元案のJob1 `actualAuthority` は実装時に意味を明確化し、Exactには実第1後継のduty assignment、Job2のsuccessor_ofには同じ後継のauthorityを別々に束縛する。実親の観測証跡はassignment・authority・checkpoint・観測4台を保持する。元providerCloseBlue／Greenの2出力も、元Job40出力と別に、同用途・元fee cap・未使用journal・現在UTXO・競合を確認する。追加208出力の金額・用途は増やさない。

新運転の上限案は1つの原点から7200秒、setupは既消費1052秒と残り748秒を共有する。待機もsetup経過へ含め、並行段階の二重加算や段階ごとのリセットをしない。paid開始前1回の設定引継ぎは、元pinとadditional pinを両方検査してblue 3330前に8台の新ACKまで完了する。以降の無人フェーズでは設定変更や再起動を加えない。

## 証跡の入口

- [固定e8のMacビルド・回帰判定](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-eight-dispatch-ccuiaoiw/all-fixed-verification.json)
- [4ノードの資本実効化](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-preparation-0KpJ9ybS/model-bootstrap-preparation/execution/four-node-effective-model-capital.json)・[E9停止の監査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/private-acceptance-readonly-1796992142293-e9-stop/README.ja.md)
- [Preflight修正の適用と検証](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/late-preflight-repair-applied-1796993313332887000/applied.json)
- [新2 Job契約案](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/unsigned-next-contract-e8-1796993526667/README.ja.md)・[208出力と責任枠の補足](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/unsigned-next-contract-funding-e8-1796994376067/README.ja.md)・[8候補の未署名テンプレート](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/holder-template-index.json)
- [固定e8 Linuxビルド完了](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-musl-e8-build-resume-1796984817478940000/completed.json)・[Seat5隔離実機起動の監査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-namespace-controller-e8-vxmizymd/independent-actual-linux-smoke-review-1796993998774662000.json)・[公開配布案](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/public-update-final-e8-1796992389861-draft/README.ja.md)

全体の完了条件は[公開までの残作業](testnet12-release-remaining.md)と[統合準備計画](testnet12-integration-readiness.md)を参照する。
