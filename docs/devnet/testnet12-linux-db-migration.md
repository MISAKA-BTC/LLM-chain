# Testnet12 通常Linux配布と既存DB移行

12月12日18:07 JST、公開4台の選択先端 DAA 28,701／Blue 118,581 で未成熟報酬68行、未払18,852,985,889,712 sompi、pending anchors 15、決済済みfrontier DAA 18,348 が一致した。旧版DB・候補・再起動・旧版復帰の照合に同じ会計読取を追加した。12月4日の停止DBにはその採取時点の値を使う。[公開会計の照合記録](../evidence/palw/testnet12-public-accounting-28701.json)

2026-12-12 16:51 JST、稼働中の公開4台でDAA 28,669（Blue 118,517）のgenesis・params・schedule・PALW・UTXO commitment・親state rootが一致した。4台のvirtual DAAは28,673、選択先端も一致。各サービスのPIDと実行ファイルSHAは観測前後で一致した。Host95のpruning pointと非選択tip集合には差がある。これは更新前の基準点であり、12月4日の停止DBを候補で開いた結果は今後照合する。[公開4台の基準点](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/migration-plan/public-fleet-baseline-20261212T075112924916Z.json)

**18:01 JST時点のLinuxビルド対象は `beec6b7f0a612e6837460d37ed032bbc1c37052a`。** ソースtreeとCargo.lockを固定し、通常x86_64 muslのビルド入力を照合した。先行版 `86908e665` のRust回帰を集計中。共用のMacで後継版の回帰、隔離会期、Linuxビルドを順に実施する。IBM・host95の停止DB作業コピーとSeat5・Seat7の保存ファイルを照合済み。候補のLinux起動、移行前後のroot・債務、再起動後の一致は未検証。[固定ビルド入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/court-repairs-verification-beec6b7f0-final/linux/preflight.json)・[移行検証手順](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/migration-plan/offline_db_migration.py)

2026-12-12 13時台 JST の確認。隔離実走版は `1c2f9459d3fa435eb52ca5c002548467aa8bf708`、tree は `ee6a37135608ceacab78653e1365c3eb7127e340`。検証親ディレクトリを以下では `V=/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P` とする。固定ソースを `$V/role-v2-integration-01/exec-window` の clean HEAD と照合した。この版のMac隔離成果物は `private6/isolated.json` に記録されている。Linux通常版のビルド・既存DB移行は未実施。

## 既存の移行入力

12月4日の公開Testnet12停止時に採取した2台のDBをMacに保管している。検査時に両者のファイル一覧・各ファイルサイズ・manifestのSHA-256を照合した。全DB本体の内容ハッシュ再計算は、試験用コピーを作る際に保存済みの各ファイルのSHA-256と照合する。

| 元ホスト | 保存先（下記のバックアップルートからの相対パス） | ファイル数 | バイト数 | files.json の SHA-256 |
|---|---|---:|---:|---|
| IBM | `ibm/stopped-database.f2v5juzq` | 953 | 6,548,965,088 | `d41c5e680af14869a9f875daca200b3792937a10f26b98bb3973575d5d17c827` |
| host95 | `host95/stopped-database.vw7vqcbr` | 959 | 6,563,663,976 | `4d5d4114582fb343a6096069abe457743aab8fa68aea077b5f5b1ddfd6d11961` |

ルートは `/Users/wata/Downloads/palw-testnet-work/rollout-backups/2b67d21d6`。各 `datadir` は consensus、meta、utxoindex を含む。Seat5・Seat7にも停止時の照合票が残っている。12月4日の停止DBがカバーする高さと、更新直前までの公開履歴の範囲は個別に記録する。

12月4日15:51 JSTの再起動直後に観測された4台は、選択先端DAA 24,339／Blue 108,910、genesis、params、scheduleが一致した。IBM・host95の停止DBのmanifest SHA-256と、この先端の親・PALW／UTXO commitment・親state rootを移行試験の期待値に記録した。停止時の各DBにこの先端が保存されたかは旧版の独立コピー起動で照合する。先端が異なる場合は候補の比較に進む前に各バックアップの採取境界を確認する。[12月4日の照合入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/migration-plan/dec04-stopped-db-expected-checkpoint.json)

移行runnerは旧版初回、候補初回、候補再起動、旧版コピーへの復帰の各起動で同じ親stateを全ページ読み、総長とSHA-256を照合する。2ページのfixtureで全bytesの一致と途中のroot変更の拒否を確認した。候補Linuxバイナリを用いた4回の起動は未実施。

### 内容照合済みの作業コピーを作る

[停止DBコピー作成ツール](../../scripts/drills/testnet12_migration_copy.py)に、上表のバックアップと固定SHAを渡す。出力親は既存のディレクトリを指定する。容量下限は実施ホストに適用する値を設定する。次の例はMacの検証用下限を使用する。

```sh
python3 scripts/drills/testnet12_migration_copy.py \
  /Users/wata/Downloads/palw-testnet-work/rollout-backups/2b67d21d6/ibm/stopped-database.f2v5juzq \
  d41c5e680af14869a9f875daca200b3792937a10f26b98bb3973575d5d17c827 \
  "${MIGRATION_WORK:?}" --min-free-bytes 24719239750
```

ツールは既存の停止DB複製処理を用い、複製側の各ファイルのサイズ・SHA-256・原本と異なるinodeを検査する。成功時に表示するディレクトリに `datadir/` と `copy-verified.json` がそろう。旧版の基準計測用・候補用・復旧用に別々の作業コピーを作り、それぞれの専用appdirで開く。小規模fixtureでコピー側を書き換えて原本が保存されること、同サイズの内容破損の拒否、一時コピーの回収を確認済み。実DBを用いた全量照合は個別の結果票で記録する。

## 最終候補ビルド

1. 無人運転・公開阻害要因の修正を統合し、最終commit・tree・Cargo.lock・toolchain・既定機能とEVM・release設定を固定する。中央担当で同一target-dirのCargoを直列化する。
2. 通常node/CLIの実績がある経路は `$V/linux-musl-e8-build-resume-1796984817478940000/build_musl.py`。このファイルは旧commit・checkout・出力先に固定されている。新しい出力先で現行commitを指定し、checkoutのclean判定、期待commit、ディスク停止条件を引き継ぐ。Rust 1.93.0、zigbuild、`x86_64-unknown-linux-musl`、`--release --locked --offline`、対象 `kaspad`・`misaka`、`kaspad/evm`。隔離時計は公開ビルドに含めない。候補に対応するビルド環境でfull commit fixtureを先に確認する。
3. 旧ビルドは実空き24,719,239,750 Bと停止余裕536,870,912 Bを設定していた。13時台の4台の空きはIBM 8,518,880 KiB、Seat5 16,742,668 KiB、host95 14,448,644 KiB、Seat7 18,706,380 KiB。4台は公開サービスを提供中。遠隔ビルド手順の30 GiBに届かない。隔離実走終了時にMacの空き・一時使用量・既存キャッシュを再確認し、計測したピークを収容できる場所でビルドする。
4. 完成した2実行ファイルでfull commit、静的ELF64 x86_64、個別SHA-256、バイト数を照合する。SHA・公開profile・設定を入力に固定して、Linuxの隔離namespaceで通常CLIとノードの起動を確認する。旧e8に限る実Linux合格証跡は `$V/linux-namespace-controller-e8-vxmizymd/actual-linux-smoke-audit-1796993531566888000/audit.json`。旧suiteは新規DBのsmokeで、旧パッケージをそのまま走らせても既存DB試験にはならない。

### 96177e8df のビルド準備

[候補checkout](/Users/wata/.codex/worktrees/t12-observation-96177e8df/MISAKA-testnet)は隔離運転中のディスク消費を抑えるため、現在は `utils` だけのsparse checkout。実checkoutでの[埋込commit](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/build-commit-fixture.log)、[Git参照の互換確認](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/build-commit-cases.log)、[通常Linuxビルドの入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/linux/preflight.json)を照合した。これらの段階ではノードとCLIは未コンパイル。

同じ候補のビルド時は隔離ノードの終了を確認し、[整理候補の照合記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/capacity-96177-metadata.json)から必要な空きを確保する。候補checkoutで `git sparse-checkout disable` を実行して全ソースを展開する。展開後の空き、clean HEADとtreeを照合し、[96177e8df専用ビルド](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/linux/build_musl.py)を使用する。正式運転で追加修正が生じた場合は、その修正を含む版で同じ照合を行う。

## コピーからの移行と復旧の合格条件

| 順序 | 操作 | 合格証跡 |
|---|---|---|
| 1 | 完全停止時に取得したDBの各ファイルを作業用に複製する。書き込みが原本に伝わるハードリンクを避け、コピー全体を `files.json` の各SHAと突き合わせる | 原本識別子、ファイル件数、総バイト数、全ファイル一致、コピー先の空き |
| 2 | 外部接続のないLinux namespaceと新規HOMEを用い、正規旧版で専用コピーを開く。appdir配下の公開T12用datadirが実際に使われたことを確認する。鍵・producer・heartbeatを設定しない | 公開genesis、旧版の選択親・DAA・Blue、同じブロックのPALW root・UTXO commitment、負債・未済Court・ROLEの元契約、原期限を固定。新規genesisだけの起動は失敗 |
| 3 | 同じ原本から作った別のコピーを、配布する候補バイナリで開く。対象DBの読込み、同じ既存ブロックと義務の照合、SIGINT正常終了、同じコピーの再起動を検査する | 前後の根・残高・期限、解放されるROLEの版境界、実行設定・SHA、終了コード・PID/ポート解放 |
| 4 | 別の空DBを用意し、隔離した同期元からPruned・Archivalの対象範囲を同期する。比較する選択点を固定し、公開履歴の検証が終わった高さを記録する | 同一ブロックで旧履歴の根と決済frontierが一致。資料や旧8 BILIを含む対象が保存DBに存在する場合は元契約と照合。対象を含まないDBは非該当として記録し、該当台帳の別証跡に結ぶ |
| 5 | 旧版と別の原本コピーを用いて復旧を実演する。アップグレード書込み後のDBを旧版で直接再利用する運用は、後方書込み互換を実証した範囲でのみ適用する | 復旧後に元の選択点・根・未済義務が一致し、元バックアップが保全されている |
| 6 | 公開更新直前の4台の現行版・genesis・設定・発効条件、各ランチャーの差分、正常停止とrollback先を確定する。古い停止DB以降の移行対象の履歴も候補版で照合する | 新commitの配布SHA、同じ実行バイト列での移行結果、未済項目、承認対象を更新記録に記載。公開発効・配備は該当承認を取得して実施 |

旧e8のLinux実績と64 MiBのRust thread stack設定は比較に利用できる。候補での実DB移行・再起動・復旧・公開4台の切替が完了した時点で、その候補の証跡をこの表に対応付ける。

## 既存ビルダーの実測と再開位置

Seat5の旧GNU手順 `contrib/t12-deploy-kit/build-release-5104.sh` は5実行ファイル、既定6並列を対象に、起動時に空き30 GiB相当と利用可能RAM 10 GiBを要求する。スクリプト中のホスト利用条件は当時のもの。現在Seat5は公開ノードを提供中。30という値にはこの候補のコンパイル実測を示す記録がなく、Macのmusl 2実行ファイル・1並列には別の実測がある。

旧e8の `resources.ndjson` は各約10秒間隔。Zigキャッシュ再作成の試行は94標本で開始から670,498,816 B空きが減少した後、停止ガードが働いた。完走した再試行は667標本、開始時26,428,493,824 B、標本中の最小26,206,879,744 B。ある標本からそれ以降の標本までの最大減少は2,184,654,848 Bだった。これは共有volume上の空きの観測で、候補の最大使用量はビルド中の実測で確認する。

4台のLinuxホストにはビルド用の追加物理ディスクが見つからなかった。Seat7のloop filesystemは資料保持試験に属する。リポジトリにはGitHub-hosted runner向けのCI（push・PR起動）と配布workflow（release・手動起動）がある。手動配布workflowも成果物アップロード等を含む。LLM-chainでは1c2が未登録と返り、misakasでの取得も確認できなかった。利用可能な独立self-hosted runnerは現行workflowに指定されていない。ローカルのColimaとMacは物理資源を共有する。

今回の候補を対象に `$V/linux-musl-1c2-preparation-01/build_musl.py` を準備した。固定commit・tree、通常機能、旧release flags、Zigキャッシュ、元の実空き下限と実行中の監視を引き継ぐ。隔離ノード稼働中の開始を拒否し、両ELFの埋込みfull SHAを確認する。Homebrew Pythonでの引数なし準備検査は合格し、結果は同ディレクトリの `preflight.json`。記録時の実空き26,493,104,128 B、旧版の最大標本間減少を含めた開始目安27,440,765,510 B、差947,661,382 B。実走後に再計測する。停止基準・監視を維持して、最終commitが1c2と一致する場合のみ中央担当が次を実行する。

```sh
/opt/homebrew/bin/python3 -B "$V/linux-musl-1c2-preparation-01/build_musl.py" --execute
```

準備済みrunner SHA-256は `12cef963bb1d4c78d04936ccbb80cc2a1911b37f7a33179d83ac42eafa4662ea`。最終修正でcommitが進んだ場合は新しい固定commitと出力先で同じ手順を適用する。未使用のローカル生成物による空き回収は、既定の利用目的と参照先を確認できたものに限る。

## Seat5・Seat7の既存停止DBの照合

12月4日保存の停止DBを両Linuxホスト上で発見した。各サービスでsystemdのMainPIDが開いているRocksDBのLOCKから現用datadirを特定し、稼働DBの全865ファイルと停止DBのdevice/inodeを照合。両ホストとも共有inodeは0。各ホスト内で保管先と公開ノードは同じext4を使用しているため、全内容照合は1台ずつ、nice 19・ionice idle・12 MiB/s上限で行う。読み出すファイルはO_NOATIMEで開き、稼働サービスやDBエンジンを操作しない。実行証跡は `$V/linux-stopped-db-hash-01/`。

| ホスト | 停止DB保存ディレクトリ（/root/palw-update-2b67d21d6.prep/ 配下） | 停止DBファイル数 | bytes | manifest SHA-256 |
|---|---|---:|---:|---|
| Seat5 | `stopped-database.r2jrbi2l` | 950 | 6,539,937,610 | `d9effbb09120b4cf22cceb600870b822b63f8a941894e2d973146f223d2213cb` |
| Seat7 | `stopped-database.pnheokjh` | 953 | 6,539,697,031 | `1dc03f808d4c4af36990e349f6bdab444bc4326c79a2682bcebdc13874daa293` |

ファイル内容の合格判定には、各 `seat*-verify.json` の全ファイル一致数・全bytes・manifest SHA・実行後のファイル識別情報の確認を用いる。 `seat*-probe.json` はパス・inode・件数・サイズの確認記録。

**停止DBの全内容照合に合格。** Seat5は950/950ファイル（524.233秒）、Seat7は953/953ファイル（520.425秒）、合計13,079,634,641 BのSHA-256が元manifestと一致した。照合前後で保存ファイルの集合、サイズ、inode、mtime・ctimeは一致し、公開サービスのPIDはSeat5が520675、Seat7が3627875で継続した。各結果と検査プログラムのdigestは同ディレクトリの `SHA256SUMS` に保存。次の移行判定は、候補バイナリで専用コピーを開いたときの公開台帳の根・債務・再起動の照合で行う。

## 無人連続運転の統合候補

DB移行・再起動・旧版復帰の照合条件は維持する。運転時は[無人で連続する新規Claim 2件以上](testnet12-release-remaining.md#3-新規claim-2件以上の無人連続運転)と実推論開始時刻・間隔を記録する。600秒は比較参考値に限り、候補の合否には使わない。

`112afdd45d0f8d40668e1e5b6030c11afa42f75a` のclean treeと40桁埋め込み検査を照合した。通常Linux x86_64 musl用のソース、Cargo.lock、EVM機能、空き容量・停止基準を固定した。配布物のハッシュと旧DBコピーでの起動・復旧は未確認。[Linuxビルドの入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-series-verification-2hhae4ey/linux/preflight.json)

IBM停止DBのAPFS作業コピーを独立inodeで作成し、953ファイル全6,548,965,088 BのSHA-256を保存manifestと照合した。候補で最初に開く前の移行入力として保管した。[コピーの照合結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-series-verification-2hhae4ey/db-copy/verified-db-dtnss364/copy-verified.json)

host95についても独立inodeの作業コピーを作成し、959ファイル全6,563,663,976 Bが固定manifestと一致した。累積枠修正を含む後継候補は `57c0a6aaa`。移行後のroot・会計・復旧は未判定。[host95作業コピー](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/migration-input/verified-db-o7mmhc0b/copy-verified.json)・[候補版のLinuxビルド入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/linux/preflight.json)
