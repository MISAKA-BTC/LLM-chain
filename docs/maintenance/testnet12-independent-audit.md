# Testnet12 公開前の独立監査

[12月18日 23:40 JST　旧監査の役務照合](testnet12-palw-sessions-1218.md#roles370)　[3台の観測](../evidence/palw/testnet12-fence-30835-rc1/audit-roles-370.json)で追加候補5件、該当役務の稼働0件。

[12月18日 23:37 JST　旧BASEの再実行](testnet12-palw-sessions-1218.md#base369)　[Macの結果](../evidence/palw/testnet12-fence-30835-rc1/base-replay-369.json)で15件とも3種類のrootが一致。追加監査の公開受領は未確認。

[12月18日 23:34 JST　即時受賞の時計と旧BASE監査](testnet12-palw-sessions-1218.md#award368)　T12-OPS-010の追加確認。旧15件の元ヘッダーを全件取得。追加監査の実行と受領は未確認。

## 12月16日 05時40分 JST の到達点

監査対象25件（12月16日08:00 JST版）。通常ノード候補 `c4da6832e`、後続の事前診断と停止検査 `9dbe33b24` をDevnet検証用ソースに反映。現在の実行中バイナリは差し替えていない。公開更新・PQ発効は保留。以下の旧候補の記録と、後段の12月16日の候補別実績を区別する。

## 対象と判定

2026年12月15日、統合候補 `0eebc37c320a83348d6f6fead3efbc8a09603bd4`。基準は `d8b05f47d`。この版の公開は保留。運転中のMac固定候補 `55e29f0c2` と公開版の判定は別々に記録する。現行の基準は [設計原則](../PRINCIPLES.md)、[RFC一覧](../rfc/README.md)、[ADR一覧](../adr/README.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md)。個々の観測は [発効準備](testnet12-pq-cut-30236.md) に紐付ける。

実装者は修正と回帰の準備を担当する。担当実装を変更していない監査者が旧新の判定・状態を別に検討し、再現入力と別の反例で再確認する。未観測・除外・資料不足は未確認として残す。P0 は資産・署名・合意・同期の重大な異常と、その機能を提供できない公開阻害条件。P1 は継続・容量・復旧・計測判定への影響。P2 は重複処理、操作性と説明の不足。公開時の重大な未解決事項を許容しない。公開後の更新でも同じ手順を使う。

## 監査の分担と次の確認

| 分野 | 独立担当 | 根拠・確認する境界 |
|---|---|---|
| 1 合意 | review_ledger | 選択親・DAG合流・受理順・二重消費・state root、境界前後のdetachと再適用 |
| 2 採掘 | review_miner | 同一Minerの実推論、落選・再試行を含むEXEC枠、後継への移行 |
| 3 Panel・GC2 | review_miner | 抽選の除外条件、独立完全再実行、世代交代と枠枯渇 |
| 4 Court | review_miner | 最遅の申立て、資料欠落・追完、並行事件、裁定と一度だけのSlash |
| 5 TB1・BFT | review_ledger | VSS原期限、定足数、通常のモデル採択から停止、独立資格での復旧 |
| 6 資源 | review_miner | 共有Mass・検証量、未決資料pin、RAM・DB・通信量の継続測定 |
| 7 経済 | review_value | reserve・POSITION・burn・手数料・報酬の保存、入出金と再編 |
| 8 PQ | review_value | 旧認可の境界、Native・EVM、暗号切替、鍵世代と復旧 |
| 9 互換 | review_ledger | 元契約の保持、旧DB・再起動・Pruned/Archival IBD |
| 10 アプリ | review_value | Studio、Wallet、SDK、RPC、CLIから実ノードへの到達・復帰 |
| 11 性能 | review_miner | 競合、重複処理と待機の分離、p50・p95・p99・最大 |
| 12 統合 | review_ledger | 複合障害時に各単体成功を積み上げて公開可能としないこと |

## 指摘と再現・修正記録

| ID・重大度 | 再現条件、根拠と影響 | 修正・回帰・独立再確認 |
|---|---|---|
| A01 P0 発効保留 | 専用設定が空。仮に設定値を固定しても `processor/palw_accept.rs::read_t12_pq_crossing_inventory` は市場履歴の後で残る親目録を取得できない。`check_t12_pq_pruning_target` も境界後の独立認証起点がなく停止。現行公開網での分岐を観測したものではない | 実登録・同意、権利・凍結・旧債務・許可コード、独立起点の認証が必要。境界をまたぐ受理・再編・再起動・両IBDと4台の根を確認するまで未解決 |
| A02 P0 復旧保留 | 7席5票のV1は署名だけで595,840 Mass、上限500,000。`transport_capacity.rs` の署名前検査は試験からの呼出しのみ | 容量を緩和しない。第2版は提案段階。4席3票の隔離回帰に加え、実際の名簿と支払・共有予約、停止後の通信と正常支出まで未確認 |
| A03 P1 周期計測 | `paid_inference_timing.py::match_paid_starts`。同じEXECの別枠が1秒、受賞枠101秒、次が701秒なら実際は700秒でも旧判定は600秒。別Jobが区間前と途中に再試行すると初回だけを見て通過し、別Minerの仕事では誤拒否。いずれも合成入力で再現 | 対象Minerの全開始を確認し、未照合の並列枠は2件限定の判定から除外。全枠の計測と選択履歴上の直接後継は別途照合。実走は未実証 |
| A04 P1 払出し中断 | SDK `external_fulfillment/payout.rs` が送信意図を記録した後、CLI `market_payout.rs` がRPCを呼ぶ前に終了すると結果不明で保留される。未配信を推定できない | 原契約・出力・4台の履歴と保護条件を確認するまで保留を維持。再署名しない。送信前停止・応答喪失・再起動・一出力の実動は未確認 |
| A05 P1 市場証跡 | TX-09のreorg時のroot比較、未払い・二重払い件数は入力内の照合を含む。自己申告だけで旧枝の残存支払いを否定できない | 4台の同じ選択点から実際の各脚・burn・EVM・UTXOと旧枝の履歴を確認。合成試験は公開実績0を保つ。出金目標600秒とRFCの保護要件を別表示する |
| A06 P1 容量・長期 | [容量記録](../devnet/testnet12-public-capacity-evidence.md)の同位置での競合は試算。実負荷の最大量と継続可能性は未確定 | 最遅の適格申立て、資料再取得、並行事件、TB1・GC2、次世代の開始と解除を同じ親で追う。監視値・予約残・原期限を保存 |
| A07 P1 アプリ | Studioの先行版の鍵試験、過去の受賞RPC確認は今回のPQ候補での操作を含まない | 同一版の実機で登録・独立バックアップ・更新・復旧・通常支出・EVM・採掘・売買と切断復帰を確認するまで未実証 |
| A08 P1 最小GC2 | `minimal_review_vote.rs` の完全再実行の不一致と未完を同じ値で返し、期限・再起動で記録が失われる | `896d083d2` でworkerの完了前に元契約・割当・原期限付きの非署名診断を保存。review_ledgerが他役務へのI/O失敗の波及防止を再確認。`8a42b1560` で完了イベントに保存エラー種別を追加。認証済み資料によるCourtへの自動引継ぎは未完 |
| A09 P1 停止後の照合 | `testnet12_dag_miner.py::stopped_miners` は初回PIDだけを許可。監督下再起動の新PIDを同じboot・バイナリ・設定・元の試行に結び付ける記録が不足 | 再起動後のPID記載だけで許可しない。両起動票・元登録・署名済み原本・テレメトリ・4台レビューの照合が必要 |
| A10 P2 待機分布 | 最初の走査がWaitingでも計時を終え、世代交代や読取エラーでも未完が見えない | `721c48f90`・`6c0e041df` で初回走査・Ready・送信・選択を分離。世代変更や無効化による打切りと一時読取失敗・ロック取得逸失を記録。review_minerが再確認。強制終了中の未観測分や実負荷p99は未実証 |

## 12月15日　修正後の照合

- A03 は `42539d0f8` で既知3例を修正し、review_minerが独立再監査。2件限定の観測に別slotが混ざる場合は全枠照合を求める。同じMinerの中間再試行と無関係のMinerを128通りの固定seedの順序変更で区別した。直接の後継関係と未観測の枠は2件の観測だけでは確定できない。
- A04 は `fd2f982fe` で未確認の送信を表示。A05 は `04b549d87` で600秒超過と保護証跡不足を別表示。review_valueが保存記録の保持と600秒＋1 nsでの公開保留を再確認。134通りの購入額と登録種別の組合せに対して、整数丸め・保存則と準備金1単位の不一致を試験した。実際の手数料・burn先の照合は別途必要。
- `be25011d3` のPython回帰は統合176件、公開準備ツリー182件で成功。4台の応答順24通りで同じDAAのまま選択枝だけが変わった場合の拒否を確認。2ツリーの重複分は合算しない。対象は下記のテスト群。後続のRust差分は別検証。

```sh
set -e
for name in paid_inference_timing testnet12_tx_latency testnet12_dag_miner testnet12_dag_parallel testnet12_cycle_waits paid_cycle_capacity paid_replay_publication_recovery rfc12_evm_market_reads testnet12_lifecycle_preflight testnet12_public_capacity palw_fleet_pin
do
    test -f "scripts/drills/tests/test_$name.py"
    python3 -B -m unittest discover -s scripts/drills/tests -p "test_$name.py"
done
(cd scripts/ops && python3 -B -m unittest test_palw_holder_metrics test_testnet12_public_fence_preflight test_testnet12_pq_prepare test_testnet12_pq_migration_inputs test_testnet12_pq_recovery_inputs)
```

## 証跡の範囲

公開系への障害注入は行わない。再現には独立したfixtureを使用し、旧新の入力・選択親・時計・期待値・実測・除外理由を保持する。境界値と入力変異、保存則、並行処理、資料欠落・容量不足、再編・再起動の既存回帰は実ノードの複合障害や連続運転と別に判定する。運転中の固定版の変更や、途中介入による成功の計上を行わない。

## 12月15日　公開障害と修正候補の対応

公開監査VPSの `/root/t12-public-audit/TESTNET12_DEVNET_FIXES.md` と照合。以下は隔離候補と既存の試験記録。公開再検証は全行未実施。いずれも発効高さ、既存契約、署名条件、配布版を変更しない。公式配布バイナリは未作成で、下記SHA-256は試験用実行ファイルに限る。

| ID | 修正commit | 状況と参照 | 残る実動確認 |
|---|---|---|---|
| T12-IBD-001 | `c4da6832e`、`dd16aab68`、`3db6ed5a4`、`cd8f5278c`、`b6d5747da0c96de4f902cad396ce1f665a98d7c6`、`ba3649c82fe545c6c3c32c1aaa66f523a52476bc` | 初回・差分後のページ取得と起動前容量診断。`073e6de86`・`6624fac47` で検証DBの設定と予約を統一。Mac `ibd52.j9s1QN9A/test.log` の境界値を含む22件成功 | 旧peer混在、空DB・差分後の候補検証、切断再接続、Pruned・Archival |
| T12-MINER-002 | `0eb5e145f52f2a0b4592e61242d8b87bfcfbc847` | Linux CのBASE直接・REALマージ未認可回帰 | 既存役務の搬送、認可前後の通常worker |
| T12-OBS-003 | `e6921b1ff` | 親要求・応答・復号と親待ちを分離。重複受信で待機開始を更新しない | 複数peerでの遅延・欠測の原因特定 |
| T12-EVM-004 | `416e4184bc9d257dfa9b44439712cd94d956ba9c` | Linux Hで履歴の欠落と実在状態にない口座を区別 | old DBの番号・hashとRPC照合 |
| T12-PRUNE-005 | `6ba1ffdf0b39b03dc1c8df45a34ecc43bda974cf`、`8bf5838a7f7fcffbc735dfd57a1f4a1b90d66fb7` | `1732c8fba`・`853cebf55` で専有時のみ検証済みの対向行を解放し再試行。Linux Pは先行版のCourt pinの比較。小入力で初回2,586 µs、常駐125 µs、再利用1,990 B | 公開規模の冷起動で予約不足。解消未確認 |
| T12-OBS-006 | `6ba1ffdf0`、`db3670d2e`、`c39c3a2f4` | 起動・世代を確認したimport状態読取と排他時間・submitの計測。対象回帰成功 | 競合中のp99、RPCとの因果は未確定 |
| T12-STUDIO-007 | Studio `062a2394d691db546b0433441bec17be24dbb7a6` | 別リポジトリ。探索12件成功 | 再梱包したdebの起動と再起動 |
| T12-RET-008 | `bf20a304a523380bb0710eae34cdbf0a47efaad4` | Linux Sで保存枠21件成功。推論前の予約、書込時再確認 | 低空き競合と連続2 Jobの実測 |
| T12-RPC-009 | `3a1f57db4b0ca600a76ec6ec656a6252e21bb91b` | Linux CでG14経路と同時点の認可を区別 | 公開旧Claimの表示 |
| T12-OPS-010 | `0cac27646390b7aa653501febb1737f31d62e629` | Linux Cと4台照合用Preflight 27件成功 | 適格者の実受領、会計・決済再開 |
| T12-RPC-011 | 変更なし | 既存のエラー契約を維持。getHeadersのgRPCはhashのみで現clientが空配列に復号。getSubnetworkのgasLimitは根拠未定 | 未提供の2照会を同期完了の根拠にしない |
| T12-OBS-012 | `35af471b1dcc09a712fa235ede062b1c68e8f811` | Linux PとMacの保存30件の分類照合 | 選択親変更時のログ |
| T12-CLI-013 | `ac061e417b5a73284abd8f55f15d2aa0182fa9f2` | Mac M、CLI実行ファイルの経済表示回帰 | 配布版への反映 |
| T12-RPC-014 | `91720cf1f671ceabdd881ca54ff91b309401ac55` | Linux HとMacの判定試験。IR以外は根の実測不一致と断定しない | 実行環境別の表示 |
| T12-RPC-015 | `e8e9d383d1461822721106c3ab0ade74aa888052` | Mac M、RPC 36件成功。バイナリ形式は別途切出し試験 | 公開28件の再取得 |
| T12-WALLET-016 | `8c008226025de3d9b857a3b21a950a0c00792892` | Mac M、Wallet 51件成功。経過500→499→500 | 再配布SDKの実画面 |
| T12-OBS-017 | `955caf1d9`、`ffba59b76`、`d66ae102c`、`912439541` | 容量欠測と実測0の識別、停止時の走査中断 | 実DBの走査負荷、監視画面 |
| T12-UI-018 | `86882203e`、`c7346ef32` | 旧応答の誤Ready 4→0、旧契約・同一親と担保の試験 | 新RPCと実配信画面 |
| T12-REPLAY-019 | `3623d7ebf`、`2c85a2dc2`、`59bb6e3ad`、`29ba14703` | 元DAAのattemptと資料形式の照合 | 提出者原本・配布版での照合 |
| T12-MAD-020 | `bf67155d0`、`b2020325f` | 旧登録受付の終端・4台診断。限定初回契約は未発効 | 実親・旧履歴、表示、正規登録と投票 |
| T12-STOP-021 | `9dbe33b24` | 試験側の合格記録を実終了と同DB再開の後に限定 | IBD負荷時の異常終了原因と実動再確認 |
| T12-WALLET-022 | 未修正 | 汎用SDKに成熟額と利用可能額の混同あり | 024解消後の担保・予約保護と入力選択 |
| T12-RPC-023 | 未修正 | 追記専用の予約集合を確認 | 元の署名保護、再編復元と応答量 |
| T12-SDK-024 | 未修正 | WASMで全Paramsを経由するMass・PQ設定を確認 | 正本の軽量参照、配布対象での通常生成 |

Linux x86_64 `91720cf1f671ceabdd881ca54ff91b309401ac55` の `check48/`、offline・locked・test profile。次の6試験群、計74件が成功。Mac Mは後述の `mac50.kHbMlSZ6/full.json` と個別ログで追跡する。

- S `storage.log` は kaspa-utils。SHA-256 `0543a383a91f9d8ced79c9dec63fdeb655c381493c4302357b07b2c6f69da783`。
- C `court.log` は kaspa-consensus-core、evm・private-integration-config。SHA-256 `a6c5215ccebd91ac449c585d049da6d378a05420b2d9df8b2c15c900a3c58eb9`。
- P `prune.log` は kaspa-consensus、evm・private-integration-config。SHA-256 `ad8f608f828ee09ca86eb52ceec13d88a56216f6f3e289e98f989fb73e364c50`。

- H `historical.log` は EVM RPC 6件とNode 19件。SHA-256 `34df5477b5c13e1d235e489bf687a20a2c91c5a17ec25ea5d249c0d0567b2f86`。
- `paging.log` は6件、`routes.log` は2件。SHA-256 は順に `92dca5bed465cd2d9d3e29fcccf1817a2a2a00720e8f2ccaf3336c6d5228e0b4`、`4ba26833183846dbabaafa8a01e57dd434431fe19f7bf88e9347e4767f07d8a2`。

### Devnet統合候補の追加確認

Mac `853cebf5563a3cc9f8cd9ae30bd9679b5647d6b6`、`mac53.di5de1ri/` の `command54.json`、`tests54.log`、`complete54.json`、`*-all.log` を参照。最初のCargoは終了0。子プロセスの出力が混ざり単行の照合が失敗した。5本の同じ試験実行ファイルを再実行し、各親プロセスの開始件数と最終集計を照合した。通常除外の60秒周期GCを含め、Consensus 24、DB 3、Flows 8、P2P 6、Node 18の計59件成功。子専用のscratch workerを単独成功に数えない。途中集計 `rerun54.json` は子側の件数を拾ったため使用しない。最終集計 `complete54.json` のSHA-256は `d5cc12920bf6215ce92a4c8ab5dd5f92b67a26753e631c9c4984560149c3031a`。先行版の件数は加算しない。

- 001　受信側8 GBのIBD一時枠は214,748,364 B。専用DBの一時増分予約は369,098,752 Bから184,549,376 Bへ。RocksDBが出力した設定、書込み・読戻し、競合拒否・最後の参照解放と再試行を確認。liveデータの実占有と他のspillとの競合は実履歴で再測定する。未確定世代の破棄・確定世代の読取りと再openの局所試験を確認。監査側の公開送信予約最大3,092,837,979 B、隔離Archivalの49,375ヘッダー後のTrustedData待ち120.708秒は別段階。送信側の構築・予約・キュー、受信、確定前後の再接続、DAA 508の宣言再評価を含む通し試験は未完。
- 003　debugの親要求候補と実要求を区別。成功時のみ要求投入・応答・復号と検査の経過を出力。親待ちはpool登録から処理可能になるまで。選択枝の確定時間は含まない。
- 005　固定64 MiBの子試験で、他の予約を保持したまま8,719,760 Bの復元が容量不足となり、専有状態7,656 Bを解放した後で同じ完全検証に成功。共有中・別の点・原本不一致・ロック競合時は解放しない。実際の異なる2集合の同時保護、大規模な両行cold、再充填中のGCとRPCの遅延は未実証。履歴整理は既予約1,225,239,558 Bと新規7,491,124,906 Bの計8,716,364,464 Bに対し、Native枠は8,644,798,868 B。常駐時だけの短縮では71,565,596 Bの不足を解消できない。

### 12月16日　隔離Devnet成果物

`mac53.di5de1ri/private54-artifacts.json` と `build54-command.json` はMacの隔離版 `853cebf5563a3cc9f8cd9ae30bd9679b5647d6b6` の記録。3本で埋め込みcommitと複製後のSHA-256を照合した。公開配布用には使用しない。

| 成果物 | SHA-256 |
|---|---|
| misaka-rfc12-private-node | `e4600c6af7a6c389d807392c8f3088c4a05e65569fe29f81956e0ee7632aec4b` |
| misaka | `72dbffc430048049f9a022faf4c8aaa5eab6f8eb9a3979453f6dfdeefb010b07` |
| palw-evidence | `9b3a1bbd634a0c578e6f12b8a7dcbc94d2b04b6ec9268ab38444dbd7b6626b55` |

旧実走版 `573fed011` と候補の `--print-paid-devnet-genesis` を同じ保存済みmanifestとROLE解除設定で照会。`metadata54-{base,candidate}.log` の18項目は `build.sourceCommit` だけが異なり、genesis `88c9809c40e1…`、Params ID、Schedule ID、private clock設定を含む他の全項目が一致。CLIの起動ヘルプを確認。証拠ツールは `--help` 未対応で終了1のため、独立した空ディレクトリで `redemption-sync` を実行し、書込み・除外0件、終了0を確認。実資料の搬送試験は別に必要。

006の追加監査で、GHOSTDAG更新0件でも書込み保持下限108.854秒、別標本でgetPalwNodeStatusが6.122秒で時間切れ。走査・ロックの各時間、台帳と実行状態の世代、同じ時間帯のRPC待ちを次回照合する。今回の候補での解消は未確認。対象16件の後に届いたOBS-017（上限なし時のDB未計測0）は別件として追跡する。

今回の反映先はDevnetのソースと次回用隔離バイナリ。旧DB、会期、鍵、実行中のサービスを変更していない。今回の試験から新規2 Claim・4台G14 Final・600秒や公開網の発効条件の充足を推定しない。

## 12月16日　Devnet統合候補と公開監査の再検証

今回の比較元は `ee98bea8e`。対象は `codex/t12-integration12`。監査番号は当初16件、追加分を含めて24件。配布版の実測、実装済みの範囲、未検証の運転条件を区別する。以下のMac証跡は `~/Downloads/palw-testnet-work/devnet-audit-573fed011-1214/pq-t12/` 配下にある。

- **001・同期**　`3db6ed5a4` が履歴投入、TrustedData構築、変換、送信キュー投入、受信待ち、復号、取込を分離。投入は送信完了を示さない。`cd8f5278c` は履歴末尾とTrustedData先頭のpruning pointが異なるか欠けた場合、後続を送らず接続を閉じる。照合にはDAAでなくhashを使う。再接続後は既存のproof手順を使う。候補確認はproof経路のみ。隔離Archivalの120.708秒の原因、公開版の最大3,092,837,979 Bの送信予約拒否、両モードでの再起動後の完走は引き続き別々に確認する。
- **005・006**　`c39c3a2f4` は書込待ちと保持を処理段階別に計測し、早期終了時も記録。`db3670d2e` はgetPalwNodeStatusで起動完了を待ち、import世代と安定フラグを同じメタデータ保護下で読む。観測中のConsensus交代を拒否する。複数行照会、決済、書込順は不変。起動前に待機し排他中にこの読取だけ進むことを確認。実網の保持108.854秒とRPC時間切れの因果やp99は未判定。書込単位変更は未採用。
- **017**　`955caf1d9`、`ffba59b76`、`912439541` が上限なし時も既存の周期で計測し、走査失敗・初回前はstorageMetricsを省略。停止時は上限なしの走査を項目間で中断し、部分値を出さない。上限ありの強制処理は維持。計測値は管理範囲の割当バイトで、RPC時点の台帳やファイルシステム全体の実空きとは異なる。`d66ae102c` でスクリプトも欠測と0を区別。定期観測は次のpollで再取得し、必須証跡の欠測は明示エラーとする。
- **018**　`86882203e` と `c7346ef32`。適用状態はMAD2観測の `clock.next_daa` で決め、共通採択が明示的に無効な旧契約では従来のProducer判定を適用。Readyには同一class・親・評価DAA・照会担保を確認する。探索は所有者とPanelの合計最大16担保。実RPC記録 `mac56.bRfzbyyZ/ui-1539.json`（SHA-256 `896f341603e6dfa8f4829c00c9920c8fe4320b939f84d19a6c310b148cc725c2`）はDAA 30,467で全7件未認可。旧版Ready 4件、最終版は適用フラグ欠測のためUnknown 7件、Ready 0件。PC・モバイル表示が一致。参照は `ui-baseline.json`、`ui-gate-current.json`、`ui-gate3.log`。旧版と同じ応答を使った再生であり、公開配信は未変更。
- **019**　`3623d7ebf`、`2c85a2dc2`、`59bb6e3ad` は元ブロックの `--block-daa` とネットワークのSDK設定を使い、生成と資料検査で同じdrawを適用。T11も発効境界を持つため元DAAが必要。Dense・Foldedを共通decoderで読み、旧形式も扱う。未知形式は失敗。対象はネットワーク既定のgenesis登録とanchor由来のattemptに限る。公開提出 `f180d16b…` の入力1,023件をu32 little-endianで連結したSHA-256 `c2b4830c008966975dd8671b4ed04ee1df2bb4516d15de411394e26a8b65e068` と生成数1を固定した。

### 旧市場の移行照合

seat5の隔離コピー `audit37-24338-91b6f89c97ab/migration-run-utu9391t` は選択DAA 24,338からの完全監査で失敗。親本文を取得できず、照合結果は空。原本は読取専用、`preserved.json` の950ファイルのmanifestは `d9effbb09120b4cf22cceb600870b822b63f8a941894e2d973146f223d2213cb`。失敗を未決注文ゼロと解釈しない。

4台が同一先端 `8be3b54a…`、DAA 30,465の時点で、DAA 7,391の子 `40757473…` と親 `8357d019…` はrelay95だけが本文を返した。子3取引・親1取引、残る3台はheader-only。照合記録 `mac56.bRfzbyyZ/market-parent-7391.json` のSHA-256は `1f81a76aebd13e4f7946ace5a8b84e0673d70c521a8d181c0cb2f74f4fd7cecb`。同じディレクトリの `archive-7391/` に親子の監査用応答をハッシュ照合して保全した。公開DBへの書戻しは行っていない。

`96b3ef267` は隔離用 `t12-market-close` の開始時に固定親からgenesisまで本文キー・状態・非genesisのPALW差分キーを確認。親子の同一DAAを許し、Blueの厳密減少を確認。受理元を含めた全本文、Merkle root、差分の反転と会計の検査は既存の完全再生で行う。選択系列の事前検査だけで市場移行を許可しない。全必要期間を持つアーカイブの確保と再生が残る。

### 実行範囲

Macの `ffba59b76` は `mac56.bRfzbyyZ/tests.log` で59件。後続の `59bb6e3ad` は `mac58.37Gw2gp7/tests.log`、`complete.json` で66件成功、失敗・ignoreなし。内訳はconsensus 18、consensusmanager 12、P2P flows 4、RPC service 1、utils 23、kaspad 2、市場監査3、再実行3。先行版と重複加算しない。MacのPython回帰9件は `mac56.bRfzbyyZ/paid-sample.log`。Webは別実行。これらは抽出試験で、全回帰や8台の実走を含まない。実行前後にソースとlockfileを照合した。完了済みの一時APFS targetだけを整理し、先行試験バイナリはSHA-256を復号照合して圧縮保全した。

### 最終候補のMacビルドと実入力の再実行

`29ba1470334de5be55a5c62dfc35b2094ed60e22`（tree `42684dcef16158f1928c121334da18e79d9af812`）のMac開発ビルドを `mac59.5HlJF7aC/` に保存。ビルド条件は `build59-command.json`、全SHA-256は `private59-artifacts.json`。DevnetノードのSHA-256は `03c54fdf6746be8f737ee69716d0cb19d1294ea17fd2927035eab9b8551b8f1a`。ノード・CLI・証拠処理の3本は埋込commitを照合。再実行ツールはfull commit文字列を含まず、ビルド記録と実行ファイルSHA-256 `a4de743c42c57dd0e44957887bfeb4d7abb049030685136b6294e032b1f211d3` で識別する。配布用releaseの判定には使わない。

- **同一設定**　`metadata59-{base,candidate}.log`。過去の `573fed011` と同じ入力で `--print-paid-devnet-genesis` を実行。genesis `88c9809c40e1…` を含む18項目は `build.sourceCommit` を除き一致。新規会期・署名・資金操作なし。旧DBの復元や実動での同値性は未判定。
- **実入力**　`qwen-checked-retention.json` のDAA 30,278、元anchor、Mac Studio保存のQwen A16 8K（モデルSHA-256 `b73600cfeef3f54fd6e9f6a831c504588aa3b20ea2506ae824799206201e8ac8`）を使用。元DAAの欠落は拒否。候補CLIの `--material` に監査側が独立再生成した資料を指定し、入力1,023件、生成ID `[220]`、logits 1×151,936、TRACE・output・execution・manifestの4 root、chunk 1、2,409,135 Bの資料が完全一致。資料SHA-256 `ee0bc0a5c5ac479b5b80d354032546b17951a5300aac6fdaf59ca1b3af4b9e38`。判定は `Matches`。提出者の保存原本は未照合。
- **性能**　`replay59.json`（SHA-256 `497316c4aa92ca14bec4e78f1e8002e5c3877aa4516f9cb1c2d29d6e556b5005`）、`replay59.log`。推論918.369秒、プロセス全体1,004.67秒、最大RSS 3,664,248,832 B。Macの開発ビルドによる単発の再実行。開始間隔、G14承認、自然当選、600秒の成立は未検証。
- **統合**　19ファイルの元内容を照合後、Devnet検証用worktreeへ同一内容を反映。反映先でPython 9件と画面の回帰1ファイルを再実行し成功（`paid-release.log`、`ui-release.log`）。公開VPS・Web・配布版に適用していない。

### 同一候補の回帰と追加監査資料

- **Mac**　`29ba14703` の `mac61.HRBSKoV1/tests.log`（SHA-256 `212af078e4273a111bd3ff1237c411d2ab6bffa6b3d6ee1d6a77917926d215bf`）と `complete.json`（`506c7599c3b162eab7b00efa6dd65d0ea2509f8f710983f7b0d2dd7cca9f10e9`）。`kaspa-consensus/private-integration-config,kaspa-consensus/evm` の抽出回帰61件が成功、失敗・ignore 0、終了0。consensus 18、consensusmanager 12、P2P 4、RPC 1、utils 23、再実行3。先行66件のうちkaspad 2件と市場3件は今回の対象外。mac59の一時target整理で実空き26,373,971,968→28,117,590,016 B。mac61の試験用実行ファイル6本は内容を確認して保全し、一時targetの整理・圧縮後は28,051,955,712 B。
- **Linux x86_64**　隔離ビルドの記録はrelay95の `/root/t12-rc-check-b6d5747da/snapshot-7bd5bc723/` 配下。先行 `ffba59b76` の通常ノード開発版SHA-256 `b9aeeb6783d3297df5b0c2a51ba96ed6cd4dcd5a64cd8dcbed56a9f9aba89a08`。試験用ビルド中に空き22,200,000,000 Bの保護条件で停止。中断した中間物と重複分だけを整理し、旧試験用実行ファイル10本を内容照合して圧縮。再試行で37件成功、`check55/status60` は0、`rpc60.log` は `6d988cf619a554c5cb6a1e0c3ed686525a4b3856e02b831d02320e740f173789`。
- **002・008・012**　公開監査側の `reviewed/merge135-check-b.json` によると、4台でマージ時の仕事拒否135件のうち59件はRed。Qwen 32区間のキャッシュ構築から提出まで計12,142秒、うち入力処理完了まで12,027秒。試行626ではtemplate取得失敗でも `lastDrawUnix` が進んだ。実運転では `PALW_PRODUCER_INFERENCE_STARTED` の単調時計・親・Job・担保・世代を、提出、選択枝の受理、受賞と個別に対応付ける。ローカルの開始ログ単独で後継EXECや600秒周期を認定しない。
- **既存役務**　監査側が照合した54取引と先行42 IDは重複するため合算しない。ROLEの `found=true` は適格数を保証しない。実際の計画額と元契約で4席を確認し、旧15件の容量監査は独立した2人目の通常受領と決済を引き続き検証する。

### IBD受信領域とヘッダー搬送の追加修正

追加候補は `c4da6832ee78d6fbd112f31116c5b613ea3c7ef6`（tree `173fe68fe46b604a5f9cb0b72f931ac2724e7101`）。`29ba14703` から4ファイル変更、比較元 `ee98bea8e` からの実装差分は計22ファイル。Devnet検証用worktreeの22ファイルを候補とバイト照合した。既存バイナリと運転中の会期は維持した。

- **受信側の物理空き**　`d77f4bd1f` と `dd16aab68` は起動時の管理ルートでstaging-dbの要求量、実空き、保護余白、使用可能量、不足量を表示する。測定不能なら不明とする。別マウントの容量は保証しない。実予約は従来どおりfactoryの `reserve_after_reclaim` で再測定し、成功後に世代を作る。30 GB設定の10,497,346,816 B要求と8,189,574,144 Bの実空きをprobeで再現。余白300,000,000 Bを引いた不足は2,607,772,672 B。境界±1 B、診断後の減少と回復、解放、既存ファイルの保持を予算APIで検査。世代整理の実動や全同期は別途必要。監査側の `reviewed/xc-capacity.json` の8 GiB・11 GiB比較と、8 GB設定でのibd-spill枠を区別する。
- **送信側のヘッダー**　`17161e512` は保持・符号化用作業領域とプロセス・接続別の拒否をdebugログで区別する。既存エラーの内容を維持。`a47b576c4` と `c4da6832e` は通常のRequestHeadersでキュー投入前の容量拒否に限り、同じ順序のhash列から未送信部分を半減して再構築する。各成功片で読取を解放しRequestNextHeadersを待ち、全片完了時のみ元ページの末尾を次の起点にする。単一ヘッダーの容量不足、切断、キュー満杯では再送しない。RequestAntipastは単一応答のまま。監査側の `reviewed/ibd-xc-transport.json` の16,707,507 B要求、利用可能7,057,408 Bを合成した符号化枠で再現し、予約返却と小さいフレームの受付を確認。実際にどの枠が不足したかは未確定。
- **再接続**　旧版で674件取込後にヘッダー5,801,025 B要求、利用可能0 Bで切断。再接続時のproof要求317,028,362 B・907,729,035 Bの拒否は別段階。共有11 GiBでの観測であり、一般の必要メモリに換算しない。既存のページ要求は非ゼロstream IDで開始し、旧要求の単一応答は従来のフレーム内に限定する。実履歴での予約解放、空き回復後の再接続、初回・差分後の候補確認、Pruned・Archivalの完走と状態一致は未検証。
- **Mac回帰**　`mac63.H8ex0Voq` の先行3件に続き `mac64.yv40G4Ev` で追加候補を固定。private-integration-clock・evm有効。ヘッダー3、transport_budget 4、起動容量3の計10件成功、終了0。towerのlib本体はフィルタ対象0件で実績外。`tests.log` のSHA-256は `4cef0e74a164f77201519a41901159311cd7e3eaf373279da9f5308c7e1a5a66`、`complete.json` は `34a8bde6983f7c221a8ee8138337c62a404ab629b9ee1c1c99b0ee61c1e20216`。専用target整理・試験実行ファイルの圧縮保全で実空き25,533,169,664→27,597,545,472 B。
- **旧契約のみの追加照合**　監査側 `late-29895/summary.json` の旧Claim `7415f1db…` はDAA 21,226に11/41でNotCertified。29,895で取引 `5fe21360…` の手数料347,429 sompiが発生しても既決の認証行は不変。送信経路は不明。次の旧契約回帰で待機・再起動後の提出直前の期限と既決状態、取引受理と役務反映の表示を別々に確認する。

### T12-MAD-020　初回委員会の未登録と旧受付終了

- **公開監査側の観測**　`tb1-role-1813/` と `reviewed/facts-check-30533.json`。選択DAA 30,526時の4台は旧開始24,618、排他的終端28,714、未登録。選択30,533・評価30,534で7クラス×2担保×4台の全56件が未認可。32件で旧producerの理由が空だった。現在の登録なしという単一観測では過去の登録有無を断定できない。
- **通常の事前判定**　`b2020325f` は4台同一親・評価DAAで、次に収録できるDAAが旧終端に達した時点から `original_term_closed_unenrolled` を返す。登録済み、終端前の未登録、終端以後の未登録を区別する。委員候補数や期限内というだけで登録可とは判定しない。選択DAA＋100の診断と署名・発効条件は不変。統合元12件。Devnet作業ツリーにあるCourt・TB1の追加検査を保ったまま該当箇所だけを反映し、反映先13件成功。`mac64.yv40G4Ev/mad20-merged.log` のSHA-256は `6541b4b891cba2f95f1213ef3e6746f7298c791a83270c9a818bead8046f8d05`。
- **既存実装**　`bf67155d0` の限定契約は実装・回帰のみ採択。CLIの `reviewed_enrollment_profile`、`serviceUntilExclusive`、`enrollmentEligibilityError` と、合意側の `mad2_first::enrollment_profile` を確認。通常の交代には現任が必要。新しい境界では旧条件、未使用の履歴、正確な親を照合する。他の発効点とは共有できず、配布設定には未導入。過去の `a38d8ee5f` の `core5/boundaries-confirmed.log`（SHA-256 `9ffbcbe422d79f79dfc4bf29ae0f238fb99aff5a492032f32c95a0b81514e048`）で別Fenceとの重複拒否、旧識別子維持、境界・復元・undo・異なる履歴の検査を確認。config・state・TB1の `mad2_first.rs` の3ファイルは今回の候補と同一。過去の実行を今回版の新規回帰には数えない。
- **残件**　RPCでの新旧の受付窓の詳細表示、Studioの表示、実親と移行順の照合、必要な承認と正規登録・投票。通常workerではローカル鍵とRPC登録鍵、準備時と提出直前の親、新規仕事と既受理の役務を分けて実測する。選択親が異なる試行を同じ証拠として合算しない。旧受付を延長せず、既存の拘束と役務を維持する。

公開監査側の会計回帰資料として、DAA 30,445の枝の往復、30,454で同一取引の2収載・1受理（手数料674,612 sompi）、旧21件の33観測点 `reviewed/anchors-30535-check.json`、30,537→30,538での合流と18出力 `supply-30507/roll-convergence.json` がある。今回の候補では実台帳での再照合は未実施。

### Linux通常ノードと再起動

`check62` で `29ba14703` をlocked・offline、通常の開発用構成でビルド。埋込commitを照合した `node62` のSHA-256は `8d705c3955d6f19ff7a7ab54f9803b18380880edb2301bc3724af875f55745d2`。抽出回帰はconsensusmanager 12、P2P 2、RPC 1、utils 23、計38件成功、失敗・ignore 0、終了0。`rpc.log` は `ddadb97ed04f830813435a1b640fa39403f8e929c2be218353dbcd118999deaf`。実行前に使用中でない旧中間物を内容照合して圧縮し、実空き24,622,080,000→28,585,148,416 B。

`check62/local-observe.v9YPdSPK/` の `run.log`、`report0.json`、`report1.json`。PrivateNetworkでloopbackのみ、T12既定構成、peer 0の新規DBを同じバイナリで再起動。両回とも正常停止、先端 `a27f8f44fe4d91a5…` とconsensusParamsIdは一致、pruningImportStableは真。上限なしのstorageSizeBytesは212,992 B、323,584 B。評価DAA 1でcommonAdmissionActiveとminingAuthorizedはいずれも偽。外部profile、公開履歴、資金操作、IBDは含まない。

### 更新後のLinux通常版と後着の監査

`check65` で追加候補 `c4da6832e` をlocked・offlineでビルドし、埋込commitを確認。`node65` のSHA-256は `ca748f35ca73b45c036329f7e21c92bc9b5f550ba835ea4896f334974bb0c665`、`rpc.log` は `ddfe63278c291571a07d1b12fcf08e498e2b3067fa9ac748fea6a1f96f77264e`。P2P flows 10、P2P lib 6、transport_budget 4、kaspad 3の計23件成功、失敗・ignore 0。tower libの選択0件は除外。親の後着、欠落、ページ順序、旧proof形式と打切り、空き変化、予約返却を含む。Macとの重複や先行候補の実行は合算しない。

`check65/local-observe.Tj5iX2zW` で外部接続を遮断した通常版を同じDBで2回起動。管理ルートの30 GB設定でstaging-db要求10,497,346,816 B、実空き24,207,265,792 Bと24,202,174,464 B、余白300,000,000 B、不足はともに0 B。両回とも先端 `a27f8f44fe4d91a5…` と設定IDが一致し、取込安定、評価DAA 1でMAD2の適用・採掘認可とも偽。PID 1827376・1827809は終了0、専用グループに残留なし。証跡は `run.log`、`node0.log`、`node1.log`、`report0.json`、`report1.json`。公開サービスのPID 1290430は変わっていない。これは既定genesisでの単体起動と再起動の確認。公開同等profileの同期や負荷時停止の合格には含めない。

**T12-STOP-021**　旧版 `2b67d21d6` の隔離Prunedで39,650ヘッダー処理中に停止、停止ログ後にblock-pool-0でSIGSEGV、受信PIDの終了値−11。単発。Header・Bodyの各workerには `wait_for_idle` があり、通常のCoreはサービスのjoin後、mainの終了前に停止ログを出す。全てのpoolとDBの破棄が完了した証拠にはならない。

`9dbe33b24` で `scripts/drills/palw_isolated_peer_history.py` を修正。送受信の実PIDを回収し、停止要求・終了0・専用プロセスグループ残留なしを確認。送信側を停止したまま同じ受信DBを再起動し、同一先端、UTXO・PALW・親状態・設定と直近の受理取引を再照合。再停止まで成功した場合に限って `verified.json` を作る。実子プロセスの正常停止と模擬異常終了、残留、意図しない早期終了を含む反映先4件成功。記録は `mac64.yv40G4Ev/stop21-release.log`。停止記録の誤合格は防止したが、39,650件時点の異常終了原因と、新版での同条件再実行は未確認。

**次回の統合前に照合する入力**　監査側の固定版 `reviewed/DEVNET_FIXES-2035.md`（SHA-256 `a26c87246d92aff2e852dc3c2dbd1455e749db5fb41392dd13ba5dbf313b14a0`）に基づく。

- 002・012・019。旧版の12時間830提出、432マージ先、うちRed 289提出。登録はActiveで採掘認可なし。短い `is frozen` ログだけで登録状態を決めない。開始直前の単調時計は `c70d59f16`。DAA 30,535のQwenと先行30件の参照は `qwen-30535/match.json` と `cadence12/q30-correction.json`。今回CLIで再現したのは30,278。
- 004。DAA 30,299・30,445の非選択枝で取得不能なEVM状態と、解決可能な旧枝30,454に対するcanonical指定エラーを区別。入力は `dag12/evm2-check.json`。
- 005。DAA 30,567の83契約・11担保・延べ198件の退出制限はliveCountと独立。原期限と歴代席を保持し、再起動・再編後に照合する。
- 024。配布r3では通常出力でも見積もり・未署名生成等12件が停止。候補 `9dbe33b24` の静的照合で、Wallet GeneratorのMass係数、PQ出力条件、WASMの手数料補助が独立して全Paramsを構築する経路を確認。ネットワーク別の正本からgenesisを組み立てずに必要な値を取得し、nativeとwasm32で一致を確認する作業が先行する。
- 022。汎用SDKの成熟判定と入力候補は担保を除外しない。公開側の観測は86出力中13件、773,088,859,981,440 sompi。別実装のCLIとノード受付に保護があっても、SDKの利用可能額として表示しない。未取得・予約・再編を含む通常入力選択と署名前の照合が必要。実支出・損失は確認していない。
- 023。ローカル予約集合は追記・重複排除のみ。Panelの再起動用の16件制限はRPCの全件集合に及ばない。公開側の763件中、消費済み756、未消費3、由来不明4。選択枝での消費と再編時の復元、未確定署名と釣銭を保護してから整理・応答量を確認する。一括解除は行っていない。

## T12-IBD-001　空DBと差分同期後の候補確認で切断（重大、公開で未解決）

公開専任監査からの引き継ぎ。2026年12月15日16時09分26秒 JST、配布版 testnet12-palw-24618 の protocol 108 で空DBの受信側が virtual DAA 0 のまま切断。公開4台の照合点は選択DAA 30,278・Blue 124,051。送信側の予約要求2,931,730,374 B、利用可能2,201,869,992 B。予約量とwire実長は別に記録する。12月13日の受信上限超過とは切り分ける。監査側の元証跡は seat5 の public.log / public.jsonl、seat7 の public-source.log、node0 の history/hour.txt / warnings.txt。こちらでの再現は未実施。

16時27分57秒〜16時36分38秒 JST の独立観測では、選択DAA 24,338の停止済みDBの複製からヘッダーと本体を各16,612件処理。16時36分34秒599にIBD完了、同601に未検証候補5件。送信予約2,931,730,383 Bが利用可能2,201,869,992 Bを超え、35秒075に候補 `297425e71283d8df3dda123a0e53b1ca6e0bb2dde1a492fe00607845b839c5157458257360431d8be5f61524479f14eeb899e4fd5bc3953875ee9b3ac978dd3b` のproofを取得できず切断。終了時はpeer 0、isSynced=false、選択DAA 30,285・Blue 124,081、通常ノードは30,288。短時間の観測であり恒久停止かは未確定。監査側の証跡は B の history-run/catchup.log、finish.json、catchup.jsonl、reviewed/catchup-source.log。

統合 `0eb5e145f` で `sync_and_validate_pruning_proof` と `fetch_challenger_proof` はともに `pull_pruning_proof` を通る。各試行は当初の期限を守り、エラー時に部分組立を破棄する。候補確認では旧応答の排出と検証権の再照合が必要。両経路で再接続後の先頭ページからの再取得、検証結果と選択状態の一致、peer維持と同期状態を別々に記録する。IBD完了ログ単独で参加可能と判定しない。

候補の既存差分 `b6d5747da` が Mac `55e29f0c2` と統合 `e52fabdff` の両方に含まれることを確認。送信側は `protocol/flows/src/v7/request_pp_proof.rs`、受信は `protocol/flows/src/ibd/flow.rs`、組立ては `protocol/p2p/src/convert/pruning.rs`。新旧で分割要求の有無が異なる。新版同士は1ページ8 MiB、全体2 GiB、最大1,024ページ、レベルと順序を照合する。旧要求は単一応答の上限内に限る。全体上限内に当該履歴が収まるか、切断後にどこから再取得できるかは実測が必要。旧配布版同士での改善や公開ノードへの反映を示す証拠はない。

次の検査は同モジュールの境界・順序・重複・旧形式の回帰、実履歴での符号化量とピーク予約、切断後の解放と再取得、新旧混在、空DBのPruned/Archival、再起動、reorg、同じ選択親でのUTXO・PALW・資産と未決責任の一致。配布digest・発効条件・公開後の独立VPS結果は未確定。予算・320 MiB受信枠と検証条件を維持する。

## T12-MINER-002　採掘が許可されないクラスの反復提出（公開で未解決）

公開監査の2026年12月15日16時07分〜16時13分 JST の観測では、seat5 のBASE候補2件が class is frozen で失格。例はDAA 30,278、FALLBACK `182712f4a1fc43e41932b25f6ea88f00ab12270370d9ff3721df81823899faef7f136b6b4969c51ef45796ba98f6b7fcf1079473020f3b14aa305b693b30f159`。4台とも選択鎖外。DAA 30,280の同bondで未準備理由が空。監査側の証跡は seat5-frozen.log、worker-facts.json、sample-submissions.log、candidate-182712f4.json。合意側の拒否は維持する。

**16時28分 JST の追加観測による訂正。** 合意上の FrozenClass はクラス状態の凍結と共通採掘許可の欠落の両方を表す。選択DAA 30,285・選択親 `297425e7…` の4台ではBASEとREALはいずれもActive、BMR1廃止・停止ともなし、MAD2委員未登録・採掘未許可、市場・配賦なし。別親 `941de7a1…` の同時照合でも未準備理由が空だった。過去の各提出時の親に同じ状況があったかは未照合。監査元は reviewed/admission-{a,b,c,d}.json と eligibility.jsonl。

BASEは直接失格。別途14時11分〜16時11分 JST のREAL 21件では、マージ先のブロックは有効で搬送された仕事だけが拒否され、DAA 30,283時点で当該Claimなし。例はDAA 30,276の `d3b3e0ca2f01dcd8ff2a736f58238a3e44f5646c8455e77b7dfd3ed45098b80de58608ead9de85a000ec3c8adba7607cb181b916122add326c75bf49e8fdb4ac`。監査元は node0 の history/real21.json、seat5 の reviewed/real21.json。旧V1のheldと共通採掘認可は別々に照合する。

旧producer factsの受付検査では、attemptが先に行うクラス凍結・共通採掘許可の判定が抜けていた。`4f86f6bcd` は同一選択先端の候補DAAで照合し、新規Job前と提出前に対象クラスを止める。旧receiptの履行と他クラスの許可は継続する。レビューで従来の6本のドリルがログの先頭句を数えていることを確認し、`bfcb9d9a5` で `produced block #` を維持した。提出・選択枝への取込み・受賞の証拠を分ける。送信直前の最新状態の再読取後に生じる競合や合流時の変更は合意が裁定する。

照会DAA 30,286の4台で、7クラス全てMAD2未登録、採掘未認可、MOE3市場なし。BASEの2件は候補親と提出前後の親が同一で未準備理由が空、採掘認可は偽。REALでは生成中に親が替わった事例もある。統合 `0eb5e145f` はクラスの凍結・停止、委員未登録、採掘未認可、元規則で必要な配賦不足を区別する。既存のRPC欄を利用し、合意条件を維持する。

対象回帰は `active_base_direct_attempt_refuses_missing_common_mining_authority`、`active_real_attempt_without_common_mining_authority_is_skipped_when_merged`、`base_direct_work_distinguishes_class_freeze_and_missing_mining_authorization`、`real_work_rechecks_the_selected_parent_before_submission`。通常の凍結と解除、他クラスの継続、先端交代、再起動・再編、公開4台での再確認は未実証。

同じ監査ではFALLBACK由来の `SeatReadinessProvedV2` が合流で受理され、4台で :5 のspan更新（30,280→30,293）と旧F002のDAA 15,819の未使用出力を確認した。既存責任の搬送を新規採掘の認可不足で止めない。producerのreceipt準備判定と実際のreadiness搬送の回帰を区別する。

## T12-OBS-003　同じ親のHeartbeat競合と親取得待ち（原因未確定）

公開監査からの報告では、配布版 `2b67d21d6`、DAA 30,294・Blue 124,116の同親競合で、`c7b2d85d…` の生成ログから受理までA 34.989秒、D 40.950秒、B 138.590秒。Bはpeer 3、同期済み表示でもヘッダー未取得で、親受理時に子がUnorphanedとなった。1件除外後のDAA 30,295で4台の選択枝とrootは一致。生成と受理の時差には転送以外の待機を含む。単一観測から恒常的な遅延、原因や分位点を推定しない。

監査元はseat5の `reviewed/verify-reorg.py`、`verify-fleet.py`、`check-propagation.py`。対応する経路は `flow_context.rs::unorphan_blocks`、`flowcontext/orphans.rs`。通常中継と子先着の双方で、親の要求・応答、検証、キュー、子の復帰、選択枝とrootの収束を別々に計測する。隔離再現・新旧の遅延比較は未実施。

## T12-EVM-004　履歴が参照できない場合の残高・nonce（中）

公開側の `reviewed/historical-linked.json` で、配布版のprunedノードはEVM 28,409（0x6ef9、native DAA 6,349、0d09f216…）のヘッダーだけを保持。ブロック照会はnull、番号・canonical hash指定の残高とnonceは成功0だった。28,410は親欠落、28,411は取得成功。対象口座の当時の残高は不明。

候補 `416e4184b` は過去の番号・ハッシュを解決できない場合や検証済み状態の取得に失敗した場合に -32000 を返す。未知のhashと履歴欠落を既存索引で識別できない場合はその旨を明示。earliest・番号0も履歴を解決できなければエラー。検証済み状態に口座がない場合と、選択先端を超えることを確認できた未来番号の従来のゼロ応答を維持する。解決済みの非canonical拒否とブロック照会・simulationは変更しない。通常ノードの読取りとJSON-RPC応答は別の回帰。公開pruned・archivalの再観測は未実施。

## T12-PRUNE-005（高）と T12-OBS-006（性能調査）

公開監査ではrelay95のDAA 6,612で128回延期。7,491,124,906 Bの要求に対し127回はプロセス空き予算、1回は論理RAM枠の不足。148,215件の走査で3台の書込ロック保持下限36〜59秒、IBMとseat5の監視タイムアウト、IBMの提出44秒は同時期の観測。RPC遅延の因果関係や全区間での連続ロック保持は未確定。監査元はseat5の `/root/t12-public-audit/TESTNET12_DEVNET_HANDOFF.md`。

`6ba1ffdf0` ではsnapshot・tipごとのpin収集と拒否、マーカー解放、書込待ち、最初の排他時間、後段の処理区間とyield、遅いRPC提出を区別する。通常のsubmitはunguarded sessionを使用するため、RPC内部処理の時間をそのまま書込ロック待ちに換算しない。既存の検証済みキャッシュはblock・rootと、元のBorsh全体のローカルSHA-256が現存行に一致する場合だけ利用する。両者のSOURCE_METAの和集合、未取得時の削除保留、キャッシュ不在時の全検証と資源予約を維持。冷状態での予約不足とマーカー全走査は残る。キャッシュがある場合の比較、実負荷の排他時間とRPC遅延、実際のpruning進行は確認待ち。上限変更・公開適用なし。

12月15日18時15分 JSTの監査追記ではrelay95で同じ地点の延期が計245回。最良時もプロセス予算が1,100,797,884 B不足した。キャッシュ不在時は未解消。使用中のCourt資料を外したり予約上限を引き上げたりしない。

## 旧責任と容量監査の観測点

公開監査の選択DAA 30,310では4台の報酬68行が一致。未認証Final 6件はNotCertified・ゼロ。正額62件の合計は18,852,985,889,712 sompiでhalted=true、移動0。別のReceiptLicensed 15件は各1席の期限内受領、Court 0、必要2名の容量監査待ち。監査元はBの `reviewed/verify-30310.py`。通常RPCから監査受領済み人数の0と1を識別できないため、未受領とは断定しない。

- 選択親の `palw_capacity_audit_candidates_v1` と `palw_audit_pool_of_claim_v1` が元契約・対象者・受領済み席を照合する。候補なしには複数の理由がある。
- `kaspad/src/palw_audit_duty.rs` が順番・再実行・判定を処理し、受領票をCourtキューで運ぶ。ローカル再現・送出と台帳受理を分ける。
- `audit_status_of_v1` と `PalwAuditStatusV1::has_v1` で監査者別、`audited_at_v1` で定足数到達、`palw_capacity_audit_gate_v1` で期限の意味を照合。履歴は選択親とClaim IDを固定してbranch切替・再起動・両IBDで比較する。人数の表示は下記T12-OPS-010で追加。実台帳での旧責任の再開・成熟は未確認。新規採掘のMAD2許可を旧契約の完了根拠にしない。

## T12-STUDIO-007　Linux debの既定起動（高）

別リポジトリMISAKA-Studioの専用作業ツリーで、`062a2394d691db546b0433441bec17be24dbb7a6` に探索修正を固定。公開v0.1.2の `c9257516` と修正直前の `e99f8ce` で対象lib.rsは同一。Linuxの実行ファイルがbinにある場合、そのインストール先の `lib/MISAKA Studio/resources/misaka-studiod` を既存の同梱候補に続けて探索する。合意・鍵・インストール済み環境の変更はない。

Linux x86_64、rustc 1.93.0、ネットワーク分離、環境変数初期化。対象lib.rsのSHA-256 `ac3af784c380608cf6088aa600d8b9f634ab55b25144f484ebe8992fc0acfb94`。直接ビルドしたライブラリ試験12件が全て成功。監査側のdeb（SHA-256 `b3d7c8d20fbbb0eacc300dd43478fec03a3db9bb45ee56a55a41a980c18340af`）を別の一時領域に展開し、実ファイルで旧探索は未発見、修正版は2回とも同梱ランタイムを特定した。証跡はLinuxビルド領域 `studio-062a239/{result.log,layout.rs,layout.log}`。修正版のdeb再作成、GUIの既定起動・再起動、公開配布は未実施。

## T12-RET-008　通常Producerの推論前保存容量（中）

公開監査ではIBMの24時間に提出した256件はすべてローカル受理後に合流先で仕事が拒否された。別に01時32分20秒 UTCの試行はdecode後に最低空き15,545,570,700 Bを割り提出なし。提出間隔740.965秒、代理開始間隔の最大419.206秒はどちらも実推論の開始間隔として使わない。全256件の提出親ごとの拒否理由は未照合。

- 統合版 `741663a5b` と `a5ffe51d0` は、Producerの実際のprefill幅、capture、checkpoint、語彙、Job長、回答、witnessと管理ファイルを見積もり、推論前に同一プロセスの保存枠を確保する。容量指定時は既存のPalwRetained予算を使い、書込み済みの量は次の完全走査まで保留する。未指定時は同一ボリュームの進行中予約と最低空きの両方を照合する。親と公開原資要求の再確認、書込直前の実サイズ検査、必須資料が保存できない場合の提出停止を維持する。
- 事前値は推定。未知の語彙とIRのfallbackで過大になる可能性がある。witness等の実データが想定を超える場合、他プロセスの消費、I/O障害は保存時にも判定する。別プロセスの予約は集約していない。
- `c70d59f16` と `a5ffe51d0` は通常の非drill・非riderのbackend.execute呼出直前に `PALW_PRODUCER_INFERENCE_STARTED` を出す。演算器内部の最初の命令時刻とは区別する。ホスト内単調時計、プロセス、genesis、bond、class、Job、anchor、選択親、Blue、import世代、取得できる原資要求を記録する。代理値、再起動、同一親での再試行を合格に数えない。leaseとROLE世代が不明な行は空欄で `qualification=false`。600秒判定には通常Minerの正規の連続2 Job・選択履歴との突合が必要。
- `bf20a304a` は書き込み前に並行する予約の残量と物理余裕を合算し、回収後の再予約を維持。Macの部品試験は `round31/ret41.njW1uP4f/test.log` で26件成功。走査と同時の保存、部分ファイル、走査失敗と復旧を含む。既存依存を読む独立rustc試験で、容量モジュール、見積、予約と観測条件を対象とした。通常ノード全体・8台の証明には使わない。

## T12-RPC-009　旧ClaimのG14受付表示と現在の採掘認可（中）

公開4台の選択DAA 30,328・評価30,329で旧Claim 4件がG14側は許可、同じBASEのMAD2採掘認可は偽。監査元は `reviewed/check-contracts.py`。選択DAA 30,324の1 sompi診断候補24件に以前の4候補が含まれていても、初回復旧・準備、EXEC/PANEL/ROLE Ready、jointReady、MAD2は未成立。承認済み条件・鍵拘束・認可は別々に確認する。

`3a1f57db4` は旧Claimの `newAttemptOfClassNow` を互換のまま残し、`newAttemptOfClassNowScope` でG14経路に限定した表示と明示する。`miningAuthorization` は同じ状態と評価DAA、同じ発効境界で共通モデルの採掘認可と保留理由を返す。個々のbond、容量、抽選、受賞は保証しない。旧Claim境界・採掘認可・保存枠・履歴読取・pruningをLinuxの `ret43` に集約。公開反映と4台での照合は未実施。

## T12-OPS-010　旧Claimの追加監査者不足（高）

**12月19日 05:18 JST**　[RC3での再確認](testnet12-palw-sessions-1218.md#roles498)。追加監査の候補5件、担当設定0件。監査の一括送信が古い選択状態を使う可能性を535e3c74f3で修正。Linux未配備。担当不足は継続。

公開監査の `reviewed/check-capacity.py` はDAA 30,330〜30,331の状態資料と容量監査表を照合し、旧15件がすべて1/2、別の旧Final 6件が2/2と報告した。15件の提出者は :5。Panel :7、受領済み監査者 :0 が8件、逆が7件。稼働中の3つのbondのうち、残る1票に使えるものはない。bondは実際の照合ではtxidを含めて識別する。追加の独立監査者の可用性は未確認。

- `527d0e98d` は旧Claimの `claim-lifecycle.capacityAudit` で元の受付DAAに対する必要数と有効な受領数、充足DAAを返す。未達のときだけ既存の監査候補から受領者を除いた `additionalEligibleBonds` を併記。非該当と不明を未受領0件から区別する。
- `0cac27646` の `scripts/drills/testnet12_lifecycle_preflight.py` では候補マニフェストに `legacyCapacityAudit` を指定すると、選択ブロック `block`、台帳観測から取得した稼働名簿 `activeBonds`（txid:indexの配列）、`claimIds`（1〜64件）を読み込む。4台でtip、評価DAAと受領状況を照合し、対象ごとに不足数を記録。入力がない会期では未計測。結果は旧責任の診断だけに使用し、新規Jobの開始可否に混ぜない。
- 開始時の鍵・支払可能UTXO・資料取得・再実行・受付を保証しない。元のヘッダー・Job・artifact・選択状態を揃えた上で、追加適格者による通常監査の実行と4台の状態、精算の観測が残る。代理署名・選出変更・期限変更は未実施。
- Python回帰27件成功。15件の不足、別の6件の充足、追加候補がある場合、別枝、別DAA、名簿重複を模擬。実網観測の再現成功には数えない。

- 公開監査の署名済み20取引を照合。31項目から重複4件を除いた27組のClaim・bondと初回受領DAAは、旧契約のRust処理による再生結果に一致した（`round31/audit43.SkQuJ8XC/replay.log`）。公開監査では旧BASEの21件中6件が選択枝外で、4件は収録と受理のDAAが異なる。役務期限と受領時点は元契約の時計で追う。
- 公開監査 `reviewed/floor-v2.json`（DAA 30,353）によると、未終端の15件、未認証Final 6件の未発行額、旧Qwenの未移動62件（18,852,985,889,712 sompi）は別集計。最終加算DAA 18,637からの2W経過による全体停止と個別期限を分ける。追加役務者の通常受領、停止解消後の実移送は未確認。

## T12-RPC-011　未提供の照会（低）

公開監査の `getHeaders` と `getSubnetwork` は両方とも `rpc/service/src/service.rs` の明示的な `NotImplemented` に一致する。通常P2Pの同期とRPCの提供範囲を区別する。今回の修正で両RPCは有効化していない。

## T12-OBS-012　マージ先で拒否された仕事の色と処理段階

旧版は準備時の除外と状態遷移時の拒否を一律に `merged blue` と出力していた。公開監査の4台の `reviewed/c-30-colors.json` と `reviewed/merge-30.json` で、元ブロック・処理先・親・DAAを再照合した。30件とも該当の合流先で `genuineRedBlocks` に属し、実行ラウンドには属さない。色だけでは拒否原因を特定できない。

- `35af471b1` の `palw_candidate_v3.rs` は状態遷移用の既存分類を参照し、blue、genuine-red、round、unknownを記録する。処理段階（prepare／fold）、投影か候補評価か、元ブロックと処理先、選択親、DAA、拒否理由を出す。候補自体の失格は `processor.rs` で `origin=own-block` として区別する。候補評価だけで選択枝への包含や受賞を判定しない。
- 独立静的レビューとMacの切り出し試験2件に合格（`round31/obs45.Mhyj398S/test.log`）。分類の4分岐と保存した30件の色を照合した。実ノード上の新ログ、再編後の再評価、公開配備は未確認。

## T12-CLI-013　秒未満の実行時間

`ac061e417` は `palw economics` の人間向け表示で平均をミリ秒まで丸める。259,367 ms / 2,131回は 0.122 s/draw。1 ms未満の正値は <0.001、標本なしは n/a。replayも同じ換算。JSONの累計、報酬・会計、RPCは不変。

## T12-RPC-014　Panelの資料と実行環境

`91720cf1f` は解決失敗に登録rootが表示されていても、未対応等は `BACKEND_UNAVAILABLE`、SDKの明示的な不所持は `NO_ARTIFACT` とする。同じクラスの保有済みIRに照合できる値があり、一致するものがない場合だけ `ARTIFACT_ROOT_MISMATCH`。他形式や理由不明では不一致を推定しない。失敗時の保留、IBD優先、採掘許可・再実行条件は不変。Macの判定単体試験と独立レビューを実施。公開での再観測は未実施。

## T12-RPC-015　受理済み取引の詳細度

`e8e9d383d` は通常と入力補完済みの取引に同じフィールド選択を適用する。None・Lowでpayload・massを除き、Highでもgas・subnetworkIdを除く。Fullと個別指定は維持する。Macで実RPCクレートのJSONとフラグの試験を実行。別途 `round31/rpc49.NnqAIA8r/test.log` で275,819 Bの合成入力を用いてRPCのバイナリ直列化・復元を照合した。公開の28取引そのものを再送した結果ではない。

## T12-WALLET-016　選択DAAの後退とPending表示

`8c0082260` は同じネットワーク・接続世代・観測DAAで、所有contextと現在の出力参照を確認してから未使用coinbaseをPendingからStasisへ戻す。本体は保持し、ローカル・全体の両索引、通知、集計を更新。経過500→499→500の往復で照合。配布済みSDK r3・ブラウザの再検証は未実施。

### Macでの固定版検証

- `8c008226025de3d9b857a3b21a950a0c00792892` のMac test profile、既定feature、offline・locked、作業記録 `devnet-audit-573fed011-1214/pq-t12/mac50.kHbMlSZ6/`。環境とGit固定は `command.json` と `mac-probe.log`、4本のSHA-256・終了コードは `full.json`（SHA-256 `a76a96c5b4f43e8381854f2dd38a52b55792c22d2beed6dd97419221ecaf974f`）。テスト実行ファイルは `test-binaries/` に保存。
- 全件実行の外側集計はRPC 36、Wallet 51、CLIライブラリ29、CLI本体439の計555成功、通常除外2件。両方を同じテスト実行ファイルで個別実行し終了0。SmolLM2-1.7B-Instructは14.192953625秒、保存343,216,384 B（`smol.log`）。Qwen2.5-1.5B A16の旧Testnet11拡張manifestは72.87秒（`qwen.log`）。別途T12用A16 8KはローカルファイルSHA-256 `b73600cfeef3f54fd6e9f6a831c504588aa3b20ea2506ae824799206201e8ac8` が配布記録と一致。現行T12採掘・市場稼働・600秒周期の実証は含まない。
- 元の会期とtargetを保持。APFS複製上で作業し、検証後に再生成できる一時targetだけを整理。実空きは29,511,180,288 Bから31,289,212,928 Bへ回復。Linuxは別途、未使用の旧テスト実行ファイル12本を圧縮後の復元SHA-256と照合し、`retired46/verified.sha256` に記録。実空き23,005,351,936 Bから26,021,400,576 Bへ回復。

## 事前移行V1・復旧搬送V2　隔離実装の再監査

手動提出は廃止。移行V1は `fc054d036` で拘束・登録競合と資料未取得を区別。`d5e55e215` で同一DAAでも異なる親子を受け付ける。旧POSITIONは `73cfaeb39`、照合表示は `1ed15318c`。旧所有者のまま保全対象を導出し、同じ入力票の照合を独立実行の証拠にしない。

復旧V2は `e52fabdff` で複数ブロックの投票と適用を分離。独立レビューで累積保管量と署名欄の受付が未接続と判明した。`a6cb3cc51` は12件の試験に保持量を持ち越し、別途GC2予約で不足する場合も確認対象とする。`3d40856c7` と `0bd7ad510` は隔離専用の受付で32,480バイトの限定署名形式と通常の取引検査を照合する。通常16,384バイトの上限とV1には変更なし。実際の親目録全体、署名資料・名簿・計画の選択履歴登録、ノードの永続バッチ、実在する予約・保持期限、復元、発効後の独立役務は未実証。公開有効化なし。

## 12月16日　更新分

[監査26件の継続台帳](testnet12-feedback-1216.md) で受領版、回帰、成果物、残件を追跡する。12月15日の未修正表は当時の記録として保全する。


### 12月16日 08:00 JST の追加受領

| ID | 重大度 | 再現 | 修正候補と未確認事項 |
|---|---|---|---|
| T12-WALLET-025 | 中 | DAA 30623の通常出力3件。配布SDKの隔離再生で年齢100から99に後退した後、成熟額が39観測で残った。ab1f886e1のNode版でも3件再現 | 既存の成熟判定と保留索引を再利用し、016・022と同時回帰。公開網での自然発生・送金への影響・公開更新後の解消は未確認 |

### 12月16日 09:21 JST の追加受領

| ID | 重大度 | 再現 | 修正候補と未確認事項 |
|---|---|---|---|
| T12-RPC-026 | 低 | 同期RPC V1/V2は正数Nに対し先端からのBlue差がNを超える追加分だけを返す。等しい場合は除外。0・省略はこの制限なし。公開4台の標本はN=0/10/11/12で8/2/1/1件 | `c613e57ce` で型と利用例を訂正。削除を先に適用し、処理済みの末尾から再開。決済は別の契約とgetPalwSettlementで確認する。判定条件は不変。配布SDKの再生成と公開後の再検証は未完了 |
