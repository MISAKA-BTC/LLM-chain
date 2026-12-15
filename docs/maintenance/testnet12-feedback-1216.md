# Testnet-12 と Devnet の検証記録　2026-12-16 JST

**Fence 保留。公開版での解消確認は0件。** 公開版は testnet12-palw-24618、1.1.0、2b67d21d62e08d232139eed1afa4c9e1469e9e29。VPS 4台・443ブロック・12項目一致は監査側の報告。新成果物での再検証、24時間・7日間の連続運転は未完了。

## 受領と確認

- 監査原本は seat5 の /root/t12-public-audit/TESTNET12_DEVNET_FIXES.md。06:13 JST 版 SHA-256 a9f4a1d1a8e3e342da025716843674a11bf2db3ea4ca5410c0d7acaeedd7d32b。06:16の引継ぎ更新も確認。累計24件。旧coverage 62件の収載元39件が選択枝外。収載元だけで行を落とさず、同一Claimの重複も認めない。旧Final 6件はNotCertified、不払いをSlashとみなさない。既存の履歴走査・逆順照合は実reorgに含めない。
- 監査取込 fe83b6b5ca3fa90655bbad4d196932f1716191e1、独立レビュー後の変更 10971996dd1ebc2dd1079a5074977574c57c3b94。各回 scripts/ops/testnet12_audit_intake.py の --host と --store で3文書を読取り、転送前後のダイジェストを照合。ディレクトリはcheckout外の専用領域。pendingReviewの古い順に本文・changes.diffと担当表を照合し、記録後に --store と --acknowledge INDEX_SHA256 で確認。取得、確認、修正合格を別々に記録。消失IDは未解決のまま保つ。ハッシュ不一致、欠落、ロック競合は記録を進めず再取得する。
- Devnet側の共通起点は 4c762ba94a0dbd21fe840a433d6cdd995e6f4023。codex/t12-feedback-1216 で共通実装を管理。プロファイル差は起動条件と試験データに限定。掲載した過去の試験結果は現候補の合格に算入しない。
- 証跡の基点 E は Mac の palw-testnet-work/devnet-audit-573fed011-1214/feedback-1216、B は同階層の pq-t12/feedback-sdk-1216。DB・署名・鍵・アドレス一覧・監査生データはコミットしない。

## 優先度と通常経路

[全体の依存関係](../devnet/testnet12-cycle-dependencies.md) と [受付・復元契約](../devnet/testnet12-lifecycle-contracts.md) を使用。判断基準は [PRINCIPLES](../PRINCIPLES.md)、現行RFC・ADR 0001〜0020、元Claimの受付条件。仕様変更なし。

|優先|入力・入口と処理|失敗時・復元後の確認|今回の判定|
|---|---|---|---|
|重大 020|選択親のMAD2初回登録、委員・投票・モデル採択から採掘認可へ|未登録の期限切れを検知。正規の発効条件・登録と停止までを同じ系列で確認|回復承認・発効未確認。期限を変更しない|
|重大 001・高 021|Pruned／Archivalの初回同期、ページ予約、停止・同DB再開|同じ選択親、DAA、根、履歴本体、未決資料、終了コードを検査|下記の旧版隔離コピーのみ。候補の空DB・中断復旧は未了|
|高 002・005|採掘認可をJob前と提出前に検査。保存枠予約と整理を継続|未認可で新規推論0、既存役務維持。冷起動から整理点の前進・Court原期限と報酬を照合|実運転未確認|
|高 022・024／中 023|同じノードの担保予約と成熟入力、見積・未署名生成、署名前と送信前の再照合|取得失敗・再接続・再編時は再照合。送信と確定は区別|下表。配布物未更新|
|周期|EXEC→推論→Original→Panel→G14 Final→自然受賞・拘束・次Job|同一Minerの単調時計と元契約。複数Claim、4台の同一Final、原期限と次Jobを照合|600秒未達。強制選出・独立finality・検証省略なし|

## この回の修正と検証

|ID|修正commit・profile|原因と差分|試験と未解決事項|
|---|---|---|---|
|T12-IBD-001 / T12-STOP-021|5de63c8217c468a2bc2fdb9ea4c0afd7f626cf4b、隔離Archivalドリル|再起動時の先端一致だけでは本体欠落を見逃す。genesis・親・先端で順序付きTxID、完全hash、Merkle root、EVM payloadを照合|E/peer-01.log 5件 exit 0。実ノードは下記。公開版の異常終了原因を確定していない|
|周期判定|ceb7d4920a7f513e47b570ef752ee9d0095eda47、隔離8台の停止記録|判定時の異なるEXEC・Final識別子および元ログの照合不足。停止済みログから再検査|E/session-before.log exit 1で誤合格4種、変更後 E/session-after.log exit 0で47件。実運転合格とは別|
|T12-SDK-024|35357e833f7d8e6e29f1e5fe53ac9d7eb2ad77be、23f240d4493f7c93e3250fe617a9852f13fb1633、4a7531f043a68bf643dd03a7981953cf939ada17、試験 ad7ef88da352ff1626c86cad6fa27871f3f6cc99|r3で非64bitのgenesis構築がpanic。Mass・PQの共通設定だけ取得。別件として候補E0382はArcの所有権移動を修正し照合を維持|E/offline.json・web-kaspa.json・web-kaspa-core.json はcontrol 4成功、対象12失敗。ブラウザ実動は未確認|
|T12-WALLET-022|f10de14d3c6ba8ac918a76511b29ea71f272b0dd、a493a6788cb56ec8988f289c7b13f9a92d25223f、cc63f9be0353aeedb9552373de051bed6f4b0356|担保・予約と使用可能残高の混同。ページングも選択と同じフィルタを適用。送信済み入力と予約の二重控除、未確定釣銭の算入を防止|86出力のうち通常73・担保13。接続中の通知と実画面は未確認|
|T12-RPC-023|3424ed56099034a52a54bb47fdbbd013e4f22f72、classless wallet RPC|追記型集合が既消費の予約を全件返す。提出成功した単一入力の釣銭だけを接続し、同じsink・DAA・仮想親で現存を確認した末端の祖先のみ応答から除く。競合・不明・失敗・64超で保守的に保持|E/reserved-audit.json と fees-v2.txt。合意担保・署名予約は変更しない。内部保持の成長、再起動後の直近16件を超える履歴、同DB再編、RSSは未解決|

### 固定版と性能

573fed01174f9b3a802defc94e383bcf26645829 の実行ファイル SHA-256 5d13fb5c3509c862c9e581306f16203f39374cd6cd4cdf6a5437394b8352a06b を使用。停止済みArchival受信DBの隔離コピー1台で2回起動・停止。E/archive-01.log exit 0、E/archive-ohwmhf8t/result.json。DAA 2120 / Blue 4251、履歴標本3点、ROLE 6件が一致。起動から検査・停止まで57.74181秒、57.60747秒。同一版の反復で性能改善とは判定しない。

E/cycle-01.json は加速時計の隔離会期。EXEC Blue 2962・3642に到達。初回Original 2995はFinal markerなし、次回3683はFinal DAA 1863。受賞0/2。実推論開始間隔617.038304秒、超過17.038304秒。EXECログ間614.429秒、ログから開始まで18.758955秒と21.491914秒、時計差0.123655秒。後者のPanel適格テンプレートまで2.517秒は再実行開始時刻を示さない。親状態再導出2行以上の508区間で564.452秒を占めるが因果は未確定。速度変更は未採用。

E/drills-01.log は関連141件、E/ops-01.log は監査取込・Fence診断等49件、いずれもexit 0。上記部分回帰との重複あり。候補ビルドはMacの同一ロックで直列化。Linux監査ノードは読取のみ。旧private54の使用終了バイナリ2点はgzip化し復元SHAを確認。B/batch-01.log は監視下限到達でexit 1。B/recover.log で中断オブジェクトと変更済み旧coreの再生成可能な中間物を個別に確認・整理。実空き25,184,026,624→27,626,536,960 B。運転下限24,719,239,750 Bを維持。

## 他のIDと前回からの引継ぎ

[前回の担当表・試験名・対象環境・結果](testnet12-independent-audit.md) を参照。各行は前回の関連commitの一つで、今回の成果物や回帰ではない。全行とも今回の配布物SHA、公開後のexit codeは未取得、既存契約と発効条件は維持。001と021は上の追加試験も参照。

|ID|前回参照|次に照合するもの|
|---|---|---|
| T12-IBD-001 | ba3649c82fe545c6c3c32c1aaa66f523a52476bc | 旧peer混在、空DB・差分後の候補検証、切断再接続、Pruned・Archival |
| T12-MINER-002 | 0eb5e145f52f2a0b4592e61242d8b87bfcfbc847 | 既存役務の搬送、認可前後の通常worker |
| T12-OBS-003 | e6921b1ffd120e8f040fb3358928d4fe341dfabd | 複数peerでの遅延・欠測の原因特定 |
| T12-EVM-004 | 416e4184bc9d257dfa9b44439712cd94d956ba9c | old DBの番号・hashとRPC照合 |
| T12-PRUNE-005 | 8bf5838a7f7fcffbc735dfd57a1f4a1b90d66fb7 | 公開規模の冷起動で予約不足。解消未確認 |
| T12-OBS-006 | c39c3a2f4ce1534d4c7b118661d2e854d8d6ba60 | 競合中のp99、RPCとの因果は未確定 |
| T12-STUDIO-007 | 062a2394d691db546b0433441bec17be24dbb7a6 | 再梱包したdebの起動と再起動 |
| T12-RET-008 | bf20a304a523380bb0710eae34cdbf0a47efaad4 | 低空き競合と連続2 Jobの実測 |
| T12-RPC-009 | 3a1f57db4b0ca600a76ec6ec656a6252e21bb91b | 公開旧Claimの表示 |
| T12-OPS-010 | 0cac27646390b7aa653501febb1737f31d62e629 | 適格者の実受領、会計・決済再開 |
| T12-RPC-011 | 変更なし | 未提供の2照会を同期完了の根拠にしない |
| T12-OBS-012 | 35af471b1dcc09a712fa235ede062b1c68e8f811 | 選択親変更時のログ |
| T12-CLI-013 | ac061e417b5a73284abd8f55f15d2aa0182fa9f2 | 配布版への反映 |
| T12-RPC-014 | 91720cf1f671ceabdd881ca54ff91b309401ac55 | 実行環境別の表示 |
| T12-RPC-015 | e8e9d383d1461822721106c3ab0ade74aa888052 | 公開28件の再取得 |
| T12-WALLET-016 | 8c008226025de3d9b857a3b21a950a0c00792892 | 再配布SDKの実画面 |
| T12-OBS-017 | 91243954170c52e0b037a40a72c3eae756796240 | 実DBの走査負荷、監視画面 |
| T12-UI-018 | c7346ef326d2028c2c8018c5248bfdd64143dc5e | 新RPCと実配信画面 |
| T12-REPLAY-019 | 29ba1470334de5be55a5c62dfc35b2094ed60e22 | 提出者原本・配布版での照合 |
| T12-MAD-020 | b2020325f22b599cd6ea82610347266939ad77e2 | 実親・旧履歴、表示、正規登録と投票 |
| T12-STOP-021 | 9dbe33b248c968ab4810c83b17919a9100617c26 | IBD負荷時の異常終了原因と実動再確認 |

## リリース判定と復旧

独立レビュー後、同一ソース・ツリー・Cargo.lock・toolchain・features・埋込commit・成果物SHAを照合。未解決の入力保護、再編・旧DB互換、通信、署名条件、実ノード差、連続運転と性能の判定を残す。未検証差分を含む版はFenceしない。合格版のログと成果物を読み取り専用で別保存し、以後は新しい候補番号を使用。

現時点で公開環境を変更していない。復旧先は現行公開2b67d21d62e08d232139eed1afa4c9e1469e9e29 と対応する更新直前の検証済みDB世代。公開前に配布ダイジェスト・同世代のDBとjournalを確定し、[DB移行手順](../devnet/testnet12-linux-db-migration.md) の隔離復帰試験を通す。異常時は展開を停止、該当ログとDBを保全し既存承認手順で復帰。互換未確認DBを旧版で直接開かない。4台で同一選択親、状態根、会計、未決義務、通信を確認する。公開・署名・資金操作・QF1解除は別途承認。公開後の結果は同じIDで再収集する。

## 06:22版の追加標本と次の候補

監査指示 SHA-256 66eaf86d91cd785479f8d9f957adecae879d7c402b7634299623403813df3e91、累計24件。T12-OBS-012 の追加事例。3984618c2a000ea7f859302ec0642be0a9d33bc8 の scripts/ops/testnet12_audit_fixtures.py で5入力をSHA照合し、E/fixtures-01.log の exit 0 を確認。4台とも DAA 18287、round 106件、同じ3収載元。069b2ac821235f1… の受理元一覧は1行。旧62件の収載元内訳は親23・Blue 38・Red 1。13f264d7… のRedと旧報酬行が共存する理由は調査中。収載色を受理・報酬の資格判定に使わない。実DBでの同期、巻戻しと再適用、入力消費・残高・手数料・予約各1回分、根は未確認。E/ops-02.log は51件成功、旧49件を含む。E/fees-03.txt は独立に分類した3終端と4未知を含み、SHA-256 bc768697c92f459bc1f232e951e7d1dda74c75fe0908a66e9e7f0b96aabbfda1。

### T12-WALLET-022 の独立レビューからの追加修正

- 5224c42a0a6fca6fd442fa483b2c93ca81a241d9 は切断後の同期状態照会でRPC不在時に停止し得る問題を修正。照会の停止を優先して監視ごとに終了応答を分離。
- 8200f5be170cf8ef803e1e01c5c42976562fce62 は接続中のネットワーク変更を拒否。送信後の再接続で旧応答が新しい予約を消す経路、同一入力の重複予約、切断後の古い通知、DAAの世代混入を修正。明示拒否と結果不明を区別し、後者で入力を再利用しない。c92d6fc460596e075efaa09e200116d90771279c で同期状態の公開とRPC差替を直列化。
- 統合試験用ソース c92d6fc460596e075efaa09e200116d90771279c、tree 7f84b5ec7533d0de38c573d0f7ffad5f2372fae8。先行のcc63f9be0でのWASM試験はこの版に振り替えない。未検証事項は未応答RPC中の停止、同ネットワーク再接続での全件再取得、通知・実送信結果・再編の整合性、実UI。T12-SDK-024 の再現ケース記録は 7935b941487c68687dca18ea4f2890e9ccf89e07 で補助API呼出前を識別。

B/archive-tests.log は終了した55e29f0c2の旧テスト実行ファイル5点。専用ロック、試験終了、使用状況、復元SHAを確認してB/retired-tests-55e29f0c2にgzip保管。実空き26,541,342,720→27,239,645,184 B。必要な場合は別ディレクトリに展開してログのSHA・modeを確認する。旧版の配布用バイナリやDBに変更なし。

## SDK-024 の再現と第2候補

先行版 cc63f9be0353aeedb9552373de051bed6f4b0356 のWASM再試験。B/results.jsonl の第1回は空き保護で終了1、第2回は終了0、1106.080秒。B/batch-02.log、B/cc63f9be0/verification-01.json にビルドと個別試行結果を保存。Rust 1.93.0、wasm32-unknown-unknown、release、wasm32-sdk / wasm32-core、Node v25.8.2。WebはNodeでESモジュールを読み込んだ。実ブラウザは未確認。

| 配布形態 | ローカル生成したWASMのSHA-256 | 元の100万sompi | 別の1億sompi |
|---|---|---|---|
| Node.js SDK | 8a8af300090bd6cea3d424f28062a2d81b556f23338472b6834d57b9e0b21f10 | 6拒否 | 6成功 |
| Web SDK | b13cf48eaedb485449df45f5b43b7bb84c027cb435bb75324bba5652eb542fde | 3拒否 | 3成功 |
| Web Core | 343ea16ff3cd88fb0b33b0d28f65a79b7ed1778923fc73b5223f2992ba7ec346 | 3拒否 | 3成功 |

- 入力 B/overlap.json SHA-256 f223429ca916984669ccd95af5a00882759e391fc3effeaa7056189233761ae0。旧ドライバーは計測値0.76593までBigInt化し、SDK到達前に失敗。1632587f848a0426ff9702309267ad6e790a92e2 で整数の字句だけを変換し、元額と正例を分離。使用したドライバーのSHA-256は31e6f1a038381dad8e2e6f7bff989b6a470542216b884ddcbd7ba01640f52ae9。
- 配布版では見積・作成・生成の計12件が異常終了。先行版ではアドレス対照4件成功、初回panicは0、元の12件は全て Storage mass exceeds maximum で拒否。69バイトのPQスクリプトはplurality 2。支払出力項だけで 10^12 × 4 / 1,000,000 = 4,000,000、標準上限は100,000。実際のmassは入力等を併せて評価する。上限緩和は行わない。別の対照額では同じ項が40,000で、B/positive-02.log の12件が成功。元試行の生成成功には数えない。署名・送信なし。所要時間はNode起動込みであり性能改善の判定対象外。
- B/retry-01.log で拒否後の同じGeneratorの再度のnextがunreachable。取り出し済みのstageを再取得していた。232c0f7a36ea5eee3bd014665d9d14bc6e71351f で失敗後の再生成・部分見積を禁止し、iterator/streamのエラーを1回に限定。診断用calculateStorageMassでも小数の丸め、BigInt入力でのtrapを確認。09429d164c8352fdff6479cd2f7bd06153318495 で安全な正整数配列のみ扱い、値のみの診断の制約を明示。独立静的レビュー後に配列自体の型検査を追加。
- 次の試験版 09429d164c8352fdff6479cd2f7bd06153318495、tree af9ebebcbe886a3e3d3cfe17051620f4a055d50a。Walletの接続世代、SDK拒否後の再呼出、6口座のnativeとのID・手数料・mass・釣銭・入出力比較はこの版で別途判定。

## 06:34版の追跡

指示書 SHA-256 6537abbe5838733584d0925b4d978cd7d047a0726833b9361951add9466091fc、累計24件。E/recovery22/sha256 で6ファイルの取得前後と保存内容を照合。公開node0では監視4ジョブ凍結310.955513秒、watch観測間隔358.172766秒、meter間隔357.641924秒。自動復帰を確認した監査記録あり。欠測を維持し、連続合格を付けない。

- 優先度高 MINER-002・PRUNE-005。3cf20940… は資料封印まで437秒、保存すると予約分を消費するため拒否。開始前の見積・推論中の一時DB増加・保存直前の実空き不足・提出抑止・予約解放・既存資料と原期限・空き回復後の次Jobを隔離再現する。整理延期が直接原因かは未確定。
- OBS-012。選択先でRedの7ab44e87…と保存拒否を分離。公開ログに評価先hashがなく、別時点の分類と同一評価とは断定できない。仕事受理・元coinbase受理・留保・成熟・支払を個別に照合する。Red一律除外なし。

## 06:40版の受領と回帰の追加

指示書 SHA-256 12e7d1ddb42b21aa00e3a51b1758a0ec31b891a5d368902c03f8558aaf848e89。24件、IDの増減なし。

- OBS-012、b39a8c5ac。E/ops-04.log 回帰53件成功、E/fixtures-03.log で固定した原本6点を照合、E/fees-05.txt は旧763行とバイト一致。旧62件のうち収載元coinbase受理23件。旧Red 13f264d7… はDAA 18205→18207→18381（Final記録）、元coinbase未受理。仕事受理の独立再実行なし。留保純額18,852,985,889,712 sompi と coverage.amount 計16,967,687,300,778 sompi を別集計。差額から成熟や支払を推定しない。
- PRUNE-005・MINER-002、d64b735063d5c1549f58a55a0cb501b9e1cc6679。共有予算下で一時DB予約後・作成前に実空きを再照合。古い走査に残る旧世代を現在の予約に充当せず、照会前後の大きい必要量を適用。再確認中の予約増、他のIbdSpill予約、採掘中の予約、1 B不足、境界、計測不能と回復を回帰に追加。予算なしの経路は従来通り。静的レビュー後、Rust実行待ち。既存の整形差3箇所は未変更。
- 優先度高 IBD-001・PRUNE-005。E/transport23/sha256 の4ファイルを取得前後に照合。4台とも上限3 GiB、DAA 14269への更新後もnode0 4件とseat7 7件の切断。要求3,139,155,873 B、利用可能2,129,899,150 B。仮に符号化作業枠なら (encoded_len + 65536) × 3 から入力1,046,319,755 B相当、同じ余力の最大709,900,847 B。固定余力8組の境界計算を原本と照合。送信実績ではない。relay95の延期1,670件、開始0件、末尾52標本の転送計上2,343,480,007 B。保持元・送信段階・最終返却まで追跡する。一定値だけでは漏れ未確定。実データ・新旧peer・切断再開・履歴更新・空DBからの同期完了は未実証。

## 06:47版　旧EXEC・会計と統合版

監査 SHA-256 cc5ba67d07579c147aef56b5f469b18774aa60de7b844220bbc7b12d66f4ee25。累計24件。E/exec24 に取得前後のSHAを照合した公開観測資料を保存。SSH接続が一度タイムアウトしたため再取得した。

- cbc51e20a8580c37e3255e8dd9e2bb33549c2ca0 の --exec24 で4資料を固定。E/ops-05.log 回帰54件と E/fixtures-04.log の併用試験が成功。既存の手数料入力もバイト一致。PXR1は235＋216件が5つのマージ先に重複なく所属。各集合1鍵はこの資料に限った観測。DAA 30546・30547の各2位置は選択hash別に累積とrootを保存。DAA 30602の4台共通観測とは別。現行の選択枝からのundo/redo、IBDからの同位置の再取得は未実証。
- 別途 E/exec24/headers.sha256（ファイル自身のSHA-256 f21db9166ca6822b164095cb3114b249ece37b0d10f0f31ddf964b6f8ad1cf9b）で原本456件を照合。独立検査 E/exec24/verify-public.py の SHA-256 9ffd14c7b2e2a06ed98f11da5e2db39d72ee9f864ab6ef774c7144b1a58694c1。第1回は空commitmentの長さを余分に加えてマージ先のhash不一致で終了1。既存ヘッダー規則に合わせて省略し第2回成功。独立レビュー後、記録された鍵digestと実鍵も照合した第3回 E/exec24/verify-public-03.log は終了0、OpenSSL 3.6.3、署名ループ10.013秒。5つのマージ先とEXEC 451件の完全hashを再計算。round・permit・bond・保存時点の登録鍵、pre-PoW hashとメッセージを照合しML-DSA-87署名451件を確認。別用途・round変更の負例902件は拒否。報告されたround集合とgenuine Redに重複なし。選択親ごとの履歴再生・当時の有効性・実際の分類や支払を証明するものではない。

### 固定版の時間内訳

64f20f39e2fced19f1f730bbe8605598591e8619 の停止済み会期再読取り。E/cycle-tests-03.log 13件成功、E/cycle-02.json は追加集計以外が旧結果と一致。ホスト単調時計617.038304秒。UTCの先頭6.593117秒と末尾1.800401秒を除く61標本で608.768441秒、Blue 2987→3663、DAA 1490→1826、8ノード合計RSS差+764,313,600 B。前半30区間は304.329084秒でBlue +344、後半は304.439357秒で+332。加速時計は両者とも+29,972,500 ms。標本間の枝変更・CPU・I/Oの寄与は不明。600秒未達であり性能変更は未採用。

### 統合版の試験順

- B/batch-02.log のcc63f9be0 Walletは通常56成功・1件対象外、その1件を実データ指定で別実行し成功。比較用exampleは Address に FromStr がなくE0277、バッチ終了1。924242607f1ee35a6bc749c8a383c3b9a61a803e で既存 TryFrom<&str> を使用。B/retire4c.log に4c762ba94の失敗したWASMビルド由来の旧中間物2個を記録。ロック・利用状況と代替物を検査して整理、実空き25,930,174,464→26,778,136,576 B。
- 560b11301440be08050d0ee0e63aa484c908d358 転送のdebugログを追加。プロセス内の匿名IDで保持・符号化、全体・接続、未符号化破棄・Tonicへの移動・最終解放を追跡。キュー満杯・切断・取消を破棄ログだけで区別しない。debug時のログ量と費用は未測定。トレースに送信内容や接続先は記録しない。
- c859bcf98cd8290cbc3da187ca17d317f54611f6、tree fe12428ccfb8fc386aac21789e46dd80875e2ec9。先の09429d164単体のビルド予定を修正統合版に集約。IBD分割応答で取得後と送信直前に原期限を検査。旧peer単発経路不変。保留中の取得自体が返らない場合の解放と実切断は未検証。IBDのセッション期限と実推論間隔の目標は独立。B/batch-03.log でWallet→WASM→資源回帰を直列化。ノード回帰は空きと重複の再確認後に同版を使用する。

## 06:54版　同じDAAにおける配賦とWallet回帰

監査 SHA-256 6c2597d5183d26d5a9520f5456cc9a26a2e2e94ad0bc85e96af2eb7c9caaace9、累計24件。E/epoch25/sha256、headers.sha256 の固定観測を使用。

- 93ed00d0c77bf60ac2306ace587f89b7dbe4d345 の scripts/ops/testnet12_epoch_observations.py で E/epoch25 と E/exec24/source.gz を照合。E/ops-07.log は57件成功。E/epoch25/result-02.json では2台の境界報告が一致。DAA 29919→29920→29920→29921で、予算ヘッダーの世代は15→16→16→16、開始DAAは29200→29920→29920→29920、総重み0。累計は320,084,650,080 sompi × (1440, 1, 2, 3)。これら4地点は予算digestを再計算、子のstate rootは報告値。4～1126回目は未照合。
- 後続1127～1366回目の240位置は親の状態preimageと子ヘッダーのroot・予算digestを再計算して一致。隣接同DAAは120組。4台のパスは一致し、個々のRPC観測があるのは和集合81位置、共通1位置。自己補助金0のHeartbeatのみで、45ブロックの46出力計36,788,515 sompi。配賦未発行累計と実決済を混同しない。
- 07d00290c8c5f19b232f4119702b3ae504ed079c は合成資本とブロックで4位置・3段のundo/redo・同DAAの先行差分省略拒否を試す回帰。隔離実台帳のreorgやIBDの代替にしない。静的レビュー済、実行待ち。c859bcf98からの変更はテスト・文書・Pythonのみ。
- c859bcf98 の B/batch-03.log のnativeは終了0、614.500秒（コンパイルを含む）。Wallet通常65件成功・1件別枠。実観測の別枠も1件成功。比較用example SHA-256 4f2da923e6f7a963057848c5482b7e0cc741e3e57b4a9be645d05ce790e3b52c。100万sompiの6口座は標準上限100,000に対し実測4,000,000が5口座、4,000,001が1口座。1億sompiの未署名比較用6口座の結果は B/c859bcf98-native.json。WASM比較とノード回帰は別に判定。

## 06:59版　通常手数料の端数とSDKの再試験条件

指示書 SHA-256 84b496008f611f3ffcf304ca0875ab8d78bfaacabedaa9d48634c0b3c02480fa。累計24件。公開版の丸め結果は一致。署名、手数料規則、発行条件の変更なし。

- E/accounting26 の入力、blocks.sha256（SHA-256 b7035fb35277fc8a2be02ce2ebc4780915cd5eb2fb0f05beab7eb66e5123d83f）、verify-fees.py、result-01.json。初回のSSH接続タイムアウト後に再取得。91ブロックの保存資料から54件の手数料入力と収載元を突合。45件の合流先における46出力が金額・宛先とも一致。通常手数料計40,876,110 sompi、Worker 36,788,515、Validatorプール4,087,595。Validatorへの個別支払は未確認。DAA 30559の2収載元を合算して丸めるとWorkerが1 sompi不足、30520・30572・30585・30598の同一収載元で取引別に丸めると各1 sompi過大。
- 6e41e826b65a966d5e586101648f5e6c3892c259、tree 535b1bc9851f10bdfc835bd52fc90ff99a94e384。合成した両枝で通常coinbase出力とpool、UTXO差分の往復・二重適用拒否を確認する試験。実DAG・元取引の再受理は別。ノード回帰は追加2テストを含むこの版で行う。c859bcf98とのRust差分はテスト専用2ファイル。既存ビルドの本体ソースを更新しない。
- fc9162542、Node 24以降で node wasm/tests/t12-unsigned-batch.mjs B/overlap.json B/c859bcf98-native.json B/対象版 を実行。Bは実パスに置き換える。3組のJS・WASMを読み、独立した35プロセスで元入力、別額、アドレス対照、native照合・再呼出・不正入力拒否を確認。元の拒否はAPI呼出の明示的な失敗だけを合格にする。生成成功数には含めない。入力・ドライバー・全成果物の実行前後のSHAを照合。先行版と新規の比較用JSONによる負例 B/cc63f9be0/cross-negative-02.json は終了1。過大mass拒否12、正例成功12だが再呼出を含む3種の検査が失敗したので、総合結果を不合格とした。

## 07:03、07:11版と07:17時点の照合

- E/inbox/audit-24dni4p8 の指示書SHA-256 65c91341c10faf1a872f1796fa1b1b0ad446e89a0f407210da594435dc40466f。validator27 の先頭通過59件を E/validator27/reconcile.py で照合、追加出力0。旧33件の手数料計43,236,679と現行のvalidator枠4,087,595 sompiは受取額を表さない。DAA30609で未到来の32区間あり。E/validator27/result-01.json。旧権利を含む品質台帳の再生は未実施。
- c9ff7013a と整形 fdd58e713 は30484→30485、同DAA、30487、飛越しの回帰。使用した旧100、新700の金額・参加率は合成。Borshの再読と実DB再起動を分ける。0f25b7e4018f087181f07518e3bc8013b2eeb0a3 ではExplorerの投票終了、native移行、DNS個別判定欠落、reserve既知0を分離。同DAA別hashによる推定を排除。独立レビュー指摘を再確認、node --check と native-settlement.cjs は終了0（E/scan-01.log）。旧枝フィードと複数出力表示は次差分。
- E/inbox/audit-781ymff6 の指示書SHA-256 b3ed7fbf512cf6bd282da947057a8835d9998f1891a5dddac026055d2f0c6c6a。累計24件。E/gaps28/sha256 と4資料を固定。15時間の通常監視欠測8件は更新0の整理中と時刻が重なる。9回の走査開始からGHOSTDAG更新ログまで28.498〜108.854秒。個別に確認できた状態照会失敗はseat5の6,122.393、6,033.631 ms。通常監視の失敗メソッドと因果は未確定。IBDの送信予約拒否はrelay95 802、node0 915、seat7 953、seat5 0。再試行を含み得る。予約量はwire長と区別。
- f96795704 は走査・DB書込の時間を解放後に記録、getPalwNodeStatusは1秒以上の完了時だけDEBUGで状態読取の区間を記録。import_usは起動待ち・配車・メタデータ読取を含む。キャンセル時は呼出側で追跡する。a5e321fa473e33b1935dc902d1152ad02433edb8 は論理枠拒否2件と全体枠拒否1,732件の先頭・末尾を試験専用の予算で再現。要求7,491,124,906 Bを実割当せず、拒否前後の予約と解放後の再試行を検査。両差分は独立静的レビュー済み。ソースtree bbf6b3be7c9ed885490adae3757248e0e4abe214 は試験用。ノード回帰、再起動、同時観測、選択状態の実機比較は保留。

### SDK-024のローカル判定

c859bcf98cd8290cbc3da187ca17d317f54611f6 のB/results.jsonlでnative 614.500秒、WASM 1086.800秒、いずれも終了0。Wallet 65件と通常除外の実データ1件を別実行して成功。Node 25.8.2、fc9162542 の35プロセス、B/c859bcf98/verification-01.json は終了0。アドレス8、元金額1,000,000 sompiのMass拒否12（作成成功0）、対照100,000,000 sompi成功12、6口座73出力の比較・再呼出3。Rust参照と未署名取引のID・手数料・Mass・釣銭・入出力額が一致。署名・送信なし。検査前後のJS/WASMは同一。Web 2種のこの測定はNode ESM。ブラウザと配布後の判定は別。速さの改善は主張しない。

|B/c859bcf98 のWASM|SHA-256|
|---|---|
|nodejs-sdk|9782f9240e288cb9c02828aa246b7aa4d87c4041045d19e79fde2718197f0356|
|web-sdk|bf0d62189693d1b94b682491187ef388643dbd32514f37b98ad29fcf23f11d97|
|web-core|5750749a69c7b2ec1a0d649c0046b8e6c59ad5f0ff25e1b6d5186ef395acea04|

## 07:16、07:21版と07:28時点の照合

- E/inbox/audit-7a3lx55o 指示書SHA-256 437169e15df1ff93cd92cace15b7b53555269c1ba585e07b812fa9ac6292dd7f。E/wire29/sha256 で3資料固定。拒否がcodec予約で保持量≧符号長と仮定した場合に限り、node0、seat7は合計下限で3 GiB超。relay95では説明不足。30bf1c40d は保持量予約前の拒否でも同じ送信番号でサイズを記録、成功時は予約判定が使用したロック内の余力を解放後に記録。757f89d51 は同じ番号でレベル件数・ヘッダー形式・ID符号幅のみを追加し、ID値・本体を記録しない。送信試行件数と実受信を分ける。ID 0/1/127/128/16384/2097152/u32最大、PALW有46・無45、計363,262 Bの合成入力。親なしのため親の圧縮差は未検証。合意判定、総量制約、再接続時の先頭からの読直しは維持。
- c859bcf98 の資源回帰38、transport_budget 10件成功、終了0（B/batch-03.log、237.044秒）。これは 30bf1c40d より前の結果。追加の計測差分は別試験が必要。ecb8f6c77 の scripts/drills/testnet12_prune_timing.py は分離した6接続で同時に各RPCを計時。接続と呼出しそれぞれ6秒上限。getPalwClassEconomics が非合意のローカル経済台帳を更新し得るため、隔離コピーに限定。応答完了と同期、役務成立を分ける。importSessionAvailable欠落・型不正の誤受理を独立レビューで修正し、E/timing-02.log 6件成功。
- E/inbox/audit-vairujqr 指示書SHA-256 238a3206e1a8bfb817df93c1cce0539a05b9728ad4dbdcd867d35e3466c16f65。累計24件。E/stop30/sha256 に正常対照と負荷比較を固定。正常対照2回目は表示0.512625秒、親終了確認0.573516秒で間にblock-pool 1本。停止表示・標本は完了や異常の根拠にしない。d9a8eaaf6 は隔離子に限定して親の停止要求、wait、timeout、強制終了、signal、残留、再起動前後のdatadir dev/inodeと受信側import世代を照合。timeout後0でも不合格。legacy-stableはepoch 0、idleは正値を照合。E/peer-03.log 終了0、親側9件＋計時6件。39,650ヘッダーの受信中、世代確定後の実動と再接続、子の処理取消・DB close・各join、SIGSEGV原因は未確認。CandidateCommitted記録だけではcommit_ifの成功を保証しない。
- 85a155ab6 はExplorerのDNS履歴を、旧先頭への選択親リンクを確かめた時のみ継承。c37f72bd9 はPALW・不明レーンで最大出力による勝者推定を廃止。ホームと共通で空coinbaseも含め、全出力と既知宛先を集計。DAA30559の686,543と626,648を再現。配分・受領額・決済は推定しない。独立レビュー後、ID欠落・不安全整数・空標本・取得失敗を検査。E/scan-05.log の構文、native-settlement、coinbase-outputs 成功。公開画面は未反映。

### 追加不具合　SDK-024のブラウザ正例

2ed513c50 のChrome試験で、Node ESM成功済みのc859bcf98がWeb CoreとWeb SDKとも不合格。B/c859bcf98/browser-01.json は終了1で通知欠落。B/diagnose.py で読込後のcontrol時に動的コード生成でEvalError、通知経路も補強した browser-02.json は両方dynamic-code、終了1。workflow-core 0.18のyield_executor初回が関数を文字列から構築し、WASMを許可し動的JSを許可しないポリシーに抵触する。既存のAPIがPromiseを解決できない。ab1f886e1a1da1eb1157add9b336c0c213d63627（tree dc10067501a481a3d63fced831bb278bfa77dcc7）は生成・見積の各取引の後にsetTimeoutへ解決関数を渡す。例外は呼出元に返す。初回も待機が発生し背景タブの遅延は未測定。独立レビュー済み、B/batch-04.logでビルド開始、未判定。Chromeは新規一時プロファイルとloopback限定の配信、CSPとブラウザ設定で通信制限。OSレベルの通信隔離ではない。

Macでは既存成果物と照合した旧55e29f0c2の使用終了deps重複分のみ整理（B/retire-links.log、25,748,729,856→25,748,733,952 B）。共有領域のため実回復は僅少。変更で失効したc859bcf98のnative用consensus-core中間物2点を停止時にロック・lsof・対象SHA確認後に整理（B/retire-native.log、25,762,754,560→26,395,467,776 B）。固定版・運用バイナリ・台帳と試験証跡を維持。

## 07:32〜07:44　追加指示と独立照合

累計24件。以下は受領確認。未解決を含む。公開対象は冒頭の版を維持する。

- E/inbox/audit-xl3v1vm_ 指示書SHA-256 0d83cec9db84cb4f3bd2156f197c094e0cc174708ea938d33ea4a1b2358cb102。MINER-002・OBS-012 のnode0 #666–694、DAA 30545–30615を4b92beb16で照合。E/resume31/tests02.log 3試験成功、result02.json はREAL 29件、4台が各ブロック保持、選択枝上は全件Red、Claim未検出116照会（DAA30619で32、30620で84）。accepted 28、merged blue 28、両方27。評価親不明につきRed原因と同じ親での認可を断定できない。
- E/resume31/inputs.sha256 の64ファイルと公開bond参照資料を用い、OpenSSL 3.6.3で独立再検査（verify_local.py、check-01.log 終了0、0.714140秒）。ML-DSA-87 29件成功、別context・変更メッセージ計58件拒否、Ticket 29件、候補・取込先58件のheaderと状態の原像、31種のrootを照合。headerのcommitmentは親状態を拘束する。参照83 Claimとの照合や上記のRPC観測を、各親の完全再生・提出時の認可・提出後の状態変化の立証に用いない。
- ab5b71237 は実際に拒否しているtemplate projectionと自候補の評価親を区別。2c14b5082f63d9b8c250156092cb765b67a1269c は推論待ち・提出待ちの間に変わり得るclass、artifact、許可、import世代、選択親、DAA、稼働中の合意instanceを再確認。通常の親進行を許し、親指定の有償依頼と隔離turnは個別に固定。既存の保持・Court・資料役務を継続する。独立レビューを受け、最終待機後にroutingと隔離許可も更新し、失敗で最終抽選時刻を進めない。同じArcと世代に限り競合時に最大2回再照合。引き続き競合すれば保留し、自然当選を失う可能性あり。同期I/O・競合時の性能、実DB・許可済み自然当選は要検証。B/batch-05.log で試験中。
- E/inbox/audit-cccnxgh1 指示書SHA-256 9e452103eb45b8344ca4967d239118714e2f22c8f4d24c67da5ff898ea995480。IBD-001・STOP-021 はE/resume31/pre.sha256、送信元DAA24338。隔離受信側3,063ヘッダーで中断、その後の再起動同期は07:43時点未判定。81e0ca2a4 は実codecとキュー解放・新規streamの試験。244163969 は停止要求、worker、join、最終DB所有者を単調時計で追う任意診断。exit hookはjoinと区別。修正候補の実ノード確認は未実施。
- E/inbox/audit-9lbx7vn3 指示書SHA-256 e70aa39eac91e4689023a731e1a698cf92b5be1d0cf9e684886ac0f09d87a350。Wallet・台帳の追加回帰。E/inclusion32/verified.json に同額6組、受理出力3,799,913 sompiと通常取引再収載。受理元・成熟を分けて検証する。公開での二重計上は未観測。

### SDK-024と資源回帰

B/batch-04.log、ab1f886e1a1da1eb1157add9b336c0c213d63627、終了0。WASMのSHA-256はnodejs-sdk fe58dd54cec323cec102b58bd49674c850745553836ae6f5c56cc9a6f0af6964、web-core 9bb8f2571dbf9fa70c3f8abdd27da3c4df90cc9162d217ae2b52757784c3acdf、web-sdk d0c42af0be5231c74dd11e699a153077d4217d4bf5c26bcd8d46aa360ebb7d46。B/ab1f886e1/verification-01.json と browser-01.json 終了0。元の1,000,000 sompiは12/12がMass拒否、生成成功0件。100,000,000 sompi対照12/12、ネイティブ対照との照合3件成功。Chromeの制約を変更せず両Web版とも6口座・適格73、拒否18と再試行終端12を確認。CSP不具合の修正を候補に残す。署名・送信なし。資源回帰38、transport 10成功。速度改善の採択なし。

B/retire-native-55.log に旧55e29f0c2で失効した中間物64点の個別確認と整理を記録。未使用確認後の実空き27,231,768,576 B（前26,170,613,760 B）。Linuxでは既存VPS監査を維持、重複ビルドなし。

### 隔離した固定版での比較基準

E/archive-lrx8nu8t、archive-02.log 終了0。573fed01174f9b3a802defc94e383bcf26645829 の停止済みarchival複製、ループバック限定。初回56.737秒、再開57.090秒。同じdatadirのdev/inode・sink・取込世代0。両方の終了0、親のcontext終了待ち1.098418秒と1.092845秒。ecb8f6c77 の6本の独立RPCは全件応答、呼出時間は順に初回と再開（ms）。

| RPC | 初回 | 再開 |
|---|---:|---:|
| getServerInfo | 0.462 | 0.336 |
| getBlockDagInfo | 0.370 | 0.338 |
| getPalwNodeStatus | 0.581 | 0.621 |
| getMetrics | 0.391 | 0.348 |
| getPalwClassEconomics | 3.869 | 2.483 |
| getPalwFenceSchedule | 9.322 | 8.632 |

同一旧版の単発診断。同期中の停止・長期負荷・新候補での改善・EXEC周期・Finalの合格判定には数えない。
