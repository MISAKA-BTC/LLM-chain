# T13 最小GC2・Pruned復元の引継ぎ　追補48

**追補49で更新**　下記は `a4277cbb4c` 時点の記録。未登録ディレクトリの容量回収、Genesis照合と版更新の順序、発効後の同期表示、DAA返金先の現用交換は後続の[修正と引継ぎ](t13-gc2-pruned-recovery.md#recovery49)を優先する。

2026-12-28　Codex②　専用ブランチ `codex/t13-complete-gc2`。基点 `79663c7f69693ff20e50f08080cf0cbb59b5d91b` から実装 **`989d22156abaf58ca01b56173b25699b5ad53619`**。最終コード **`733ca7ba7b2f0ff5365450c13c88fbcdb53f2e21`**。統合担当は基点からこの2件を順に取り込み、文書の後続コミットを合わせる。共有元、ビルド用worktree、実DBと署名原本は変更していない。

[Goal](t13-gc2-integration-goal.md)・[原則](../PRINCIPLES.md)・[現行RFC](../rfc/README.md)・[現行ADR](../adr/README.md)・[復元30項目](t13-rfc-implementation.md#t13-recovery-cases)・[追補47の入口](t13-gc2-recovery-47.md)・[回帰索引](t13-gc2-regressions.md)を使用。各行のN、Rは関数名と実装へのリンクを持つ回帰索引のID。実行結果は今回の範囲外。

## 起動から次のGCまで

1. daemonは管理DBと既存ディレクトリの対応を確認。v8〜10は登録行と現用・staging・上限を突合し、元バイト列の末尾の版だけをv11へ同期する。別ハンドルの古いcacheでは公開しない。v11再入時も同期を確認。登録のない既存世代、未知版、Genesis不一致は保全して停止。明示resetにも復元中の所有権検査を適用。新規DBは初期化後に現用を登録する。
2. 前身の独立採択と監査資料、網、genesis、profile、経過時間、元のjournal基準を照合。通常の前身から再生する経路と、独立採択された移植可能な目録を使う経路を区別する。peerの提示だけで起点や期限を変えない。実装のprofile判定は全網で共用し、隔離用設定を公開網の既定値にしない。長期停止で許容時間を超えたら別途採択が必要。
3. `recovery_import → Import::read → restore_with → reopened → commit`。同一DBの確認済みページ末尾だけを使い、DBシーケンスが変わったときは再照合。再起動では実ファイルと目録を再読する。取得元変更は同じpinの範囲。v10の省略値は従来の完全行に限定、v11はリンク・差分・本文の各形式宣言を必須にする。部分取得の欠落、完了後の必須行欠損、digest・rootの不一致を区別。後者は再試行で通過させない。
4. `verify_recovery_v1` と実行状態、元の選択枝、各rootと認証index、Court資料、未決残高を照合。現用切替の結果が不明な場合は前後の永続像と所有者を再確認。別世代の切替・削除権を推測しない。旧世代に利用者がいれば保持する。未確定の同期書込みはコールド再読を要求する経路が残る。
5. 通常IBDではcheckpoint、取込epoch・進行中フラグ、公開世代、配信点と保持根を再確認する。未完の取込では選択先端を読み出さず、元の許可範囲だけを再開。受信中のUTXOチャンクとMuHashを再起動を越えて無検査で使わない。受理済みリンクと実際の親、元契約の期限に従ってsuffixを適用する。別DBや履歴の混在をpeerの違反や同期完了の根拠にしない。
6. `carrier_floor_v1` は元の採択点と配信点のうち早い側を使い、採択後の区間と物理保持点を照合する。配信点を更新しても古い役務・外部決済の検査は省略しない。起点の親を新たに要求しない。未決の旧契約は当時の受理ヘッダと上限で補助資料を再取得。GC2の必須native本文をpeerの補助資料で埋めない。

## 履歴読取の契約

| 呼出元 | 返却型と保存範囲 | 再開と観測 |
|---|---|---|
| Factory、起動時の再読 | io::Error の原因と起動Sample。読取途中の状態は公開しない | 同じpin、所有者、経過時間で予約や取得を再確認。`gc2-sync --startup-dir` は最終観測であり生存や同期完了を示さない |
| IBD開始、分岐選択、ヘッダ供給 | ConsensusError::History、ProtocolError。ChainAncestorSliceV1::Continue は確認済み辺数を持つ | 同じscope内で進んだ分だけ継続。接続終了・期限・世代変更で打切り。判定不能なローカル読取で拒否通知やbanをしない |
| `palw_historical_slice_v1`、`gc2_reader_delta_v1` | 予約付きのプロセス内カーソル。profile、取込、Pruning、要求、所有者、元rootを区別 | max_parent_reads単位。合流点と全取り外しを確認してから返却。伸長は接続を実証した区間のみ利用。再起動では永続履歴から再構築。retention.historyReadersで停滞数等を確認 |
| `gc2_schedule_child_v2`、`palw_service_payment_child_v1` | io::Result の受理子。選択親とtipに拘束。履歴不足はErr | 親・受理子・支払IDと元UTXOを新しい選択状態で照合。再投資やEXECの権限、期限、資本を再確認。古い親を代用しない |
| 仮想チェーンのV1/V2、DAAでの受理照会 | ConsensusError::History、RpcError::history_read_v1()。取得済み本文と入力UTXOも同じ判定 | 失敗時を含め世代を再確認。安定ページは二度歩かない。未指定の起点と、確定した経路上の必須資料の不足を区別。N191〜196、N216、N229〜230 |
| getPalwFenceSchedule の gc2-sync-v1、gc2-materials-v1、外部公開前の確認 | 従来のphase・resumeを残し、同期状態にhistoryRead・historyResumeを付加。wRPCとgRPCは既存診断を使用 | 旧応答で両フィールドなしは互換。新応答で該当なしは両方null。資料の次ページを連結する前にtip・generation・importEpochを比較。異なれば先頭からやり直す |

| HistoryReadV1 | historyRead | historyResume | 利用側の動作 |
|---|---|---|---|
| Continue | continue | sameCursor | 同じ読取要求を再開。進捗なしでの無限反復を避ける |
| Memory | memory | memoryAvailable | 予約を再取得できるまで待つ |
| Storage | storage | storageAvailable | 保存領域、DB、ファイル枠の回復後に再照合 |
| Source | source | reacquireSource | 同じ履歴の資料を正規経路で取得し直す |
| GenerationChanged | generationChanged | refreshGeneration | 旧応答を破棄し、選択枝、取込、所有者と原期限を取り直す |
| Interrupted | interrupted | restartRead | 終了要求を尊重し、再起動後に永続境界から読む |
| InvalidData | invalidData | repairAndReverify | 停止し、原本と不一致の原因を確認して修復後に再検証 |
| Unavailable | unavailable | inspectAvailability | 原因が確定するまで保留。自動再送しない |

受理履歴の変換に既存の経路を渡す場合、指定上限が最初の完全な受理グループに満たないときは `Unavailable`。取り外しだけを適用せず、上限を確認して再照会する。通常RPCが内部で確保する十分な上限での必須グループ欠損は引き続き不整合とする。N229で指定上限0と1を比較する。

Rustの利用側は `if let Some(kind) = error.history_read_v1() { … }` で分岐し、表示には `kind.resume_key()` を使用する。旧クライアントが理解できない原因は保留。送金・注文・報酬請求・再投資・EXECの書込み再試行を許可する型ではない。未確認を残高ゼロ、未払い、失効、解放と解釈しない。署名済み原本の再送は本体側が一回性と未確定送信を照合する。

## 採択要件の照合

[従来の30行](t13-rfc-implementation.md#t13-recovery-cases)を上から数えた番号。採択済みのうち保存・復元・供給側を対象とし、生成処理の採用判定や資産の再送をこの担当で変更しない。

| RFC・ADR | 復元行 | 通常入口と復元前後に一致させる対象 | 参照回帰 |
|---|---|---|---|
| 0001 | 1、9、17 | 採択入力とgc2_execution。網、genesis、認可世代、署名原本を照合 | N02〜05、R46〜47 |
| 0002 | 3、18 | row_streamとPALW carriage。Jobに結合した実行規則とカーネルを再利用 | R07〜08、R34〜35、R55 |
| 0003 | 18 | Job索引とdelta。元の生成入力・同意と重複受付を確認 | R07〜08、R53 |
| 0004 | 10〜12 | check_selected_gc2_credit_coverage_v1。Ticket・Attempt・Workの往復索引と重複排除 | N84、R60〜66 |
| 0005 | 18、21 | qf1_legacyとclocked_source_read。実際の本文、四Root、選択鍵を確認。REVIEW_HOLD維持 | N41、N93〜99、N200 |
| 0006 | 15〜17 | round_restore。受理した元委任、後継役務、独立回。再編後も署名と既公開shareを巻き戻さない | R01〜06、R68〜76、N210〜211 |
| 0007 | 9、18 | 登録receiptとBFT決定を復元。共通係数と元規則版を保持。新規採択は本体 | R55、N104〜110 |
| 0008 | 18〜19 | Panel元入力、生成者除外、誓約した元期限と承認を確認。新規と互換契約を分ける | R07〜12、N215 |
| 0009 | 19〜21 | validate_recoveriesと報告者支払。未決事件と資料、留保、終端receiptを照合 | N01、N199〜200、R10〜14 |
| 0010 | 21〜23 | material_gate。共有EXECも所有者別上限を確認。未決の旧資料は正規取得し、最終参照前に削除しない | N15〜22、N68〜72、N93〜100、N199〜200 |
| 0011 | 10〜13、19 | verify_recovery_v1。認証index、承認原本、実効順と未公開分。標準G14、旧契約、GC2各版の受付条件を維持 | N76〜78、N142〜144、R77〜79 |
| 0012 | 16、20、24 | check_restored_custody_v1。担保、用途別lot、予約、処分、元契約別の配分。検証用bondを保護 | N104〜110、R04〜06、R23 |
| 0013 | 11、25 | 受付時のtarget・受賞と報酬拘束。採択済みの関連条項に限定しMWA1全体は有効化しない | N60、R14〜16 |
| 0014 | 12、15、19 | palw_schedule_history_v2。子が拘束する親とEXECの元時計・予約を確認。生成・再投入は本体 | N123〜129、N209〜215 |
| 0015 | 8、25〜26 | payout_restoreと成熟処理。受賞、拘束、UTXO設置、決済位置と再投資元を別に照合 | N131、N170〜178、N183、N216、R15〜16 |
| 0016 | 26〜28 | external_history、check_snapshot → mdc::restore。FIFO、残予約、8桁POSITION、釣銭、旧発行IDと原期限、v4移行の二窓・累計と未払債務を確認 | N85〜91、N210〜211、R17〜27 |
| 0017 | 20、24〜25 | bmr1_restore。停止・解除・廃止の対象、保護対象、旧債務と再拘束を区別 | N104〜110、R43 |
| 0018 | 1〜14、17、21〜24 | Factory、IBD、Pruning worker。移行時の管理行、三つのUTXO像、MuHash、親差分と残存資料 | N145〜169、N179〜190、N197〜208、N217〜220、N222〜228 |
| 0019 | 13、29 | 仮想チェーン・同期RPC、起動表示。新しい世代への切替後に旧応答の適用を禁止 | N191〜196、N208、N216、N221、N229〜230 |
| 0020 | 1、30 | audit_with_adoptionとgc2-sync比較。信頼起点の独立採択と発効条件、隔離と公開を区別 | N02〜03、N24、N64〜65、R81 |

## 長期容量

- 受理リンクの短縮、本文の可逆圧縮、差分と共有ページの再利用は既存形式で継続。本文が先に保存され、後の索引追加が走査位置の手前に入る場合がある。最初のページより前のDBシーケンスを控え、完了後は既存のアイドル間隔を経て変更分がある場合に再走査する。シーケンスは走査契機に限る。新規書込みで進行中のカーソルを先頭に戻さない。無関係なDB書込みでも次の走査が発生し得る。
- 圧縮時の予約、比較、書込みに失敗したページは進めず、retainedBodyStorageとacceptedLinkStorageのscanCompleteをfalseにして原因を返す。再起動では既存行から検査し直す。各回の論理削減量とSST、WAL、圧縮待ち、実空きは区別する。Archivalでこの圧縮走査は実施しない。
- 採択点からの再検証用ヘッダ・受理リンク・必要な本文、差分の親、存続資産、未決事件と債務、独立journalは時間又は所有者の増加に応じて残る。保持終端、他所有者、pin、読取中、未完書込、reorg・IBDの再生下限を全て満たす前に解放しない。期限経過だけで必要資料を削除しない。予約を超える応答や全取り外しは未完成のまま配信しない。容量上限到達時は新規処理を保留し、未決原本を維持する。
- 将来の採択点、公開時の運用値、長期必要量と実測速度はこの差分で決定していない。物理回収の安全な上限は採択済みの再生境界まで。復元用の一時領域には新旧両世代、照合・展開とWALを含める。

## 作業範囲・確認と引継ぎ

実装コミットで新規追加したRustは [carrier.rs](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/carrier.rs)。共有箇所はConsensusApi、ConsensusError、UtxoInquirerError、ibd_checkpoint、Consensus本体、Factoryとdaemon、履歴reader・役務と市場の復元、IBD・ヘッダ供給、RPC service・converter、CLIのpalw_status。マージ時は `git diff --name-status 79663c7f69 733ca7ba7b` で44ファイル全てを照合する。特にUtxoInquirerErrorの追加variant、起動進捗、CLIの応答表示を利用側の並行差分と突き合わせる。既存のwire列挙値と成功応答の意味を変更しない。

静的確認はRustの構文読取、関数・属性・package・呼出元と差分の照合。N197〜230を追加、N01〜196とR01〜81を継承。参照 [実証手順](t13-gc2-pruned-recovery.md#recovery48)。型検査、回帰実行、旧バイナリの拒否、実DB移行、複数GC周期の一致・性能、実資産での確認、独立監査、公開の合否は未判定。ソースの接続確認から実測合格を推定しない。ビルド・実証担当は対象版を固定し、失敗した要件と再開条件を記録する。

## Agent Graph利用記録

GPT-6.3 Astra。各担当が公開可能な合成入力を確認し、事前表示のSHA256と送信時の値を照合。実装はxhigh、レビューと試験設計はhigh。推論は出力の内数。受領した提案を手元で選別し、回答の自動実行や独立監査の代替はしていない。

| 担当・工程 | 入力SHA256 | 入力 / 出力 / うち推論 | 結果・判断 |
|---|---|---|---|
| 主担当 review | 90b4e597ded472eb9ad3dcf7dbbc2f1c797a0f7ff2f7a8e0fbf9c0b2cf49a17e | 249 / 1146 / 193 | 完了。受理読取失敗の後にも世代を再確認し、安定時の再走査は省く |
| 主担当 tests | ab683739ef7cd893a717a2dd587c9707a3280e4839c7f48d903436af877f0ef1 | 160 / 13526 / 3534 | 完了。遅延索引と走査中の追記、再確認間隔を採用。新規の永続形式は追加せず |
| 起動・IBD implement | 2d09bd01814f95c5d34ff6293a6fa57d2d7feaa3bc806c7f2fb83bb2be588a8f | 257 / 17537 / 12089 | 完了。世代検査と再開理由を採用。破損mirrorだけで全取得を打ち切る案は不採用 |
| 履歴 review | 3c7d7b33f86ada7337e14571f5b3f52d652d44ccc3b5611d89105a09439d9ee5 | 158 / 3035 / 178 | 完了。代替取得元と予約不足、公開前の再照合を採用 |
| 旧契約 review | ba4bc63a8c3fed2dde2497de0862446c0d0398d3457f47fa3fee53525cdbb410 | 188 / 2680 / 409 | 完了。共有EXECとnative欠損の回帰を採用 |
| 保持下限 review | 3c7986bf58502b2c13cc0328c793382c7adedfab282d02e7c600e4583d727ac0 | 190 / 997 / 303 | 完了。採択点の親差分、同DAA、別枝と再開単位を確認 |
| 管理DB review | b5c191106285fde28c431549760869f8b32480c447a124be3861e62a43ba6f0a | 149 / 6058 / 464 | 完了。共有ハンドルの排他、古いcache、削除競合への対応を採用 |

起動・IBD担当は子エージェントの利用上限到達後に主担当が残りのdaemon・Factory診断と読取経路を引き取った。上表は回答の完了を記録し、各回帰の合否は含めない。
