# 実装計画と進捗

<a id="t13-isolated"></a>
## T13隔離Devnet（2026-12-26）

基点 `db64432280f06543350341d8f38fa55a8fe27b63`。公開T12安定化のworktreeと切り離した `codex/llmarket-t13-devnet`。T13の設定・DBは `../config`・`../db` 以下で会期ごとに新設する。初回原本への書込み、署名の再送、公開設定の流用は行わない。

[旧経路01〜11](docs/maintenance/t13-routes-01-11.md)・[12〜22](docs/maintenance/t13-routes-12-22.md)・[23〜33](docs/maintenance/t13-routes-23-33.md) は基点の静的棚卸し。T13新規受付と既存契約の完結を分け、各IDの未決責任を台帳で照合するまでHISTORYを削除しない。配分についてはdocs/AGENTS.mdとPRINCIPLES §5・RFC-0012 §3の差を記録し、元契約を変更していない。

| 工程 | 入力・通常入口と保存・観測 | 判定 |
|---|---|---|
| 基点の再読 | [first13](docs/maintenance/t12-first-final-20261226.md)の6保存点、8台、G14の98位置、Blue 580・DAA 289。atomic17の4観測者・21入力。再照合はT12側の保存済みrecheck.shとcheck-balance.shを使い、出力だけをT13の `../evidence` に保存 | 保存記録一致。16入力使用、残5入力11,249,875,000 sompi。独立回・再署名・新規実走への転用なし |
| 03・24・25・32 | CLIとWebの単独退役・版変更を除去。line-log・署名domain・既存版の再読を維持。Gateway画像生成と専用依存3件を除去。旧POSTは404、worker・予算・Claim・traceの変更ゼロを検査 | Chromeを含むWeb試験15件合格。CLI本体15件、CLIライブラリ55件、Gateway160件合格。要モデルの再実行と一覧出力は除外 |
| 04・07・19・20 | V3のfold・RPC読取・復元をvalidate_paid_round_v3へ集約。予約tag・aux138の拒否、直接検査、履歴の期限・原資を保持。未使用batch生成、MAS1全PASS判定、NewMiningとFinalの無作用hookを除去。旧停止証明はmas1_controlが読む | 04・19に限定した独立静的レビューで残存復号・専用検証器を発見し追加削除。追加差分は静的再検査済み。署名済み投票意図の実動は未確認。REVIEW_HOLD継続 |
| [PQ 7実装・17検証](docs/maintenance/t13-pq.md) | 登録・更新・失効・復旧から専用Fenceの前後、履歴再生、reorg、両IBDまで各認可先と選択親、nonce・鍵世代、rootと資産を照合 | アドレス比較35件・独立ベクトル7件、UTXO commitment V1/V2参照値、opsの合成試験45件合格。3方式の選定したNIST ACVP、OpenSSLでの共通ベクトル照合に合格。全認可、直接相互運用と資源実測は未完 |
| 実動 | 承認済み隔離会期で初期採択と原資・容量を確認し、TB1の独立回からEXEC、Claim、G14・対象GC2、Final、自然受賞、拘束、Court、成熟、決済、次Jobへ。ROLE交代と役務失効、並行Job、一方の障害、再起動・枝変更・両IBD後の未決責任と残高を同じ台帳で比較 | 新規genesis、長時間運転、Linux・macOSの配布候補、総合独立監査は未実施 |

### 2026-12-26 旧認可と署名入口

`docs/maintenance/t13-audit` の3ファイルは4bcb37eeccの33項目をRFC-0020 §11.6の全30フィールドで固定する。各dispositionは当該経路に混在する処分の集合。未決責任rootと配布候補digestは未測定のためnull。全行STATIC_ONLY。`python3 -B scripts/verify/t13-route-audit.py --forge` で当時のソース・識別子・参照と作業版の一部廃止名、依存、ABIを検査する。未決債務、RPC・設定・全配布物の到達性、DEL-01〜11は別に判定する。

- ID21の旧モデル審査票はSDKでの生成と署名対象から除外し、履歴のinner 67の復号・再符号化、inner 39の署名者選択を試験。旧fold・期限・責任は変更しない。
- ID29の新規PREA口座から旧EC署名・grant・session・ERC-1271旧形式とCLI署名器を削除。新しいEntryPointは専属Factoryの配備記録・runtime hashを確認し、executeRootだけを中継する。旧CREATE2アドレスと既存資産には適用しない。ML-DSAの既存F003契約はRFC-0001 §10.5.1の通常EVM用Falconとは別。旧EOA送信機能、既配備契約、登録・移行、全宛先・proxy・bridge・permitのPQ認可は未完了。
- `../evidence/evm01` にFoundry試験と、Mac arm64でのCLI（prea・paid-devnet、core EVM）・SDKの固定版・実行ログを保存する。ForgeはF003模擬、Rustは実署名・検証器を照合。選択枝での全経路実証は別途必要。

### ID21・29の検査記録と実装間交換

- `35f8d023ef672a0eebf4d4a275b21fd167d6e447` でPREAとSDKの旧writerを削除。Solidity 0.8.28の33試験が合格。初回32試験の後、独立静的レビューで指摘された先行配備の競合を修正。正規Factoryの同じ設定であれば元の署名済み要求を使える。旧アドレスへ新runtimeを適用しない。
- 初回Rust回帰では仮鍵が0644のため読取拒否、同一networkの受付情報不足を示すCLAIM_ADMISSION_PROFILE_UNKNOWNがcensus判定表に欠落。初回の失敗ログを `../evidence/evm01/rust` に保持。専用一時ファイルとSeatの外部条件不足分類を追加し、署名鍵の保護・受付・資産の判定は維持した。
- `2cad6ad72a13fda56bf6e72ece466a4d4d61fe2b` のMac arm64対象回帰は通常umask 022でCLI本体17、CLI lib 55、SDK 208合格。実モデル必須の保持再生1件は除外。署名者から実F003検査器、CLI公開面、inner 67履歴往復と署名拒否を含む。ビルド・試験コマンド、filter、SHA256と終了コードは `../evidence/evm02/rust`、完成済み試験中間物の個別整理前後は両回の `retired.json` に保存。以前の `replay01/verify.py` は保存点の固定ソースで使う。今回の変更後の再起動は未検証。
- `6e8a4d45cff3e2708851e5e4b4ae3f8eea21891c`、Mac arm64。RustとOpenSSL 3.6.3で署名2方式とML-KEM-768の直接交換に成功。関連回帰計37件合格・1件除外。[測定条件と再現手順](docs/maintenance/t13-pq.md) と `../evidence/interop01` を参照。
- 同版でRFC-0020の `consensus/core/examples/tb1-direct-round.rs` を検証。合意コアの変更がないことを確認してevm02のライブラリを再使用し、単体3件合格。第102回の開示が2件で証明書が成立せず、第103回で新しい資料が受理され、古い資料が拒否された。CLIの0、103、1000000、30744573456181回は順に86、65、64、64 msで `prior_rounds=0`。範囲外・引数不正5件は終了2。手順、リンク入力、出力は `../evidence/round01` の `link.py`、`link.json`、`run.py`、`results.jsonl`。合成試験で `ledger_verified=false`。実ノードの独立回、自然選出、役務交代、無人継続は未実証。
- 本worktreeから `shasum -a 256 -c ../evidence/round01/files.sha256` でevm01、evm02、interop01、round01の記録を照合できる。保存点の旧manifestは別に維持。

### 2026-12-26 TB1とJobの共通化

- 基点 `201220738d`。通常holderの `fast_cycle/leases.rs` と `authority.rs` は `resident_authority.rs` の有限な署名・金額・通信上限を共有する。ノードはgenesis、profile、合意設定・日程、worker本人、隔離版の利用可否を引き続き検査する。旧契約と独立回で署名domainを区別し、両版ともBorsh寸法、交換予算、原期限を試験する。
- `jobs.rs` で原資の事前保護と通常起動が同じJobテンプレート選択を通る。2版の混載は拒否。新規Jobと再開時は `authority.rs` で元のtemplate・ordinalから同じID、本文拘束、3署名分の予約を算出し、保存済みactionとの完全一致、再課金なし、期間外拒否を確認する。
- 6ファイルの独立静的レビューでは指摘なし。旧digest本体と子モジュール参照は主担当が追加照合。Mac arm64、rustc 1.93.0。固定版 `da7e0c1a163db23634def863c4219f0a79b98e8b`、kaspad lib、EVM・private-integration-clockでビルド終了0、582.95秒。埋め込み40桁一致、試験実行物SHA256 `0305bdf3eaaa2630a7f4cb0e049061cea1726ebeddc8661e34596ed5bfd9c55c`。今回使い終えた試験実行物8個を個別照合して整理し、実空き13,985,841,152 → 14,764,720,128 B。ビルド中観測最小14,140,497,920 B。
- `palw_tb1_holder::` は通常230件と明示実行3件の全233件合格。4席のlocalhost通信で全席がPanel各30件に到達する最長時間は通常20,160 ms、待受2,500 ms遅延で24,242 ms。3用途並行では順に28,206、31,258 ms。遅延ありは両条件ともtimeout計3、missing_rows計2を記録してから全席到達。並行する他用途すべての完走は判定対象外。模擬I/O各100回のp95は直列12,575 µs、並列6,518 µs。
- `../evidence/lease01` に固定条件、整理対象、終了値、使用量、席別測定を保存。本worktreeから `shasum -a 256 -c ../evidence/lease01/files.sha256` と `python3 -B ../evidence/lease01/verify.py` で全件の一致を再確認できる。同一プロセス内の試験。実ノードの独立回、再開後の実台帳・役務・決済とLinux版は未確認。

### 2026-12-26 独立回の通常送出と復旧

- 基点 `08a2e5201a`。通常holderの `fast_cycle/dispatch.rs` と費用確保直前の `funding.rs` は署名済みのholderアドレスを渡す。PUBLIC・Readyに続くShortFreeze・開示・証明書だけが別の鍵IDを要求していた。役務の4公開鍵からアドレスで席を特定し、席固有の署名を検証する。leaseのworker生鍵IDと署名対象は維持する。
- 予約済みPANELの期限は選択枝の凍結済みJob、支払済みOriginal、候補集合から `fast_vss/release.rs` で解決する。署名前と再送時に原DAA・時刻のどちらかで打切り。既受理・未受理の判定を分け、証明書受理後に遅れた第4席の新規送出を止める。独立レビューで指摘された3席から4席への追加・逆方向の再編・別の3席は、同じ対象・seedのまま受理された開示集合に応じて固定記録を保持。各候補に通常の署名予算と費用予約を適用し、選択親の全件で再構成した証明書だけ送出可能とする。
- `../evidence/dispatch01` に固定条件と実測を記録。合成の第103回と実台帳は別判定。MSKPDV09初回世代は新規のDealer付き隔離P2・Minimal・SCHEDULEと併用できない。別Genesis、4席の元Bond・鍵・通番・原期限照合、署名済み権限、実Job受理、G14・GC2、Final、自然受賞・決済、次Job、交代は別途実証する。

- `62ed34eef7` は選択親を参照で比較する箇所で型不一致。修正した `1d5b21db27` をmacOS arm64の専用 `../cargo-target` で再ビルドし、474.58秒、最小空き32,928,260,096 B。従来の共有targetは消失していたため使用せず。 `../evidence/dispatch02` でcore 237、remote 43、holder 233の計513件合格。明示実行4件を含む。4席loopbackの最大所要はPANEL 20,151 ms、3用途同時29,701 ms。1席の待受を2,500 ms遅らせた場合は各24,211 ms、36,784 ms。独立した実ノードの合格には含めない。
- 追加レビューで、旧名 `certificate` に保存された4席のrootが再編後の3席と異なる場合を検出。同じ回・凍結・締切・seedの旧記録を保持したまま再送対象から外す。別回・別seedの拒否、同一集合の再送、別の3席を回帰対象にする。

### 2026-12-26 4席の未署名入力

- 隔離paid-devnetの `getPalwFenceSchedule` で `minimal-resident-lease-source-v2` と選択ブロックを指定する。取込状態と選択親を読取前後に照合し、通常holderと共通の `lease_source::read` から認証済みROLE、Bond所有者と担当鍵のID、clock、通番、原期限を得る。公開網・未発効・親不一致は拒否する。既存の署名domain、wire、DB形式を保持する。
- `python3 -B scripts/verify/t13_lease_source.py --views v0 v1 v2 v3 --policies p0 p1 p2 p3 --out NEW_DIR` で同じ選択親を観測した4台分のview_jsonと各席の未署名条件を照合する。4席分を個別に `misaka palw resident-authority prepare --kind native-lease` へ渡し、共通の派生leaseとIDを比較する。保存ファイルだけで観測者の独立性、署名、設定反映、台帳受理を認定しない。
- `../evidence/dispatch03` に合成入力、4席の既存CLIの照合結果、固定ソース、型検査と回帰を保存する。新規Genesis上の実測は未実施。

- `f398a6c90a` のmacOS arm64一括試験ビルドは461.38秒、終了0、最小空き36,008,906,752 B。commit検査と4実行物のSHA256を照合。埋め込みfull commitはkaspad_libのみ確認。他3件は試験専用で配布用判定の対象外。RPC 7、core 238、remote 43、holder 233の計521件合格。明示実行4件を含む。4席loopbackでPANELが全席30件に達するまでの最大値は通常20,156 ms、待受2,500 ms遅延時24,233 ms。3用途同時は29,278 ms、35,386 ms。途中集計は遅延試験の終了前で不成立。全ジョブの終了後に `verify.py` で重複と漏れを検査した結果を `verified.log` に保存。
- 合成入力は4席とも既存のCLIで同じ第102・103回のleaseとIDに復元。署名・設定反映・台帳受理はすべてfalse。RPC側の親変更・同じ親での取込世代変更は再試行扱い。オフラインでは各ノード固有の取込世代の差を許容する。追加した境界1 ms手前への巻戻し、ROLE更新後の旧条件、整数表現を含めPython 9件合格。指数表記を拒否し、2の53乗を超える範囲内の整数は正確に扱う。別の観測者であることは運転記録で確認する。
- 外部レビューは公開可能な抽象例に限定。今回5回のうち4件の本文を取得、1件は旧上限到達で未完了。 `../evidence/dispatch03/api/usage.json` と各回答を保存。再開時の課金について、証明書はintent→authorize→outbox、開示は署名を伴う。 `authority::reserve` の同一action再利用と `dispatch` の上限到達時の既存送出復元は、実際の手数料が一度だけ決済される証拠にはならない。次は予約直後・outbox保存直後・選択親交代を挟み、再起動前後でactionの件数とバイト数、同一手数料入力の予約・使用、台帳受理、枝復元を照合する。独立4台の実証と新規genesisの合格は保留。

### 2026-12-26 独立回の予約復旧と4台の前身台帳

- 独立レビューで、同じ非coinbaseの手数料入力が別のDAAで採択されると `funded_fast_cycle` の旧予約と照合できない経路を特定。選択枝での確認DAAは変動し得る。ML-DSA-87の署名対象は入力のoutpoint、script、金額を含む。新規の通常入力はローカル予約の前画像をV2とし、確認DAAを除く同じ各項目を照合する。採択時と復旧時に現枝での原資・釣銭の系譜・ロック・選択親・取込状態を確認し、送信前に現物と署名を再検査する。旧V1は元の完全一致だけを許可する。元DAAを復元できない旧予約は別入力への切替や再署名を行わず保留。coinbase・役務収入、署名domain、合意、wire、台帳の形式は変更しない。
- 試験入口は `fast_cycle::authority::recovery_tests` と `funding::autonomy_policy::tests::cycle_recovery`。前者は署名済み有限権限、予約直後の中断、異なる開示集合と上限での復元。後者は第101回の支払いの釣銭を第102回に用い、予約後・署名後の再起動、再採択、手数料・原資・署名バイト、期限と改変拒否を確認する。台帳と送出可否は合成し、実台帳の決済合格と分ける。外部レビューでは元署名の再生成を勧める回答もあったが、元の署名済みバイトだけを復元する。
- 前身台帳は `scripts/drills/paid_devnet_checkpoint_four.py --all-archival` を使用。T13専用の新規短窓Genesis、4台のDBと隔離鍵、loopback、UTXO index有効。初回 `../db/archival01` はMacのmain stackが8,176 KiBで全4台が起動時に停止。既存の `node_stack_prefix` でMacの子プロセスだけを65,520 KiBへ変更。 `../db/archival02` は保存済み `63dc969a6b` のCLIとノードを再利用し、heartbeat、採掘停止後、全台再開後の3時点を比較する。手数料修正のバイナリ試験、P2の原署名journal・元契約棚卸し、Minimal・SCHEDULEの発効と実Jobはそれぞれ別判定。証跡は `../evidence/funding01`。

- 修正版 `4d36807f90` はmacOS arm64のholder試験用に638.57秒でビルド完了、終了0、最小空き38,508,077,056 B。埋め込みcommitとSHA256 `355e7202cf229a75520669ce5ccd840f1eeaab3a316a5c71930b6a6c118d317f` を照合。標準233件と明示実行3件で固有236件合格。 `../evidence/funding01/verified.log` の4席loopback最大時間はPANEL単独20,157 ms、3用途同時29,292 ms。1席の待受を2,500 ms遅らせた場合は24,230 msと36,815 ms。署名と会計はローカルの実装、選択台帳と送出判定は合成。実台帳での再編後の手数料決済は未実証。
- 隔離4台は `archival02` で起動・同期し、採掘担当の再開後と他3台の再開後にBlue 1・DAA 0、同じ選択ブロック、親状態42,727 bytes、初期配分9出力（999,999,920,000,000,000 sompi）が一致。全プロセスが終了0。 `python3 -B scripts/drills/paid_devnet_archival_readback.py ../db/archival02` で保存記録を再照合する。4つの異なるDBの識別子は終了後の初回照合 `verified-archives.json` と再読 `readback.json` で一致。今回の起動時にはドリル自身の終了時識別子記録がなく、`comparedShutdownIdentities=false`。以後は `archival-stores.json` も保存する。ドリル・再読の13件と起動・復旧の14件が合格。総合文書検査は基準と同じ114件の指摘が残る。
- GPT APIは今回6件の回答を取得。指示更新後の5件で入力1,686・出力7,622トークン。 `../evidence/funding01/api/usage.json` を参照。提案された再読手順は、実際のpeer IDと双方向リンクに合わせて修正し、DBパスとIDENTITYの一意性を別々に照合した。再起動のみでGC2導入条件を満たしたとしない。次は各席で通常の署名処理から得た原journal、前身の未決責任と保持資料を4 DBの実行状態に結び付ける。現段階ではP2を発効せず、公開網への切替も行わない。

### 2026-12-26 Native PQ発効前の4台再起動と前任席の準備

- T13隔離専用、macOS arm64。Pythonのみの変更で `63dc969a6b63b801f7a25cd81cb0f642e809a810` のprivate nodeとCLIを再利用し、replay01証跡187件のSHA256を再照合。`../evidence/bootstrap01/trial.sh` の実行条件で新規会期 `../db/nativepq01` を作成した。再試験には別の新規出力先を使う。ドリル原版 `31f7adf549`、実行スクリプトのdigestは `scripts.sha256`。SmolLM2短窓、`--all-archival --native-pq-daa 64`、loopback、各席独立のSLH-DSA-SHAKE-256s復旧鍵、復旧世代1。DAA 64はこの隔離試験限りの設定。EVM PQと公開発効は無効。
- 10:03:07〜10:07:37 JST、終了0。heartbeatを生成した1台を採掘なしで再開後、残り3台も再開。両観測とも4台でBlue 1、選択親・選択・仮想DAA 0、同じ選択ブロックと親状態、財務アドレスの9出力合計999,999,920,000,000,000 sompiが一致。停止後の4 DBのIDENTITYは個別に異なり、各停止記録と一致。`python3 -B scripts/drills/paid_devnet_archival_readback.py ../db/nativepq01` で再検査。旧archival02の再読結果も以前と同一。
- 独立静的レビューで、選択DAAしか見ない場合の仮想DAA先行と、復旧鍵生成の失敗時に不完全な出力が残る問題を確認。`e5d0427cfa` で両方を修正し、2点を静的再レビュー。保存済み2時点全8観測の仮想DAAを再検査した。鍵の排他公開と失敗時の処理は別の一時環境で確認。修正版による新たな4台通し運転は次項に記録。
- `scripts/drills/paid_native_pq_inspect.py` は同じGenesisとバイナリの印字経路で設定を再現。pin不一致、旧schedule不一致、回復前発効、ゼロ鍵、重複鍵、Falcon併用をすべて期待した理由で拒否。復旧4席を逆順にするとparamsのみ変化、scheduleは維持。ドリルの固有回帰は14＋6＋4＋4件合格、Agent Graphの別試験3件合格。
- 前任席の生成名と `holder_key::load_signing_seat` の相違を修正。`7cb8ab631f` 以後の新規4台ドリルは空の4席を先に検査し、各 `node-N/keys/tb1-predecessor/signing.seed` を用意。旧会期の鍵を移動・複製せず、2つ目の鍵配置を拒否。別の一時Genesisで `misaka key pubkey` の4公開鍵と前任計画の順序、native印字の採択前後の計画IDを照合した。署名なし。再現は `PYTHONPATH=scripts/drills python3 -B ../evidence/bootstrap01/check-seats.py`。
- GC2前身の実証は未達。archival02での原署名履歴は未生成、P2 profileも未固定。短窓の共通役務回復は選択親DAA 40以上が必要。通常経路で進めた新会期の4台合意点で `tb1_common_recovery_request.py` のfleet境界・後継4席・担保・容量・期限を確認し、承認した同一原文への前任4席の署名記録を保全する。custody直下の一回限りの原文を消さず、署名記録だけを検査対象にする接続が未完。代用の支払いや空の履歴で通過させない。Native PQの発効境界・発効後の認可・独立復旧、reorg、IBD、長期稼働とLinuxは別途検証する。
- `../evidence/bootstrap01/api/usage.json` にGPT APIの設計・原因調査・実装と試験案・結果評価7件分を記録。入力1,238・出力11,063トークン、全件回答完了。送信前の検査で止まった1案は含めない。4席の一括事前検査・保存点照合を採用し、一回限りの署名意図を削除する案は元の責任保全に反するため除外した。API回答を独立監査の合格には数えない。

### 2026-12-26 新規前任4席とNative PQ発効前の再試験

- 起動ドリル `df27daa2ad`、前回と同じmacOS arm64の `63dc969a6b` private node・CLI。新規 `../db/nativepq02`、別Genesis・別DB・別の4席、loopback、基準ポート43050、他の設定は前項と同じ。10:10:43〜10:14:14 JST、終了0。仮想DAAの確認、復旧鍵の排他公開、前任4席の新規配置を含む。両時点で全台Blue 1、選択DAA・仮想DAA 0。9出力の内容と合計999,999,920,000,000,000 sompiを維持。各DBの停止時記録が再読と一致し、前回の4台ともIDENTITY重複なし。設定の拒否6件と復旧席順の検査も同じ結果。試験前後の機密資料・鍵は証跡に含めない。
- `26f99afcce` で停止後の `python3 -B scripts/drills/paid_predecessor_preflight.py ../db/nativepq02` を追加。短窓V4のGenesis、33公開鍵・MAD2・前任計画・モデル、DB情報と鍵配置のメタデータを確認する。ローカル条件未達は終了2、終了0も実ノード確認待ち。原署名の存在や適格性を推定しない。旧archival02は停止時のDB記録・鍵配置・選択DAAが未達、nativepq01は鍵配置と選択DAA、nativepq02は選択DAA 0のみで停止した。通常の回復開始条件は選択親DAA 40以上。専用試験のNative PQ発効DAA 64とは別に追跡する。
- 事前検査の独立静的レビューで公開資料へのリンクとGenesis検査不足を検出。読み出し前の通常ファイル・リンク数検査、ディレクトリ単位のリンク拒否、生成器と共有する割当・モデル検査を実装し、2点を再レビュー。発効前の実走は起動ドリル版、追加の事前検査は停止済み実DBの照合と別の一時GenesisによるCLI公開鍵・native印字の照合。対象回帰35件合格。設計検査合格、33項目の経路照合はSTATIC_ONLY。全文書検査の不合格114件は基準と同一。
- `../evidence/bootstrap02` に再現条件、終了コード、保存点照合、拒否理由と事前検査を保存。GPT APIで事前検査案、レビュー指摘の対策、結果と次工程の評価を取得。3件、入力527・出力5,578トークン。前項と合わせて10件、入力1,765・出力16,641トークン。局所的な事前検査から署名承認や独立回成立とは判定しない。

### 2026-12-26 Native専用の口座照会と資金準備

- 基点 `c7be01d0d4`。隔離有償GenesisのNativePqV1だけで `wallet native-pq status` と `account` を使用。接続前に専用profileとloopbackを検査し、接続後に同期・Genesis・params・scheduleを再照合する。既存のFalcon照会・発効条件・署名domain・台帳形式を維持する。
- `paid-native-pq-account-v1` は選択枝と世代を固定し、確定した親の認可と照合。登録・鍵更新は元の二署名と独立した手数料原資を検証し、保存済み取引の再利用には同一の枝と親を要求する。既存のEVM占有・deposit・未決済検査を維持。隔離専用CLIの接続前拒否、登録・更新・復元と誤profile拒否をMacで確認し、実ノード照合と区別して `../evidence/wallet01` に記録する。

#### 検査結果と再現手順

- Rust固定版 `4d1a0bc8e805612e4526e8b4394d979466c33be1`、macOS arm64、rustc 1.93、専用 `../cargo-target`。共有キャッシュの復元不要。test実行物432.15秒、同じtest profileの隔離用実行物448.90秒。後者はnode SHA256 `2127618533148084f26e25cd1f1902fe8353945c33fa10421d788e56df83fe07`、CLI `c1b6a64e34eb5034f116b7bf402f0d273abc6ac5d51989e7f8e243ea82c530f3`。両方で40桁commitを照合。単体試験用の実行物は埋め込みのないものがあるため、固定版、ビルド検査、各実行物のSHA256を別に保存した。
- `../evidence/wallet01` に設定・コマンド・測定を保存。口座・発効条件40件、CLI 24件、接続前拒否1件、ノード159件、リンク拒否2件合格。ノード初回147件合格・12件失敗はMacの一時領域が `/var` を経由したため。同じ実行物に実体パスの専用TMPDIRを設定して再実行した。ファイル検査は維持。OpenSSL 3.6.3とのオフライン照合では登録と更新の二署名、別domain拒否、保存・復元とundoを確認。登録37,149 B、更新74,224 B。手数料見積は691,875・1,155,312 sompi。通常除外のSmolLM2再実行も資材のSHA256を照合して実行、21.43秒で343,216,384 Bのtileを検査した。新たな有償Jobは発行していない。
- 以前の候補 `63dc969a6b` の保存済み実行物で共通復旧DAA 40、NativePqV1 DAA 64の新規Genesisを使用。試験手順は `../evidence/advance01` から `advance05` の各 `trial.sh` と `pin` に記録。01はパスの別名を解消するため許可発行前に停止。02はBlue 2で中継が止まり、03のログでも同一枠の2個目が `announced=false`。起動用復旧処理で、親・coinbase・送信記録・接続先を検査して同じブロックを遅延3台へ各1回再送。自然伝播だけの実証に含めない。
- 03（ドリル `47d7d84554`）はBlue 127、選択・仮想DAA 63で次の子を待つ60回の上限に到達。選択子127、時計更新1,828回、再接続要求35件。04（`eb74e8009b`）は冷間複製4台が同じ親と資産、全台未同期。古いtipのため同期を待ち続け、許可発行前に手動停止。05（`8686184603`）は03の停止点から再度複製し、元の時計、親、世代、最後の送信記録、未処理許可なし、DB・残高を照合。復旧直前の未同期を診断記録に限定。待機を1親あたり最大240回にして会期600秒以内に通常の同期・全境界検査を実施。選択子4、時計更新44回、再接続要求3件、再送0。各更新は隔離時計120秒、実時間の100倍上限、4台応答確認。中断を含む別区間であり、無人連続運転は未判定。
- `python3 -B scripts/drills/paid_devnet_archival_readback.py ../db/cross05` で中断前の履歴と再開後の各保存点、採掘停止時と再起動後の4台を照合。比較結果は `../evidence/advance05/readback.json`。境界39・40・41、63・64・65、最終Blue 131。9出力999,999,920,000,000,000 sompiと内容が一致。初期2回の発効前記録の再読も旧結果とバイト一致。Python対象回帰73件合格。復旧鍵を複製せず、`paid_predecessor_preflight.py` は複製上で `BLOCKED / signer-layout-unavailable`。原本4席の確認はメタデータに限る。鍵、署名journal、既存DBへの書込みや発効操作は行わない。

- `../evidence/wallet01/restore.sh` で停止済みcross05の4台を別DBへ複製し、鍵を移さず採掘なしで固定版4d1a0bc8e8に切替。`../evidence/walletread01/restore.json` と `../db/walletread01/restored-wallets.json` に記録。合成owner（0x11を64バイト）への `wallet native-pq status` は4台同値、未登録・残高0・送信nonce 0・deposit拘束なし・未決済なし。Genesis、params、schedule、選択ブロック、親、root、内部アドレス、DB識別子と照合した。照会前後で台帳と9出力に変化なし。
- 独立静的レビューで、最終境界と再起動後2記録の共通改変、再送時のepoch・Blue、設定なしのRPC接続、時計起点、口座のnetwork・address・balanceの検査不足を指摘。照合を追加し、設定なしの接続拒否は再レビュー済み。最終差分全体の独立承認は未取得。公開網への発効判定には使用しない。
- GPT APIで計画、実装案、障害分析、試験案、結果の評価と次工程を検討。`../evidence/advance01/api/usage.json` に18件、入力2,691・出力23,644トークンの完了記録。再開時の親・時計確認、接続前の拒否、境界と中断の別記を採用。APIの時計刻みの誤読は実装と実測に従って訂正し、応答単独で合格扱いしない。
- 設計検査20 RFC・20 ADR合格、経路33件はSTATIC_ONLY、全文書検査114件失敗は既存の基準と一致。次は隔離用の独立原資からの登録・更新と親変更時の再開拒否を検証する。専用Fence全体、Reorg、IBD、署名者復旧、無人連続Job、Linux版は未確認。

### 2026-12-26 Native口座の登録と鍵更新の実動

- 固定版 `4d1a0bc8e8` の隔離版・CLI、`cross05` の検証済み冷間複製4台。原本 `cross03` にある同一Genesisの手数料用鍵を通常CLIから使用。資金は非coinbaseの専用出力41のみ、更新時は登録取引の同じスクリプトへの釣銭だけを使う。担保0〜7と主口座40を保護。別会期の鍵・資金、公開網への接続・送信は対象外。
- 2026-12-17隔離試験の継続承認に従い、登録691,875・更新1,155,312 sompiを上限に各1件。原資ごとの試行記録を鍵の管理ディレクトリに排他的に保存する。通常CLIが検証・保存した署名済み取引だけを同一親で再検査し、送信試行を保存してから一度送る。中断時の追加支出・再送は不可。変更された親の検査には送信なしで保存物の試験用コピーを使う。
- 実動の受入は、4台の選択本文で署名込みハッシュ、受理一覧とroot、認証済み親の鍵世代・両署名条件、残高・担保、DB再起動後の一致まで。実行記録の起点は `../evidence/account01`。通常の有償Jobや公開発効は対象外。

#### 2026-12-26 隔離実測と判定

- 初回 `ede38614e4` の `account01` は署名前に停止。起動中の停止で終了確認が失敗しexit 1。支出試行なし。静的レビューで指摘された署名前の原資予約、釣銭DAA、再起動時のFence・仮想DAA・import epoch・DB識別子を `3fc3c4522b` で補強した。原資予約失敗・停止要求の2試験で署名が作られないことも確認した。
- `account02` は同日11時21分57秒〜11時32分29秒（JST）、exit 0。4台で2取引、署名込み本文と受理、認証済み親の口座世代0→1、手数料合計1,847,187 sompi、元の9出力の保全、採掘停止後と全台再起動後の一致を確認。専用時計、単一ホスト、同じGenesis。通常Jobの無人実証は含めない。[PQ対応表と再検査手順](docs/maintenance/t13-pq.md)。
- `e313315cad` で読取検査と署名済み管理命令のオフライン再構成を追加。独立静的レビューの再確認で原本と設定、同期と再起動、接続復旧の3点の修正を確認。追加指摘のUTXO root・親状態サイズ・SHA256検査も反映。報酬出力と元の資産を取引IDで識別し、各1 sompi差を含む記録変更16件を拒否。4群の回帰25＋15＋11＋32件合格。読取専用CLIの再利用拒否2件とオフラインの拒否12件を別集計。レビューはソースのみ、最終の報酬検査差分は主担当が検証。
- ローカル証跡 `../evidence/account02` の `trial.sh` は実施条件の記録に限る。再送禁止。読取検査は `readback.sh`、前回の隔離出力の保全は `cross05-recheck.json`、再登録・更新拒否は `check-reuse.json`。操作と観測の原本は `../db/account02`。鍵・署名管理領域を外部送信しない。
- GPT APIは試験計画・署名前の予約・進行記録の順序・署名の再構成・手数料の端数・部分合格範囲に使用。10件すべて回答完了、入力1,739・出力14,096トークン、ツールの推定費用0.023254米ドル。出力は1,040〜1,886トークン。各件は `../evidence/account01/api/usage.json`。提案を実装・実測と照合し、独立レビューとは別に扱った。
- 次の重点は更新後の通常支出と旧鍵拒否、独立した復旧、Reorgと両IBD。起点を再利用するときは既存支出を反映済みの保存点に限る。並行する公開T12に変更なし。

### 2026-12-26 Native更新後の空DB同期

- 起点は `account02` の停止済みBlue 137。ノード・CLIは同一の `4d1a0bc8e8`。配信元だけを複製し、採掘なし・鍵なし・原時計固定・loopback限定。受信側の空DB3件（Archival 1・Pruned 2）を初回接続前にGenesisで照合。同期後は登録・更新の受理本文、認証した親と口座世代1、担保・手数料・旧来資産、元ownerのNative出力、DB識別子を比較する。全台停止・再起動後は接続前の先端と再接続後の同じ検査を要求する。
- 受信側3台のIBD本文取得と完了をログで確認する。剪定点はGenesis。剪定後の状態取込、Reorg、旧鍵支出・独立復旧とは個別判定。試験の起点は `../evidence/accountibd01`。

- `f8c8e37a6c` の初回は3台とも137本文を処理。実動で釣銭のoutpointを照合したが、保存されたのはcoinの内容のみ。再起動時は接続前の先端と再接続後の状態を検査。初回の記録は変更せず `bc4403557e` の検査を適用した。2回目は別の空DBで、outpoint・受取先を含む全記録と、再起動後・接続前の4台の独立照合を追加。

- `../evidence/accountibd02` は11時43分19秒から11時47分41秒、exit 0。初回接続後、全台再起動後の接続前、再接続後の3回で、4台とも選択・仮想DAA 68、世代1、同じ受理本文・根、担保・釣銭が一致。実記録の14変更をすべて拒否。審査指摘の欠落outpointとIBDログ混同を修正。ローカル証跡は両試験の `check.json` とSHA256リスト。剪定点以降の取込は対象外。
- 合成UTXOでのオフライン支出は初回のJSON配列表現を当該codecの空hex文字列に修正。登録・更新・復旧後の3署名を受理、旧世代・異なる原資・domain等31件を拒否。鍵は使い捨て。実支出の確認には含めない。詳細は[PQ検証表](docs/maintenance/t13-pq.md)。
- この段階のGPT APIは `../evidence/accountibd01/api/usage.json` の11件。設計、IBDの誤判定、形式エラー、負例、次の分岐試験等。入力1,452・出力14,137、推定0.023206米ドル。全件回答受領。剪定実行に関する評価は実測に基づき保留。

### 2026-12-26 Native口座の分岐追随

- 経路は短い空枝から登録済みの枝への自然選択。共通点Blue 127の `cross03` には署名・支出を行わない。空枝は原本に触れず、`63dc969a6b` の既存実行物でDBの冷間複製に通常のheartbeatだけを許可し、同一Genesisで別の空サフィックスを作る。時計の原点・100倍上限・Native発効条件は原会期と同じ。鍵と署名管理領域は複製しない。
- 空枝を通常停止後、`4d1a0bc8e8` で正規枝の `account02` と空枝の複製を起動し、接続前に各選択点・原資・口座の状態を記録。接続後に実際の除去・追加経路、受理、保存点、再起動後のDB・状態を照合する。強制選択、登録・更新の再署名、取引送信、原資の再使用は行わない。空枝の取り消しと有償責任の取り消しは別判定。

- 空枝 `emptyfork01` は `36fa3bf8bd`、終了コード0。共通点から4個のheartbeatを追加しBlue 131、DAA 65で停止。両枝の起点、別の先端、元の9出力を照合した。
- `74cd0f09fc` の `accountreorg01` を11時52分59秒〜11時57分22秒に実施し、終了コード0。4台ともArchival設定。3台が各4ブロックを除去、10ブロックを追加。選択点Blue 137、DAA 68、鍵世代1。旧先端の非選択、登録と更新の各1回の受理と根、原資の消費、釣銭、元の担保を接続後、再起動後の接続前、再接続後に照合。取引を含む枝の取消しは未実証。
- 独立静的レビューで元の保存点との照合漏れと時計・浅い分岐の境界の検査漏れを確認。`c0552f8937` に共通検査を実装し、元の観測記録を読み直した。両指摘の解消を静的に再確認。修正後の新規実走や独立した実行監査は未実施。対象回帰37＋15＋11＋32件、記録の変更19件の拒否、既存のIBD記録再検査に合格。
- `../evidence/accountreorg01` の `trial.sh` は実施条件、`readback.json` と `mutations.log` は事後検査。GPT API提案の状態差分比較には、既存の読取記録を使用。`compare.py` でIBDと分岐追随の計24件を比較し、同じ選択状態を確認。元の署名済み履歴に依存しており、履歴から独立した復旧は未確認。詳細は[PQ検証表](docs/maintenance/t13-pq.md)。
- 分岐試験のGPT APIは記録の検査、欠落の検出、実測範囲の評価の3件。入力388、出力2,731、推定0.004526米ドル。全件回答受領。使用記録は `../evidence/accountreorg01/api/usage.json`。試験・APIともに公開有効化の判断には使用しない。

### 2026-12-26 Native管理取引の浅い巻戻し

- 目的は登録・更新の両方を含む枝から空枝への移行。元の有償Job・Courtの取消しとは別の試験である。対象はNative専用、発効DAA 64、EVM PQ無効、同一Genesis、4台のArchival、実行物 `4d1a0bc8e8`。原本のDB、署名journal、鍵、初回Finalには変更なし。
- 分岐選択は `palw_reorg_shallow_ghostdag_win_v1` と `PALW_REORG_SHALLOW_TIE_DAA_V1` を参照。経済的に同値のときに許容する浅い分岐の上限は旧選択枝から共通祖先まで2 DAA。元のBlue 137は68−65＝3で範囲外。更新受理直後のBlue 136は67−65＝2。先端の重みと選択DAAを実装が判定する。起点の確定を当選・選択の保証に使わない。
- `longfork01` は `52f4068273`。12時02分19秒〜12時10分35秒、終了コード0。`cross05` の冷間複製から通常heartbeatを10個追加し、Blue 141・DAA 70で停止した。専用時計を108回進めた。4台での起動、全中間点、採掘停止後、各DBの再起動を照合。元の発効試験と明確に分離し、親指定なし・別の親の両方を拒否した。
- `prefix01` は `6caa632758`。原会期の最後の時計とBlue 131の時刻差8,999,999 msで3台のisSyncedがfalse。履歴の投入前に通常の終了処理で中止、制御側exit 1。実行中の時計を戻していない。
- `prefix02` は `87fbebee96`。12時08分32秒〜12時10分48秒、終了コード0。独立した複製で読取元は原会期の最終時刻、受信側はBlue 136までの最大時刻を満たす最初の記録済み時計を採用。読取元は未接続。3台に対し既存のBlue 132〜136の5本文を順に通常検証・伝播し、選択経路、署名込みハッシュ、両受理、鍵世代1、釣銭を照合した。署名・取引送信を行わず、履歴のブロック中継だけを実施した。
- 独立静的レビューで分岐深度、時刻上限、中継前の記録と受理後観測、複数台で同じ中間rootが欠落する場合を点検。`40caec4cf2` までに各中間点の時計制約、旧枝の再起動直後の選択記録、再生ヘッダーと元の空枝への照合を追加した。独立復旧の通常経路を[PQ検証表](docs/maintenance/t13-pq.md)に記載。停止から後継発効と独立支出への接続はP0。

- `accountundo01` は `40caec4cf2`。12時11分08秒〜12時15分39秒、終了コード0。元の読取点とDBの識別子を確認し、接続前に3台が登録・更新済みのBlue 136であることを再確認。通常接続により各5ブロック除去、10ブロック追加。4台で未登録・元の手数料用出力・元の担保と財源が一致。再起動後の接続前と再接続後にも同じ値。独立静的レビューでは上記の指摘の解消を再確認した。実行監査と最終の起動引数比較は主担当。
- `f5241b874f` で原会期の実行物・経済設定のパスも読取検査に接続。対象回帰は41＋15＋11＋32件合格。実記録のメモリ上の変更28件を拒否。IBD・逆向きのReorgの既存結果と一致。記録は `../evidence/{longfork01,prefix01,prefix02,accountundo01}`。各 `trial.sh` は実施条件の記録で、既存DBへの再実行は禁止。読取手順は[PQ検証表](docs/maintenance/t13-pq.md)。
- GPT APIは設計・履歴再生・時計差の原因・異常例・復旧手順・実測評価など10件。入力1,409・出力14,192、推定0.023275米ドル。全件回答受領。発効条件と選択可否は実装・履歴から判定した。初期案の先端のままでは浅い分岐の条件に届かないため修正。独立レビューの件数には含めない。使用記録は `../evidence/accountundo01/api/usage.json`。

### 2026-12-26 所有者の復旧申請の隔離試験

- RFC-0001 §11.5.1、PQ-I04・PQ-14。[復旧の接続状況と試験範囲](docs/maintenance/t13-pq.md)を参照。隔離したRustライブラリの状態遷移を対象とした。独立静的レビューの指摘により、取消・確定後に受理位置を保持し、別枝の同じ復旧結果へのundoと同ブロックの逆順再申請を拒否。修正後の負例を含めて再レビュー済み。
- 固定版 `40f87091d668fb4162c99d22addb4380ad201038`、macOS arm64、rustc 1.93.0。既存targetを再利用し、commitの事前検査後に `misaka-pq-auth --lib` をオフラインでビルド。終了0、36.81秒、試験実行物のSHA256は `dcdc1f05c6f32580f3583c9a0d5ab5447c1181b7080fa824c8696ba83c18d55f`。申請・待機・取消・確定・再編の新規7件を含む全25件合格、除外0件、393.61秒、終了0。RFC・ADR各20件と経路33件の静的検査を通過。文書全体の検査は既存の114件と同一の失敗が残る。通常搬送、実際の資格と後継鍵の検証、feeとの一括保存、実ノード復旧のP0は継続。
- GPT APIは公開可能な抽象仕様からRustの実装案、回帰試験案、仕様上の境界の評価を取得。受理位置の照合、期限の両端、整数上限付近の算術を現行型に合わせて統合。`gpt-6.3-astra` で実装と限定手数料の会計レビューはxhigh、試験・仕様評価はhigh。4件完了、入力1,310、出力36,057（推論20,240を含む）、推定1.452760米ドル。支払者別の期待値5行を `fee_examples.py` で算術照合。台帳への接続は未実施。API用ツール `da72066547` の回帰7件合格。証跡は `../evidence/ownerwindow01/` の `settings.json`、`run01/`、`test.sh`、`pq-auth.log`、`api/usage.json`、`api-tests-t13.log`。

### 2026-12-26 復旧申請・取消・確定の実署名

- 隔離版 `c45807c80a6c228db86b9eb5239be382a3d0f8ce`、macOS arm64、rustc 1.93.0。既存のtargetと依存を再利用し、commit検査後に `misaka-pq-auth --lib` をオフラインビルド。終了0、4.12秒。試験実行物SHA256は `518f784fb65122b0d78cd672828888718e48fe196455f4a2e2dd5c1c89c755e4`。
- 全26件合格、失敗・除外0件、406.20秒、終了0。`verify.py` で前回の25件と新規の `signed_recovery_rechecks_credentials_and_binds_settlement_to_the_selected_request` が試験一覧と実行結果の両方にあることを照合。試験用の固定seedで平時同意と取消鍵の所持、本人・新鍵による申請、取消、再署名による確定を検証し、別枝の受理位置への署名転用を拒否、両経路で適用前に復元。RFC・ADR各20件と旧経路33件の静的照合は合格。文書全体の検査で既存114件の失敗は同一。
- [実署名と通常搬送の照合](docs/maintenance/t13-pq.md)を参照。独立静的レビューで検証後の資格失効時に古い変更を適用できる点を指摘。外部からの順方向適用を `Selected::apply` に集約し、失効後に再検証して拒否する負例を含めて再レビューした。旧一段階復旧と後継SLH鍵の識別処理だけを共通化し、旧署名domain・wire・DBは維持した。
- GPT APIで実装案・回帰試験案・通常搬送との接続条件を確認。固定長フィールドの連結、資格喪失・署名長・分岐・両端の回帰を採用した。APIは3件完了、入力953・出力47,012（推論22,881を含む）、推定1.888104米ドル。証跡は `../evidence/ownerproof01/` の `api/usage.json`、`settings.json`、`run01/`、`test.sh`、`pq-auth.log`、`boundary.json`。通常の限定費用との一括反映、実ノードの独立復旧、Linux確認は未達。

### 2026-12-26 分担先をGPT APIに統一

- ローカル操作は主担当1名。子エージェントの起動と再開を終了した。開発元と隔離用の両方で `tools/agent_graph.py` の8件の試験に合格し、各用途の依頼本文が異なり、過去の会話やツール実行の指定を付けないことを照合。Graphの変更は同時Agent数と監査用Agent数だけで、独立監査を含むゲートは維持。
- `review` で分担規約、`investigate` で所有者復旧の受理資料を確認。2件完了、入力290・出力1,057（推論461を含む）、推定0.044600米ドル。利用記録は `../evidence/apionly01/api/usage.json`。API回答を独立監査に数えない。復旧搬送の接続時には、同じ初期状態と同じ本文で支払者署名だけを変え、拒否時に支出・口座変更・受理索引がすべて不変となることを照合する。この時点で未実施だった差分試験の結果は次節に記録した。

### 2026-12-26 7席の停止・後継決議から有償の所有者復旧へ

- 仕様・入口・会計・拒否時の不変条件・残件は [PQ-I04・PQ-14の試験記録](docs/maintenance/t13-pq.md) に記載。申請本文を固定して支払署名だけを変える差分試験を含む。隔離テスト用の費用witnessは32,480 B。専用タグと署名domainを使い、既存のV1・V2と通常の上限を維持した。
- Mac arm64、rustc 1.93.0、固定ソース `14cc3382d373715e36eaaff665a375afbe7afe1e`。事前のブランチ・detached HEAD・linked worktree・packed refsと実HEADの照合後、`cargo test --offline --locked -j4 -p misaka-pq-auth -p kaspa-consensus-core -p kaspa-consensus --features kaspa-consensus/private-integration-config,kaspa-consensus/evm --lib --no-run --timings`。既存の隔離targetを再利用し、SLH署名を繰り返す試験用にfips205・keccak・sha3をopt-level 3に設定。全フラグ・版・lockは `../evidence/ownerfee01/run06/build.json`。終了0、約707秒、監視中の実空き最小19.76 GiB。ノード配布版の生成は含まない。
- 同一版の対象84件が合格。所有者復旧1件（43.00秒）、取引検証等38件、合意コアのPQ口座19件、pq-auth全26件。別枠の `private_moe2_three_process_registration` は通常と `MISAKA_TEST_MAS1_RULE_STOP=1` の2通りで合格。各回3プロセスで3署名の停止理由、市場継続、枝から外れた停止の拒否、巻き戻したtip・rootと担保100,000,000 sompiの復元を照合した。旧契約の互換試験は新規有償Jobの実績には含めない。
- 失敗と再検証を分けて保存。run01はラベル型、run02はMAS1の削除済み変数参照でビルド失敗。run03は旧予約の期限切れと消費済みの期待理由を修正。run04は旧Court試験でML-DSA-65の署名を現行の固定長へ変換できず失敗。試験用の鍵生成・署名をML-DSA-87に揃えて型で照合し、登録鍵・期間・見積もりの読み戻しを追加。run05は未コミット差分を事前検査が拒否したためコンパイルせず、試験修正を固定したrun06で再確認した。旧契約の受理条件は変更していない。
- GPT API 5件完了。実装・合意はxhigh、試験・障害分析2件はhigh。入力906、出力28,710（推論20,892を含む）、推定1.155648米ドル。仮状態での検査、釣銭衝突と巻き戻しの負例、予約の厳密な境界、試験用署名の型合わせを採用。主担当が現行ソースと照合して実装・試験した。独立監査は未実施。
- 証跡は `../evidence/ownerfee01/` の `api/usage.json`、`run06/{probe.log,artifacts.json,timings.html,resources.jsonl}`、`{owner03,consensus3,core3,auth3,registration3,registration_rule}/{config.json,test.log,exit}`、`verify.py`。SHA256は順にkaspa-consensus `d913581b6618d407905328d87e97b318ab7f77fa9d9f35487ef6bf06a41f41c9`、kaspa-consensus-core `efa7c285eaedda8440797eef5a230dcabd18b28c53efac343edc05da283e9e3a`、misaka-pq-auth `0c5b932317a311397679c2f0e84b3e1580a9b3d648645ccece7459cba555f074`。Linux、永続化、通常経路と実ノードでの復旧は未確認。

### 2026-12-26 所有者復旧の登録・支払い・プロセス終了後の再開

- [PQ-I04・PQ-14の保存と再生](docs/maintenance/t13-pq.md)。実装 `5f2acc5be9c101eb7d9bda9cf71db775e8f578de`、macOS arm64、rustc 1.93.0。前節と同じ3パッケージ・機能・共有target。run01は試験専用の依存を保存モジュールから直接参照してE0433。隔離用の合意コアから型と長さを取得するよう修正した。run02でGit fixture・HEAD・lock・成果物SHA256を照合。ビルド終了0、約709秒、監視中の実空き最小19.75 GiB。
- 申請保存直後の終了・再読・取消・確定・逆適用1件（80.08秒）、取引検証等38件、合意コアPQ口座19件、pq-auth全26件、合計84件合格。別枠の旧契約はBftSafetyStopとRuleDisabledの両方で3プロセスの状態・担保復元が一致。初回登録67,119 B、申請7,961 B、取消7,805 B、確定7,877 B。保存前の登録情報と支払許可は独立した入力として扱った。
- GPT APIの実装案と試験案が各1件完了。入力335・出力28,982（推論17,094を含む）、推定1.161960米ドル。同一バッチへの保存、認証済み原本の再生、全行と原資の照合を採用。手元で既存の署名方式・検証器・DBに統合した。独立監査は未実施。
- 外部証跡 `../evidence/ownerdb01/` の `run02/{build.json,probe.log,artifacts.json,timings.html,resources.jsonl}`、`{owner01,consensus3,core3,auth3,registration3,registration_rule}/{config.json,test.log,exit}`、`api/usage.json`、`verified.log`。保存時の試験実行物との一致は `python3 -B ../evidence/ownerdb01/verify.py`、対象試験の再実行は同じソース・実行物で `bash ../evidence/ownerdb01/reproduce.sh`。T13のLinux、実ノードでの登録・再編・IBD、後継支出、独立回と長時間運転は未達。

### 2026-12-26 旧枝の全決議の再生と登録の巻き戻し

- [PQ-I04・PQ-14の登録と枝変更](docs/maintenance/t13-pq.md)。固定版 `4e256c716495c6094739e78f20f276a474cf990f`、macOS arm64、rustc 1.93.0。前節の3パッケージ・機能・共有targetを継続使用。事前のGit fixtureとHEAD照合後、ビルド終了0、約707秒、監視中の実空き最小19.73 GiB。kaspa-consensus試験実行物のSHA256は `02675f573a8a1eff67304e603430e21e09a98a6ff7caa2501ce4d0924a3fb065`。
- 申請保存直後の終了、投票前からの再実行、別枝の待機期間と確定、登録解除を同じ試験で確認（91.11秒）。計12取引と登録を巻き戻すバッチは1,407 B。1 B不足、署名違い、欠落・順序違いで拒否し、バッチ破棄後も全行が一致。100,000,000 sompiの復元と他の行の保持を確認した。取引検証等38件・合意コアPQ口座19件・pq-auth全26件と合わせ84件合格。別枠の旧契約はBftSafetyStop・RuleDisabled両方の3プロセスで一致。
- GPT APIは実装案・回帰試験案各1件完了。入力323・出力17,366（推論12,772を含む）、推定0.697224米ドル。元の選択状態からの再検証、異常時のDB全行の比較、別枝の署名・期限境界を採用。支払署名の対象は現行ソースと照合し、同一の署名済み申請を両枝で使用した。独立監査は未実施。
- 証跡は `../evidence/ownerbranch01/` の `run01/{build.json,probe.log,artifacts.json,resources.jsonl,timings.html}`、`{owner01,consensus3,core3,auth3,registration3,registration_rule}/{config.json,test.log,exit}`、`api/usage.json` と `verified.log`。保存試験実行物は `python3 -B ../evidence/ownerbranch01/verify.py`、再試験は固定ソースで `bash ../evidence/ownerbranch01/reproduce.sh`。実ノードによる枝選択・Reorg・IBD・後継口座の支出は引き続き未達。

### 2026-12-26 復旧確定後の送金と逆適用

- [PQ-I04・PQ-14の部分確認](docs/maintenance/t13-pq.md)。固定版 `073ea6d874674d2b84d43bbf461a5b1c62f0911f`、macOS arm64、rustc 1.93.0。前節の共有target、3パッケージと機能を再利用。試験ビルド717.23秒、最低空き19.39 GiB。対象84件と旧契約の3プロセス試験2件が合格。
- 隔離専用の後継鍵でDAA 90に送金。98,600,000 sompiを別宛30,000,000・釣銭68,500,000・手数料100,000に分けた。1,259 Bのバッチで保存し、DB再開と逆適用を確認。選択状態を試験ホストに依存する。実ノード、Reorg・IBD、複数入力・連続送金と独立レビューは未達。
- GPT APIの実装案と試験案が各1件完了。入力306・出力22,788（うち推論13,596）、推定0.913968米ドル。試験用の鍵方式はRFC-0001に従いSLH-DSA-SHAKE-256sを使用した。
- 証跡は `../evidence/ownerspend01/` の `run01/{build.json,probe.log,artifacts.json,resources.jsonl,timings.html}`、`{owner01,consensus3,core3,auth3,registration3,registration_rule}/{config.json,test.log,exit}`、`api/usage.json` と `verified.log`。保存実行物の照合は `python3 -B ../evidence/ownerspend01/verify.py`、同じソースと実行物での再試験は `bash ../evidence/ownerspend01/reproduce.sh`。

### 2026-12-26 T13開発の分担と後継送金の枝切替

- この担当はT13の開発・試験コード・静的検査に専念する。Linux側の監視・操作やバイナリ作成は担当外。作成済みの別版の実行結果を今回の実測には計上しない。
- [後継口座の連続送金と枝の切替](docs/maintenance/t13-pq.md)。固定ソース `557954782cd5096a4363ac2b1070788935e8cd6a`。選択履歴の共通部分を再生し、旧枝と新枝の差分を1バッチに集約。登録の逆適用とUTXOの差分計算を共有。2入力・連続3送金、共通1件と置換2件、書込直後の異常終了、枝を戻した際の全行照合を試験に追加した。
- macOS arm64、rustc 1.93.0。前節の依存70件と同じ機能を使い `kaspa-consensus` の `--test --emit=metadata` で型検査合格。初回はCargoの参照先、次は検査結果の一時出力先を修正した。実行物は作成していない。追加試験、実ノード、独立レビューは未実施。
- GPT APIの実装案と試験案が各1件完了。入力362・出力38,187（うち推論18,903）、推定1.530376米ドル。最終状態間の差分保存と独立した期待値の検査を採用。受理順序はブロック内の位置として扱い、署名は既存のSLH-DSA-SHAKE-256sを使用する。
- 証跡は `../evidence/ownerswitch01/` の `types03/{check.json,type.log,exit}`、`api/usage.json` と `verified.log`。保存した型検査と固定差分の照合は `python3 -B ../evidence/ownerswitch01/verify.py`。同じ依存がある環境での型検査は `python3 -B ../evidence/ownerswitch01/typecheck.py types04`（未使用の出力先を指定）。

### 2026-12-26 選択親の原資検査と通常処理の共通化

- [PQ-I04・PQ-08の原資検査](docs/maintenance/t13-pq.md)。固定ソース `5d005ec41a08905c22b6f9337c85e189e1ca2fec`。委員会費用・所有者操作・後継送金の全入力に、選択親と処理中のUTXO差分、Bond、burn、Escrow、役務原資、報酬拘束の照合を追加した。処理中の選択状態を提供する実ノード側の入口は未接続。
- macOS arm64、rustc 1.93.0。既存の依存70件を使う試験構成の型検査に合格。通常の2か所で拘束フィルターの各11項目と報酬の判定式を変更前後で静的に照合した。追加試験の実行・独立レビュー・実ノードでの資産保全は未確認。バイナリは作成していない。
- GPT APIの実装案と会計条件の検討が各1件完了。入力296、出力34,172（うち推論20,612）、推定1.369248米ドル。全入力の照合を手数料計算に先行させ、役務決済の例外を除外した。実ソースを渡した独立監査には計上しない。
- 証跡は `../evidence/ownerfunds01/` の `types01/{check.json,type.log,exit}`、`api/usage.json`、`verified.log` と `compare.log`。固定差分の照合は同ディレクトリの `verify.py`、通常経路と3入口の静的比較は `compare.py`。

### 2026-12-26 T13の復旧原資と申請通知

- [RFC-0001 §11.5.1・§11.6の部分実装](docs/maintenance/t13-pq.md)。`8245a77988` で仮想先端・署名試行・実候補の拘束判定を共通化し、MOE3引落しとBridge預入を復旧原資から除外。`89245cffed` で検証済み申請の通知を追加。`f788308b76` で未確定変更の除外、先端照合、ファイル置換、初回の所有者照合を追加した。`603169bac3` でCLIに独立した選択先端との照合を追加した。
- macOSの既存依存70件を再利用し、隔離構成とEVMを含むRustの試験コードを3版ともメタデータ出力だけで検査。最初の検査で型の誤りを2箇所修正した。バイナリ作成とLinux操作は担当外。旧版の実行結果を計上しない。
- 通知CLIの合成回帰12件、既存のオフラインPQ回帰45件が合格。通知CLIの4並行読取では1件を出力し、再開後は0件。通知が旧枝から切り替わる途中の出力失敗では前回記録を維持する。
- 証跡は `../evidence/` 下の `fundingprojection01`、`ownernotice01`、`noticeaudit01`。各 `verify.py` が固定版・差分・依存・終了記録を照合。既存PQ回帰は `noticeaudit01/compat.log`、最終CLIは `noticetip01` 内の `unit.log`、`cli.py`、`cli.log`、`branch_cli.py`、`branch_cli.log` に合成試験結果と並行実行条件を保存。
- GPT APIは6件完了。入力1,018、出力93,718（うち推論51,386）、合計94,736トークン、推定3.756864米ドル。工程・送信内容のhash・完了状態と内訳は各 `api/usage.json`。選択状態が揃わない原資の除外、履歴からの通知生成、初回照合、撤回直後の失敗試験、公開先端との照合に反映。公開可能な仕様・挙動の相談であり、独立監査は未実施。
- 次は実受理ループのDNS・報酬状態の供給と、選択先端の更新から通知観測処理への接続。Rust実行試験、4ノードでの停止から後継支出まで、IBD・再編時の保全、UIへの通知、公開判定は未完了。

### 2026-12-26 T13の受理時点での復旧原資検査

- [RFC-0001 §11.6の受理位置照合](docs/maintenance/t13-pq.md)。固定版 `4ec0d0678576fb1929847011a713b40bfc57e2dc`。通常DNSの宣言投影をブロック単位の読取りに変更した。隔離Devnetでは候補本体と各マージ元の処理直前に、当該時点の原資・宣言・報酬拘束を確認する。原資検査だけで復旧を適用しない。
- macOS arm64の既存依存70件を使い、隔離構成・EVMを含むRust試験コードの型検査を54.84秒で終了。警告0。Rust試験実行、通常構成の別検査、実ノード、独立監査は未実施。収録ブロックと受理ブロックが異なる場合の署名・手数料・原子保存と逆適用は未接続。
- GPT APIは実装案と合意条件の検討の2件が完了。入力340、出力34,020（うち推論22,354）、推定1.363520米ドル。取引本体を複製しない宣言投影と、後続の受理時に原資を読み直す方針を照合した。証跡は `../evidence/selectedlocks01/` の `types01`、`verify.py`、`verified.log`、`api/usage.json`。

### 2026-12-26 T13市場の搬送頻度の比較資料

- [公開Testnet12のEXEC実測](docs/maintenance/t13-exec-market-pace-20261226.md)。公開版 `a8144cc6ac`。120本のヘッダーは毎秒、正規マージ先は同一Heartbeat。公開RPCの累計受理は4.250秒の観測間隔内に0から120。独立した非coinbase取引IDは1件。実時間での毎秒約定は未実証。T13の測定では重複・初回観測・正規受理・約定を分ける。

- [T13毎秒搬送設計案](docs/rfc/proposals/RFC-T13-Exec-Market-1s.ja.md)は未採択・未発効。[既存隔離Devnetの測定](docs/maintenance/t13-exec-devnet-20261226.md)では4台と8台で各120秒、Heartbeatが51本と42本、EXECはともに0本。実時間の1 BPSは未達。次は新profileの認証時計・未来割当・通常PALW取込み容量を確定し、実時間の有負荷窓で生成から全台の注文・取消・約定・残高まで追跡する。加速時計の実績はTX-01〜09に使用しない。

### 2026-12-26 T13 EXEC毎秒搬送の隔離生成担当

- [RFC-0014改訂案](docs/rfc/0014-exec-schedule-and-capacity.md#t13-exec-realtime)、[RFC-0016観測契約案](docs/rfc/0016-position-market-and-rewards.md#t13-market-latency)、[実装境界と試験](docs/rfc/proposals/RFC-T13-Exec-Market-1s.ja.md)。基準 `b91627fc06`。隔離生成担当で明示した `--paid-exec-realtime` だけに適用。現在roundの単一親の許可、期限再検査、テンプレート再選択、同じ親で送信済み指値の2 round保留を接続した。64枠表の最大連続数は63。現行の制御予約と承認は変更しない。
- `../evidence/execimpl01/` の `types02/` でmacOS arm64・rustc 1.93.0・既存依存のprivate-integration-config構成を使い、生成補助の試験コード、kaspad_lib、隔離起動入口のメタデータ型検査を実施。すべて終了0。暦の境界はコンパイル時に評価。ライブラリの変更対象外に警告22件。EVM・加速時計を含む候補のビルド、Rust試験の実行、独立監査、新規実動は未実施。Pythonの測定・容量回帰13件合格。設計検査20 RFC・20 ADR合格、旧経路33項目は静的照合のみ。文書全体検査の既存114件は基準と同一。
- GPT APIは実装検討・重複抑制レビュー2件完了。入力283、出力30,972（うち推論13,538）、推定1.241144米ドル。`api/usage.json` と照合。別producerの未確定注文は抑制しない。再送機会の遅れを実測する。
- 次工程はHeartbeatなしでの認証時計と先行公開の進行、予定供給の不足時の復帰、通常PALW取込み量、約定・残高の撤回可能な通知と署名ID別計測。候補実行物が揃ったら `palw_round_producer::realtime::tests` と既存の署名journal回帰を実行し、隔離4台以上の非加速・実注文で確認する。公開発効と1秒ごとの売買成功は未判定。

### 2026-12-26 T13のEXEC取込み側の候補選択

- 基準 `00c7a9fc7a`。[隔離annexの実PALW候補選択](docs/rfc/proposals/RFC-T13-Exec-Market-1s.ja.md)で親台帳の取込み済みIDを先に除外。候補保存は上位32件に制限。通常検査を通した単一指値の重複を後回しにし、余り枠で再び検査対象にする。一般の受理条件、実効順序、手数料、過去の署名と履歴、公開発効点は維持。
- `../evidence/execimport01/` の `types01/` にmacOS arm64のRust試験構成メタデータ検査（既存依存70件、終了0、警告0）。追加4試験は型検査のみ。非加速時計・新実行物での正規取込み、残高、再編・IBD、独立監査は未実施。進行中の既存隔離会期は2台5秒間の読取りでEXEC 0件、割当標本0。今回の候補の試験には数えない。
- `compare.py` は保存した120本の時刻・hashだけを借りた独立Python試算。全件が適格な独立先端で、取込み済み先端が残り毎回8件を取り込める仮定では、旧方式は32件で停止、変更案は15回で120件。順位の4,000比較と独立な適格性の5,000比較が一致。実ノードの再生、取引認証、複合的な容量・会計検査の代用にはしない。GPT APIレビュー1件、入力164、出力6,561（うち推論536）、推定0.263752米ドル。

### 2026-12-26 T13の合意時計とReady直後のJob供給

基準 `a6ad9c9281`、隔離Devnetの最小検証GC2。[RFC-0014 §9.1](docs/rfc/0014-exec-schedule-and-capacity.md#t13-clock-separation)・[ADR-0014](docs/adr/0014-exec-capacity-and-consensus-clock.md#t13-clock-separation)を参照。証跡はworktreeの隣の `../evidence/clocks01/` に保存。署名domain・原期限・DB・wire・公開網・既存会期の設定は変更しない。

| 対象と入口 | 保存・再検査・期待結果 | 判定 |
|---|---|---|
| Lease、Job、採掘周期の `fast_jobs::inclusion_clock` と `FastFinalProfileV1::consensus_time` | 選択親のヘッダ、SCHEDULE IDと起点、同一親のcursorを検査。VSSの遷移・復元、Original支払、自然当選窓も経過msから同じ絶対時刻を得る。過去周期の再発行なし | 重複した投影を統合。基準版で周期飛越とundoを試験。新規境界試験は型検査 |
| TB1の `selected_edges::Clock`、独立Jobの `JobSource::supply` と `selected_offer_ready` | 選択辺は親子1組で1、旧Blue指定は保持。独立Jobでは親で両Readyを確認し `palw_tb1_candidate_clock` の実候補で受付・手数料・期限を判定。初回、保留の復旧、再送の各入口で親と世代を確認、同一親の候補差替えも再検査 | 以前は親Blueを候補に渡しReady直後の1辺が常に不適格だった。隔離v2で修正。署名済み外限内の全段階の収録は未実証 |
| Fenceと旧期限の `palw_fast_final600_at`、`fast_job_window`、`fast_cycle::sweep` | 元の発効DAA、独立役務の原外限、カバレッジと未決義務を照合。期限切れ時に旧権限を再利用しない | 維持。長期停止での後継同意・資金・容量は要実証 |
| `court6h::open_native_supply_window`、`current_clock`、`moe3_award/gc2_settlement.rs` | 公開窓の成立、元の枝の時計、正の後続仕事の確認と復元を分離。復旧辺だけで成熟させない | 基準版で窓・未公開・再編・確認を試験。停止中の異議搬送は未実証 |
| `body_validation_in_context.rs`、`quote_fast_job_economics`、`minimal_review_nominal_reward`、`moe3_order/batch/mdc.rs` | Heartbeat自身の補助金ゼロ。最小検証の名目額は受付時の予算と実CCU。MDC試行は選択時計の上限と元のDAA成熟を区別。旧通常報酬の `calc_block_subsidy` はDAA表 | 発行表は未移行。新しい時間制上限は初期在庫・丸め・移行規則の固定と生成・検証・再生の一致が必要。Heartbeat頻度別の実発行比較は未実証 |

- `selected.json` は稼働中の別の加速隔離会期を読み取り専用で観測。再現手順は `python3 -B scripts/ops/t13_selected_clocks.py --edges 24 42802 42812 42822 42832 42902 42912 42922 42932`。移動中の先端から3辺戻した終点を固定し8台の同一親子列とcoinbaseを比較。Blue 2992→3016、DAA 1495→1507、24辺すべてHeartbeat、DAA不変12辺、自身の申告補助金の和0。ヘッダ差2,880,008 msは壁時間でもSCHEDULE経過値でもない。過去のTB1失効の原因、実発行額、変更後の運転成績はここから判定しない。
- macOS arm64。保存済み `073ea6d874` のSHA256一致の試験用実行物でcore 58件・consensus 22件合格。`kaspa_consensus.log` の初回stack overflow後、同じ対象を `RUST_MIN_STACK=67108864` で完走（`consensus-retry.log`）。新ソースは `core01`（試験構成・EVM）、`worker01`（非EVMライブラリ・隔離入口）、`worker02`（追加の候補差替えを含む時計試験）で既存依存を用いたRustメタデータ型検査のみ。ライブラリの22警告は前回と同一。新しいRust試験の実行・統合ビルドは未実施。Pythonは `python3 -B -m unittest discover -s scripts/ops -p 'test_t13_*.py'` で29件合格。設計文書検査合格、旧経路33項目は静的照合のみ、文書全体の既知114件は差分なし。
- 設計と試験のGPT API照会2件完了（`api/usage.json`、21,088トークン、推定0.833408米ドル）。独立実装監査ではない。次の固定候補では `heartbeat_density_does_not_create_cycles`、`independent_round_joint_ready`、`fast_cycle::jobs::clock::tests` を実行し、非加速の疎密2系列で受付直前・直後、停止、復帰、再起動、再編、IBDを比較する。各系列で認証済み経過ms、実際のJob受付、期限別残り容量、Courtと成熟、発行sourceと実出力を照合する。公開発効は対象外。

### 2026-12-26 T13連続注文の選択枝照会と市場時計の遅れ

基準 `833cee7681`。前回の時計分離は実装・証跡あり。今回の[選択枝の連続注文照会](docs/rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#t13-order-observation)は有償隔離Devnetのlisting profile限定で、公開網の発効、資金操作、署名、取引の適用規則、DB形式を変更しない。記録は `../evidence/orderclock01/`。

- 選択後の入口は `getPalwFenceSchedule` の `moe3-continuous-order-v1`、`TIP/ORDER`。同じpost-stateから、`continuous_order_snapshot` が連続注文履歴、残注文と順位、拘束、解放、手数料、同一モデル・所有者のウォレット残高を読む。復元側の `venue::audit::verify` と数量、終端、資産保存の検査を共有し、両辺の算術失敗を一致と判定しない。読取で約定列全体を走査しない。オークションと不在の応答を区別しない。
- `moe3_order/batch.rs::advance_at` はSCHEDULE時刻を市場の前回cursor＋契約上限までに制限する。MDC試行の経過値はこの時計に依存する。発行表を変更せずに市場の起点、経過、遅れ、上限を観測可能にした。同じ最終経過値だけでは同じ有効市場時間を保証できない。疎密比較では成熟DAAとこの遅れを別々に残す。新規の発行規則で同じ経過と同じ仕事に対する上限の不変性は未実証。
- macOS arm64。既存依存と同じtoolchain・lockで、変更後coreからRPC試験構成まで19件を順にメタデータ型検査（`types01`）、core試験構成を別検査（`core01`）。すべて終了0。既存実行物の対象回帰はcore 39件とRPC 7件合格、別設定の市場負荷2件はignored。新しいRust試験の実行、配布用ビルド、独立監査には数えない。GPT API実装検討1件21,498トークン、推定0.853168米ドル。前回の別照会 `../evidence/execorder01/api/snapshot.answer` も参照した。
- `python3 -B -m unittest discover -s scripts/ops -p 'test_t13_*.py'` は39件合格。さらに `node peers.cjs < fixture.json`（両ファイルは証跡先、実行位置はリポジトリ直下）でローカル模擬WebSocket 2台と実際の監視CLIを接続。部分約定→root不一致による撤回→低いDAAで未約定へ戻る→不在→取消の5応答を照合（`loopback.jsonl`）。実ノード性能の証拠にはしない。設計文書と旧経路33項目の静的照合、全体の既存114指摘との比較を実施。
- 既存会期8ポートは接続不可（`peers.log`）。新しい実行物で `native_last_round_partial_fifo_restart_and_boundary_reorg` と `continuous_order_is_exact_and_never_reads_public_state` を実行し、非加速Devnetの正規注文・取消・同一IDの分岐切替、restart、IBD、実残高と実際の通知遅延を検証する。EXEC受信直後の未選択候補の表示と選択後の表示を分離する。毎秒生成、自然当選間の供給、発行上限比較の合格判定は保留。

### 2026-12-26 T13 EXECの同一秒の再照会と時計観測

基準 `bf71bb473b`。隔離Devnetの既存annexと明示指定した生成担当だけで[予約前に空だった候補](docs/rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#exec-recheck)を再照会する。原点の異なるroundとslotを区別し、親の時計、候補DAA、処理結果を別に記録。既存の公開設定、署名domain、資産会計、DB、slot・roundの永続記録には変更なし。

- 入口は `palw_round_producer::worker`、mempool受付数、`palw_round_view_v1`。親と候補が同じなら空の後の新規受付、またはview取得不能時の1回だけ再照会。1秒最大5回。予約結果不明を含む生成エラーで同じroundを閉じる。再起動時は既存journalを使う。
- 証跡は `../evidence/execdispatch01/`。macOS arm64、private-integration-config、非EVM、既存依存で生成担当の試験・kaspad_lib・隔離入口のmetadata検査と定数評価が合格。Rust新規試験の実行は未実施。既存実行物で署名・再起動・排他等4件、PythonのT13対象46件（観測の合成7件を含む）合格。GPT APIの実装検討1回は21,349トークン、推定0.846696米ドル。独立監査は未実施。
- 次の候補で `palw_round_producer::realtime::tests` を実行。非加速の隔離網で空を観測した同一秒に注文・取消を送信し、親切替・時計停止・再開・予約直後の再起動を比較する。各担当の `TX09_EXEC_POLL` と生成hash、全台の収録・選択・注文・残高を別々に照合する。Heartbeatなしの供給、毎秒生成、実約定の遅延は未実証。

### 2026-12-26 T13独立Leaseの同意期限とJob復旧時の候補照合

基準 `db5b33f5e1`、[RFC-0006 §9.2](docs/rfc/0006-tb1-randomness-and-release.md#t13-first-child)・[RFC-0014 §9.1](docs/rfc/0014-exec-schedule-and-capacity.md#t13-lease-admission)・[ADR-0014](docs/adr/0014-exec-capacity-and-consensus-clock.md#t13-clock-separation)。証跡は `../evidence/jobresume01/`。公開設定、DB、wire、署名domain、元の時刻・費用・件数と要求署名数は維持する。

| 入口 | 期待結果と保存対象 | 判定 |
|---|---|---|
| `fast_cycle/clock.rs` の `IntakeClock`、`LeaseSource::draft_native` | 共通VSSの席・鍵・起点は選択履歴、同意期間は実候補。Blue飛越・同一DAAを許し、同一親でも候補差替えを再検査する | Job専用処理を共通化。新規予約の下限と上限、復旧上限、親子スコアの定数評価が合格 |
| `LeaseSource::sign`、`poll`、`receive`、`fundable` | 元のintent、同意、他席の署名、送信予算を保持。候補失効時は同意を増やさず、独立Leaseの復旧期間外は履歴起点を要求せず別の費用処理へ進む | 候補9→10の新規予約拒否と同一予約の復旧、19→20で停止、19への再編を新規試験に追加。実行未実施 |
| `JobSource::dispatch_window`、保留署名、`funded_fast_lease`、`funded_fast_job`、`CandidateGuard::for_resident` | 保留intentでの署名直前、費用予約、支払署名、送信前に再検査。候補世代は一時値。旧v1のtag・記録と公開の経路を維持 | 同一親・同一スコアでの世代更新と旧版の試験を追加。実行未実施 |

- `freeze02` のRust差分。macOS arm64で `rustc --emit=metadata`。非EVMの生成担当・隔離入口と時計試験は `worker02`、EVM・private-integration-clockを含むkaspadライブラリ試験全体は `test06` で型検査合格。後者は `wallet01/rust` の依存記録を照合し、別構成で上書きされたwRPCのメタデータと関連4ライブラリのメタデータを証跡内で再生成した。ログ `missing-env.log` のパッケージ説明不足はCargo.tomlの値を設定して解消。配布ビルドと新規試験実行は未実施。
- 既存の `4d1a0bc8e8` のkaspad試験実行物（`old.sha256`）で復旧・役務・署名・費用の27件、PythonのT13対象46件合格。GPT APIの実装検討1回、15,134トークン、推定0.597968米ドル。独立監査の合格には含めない。
- 次の候補で `fast_cycle::clock::tests`、`fast_cycle::leases::tests`、`only_isolated_v2_intake` と既存の対象回帰を実行する。4席で起点と候補の期限をまたぎ、予約直後の再起動、同一親での候補更新、再編、IBD、期限切れ後の別役務の送出を確認する。全署名の一致、費用予約の一回消費、実受理、次の独立Jobを追跡する。最後の確認と外部送出は不可分ではなく、実ノードの無人復旧は未実証。

### 2026-12-26 保存点再検証

- Mac arm64、rustc 1.93.0。対象回帰の固定版 `0699f924d52fe322c2cdbfa0f093fdd42b63487a` はRust 11実行物で616件合格、3件除外（要実モデルの保持再生、測定、表出力）。合意コア270件と、独立復旧・凍結・鍵世代・4席と7席の認可を含むpq-auth 18件を含む。全workspaceの回帰ではない。追加のRust 17件とOpenSSLの結果は上のPQ表を参照。
- ID04・19の追加削除を独立静的再レビューした。対象差分で旧契約・履歴復元の誤削除は検出されず。異種行混入時の拒否、QF1の署名済み投票意図から採掘拒否までの実動、残るIDの独立監査は別途必要。
- 実動版 `63dc969a6b63b801f7a25cd81cb0f642e809a810` は上記から試験・文書・検査スクリプトのみ追加。dev profile、EVM・private-integration-clock・paid-devnet。ノード SHA256 `d0f7a795b1cade6c3d43fc502db5c185423b3bd1a32218443d67b30688a0e836`、CLI `ab1f437f5de673bf1ebde2fac93bd2c7f7d1cda8f2bd454ebf4ddc89b844e9e6`。双方に40桁のcommitを確認。共有中間キャッシュから出力先だけを分離しT12側の両実行物のハッシュ不変を確認。
- 初回ビルドは空き13,288,341,504 Bで容量監視が中断。試験済みで再生成可能な今回のテスト実行物4個の生成元・未使用・ハッシュを確認して整理。実空き13,288,280,064 → 14,439,600,128 B。同一版・同じ設定の再開は終了0。記録は `../evidence/replay01/{native,retired.json,native2}`。
- T12 first13の原本を読取専用の基準とし、専用設定とAPFS複製のDBを使用。原時計ファイルを複製し、heartbeatなし、署名者0、localhost限定。8台再起動と4台同期（空DB3台を含む）の12観測がBlue 580・選択DAA 289・virtual DAA 290の基準と一致。ブロック・責任・残高のsnapshot SHA256 `9ebb768d2e966591eda2508e69f4224fcc91284a5e18d719994d52c1ad3cf1a0`、Finalのopening SHA256 `9adb392340e00a1d9a0b08ae0a6f01f015c39fd6dbd5e1438385c3a70dc04985`。自然受賞は未観測、Final時決済0。この短い履歴は深いpruning後のIBDやPQ境界の試験を代替しない。
- 追加4台で21原資入力を再読。16件使用済み、未使用5件の合計11,249,875,000 sompi。初回の集計は版の異なるsource欄も同一としたため失敗（`run.initial.sh` と `replay.log`）。相違はsourceのみ。旧版19aecb932aと候補63dc969a6bを各40桁で個別照合し、ほかの全フィールドを厳密比較するよう集計を修正。保全済みの観測を再検査して終了0。全3回で原本と時計不変、全16プロセス正常終了。
- 証跡は `../evidence/replay01`、各台の観測は `../db/replay01`、設定は `../config/replay01`。本worktreeから `python3 -B ../evidence/replay01/verify.py` でT12の原本・atomic17と照合できる。検査用ファイルの一覧は `../evidence/replay01/files.sha256`。文書全体チェックは基点と同一の114項目117箇所で失敗、設計文書チェックは合格。新規Genesisの独立回、ROLE交代・連続Job、Courtと成熟・決済、Reorg・自律復旧、長時間運転、Linux配布版、全経路の独立レビューは未完。

## P0　G14完全再実行・Final成立で公開（2026-12-25）

公開Testnet12で、最初の有償Claimを生成者以外の正規選出1席が完全再実行して承認し、公開4台で同一Claimの正規Finalが一致した時点で公開完了とする。 最終工程は[公開Testnet12の完了条件](docs/maintenance/testnet12-final-sessions.md#first-public-final)のS6。受賞・成熟・決済・後継Job・ほかのモデルの実証は公開後に追跡する。

## 12月22日　TB1期限の再発防止（隔離試験と未採択案）

基点は `95fd3b44bd`。隔離08は `b24f273e57` に外部のReady到着待ちを追加したROLE専用。以下の新実装とは分離し、各会期の成功件数を合算しない。公開Testnet12のG1署名、配布、Fence、Finalは未実施。

| 障害 | 入口と検査 | 状態と次の判定 |
|---|---|---|
| 許可後のReady追加 | `c9b4493026`・`b1b355ce8a`。隔離ドライバの署名原本確認 → 親・DAA・アンカー・IDと署名込みhashを束縛 → マイナーで通常テンプレートを再構築 → 提出前再検査 | 07で7件に対し8件、遅着分の原本は未特定。遅着・署名変更・競合を試験。新実装の8台実走、再起動後のjournal照合が必要 |
| 受理後の確認辺不足 | `8d981174a7`。Holderの両費用経路とCLIで選択台帳の受理状態を再読。新規登録の試算ではJointの子、PANELの親でのOriginal観測、Finalの子を別に確認 | 新規の受理日程候補のみ。既存の契約・日程・署名を変更しない。再編・取込世代変更と実費用予約を実機で確認する |
| Blue飛越とDAA締切 | `testnet12_tb1_generation.replay(explain_cuts=True)` で世代ごとに最初の欠落を分解。共有点はEXEC、PANEL、ROLEの順。別案は[RFC-0006 §9.2](docs/rfc/0006-tb1-randomness-and-release.md#receipt-calendar) | 既存の完全一致点を後続ブロックで代替しない。新案は無署名の試算に限定。新しい規則ID、容量・復旧・再編の検証と採択が必要 |
| 搬送競合・通信不足 | 最悪段階負荷、専用搬送と親状態での受理、費用と保管を重ねて検査する | 公開の競合・検閲・停止を解消した証拠なし。全用途の一括予約、過負荷時のROLE継続と障害復旧、全席BFT停止でG14と4台Finalを確認する |

再生入力は `robust-clock/trace.json`（4,200ヘッダー、SHA256 `c56612ccd76cdf8373b70d7ac931e4eb139aadb4320bf0a6043848eeb272e9b4`）。6世代の長さと末尾12 DAAを収めた起点は383（起点DAA 31,716〜31,907）。316 DAAの隔離08日程では383件とも初代に完全一致点の欠落。最初の欠落のうち330件はPANELの段階0〜3。後継だけの補正では防げない。別枝の補正実験 `ec09ca4b56` は2世代の旧試算で悪化例があり不採用。

`PYTHONPATH=scripts/drills python3 -B scripts/ops/testnet12_tb1_edge_review.py <trace.json>` で新規の選択辺案を同じ383起点の**初代だけ**に試す。段階を48/16/16/16辺、開始をPANEL 36・EXEC 135・ROLE 287辺、freeze下限を各公開開始の2 DAA前と仮定した。占有を無視したEXEC/PANEL時間条件は383件、複数取引または通常Heartbeat以外を占有と仮定すると265件。残り118件で少なくとも一方のfreezeが競合した。起点は重なり、古い区間に偏る。実現確率や予約成功率は推定できない。署名、VSS応答、実際のJob、推論時間、G14、複数世代の成功を示さない。

検査はPython統合188件と選択辺5件、隔離許可読取と判定を抽出したRust試験13件が成功。Rust 1.93.0で既存依存を再利用し私設網ノードライブラリとCLIを `rustc --emit=metadata` で検査。サービス結合を含むCargo試験とLinux版のリンクは未実施。上記は未採択の試験条件であり、公開設定と初回権を維持する。

### 12月22日 19時17分　隔離09の後継鍵競合と再試験候補

`acfc3f6ac6`。親 `d983103a…` で署名原本4件、割当、入力、送信予約を再照合。許可2件は席3・0、他の2件は席2・1。各原本の最終更新は許可要求ファイルの保存前。実際の伝播順・停止時のテンプレートは記録されていない。作業ツリーの親の `edge14-trace/review.py` と `edge14/trace.json`。旧選択では許可外1件が排他枠に選ばれ続ければ進めない。

隔離専用の許可を単独鍵にも拡張し、1〜4件の署名込みハッシュを固定。通常の選択が一致しない場合は孤児を除くpoolの許可済み候補から1件ずつ通常のbuilderで再構築。親・DAA、Mass、PALWルート、授権原本、署名、排他とcoinbaseの競合を確認。追加分は親別の原本記録を経て次の親で再照合。元の許可は拡張しない。公開網の採掘権限に影響なし。

抽出Rust 16件（停止時の4原本を全24順序で再読、許可した2件だけが候補）、Python trial回帰173件成功。ログは `edge14/direct.log` と `edge14/drill.log`。全体のリンクと実走を含まない。次にこの記録を含む固定HEAD、既存devキャッシュと同一featuresでMacの隔離用node・CLIを一括作成。親ディレクトリ `build10/candidate.json` に固定条件、`build10/build.log` と `build10/driver.exit`、`build10/bin` を照合。新規の8台隔離10で316 DAA・ROLE連続6交代を検証する。過去の試行、選択辺案での実走、有償Finalとは別に記録。

### 12月22日 19時10分　隔離09停止と新規則の役務読取

公開4台は19時06分の再読で選択DAA 34,067、Blue 134,962が一致。各19応答を再照合（作業ツリーの親の `custody06/allocation-1797933982521101000`）。Fence未設定。過去の毎時19.7〜21.7 DAAでは起点確定後の＋100に約4.6〜5.1時間、従来試算の発効後7〜10時間を足すと約12〜15時間。実装、採択、統合実走、ビルド、配備の所要時間を含まない。新規則での実測値はない。

隔離09は `b24f273e57` のROLEのみ、同一会期の連続交代は8台で3/6。G4のBlue 2,753でCRA収録、子2,754は観測なし。親 `d983103a…` の許可候補TB1KEY02は2件。node-1は19時06分16秒から署名済み1件の一致待ちを示し、試験ドライバが親ごとの60回を消費して終了。19時07分39秒に8台正常停止、残存なし。証跡は `edge13/g4-pre.json`、`run09/drive.log`、`run09/shutdown.json`、`run09/isolated-316-b24f/runtime/`。テンプレートの実際の候補は未特定。次に許可発行後の候補追加・順序変更を再現し、選択親、DAA、署名込み原本、テンプレート採用理由を照合する。停止会期の再送や期限緩和は行わない。

`271ae8e23c`。既存IDを維持し、新規則候補のみ3用途の条件を識別。TB1EBL02の役務条件と予約を選択枝で再生し、役務worker・費用・鍵の各入口で未確認の候補から旧署名に進むことを禁止。実装は未採択の観測用。台帳証拠による予約整理は独立試験までで、実際の消費・返還の接続は未完。RC3比較器はテスト限定。新規G1、VSS・Jointの新署名と搬送、台帳への本番書込、無人6交代、有償G14と公開4台Finalは未検証。

既存依存を用いたcore試験全体のRustメタデータ型検査成功（`edge13/core.status`）。抽出試験38件＋保存形式2件＋役務判定4件成功（`edge13/{combined,frames,worker}.log`）。役務試験の読取口は模擬。比較用ベクトルの実行、kaspad全体の型検査、Linuxリンクと実台帳の合格には数えない。

### 12月22日 18時58分　受理証拠・共同Ready・予約復元の統合準備

`8a30acfca9`。公開Testnet12の現行規則、旧署名と復旧権は維持。隔離09は固定版 `b24f273e57` のROLEのみ。第3世代のCRAはBlue 2,122収録・2,123受理、HCR 2,128、第4世代開始2,180。8台一致で3/6交代（作業ツリーの親の `edge12/g3-status.json`）。新版の合格には算入しない。

| 経路 | 実装 | 残る条件 |
|---|---|---|
| 初回復旧と後継 | `anchor::initial::accepted` はTB1RCV03原本・親時点の予約・権限・選択子と受理ID列のrootを照合。後継のCHOも同一の受理検査。`funded_bindings` は4席鍵の事後登録と現時点の担保を別途確認 | 過去UTXOは当時の正規遷移と保持された役務記録に依存。未採択G1を生成・署名する権限はない。G1専用の新規則、役務と署名workerへの接続は未完 |
| EXECとPANEL | `Projection::observed_joint` は実測5点・署名済み両履歴・資格・受理子・予約簿に拘束。親から3辺を確保 | 新Jointの取引搬送・選択受理・消費は未接続。旧Jointを転用しない |
| 予約簿とPALW差分 | `book::persist` で上限・重複・退役・9軸を検査。`edge_booking` で単一行の検査と復元、`rehearse_native_booking` で非公開の書込・再生・復元・取消検査を実装 | 本物の選択状態・原資を与えた実行は未実施。認証済みの見積と既存義務の導出、世代越し失効・引継ぎ、実際の受付時に台帳へ反映する処理、再起動・再編・IBDの実証が必要 |

Mac Rust 1.93.0。既存テスト依存はTIR更新前の3クレートでE0460。共有キャッシュを変更せず、tir/exec、tir/sketch、kernelのmetadataを別途作成した。`edge12/recheck.py` の合意コア全テスト型検査は4工程とも終了0（`check2-status`）。抽出実行は `combined.log` 32件と `frames.log` 2件合格。テスト全件の実行・配布版リンクは未実施。

18:43 JSTに公開4台のRPC各19応答を採取・再生して selected DAA 34,058、Blue 134,944、採掘認可3/7を確認（`custody06/allocation-1797932594242614000`）。`edge12/rates.json` は09:37、17:03、18:03からの区間平均19.73〜21.69 DAA/時。＋100は約4.6〜5.1時間。発効後7〜10時間は旧案に基づく試算で未実測。公開用G1・復旧窓・Fenceは未採択、公開Final未達。

### 12月22日 18時40分　実受理から決める期限と役務の一括予約

[RFC-0006](docs/rfc/0006-tb1-randomness-and-release.md#selected-edge-contract)・[RFC-0014](docs/rfc/0014-exec-schedule-and-capacity.md#tb1-selected-reservation)と対応するADRを `1a6e52374a` 以降で更新。新規契約の構造を採用した。公開値の採択、既存契約の読替え、公開発効は行っていない。証跡はこのworktreeの親に置いた。

| 入口・対象 | 実装と受入条件 | 検査・未確認事項 |
|---|---|---|
| 通常テンプレートと署名前のCLI | `ca9c963903` と `f5a3a1f741`。Joint遅着を初回組立と再充填で確認。既存のOriginal・G14を保護し、独立した通常送金のみ条件付きで候補から外す。全体の3軸Mass・署名込みの同一性・支払入力を照合する | `edge10/group.log` 抽出26件合格、性能1件除外。`mass.log` 2件合格。既存依存で合意処理の型検査、CLIは新しい受付ヘルパを別途読み込んだ型検査。配布バイナリでの結合試験は未実施 |
| 選択台帳 → 後継開始の受理子 → 5段階と凍結 → Ready | `aba9fd12cc` と `9dac825107`。generation/edge_contract の anchor::replay、Projection::ready_dealers。子での一意な受理、親子・root・元の権限と再起動履歴、実ヘッダー、原期限、用途別ラウンドと署名を照合 | `edge11/anchor.log` 受理1件、`ready_cases.log` 新旧署名2件合格。新規Jointの生成・合意受付と実worker署名は未接続 |
| 既存義務 → ROLE → 有償一式 → 逆順取消 | `8d80942dc6` と `ff5527475e`。9軸の区間・費用UTXOを一括検査。ROLEは有償拒否から独立。Projection::install は単一書込側で先端・取込世代・読取版を照合し、復元前の古い見積を拒否 | `edge11/exclusive.log` 時計・予約・競合等22件合格。合意コア全体のrustc 1.93.0 metadata検査は終了0、警告30件。予約はメモリ上。既存義務・絶対辺番号・見積は呼出側入力。実台帳差分での永続化、再起動・再編・IBDは未実証 |

再生は `edge11/confirmed.json`。同じ4,200ヘッダーの6交代時間条件は競合なし383/383、coinbase以外があれば占有とする仮定で6/383。受理や予約導入後の実測成功率を表さない。`edge10-parent/mock.log` の有償監督処理19件は模擬試験。署名権限・42入力の実原資・実際のサービス見積と同一枝での確認が必要。

隔離09は `b24f273e57` のROLE専用。G1のCRAはBlue 858収録・859受理、G2開始915。G2のCRAは1,490収録・1,491受理、いずれも8台一致（`edge11/g1-status.json`、`edge11/g2-cra.json`）。18時40分、G2の証明書1,498とG3開始1,547を確認し、2/6交代が成立（`edge11/g2-status.json`）。新方式・有償経路の合格には含めない。

次の統合条件は、G1と後継を含む版付き署名・受付、既存義務と予約の台帳差分、実workerと凍結への接続。固定候補で再編・復元・BFT全席停止時の6交代、有償開始とG14完全再実行を確認する。公開G1のsuite・EXEC・ROLE・日程・復旧窓の採択を経てFenceを発効し、公開4台で同一有償ClaimのFinalを照合する。診断値による署名とQF1保留解除は行わない。

### 12月22日 18時09分　新規署名前の残り時間と実受理後の進行

公開適用は保留。次の3変更は隔離09で実行している版に含まない。旧割当、署名済み原本、既存の完全一致点と責任期限の解釈は変更しない。

| 候補 | 実装と試験 | 残る受入条件 |
|---|---|---|
| `151e8a50d3` | 新規固定日程のHolder共同費用・CLIの有償署名前に、同じ候補から各役務の開始を親に持つ最速位置を計算。安定3辺、凍結・Batch・証明書、証明書の観測・Original収録・その子での観測・PANEL締切の計10辺以上が必要。9辺では拒否。実モジュール4試験と合意coreのメタデータ型検査成功 | Blue差10は必要条件。DAAの遅れ、Blueの飛越、役務停止、搬送不足なら成立しない。CLIとHolderの結合ビルド、署名から選択受理までの確認が必要 |
| `830d1a875b` | 新契約案の選択辺時計をRustで実装。無署名の `scripts/ops/testnet12_tb1_selected_replay.py` と同名のRust入口で比較。7試験。前記4,200ヘッダーで6交代を投影。9,894列でRustとPythonが一致、各末尾の巻戻しと再適用も照合 | 占有を無視した場合、383起点すべてで両方の時間条件が成立。coinbase以外を含む全位置を使用不可と仮定するとROLEは23、両方は6。起点は重複し、成功率を表さない。受理証跡・予約の台帳保存、実DBの再編・復元、採択と発効が必要 |
| `40b445e077` | `testnet12_tb1_paid_overlap.observe_paid_overlap` で4台の見積、既存予約、Court、入力競合、PANELを同じ候補に重ねる無署名診断。合成例で一時Mass 543260が500000を超える状況を再現 | 不明なら保留。実資源の予約権を発行しない。署名前と候補生成の双方で同一原資・搬送枠の原子的な確保と解放を検証する |

MacのPython統合回帰は233件成功。外部の次回用有償ランタイムは元の3,000秒から権限取得、プロセス起動、提供役の応答期限を計算し、ジャーナル永続化後にも再検査。模擬33件成功。実有償運転と12 workerの時間内起動は未確認。前回件数との合算はしない。

18時03分42秒に公開4台は選択DAA 34,045、Blue 134,914。通常枠 3,615.63427751 LMC に対し見積 4,445.62014000 LMC。18時07分47秒に隔離09の初回復旧検査が終了、17時52分45秒からの同一会期で役務準備中。公開初回権は未使用。外部証跡は `next06/edge09/{confirmed.json,integrated.log,runtime-tests.log,paid-files.json,runtime.patch}`、`custody06/runway-34045.json`、`isolated09.log`。次に隔離09の6交代を独立判定し、最新候補で署名前の拒否・正常時の収録・競合・再編を同じ入力で比較する。

### 12月22日 17時54分　再発条件の切り分けと6交代の再生

公開版の適用判定は保留する。旧い公開の解放を新規搬送の時刻として再検査した不具合は修正済み。Blueの完全一致点が存在しない問題、実収録までの遅延、既存の予約との競合はそれぞれ別に判定する。

- `fb8cd07cc0` は公開T12の対象ROLE制御が単独で選択された場合の任意の判定・日程マーカー付与を抑える。既存のCourt義務、検証条件、期限は変更しない。過去の停止にこの経路が関与した証拠はない。
- `5a88b5ac19` は有償準備の権限検査を元の絶対期限で打ち切る。明示指定で読み取り専用の検査を最大2並列にする。外部の次回候補で28件の模擬試験を実施。実際の支払や準備時間内の完走は未確認。
- `97b31c63e3` と `63a1af9b49` は公開履歴と新規の選択辺案の比較用。署名済みの旧完全一致点を読替えない。`797c8f4a2f` はRC3比較用のsuiteとEXEC識別子が初回・後継の公開出力に入ることを拒否する。公開採択を代行しない。
- Macの一括Python回帰203件成功。旧依存を使ったRustの合意ライブラリ型検査とマーカー判定の抽出試験2件成功。候補全体のCargo結合、Linux配布、実台帳での再編・復元の確認は未完了。

#### 同一起点の6交代に対する感度

同じ4,200行から383起点を採用。各起点で既存の選択枝を1回だけ辿る。新規契約の比較案ではCHOが見える子を後継の段階計数の起点とし、サービス境界は初回から316 DAAごとに固定する。後継の通常開始は4 DAA未満。ROLEの仮定遅延は順に2、1、4、2、1、4辺。別起点への再試行なし。初回だけの試算と異なり、復旧位置、鍵登録、前任認証、後継開始の観測も確認する。

| 使えない位置の仮定 | 6回とも役務交代の時間条件を満たす起点 | 左記かつ各世代の有償処理の時間条件を満たす起点 |
|---|---:|---:|
| 主要遷移タグ3ブロックのみ | 383 | 383 |
| 上記とTB1枠全量を加算すると上限超過する位置 | 232 | 194 |
| すべての既存lifecycle取引位置 | 23 | 6 |

4台の観測前後は選択DAA 34033から34034。各829本文（826件のlifecycle含有と3件のREAL coinbaseのみ）のハッシュ、親、取引順、署名込みハッシュ、Merkle rootを照合。選択ヘッダー列と対応付けた。うち1台分をネイティブMass計算器で再計算。初代の118起点に対応する122箇所は重複を除くと31ブロック。TB1の上限100000/260000を常時加算すると18起点で超過。実際に全量を必要とする意味ではない。

別に、主要遷移のみを除いた投影上で、初期予約なし、証拠保持をサービス終了から144 DAAとして事後計算。TB1内部の6列は383起点で収まる。各凍結で同時に有効な予約を既存取引に重ねると14起点、7ブロックでPANEL凍結とEXEC公開枠が競合する。例として履歴位置936で既存分344336にEXECの111852と87072を足すと一時Massは543260、上限500000を43260超える。仮に全凍結でCourt 1件相当も同時に要すると268起点で少なくとも1件の超過。実際のCourt利用、入力UTXO競合や取引の移動可能性は未確定。試算は発生率、実収録、将来の容量保証を示さない。

次は署名前に全用途と既存義務を同じ選択親で照合し、予約段階と候補生成の両方で必要分を確保する。ROLEを優先し、同時に収まらない新規有償処理は開始前に保留する。締切の延長、旧契約の読替え、既存取引や予約の無条件排除は行わない。新規規則ID、分岐別の受理点・容量の保存と巻戻し、実際の有償経路を含む実証と正式採択が必要。

#### 実走と記録

隔離08は8台でG1のCRAをBlue861で収録、862で受理。第2世代の開始、共同Readyを確認。17時49分59秒に空き12879421440 Bで下限を割り終了1。最終記録はBlue1374、DAA686。初期4台・IBD4台・役務8台は全終了0、残存なし。無人交代1/6、期限切れ判定はない。隔離09は17時52分45秒に別genesisで再開。両方とも既存の `b24f273e57` でのROLE専用走行。新コードの通過実績に含めない。

外部作業領域 `comparison-05/relaunch7312/next06/` の `resume.md` に起動と再開点を記録。`replay_clock.sh`、`custody06/verified-clock.json`、`custody06/meter.jsonl`、`history_chain.py`、`pressure_chain.py`、`close_pressure.py`、`closed08.json`、`recheck09.log` を参照。秘密資料、実台帳、署名原本はリポジトリに含めない。

<a id="autonomy-implementation"></a>
## Mainnet初回必須3条件の実装（2026-12-21、未発効）

### 追加4項目の統合（2026-12-21、公開設定は変更なし）

前回の残件表からの差分。基点 `4a354496e3`、合意・観測統合 `2f0697161a`、手動v2 Jobを含む `aa0a8afdfa`。[隔離実証の手順と判定](docs/maintenance/testnet12-mainnet-integration.md#outage-drill)。

| 変更 | 通常経路と保存・復元 | 限界と追加観測 |
|---|---|---|
| `c49e86750f` 受理時点 | 新規契約の `receipt_calendar` で選択ROLE結果から日程を探索。世代・開始・鍵・Ready・freezeの受理行、容量と候補Blue/DAAをworkerと合意側で確認。親交代時に再照会 | G1を遡及変更しない。Blueの飛越で正確な締切を逃した場合は失敗。実環境の第6世代と第7世代準備は未確認 |
| `10d08eb30b` 復旧 | 前任3席と後継4席の同意に拘束した `restart` の開始窓、通常と共通の消費キー、TB1RST01（本体369 B、枠込み450 B）。開始記録と一緒に消費、snapshotでは逆引きと署名を検査 | 既存の鍵、資料、担保、搬送余地が必要。既に原期限を失った仕事は復活しない。委員による代行なし |
| `7711b25d18`・`f0d79105d4` 予約 | Unixの同一homeで単発・連続Miner、共有producerと手動v2 Jobの支払入力・slotを共有し、未確定リンクと確定済み原本を区別。通常EXECのfold、FastJobのbind・bind_exec・sweepは候補単位で既存の台帳予約を確定・移管・解放 | 複数ホストの署名前ロックは提供しない。担保・予算・Court・資料等の最終判断は各プロファイルの正規受付。複数ホスト競合時の実DB再編は未確認 |
| `876c10514d` 停止試験 | 同一の既認可モデル、実際の復旧消費、共同Ready、EXEC、Original、G14承認、Finalを照合する隔離用観測器 | 稼働会期は旧版 `63a63e777c`。DAA 262・Blue 526で4台一致、非BASE 3件とも `committee_inactive`、採掘認可0。旧成績と合算せず未達。全席停止の監督証跡と完全再実行ログも必要 |

`ef1e2d98bc` で隔離設定に任意の `--restart` を追加。未指定では旧日程。設定ファイルのSHA256、RustとPythonの規則ID、元のgenesisと設定ID、台帳の枠込み容量を照合する。隔離で確認した相対値 4/8/10 は試験入力に限り、公開・配布設定に採用していない。

**実測と残件**（Mac、Rust 1.93.0、既存native-target、debug 0、incremental無効、Gitの完全長commitを事前照合）

- `2f0697161a` で kaspad、misaka-cli、kaspa-consensus-core のテストコードと tb1-ready-fixture の型検査に4分47秒で合格。警告あり。`aa0a8afdfa` で合意試験用のコンパイルは22分59秒。対象96件に合格し、既定除外の隔離genesis再読込・短期freeze署名測定も同じ試験実行物で個別に合格。署名済み復旧計画の通常開始・非常開始、二重開始拒否、snapshot欠損と改変、undo/redo、親差替え、初回EXEC・FastJobの資金拘束を含む。CLIの分離試験16件は担当枝の実績。
- 旧会期の4台一致観測では委員登録がなく、全席停止を立証できない。さらに8台のROLE ReadyはBlue 674で4 dealer適格、初代の指定位置Blue 846（DAA 422、release開始425）に対する要求が空で、選択子はCoinbaseのみ。Blue 900・DAA 449で初代のまま、後継認証なしで候補DAAが排他的期限457に到達し停止。初代に認証前の非常開始を追加しない。旧版の実測を新版の合否に流用しない。
- 新しい隔離ドライバは各世代の正規日程からROLEの唯一の搬送位置を読み、直前の親で通常の伝播待ち上限内だけ原本を待つ。要求がなくても空の子で進んでしまう挙動を防ぐ。タイムアウト時は同一会期を成功扱いせず、再署名も時計前進も行わない。旧試行で原本が間に合わなかった詳細原因は未確定。
- 終了済みの生成物11件を照合・整理、空き13,667,307,520 → 14,581,751,808 B。20:37の実空き下限12 GiBまでの余裕は1,279,717,376 B、前回の隔離版ビルド中に観測した空きの減少幅は2,275,094,528 B。旧DB・鍵・署名原本・既存運転バイナリを保持。新規版のノード実走と公開発効は未実施。
- `ef1e2d98bc` で手動経路を含む misaka-cli の型検査に2分14秒で合格（警告あり）。Pythonは単独配置で旧モジュール混在の2件を確認後、統合ツリーで261件合格。さらにROLE原本が同一親で遅れて到着する試験1件に合格。実証専用の検査器は運転側からの最終イベントを入力とし、実際のG14再実行や全席の停止自体を代行しない。

### 前回の実装記録（4a354496e3時点）

[受入条件](docs/rfc/0020-devnet-release-and-migration.md#autonomy-gates)を [Testnet12統合表](docs/maintenance/testnet12-mainnet-integration.md) に追加。基点は配布版の固定ソース 3c085571d3、文書 bcded05720。codex/t12-autonomy-p0 で実装を統合。進行中の配布版、現行の公開署名条件、初回復旧権と合意境界に変更なし。

| 入力・変更 | 通常入口・保存と判定 | 公開前の残件 |
|---|---|---|
| de728331b4 選択親と候補Blue・DAA | palw_tb1_handover_ballot と Holder の publication_clock。候補世代が変わると再審査、署名済みの指定点と期限を保持 | 新版契約で前提受理から工程ごとの搬送位置を導出。進行比率の変動と容量競合下で第6世代までの無人交代と第7世代準備 |
| 0961c0587c 通常再開と満了 | palw_tb1_epoch_start_payload で後継4席の拘束と未消費を照合。通常・常駐役務で保存原本と起動資料を再照合。起動診断は候補期限を確認 | restart::review_contingency は入力認証後の審査のみ。新規版の認証資料の符号化、署名・検証、保存、通常・復旧開始の共通キー消費、巻戻し、復元、再送に未接続。旧期限を延長しない |
| 4c372738b6 予約前の有償Job | mine_authorized_assignment から費用入力・担保衝突、Originalの所有・受益・Mass、PANEL支払の点検。支払条件を署名意図に保存。連続Jobの仮入力集合は全件検査後に更新 | 別workerとの排他、共有EXEC・FastJobを含む全資源の台帳上一括予約・解放・再編試験、原期限内の応答。ローカルの空き確認で予約済みとしない |

実証は旧履歴を保全した隔離試験と公開Testnet12を分ける。モデルBFT停止下で既存モデルを対象にし、同じ候補・同一Claimで復旧から4台のG14 Final一致までを照合する。新しい規則と定数は版・発効位置の採択と検証後に新規契約へ適用する。

統合実装 95eab3a05b をMacで確認。Rust 1.93.0、既存のnative-target、incremental無効、dev debug 0。Gitの完全長commitをビルド前に照合し、Cargo.lock固定・offline・2並列・kaspad/evm、kaspadとmisaka-cliの両バイナリの cargo check は2分46秒で終了コード0。警告あり。実行物生成と実ネットワーク検証は含まない。

- Rustは publication_clock、restart、admission の3モジュールを同時に rustc --edition=2024 --test -Dwarnings で検査し9件成功。
- scripts/ops の test_testnet12_tb1_{startup,generation,generation_calendar,clock_limits,trial_handover,continuous_audit} と test_testnet12_first_exec_preflight の79件成功。初回のモジュール名指定ミスを trial_handover に直し全件再実行した。
- test_testnet12_tb1_{blue_budget,duty_relay,selected_funding,service_time,successor_trace,worker_capture} と test_testnet12_first_exec{,_archive_pin,_archive_sources} の55件成功。Python集計134件。
- 通常経路の追加回帰は reopening_epoch_start_keeps_the_same_candidate_and_opening、isolated_relay_rechecks_the_candidate_even_on_the_same_selected_parent、job_mass_includes_pending_panel_directions_on_every_axis、fresh_panel_pins_survive_restart_and_reject_replacement、unsigned_input_inventory_includes_both_directions_of_cross_job_reuse。実行は次の一括回帰に含める。ローカル記録は comparison-05/autonomy-check。
- 同じ候補で kaspad・misaka-cli の cargo check --tests も警告あり、2分46秒で終了コード0。テストコードの型検査であり、実行済みの件数には含めない。

## 2026-12-21 モデルの採択直後に開始する初回有償EXEC

[RFC-0007](docs/rfc/0007-bft-model-admission.md)・[RFC-0012 §3.5](docs/rfc/0012-bonds-budgets-and-slashing.md#first-paid-exec)・[ADR-0012](docs/adr/0012-role-bonds-budgets-and-slashing.md)。Testnet12 v4候補。公開の発効点と未使用履歴は未確定。Mainnetの数値と有効化は別途決める。

| 条件・依存関係 | 入口・記録 | 検証 |
|---|---|---|
| 既存モデルと新規採択の分離 | 04011a060b の移行と実加算、b4132409e5 の MAD2 初回YESと正規市場開設。first_exec の台帳行と firstExecPool を照合 | 配賦済みモデルは登録以来の履歴、祖先、再登録、未使用を確認する。4台の履歴を未確定のまま発効しない |
| 開設時の予算待ち0 DAA | a440686360。通常配賦のないモデル、競合順、共同Readyの遅れ、停止、担保・見積照合、一回限りの消費 | Rust 抽出7件成功。既存ライブラリを使用し、会計期更新・全状態遷移・実際の役務は未検証 |
| 既存の予約・解放を含む確認 | testnet12_first_lead_bootstrap.py の --exec-census と --after、--native。4台の旧期・新期の一致と停止DBの履歴集計を照合する。旧割当を上書きしない | a440686360 の Python 37件成功。Rustと共通の照合値を確認。集計からモデルの生涯未使用を確定できず、署名や配備の許可には使わない |
| 正規の初回登録と再開 | 有効な採択を確認できるPREPARED、役務・担保・手数料・資料容量を確認。MOE3 EXECかFastJobで予約。台帳の消費とCLIの firstExecDebit を照合 | 統合候補のCargo、選択台帳の復元、期越え、失効、二重予約、再編、再起動、IBD、4台での照合が必要 |
| 初回採掘からFinal | 採択・市場開設、予算利用可能、準備、Job受理、推論開始、Claim、G14、反証期間、公開4台のFinalを同じClaimで記録 | 未実証。TB1復旧と役務、独立原資、選出、原期限を維持。前版のビルドや予算の単体試験を公開合格に数えない |

### 2026-12-21 19:26 JST 退避元の照合、共有EXECと旧Jobの整理

- 統合 `26ed8125f6`。共有EXECのプログラム開示取引がproducer・PANELの手数料や別の開示と同じ入力を使うのを署名前に検出する。選択済み開示と署名途中・署名済みの記録を同じマニフェストとoutboxで復元する（`e86cac019a`）。旧Kernelの新規PostJobが閉じた後、routeの読取や復元に失敗しても未送信の旧PostJobを送信候補から外す。既存契約の応答は維持（`dd2899be30`）。Rust 4ファイルの構文と差分を確認。Cargoでの型検査と新規3件の回帰、再起動と送信の実動は次の一括検査へ。認可済み通常Job・Claim・G14 Finalについて、調査した経路では現役の委員に依存する追加判定は見つからなかった。委員停止実証は別途必要。
- `a52d90feaa` と `7eef52a8e0`。[停止DBの取得元と履歴照合](docs/maintenance/audit-lead-history-1221.md)。旧RC3で決定前後の4台のpeer・取込世代と停止前の起動IDを照合した。共通点には `integration-a0c20b1f46/legacy-roll-census.json` の配賦発効点 DAA 33,520・Blue 133,852を使う。停止先頭の候補は別途照合する。3台の退避元でmanifestとOS起動世代、systemd設定が一致。再起動後のpeerを元のpeerに代入しない。seat7で稼働設定の取得前後に起動引数を確認し、RC3設定3,502 BのSHA256は `4c0b41eb0a59eef38c841be0a83dd270a967b6b1af5f452c9c0c94091021a9ed`。履歴・退避・DB移行の関連Python回帰60件合格。
- 証跡は `comparison-05/custody/{check.py,candidates.json,rc3.json,tests2.log,rust.txt}`。3台の各2候補は独立pinの観測だけで、実DBの先頭と一致した件数には含めない。4台目の中継退避後、同じ検査実行物で各停止先頭、指定共通部分と残区間を検証する。取得元の対応だけで初回使用歴・発効・署名を承認しない。
- 19:25、Linux既存候補 `69e835748e` のseat5とnode0は合意コアをビルド中。Macでは `b274c9d6d6` のrustcが稼働。19:26:01に稼働中のseat7と中継はDAA 33,560、Blue 133,933、選択ブロックとPALW一致。前項の復帰・検査・隔離05のジョブは継続し、追加起動なし。新しい統合修正はこれらの固定版には含まれない。公開4台Finalは未達。

### 2026-12-21 19:19 JST 次回の単体ビルドと既存ジョブ

- 統合先は `audit-1221-authority` の `codex/t12-1221-integration`。固定中のビルド、隔離05と監査用の旧worktreeは変更しない。記録の基点は管理領域 `integration-a0c20b1f46`。
- `8e077a9a15` と `c615106cf4`。[ノード単体手順](docs/maintenance/testnet12-build-isolation.md)に次の未固定候補から使う比較処理を追加した。短縮IDが奇数桁のとき単体ノードのログとRPCに同じ偶数桁を用いる。Gitの元の短縮値、完全な40桁、配布物のSHA256を区別する。Rust 1.93.0の小規模試験で7桁の短縮値、通常モード復帰、detached、linked、packed refsを確認した。実物と同じ lib・cdylib 宣言の模擬構成で同一ソースは再生成0、空commitはkaspad_libとkaspad、模擬合意コア変更は両方に加えkaspa_consensus_coreとkaspa_consensusを再生成した。比較・計測のPython回帰12件成功。記録は `comparison-05/build-check2/{realistic.log,unittest3.log}`。実Linuxノードでの短縮時間、起動ログとRPC、cdylibの外部利用とリンク費用は未確認。合意型、Cargo.lock、ThinLTO、配布対象は変更していない。
- `440223ab0f` までの統合は、有償EXEC v4の複数枠をslot順に同じ予算で試算（`19d25f80f4`）、最小GC2の承認票の送信前に候補を照合（`afeb0c123c`）、状態ページの取得中の合意処理交代を検出して公開設定両IDを検査（`1ba1aa336a`、`9cd52ff70e`）、Finalから受賞・決済まで同一の4台・取込世代・設定を照合（`6adabc5547`）。Rust 8ファイルの構文、Python関連30件と退避・VPS・履歴19件は合格。記録は `comparison-05/next-rust.txt`、`fleet-boundary.log`、`relay-440223ab0f/guard-tests.log`。この統合の実Rust回帰と配布は未実施。
- 公開旧版は旧候補 `4f1af9fe9a` のビルド失敗後に復帰、19:08に4台でDAA 33,555、Blue 133,923が2回一致した。4席の実行物とRPCを結び付け、DAA 33,529（Blue 133,870・133,871）と33,541（133,894・133,895）の親と直後の選択子を記録した。記録は `comparison-05/pin-33529-*/report.json` と `pin-33541-*/report.json`。停止DBとの一致・生涯未使用の証明は未完了。
- 修正版 `69e835748e` は19:11に4台でDAA 33,556一致、ビルド先の通常停止後、19:13からseat5のkaspad 4並列とnode0のCLI 5並列。両ホストの `t12-parallel-69e835748e`、`/root/t12-build-69e835748e/{release.log,release.metrics,output}`。最初の319秒のcgroup平均は順に3.97・2.44コア、最低空きメモリ18.1・16.7 GiB。19:15に残る2台の選択DAA 33,558、Blue 133,929一致。失敗時も元のサービスへ復帰。再開時は `comparison-04/build-69e835748e/retry3.log`、両方の終了状態・復帰と `after-all.json`、埋め込みcommitとSHA256を確認する。続くnode0の合意回帰・履歴読取は `comparison-04/verify-69e835748e` で予約済み。重複起動しない。
- 中継の停止DB退避は `comparison-05/relay-440223ab0f/relay_wait.py` と `wait.log`。事前検査合格、待機中。両配布ビルド成功、node0の回帰・履歴読取用実行物の検査、復帰後の4台一致、停止前の役務・設定・実行物照合が条件。停止前の保留は同ディレクトリの STOP。旧版の復帰と4台一致、退避控えと実DBは個別に確認する。
- Mac `c0a7d8dab1` は34件成功、4件除外、別途選択履歴2件成功。`comparison-04/b274c9d6d6/check.log` は順序付き配賦の回帰ビルド中。選択履歴の再生後に `comparison-05/queue05.py`、`postcheck05.py` が隔離05と引継ぎ検査を順に実行する。役務用 `63a63e777c` の隔離試験と公開Finalは区別する。新規の公開配備・Fence・TB1初回復旧・公開Finalは未実施。

### 2026-12-21 19:04 JST 役務の引継ぎ・有償EXEC・Final観測の統合

- 統合 `34aaa18715`。3担当を独立worktreeで統合した。変更Rust 8ファイルの構文と差分を確認した。Pythonの役務、Final、4台の観測、配布・注文の関連86件成功。前の553件と範囲が重なる。管理領域 `comparison-05/merged-profile-role.log` と `merged-rust.txt`。進行中の固定ビルドにこの差分は含まれない。Cargoの型検査、回帰、配布・実証は未実施。
- `0c05734edc`、`34aaa18715`。[引継ぎ照合](docs/maintenance/tb1-continuous-audit.md)。停止済みの同一隔離会期04、実行物 `63a63e777c` で開始点Blue 308からG2開始受理子916まで59支払い、18,663,860 sompi、確定した釣銭の利用16件。先の108件の内数。記録の改変8種をメモリ上で拒否し、6引継ぎの指定は証拠不足で終了コード2。証跡 `handover04-verified.json`、`check-handover-changes.log`、`handover04-incomplete.log`。05の通常停止後の照合を予約。G7の選択子を含む6引継ぎと支払額の一致を要求し、役務の結果と有償Job・障害回復・公開実証を分離する。
- `8888e9c259`、`b29d1cdafd`。共有EXECの予約時と組立時にproducerとPANELの原資を同じ認可内容に固定し、保存packet再開時の入力集合を照合。失効確定済み固定割当の署名済みOriginal再確認を既存の配送枠に移した。同時2件、提供者ごとに1件。未確定割当と後継の順序は維持。次の一括検査は `-p misaka-cli --bin misaka` の `exec_preserves_v1_grant`、`exec_resume_requires_every_reserved`、`expired_archive_` を含める。再起動時の追加読取負荷、実際の独立原資による複数Job・Claimは未確認。
- `766d14d39e`、`b281100007`。公開Finalと市場の読取専用6コマンドに公開設定を接続。Finalの両読取りで生バイトのSHA256と4台の合意設定を照合する。設定変更時に旧readerとの不一致を拒否する。読取用 `-p kaspad --example tb1-ready-fixture --features private-integration-clock` の `public_profile::tests` 3件と、実際の公開設定で復元した同一Claimを照合する。配布ノードには隔離時計を含めない。
- `80d363fc0f`。独立Gate Cの新規生成・現任委員の承認は調べた通常のkaspad経路では観測せず。自律型Mainnet発効後と有償Devnetの通常運転で空の採掘候補に対する既存の有償配置を有限探索中に再確認する。T12の既存処理を維持。次の `-p kaspad --lib` で `late_paid_install_after_committee_expiry_needs_no_governance_mailbox` を検査し、実際の委員停止・採掘負荷を別途測定する。
- 19:03:56に公開3台がselected DAA 33,554、Blue 133,921、選択ブロック `a61d5bb07ebb…` とPALWで一致。seat5の旧ビルドは合意クレートのエラー後もcoreのrustcが稼働。元の4台の復帰・選択枝照合前に次のビルドを重複起動しない。Macでは `c0a7d8dab1` の検査が進行中。`b274c9d6d6` の順序付き配賦の台帳再生、隔離05、公開更新、TB1初回復旧と公開Finalは未完了。

### 2026-12-21 18:55 JST 隔離TB1第2世代の受理と次のビルド

- `db1ccd54c8`。TB1の受理照合でcoinbaseを含む受理ID列のroot・件数・選択子を照合し、未確定分を除外した。連続運転の検査では各Ready時点の委員・支払席・後継権限と手数料・支払原資を照合する。初回有償EXECの見積ではCLIのfreezeParent（選択先端）と原資参照点（その親）を区別し、4台のヘッダと同一期を要求する。Finalの観測ではG14の選出・承認・原期限、Finalと事後通知、親子の順序を再照合する。署名処理と合意条件は変更していない。Python統合回帰553件成功（86.837秒、変更箇所63件を含む）。管理領域の `comparison-04/integrated05.log` に記録。
- 隔離 `devnet-1` 8台、実行物 `63a63e777c`、`isolated-316-04`。18:46に運転用ドライバの3,900秒上限に到達し、8台とも終了コード0。Blue 308から1,360、終了時DAA 679。第2世代のROLE凍結待ちで原期限はDAA 773。支払24ブロックの108取引・108入力重複なし、手数料32,737,860 sompi。第1世代から第2世代へ交代し、第2世代のPANEL・EXEC・ROLEは各4 dealer、各席Ready、共同Readyの選択子はBlue 1,138、DAA 568。第2世代の引継ぎ、6世代完走、公開Finalは未確認。証跡は `comparison-04/check04-stopped.log`、`pace04-ended.json`、会期内の `runtime/stopped.json`。
- 次の役務専用会期 `comparison-05/isolated-316-05` は16モジュールと8台分のポートの事前検査成功。Mac上の選択台帳再生2件が成功し、排他と空きを確認してから独立した台帳で開始する。第6世代ROLEまでの実測換算約3時間47分に合わせ、外側の監視を21,000秒にした。各世代の原期限と有償Claim会期の7,200秒制限は維持。別会期の結果を合算せず、第7世代の準備まで確認する。
- 旧Linux候補 `4f1af9fe9a` はseat5のkaspadでもnode0のCLIと同じE0624・E0282が各2件。18:55時点で残るrustcが終了処理中。元サービスの復帰と4台一致を2回確認してから、修正版 `69e835748e` のkaspadとCLIを別ホストで並列ビルドし、復帰照合後にnode0でメモリ不足により未実施の合意回帰と台帳検査を行う。各監視を予約済み。既存候補に次回用のコミット埋め込み変更は含めていない。公開配備・Fence・Finalは未実施。

### 2026-12-21 18:44 JST 次の未固定候補でのビルド計測

- `8e077a9a15`。[ノード単体手順](docs/maintenance/testnet12-build-isolation.md)。`--node-probe` の子Cargoに限りGit取得と監視をkaspad側に移した。起動ログ、長形式バージョン、RPC用SystemInfoを照合する。通常の成果物、Cargo.lock、ThinLTO、合意コード、既存の固定候補と予約済みビルドのソースは変更しない。kaspadパッケージ内のライブラリは再生成され得る。
- Rust 1.93.0の小規模Cargo試験で同一ソースの再生成0、空コミットでkaspadのみ、模擬合意変更で模擬合意とkaspadを再生成した。通常モードへの復帰、detached・linked・packed refs、期待値不一致、無効化拒否、単体releaseの前後照合とSHA256を確認した。実checkoutの両検査処理は同一40桁。既存のkaspa-utilsを使ったrevision.rs単体の型検査は両経路で成功。計測・VPS管理のPython回帰19件成功。記録先は管理領域の `comparison-04/build-isolation`。
- Linux実ノードのCargo回帰、起動・RPCの一致、実際の再生成範囲と短縮時間は次回測定する。kaspa-consensus-coreの逆依存を確認した。ソース境界の変更は実際の再生成頻度と互換試験に基づいて判断する。前回60.7分の原因とThinLTO単独時間は未確定。
- 進行中の旧候補 `4f1af9fe9a` のseat7回帰はテスト開始前に停止。利用可能メモリ17.844→7.949 GiB、ディスク残109.99 GiB、OOMなし。最終約4分半は平均1.01〜1.02コア。原因を並列数だけに帰さず、次回の合意回帰・履歴読取では復帰用8 GiBに加え、重い1ジョブを11 GiBと見積もる。不足時は監視閾値を維持してビルド先を再選定する。今回の回帰・読取は未合格。元サービスは復帰し18:43:58にnode0、seat7、中継の選択DAA 33,546、Blue 133,904、選択ブロック、PALWが一致した。

### 2026-12-21 18:33 JST Linuxの実効CPUと再試行

- `4f1af9fe9a` のnode0配布CLIは約36分、計測区間平均3.87コア。maturity restoreから初回EXECチェックポイント検査を呼べずE0624とE0282が各2件、Cargo 101で終了した。元のサービスは自動復帰。終了処理で復帰記録の確定に失敗したので、実行物、引数、設定、PIDと起動世代を再照合した。ビルド失敗はそのまま記録。node0・seat7・中継で18:30:12と18:30:31に各回の選択点・PALWが一致（DAA 33,541）。
- 18:30:38からseat7を通常停止してDBを保存。880ファイル、5,965,664,436バイトの検査記録とマニフェストが一致した。回帰は8 CPU、利用可能18,719,064 KiB、7ジョブ。18:33時点の直近約60秒にcgroupの使用時間差分で平均6.59コア、seat5配布版は同4.11コア。18:33:02にnode0と中継がDAA 33,542、Blue 133,896、選択ブロックとPALWで一致。回帰と配布の完了は未確認。
- `69e835748e` は上記の検査関数の可視範囲をvirtual processor内のprocessorに限り拡張。両配布先で固定ソースとcommit取得を確認、node0で非停止の事前検査に合格。seat7の履歴読取候補もこの版、先行するコア回帰は旧版。これを新候補の統合合格とはしない。
- [ビルド並列数](scripts/ops/testnet12_vps_jobs.sh)の配布版再試行は同じ4ジョブ構成の実測に基づく。8 GiBの復帰余力、前回の利用可能メモリ減少量と12.5 GiBの大きい方を見込み、さらに1.5 GiBあれば5ジョブにする。CPU上限と稼働中のメモリ・swap・ディスク監視を維持。[停止復帰・並列数テスト](scripts/ops/test_testnet12_vps_build.py) 9件成功。前回の開始時と最少時の値を再生すると両配布先で5。実際の並列数は停止後に決める。
- 管理領域 `comparison-04/build-4f1af9fe9a` の `sequence.log`、`readback2.log` と各ホストのmetricsを参照。次の `build-69e835748e/retry.log` は旧処理終了・4台復帰・再照合待ち。前回のキャッシュを読み取り層として再利用し、復帰確認はプロセス起動直後の過渡状態を再検査する。配布先2台のビルドと回収まで。自動配備、署名、Fence設定は含まない。

### 2026-12-21 18:24 JST 隔離8台の最初の自律交代と初回EXECの開設順

- 隔離316 DAA会期04（`63a63e777c`、devnet-1、8台）の第1世代で、Blue 846のROLE凍結、853の短期凍結、855の解放、856のROLE結果、857〜860で後継鍵4件、861の前任証明書、915の第2世代開始を観測。DAA 457のBlue 915→916で開始取引の受理と鍵4件、次のROLE期限773を確認。第2世代もBlue 1012・1013のReady計16件を各直接子で確認した。初回の鍵4件・証明書・開始と合わせた22件すべてで8台の受理記録、署名済み取引IDと選択子を再照合。受理前の非収録分を成功数に含めない。
- `7ab944a47a` で [Readyの再検査](scripts/ops/testnet12_tb1_ready_ledger.py) を更新。従来の4台×2報告に加え、8台で一致した共同Readyと直接子の記録を検査する。初代の継続委任では費用担当を世代で固定し、継続委任のない旧契約のBlue交代を保全した。固定委任の原本、検証済みID、支払元と入力区分を照合。第1世代のReady 48件＋共同1件、入力49件、計14,074,000 sompiを保存台帳で再集計。共同取引、genesis、取込世代、保持者、委任、支払元の6種の不一致をメモリ上で拒否。関連Python 74件合格。会期外の記録は `ready04-recheck.json`、`verify04-prefix.log`。
- `dcf8fb53fe` の [隔離進行診断](scripts/ops/testnet12_tb1_trial_pace.py) でBlue 308→960の652辺を実測。326 DAAに2,350秒。第6世代のROLE公開開始DAA 2,005まで同じペースで開始から約3時間43分、第7世代の役務開始下限DAA 2,037までは約3時間46分。ファイル時刻の概算で、原時計と署名条件には使わない。今回の進行上限3,900秒、補助プロセス上限4,000秒、Holder上限7,200秒では6世代実証を見込めない。稼働中の条件は延長せず、次回はTB1単独試験の準備時に全プロセスの時間と空きを照合する。有償2 Job会期の別枠は維持。第6世代までの実動、第7世代準備・復元・再編は未証明。
- `47561e72cb` は第3票の受信即時集計と、未固定の4席から読める3席の検証を追加。初回選択後は同じ3席を維持。`9de15b9919` でremote・kaspad_libのテストソース型検査とRust抽出2件合格。この変更は会期04には含まれない。
- `94b581870a` と統合版 `b274c9d6d6` で、先に開設した案件の通常部分充当と、後からの提案部分移管を開設順位・全長IDで比較。上限7枠、待機原資1件、未発効v4の移管中マーカーと、旧案と異なる `mad2-plans/v3` のFence IDを確認する。旧公開v3のIDは維持。合意コアのテストソース型検査に合格。抽出試験の初回は旧ライブラリの期越え処理で3件失敗し、現行の補助行保持と期越え処理を含めて20件合格。Cargo本体での回帰と保存親の再生は先行 `c0a7d8dab1` の終了・ロック解放後に直列実行待ち。
- 公開RC3の稼働2台は18:24に選択DAA 33,539・Blue 133,891で一致。進行中のLinux `4f1af9fe9a` は修正前の比較用。新しい開設順と同じ発効候補として配備しない。公開4台の履歴固定、発効点、TB1復旧、公開有償Claim・G14・Finalは未完了。

### 2026-12-21 18:10 JST Linuxビルドの並列数

- `4f1af9fe9a` のseat5とnode0は公開ノードを通常停止済み。実効8 CPU、Cargo各4ジョブ、CPU quotaなし。ビルド開始後のcgroup平均は順に2.19、3.92コア、60秒平均の最大は両方4.10コア。進行中の処理を維持した。18:10:55にseat7と中継が選択DAA 33,535、Blue 133,882で一致。
- node0復帰・同期の2回照合後に起動するseat7の合意コア回帰は4、履歴読取用 `60b1aec34c` の試験・生成は2の固定値から、各工程ごとに最大8ジョブへ変更した。公開ノードはビルド先だけ通常停止し、閉鎖確認後のシェルで [testnet12_vps_jobs.sh](scripts/ops/testnet12_vps_jobs.sh) を読み込み、Cargoの直前に `select_build_jobs 工程名` を実行する。明示的な `-j` で上書きしない。起動済みの2台の設定と配布用ソースは不変。
- 今回のデバッグ用の目安は復帰用8 GiBを除いた利用可能メモリ1,280 MiBごとに1ジョブ、最小1、最大はnproc。18 GiB以上なら8 CPUで8ジョブ。メモリ使用量の保証には使わず、実行中のメモリ・swap・ディスク監視、停止と旧版復帰を維持する。6境界を含む運用試験8件成功。seat7の起動スクリプトSHA256 `bbbd54c4116efb99c8358b36b21a4333f9d111b8e574dbab3e70c15285812d57`、対象9ファイルを照合し実機事前検査成功。実行時の並列数・消費量・回帰結果は未計測。

### 2026-12-21 18:08 JST 並列ビルドと復帰前の確認

- 旧採掘プール、04〜06の3枠、対応する受付・送信サービスは停止を再確認。恒久無効化は行っていない。[外部wRPCでの個別採掘手順](docs/maintenance/testnet12-poolless-1221.md)を追加した。外部利用者による有償Claimから4台Finalまでの実証は未了。
- 公開RC3はビルド中の2台を除き、18:06に選択DAA 33,533・Blue 133,878で一致。停止DBの保存と照合はseat5で797ファイル、node0で925ファイル。DAA 33,529の停止時候補と選択子は同じDAAでBlueが異なる。ブロックIDと親子を照合し、4台復帰後に履歴を固定する。seat7の回帰はnode0復帰確認後。履歴読取用の別版 `60b1aec34c` はソース確認済みで実行物と実履歴は未確認。
- `4f1af9fe9a` のLinux配布候補に以下の差分は含まない。`b491e76306` の所有者単独の応答と原本の再利用は `396268dba5` でremoteとkaspad_libのテストソース型検査、64 MiBスタックで鍵関連の抽出30件に合格。支払元なしのdispatch試験は型検査のみ。`e9021568a7` のMAD2可決・否決・失効と初回EXEC会計の台帳試験は `c1b97f5fe7` で合意コアのテストソース型検査に合格。両方とも統合実行待ち。
- seat5の過去のCargo timingsとcgroup計測ではgate322の3本一括releaseは334分06秒、754/814単位を再利用、jobs=1、平均1.03 CPU。gate407は451分50秒、694/815単位を再利用、jobs=1、平均1.05 CPU。今回はノードとCLIを別ホストで各4ジョブとしたため、完了時には同じ対象別に比較する。GCEでの実測は未実施。

### 2026-12-21 17:54 JST 初回有償EXECとLinux並列ビルド

固定ソースは `4f1af9fe9a4047a108194ddaca2e085c6110904d`。この記録以降の文書差分はビルドに含めない。

- `26baad276e` で共同Readyを待つ他の案件があっても開設した一部充当済み案件の順位を保持し、提案と準備中の合計7件を待ち行列からの移行にも適用した。未発効の旧案との混在を避けるため `4f1af9fe9a` で v4 の識別子を `mad2-plans/v2` に更新した。v3の合意IDは維持。Rust抽出15件合格、修正後の合意コアのテストソース型検査合格。実台帳の未使用履歴と公開発効点は未確定。
- `685c1738f2` で[TB1KEY02の保管分離](docs/maintenance/tb1-key02-custody-1221.md)を通常のHolderに接続した。型検査、Rust抽出29件、Python中継13件、試験用要求と応答の往復に合格。公開の署名と新規委任は未実施。
- 隔離316 DAA会期04は別版 `63a63e777c`。DAA 154で8台同期、役務4席、原資128件。Blue 418でPANEL適格ディーラーは4/4、必要数3。Blue 509でReady累計32件、524で共同Ready取込。G7到達と、今回の固定版の実証には数えない。既存のMac再生待ちは `c0a7d8dab1` のまま。
- 公開RC3は17:51に選択DAA 33,529、Blue 133,870で4台一致。3台でGitツリー、Cargo.lock、Rust 1.93.0、コミット取得、再現用パラメーター、元プロセス、起動引数、復帰先を事前確認した。初回のsystemd起動はHOME未指定で停止操作前に終了し、設定後に再起動。17:52にseat5でEVM有効のkaspad、node0でmisaka CLIの通常停止・DB閉鎖後にreleaseビルドを開始。各8 CPU、約24 GiB、Cargoは各4ジョブ。全CPUの利用を許可し、リンクとIBD復帰用のメモリを確保する。ホストごとに既存キャッシュを読み取り専用の下層として再利用する。
- 両方のHeartbeat担当が同時に止まらないようにする。ビルドサービスは `t12-parallel-4f1af9fe9a`。正常・異常終了時に元のサービスを復帰し、元の実行物と起動引数を再照合する。node0復帰後にnode0、seat7、中継で取込の安定、同期、同一選択点とPALW commitmentを2回確認し、seat7の合意コア回帰を起動する。17:54にseat7と中継はBlue 133,871で一致。新規配備、Fence、初回復旧、同一有償Claimの公開4台Finalはいずれも未実施。
- 証跡は管理領域 `comparison-04/build-4f1af9fe9a` の `check*.log`、`started2.log`、`continuity.log`、`sequence.log` と各台の `job.log`、資源統計、実行結果。完了後は個別の終了結果、バイナリ内のコミット、SHA256、試験名・件数、4台復帰を照合する。成果物の結合は同一ソースの配布単位で行い、機械語や中間オブジェクトは合成しない。

### 2026-12-21 BFT追加予定に応じた初回有償EXECの準備

[RFC-0007](docs/rfc/0007-bft-model-admission.md)・[ADR-0007](docs/adr/0007-bft-only-model-admission.md)・[RFC-0012 §3.5](docs/rfc/0012-bonds-budgets-and-slashing.md#first-paid-exec)・[ADR-0012](docs/adr/0012-role-bonds-budgets-and-slashing.md)。実装候補 `e7a14c8645`。新規提案を対象にした未発効v4の合意IDを更新。単一の待機枠だけを使う旧候補の検査結果やIDをそのまま公開発効に使わない。

| 段階 | 経路と照合点 |
|---|---|
| 受付・準備 | CommonOpening → record_opening → plan_opening。第1世代の提案ごとに原期限とアンカーを記録。選択予算のtickで既存の未割当額と新規実加算を使用。一般の配賦、既存契約、MOE3の準備金から流用しない |
| 採否 | NOは同じ遷移で、失効や競合は次の予算更新で解放。YESと初回開設は元の案件を照合して移管。採択・開設前にFastJobやEXECで支出できない。署名担保・役務・資料容量・G14条件を維持 |
| 観測 | model-allocation の firstExecPool.planned、refundedSompi、deductedSompi と mad2-admission の同じ提案を照合。会計期の総振替上限は返還を含め7件。既に上場したモデルは従来の履歴移行規則で別に確認する |
| 検査 | 比較04の plans-first-exec/metadata4.log で固定版の既存依存を使った consensus-core のテスト含む rustc --emit=metadata 型検査成功。log4 でRust抽出13件成功。うち1件は1〜7提案の全採否と6通りの初期残高、計1,524ケース。Pythonは python.log の47件と related2.log の127件成功。後者は既存のuvキャッシュでcryptographyを有効にした |
| 未実施 | 同版Cargoで first_exec、first_lead、mad2_conflict、G14、FastJobの統合実行、停止DBの履歴、IBD、公開用ビルド・配備・Fence、同時採択と4台の同一有償Claim Final。隔離316版 `63a63e777c` と再生待ち `c0a7d8dab1` は今回の実装を含まない |

17:29 JST、旧RC3の公開4台でDAA 33,520到達とSmolLM2配賦発効を確認。33,501からの再読は同一結果。33,520の選択点と同DAAの直後の選択子も4台一致。比較04の listing/archive-33520-check2.log は公開観測のみで、停止DB照合は未完了。初回未使用、移行・署名・配備の可否をこの結果だけで判断しない。TB1初回復旧と初回EXEC枠は公開未発効。

### 17:19 JST 市場開設と初回有償EXECの競合範囲

- [市場開設](consensus/core/src/palw_state_v2/common_admission.rs)ではモデルごとに [MOE3初期状態](consensus/core/src/palw_model_market_v1/moe3.rs) を作る。初期実準備金・拘束seedともに0。BFT承認済みの2市場に同時に外部LP資金を用意する条件はない。仮想準備金を支払いには使わない。
- [初回有償EXEC v4候補](consensus/core/src/palw_bond_budget_v1/first_exec.rs) ではworker予算の実加算だけを使う。待機枠1件・期中振替上限7件。同じブロックの2件はモデルID順、最初の1件が全額確保済みで共同Readyを待つ間は次の振替も保留。比較04の既存抽出試験 `exec-unit/slot-3` 8件成功で同順位、補充、期中上限、共同Ready遅延を確認。公開発効や2件とも即時に推論できることを意味しない。
- Mac固定版 `63a63e777c` の回帰710件成功、除外13件。選択親の再生3件成功。旧規則の通常EXEC見積444,562,014,000 sompiは固定入力の加算頻度により34,731または36,384で到達する試算。v4を含まず、公開の到達時刻は予測しない。比較04の隔離試験は17:18開始。v4再生は同じ資源の解放待ち。
- 親の次候補 `a8ff515127` に `e382a6c288` の公開v3委任を別保管先で署名・結合するCLIと `e9ba691562` のG14/Final再開時の同一親・状態根照合を統合。比較04の `sibling-e9ba69/log` で後者の抽出4件成功。CLI全体のCargo回帰、世代ごとのKEY02の保管先間自動往復、公開4台での同一ClaimのFinalは未確認。進行中の固定版に両変更は含まれない。

### 17:13 JST 公開4台の独立pinと有償運転の原本保全

統合候補 `07ac4add95`。公開はRC3のまま。比較04の `listing/*-archive-check.json` で、公開4台が選択DAA 33,509と最初の選択子33,510について同一の親、状態根、UTXO commitmentを返すことを確認した。これは停止DBの独立pin取得の予行。監視は33,513まで観測済み。配賦の実発効、停止DBの全期間照合、初回未使用の確定は別途必要。

| 経路 | 検査したこと | 残る確認 |
|---|---|---|
| `857387f18c`・`9ba4050eca`・`07ac4add95` [履歴照合](docs/maintenance/audit-lead-history-1221.md) | RC3での期開始の飛越、独立pin、同じDAAの親子、共通部分にある所有者・初回受理と停止先頭までの連続性。比較04の `listing/audit-final` でPython93件成功 | 33,520以降の4台観測、各停止先頭、Linux読取器、実DB4台の共通部分とその後の利用。原本の取得元・初回履歴・発効点までの照合が済むまで有効化しない |
| `2d5ed674dd`・`a21a973249` TB1資料保管と役務鍵署名 | 公開4席の保管先競合は次のpollへ戻す。CLIは4署名の原本を選択親再照会より前に同期保存。RPC失敗でも既存の出力先へ再署名しない | 通信再開、席別手数料、原期限、共同Ready、後継世代への実動。出力ファイルだけで受付済みと判断しない |
| `8fa5fb234c`・`c05c52608a` 後続JobとOriginal | 並列v1で選択親の認証済みEXEC、空きslot、受付終了の一致時に限り追加需要から外す。既予約は維持。通常の有償Originalも外側の保存前に原本を保持 | 全体の型検査、再起動と再編、異なる原資での連続Job、G14と4台の同一Claim Final |
| `672450da11` MDC-24旧債務 | 未発効の移行資料で原資・Work・Ticket・受取先のゼロ補完を拒否する回帰を追加 | 合意コアの `mdc24_offline_replay_matches_selected_award_and_v2_digest_without_activation`、旧履歴2系列、合流会計、UTXO取扱いの採択・実証 |

既存rlibを使い比較04の `inbox-04/log` で保管処理3件、`binding-02/log-full` で署名journal・有償Original・並列条件16件の抽出試験に成功。CLIエラー型等を最小化した部分検査であり、統合Cargo、実鍵、実送信の試験には数えない。進行中の `63a63e777c` 統合回帰→保存親再生→隔離316試験、および `c0a7d8dab1` 回帰の順を維持する。今回の変更は両版に含まれない。次の統合回帰にはcore・CLI・remote・RPC・t12-market-closeの対象試験を含める。公開署名、配備、QF1の変更なし。

### 17:01 JST 上場時の市場と初回有償EXECの原資を分けて診断

統合候補 `dfa6f4b1d6`。RFC-0016の市場は実入金ゼロで開設できる。仮想準備金は現金化できず、RFC-0012 §3.5のworker報酬、署名担保、手数料には充当しない。`scripts/ops/testnet12_first_exec_preflight.py` の `--ports` 4件、`--pins` 既知4台の識別情報、`--model-id` 対象ごとの指定で採択前にも照合する。候補の同時開設を仮定した不足額は対象件数×444,562,014,000 sompiから現存待機枠を引いた下限。既存の待ち行列・当期の追加振替上限・選択世代の共同Ready・Blue/DAA締切を別表示する。将来の採択、初回未使用履歴、署名見積、個別担保、役務・検証容量は確約しない。

公開RC3の4台でDAA 33,509の7モデルを2回照合。いずれも初回復旧なし・専用枠未発効。未発効の残額は不明のまま扱う。途中で選択親が交代した観測は破棄し、全台で取り直した。証跡は比較04の `listing/*-observed.json`。署名・送信・配備なし。

`5eef561d21` で現世代のEXEC窓と4台診断を追加。期開始の選択ブロックが遅れた場合、実際の開始点から計上し次境界はFence起点に保つ。`e548374f7c` はCLIで期・発効境界をまたぐ見積を保留、`1792fe874a` はTB1の費用と席別の釣銭、選択・仮想DAAを照合。統合後のPython回帰111件成功（比較04の `listing/alltests`）。generation.rs単体は既存rlibで型検査成功。統合Cargo・隔離運転・公開Finalは未確認。進行中の別版のビルドや待機中の `c0a7d8dab1` には今回の差分を含めない。

### 16:53 JST 4台の履歴と初回EXECの期末処理

統合ソース `c0a7d8dab1`。公開4台は旧RC3。16:52 JSTの監視でDAA 33,506。選択親の監視は継続中。公開署名・送信・配備はこの作業では行っていない。

| 修正 | 検証範囲 | 次の確認 |
|---|---|---|
| `0b96652078` [4台の停止時点が異なる履歴の照合](docs/maintenance/audit-lead-history-1221.md) | Python 62件、既存ライブラリと現在の t12-market-close でRust 13件成功。異なる先頭、同一DAAの後続ブロック、重複資料、差分不一致、保存検査を含む | 実際の停止DB 4世代の取得元・選択祖先、発効点までの未使用と全予約の帰属。単一の共通点の一致から署名可否を決めない |
| `5ef2c92d6e` 部分充当中の資格喪失と期末共同Readyの再評価 | 初回EXECの抽出試験13件成功。旧ライブラリの期替り処理では専用行を消去し、通常枠計算で控除を欠く。候補の allocation_v3、first_lead::ordinary、model_available を含めて再検査した | 実際のPREPARED受理、署名見積、FastJobと通常登録、選択親の完全な差分・取消・再適用。旧実行物との混用を避ける |
| `7347234660` 同居v3のKEY02本人署名直前にTB1KPF01・選択状態を再確認 | 現行 common_keys と既存ライブラリで6件成功。要求だけ残る場合は保留 | Holder統合検査、分離保管席での受渡し認証と所有者側の署名記録・再開条件、運転時費用委任の確認が必要 |
| `725048338c` 技術適合とMAD2採択をRPC・CLIで区別 | 静的照合。技術検査のみでの自動採用は新規経路に見当たらない | RPC・CLI回帰と実応答確認 |

先行の `63a63e777c` 回帰と隔離316試験を維持。実行前の `e4c9fe7e1e` 待機ジョブは統合版に置換した。合意コアEVMの `first_exec`、`first_lead`、`unsigned_fast_job_`、`exec_without_first_debit`、`g14_final_tests::` と保存親の2試験を `c0a7d8dab1` で直列実行待ち。前記抽出試験は公開発効や実動Finalの証跡には含めない。

### 16:43 JST 初回有償EXECと公開旧版の照合

- 公開4台は旧版で稼働。Linux配布版 `d153a6f22a` のビルド後に対象ノードを従前の実行物で復帰。再起動に伴うpeer IDの変更を検知し、サービス、実行物、RPC、選択履歴を再照合。DAA 33,501の4台の親子を旧規則で再生し一致、認可3/7。DAA 33,502で初回復旧用の支払入力5件を4台で確認したが、予約・署名はしていない。次の観測はDAA 33,503。配賦発効点33,520の前後を `b906fc8acb` で追跡中。発効前の履歴採取だけで過去の未使用を認定しない。
- `555e469528` の合意コア対象回帰は26件合格、4件は別途実行用。新規採択と同じDAAでの振替、共同Ready遅延、期越え・失効、責任額・消費一回、G14再適用を確認。別実行のDAA 33,240保存親による通常枠試算は合格。v4仮想境界の試験では33,520でroot・保存バイト列・予算・復元と再適用が一致したが、増分計算側の期限索引が不一致。予算だけを進める試験が期限処理を欠いた。
- `e4c9fe7e1e` では公開台帳照合と共通の `testnet12_mad2_fold.rs` で空ブロックを処理する。旧規則の既存ライブラリで同じ保存親から仮想33,520、33,620、33,621の3点で復元、取消、再適用の一致を確認。これらの数値は試験入力。v4の同一性検査と `unsigned_fast_job_` を含むCargo回帰は先行検査と隔離試験の後に直列実行予定。合格前に新規則の有効化を判定しない。
- 公開の旧モデル移行には登録以降の帰属・利用・解放履歴と選択祖先を固定し、Fenceまでの利用を再照合する必要がある。TB1初回復旧、共同Ready、実際の見積・担保・資料容量を照合したJob受理、同一ClaimのG14・異議期間後の4台Finalは未実証。今回のLinux版はv4を含まず、公開切替を行っていない。

### 16:13 JST 選択親からの初回EXEC受付検査

- 先行版 `04011a060b` の合意コア EVM 対象回帰は19件成功、4件は明示実行用。別途、保存したDAA 33,240の親で通常配賦試算は成功。初回EXECの将来境界を仮定した試験は差分の取消後、再適用した状態と最初の計算結果の同一性で失敗。公開台帳上の不一致を検出したものではない。該当DAAと差の内容は未確定。
- `34c4618747` は初回予約を手で作っていたG14試験を正規の MOE3 予約振替から開始する。準備済みの認可・役務・検証者の選出と承認は試験入力。抽出試験8件で振替まで確認。`4772ae0b07` は通常配賦の控除額と専用枠の4台照合、`f538ad26bf` は保存時の規則IDと復元時の検査。`555e469528` で統合し、予算、root、保存バイト列、派生状態を区別して照合する。合意コアの対象回帰を開始。ノード側の統合回帰、公開発効と実際のFinalは未確認。
- 16:11 JST の稼働3台の選択 DAA は33,491で一致。4台目は従来版のビルド中。16:13 JST の4席の読取専用照合では、公開鍵資料と接続設定が一致。指定された4保管先とも ROLE 条件、手数料、委任、保管設定と役務所有者・Ready手数料用の鍵ファイルが未配置。1席は所有者と役務の保管先が異なる。秘密鍵の内容は開かず、署名・送金・配備は行っていない。公開復旧の署名条件と未使用履歴の確認が残る。

### 16:21 JST 旧モデルの帰属とTB1の起動条件

- `476311880b`、`61efe6b054` の[旧モデルの照合](docs/maintenance/first-lead-history.md)では、後続のAttemptとRiderを含む全件の受理クラスと所有モデルを検査する。固定点と同じDAAの別ブロック、予約解放、帰属不明と期限切れを回帰に追加。既存ライブラリで選択したRustの抽出試験19件が成功。非公開メソッドに依存する失効・取消・移管をまたぐ追加試験は統合Cargo待ち。実際の全期間の未使用は未確認。
- `5c7b5e68c6` の `testnet12_tb1_holder_authority.py --inventory-only` で16:13取得分を再読。接続4席一致、指定場所の不足は設定20件と鍵ファイル8件。bond 6は所有者と役務の保管先が分かれ、初回の鍵登録だけではv3の後継役務を起動できない。316 DAAの未署名案は診断用。鍵の内容は取得していない。
- `41fbe3617f` は同じHolder内の個別指定と包括委任の重複支払いを防ぐ。両方に旧予約がある場合は保全し自動送信を停止。複数席間の調整と後継原資は別途確認が必要。統合 `c61a316d69` でPython対象10組136件成功。ノード側の `ordinary_role_publication_reopens_only_its_original_fee_reservation`、署名済み予約の復元、実台帳での運転は未確認。

## 2026-12-21 LLM model NFT の表示用メタデータ

[仕様](docs/rfc/0007-bft-model-admission.md#model-nft-display)・[運用手順](docs/maintenance/model-nft-metadata.md)。初版は選択台帳の現委員によるオフチェーン承認を使用する。受理済みの取引形式、モデル追加・停止権限、PALW の進行に変更はない。

| 工程 | 実装・参照 | 確認状況 |
|---|---|---|
| 選択モデルと委員、署名、画像 | 459973d0ef、mad2_admission::metadata | 既存依存物による Rust 抽出試験3件。定足数、期間、異なる署名対象、PNG 検査に合格 |
| 起案から承認・集約 | 5aac9ef38f、mining model-metadata | 実委員の運用鍵を用いた署名なし |
| 表示 RPC | d6a2f51653、model-nft-scope / model-nft-metadata | ファイル制限2件合格。署名付き試験データを実際の JSON 生成部分に通し、両サイトの表示処理が受理、別の選択先端では拒否 |
| ウォレットと Explorer | 227745ab4b および一覧の順次読み取り | ブラウザ描画、期限、入力変更、通知遅延、同時読み取り制限等7件合格（模擬 RPC） |

6230a0b079 で Rust 1.93.0 の cargo check --locked --offline --tests が4分42秒で終了コード0。対象は kaspa-consensus-core、kaspa-consensus、kaspa-rpc-service、misaka-cli（paid-devnet）。型検査に既存警告あり。CLI のコマンド解析と選択台帳の fixture を含む Cargo 試験の実行、実際の委員定足数を用いた原案から配布までの通し確認、ノード再起動・再編・世代交代、公開配備と表示実測は別途確認する。TB1 の先行検証バイナリには未搭載。

7076456ef9 のソースから CLI の審査・集約、署名記録、画像検証を抽出し、Rust 1.93.0 と既存ライブラリで15件合格（上表の3件を含む）。異なる選択先端・DAA・方針での拒否、同じ署名の再利用、不完全な署名記録による再署名拒否、4席中3席の集約、PNG 読み戻し、表示開始・終了を確認。試験用の鍵のみ使用した。

## 2026-12-21 TB1の役務間通信と再開

[RFC-0006 §5.1](docs/rfc/0006-tb1-randomness-and-release.md#tb1-vss-resilience)・[RFC-0020 §4.1](docs/rfc/0020-devnet-release-and-migration.md#tb1-vss-trials)・[ADR-0006](docs/adr/0006-threshold-randomness-and-custody.md) を適用。通常Court・隔離316候補。公開条件・署名定足数・発効値は変更しない。

### 失敗会期と事後照合

16ca53a05c、隔離第2会期の第1世代。8台の選択状態は Blue 419 で一致。PANEL の私的交換締切は Blue 318、Ready は Blue 401 以上 417 未満。2件は Blue 402 に収容、DAA 201 で受理。dealer 0 の席1・3のみで、適格は必要3件に対し0件。Blue 453、DAA 226 の8台一致を確認して停止した。途中に手動照合があり無人合格には含めない。

| 用途 | 配布資料 / 12 | 相互照合資料 / 48 | dealer 0〜3の順で入力が揃った席数 |
|---|---:|---:|---|
| PANEL | 11 | 21 | 2、0、0、0 |
| EXEC | 12 | 38 | 3、3、1、1 |
| ROLE | 7 | 11 | 0、0、0、0 |

停止後のファイル情報を testnet12_tb1_trial_inventory.py で再集計。ROLE は交換締切前の停止時点。ファイルの存在から時刻、内容の有効性、資格を判定しない。PANEL の席0で dealer 1 の行が欠落。4席×3用途のログに全経路の完了は記録されていない。準備から最初の締切まで約34秒という推定はホストの記録に基づく。加速だけで失敗したとは判定できない。

### 通信候補の確認と残件

- 2f1b3366b8 までの準備・受信処理に ef8a8b495a までの修正を統合した専用候補。ログの VSS window observed は最初に窓の閉鎖を観測した時点。elapsed_ms は準備後から締切までの上限の目安。再起動や中断を含む値は比較しない。
- Rust 1.93.0 の単独テストで巡回と TCP 24件、受信・署名原本・保管確認の抽出試験9件が通過。後者には実際のチャネルを使った保存前後の選択変更、受領通知の不成立、同一資料での再試行を含む。Python の関連7モジュール80件が通過。Cargo の全体検査は別途必要。
- 明示実行の panel_routes_recover_after_a_late_listener は1用途の4席、1席30経路。最終席まで通常20.360秒、席3の処理を2.5秒遅らせた場合24.486秒、後者の外向きタイムアウト3件。これは TCP と巡回の測定で、4バイトの応答を使う。署名・保存・他用途の競合を含む所要時間や公開の目標値には転用しない。
- ビルド中の 2f1b3366b8 は先行版。固定した処理が終了したら、候補を統合し、remote・kaspad・core の型と対象回帰、使用バイナリの埋め込みcommitとSHA256を照合する。比較は同条件の新規隔離会期ごとに行い、通常速度・加速、役務停止と復帰、再編、同期、4世代と第5世代以後、公開4台の同一有償ClaimのFinalを個別に確認する。いずれも未実証。

### 追加の障害対策と比較条件

- 受信した行の保存では、同期後から新しい原本を公開する直前までに選択状態が変われば公開を中止する（f891c3662a）。原本と受領記録の両方を失った場合は、この仕組みだけで過去の受領を再現できない。バックアップと署名記録の照合が必要。
- 隔離環境の起動時は空ブロック限定の許可と選択親子を固定する。4台の停滞時だけ同一経路の再接続か同一ブロックの再中継を試す（d9f1984fee）。8台移行後、空ブロックの許可に遅れて取引が到着した場合は、排他的な記録でブロック提出との競合を解決する（4360cf1c03）。署名や支払のやり直しは禁止する。
- 143d266f96 で関連 Python 9モジュール100件、文書構造検査は合格。Rust 1.93.0 の保存・署名関連の抽出試験は再検査で10件合格。統合ビルドと8台実証の結果は別に記録する。
- 比較用の第3会期は先行版 2f1b3366b8 を使用する。新規genesisに固定した隔離4台の起動後、Blue 2 で再中継、Blue 4 で再接続を自動実行し4台が追随した。これは起動段階の観測で、役務の交換成功や適格数の証跡には含めない。

### 3用途が重なる場合の通信試験

第2会期で4席が準備を記録した時刻は13:08:15.235〜15.429、Blue 318 の次の許可要求は13:08:49（JST）。差の約34秒は締切までの実時間の上限を推定する参考値。起動完了からの差は約32秒。これをもって通信だけが原因とは判定しない。

後の用途へ発信する前に、締切の早い用途に未完の受信があれば、既に接続待ちの相手を最大1回先行させる。ヘッダを読む前に相手の用途を断定しない。発信試行まで再度譲らず、5回ごとの公平性のための発信機会も譲らない。元の受信・発信検査と1巡回1接続の上限を維持する。

4席で3用途を同時に開いたTCP試験 concurrent_purposes_until_panel_complete では、PANEL 30経路が全席で揃うまでの時間は次の通り。Rust 1.93.0、先行版は4ce9141851の巡回を抽出し同じ条件で測定した。追加の回帰を含む26件が合格した。

| 席3の開始遅延 | 変更前 | 変更後の試作 | 変更後の再測定 |
|---|---:|---:|---:|
| なし | 38.141秒 | 29.958秒 | 28.430秒 |
| 2.5秒 | 39.162秒 | 32.555秒 | 38.156秒 |

4バイト応答での観測。遅延ありでは再測定が約34秒を超えており、固定時間内の完了を保証しない。割当の原期限を変更せず、署名・保存を含む隔離会期ごとに検証する。

### 隔離316候補・第3会期の復旧と資料交換

2f1b3366b8 の隔離用8台で初回復旧を Blue 292、4席の鍵登録を Blue 300 までに確認。Blue 308 で独立した支払原資128件。資金確認後に8台を再起動した。空の子ブロックの提出記録を確定中に監視側が一時ファイルを検知して中断。8台の記録と提出原本、子に役務取引がないこと、未処理の署名・予約がないことを照合した。

4a62636863 の監視処理は同一許可・原本で提出中に限り、時計を進めず最長2秒待つ。開始前の残留、許可置換、親子不一致、未確定のままの期限切れは停止。Python の関連9モジュール107件合格。署名済みの委任と原資を維持し、Blue 309 で8台の選択状態、取込世代、役務、原資の一致を確認して再開した。

| 第1世代 | 交換が完了した席 | 完了した Blue | 再起動後の最長経過 |
|---|---|---|---|
| PANEL | 4/4 | 316 | 36.821秒 |
| EXEC | 4/4 | 324 | 57.771秒 |
| ROLE | 4/4 | 327〜328 | 68.061秒 |

12件すべてで個別の締切前に交換が完了した。一時的なタイムアウトも観測した。この回は中断を含む復旧試験に限定する。無人運転、公開時の所要時間、98bef63fae の巡回変更の効果を示す成績には含めない。

Blue 401 で空ブロックを取り消した後、集約ノードで確認した Ready が8件から16件に増える途中に監視を停止。元の許可の終了、提出前記録が前の親子のままであること、8台の選択親・原資・取込世代、取消記録、追加分を含む16件の原本を照合した。復旧用コントローラで元の指定取引を維持し、追加の確認記録を別ファイルに保存して再開。初回復旧の再実行や同じ取引の再署名はない。

[隔離8台の照合結果](docs/evidence/palw/tb1-panel-ready-1221.json)では Blue 402 に10件、403 に6件を収容。8台の受理記録を突合し、16件の重複なし、隔離手数料合計4,608,000 sompi を確認。Blue 418 で各ディーラーの Ready は4席ずつ。選択枝上の締切と全8台の応答が一致し、PANEL は適格4件で必要な3件を満たした。EXEC と ROLE の Ready、共同準備、後継世代、同一候補での有償 Job・G14 Final はこの証跡の対象外。

再発対策 258efbb7ce は次回の監視用。取引許可の発行前に250ミリ秒静置し、発行後は時計を止めて同じ親で伝播を待つ。元の指定取引・原本をすべて含む増加だけを再審査し、提出記録と8台の収容結果を照合する。伝播待ちの上限は10秒。関連9モジュールの回帰116件合格。上記 Blue 401 の復旧後に統合したため、この自動処理の実機試験は未実施。

[同じ会期の共同 Ready](docs/evidence/palw/tb1-joint-ready-1221.json)。Blue 506 で新着取引が6件から8件、さらに16件へ増え、先行監視処理は集約ノードへの伝播中に停止した。8台の同じ選択親、元の取消記録、提出前の記録、全原本、前段の支払いと未使用出力を突合し、元の指定取引を維持して復旧。以後の新規許可から 258efbb7ce を使用した。自動復旧の実績には含めない。

- EXEC は Blue 507 と508で10件と6件を収容し、523の8台で4ディーラー各4席を確認。共同取引 TB1JRD02 は Blue 523 で収容。524で4台ずつ2組の選択先端・原本・両用途の締切・各席の一致を照合した。事前委任にある別々の33入力を使用し、全件の受理と隔離手数料9,466,000 sompiを確認した。Job、EXEC・PANEL の開示、ROLE 後継、報酬決済はこの記録の対象外。
- 44c0eeec09 で用途別の照合、1b316b5903 で分割原資の検査を追加。承認済み方針の原資一覧、4台の分割受理資料、使用前の出力・選択枝、支払元・期限・金額・釣銭を検査する。従来の釣銭単独の検査条件は維持した。Python 10モジュール157件合格。最初の検査で変数の受け渡し漏れにより9件がエラーとなり、修正後に再実行した。

[第1世代の3用途と受理記録](docs/evidence/palw/tb1-three-ready-1221.json)。2f1b3366b8 の同じ隔離8台で、ROLE の Ready は Blue 658 で10件、659で残り6件が受理された。Blue 675（DAA 337）で4ディーラー各4席、8台の選択枝と応答の一致を確認。PANEL・EXEC・ROLE で各6件が次ブロックに回り、受理時の署名原本は各々一致。最初の照合では ROLE の支払元を初期の分割出力からしか検索できなかったため、受理済み取引の釣銭も追跡した。16件とも同じ支払者の先行 Ready 出力に対応し、共同取引を含む49件の入力はすべて異なる。手数料は計14,074,000 sompi。

8台で EXEC の Blue 551、PANEL の568を読み直したところ、いずれも Coinbase 1件のみ。この世代で有償 Job の締切取引は収容されていない。Ready の定足数成立は、役務の引継ぎ、消費側の証明書成立、有償 Claim の G14 Final を示さない。中断した会期のため、無人連続成功にも算入しない。

6c2741078d と 14b16e745b の [受理記録の検査](scripts/ops/testnet12_tb1_ready_ledger.py) は、委任・分割受理が検証済みの同一会期を前提にする。保存済みの実行ディレクトリ（--run）、PANEL・EXEC・ROLE の各観測ファイル（--panel、--execution、--role）、共同準備（--joint）を絶対パスで指定する。出力の SHA256 は上記 JSON の replaySHA256。8台の選択履歴を再取得する処理は含まない。5モジュール107件の Python 回帰が合格。確認用の入力や署名資料は配布しない。

### 隔離316候補の後継鍵の停止点と修正

[Blue 856 の観測結果](docs/evidence/palw/tb1-role-856-1221.json)を保存した。2f1b3366b8 の8台で Blue 846、853、855 の受理まで一致。856（選択 DAA 427）の TB1CRA01 はブロック収容のみで、受理を確認する子は未提出。次の DAA 428 用の後継鍵 TB1KEY02 は4件署名済み、登録0件。隔離用の進行許可は1件を指定していたが、テンプレートは同時に4件を含められず、追加の24標本はすべて同じ別の1件を含んでいた。標本は独立ではない。元の許可は期限切れとなり、8台は通常停止した。旧許可での再送や再署名は行っていない。

387fc50b4d と 759dbe97dc では、隔離時計の進行許可に限り同じ先端と DAA に対する署名原本2〜4件を事前に固定できる。テンプレート内の対象は許可されたうちの1件に限定し、署名を含む内容を照合する。収容後は実際の対象を確認して残りを再評価する。公開の取引受理条件、定足数、原期限は維持する。5d9a6a98f9 の Python 8モジュール222件と、隔離許可の Rust 抽出試験9件が合格。後者の1件では保存済み4原本を Python が作った1,347バイトの許可と照合し、4件すべてが一致し、各第1入力の署名を1バイト変えた4件すべてを拒否した。実送信、後継世代の発効、無人継続は未実証。

### 2026-12-21 公開G14とGC2発行復元の追加回帰

5cbe1f6b87 は公開専用の記録があり G14 原本が欠落・破損した場合の旧 Gate C への分岐を拒否。通常入口の既存検査を通じて当該状態を作れることは未確認。ee1cd9d2ee は全幅のGC2消費記録を旧形式の索引と区別し、重複を拒否する。0035f3a837 の kaspa-consensus-core で既存キャッシュを使った cargo check --locked --offline --tests が2分21秒で合格。実行回帰は別途判定し、今回の運転中の隔離ノードにはこの差分を反映していない。

[12月17日の有償Jobの記録](docs/maintenance/testnet12-sessions-1216.md#t12-1217-award)は別の短窓隔離会期。SmolLM2-1.7B の1件目は抽選未達で Claim なし、2件目は G14 Final が DAA 1,863 で成立、選択 DAA 1,927 で4台一致。自然受賞・報酬拘束・決済は0件。今回の TB1 会期および公開 Testnet12 の実績とは分ける。

e8b7174bfc で合意コアの EVM 有効時の対象回帰52件合格、7,046件対象外。G14 原本欠落時の旧契約への誤分岐、GC2 消費記録復元、MDC-24、画像承認条件を含む。be39253237 の misaka-cli のテスト対象を含む型検査は2分13秒で合格。

### 有償 Claim の Final 後の受賞原資要求

[隔離34の時刻と件数](docs/evidence/palw/testnet12-fence-30835-rc1/isolated-paid34-1217.json)によれば、BASE 提出から87.822秒、89.383秒、89.934秒で異なる親に3回要求し、DAA 1,866で上限に達した。次の推論前ログは120.284秒後。該当する原資要求の読み取り記録は0件。当時の 106253615b の CLI は選択先端を再確認しても BASE の待機終了を確認せずに要求枠を消費できた。同版の floor_submission_wait_v1 に実測時刻を入れると、G14 BASE の120秒設定で残り32.178秒、30.617秒、30.066秒となる。待機中に枠を使い切ったことが有力な原因で、原資抽選の成否は不明。受賞記録はなく、決済処理自体の成否は判定できない。

1804a46cb9 は成功した BASE 提出と同時に待機開始を記録し、他の保留理由や抽選準備の表示が入っても期限までは CLI に待機を伝える。抽出したノードと CLI の判定を組み合わせた3試験で、実測3時点では発行せず120秒の境界以降に再評価できることを確認した。528f7754d8 はロック競合後に発行元と親を再照合し、予約別と会期共通の残枠を両方確認する。52067c95bc は8台の発行元識別と会期上限を起動時に確認する。次回は同一会期の同一 Claim で原資要求の読取、抽選、受賞記録、拘束、成熟、決済の順に照合する。抽選結果は保証しない。

次の有償試験では CLI の source_request_published と producer の award_source を親・Claim・予約で関連づけ、read、funding_checked、class_lost／network_lost／draw_won を区別する。network_check_error は落選に数えない。draw_won や submitted の後も選択台帳の palw_awarded、権利消費と報酬出力、成熟・決済の照合を要する。先行する TB1 のみの試験には有償試験の実績を付けない。

5d9a6a98f9 の統合型検査は、後継世代の freeze 投票の試験において RecoveryPurpose が Debug を実装していないため E0277 で終了した。d9401c061a は等値を保ったままテストの表示要件だけを修正。Mac で kaspad と misaka-cli の cargo check --locked --offline --tests（kaspad/evm、kaspad/private-integration-clock、misaka-cli/paid-devnet）が2分43秒、警告あり、終了0。テスト本体の実行や新バイナリでの再実証は含まない。再試行前に12月20日の使用終了済みのテスト実行物 kaspad_lib-bb0680bb519f53eb と kaspa_consensus-007f8e198acfdd05 の生成元・参照・未使用を確認し整理した。実空きは13,791,100,928 B から14,277,914,624 B。DB、署名資料、検証記録と再利用する実行物は保持した。

14:54:53 JST に公開稼働3台で選択 DAA 33,463 が一致。4台目は Linux ビルド中。通常の＋100は33,563となるため、33,520への初回専用枠の遡及適用は行わない。

### 2026-12-21 15:10 JST 統合候補 63a63e777c

[隔離34の原資要求と実行ログ](docs/evidence/palw/paid34-source-trace-1221.json) は [12月17日の受賞記録](docs/evidence/palw/testnet12-fence-30835-rc1/isolated-paid34-1217.json)の3親で要求の SHA256、Claim、予約を照合した。cac3c70b8d の初回照合で sourceProducer 0 を node-0 と解釈してログを見つけられなかった。63a63e777c は起動時に固定した topology の SHA256 と実運転時の構成を照合して appdir を引く。該当ログは node-1/node.log。対象3件に対応する producer の read、抽選、提出の記録は0件。worker 10 は DAA 1,866 から同一予約の上限到達を397行出力した。これは新しい要求や落選の件数に算入しない。再確認には python3 -B scripts/drills/testnet12_source_trace.py に停止会期の runtime-eight ディレクトリを指定する。

| 担当経路 | 実装 | 受入条件と残件 |
|---|---|---|
| 隔離の後継鍵・前任証明書・世代開始 | ac0b231c22 | 残り1件の単独許可と受理直前の再開でも8台の直接の子で受理を確認。実運転での後継発効、連続世代は未確認 |
| 署名済み受賞取引の再開 | d2ff45dcbb | 保存先の照合、重複応答後の次の選択先での再審査、不確実な送信の回数制限。未受賞の予約解放は元の予約、期限、未消費を確認して終了。実受賞・決済は未確認 |
| 統合確認 | 2320191ca5、63a63e777c | Mac の kaspad と misaka-cli の隔離機能付きテスト型検査は警告あり、2分49秒で終了0。以後の差分は追跡 Python と試験のみ。疎な作業ツリーでの不足資料3件を同一版から展開して Python 10群241件成功。Rust 試験本体は別に実行する |

[合意コアの追加回帰と市場負荷](docs/evidence/palw/t12-core-market-1221.json)。公開用機能の試験実行物 e8b7174bfc を再利用した。63a63e777c までの consensus/core、Cargo.lock、utils、負荷試験スクリプトの差分は空。既報の52件を除外した追加対象で458件合格、8件は通常実行の対象外。8件のうち保存親と配賦規則3件、既存台帳での権限切替1件、署名準備と市場負荷2件を別途実行して合格。DAA 22,933 の移行原本は今回の探索で見つからず、4ノードの最新取得に依存する試験もこの実行物では未実施。保存親の試算は以前の通常枠と一致した。公開発効日や有償 EXEC の受付時刻を保証しない。

| 市場部品 | 参照処理 p99 | 高速処理 p99 | 同じ結果の確認 |
|---|---:|---:|---|
| 上場中の一括処理の締切 | 187.000 µs | 73.250 µs | 9,600操作の永続化、取消1,920件 |
| 通常の連続板の各ラウンドの照合時間合計 | 41.122 µs | 31.789 µs | 9,600操作の永続化、約定4,230件、取消857件 |

両方で参照処理と高速処理の出力指紋・総バイト数が一致し、処理残は0。単一ホストでの PALW トークン選択との並行試験であり、実 LLM 全体やネットワーク遅延・決済時間を測ったものではない。

15:10:08 JST、公開稼働3台で選択 DAA 33,469 が一致。Linux の既存ビルドと元のノードの自動復帰監視を維持。旧候補の未起動の待機を置き換え、Mac 隔離版 63a63e777c の作成を開始した。12月20日の flate2 追加前の旧合意コア中間物3組（7ac7afbe76560dec、5b97b8ae42b1b112、0d685e151c38c080）を未使用確認後に整理し、実空きは14,236,225,536 Bから16,158,699,520 Bになった。既存の公開取得用試験実行物は別途ハッシュ確認して保全した。隔離版完成と公開4台の復帰後の照合を待ち、同じビルド先で隔離機能付きの回帰を直列に実施する。公開への適用と QF1 の変更はこの段階では行っていない。

### 2026-12-21 15:18 JST 隔離受賞と世代交代の観測条件

11fddaa87e で受賞・TB1・起動条件を合わせた Python 15モジュール331件が24.089秒で合格。以下は隔離運転の補助処理で、ビルド中の 63a63e777c の合意規則には変更なし。

- 40d28f296d は未受賞での予約解放と受賞後の決済を別に扱い、独立して残る Job の結果を待つ。隔離34の3要求を落選として集計しない。次の有償会期では同じ Claim で要求の読み取りから受賞・決済まで確認する。
- 3a3679744a は署名前の資料保管設定IDを保全。2f1b3366b8 の停止済み第3会期の保存資料と当時の CLI で再照合した。8席の役務IDと8席の保管設定ID、準備した各原本が一致。ディスク空きの変動で報告全体の単純比較は不一致。空きと予測残量は各観測時点の下限と計算式を別々に検査し、他の項目は一致を要求した。新規署名・送信なし。
- 733ce36538 は分割Readyの支払元、ROLE freeze、後継鍵の実際の収容順と選択子による受理を監査する。第6・第7世代の準備を含む無人運転は未確認。

別件として、委員未登録の自律起動で genesis モデルを使う場合の有償契約は未解決。common_admission の class・artifact の識別だけでは paid_submission/capital、paid_registration、ordinary_capacity が参照する決議由来の実行条件を復元できない。genesis に固定した実行条件と既存の採択済み契約の区別が必要。今回の隔離34の原因には算入しない。

### 2026-12-21 15:29 JST 隔離第4会期の準備と公開側の進行

[前会期の39資料の指紋、Readyと受理の再照合](docs/evidence/palw/tb1-ready-52-1221.json)。第3会期（2f1b3366b8）に保存した8台の観測と選択履歴から、10ブロック52件の署名付き取引・支払いの受理先を再確認した。PANEL・EXEC・ROLE はそれぞれ4 dealerが各4席。共同ReadyはBlue 523に収容、524で受理。ROLE freezeは846で収容、847で受理。856収容のROLE結果は子が未確認で52件に含まない。全世代の進行、EXEC・PANEL公開、G14、報酬決済を証明する資料ではない。

- 99ded0abb5 は各世代の確定した日程に基づき、Readyの選択子と共同Readyを観測・保存する。次世代は実際の受理順の鍵4件と前任証明書、開始原本から日程を復元する。前任が開始待ちから再確認状態に移った後も、同じ割当と認証情報の照合を要する。f1e1c2b4db は片方のJobだけ受賞した場合も状態を分け、未提出を落選に数えない。Pythonは台帳試験の指定名を修正し、18モジュール367件合格。委員・支払plan期限後の当選受付のRust試験 222570b7ec は追加のみで実行待ち。
- Mac隔離ビルド 63a63e777ca6a25607a5ab3e552bbc2412a5b7aa は15分52秒で終了0。misaka-rfc12-private-node の SHA256 は 25d335be953fbe1d32892e5f6bee8febf0961108688f8cdeaf4fa1b018b4f56f、misaka は 4b4051f6500a43f7028eabeb306223e30d505354783bd5b6c4779ec43258427c。埋め込みを確認。上記追加のRust試験を含まない。旧試験実行物6本と、現存する合意コア2種のどちらとも依存指紋が一致しない12月19日以前のP2P・合意中間物9本を未使用確認後に整理。実空き13,873,008,640 Bから14,805,823,488 B。復元用の旧コア、DB・原本・証跡は保全した。
- 15:25:20に公開稼働3台は選択DAA 33,474で一致。4台目は既存Linux配布版をビルド中。通常＋100は33,574、33,520に初回専用枠は遡及しない。旧版の復帰と4台一致、選択親の復元、Macの統合回帰を順に確認する。
- comparison-04 の queue04.py は上記検査の合格後に限定して新規隔離1会期を準備する。stage04.py は15モジュールの読込先と8台分のポートを事前確認。前回の署名・時刻・進行許可・PIDを流用しない。起動中の親子関係、同じgenesisと選択先、毎段の停止条件を照合し、失敗時の自動再署名を行わない。隔離専用で公開操作なし。会期未開始。

### 2026-12-21 15:34 JST 公開有償Finalの前提とTB1交代境界

[通常枠の時刻試算と入力](docs/evidence/palw/t12-ordinary-room-33474.json)。公開3台の14:39:44〜15:25:20で選択DAA 33,457から33,474、毎時約22.4。資本配賦33,520は同日17:28頃。通常枠は保存親33,240の資本入力を固定した再生に基づく。1 DAAに原資加算2回なら有償EXECのモデル報酬枠は34,731（23日深夜）、1回なら36,384（27日未明）。通常ブロック枠34,948（24日朝）と分ける。初回専用枠の遡及なし。公開Finalは早いケースで24〜25日が暫定目標。加算ペース・資本が変わった場合や実際の正規見積、TB1公開復旧、当選・G14と原契約の条件次第で遅れる。実際の発効後に4台の配賦・予約・残額で見直す。

- 68510b981b は署名期限を過ぎた未認証のROLEを拒否し、認証済みの後継は開始再検査の段階でも元の役務期間内で観測する。fdcab733da は先代の証明書収容を直接の選択子による受理と照合。固定した隔離候補に観測部を組み合わせたPython 127件、監査を含む統合後の対象84件合格。重複あり。待機中だった隔離試験の制御だけをqueue04bへ交代し、同じビルド・公開4台復帰確認・回帰を待つ。第4会期未開始。
- b594e103f4 は候補だけが元の予約期限を越えた場合、選択親で同じ予約が有効で未消費の場合だけFinalを再審査する。期限後の候補は署名しない。Rust抽出2件成功。de8d4bb30e は未達会期にCLIの未受賞解放記録を残す。関連Python 112件成功。統合点348a0231bc。新しいCLI差分は作成中のLinux候補に含めていない。Cargo統合試験・実機での有償Finalは未確認。

### 2026-12-21 有償EXECの受付機会と会計期の再照合

Linux候補 d153a6f22 と ecbda59c55 の[初回枠照合](consensus/core/src/palw_bond_budget_v1/first_lead.rs#L261)と[EXEC見積](consensus/core/src/palw_model_market_v1/moe2/settlement.rs#L315)は同じ。T12候補v3は1 Leadと320,084,650,080 sompiの組を要求し、発効点は33,520未満。[公開条件の再生](consensus/core/src/palw_state_v2/tests/first_lead_capture.rs#L243)では有償EXECはブロック単位0、負債下限と報酬上限から444,562,014,000 sompiが必要。金額だけを揃えても初回枠を使用できない。通常枠での受付は別途可能。

[15:25の見積](docs/evidence/palw/t12-ordinary-room-33474.json)と[会計期切替](consensus/core/src/palw_bond_budget_v1/allocation_v3.rs#L336)から、原資加算ペースと資本入力を固定し、他の消費がない場合の残りを算出した。

| 加算回数/DAA | 最初の必要額到達DAA | 次期開始DAA（対象外） | 差DAA | 約22.4 DAA/時での残り |
|---|---|---|---|---|
| 2 | 34,731 | 34,960 | 229 | 614分 |
| 1 | 36,384 | 36,400 | 16 | 43分 |

[EXEC closeで全額の予約を照合](consensus/core/src/palw_state_v2/private_moe2_settlement.rs#L185)する。未予約分を次期に持ち越す前提を置かない。表はFinal期限を表さない。TB1の日程と選択親のBlue・DAA、残額、担保、他予約、役務容量を実際のcloseで照合する。次の検査では、低活動・複数期での受付機会の有無、期末直前の予約と期をまたぐ精算、再編・復元後の重複防止を確認する。公開値の採択や合意規則の変更は行っていない。

## 2026-12-21 13:09 JST 公開Final引継ぎ後の照合

公開Testnet12の3台は13:07にselected DAA 33,422、Blue 133,652、SmolLM2認可あり、配賦予定33,520で一致。Linux配布用ビルドは前担当から引き継ぎ継続。公開4台の復帰、署名、配備、発効、Job、Claim、Finalは未確認。公開用の新規署名・台帳変更操作は実施していない。通常の将来Fence（直前の正規4台一致＋100）では初回Lead V3の厳密な33,520前の条件に間に合わない。遡及せず、発効後に通常経路の配賦と債務を再観測する。EXECの通常報酬枠444,562,014,000 sompi、正規見積、liability、準備済み役務、選出資料を別々に確認する。初回Attempt可否を有償EXECの判定に転用しない。

### 隔離316候補の段階別結果

通常Courtの新規有償devnet-1、非GC2、非FastFinal、ノードとCLIは16ca53a05c。公開固有のsuite、日程、初回権には転用しない。最初の会期は起動時スタック不足で終了。別の新規会期でDarwinノードの主スレッド上限を設定。初期の接続・選択ブロック再配送に操作を含むため、一連の無人実証には数えない。

- 4台で同一の選択親を起点とし、前任3席による初回復旧をDAA 145、Blue 292で受理確認。Blue 300までに4つの役務鍵を受理。初回の分割取引はRPCのis_orphan表記差で中断したため、既存の署名原本とpoolを照合して再署名・再送信せず回収。ブロック収容と後続の選択受理を分けた。
- Blue 308、DAA 153、virtual 154で8席に各16件、合計128件の独立した支払入力を確認。8席の役務・費用・継続委任署名をネイティブCLIで検証。4台を新規DBから同期し8台で選択親、役務、UTXOの一致を検査。全台通常停止後に同一DB、同一時計原点で再起動し、全8台の受信プロセスと4席の役務準備を確認。
- PythonのRPC修正はdc1115546c（同等3094600f85）、8台の取引照合は81e78555a9。実行時には対象ファイルを作業ツリー外の専用領域から読み込んだ。端末の手順は隔離会期固有。後継世代、再編、公開BFTや公開Finalを証明しない。

保管済みの隔離原票を以下のSHA256で識別する。原本や署名用の資料は配布しない。

| 対象 | SHA256 |
|---|---|
| 隔離設定 after.json | 8316a926002a38fc479c236bbe40e818dbacd50a3686c5644b86ef685e1e7a25 |
| 初回復旧と鍵受理 submitted-and-confirmed.json | 5d364edcf468c5d6bc76b59e0a63d066ef8108e7255737132dad02b980a58192 |
| 後継候補の分割 accepted-7.json | 69b79779bd5bc7e5b7d22cca6e9cb6914eb2bdbba30abd51210bf747e7a3c1e8 |
| 8席の署名検査 verify.json | 331949a6c3afea8e2e7daf5683c74f47dba2114a9379a39c828ea90cb854bc6c |
| IBD照合参照 readers-ready.json | b2c9cce3fad9b0ccbbc51271b8311366473110abcf64de2bfe092a746dbbef76 |
| 再起動後の8台 observer-report.json | 653596aba3ea76d7d2b9d5f09df32fd11c9adf139e8fcad6cadfb3c224ae138a |

13:10 JST の稼働3台はDAA 33,423、Blue 133,654で一致。統合候補 `ad2ae84f42` に[公開役務費の監査](docs/maintenance/tb1-public-funding-1221.md)、隔離8台の取引検査と通常IndividualのEXEC署名予約前のPANEL候補支払先検査を統合。TB1日程・隔離会期・継続委任・初回枠履歴等のPython回帰106件成功。CLI変更3ファイルはRust構文確認済み。型検査・実行試験は未実施。隔離第1世代はBlue 380時点で役務資料交換にタイムアウトがあり、PANELの期限内の完了と後継への移行は未検証。

12月20日 [Mainnet必須機能の統合表](docs/maintenance/testnet12-mainnet-integration.md)。公開Testnet12で初回配賦DAA 33,520の両枠予約と最初の有償Finalを優先し、後続の経済・市場・認証を同じ網で実証する。両更新とも未配備。

[公開FinalのS2復旧記録](docs/maintenance/testnet12-final-sessions.md) で隔離8台の第2世代起動と支払い104件を照合。Blue 1,644でDAA 821となりROLE確定条件を満たさず停止。ブロック手動中継を含むため無人判定は未達。公開初回権は未使用。

## 2026-12-20 Testnet12 次回通常Fenceの統合

[引き継ぎ指示書](docs/maintenance/tb1-next-fence-1220.md)に従い、TB1担当が統合と公開検証を一元管理する。TB1側 `ed4862d6d4` と市場側 `e01efdd7d7`（実装 `d1d60494bb`）が統合元。EVMのPQ移行だけを除外し、既存EVM署名・残高・nonce・入出金を維持する。UTXO、市場、独立したネイティブAccountの対象署名は含める。Mainnet発効は対象外。

同じ通常FenceにTB1復旧・ROLE世代交代、MAD2・全7モデルの認可、初回配賦保護、低活動時の成熟・拘束回復、上場15合意分×40回・10合意時間後の連続板、市場高速化8項目、MDC-24、旧DB移行、Pruned／Archival同期と再編復元を含める。旧債務・原期限・定足数・支出journalを保護する。独立したMAD2初回発効点は流用しない。公開規則の採択、資産・互換性・回帰検査と隔離実証後に候補を固定し、Linux配布版を一括作成。公開4台の同期・切替準備を確認し、正規selected DAA＋100を基準に発効前後を照合する。現時点で発効点未設定、公開配備・公開初回復旧署名なし。

### 12月20日　6項目と並行Job（設計 `373cf23d4d`・`cc922fe35d`、未発効）

[RFC-0020](docs/rfc/0020-devnet-release-and-migration.md) に従う。初回配賦の対象を一括評価し、期の総予算内で初回専用の報酬とブロック枠を分離し、両枠が揃えば初回配賦と同時に1 Leadを予約する。市場開設順・同順位は完全長ID順。不足時は通常の累積を待つ。支払いと発行の累積上限は維持する。異なるJobは原資と資源の独立性を個別照合して並行する。4件は固定上限にしない。前任の認証と後継の開始を分ける。既存契約の期限、G14、異議、成熟、署名、定足数を維持する。

| P0 | 通常入口と保存・復元 | 発効前の必須検査 | 現状 |
|---|---|---|---|
| 初回配賦 | capital-preflight・全モデルの会計と予約 | 同時発効・部分成立、独立担保と役務容量、署名前と期替わりの両枠 | 実装中 |
| 初回Lead累積 | budget fold、モデル別と全体の使用可能額・初回識別 | 直前・一致・直後、競合、資格喪失、失効と充当の一回性、旧履歴移行 | 専用上限・価格・期限・移行の版固定前 |
| TB1 | HolderとROLE、署名原本・候補別保管・送信履歴 | 4世代の連続運転、先行準備、欠員時に後継権限なし | 隔離Blue 912の選出7・6・0・2、2席未登録 |
| Claim上限 | resident_miningと資料、役務・支払・期限別予約 | 個別飽和、独立案件の継続、正規終端で一回だけ解放 | 実装中 |
| 成熟・資金拘束 | mine-paid-series、Job別計画と実UTXO・手数料 | 独立Jobの重畳、前件の未成熟出力拒否、各Finalから決済まで | 実装中 |
| 低活動 | Holderの定期走査・永続位置と未決義務 | 無流入・役務復帰・不足理由・再開条件、原期限内に再検査 | 実装中 |

各項目で再起動、再編、IBD、4台の状態root・残高・予約・未決義務・終端を照合し、待機開始、阻害条件、条件成立、実際の再開を記録する。未採択条件、未接続経路、未検証項目を残したまま公開発効しない。公開4台の正規selected DAA＋100を原則とし、EVMのPQ化は対象外。

### 統合時の検査と残件

- `template.rs` の初回選別と補充でROLE競合の繰延べ、支払済み照合、市場の受付予算が残ることを確認。取消優先、Massと検証量、PALWの同時負荷は実測前。RPC 227はFence一覧、243は状態搬送。paramsId・scheduleId・fork ID、MinimalGC2、common admission、UTXO、journalのundo/redoを境界前後で照合する。
- 一括PQ切替は無効を維持。非EVM規則と公開市場の移行、既存・genesis市場の起点、乱数欠落時の扱い、資源上限、MDCの成熟・経済条件は採択と検証が必要。設計整合性検査や部分試験を公開実証に数えない。
- 統合前の隔離版 `df09a44755` でBlue 908から4台再開。支払担当の1台のみreleaseを保持し他3台は空。未収録で停止し、再接続後の署名済み取引の伝播を追跡する。

## 2026-12-20 Mainnet初回公開

[隔離v6の起動前検査](docs/maintenance/listing-clob-1220.md#capacity)と[実行記録](docs/evidence/palw/mainnet-v6-capacity-1220.json)。`3b397f4cab` のmarket-capacityと `3083a80eaa` の検査器。Rust 3件合格、合成設定18件で成功3・想定どおりの拒否15。64注文・MDCありの上限で署名128回、変更4,888キー。実採用親への適用と本番性能は未実証。

[隔離v6の上場と連続板の履歴照合](docs/maintenance/listing-clob-1220.md#stage-audit)。`1925243d61` は指定注文の予約、予想価格・数量、返却、後続の約定から判明する優先順違反を検査。Python回帰201件合格。既存の第40回出力と合成観測を使用。実注文の4台間照合は未実証。

[口座登録・交代の通常入口と検査手順](docs/maintenance/mainnet-initial-1220.md#account-carrier)と[結果](docs/evidence/palw/mainnet-account-1220.json)。本体 `cad21c2d1f`、検査 `91d667e0af`。隔離4台で発効前の旧版DBを再開、選択枝・資金が一致。合成支払入力での登録・交代と復元を含むRust 2件、Python 195件合格。発効済み口座の送信・選択、通常支出と復旧は未実証。

基準 `a0e31990db`。新設paid devnet-1の口座登録・交代を、既存の管理署名から独立したML-DSA-87手数料入力、保存済み取引、RPC受付、選択後の世代確認へ接続する。署名済み本文の所有者と用途、発効、承認、既登録、内部番号の予約、支払元の登録状態、手数料上限、選択枝の変更を検査。既存のgetPalwFenceScheduleに隔離専用の読取を追加し、op 243の親と最新の選択状態を区別する。保存・原子作成後の送信応答消失時は同じファイルを照合し再署名を防止。入金・EVM残高・nonce、POSITION、未決決済、他の取引との競合は候補ブロックで再判定。凍結中の通常手数料を禁止し、独立復旧の成立とは分ける。試験は同じ実行物のCLI・通常の署名と受付・再開・再編で判定する。

[上場15分×40回からの連続板](docs/maintenance/listing-clob-1220.md#priority)の価格・時間優先の照合を強化。4台の観測器 `c40199e0cb` は同値の逆順、優先注文の飛ばし、部分約定後の不正な再約定を検出。Python 193件合格。実注文の4台一致・同時推論は未実証。

[隔離Falcon設定と手順](docs/maintenance/mainnet-initial-1220.md#falcon-trial)と[結果](docs/evidence/palw/mainnet-falcon-1220.json)。Mac隔離ビルド `15845020c1` 終了0。新規devnet-1の4台で発効前のCLI・親状態・初期資金9出力がDB再開前後で一致。`f9301ccf6d` で正常4件と拒否10件、`3e0a8b96bb` で登録・交代・復旧のオフライン署名を確認。次は口座登録の資金付き送信と発効後の取引・独立復旧。公開配備・Fenceは実施していない。

RFC-0001 §10.5・0015 §9.2。基準 `0e1992d1a9`。隔離専用の新規paid DevnetでノードとCLIの両方が固定したFalcon設定を読み込む。通常のpaid manifest組立直後、GC2・ROLE・TB1の前にgenesis・元paramsId・元scheduleId・復旧rosterと費用・発効順を照合。元DBに後付けしない。異なる設定・重複鍵・境界逆転を拒否し、登録開始と支出切替をスケジュールに反映。4台の起動・再開時の設定と親状態を照合する。発効後の鍵登録・移行・取引・復旧は別の受入検査。公開設定は対象外。

[連続板の売却可能量と内部購入単価](docs/maintenance/listing-clob-1220.md#depth)。`68d083d3e2` の合成試算で30ロット中12ロットの部分約定と、同量の買いが5件に分かれ対向上限4件で全体拒否となる場合を区別。4台の観測を入力するCLIを含めPython 189件合格。実需、発効後の実売買と同時負荷は未実証。

RFC-0016 §11.8の流動性診断は `f2473bed8a` から。隔離v6の同じ選択親で採取した4台分の連続板・全残注文・所有者別POSITIONから、仮の新規売り注文が消費できる指値別数量と両側の費用を計算する。対向なし、数量不足、自己取引、対向上限、板容量、内部購入の端数、観測欠落を検査。合成条件は1ロット1原子、指値下限90、売り30、内部購入70,000 sompiのうちLP用20,000、実準備金500,000、仮想500,000、在庫200原子。乖離は同じ量あたりの買い手支出と売り手手取の両方を示す。売却可否の保証、実需や性能の合格値にしない。

[初回配賦・4台のDB再開](docs/maintenance/mainnet-initial-1220.md#four-reopen)と[検査記録](docs/evidence/palw/mainnet-four-1220.json)。Rust `951c0da491`、上場・連続板の履歴照合 `49060a24ba`、隔離起動器 `d1973928cc`。core 207件、旧台帳移行とMDC長期各1件、Python 185件合格。隔離4台で別Genesisの2回ともArchivalとPrunedのDB再開前後に親状態・初期資金9出力が一致。容量監視でCargo終了−2のため、署名とcommitを確認した実行物を診断に限定した。配賦と市場は未発効。実売買・有償Job・長期同期・配布版は未合格。

初回配賦の署名照合を `f99735b8e9` から修正。隔離候補の `assign-capital` と手数料負担者は選択先端H、認証された親、所有者・担保・未配賦を固定する。親の試算が許可した配賦とHの正規補助金による予算更新後の全試算をop 227に照合する。配賦期切替、予約や他者配賦による試算変更、再編時は再取得。署名前の判断のみ。合意の採否、既受理予約、保存形式は不変。対象回帰と隔離ノード・CLIの組合せを確認する。

[上場清算・返金・MDC計上](docs/maintenance/listing-clob-1220.md#v6-pay)と[再現記録](docs/evidence/palw/mainnet-v6-settlement-1220.json)。Rust `7496b937f3`、照合器 `07af05155b`。第40回の清算、返金100・売却代金9,025 sompiのキュー消費、Burn 975からCredit 780、次の120秒で追加予算1、巻戻しと再適用を確認。連続板復元時の両側手数料内訳と順位を検査。容量監視でリンク後にCargo中断、同一試験実行物の直接実行206件、旧DAA 22933移行とMDC 60日各1件、Python 181件合格。4台のRPC・Coinbase・UTXOは模擬。実ノードでの支払い、追加発行、両同期と公開発効は未達。

`cb6ae045f4` からの隔離v6決済検査。第40回で買いを売りより1刻み高く設定し、返金と売却代金を同じ親状態に予約する。正規の決済キュー消費、保護境界と2 DAAの隔離成熟、次の120秒で追加予算、逆適用・再適用を同じ台帳で照合する。保存復元では約定索引の両側で同じBurn・登録者配分の改変と対向順の欠落を拒否する。照会器では当該親と子、全注文・受取人、約定の前後で同じ4台を固定し、実応答・模擬応答を区別する。

[隔離v6の実装・検査](docs/maintenance/listing-clob-1220.md#v6)と[コマンド・ログ指紋](docs/evidence/palw/mainnet-v6-checks-1220.json)。Rust `3eaa4ff311`、照会器 `53a6e26b2b`。BFT新設市場の第40回清算・予約解放・空板への移行、取消優先と価格・時間優先、復元、最適化8項目を対象に検査。core 206件、MDC長期と旧台帳移行各1件、CLI 45件、EVM 2件、Python 172件と型検査が合格。64注文の合成負荷で清算p99 5.7685→0.4880 ms、連続板照合0.2010→0.1755 ms。連続板DBは0.2625→0.7463 ms。乱数欠落時の750秒受付終了を使用。認証済み乱数、既存市場の明示移行、実推論、実ノード4台・両同期の確認は未達。公開配備・発効は行わない。

[現行の市場計画](docs/maintenance/listing-clob-1220.md)を `dc61764c97` に更新。市場ごとに上場15分×40回から価格・時間優先の連続板へ移行する。最適化8項目は両段階で必須。以下の6分版の数値は旧契約の記録に限定する。

[隔離v5の実装・再現手順と実測](docs/maintenance/mainnet-market-1220.md#mdc-rolling)。Rust `4cb13cbe74` と照会器 `df5579fc6a`。MDC-24の累計件数制限を世代管理・時刻別集計へ変更。core 201件、旧台帳移行、型検査とPython 164件合格。市場の清算p99は6.180 → 0.628 ms。4台照会は模擬。実モデル併走・実ノード・発効は未達。

MDC-24の長期検査は `8fcf457ca7` から。隔離v4の履歴再生を維持し、新設の隔離v5で累計件数による清算停止を解消する。発効前債務なしの専用genesisに限定する。公開profile、旧補助金、受取権とWork条件は変更しない。

| 入力と通常入口 | 保存と再開 | 事前検査・受入試験 |
|---|---|---|
| v5 MarketTrialFile → CLI / private node → Params | market.mdc、両fingerprint、CLOCK | v4と混用不可。未成熟と新規予約、作業量と差分に上限 |
| position-limit → prepare_limit → close | OPEN、CLOSE、PENDING | 未成熟余力を受付前に確認。枠不足なら新規のみ保留、既予約を解放。取消・受賞で清算枠を流用しない |
| 保護済みかつ成熟 → mature → 120秒周期 | 最終計上回、全市場の端数、当期と前720世代 | 境界直前・直後、時計飛越、重複、失効、旧版と同値 |
| 正規受賞 → issue → auction-status | 元の原資・Work・Ticket、世代別消費、時刻別累計と30日窓 | 同時刻、30日左端、5倍、長期再生、過去世代の再計上拒否、再起動・破損・逆適用・再適用 |

[候補 `040bba0cd1` の検査記録](docs/maintenance/mainnet-market-1220.md#round-checks)を追加。後続Jobの費用上限、注文群の独立再計算、返金・売却代金をUTXOまで追う照会器を実装。型検査、core 196件、DAA 22933移行、上限2件、Python 157件が合格。清算p99は5.812 → 0.477 ms。4台応答・実出力は模擬。実ノードでの通常運転と初回公開判定は未達。

後続Jobの上限を `b0e01f31ca` から追加。mine-paid-series が所有者の登録・採掘許可、Panel、PLAN6・DEAL2・C1、GC2役務原資、供給者の全応答許可を各Jobの枠と照合する。未消化枠は別Jobへ移さない。manifestのSHA256・費目別記録・署名journalと選択枝を再検査し、超過・Court予約中は新規署名を保留。既署名の義務・旧manifestの復元と一回決済の確認は分ける。

4台照合の拡張は `078902c4a3` から。隔離用v4の単一市場で締切前後に同じ注文ID群を `palw auction-status --round` と getMoe3Position に渡す。台帳のOPEN、価格・所有者予約、FILL、CLOSEと同じ選択親の保有残高を照合し、入力・清算・配分の各ハッシュと残余を別計算する。通常の単件照会、保存形式、合意、公開profileは維持。ネイティブ試験の再編と復元、観測の改変拒否、実ノード結果は別々に判定する。

市場の統合版 `3cfba080aac0434a21afd1d5a734840e15344e81` は専用ブランチ `codex/mainnet-market-optimization`。core 196件、保管済みのDAA 22933移行、署名3件、Python 80件と型検査に合格。選択枝の署名前検査を共有。120回のローカル比較で締切p99は6.077→0.545 ms。実モデル併走・実DB・4ノードの確認は未達。[8項目の詳細と再現手順](docs/maintenance/mainnet-market-1220.md)、[実測](docs/evidence/palw/mainnet-market-load-1220.json)、[移行と検査](docs/evidence/palw/mainnet-market-checks-1220.json)を参照。

市場は [8項目の入口・保存・復元・事前固定した試験条件](docs/maintenance/mainnet-market-1220.md) をすべて必須とする。7c4b7c7ddd起点の専用worktreeに先行5項目を統合。公開配備・Fenceは対象外。

独立試験版 `d0444a2d626b86dccc6a8c926cb89b706a7a35cf` でcore 129件、CLI 43＋19件、EVM 2＋4件。実行コマンド・中断と再開・未達・経済比較は[統合検査](docs/maintenance/mainnet-initial-1220.md#統合検査と比較試験)。MDCの外部価格・収録遅延・受取人変更に増益例あり。数値採択、長期発行の移行、隔離実動、公開照合、Mainnet発効は保留。

[LLMarket初回公開の工程・依存・合格条件・引継ぎ](docs/maintenance/mainnet-initial-1220.md)を基準とする。

独立候補 `codex/mainnet-initial-1220`。基準 `6b36a0f470`。配賦・後続Jobの署名制御 `4f69b74cbd`、Falconの署名・登録・実行 `12aa7bf3e6`、バッチ清算・MDCの整数計算 `0826e82767`。[検査コマンド、対象profile、復元・未検証項目](docs/maintenance/mainnet-initial-1220.md#checks)。個々の版の合格は統合候補の合格に繰り越さない。Testnet12を操作せず、配布・4台の発効照合は公開担当へ引き継ぐ。

## 2026-12-20 TB1世代交代と署名済み取引の復旧

12月20日 [隔離v4の支払元分離](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-split-1220.json)。新規委任の席別原資と共同搬送原資を分離。旧台帳Blue 741は上限3件、模擬分離後12件、2席の再編後6件。運用197件合格。新規隔離4台で分割4件受理。Blue 92で再起動後にHolder 4席と69出力を照合。Blue 293・DAA 146で初回復旧、4鍵登録、計9件の会計を4台照合。Blue 628で共同Ready成立。共同用の不確定予約1件を保全、ROLE Ready支払い上限12件。隔離台帳のBlue 878でROLE Ready 16件と4台の定足数成立を確認。隔離版 `7a95936a64` でBlue 902・DAA 450のROLE freezeを4台で確認。支払いは1件、250,000 sompi。Blue 908・DAA 453で短期freezeを1件収録。統合版 `9c6c51e718` で隔離4台を再起動。Blue 909でrelease、910でROLE publicationと後継日程導出を確認。Blue 912で後継鍵2/4。追加4台をIBDし、Blue 922で4/4、923で前任認証を8台で確認。旧候補が残るためef4193a1c6で選択枝の検査を追加。後継開始と無人4世代は未達。公開署名・配備なし。

12月20日 [ROLE入口の支払元検査](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-role-bound-1220.json)。隔離4台はBlue 741・DAA 370で正常停止。3席の予約により3ディーラーへのReadyは最大3/必要9件。`721ebd4ad5` は原資上限と短期freeze重複候補の検査を追加。原本保全、4世代と公開署名は未達。

12月20日 [共同Readyの候補選別検査](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-producer-1220.json)。`fded1ab5af` の隔離4台でBlue 627・629・630の追加支払い候補は計0/36。`fb11a5c381` で再編の受理履歴を照合。支払済み役務の復元と無人4世代は未達。配布・公開署名保留。 同じ隔離版の再接続で3台が各333・334・338本文をIBDし、4台一致。合流後は支払い1件・役務未成立が再現。

12月20日 [再編後の追加支払い保留](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-joint-fee-guard-1220.json)。`c4c5718ef9` はHolderの署名前・送信前検査を追加。単体3件と型検査を確認。4台の実動と支払済み役務の回復は未達。公開保留。

[共同Readyの重複と再編の実測](docs/maintenance/tb1-generation-1220.md)。候補の混入は旧12/12→修正0/12。次は合流時に役務記録を伴わない支払いの再作成防止と復旧を通常workerで検査する。隔離v4の費用担当、実支出再編、4世代、公開の順で再判定。

[隔離支出後の再検査](docs/maintenance/tb1-generation-1220.md)。`3e129ec3af`。4台の実受理を起点に5取引・22出力、復元DB、追加の新規同期、VSS再開を確認。次にPANELの各期限、公開Ready、後継の支払予約と世代更新を追跡。公開復旧権は保留。

[遷移・依存・事前検査・公開実測](docs/maintenance/tb1-generation-1220.md)。

[隔離4席の検査](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-runtime-1220.json)。Mac固定版 `84612a6d45`。起動・委任 `c99b975a05` → 費用 `8aee0e2743` → 17出力の照合 `785b1c6a46` → 実候補と支出競合の検査 `36f3eec607`、`6b36a0f470`。Python 347件合格。次は初回5取引の予算と正規搬送、4世代の役務、署名済み取引を含む再編、長履歴同期を別々に確認。公開初回署名は保留。 隔離DAA 141・Blue 283で4台の実候補（DAA 141・Blue 284）の署名前検査に合格。復旧取引の受理は未成立。

[隔離用委任v4の検査](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-duty-1220.json)。`841b52a4c4` は委任2件合格。同一実行ファイルの標準試験318件合格・5件除外。専用ノード・CLI型検査終了0。新規リンクと通常起動に必要な容量、実際の費用委任、4席と4世代の一貫運転は未確認。

Rust候補 `62a833c4b8` と同じRustソースでremoteライブラリ317件合格・4件除外。`3f9728138d` の公開RC3照合は初回未使用。構造採択済み。公開の定数・署名・配備は保留。

| 工程 | 入口・保存先 | 次の確認 |
|---|---|---|
| 隔離台帳 | `82f71f332e`、[専用genesis](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-generation-1220.json)、ノードとCLIの `--tb1-generation-rules` | Rust規則6件・型検査合格。MSKPDV02の委任経路と実ノード起動は未確認。v3の公開限定を維持 |
| 日程・予約 | `testnet12_tb1_generation_calendar.py`、[履歴](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-calendar-1220.json) | 4案×3系列の必要条件を再現済み。実台帳で共有枠・受付と実処理時間を照合 |
| 隔離専用委任 | paid-devnet CLIのResidentAuthority作成・署名・検査、常駐Holderの起動・署名時、元のintentとpacket | 局所委任v4。専用genesisと規則の発効、2署名、公開用v3との混用拒否、支払元・保管・再開の同一条件を検査。実費の委任と4席の実動は別に照合 |
| 4席の設定・復元 | `testnet12_tb1_startup.py --holders`、`testnet12_tb1_holder_authority.py`、所有者・役務者の各journal | Bond 6の別保管、運転費用、資料保存の実接続。同一割当で切断・再起動・二重支出防止を確認 |
| 発効 | [公開計画](docs/maintenance/testnet12-public-cycles-1217.md)、[検査表](docs/maintenance/testnet12-release-checks-1216.md) | 隔離4世代、再編、DB復元、IBD、資産保護、採択後に統合候補を固定。独立Fenceと初回復旧を別判定 |

## 2026-12-19 21:12 JST SmolLM2-1.7B資本配賦受理、TB1復旧未成立

4台で配賦受理DAA 32,521、発効予定33,520を確認。再送禁止。旧EXEC期間満了、初回復旧なし。役務4席の公開鍵と接続候補を照合。次は役務の資金・通信・保存と日程の実行可能性を確認し、正規のTB1復旧を経て有償Jobから4台Finalへ進む。[実測と残件](docs/maintenance/testnet12-mad2-first-1217.md)。

## 2026-12-19 20:22 JST SmolLM2-1.7Bの採掘認可

署名済み提案と開示を復旧し、3/4のYESでBFT承認。決定DAA 32,506、採掘認可3/7を4台で照合。次は配賦と有償Jobから同一ClaimのG14 Finalまでを確認する。[復旧・投票・残件](docs/maintenance/testnet12-mad2-first-1217.md)。

## 2026-12-19 18:02 JST 公開Testnet12のモデル認可

登録済み。採掘認可は2/7。SmolLM2-1.7Bは署名後・送信前に選択先端が交代した。二重予約と再署名を禁止し、元の署名・支払条件を維持できる正規の提案復旧手順を検証する。[経緯と残件](docs/maintenance/testnet12-mad2-first-1217.md)。

## 2026-12-19 17:39 JST MAD2 委員登録成立

初回登録を4台で確認。次の対象はSmolLM2-1.7Bの提案・開示・投票と全7モデルの実効認可。[登録記録](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-registered-690.json)。

## 2026-12-19 17:34 JST MAD2 初回登録の復旧

公開4台で当初の親と最初の選択子の確定を確認した。登録候補の選択親が交代し、IBMでの設置だけでは登録にならない。管理側とIBMの両方の記録、正規の送信記録、4台の登録・両入力の消費を順に照合する。次にモデル別の提案、開示、正規の定足数、決定、採掘可否を確認する。[実測と制約](docs/maintenance/testnet12-mad2-first-1217.md)。

## 2026-12-19 11:18 JST MAD2 登録候補

退避後の登録候補で両端の外包と署名済みペアを照合する。採掘前の排他記録、収録後の照合が残る。

## 2026-12-19 11:15 JST MAD2 受領後の再照合

元の親と最初の選択子の確定後に再審査。受領後も IBM の最新候補を照合する。受領記録を送信許可として扱わない。

## 2026-12-19 11:14 JST Testnet12 DNS

seeder2・4 の委任先と管理権限を確認後、外部から再検査する。

**12月19日**　[IBMへの転送と採掘候補の読取](docs/maintenance/testnet12-mad2-first-1217.md#probe662)。隔離65件合格。IBM単体DAA 32,302、公開登録未実施。

**12月19日**　[退避後の候補を管理端末とIBMで照合](docs/maintenance/testnet12-mad2-first-1217.md#handover659)。隔離60件合格。候補受領まで。公開退避と登録は未実施。

**12月19日 11:01 JST**　[4台から初回署名時点を復元](docs/maintenance/testnet12-mad2-first-1217.md#issue656)。DAA 32,299、4席の同意と2入力の予約が当初の記録に一致。未確定のため退避未実施。

**12月19日**　[退避後の4台照合と登録候補の再審査](docs/maintenance/testnet12-mad2-first-1217.md#held651)。隔離54件合格。RC3の公開4台では10:55 JST、DAA 32,297で委員未登録、認可0/7。

**12月19日**　[初回登録の未送信原本の退避](docs/maintenance/testnet12-mad2-first-1217.md#hold649)。隔離試験済み、公開未適用。32,293の保存記録では退避不可。再発行・登録は未実施。

**12月19日 10:45 JST**　[初回委員登録の親と最初の選択子の確定判定](docs/maintenance/testnet12-mad2-first-1217.md#child648)。公開4台の選択DAA 32,293で両方未確定。委員未登録、認可0/7。

**12月19日 10:41 JST**　[初回署名前の仮想親集合の再照合](docs/maintenance/testnet12-mad2-first-1217.md#parents647)。運用コードの修正は未配備。4台の選択DAA 32,291、認可0/7。

**12月19日 10:39 JST**　[初回登録履歴の合流重複を検査](docs/maintenance/testnet12-mad2-first-1217.md#merge646)。4台のDAA 32,290で側枝5件に重複なし。委員未登録、認可0/7。

**12月19日 10:35 JST**　[公開4台と7モデルの確認](docs/maintenance/testnet12-palw-sessions-1218.md#materials644)。DAA 32,289で委員未登録、認可0/7。資料検査を強化。

**12月19日**　[Heartbeatの送信記録前後に選択状態を再確認](docs/maintenance/testnet12-mad2-first-1217.md#guard641)。e7c4b6f377は未配備。2構成の型検査と関連35件合格。

**12月19日**　[Heartbeat検証投入直前の親再確認](docs/maintenance/testnet12-mad2-first-1217.md#guard640)。2754d6de68は未配備。2構成の型検査、関連34件と模擬3条件合格。

**12月19日 10:25:41 JST**　[初回委員登録と検証席の準備取引の受理IDを照合](docs/maintenance/testnet12-mad2-first-1217.md#sources639)。公開4台の選択DAA 32,285で委員未登録、認可0/7。

**12月19日**　[Heartbeatの送信・中継時の先端観測](docs/maintenance/testnet12-palw-sessions-1218.md#trace638)。P2PのEVM有効型検査と関連5件合格。未配備。

**12月19日**　[Heartbeat合流2件の生成元を照合](docs/maintenance/testnet12-palw-sessions-1218.md#siblings637)。同じ親集合でseat7が選択側、IBMが側枝。関連12件合格。

**12月19日 10:13 JST**　[公開4台の合流と検証席の準備取引](docs/maintenance/testnet12-palw-sessions-1218.md#traffic636)。DAA 32,280で委員未登録、認可0/7。追加42区間でHeartbeat合流2件。

**12月19日**　[TB1の解放前倒しと予約容量](docs/maintenance/testnet12-palw-sessions-1218.md#early635)。現行期限で早期解放15通りも第3世代の共通候補なし。関連97件合格。

**12月19日**　[TB1第3世代の解放時刻の制約](docs/maintenance/testnet12-palw-sessions-1218.md#release634)。公開履歴2区間の反復では解放を遅らせても共通日程なし。関連96件合格。

**12月19日**　[TB1初回引継ぎの固定間隔を検査](docs/maintenance/testnet12-palw-sessions-1218.md#calendar633)。7種類の候補を照合し関連95件合格。第3世代の共通日程は未解決。

**12月19日**　[SmolLM2の4世代の日程試算](docs/maintenance/testnet12-palw-sessions-1218.md#rolling632)。2履歴共通の候補は第2世代まで139通り、第3世代まで0通り。関連78件合格。

**12月19日 10:03:24 JST**　[初回登録の手数料予約を照合](docs/maintenance/testnet12-mad2-first-1217.md#fees631)。4台の選択DAA 32,276で初回登録未成立、認可0/7。

**12月19日 10:01:07 JST**　[公開4台とLlama復元資料の照合](docs/maintenance/testnet12-palw-sessions-1218.md#materials630)。選択DAA 32,275で委員未登録、認可0/7。ファイル照合試験6件合格。

**12月19日**　[無人推論間隔の実行枠照合](docs/maintenance/testnet12-palw-sessions-1218.md#cadence624)。模擬検査159件合格。公開の推論間隔は未実測。

**12月19日**　[SmolLM2の実行時間を含むTB1試算](docs/maintenance/testnet12-palw-sessions-1218.md#smol623)。保存した公開履歴とMacの同一98位置の入力を使用。公開の推論開始間隔・受賞は未実測。

**12月19日**　[TB1のEXEC締切からFinalまでの枠](docs/maintenance/testnet12-palw-sessions-1218.md#slots622)。公開履歴284区間で比較。期限経過の判定を修正し118件合格。実際のClaim・受賞は未確認。

**12月19日**　[TB1の第3世代の締切](docs/maintenance/testnet12-palw-sessions-1218.md#service621)。実測2区間の反復では世代間隔だけの調整で両方に対応できない。原期限・署名・公開設定の変更なし。

**12月19日 09:45:05 JST**　[初回登録の合流元の親を再検査](docs/maintenance/testnet12-mad2-first-1217.md#merge620)。公開4台の選択DAA 32,270で委員未登録、認可0/7。

**12月19日 09:42:33 JST**　[初回登録の履歴と受理IDを再照合](docs/maintenance/testnet12-mad2-first-1217.md#receipt619)。公開4台の選択DAA 32,269で対象2取引未観測。委員未登録・認可0/7。

**12月19日 09:39:10 JST**　[SmolLM2配賦前の資金照合](docs/maintenance/testnet12-palw-sessions-1218.md#capital616)。公開4台で選択DAA 32,268、未配賦、認可0/7。

**12月19日 09:35:22 JST**　[初回登録の部分署名と別の親への依頼防止](docs/maintenance/testnet12-mad2-first-1217.md#partial614)。MAD2回帰474件成功。4台の選択DAA 32,266、委員未登録、認可0/7。

**12月19日 09:28:53 JST**　[元の親と確定点](docs/maintenance/testnet12-mad2-first-1217.md#anchor611)を4台で確認。選択DAA 32,264、認可0/7。元の親は選択枝上で未確定。再送なし。

**12月19日 09:26:10 JST**　[履歴再開時の合流元](docs/maintenance/testnet12-mad2-first-1217.md#anchor608)を公開4台で照合。選択DAA 32,263で委員未登録・認可0/7。公開署名・再送・配備なし。

**12月19日 09:24:01 JST**　[初回登録の手数料入力](docs/maintenance/testnet12-mad2-first-1217.md#fees607)を公開4台で前後照合。選択DAA 32,263で委員未登録・認可0/7。公開署名・再送・配備なし。

**12月19日 09:18 JST**　3cd9952d3eで審査前後の候補を再照合。第3世代のEXEC締切に共通範囲なし。[公開範囲と日程の確認](docs/maintenance/testnet12-palw-sessions-1218.md#status605)。

**12月19日 09:11 JST**　fb2d7854a4と61b9b93b2cを次回の一括候補に含める。初回委員の収録、TB1の世代交代と旧モデル対応は継続。[TB1復旧候補の検査](docs/maintenance/testnet12-palw-sessions-1218.md#recovery602)。

**12月19日 08:58 JST**　残りのビルド・4台配備は各2回目標。初回登録の収録手順、TB1、旧モデル対応を確認中。[公開4台の検査](docs/maintenance/testnet12-mad2-first-1217.md#review597)と[残りの配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout598)。

**12月19日 08:51 JST**　7ee46d495e・892ae0b1a2を次回候補に追加。初回登録、TB1の日程、旧モデル対応を引き続き確認する。[EXEC・PANELの検査](docs/maintenance/testnet12-palw-sessions-1218.md#exec595)と[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit591)。

**12月19日 08:41 JST**　残りのLinuxビルド・4台配備は各2回目標、分割時は各3〜4回。登録収録・世代交代・旧モデル移行の確認後に候補を固定。[次回候補と残りの配備](docs/maintenance/testnet12-palw-sessions-1218.md#close590)と[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit588)。

**12月19日 08:28 JST**　次の統合候補に通常搬送の子の記録保全229cfa22c2とモデル投票前の照合9ac56d3612を追加。元の初回登録とTB1の世代交代は未解決。[登録の追跡とモデル署名前の照合](docs/maintenance/testnet12-mad2-first-1217.md#prior585)。

**12月19日 08:17 JST**　残りLinuxビルド・4台配備は各2回目標、分割時各3〜4回。登録の収録手順とTB1の世代交代を解決してから候補を固定する。[登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit582)と[配備計画・TB1の試算](docs/maintenance/testnet12-palw-sessions-1218.md#timing581)。

**12月19日 08:03 JST**　初回登録の本文と受理rootの照合を修正。Macの一括検査と台帳復元が28件一致。次回Linux候補は未固定。[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit576)と[公開4台での一括検査](docs/maintenance/testnet12-palw-sessions-1218.md#batch577)。

**12月19日 07:48 JST**　残りLinuxビルドと4台配備は各2回を目標とし、旧Qwen移行の分割や新たな本体障害に予備1〜2回を見込む。[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit571)と[残りの配備と分割条件](docs/maintenance/testnet12-palw-sessions-1218.md#rollout571)。

**12月19日 07:29 JST**　初回登録・TB1・旧Qwenの同一IDでの実行規則更新を第2回固定前に確認。5446d8b5a1の読み取り専用CLIを未配備候補に追加。[委員登録](docs/maintenance/testnet12-mad2-first-1217.md#audit561)と[有償Jobのモデル条件](docs/maintenance/testnet12-palw-sessions-1218.md#materials560)。

**12月19日 07:17 JST**　残りLinuxビルドと4台配備は各2回を計画、予備込み各2〜4回。初回登録の収録、TB1の世代交代、旧Qwenの有償実行条件を次回固定前に確認。[公開4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit553)と[残りの配備とTB1検査](docs/maintenance/testnet12-palw-sessions-1218.md#rollout553)。

**12月19日 07:09 JST**　元の収録先32,121と現在の選択先端が異なる。ac19f9ca73で復旧と提案前の署名込みハッシュ照合を修正。第2回の候補は未固定。[公開状態と台帳再現](docs/maintenance/testnet12-mad2-first-1217.md#audit548)と[第2回の条件](docs/maintenance/testnet12-palw-sessions-1218.md#terms546)。

**12月19日 07:00 JST**　残りLinuxビルドと4台配備は各2回を目標、予備込み各2〜4回。次回固定前に初回登録、TB1、旧Qwenの有償EXEC条件を確認。[公開4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit539)と[配備計画・有償EXECの条件](docs/maintenance/testnet12-palw-sessions-1218.md#rollout541)。

**12月19日 06:42 JST**　第2回候補に718b308888の未署名時の資金検査を追加。1.7Bと135Mの2枠重複は下限でも不可。各世代の選択親で再検査する。Linux未ビルド。[初回委員の再照合](docs/maintenance/testnet12-mad2-first-1217.md#audit533)と[2モデルの検査](docs/maintenance/testnet12-palw-sessions-1218.md#models531)。

**12月19日 06:29 JST**　RC3配備済み。残りLinuxビルドと4台配備は各2回を目標、予備込み各2〜4回。次回は初回登録の収録条件とTB1日程の確認後に固定。[公開4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit526)と[配備計画と隔離結果](docs/maintenance/testnet12-palw-sessions-1218.md#capital527)。

**12月19日 06:15 JST**　第2回の固定前。f985270bbaで一度限りの合流と反復を分け、0962b507d5で合流一覧からの親の欠落を検出。Linux追加ビルド・配備なし。[初回委員の再照合](docs/maintenance/testnet12-mad2-first-1217.md#audit522)と[TB1の4世代試算](docs/maintenance/testnet12-palw-sessions-1218.md#shift519)。

**12月19日 06:05 JST**　第1回発効済み。残り各2回が目標、予備込み各2〜4回。第2回には通常のHeartbeat送信前の親再確認を追加。Linuxビルド未開始。[初回登録](docs/maintenance/testnet12-mad2-first-1217.md#audit516)と[残りの配備計画・競合検査](docs/maintenance/testnet12-palw-sessions-1218.md#siblings515)。

**12月19日 05:56 JST**　82c425c252で解放DAAを選択親で確認し、03c677cfcdで既存の専用取引を含めた日程を試算。Macの運用102件・復旧64件が成功。Linuxの追加ビルド・配備なし。[初回委員の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit513)と[TB1の解放時点・収録枠](docs/maintenance/testnet12-palw-sessions-1218.md#worker512)。

**12月19日 05:45 JST**　d2bf7485b7で隔離定足数8通りを確認。abeadc9ec4で資本配賦前に市場移行を照合。Mac回帰453件合格、未配備。[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit507)と[定足数・市場移行の検査](docs/maintenance/testnet12-palw-sessions-1218.md#quorum506)。

Macで同じ4台分の保存入力を使い、新旧のモデル診断の出力がバイト一致したため旧registry469/auditを整理。新しいlimits473/auditを維持。今回の単体診断quorum506/auditも結果とハッシュを保存後に整理。2件とも通常ファイル、リンク数1、未使用を確認。実空きはそれぞれ12,672,900→12,713,832 KiB、12,615,852→12,711,388 KiB。ノード、DB、鍵、ビルドキャッシュは保全。

**12月19日 05:36 JST**　e80a3c0aa8のMac診断で登録直後の未署名提案と投票期限を検査。既存依存を使用し、コミット検査と診断用のシンボル除去を維持。使用済みの単体診断バイナリのみハッシュ、リンク数、未使用を確認して整理。実空きはKiBで12,616,368→12,711,328、12,600,468→12,695,776。Linux配布版のビルド・配備なし。[4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit505)と[登録後の提案検査](docs/maintenance/testnet12-palw-sessions-1218.md#opening504)。

**12月19日 05:29 JST**　d9c44c3645でモデル提案・投票の手数料署名前と送信依頼前に再確認を追加。公開側はRC3。[初回登録の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit501)と[後続の費用検査](docs/maintenance/testnet12-palw-sessions-1218.md#model503)。

**12月19日 05:24 JST**　09cbf75654で後継世代の解放時刻の重複加算を修正。運用検査99件合格。次のビルド前に初回登録の収録とTB1世代交代を確認する。[更新計画と4台の履歴](docs/maintenance/testnet12-palw-sessions-1218.md#handover500)。

**12月19日 05:18 JST**　[旧監査workerの修正](docs/maintenance/testnet12-palw-sessions-1218.md#roles498)を第2回へ集約。535e3c74f3のMac型検査・対象9件合格。Linux未ビルド・未配備。[初回登録追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit499)は4台一致。Macで用途を終えたpair495/auditだけを使用中でないこと、リンク数1、保存記録のSHA256一致を確認後に整理。実空き12,626,656から12,721,404 KiB、試験後12,714,468 KiB。検査用の単体実行ファイルは容量節約のためシンボルを除いた。元入力、結果、ビルドキャッシュは保全。

**12月19日 05:08 JST**　[更新計画](docs/maintenance/testnet12-palw-sessions-1218.md#plan497)と[初回登録の再現](docs/maintenance/testnet12-mad2-first-1217.md#pair495)を更新。Macで既存の依存ライブラリを用い、旧履歴検査の型検査とa9239a08f8の単体診断を実施。空き確保のため診断実行ファイルだけに -Cstrip=symbols を適用。ordinary494の一時メタデータ2件はハッシュ・未使用・リンク数を確認して整理し、空きは12,707,956から12,729,872 KiB。試作診断バイナリは未使用確認後にハッシュを残して置換。最終検査後12,626,420 KiB。Linuxビルド・公開配備・署名・送信なし。

**12月19日 04:54 JST**　[04:48の公開4台](docs/maintenance/testnet12-mad2-first-1217.md#audit492)は選択DAA 32,160で一致。初回委員未登録、採掘認可0/7。[TB1の後継側による世代開始と署名再開](docs/maintenance/testnet12-palw-sessions-1218.md#incoming494)を第2回の候補に追加。Macの対象14件合格。Linux未ビルド・未配備。

Macの作業用ファイルはハッシュ記録と未使用を確認して整理した。空き容量はKiBで、型検査用の一時メタデータ489が12,681,936→12,739,876、491・493が12,681,076→12,725,392。実行終了後の試験専用ファイル selected は491が12,653,972→12,739,812、493が12,627,012→12,712,876、494が12,638,668→12,725,380。初回の試験用コンパイルで環境変数CARGOが不足し、同じ依存キャッシュに実行パスを指定して解消。現行バイナリ、台帳、検査結果、依存キャッシュは保全。

**12月19日 04:40 JST**　[公開4台](docs/maintenance/testnet12-mad2-first-1217.md#audit490)は選択DAA 32,157で一致。初回委員未登録、採掘認可0/7。RC3発効済み。[残りの更新計画とTB1後継鍵の検査](docs/maintenance/testnet12-palw-sessions-1218.md#ordinary489)を更新。次のLinux配布版は未ビルド。

Macで試験用実行ファイル ordinary489/selected の利用終了とハッシュ記録を確認して各実行後に整理。空き容量は12,645,112→12,728,032 KiB、12,643,104→12,726,888 KiB。依存キャッシュ、現行版、台帳、検査記録は保全。04:42 JSTの配布確認ではRC3以降の新しい検証済みLinux配布物はなく、mainとReleaseの変更なし。

**12月19日 04:28 JST**　[初回登録の差分・全件照合](docs/maintenance/testnet12-mad2-first-1217.md#audit486)は公開4台で選択DAA 32,153まで一致。委員未登録、認可0/7。 [TB1の未署名検査](docs/maintenance/testnet12-palw-sessions-1218.md#window485)は4台で成立。後継の時刻条件は未解決。既存RC3で観測し、配備・発効・署名・再送なし。

**12月19日 04:20 JST**　[公開4台の履歴](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-history-478.json)を04:15に選択DAA 32,148まで照合。RC3発効済み、初回委員未登録、採掘認可0/7。[残り2回を目標に2〜4回の配備を想定](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)。[TB1の2世代試算](docs/maintenance/testnet12-palw-sessions-1218.md#cadence479)で進み方による締切のずれを確認。日程未採択。第2回のLinuxビルドは未開始。

**12月19日 04:08 JST**　[初回登録と先着ブロックの記録](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-474.json)。公開4台で選択DAA 32,146が一致。本文53件と受理ID 64件に元の取引はなく、委員未登録、採掘認可0/7。 [空のHeartbeat採掘中の新着監視](docs/maintenance/testnet12-mad2-first-1217.md#late475)は修正済み・未配備。元の親のままの初回登録は未解決。 第2回のLinux検査に追加。型検査終了後にMacのrmeta 2件（36,630,138 B）を整理し、空き13,061,099,520→13,097,725,952 B。

**12月19日 04:05 JST**　[公開4台の履歴](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-history-471.json)は03:59に選択DAA 32,143まで一致。委員未登録、認可0/7。[1.7Bの通常有償Jobの容量検査](docs/evidence/palw/testnet12-fence-30835-rc1/smol-ordinary-limits-473.json)で入力1〜415トークンのうち1のみ下限検査を通過。CLIの事前検査修正725b03a223は未配備。 Macで旧検査実行物limits472/auditの結果が後継に含まれることを確認し、使用終了後に整理。limits473/auditは透過圧縮しSHA256一致。空き12,990,894,080→13,110,181,888 B。

**12月19日 03:50 JST**　[RC3の4台・7モデル照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-models-470.json)。選択DAA 32,140で初回委員未登録、採掘認可0/7。 [残り2回を目標、追加修正込みで2〜4回](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)。Macの使用終了後の検査実行物5件を透過圧縮。cap317/auditは元の場所に復元、全件でSHA256一致。検査用実行物の追加と整理を含む空きは12,953,128,960→13,165,187,072 B。

**12月19日 03:46 JST**　[初回登録の4台照合と送信記録の検査](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-468.json)。選択DAA 32,139、委員未登録、認可0/7。本文38件・受理ID 43件で元の登録・同意取引の一致0件。手数料入力2件を確認。送信直前の再検査 a7371258e9 は未配備。 第2回に組み込む。Macで型検査に使用した再生成可能なrmeta 2件（36,553,015 B）を終了後に整理。空き12,618,628→12,654,320 KiB。

**12月19日 03:36 JST**　公開4台でTB1の未署名検査が一致。[新しい日程](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-native-preview-459.json)はDAA 32,134、[短い日程](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-native-preview-462.json)は32,135。初回委員未登録、認可0/7、追跡残高一致。署名・送信・採択なし。最初の指定Blueへの到達は実履歴で19/20、13/14起点。全18位置と世代交代を確認するには発効後の履歴が不足。TB1回帰90件成功。

**12月19日 03:29 JST**　[RC3の履歴再生と再照合](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-trace-456.json)。公開4台は選択DAA 32,133、Blue 131,043、追跡残高一致。初回委員未登録、採掘認可0/7。[次の統合配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)に初回登録の競合とTB1日程の検査を追加。作成用VPSでの一括ビルドと4台配備は残り2回を目標とし、追加修正込みで2〜4回を見込む。

**12月19日 03:19 JST**　[4台の初回登録・分岐・手数料照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-448.json)。RC3の選択DAA 32,129、委員未登録、認可0/7。 送信記録保護113a65b504は未配備。別ノードの先着・記録更新中の停止を次の統合検査に追加。[復旧時の制限](docs/maintenance/testnet12-mad2-first-1217.md)を維持する。

**12月19日 03:07 JST**　[4台の初回登録照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-dispatch-438.json)。RC3、選択DAA 32,124で委員未登録、採掘認可0/7。担保所有者4件の同意を確認。登録・同意取引をIBMに一度配置した後、別ノードが先に子を生成。両入力は未使用。再署名・再配置・再送なし。 [第2回以降の配備判断](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)。

**12月19日 02:51 JST**　[初回登録と専用取引の競合](docs/evidence/palw/testnet12-fence-30835-rc1/heartbeat-room-434.json)。4台の選択・仮想DAA 32,119が2回一致。IBMの同じ先端で02:50:45は空き、02:51:00には別の専用取引1件、02:51:15に種別50（SeatReadinessProvedV2）を確認。登録時の入力検査は拒否。署名依頼・予約・送信なし。委員未登録、採掘認可0/7。

**12月19日 02:42 JST**　[第1回の発効・4台照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-boundary-431.json)。RC3の4台で選択DAA 32,114の同一ブロックとMAD2初回登録境界32,101、その前後のヘッダー、7件の照会が一致。新監視への移行前後は32,115で一致。[参加用MAD2 RC3](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-mad2-32101-rc3)を同じ実行ファイルで公開し、7ファイルを再取得し照合。main 0ab3bb21f9。初回の手数料検査は拒否。原因未確定。32,115でIBMの29照会と4台の登録前検査に合格。委員未登録、認可0/7。

**12月19日 02:35 JST**　[中継の再生完了と整理状況](docs/evidence/palw/testnet12-fence-30835-rc1/relay-429.json)。履歴18,803件の再生と保存内容の検証が完了。同じ起動世代でヘッダー・ブロックを121,000件走査中。走査総数は未確定。4台の発効一致は未確認。DAA 32,110で3台の担保記録と16公開鍵を照合。初回委員の登録、モデル別投票・採掘認可の実証は未完。 [第1回を配備済みとした残り2〜4回の計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)。次回は同期、TB1復旧、有償運転に必要な修正を統合する。

**12月19日 02:19 JST**　[初回委員と参加設定の署名前検査](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-425.json)。RC3稼働4台で保管先と委員を照合。IBM・seat5・seat7はDAA 32,106の同じ担保記録で16公開鍵を照合、IBMで残る手数料入力と候補の29照会を再検査。別途3台の担保審査結果が一致。既存のbindingは再送せず、署名・登録・投票は未実施。Linux隔離起動で配布候補の設定IDと日程を確認。新設定は未配布。4台の照合後に生成する参加用ファイルと検査したバイト列を照合する。

**12月19日 02:12 JST**　[3台の独立照会と中継の再生進捗](docs/evidence/palw/testnet12-fence-30835-rc1/watch-422.json)。IBM・seat5・seat7は選択DAA 32,103・仮想DAA 32,103で同じブロック、設定ID、7件のモデル照会結果。委員未登録、認可0/7。Host95は同じ起動世代の履歴再生3,033/18,803。初回任期の排他的終端36,197。3台の診断は署名・参加用設定の根拠にしない。公開main ac80bd9bb0とRC3の説明に旧設定での新規参加保留を反映、配布物7点は変更なし。

[再生進捗](scripts/ops/testnet12_pruning_progress.py)は起動記録のInvocationID・PIDと照会前後の実サービスを照合。残り秒数は直近最大10区間の差分再生のみ。保存完了と4台同期は別判定。Macで監視、配布定義、登録、入力、送信を含む78件成功。次は元の停止記録で4台を再照合し、登録前の同じ境界で監視を引き継ぐ。接続相手のFence不一致による拒否を確認。新設定の公開前に実行ファイルと配布用設定を再検査する。

**12月19日 02:05 JST**　[第1回配備の照合記録](docs/evidence/palw/testnet12-fence-30835-rc1/cutover-420.json)。選択DAA 32,100で4台を停止。旧版で保存DBを隔離起動しチェックポイント一致を確認。MAD2境界32,101のRC3（d5390e9316）を4台に配備、起動済み。Host95は履歴再構築中（242秒で877/18,803件）。4台の発効一致・委員登録・モデル認可・有償Claimは未確認。再起動や旧版復帰は行わず、再構築後に4台の同一選択枝と境界の子を確認してから登録判定へ進む。

運用版17451387c3の実行時、台帳出力をパスに含める問題は同じ停止世代の保存先を照合して再利用し、配備後の旧設定要求は正規の追加設定だけを照合する一時処理で解消。起動前の失敗記録も保全。恒久修正cb1c596af3はMacで保存・復元・配備・再照合・起動設定の39件成功。修正版での実配備は未実施。計画残りは追加2〜4回。

**12月19日 01:37 JST**　[候補32,095〜32,098の実測](docs/evidence/palw/testnet12-fence-30835-rc1/native-416.json)。旧分類 moved で検査終了。各回の検出から拒否まで11.26〜13.70秒。4台の旧版稼働と未発効の設定を確認した。32,099は初回の選択先端再確認で拒否、起動設定作成前。a9747b4731でVPSの検査理由を細分化し、読取側でも選択先端・仮想DAA・親集合・取込状態を区別。停止・保存・設定反映・再起動の制御を模擬4台で一巡したが、実停止は未実施。

**12月19日 01:26 JST**　[通常版の選択履歴と失効した候補](docs/evidence/palw/testnet12-fence-30835-rc1/window-412.json)。seat5の56ヘッダー中、DAAが増えた28組のヘッダー時刻差は中央値16,445.5 ms。候補を検査できる時間の実測とは別に扱う。32,092ではHost95、32,094では4台が旧分類 moved で拒否。先端移動と観測内容の不一致を区別できない。切替記録は発行せず。旧設定確認と統合版のハッシュ検査を並行化し、統合版を実行する前に双方の成功を要求。関連47件成功。

**12月19日 01:18 JST**　[初回候補2件の検査記録](docs/evidence/palw/testnet12-fence-30835-rc1/native-409.json)。32,090候補は1台、32,091候補は3台の最終応答を保存。両方とも4台に未発効の設定・下書きあり、起動先の変更なし。Host95のstage拒否を確認。別件として履歴整理のスナップショット予約が74,320,908 B不足。RC3の3d99b5c427と59e2243f3eの対象経路か確認を続ける。8eeb06e9e0で失敗理由を機器別に記録、bb20de557bで読み取り段階を細分化。対象52件・36件成功（重複あり）。

**12月19日 01:13 JST**　[seat5の履歴整理と候補生成エラー](docs/evidence/palw/testnet12-fence-30835-rc1/template-408.json)。01:05〜01:13の観測でHistoryUnavailable 9件は全て旧版の履歴整理中。走査181,153件、削除0件。終了後32,089の同一選択ブロックで候補6/6成功。競合を再現した[既存試験](docs/maintenance/testnet12-palw-sessions-1218.md#pruning315)に対する修正028f065004はRC3に収録、Linuxで対象試験成功。実機の各失敗原因は未確定。RC3切替後の次の履歴整理でも候補・同期・残高を追跡する。

**12月19日 01:10 JST**　P0・通常版seat5の候補生成失敗。[DAA 32,088での24回の照会](docs/evidence/palw/testnet12-fence-30835-rc1/template-406.json)。各台の観測境界が不変のままseat5は6回中5回で履歴参照エラー、他3台は各6回成功。3回目の直前にKernelを読む前後とも失敗。ログにはPALW先端と候補親の差分再構築も出ているが原因未確定。HistoryUnavailableには一時的に参照できない場合も含まれる。欠損の断定、DB書換、失敗の無視は行わない。次に先端移動後の再現性と親状態の読取経路を確認。停止・署名なし。

**12月19日 01:08 JST**　[停止後の4台照合・起動制御](docs/maintenance/testnet12-mad2-first-1217.md) f205208a17、aba1632b4d。関連57件成功、実停止・切替前。01:03の32,085→32,086は4台同じ初回候補を観測できず。01:05:54に32,086→32,087で4台の時計がそろったが読み取り中に拒否。a96d32da37で後続の検査失敗を候補読取段階まで特定。別時点の個別照会では32,087で4台とも同期済み・Blue増分2・状態ルートと親集合が一致。初回境界は未確定。

**12月19日 01:00 JST**　[RC3の事前配置・新旧CLI照合](docs/evidence/palw/testnet12-fence-30835-rc1/stage-402.json)は4台合格。選択DAA 32,080から32,084までの履歴を照合。切替直前の親と発効点は改めて4台で確認する。

**12月19日 00:59 JST**　seat5再起動後に古いピアIDを参照していた読み取り監視を更新。[通常版4台の監視結果](docs/evidence/palw/testnet12-fence-30835-rc1/watch-402.json)は選択DAA 32,084、ブロック、仮想DAA、全7モデルの投票・採掘認可状態が一致。認可0/7。モデル詳細のダイジェストは旧監視の出力対象外。再起動後の引き継ぎ修正 23fedea36d は対象39件成功。RC3は4台に転送済み、切替前。

**12月19日 00:49 JST**　[Linux RC3公開](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc3)。main `155afc95fe`、ビルド元 `d5390e9316`。[全7ファイルを公開後に取得しサイズ・SHA256確認](docs/evidence/palw/testnet12-fence-30835-rc1/rc3-public-399.json)。通常設定でのノード参加用。公開4台の稼働版は7ad4e4638。空DBからの全履歴同期、MAD2初回登録、通常LLM採掘と有償Claimは未実証。

[12月18日 23:40 JST　旧監査の役務照合](docs/maintenance/testnet12-palw-sessions-1218.md#roles370)　[3台の観測](docs/maintenance/../evidence/palw/testnet12-fence-30835-rc1/audit-roles-370.json)で追加候補5件、該当役務の稼働0件。

[12月18日 23:37 JST　旧BASEの再実行](docs/maintenance/testnet12-palw-sessions-1218.md#base369)　[Macの結果](docs/maintenance/../evidence/palw/testnet12-fence-30835-rc1/base-replay-369.json)で15件とも3種類のrootが一致。追加監査の公開受領は未確認。

[12月18日 23:34 JST　即時受賞の時計と旧BASE監査](docs/maintenance/testnet12-palw-sessions-1218.md#award368)　[第2回](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)で署名前の時計表示を統合。成熟停止中の即時受賞と後続認証を区別する。

[12月18日 23:17 JST　旧Panel報酬と担保](docs/maintenance/testnet12-palw-sessions-1218.md#income367)　[第2回の検査](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)で旧契約の成熟再開と新規決済を別に確認する。

[12月18日 23:04 JST　1.7Bの配賦と担保](docs/maintenance/testnet12-palw-sessions-1218.md#owner366)　[配賦後の4台確認](docs/maintenance/testnet12-mad2-first-1217.md#owner366)を追加。初期配賦が空のときはモデルの配賦実効化とJob受付の判定を分ける。

[12月18日 22:57 JST　Linux配布記録の検査](docs/maintenance/testnet12-palw-sessions-1218.md#receipt365)　[Linuxの検査記録](docs/evidence/palw/testnet12-fence-30835-rc1/linux-inputs-365.json)を固定。ビルド完了後に23項目と4台の復帰を確認する。

[12月18日 22:50 JST　MAD2の署名前検査](docs/maintenance/testnet12-palw-sessions-1218.md#room364)　[初回登録・提案・投票](docs/maintenance/testnet12-mad2-first-1217.md#room364)の検査を運用側に追加。Linux再ビルド不要。

[12月18日 22:41 JST　TB1初回復旧の取引競合](docs/maintenance/testnet12-palw-sessions-1218.md#exclusive363)　[実履歴の位置](docs/maintenance/testnet12-palw-sessions-1218.md#successor361)と処理量を照合。次のLinux回帰で19件のグループを24件に差し替える。

[12月18日 22:28 JST　TB1の未署名復旧案](docs/maintenance/testnet12-palw-sessions-1218.md#preview362)　[3〜5回の集約計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)を維持。委員登録・TB1の実日程と保護枠・4台照合を継続する。

[12月18日 22:17 JST　TB1の後継準備と有償承認の時間](docs/maintenance/testnet12-palw-sessions-1218.md#successor361)　[日程比較](docs/maintenance/testnet12-palw-sessions-1218.md#room317)に通常版312区間を追加。後継の準備と有償承認時間を同じ起点で検査する。

[12月18日 22:10 JST　提案・投票の接続準備と変更出力](docs/maintenance/testnet12-palw-sessions-1218.md#channels360)　[初回モデルの接続手順](docs/maintenance/testnet12-mad2-first-1217.md#channels360)を更新。投票する3席と賛否は提案の実収録後に別途固定する。

[12月18日 22:02 JST　モデル提案・投票の応答消失時の照合](docs/maintenance/testnet12-palw-sessions-1218.md#resolve359)　[配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)は進行中の1回を含めて3回が目標。今回の運用変更による追加ビルドは不要。

[12月18日 21:56 JST　初回提案と署名依頼の保全](docs/maintenance/testnet12-palw-sessions-1218.md#terms358)　[初回の投票期限と支払元](docs/maintenance/testnet12-mad2-first-1217.md#terms358)を明記した。実登録後の初回提案に適用する。

[12月18日 21:48 JST　モデル操作に向けた登録履歴の再確認](docs/maintenance/testnet12-palw-sessions-1218.md#receipts357)　[配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)の初回委員登録後に提案と投票を別々に照合。配布版の追加ビルドなし。

[12月18日 21:42 JST　初回登録前の照会](docs/maintenance/testnet12-palw-sessions-1218.md#inputs356)　[配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)の1回目に組み込む。初回登録の手数料と候補を署名前に再確認する。

[12月18日 21:35 JST　初回登録の接続準備](docs/maintenance/testnet12-palw-sessions-1218.md#once355)　[配備回数の見通し](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)は今回込み3回が目標。初回登録の運用変更による追加ビルドは不要。

[12月18日 21:28 JST　VPSビルドと4台配備の見通し](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)　今回を含め3回が目標。現候補と一時DB修正の次候補を確認。以後は実測による本体差分をまとめて判断する。

[12月18日 21:18 JST　初回登録前の照合](docs/maintenance/testnet12-palw-sessions-1218.md#recheck353)　[繰り返し照合する手順](docs/maintenance/testnet12-mad2-first-1217.md#recheck353)を追加。実機でサービス照合を含む所要時間を確認する。

[12月18日 21:11 JST　停止中の設定反映](docs/maintenance/testnet12-palw-sessions-1218.md#install352)　[設定反映手順](docs/maintenance/testnet12-mad2-first-1217.md#install352)を追加。検査対象に停止世代と復旧ペアを含める。実配備は未了。

[12月18日 21:07 JST　停止保存後の検査](docs/maintenance/testnet12-palw-sessions-1218.md#stopped351)　[停止後の検査](docs/maintenance/testnet12-mad2-first-1217.md#stopped351)を追加。Linux版完成と4台復帰後に実際の親を捕捉する。

[12月18日 20:53 JST　切替記録の復元](docs/maintenance/testnet12-palw-sessions-1218.md#capture350)　[初回設定の記録](docs/maintenance/testnet12-mad2-first-1217.md#capture350)を各VPSへの要求前から保全。実4台での切替と復旧の確認は未了。

[12月18日　切替直前の資産確認](docs/maintenance/testnet12-palw-sessions-1218.md#funds349)　[実4台での最終確認](docs/maintenance/testnet12-mad2-first-1217.md#native347)に tracked=q を指定。実際の署名時にも再照合する。

[12月18日 20:37 JST　起動検査の短縮](docs/maintenance/testnet12-palw-sessions-1218.md#native348)　[初回設定の検査](docs/maintenance/testnet12-mad2-first-1217.md#native347)の接続を前倒し。停止保存前後の実親の再照合が必要。

[12月18日　初回設定のVPS検査](docs/maintenance/testnet12-palw-sessions-1218.md#native347)　[設定照合](docs/maintenance/testnet12-mad2-first-1217.md#native347)を実4台・新旧両版で行い、停止前後の選択親を照合する。

[12月18日 20:20 JST　初回発効候補の観測](docs/maintenance/testnet12-palw-sessions-1218.md#window346)　発効候補の出現前に[4台の読取接続](docs/maintenance/testnet12-mad2-first-1217.md#window346)を済ませ、両版の設定確認と最終観測を同じ親で行う。短い時間内での完了は未実証。

[12月18日 20:11 JST　監視設定と7モデルの照合](docs/maintenance/testnet12-palw-sessions-1218.md#watch345)　統合版発効後、[新しい監視設定](docs/maintenance/testnet12-mad2-first-1217.md#watch345)を各機で照合する。委員登録とモデル投票の入力はその都度取り直す。

[12月18日 20:05 JST　CLI検査前後の資産照合](docs/maintenance/testnet12-palw-sessions-1218.md#balances344)　[4台の資産照合](docs/maintenance/testnet12-mad2-first-1217.md#balances344)を配布前と新旧CLI比較時に行う。稼働3台での診断は切替に使わない。

[12月18日 19:58 JST　通常版の4台照合と配布の予行](docs/maintenance/testnet12-palw-sessions-1218.md#artifacts343)　ビルド終了後は[配布手順](docs/maintenance/testnet12-mad2-first-1217.md#artifacts343)から[4台の比較](docs/maintenance/testnet12-mad2-first-1217.md#transport342)に進む。発効・初回登録・投票を個別に判定する。

[12月18日 19:50 JST　4席の呼び出しと投票手順](docs/maintenance/testnet12-palw-sessions-1218.md#transport342)　統合版完成後に4台のCLI比較、発効、初回登録、提案、投票、判定を[操作手順](docs/maintenance/testnet12-mad2-first-1217.md#transport342)に従って進める。登録と投票はそれぞれ選択枝での受理を確認する。

[12月18日 19:39 JST　初回登録と提案の手数料照合](docs/maintenance/testnet12-palw-sessions-1218.md#index340)　[モデル取引の照合](docs/maintenance/testnet12-palw-sessions-1218.md#carriers339)と[VPS内での索引読取手順](docs/maintenance/testnet12-mad2-first-1217.md#index340)を追加。統合版の4台で改めて照合する。

[12月18日 19:29 JST　4席の同意と初回登録依頼](docs/maintenance/testnet12-palw-sessions-1218.md#enroll338)　4台の復帰と統合版の切替確認後、新任期の発効と次のヘッダーを確認してから[初回登録手順](docs/maintenance/testnet12-mad2-first-1217.md#enroll338)を使う。

[12月18日 19:24 JST　初回署名後の復旧](docs/maintenance/testnet12-palw-sessions-1218.md#resume337)　署名依頼を保存し、応答消失時は原本と4席の同意を再照合する。[段階別の再開手順](docs/maintenance/testnet12-mad2-first-1217.md#resume337)を参照。Linux配布版完成後に4台復帰と統合版比較を行う。

[12月18日 19:14 JST　初回手数料検査と通常版CLI](docs/maintenance/testnet12-palw-sessions-1218.md#fees336)　配布版の実物を通常版の稼働中に同一ブロックで比較。各台の審査、手数料、役務と4台の選択親を再検査する。

[12月18日 19:04 JST　Linux回帰と初回登録の事前検査](docs/maintenance/testnet12-palw-sessions-1218.md#inbox335)　統合版の完成後に実行ファイルと4台の選択枝を再照合。初回登録では同一DAAの親交代にも対応する。

[12月18日 18:56 JST　初回登録前の切替・復旧準備](docs/maintenance/testnet12-palw-sessions-1218.md#cutover334)　統合版完成後に4台の復帰と選択枝を照合。現行7ad4e4638を復旧元に、実際の停止世代ごとにDBと起動設定を保全する。

[12月18日 18:50 JST　初回配賦の受理確認](docs/maintenance/testnet12-palw-sessions-1218.md#receipt333)　決定照合後に専用入力で配賦を準備し、既存の署名済み原本を一度だけ送る。4台で受理、釣銭、配賦実効化と実際の報酬枠を確認する。

[12月18日 18:38 JST　Linux回帰](docs/maintenance/testnet12-palw-sessions-1218.md#coverage332)　リモート採掘32件、Linux配布版3本の識別子とハッシュ、ビルド用ノード復帰、4台一致を順に確認する。 [試験結果](docs/evidence/palw/testnet12-fence-30835-rc1/linux-coverage-332.json)

[12月18日 18:35 JST　初回配賦の記録と復旧](docs/maintenance/testnet12-palw-sessions-1218.md#assignment331)　統合版の検査・4台一致、委員登録、モデルの採択・市場・採掘認可を確認後に配賦を準備。原本照合、送信、受理、実効化を個別に記録する。

[12月18日 18:21 JST　1.7Bの登録者担保と配賦](docs/maintenance/testnet12-palw-sessions-1218.md#producer329)　4台の委員登録、1.7Bの採択・市場成立・認可を照合後、登録者担保と手数料を再検査。配賦の受理と実効化、通常workerの稼働を順に確認する。

**12月18日 18:08 JST**　[登録後の提案・集約票の受け渡し](docs/maintenance/testnet12-palw-sessions-1218.md#model328)。4台で初回登録の送信前記録と受理を照合後、提案と開示を一括で渡す。受理済み提案に対する3席の署名と決定を照合する。

**12月18日 17:58 JST**　[初回登録の受け渡しと復旧](docs/maintenance/testnet12-palw-sessions-1218.md#dispatch327)。統合版の回帰・復帰を確認し、初回発効後の4台で実親と2入力を再照合する。登録と同意の原本を一度だけ渡す。

**12月18日 17:46 JST**　[初回委員の任期と決定後の4台照合](docs/maintenance/testnet12-palw-sessions-1218.md#decision326)。4台復帰後に登録・同意、提案と集約票の受理経路を確認し、案件ごとに投票結果と採掘認可を照合する。

**12月18日 17:36 JST**　[1.7Bの提案・開示・集約票の費用と紐付け受理の確認](docs/maintenance/testnet12-palw-sessions-1218.md#fees325)。Linux回帰用ビルド中。4台復帰・実親の確認後に登録、提案と開示、正規3票の受理、認可を順に確認する。

**12月18日 17:21 JST**　[4台に1.7Bの投票資料を配置、隔離鍵の3席全4通りを検証](docs/maintenance/testnet12-palw-sessions-1218.md#ballots324)。Linux型検査成功、回帰用ビルド中。公開稼働3台で選択DAA 31,913一致。MAD2未登録、投票0件、採掘認可0/7。

**12月18日 17:09 JST**　[初回登録の署名保存と手数料予約](docs/maintenance/testnet12-palw-sessions-1218.md#fees323)。監視4台、稼働ノード3台で選択DAA 31,909一致。委員未登録、認可0/7。運用側8d2e3b224cは隔離検査済み、公開署名と送信は未実施。

**12月18日 16:52 JST**　[4台の初回切替予行とLinux統合版の開始](docs/maintenance/testnet12-palw-sessions-1218.md#build322)。seat5停止中。稼働3台の選択DAA 31,902、MAD2未登録、認可0/7。実署名・配備・投票は未了。別DBのRC2で初期同期中の停止時に異常終了。

**12月18日 16:34 JST**　[VPS 4席の監視と1.7Bの紐付けを確認](docs/maintenance/testnet12-palw-sessions-1218.md#seats321)。手数料469,687 sompi。公開4台の選択DAA 31,895、委員未登録、採掘認可0/7。次は初回発効と4所有者同意の同時収録を準備。

**12月18日 16:03 JST**　[参加用Linux RC2を公開](docs/maintenance/testnet12-palw-sessions-1218.md#main320)。main 8924d9f1a2、配布元 26398fcac8。7件の取得・照合と2台への接続を確認。初期同期は検証中。公開4台は7ad4e4638、DAA 31,883一致、採掘認可0/7。

**12月18日 15:48 JST**　[MAD2の実親と候補の照合](docs/maintenance/testnet12-palw-sessions-1218.md#cross319)。検査用バイナリを公開4台に配置、通常版の設定と過去の親による試験設定を確認。稼働版は変更なし。DAA 31,879、委員未登録・採掘認可0/7。

**12月18日 15:37 JST**　[4席・135Mと手数料の期限](docs/maintenance/testnet12-palw-sessions-1218.md#fee318)。選択DAA 31,874で4台一致。135Mの24候補とも認可待ち。TB1の手数料検査を修正、未配備。

**12月18日 15:28 JST**　[公開Testnet12の作業は全工程で継続承認済み](docs/maintenance/testnet12-palw-sessions-1218.md#grant318)。4台で選択DAA 31,871、MAD2未登録、採掘認可0/7。担保所有者の同意と合意上の受付条件は維持する。

**12月18日 15:17 JST**　[TB1の受付量と後継開始](docs/maintenance/testnet12-palw-sessions-1218.md#room317)。PANELの開始と後継準備を合わせたLead案を追加。通常版のROLE解禁・交代まで実取引を含めて追跡。日程は未採用。

**12月18日 14:57 JST**　[TB1の位置・容量と4台同時照会](docs/maintenance/testnet12-palw-sessions-1218.md#paired316)。Ready案の異議枠は32〜35件。全枠の振替を仮定しても総数は81〜83件で96件に不足。後継任期と署名条件を保ち、容量と原期限を両立できるか確認する。

**12月18日 14:45 JST**　[公開4台復帰と135Mの照合](docs/maintenance/testnet12-palw-sessions-1218.md#pruning315)。TB1の4台履歴を通常版の配備点で分ける。履歴整理中の親状態取得を修正した。次の統合候補で生成失敗とロック待ち時間を測る。

**12月18日 14:24 JST**　[TB1のBlue内訳と日程の依存条件](docs/maintenance/testnet12-palw-sessions-1218.md#budget313)。4台復帰と採掘認可の変化を区切り、選択枝とBASE側枝の増分を別々に比較する。拒否された試行の継続を前提に日程を確定しない。

**12月18日 14:22 JST**　[TB1再合流とHeartbeatの選択確認](docs/maintenance/testnet12-palw-sessions-1218.md#merge312)。日程算出に使っていない旧版838起点ではEXEC・PANELの凍結位置が必要範囲に入らない。4台復帰後、Blueを進める合流の種類と時計の変化を含めて再評価する。

**12月18日 13:42 JST**　[TB1のBlue通過と有償受付](docs/maintenance/testnet12-palw-sessions-1218.md#cuts311)。親選択2440a0db4dを統合候補に追加。4台復帰後に同一履歴で既存3案と追加2案を比較し、未使用期間での再現性、実際の再合流、資産保護を確認する。

**12月18日 13:18 JST**　[外部採掘の復旧とTB1の必要位置](docs/maintenance/testnet12-palw-sessions-1218.md#restart310)。9dbc44d508までを未配備の候補に追加。4台復帰後、同じ取得履歴で3案の必要位置とReady収容量を再判定する。

**12月18日 13:01 JST**　[外部採掘の認可と再送](docs/maintenance/testnet12-palw-sessions-1218.md#quorum309)。3f18220185を統合候補に追加。実際の外部送信元は未特定。4台復帰時の照合と未確認ブロックの再起動復旧を継続。

**12月18日 12:41 JST**　[TB1の後継世代と容量](docs/maintenance/testnet12-palw-sessions-1218.md#rolling308)。既存3案の容量と実履歴を比較。4台復帰後に同じ取得データでROLE単独と全工程を再検査。追加配布ビルドなし。

**12月18日 12:29 JST**　[TB1の候補BlueとROLE交代](docs/maintenance/testnet12-palw-sessions-1218.md#role307)。公開の復旧条件を維持して6f9457c4c0を統合候補に追加。4台復帰後の再測定と実親に固定した復旧条件の確認を進める。

**12月18日 12:13 JST**　[TB1の必須位置とBASE合流](docs/maintenance/testnet12-palw-sessions-1218.md#cuts306)。MacのCLI回帰60件成功。送信元の確認と4台復帰後の再測定を進める。remoteの公開鍵読取りを修正、未配備。統合検査は計274件を予定。

**12月18日 12:00 JST**　[TB1日程と有償Jobの復旧](docs/maintenance/testnet12-palw-sessions-1218.md#resume306)。試行記録と期限判定を統合候補に追加。CLIの型検査成功、対象60件のCargo回帰を開始。4台復帰後にTB1の2案を同じ履歴で比較する。

**12月18日 11:43 JST**　[未配備の統合候補](docs/maintenance/testnet12-palw-sessions-1218.md#candidate305)。bdbbdb72fbと0b6b8eaadaを統合候補に追加。Mac型検査・抽出試験4件成功。次は4台の再照合と後継Jobの期限・受領判定の回帰。

**12月18日 11:28 JST 方針更新**　[依存関係と達成条件](docs/maintenance/testnet12-palw-sessions-1218.md#dependencies)で管理する。以下の固定回数は旧計画の記録。単独でP0のTB1・MAD2・全7モデルの認可とP1の有償経路を先行調査し、修正を集約する。進行中のLinux成果物を再利用し、次の配布版は統合候補の確定後に一括作成する。MAD2限定初回の発効点は独立。

**12月18日 11:26 JST**　[第2・3・6回の有償Final期限](docs/maintenance/testnet12-palw-sessions-1218.md#clock304)。公開設定の16 DAAと親状態の観測を初回・交代検査に反映。試験日程は3地点で容量確認、公開履歴ではBlue欠落で0/274。関連84件成功。3台でDAA 31,780、認可0/7。4台の再検査は復帰待ち。公開変更なし。

**12月18日 11:15 JST**　[第2・3・6回の送信経路](docs/maintenance/testnet12-palw-sessions-1218.md#routes303)。通常版の更新確認後に合流したBASE 277件は稼働3台で採掘認可不足により仕事を拒否。267件がBlueに加算。生成元は未特定。関連回帰79件成功。ビルド先を除く3台で選択DAA 31,776一致。公開変更なし。

**12月18日 11:05 JST**　[第2・3・6回のBlue合流](docs/maintenance/testnet12-palw-sessions-1218.md#blue302)。過去817件の加算のうち811件はBASE側枝。停止後の観測でも106件。生成元の切り分けと隔離再現を続ける。公開3台は先端差の後31,772で再一致。ビルド対象VPSのみノード停止、復帰処理を確認。全Linuxビルドの資源配分をAGENTS.mdに明記。

**12月18日 10:56 JST**　[第2・3・6回のTB1復旧検査](docs/maintenance/testnet12-palw-sessions-1218.md#shared301)。公開3台でDAA 31,769、委員未登録、採掘認可0/7。4席の共用担保は仮予約可能。容量検査を通った仮日程は過去434開始位置の全件で必須のBlueが欠ける。Linuxビルド・4台復帰と並行し、選択履歴と生成条件を検査する。回帰67件成功、公開変更なし。

**12月18日 10:45 JST　第3・6回　共用担保**　同じ親の4件を署名せずに復元し、TB1暫定値とMAD2委員の必要額を両順でBMR1に仮予約する。選択時と次ブロック想定時のWork枠、既存拘束、未使用出力、担当者の一致、上限直上の拒否を照合する。本人の同意、実際の役務条件と容量、将来の受理は別途確認。

**12月18日 10:40 JST**　[第3・6回の135MとTB1](docs/maintenance/testnet12-palw-sessions-1218.md#paid300)。公開3台の2地点で採掘候補24件とも認可待ち。台帳複製上の1 MISAKAの報酬枠は委員候補を除く19/20件で確保可能。登録者の初回配賦には有効YESと市場を確認する。31,762の3台でTB1初回復旧なし、手数料候補5件未使用。4台復帰後にTB1とMAD2の共用担保を照合。QF1は既設Fenceにより有効、今回の変更なし。

**12月18日 10:29 JST　第3・6回　135Mの採掘と資本配賦**　通常版の未登録期間に、選択点を固定して候補の全担保・未使用出力・直接試行の必要額、採掘保留理由、資本配賦を3台で照合。直後の選択子から親を復元し、所有者、担保、資本、候補一覧を再計算。台帳の複製で配賦の受付期、次期、実効化と認可不足、過大指定・再使用を確認する。署名・資金操作・発効は含まない。通常版4台復帰後に再実測する。

**12月18日 10:23 JST**　[第3・5回の7件照合](docs/maintenance/testnet12-palw-sessions-1218.md#models299)。稼働3台で選択DAA 31,756が一致。委員未登録、採掘認可0/7。初回候補135Mの登録者担保は採掘下限未満。別の適格な採掘者、G14、資本と権限を照合する。旧Qwen 2Kの同一ID認可と休眠1.7Bの復帰は未確立。MacのCLI47件成功。Linuxの配布版と4台復帰を待って再確認する。今回の修正は未配備。

**12月18日 10:18 JST　第3・5回　登録7件の確認**　通常版の3台で同じ選択親子・登録・取込世代の安定を確認し、子が拘束する親の状態を復元。全クラスID、artifact、genesis、登録者、TIR、紐付け、状態、認可、市場と移行を照合する。子時点のRPCは別記する。公開設定、ヘッダー、親、状態、台数、モデルの改変を拒否し、既存の3遷移の再生と照合。4台復帰後は同じ検査を再実施する。登録者の担保と採掘者の担当・権限を区別し、現行IDを保てない場合は別登録で代替しない。

**12月18日 10:09 JST**　[第3回の署名復旧](docs/maintenance/testnet12-palw-sessions-1218.md#cli298)。b342f8b985のMacノード回帰26件成功。0c3e53928bの所有者同意と手数料署名は単体14件、別プロセス15試行で復旧条件を確認。CLI結合回帰は実行中。修正は未配備。 4台復帰後の実入力、現行稼働設定、送信役と署名権限、旧試行の有無を照合する。Linuxの次候補に新しい回帰を組み入れ、旧候補の合格数と区別する。

**12月18日 09:58 JST　第3・5回　初回登録の署名復旧**　基点91698797f6。RFC-0007 §16.1のFirstEnrollmentV1だけを対象に、4所有者の同意と、登録・同意の2つの手数料署名を既存のsigning_journalへ接続。所有者鍵または手数料承認ファイルの親に席・役割ごとの記録を置く。署名前に境界ID、原期限、承認、元の選択点を保存し、RPC再読や出力より先に署名結果を同期。再開時は改めて審査された選択点で同じ権限・費用・署名を検査する。署名結果不明なら停止、送信用ペアの引き渡し後に別の親で作り直さない。汎用の逐次送信は初回2タグを送る前に拒否する。旧契約と隔離の挙動、出力形式を保ち、模擬鍵の通常署名・再開、改変、並行予約、記録欠落、親交代、単独・逆順送信を検査する。

**12月18日 09:55 JST**　[第3回の初回委員登録の再送防止](docs/maintenance/testnet12-palw-sessions-1218.md#submit297)。b342f8b985の単体5件とdb309404b2の関連145件成功。Macノード結合回帰は再ビルド中。次候補、未配備。公開3台で側枝の取引が選択子で受理された過去の実例を確認。09:52に公開3台の選択DAA 31,744が一致、委員未登録、採掘認可0/7。 第2回のLinux版26398fcac8は作成中。通常版に戻る4台の照合を継続。CLIの登録・同意取引は署名後の先端変化や出力失敗時に署名済みデータが失われ得る。次は2つの通常の資金付け処理を共通の署名記録につなぎ、元の入力・権限・契約を保持した再開と結果不明時の停止を確認する。

**12月18日 09:35 JST　第3・5回　初回委員登録の再送防止**　基点8c0e5e4a2a。公開T12の初回境界発効後、署名済みの登録・同意ペアを読み込むlocal_mad2からheartbeat送信までが対象。選択親・取込世代・原期限・承認パケット・2件のTxID、署名込みハッシュ、手数料入力を照合し、送信直前に解いた子と一緒に永続化する。同一親への復帰、別の親、子の欠測、ヘッダーのみ、競合、再起動時の自動再採掘を検査。選択枝での2件の受理と実拘束は既存の4台照合を使用。合意と署名条件、隔離時計、通常Heartbeatの進行は維持する。Macの固定版で対象検査後、Linuxは次期候補へ統合する。

**12月18日 09:32 JST**　[公開履歴と初回境界の再生](docs/maintenance/testnet12-palw-sessions-1218.md#replay296)。3台の保存状態で通常版3遷移を再現。仮の境界追加後に子ヘッダーを再計算し、状態復元・差分の巻戻しと再適用に成功。実発効・実DB再編は未検証。公開3台は31,737、認可0/7。 基点f48538d16a、公開7ad4e4638、検査ライブラリ4b70d3e070。第2回のLinux作成中に第3回と第4回の事前確認を実施。4台復帰時の実親・設定・担保・手数料の照合は継続。

**12月18日 09:17 JST**　[4席の所有者と拘束の照合](docs/maintenance/testnet12-palw-sessions-1218.md#consent295)。公開3台の担保4件と初期設定の所有者・運営者の組が一致。登録後の4台検査に署名と拘束の独立照合を追加。隔離試験を含む141件成功。公開同意・発効・実拘束なし。

**12月18日 09:11 JST　第3回と第5回・役務同意と資金拘束**　基点82e6269caa。RFC-0007 §16・16.1と公開版7ad4e4638に合わせ、登録ブロックが確定する親のbondsから所有者鍵を復元。両取引の選択受理、直後の子が確定する開示から4署名の確認、当初の役務元本・解放予定・BMR1の拘束・保有残高を4台で照合する。親と発効境界の同一性は役務同意と独立に照合。公開済みデータの再読と隔離用の模擬署名で検証し、実運用の署名、鍵読取、取引送信、発効は行わない。

**12月18日 09:09 JST**　[第3回の手数料とMass](docs/maintenance/testnet12-palw-sessions-1218.md#quote294)。31,727・31,728の3台で登録と同意の手数料合計1,211,324 sompiを試算。2件単独ではMass上限内、関連130件成功。4台復帰後の再検査を監視中。公開署名・支出・委員登録なし。採掘認可0/7。

**12月18日 09:04 JST　第3回・未署名の費用検査**　通常版7ad4e4638とMacの4b70d3e070で公開用の費用・Mass計算の差分を照合する。通常CLIと同じ quote_holder_carrier を既存ライブラリから呼び、公開設定の識別子、登録と同意の固定長、手数料と正の釣銭、上限不足の拒否を確認。実署名の前に可能な試算に限定し、所有者の署名部分には同じ長さの空データを置く。支払候補の比較は公開の読取のみ。秘密鍵・予約台帳を開かず、取引の保存・送信を行わない。

**12月18日 09:02 JST**　[第3回の4席の担保余力](docs/maintenance/testnet12-palw-sessions-1218.md#capacity293)。公開3台の31,725と31,726で、指定4席とも必要額で候補に残り、各席の見積額と1 sompi上の境界が一致。検査側124件成功。4台での再測定・MAD2実拘束・同意は未完。

**12月18日 08:58 JST　第3回・担保の実測**　7ad4e4638のgetPalwProducerFactsで4席の現時点の上限・既存負担を読み、getPalwFenceScheduleのtb1-common-candidatesで必要額と上限付近の同一出力・同一事業者の適格性を照合する。getPalwBondDetailと仮想UTXO、選択先端・読取世代を再確認する。親の交代・時計の混在・読み違いの否定試験を行う。MAD2の将来の役務拘束と同意は未確認のまま区別する。

**12月18日 08:56 JST**　[第3回の事前確認と第5回の受理判定](docs/maintenance/testnet12-palw-sessions-1218.md#receipt292)。31,723で公開3台一致、委員未登録、採掘認可0/7。登録と担保同意の同時収録、直後の受理と4席の照合を追加。模擬試験を含む116件成功。第2回のLinux配布版作成中。4台復帰・公開登録・発効は未完。

**12月18日 08:52 JST　第3回と第5回の判定準備**　通常版7ad4e4638と164e99ede9の初回登録経路を確認。heartbeatの送信履歴は受理の根拠にしない。testnet12_mad2_followの4台観測で、登録ブロックの2取引、直後の選択子での両IDの受理、子の親状態に残ったauthority・4席の開示と現時点の保存行を照合する。固定済みの公開委員資料と順序・担保・役務鍵を比較する。再編、片方の未受理、入力重複、役務鍵の交換、委員交代後の履歴変更の否定試験と、登録前の公開3台の親子を用いる。合意処理、公開設定、署名と送金には変更なし。

**12月18日 08:46 JST**　[第2回のLinux検査](docs/maintenance/testnet12-palw-sessions-1218.md#linux291)。26398fcac8で101件とWallet 72件成功、検査側105件成功。08:45配布版作成開始。公開3台31,719一致、seat5復帰・候補配備・MAD2発効は未完。

**12月18日 08:34 JST**　[公開3台の登録経路と135M実行](docs/maintenance/testnet12-palw-sessions-1218.md#r291)。初期3件、別途BFT採択が必要な4件を照合。135Mの登録IDでローカル推論・再実行一致。委員未登録、公開採掘認可0/7。第2回のLinux回帰用ビルドと第3回の準備を継続。

**12月18日 08:20 JST　第2回の追加照合**　Linuxの固定ログは実行中のcheckoutと分離し、検査側で対象13本と試験名、子プロセス、P2P実測行、Wallet単独実行を照合する。合格ログから対象名・計測量・位置・グループを変えた場合に拒否する。第3回の準備としてSmolLM2-135Mの公開登録者、TIR紐付けと手数料の観測を同じ選択点で照合する。観測と支出権限は分ける。

**12月18日 08:17 JST**　[公開PALWの12回計画](docs/maintenance/testnet12-palw-sessions-1218.md)。第1回完了。Mac 310件成功、4件除外。31,706で採掘認可0/7。第2回のLinux回帰用ビルド中。有償1モデルの決済・無人後継は第8回、全体は第12回を目標。

**12月18日 08:05 JST**　[公開採掘の認可とリモート採掘の修正](docs/maintenance/testnet12-public-cycles-1217.md#remote289)。公開3台で31,704一致。MAD2未登録、採掘認可0/7。リモート修正未配備。TB1の試験値修正後の再検査中。

**12月18日 07:52 JST　リモート採掘の認可照合**　T12-MINER-002。基点dca6f88e0e。getPalwProducerFacts → remote/template.rs の全回答 → miner.rs の推論・署名・初回送信・同一位置再送 → palw-remote-miner のLost再送を対象にする。元の選択親・採掘条件と送信済みブロックをメモリ内で対応付け、異なる鍵、認可喪失、選択変更で停止、復旧時に同じバイト列だけ再送。Macのrpc機能付きライブラリとバイナリで検査する。公開17件の発生元は不明で、Linux候補26398fcac8には含めない。

**12月18日 07:49 JST**　[BASE候補の親状態と署名](docs/maintenance/testnet12-public-cycles-1217.md#authority288)。公開3台で17件すべて採用履歴と親状態一致。署名有効、MAD2未登録。作成元は未特定。

**12月18日 07:42 JST**　[公開3台の実履歴とBASE拒否](docs/maintenance/testnet12-public-cycles-1217.md#history287)。選択20件・合流元16件と報酬5出力一致。BASEの17候補は採掘認可不足。作成元未特定。Linux回帰用ビルド中。

**12月18日 07:34 JST**　[Linux型検査と試験件数の照合](docs/maintenance/testnet12-public-cycles-1217.md#types286)。26398fcac8の9パッケージ型検査成功。稼働3台は9回一致。seat5は回帰用ビルド中、未配備。

**12月18日 07:07 JST**　[Linux統合候補の開始と履歴復元](docs/maintenance/testnet12-public-cycles-1217.md#linux286)。26398fcac8でseat5を計画停止し型検査開始。残る3台は31,684で一致。Chromeの移行と復元は合成記録で確認。未配備。

**12月18日 07:02 JST**　[履歴保存と公開4台の照合](docs/maintenance/testnet12-public-cycles-1217.md#storage285)。通常版7ad4e4638は配備済み。DAA 31,682で4台の読取一致。MAD2未登録・認可0/7。Wallet 26398fcac8はMac 72件、WASM 13工程、Node保存とChromeの履歴移行成功。実口座移行・次候補配備は未実施。

**12月18日 06:34 JST**　7c2c74e069のMac 70＋専用2件・Node保存成功。Chromeで同時刻の別ID追加が失敗。次候補ではIndexedDB v3で時刻だけ非一意化。新規とv1/v2からの移行、保存バイト、メモ、時刻、重複、一覧をwasm/tests/t12-history-storeで確認。旧SDKのv2指定ではv3を開けないため実口座への適用は保留。

**12月18日 06:22 JST**　Walletの履歴保護。公開7ad4e4638は変更しない。走査世代→既存記録照会→時刻RPC→排他的追加→成功通知の順で確認。欠落と破損を分け、既存メモ、再読込、同時8書込をMac実ファイルで検査。固定版SDKでWASM、公開4台の読取、保存先別の未検証範囲を記録。

**12月18日 06:15 JST**　[公開4台復帰、Linux回帰とWallet実測](docs/maintenance/testnet12-public-cycles-1217.md#recovery283)。7ad4e4638で4台一致。Linux 59e2243f3eは追加分込み101件、Wallet 58496a119bはMac 70件・WASM 13工程成功。4台で報酬5件がWalletの選択対象。次回統合候補は未配備、公開支出とMAD2は未実施。

**12月18日 05:41 JST**　[Walletの成熟度と履歴走査](docs/maintenance/testnet12-public-cycles-1217.md#wallet282)。361570f0b9のSDK3種類で表示修正確認。公開2,005件の走査は時間超過。履歴の時刻取得を128件単位にまとめ、件数不整合、通知、残高、再接続と実機走査を再検査する。

**12月18日 05:20 JST　報酬履歴の種別**　5件の公開報酬をローカルで再生し、旧SDKのstasis通知が100 DAAで成熟済み表示となることを確認。18f767275eの逆行・端数修正に加え、受取・待機・再編・外部検出の報酬フラグを照合する。送信の入力由来で報酬と誤分類しない。17地点の残高・選択対象と履歴通知15件、前項の回帰を次の固定版で検査する。実支出・公開再編は行わない。

**12月18日 05:17 JST　Wallet成熟度の巻き戻し検査**　846fca09eのNode SDKでDAA 30,664→30,663の表示停止と経過290で28%表示を再現。Walletの取引履歴・UTXO・WASM表示をまとめて修正し、固定版のNode SDK・Web SDK・Web Coreで通常取引と報酬の全表示区間、上限、逆行、再進行を照合する。残高と通知は既存rollback・epoch38・未署名選択の検査で確認。支出条件、合意、公開ノードの変更なし。Linuxで進行中の59e2243f3eの検査とは区別する。

**12月18日 05:15 JST**　[公開手数料の配分と保存額](docs/maintenance/testnet12-public-cycles-1217.md#pool280)。6取引の報酬出力5件と品質プールの計算が一致。3台観測、中継保存DB、Mac回帰5件。4台復帰後の再照合待ち。

**12月18日 05:11 JST**　[公開6取引と確定3期間の照合](docs/maintenance/testnet12-public-cycles-1217.md#accrual279)。稼働3台の受理履歴一致。中継保存DBでは対象検証者0、判定時の出力0と整合。個別決済と4台復帰後の照合は未完。

**12月18日 05:01 JST**　[資産保護・市場同期・廃止時の復元](docs/maintenance/testnet12-public-cycles-1217.md#assets278)。59e2243f3eのMac対象10件、市場とモデル廃止の隔離検査成功。公開支出・全資産の実証は未完。Linux回帰用ビルド中、未配備。

**12月18日 04:56 JST**　[Linux型検査と公開3台の実測](docs/maintenance/testnet12-public-cycles-1217.md#linux276)。候補59e2243f3eは8パッケージ型検査成功、回帰用ビルド中、未配備。seat5計画停止。残り3台は連続17先端と履歴一致、全件Heartbeat。4台復帰と通常採掘は未確認。

**12月18日 04:22 JST**　[中継で一時的に容量が不足した場合の再試行](docs/maintenance/testnet12-public-cycles-1217.md#pressure274)。59e2243f3e はMac回帰32件とLinux入力検査・停止復帰の模擬7件成功。Linux本体と公開負荷での復旧は未確認、未配備。

**12月18日 03:56 JST**　T12-PRUNE-268。一時的な容量不足で長い再生を最初からやり直す問題に対応。[中継の観測とDAA 18,400の隔離試験](docs/evidence/palw/testnet12-fence-30835-rc1/relay-pressure-18400.json)。同一差分を再取得し、再生全体で最大31秒の待機、世代・中断を再照合。実差分と単体モジュールで2回目に親と一致。旧ライブラリと試験用エラー変換を利用。統合回帰・Linux・公開実機は未判定。

**12月18日 03:52 JST**　[中継の実履歴66,584件と再読込をMacで確認](docs/maintenance/testnet12-public-cycles-1217.md#replay273)。47f5a1bea9 は中継と同じ論理上限で成功、回帰41件成功。Linux・他処理と同時の復元・公開実機の履歴整理は未確認、未配備。

**12月18日 03:08 JST**　T12-PRUNE-268 継続。DAA 18,400 の実差分を分解し、表1・2・3・6は apply_row の主表と遅延債務の副索引2種を型別に予約する。復号、既存索引、旧新2世代、容量拒否を維持。Macで予約と復旧の回帰後、中継上限で同じ実履歴の逆再生・各root・再起動を検査する。Linuxと公開実機は未判定。

**12月18日 03:04 JST**　[中継の実履歴で先端から60,839件を復元後、DAA 18,400で容量不足](docs/maintenance/testnet12-public-cycles-1217.md#replay271)。96b0b3f67cは未配備、T12-PRUNE-268は未解決。MAD2の候補4席と手数料候補3件を同じ選択点で再確認。

**12月18日 02:33 JST**　[通常版4台の観測と次候補の回帰](docs/maintenance/testnet12-public-cycles-1217.md#prune-268)。公開7ad4e4638は4台同期。履歴整理の修正96b0b3f67cはMac対象30件成功、Linux・実履歴未検証、未配備。MAD2の所有者確認待ち。

**12月18日 01:40 JST**　[通常版7ad4e4638を4台に配備、31,560通過と更新後31,564一致](docs/maintenance/testnet12-public-cycles-1217.md#ordinary-31560)。中継設定ID修正済み。中継の履歴整理延期、MAD2未登録・認可0/7、実取引と全6有償モデルの公開検証が残る。

**12月17日 23:55 JST**　[公開Testnet12の全機能検証と段階更新](docs/maintenance/testnet12-public-cycles-1217.md)へ移行。通常版の切替を第1回として、検証済み修正を統合し、各Fenceで資産保護・二重支払い防止・合意安全性・DB互換性を確認する。長期実測と全6有償モデルの実証は並行追跡し、最終完了条件に含める。

**12月17日 23:06 JST**　[VPSビルド時の正常停止と復帰手順](docs/maintenance/testnet12-sessions-1216.md#t12-1217-266)を追加。両OS各7件の模擬回帰成功。

**12月17日 23:02 JST**　[停止DBの互換・再起動・復帰4件が成功](docs/maintenance/testnet12-sessions-1216.md#t12-1217-265)。通常版の選択DAA 31,560通過と切替直前の実機保存は未確認。

**12月17日 22:58 JST**　[Linux通常版プレリリース](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc1)を公開。[ビルドと4台再同期の記録](docs/maintenance/testnet12-sessions-1216.md#t12-1217-264)。通常更新の目標31,560は未到達。配備とMAD2発効は未実施。

**12月17日 21:03 JST　通常版4台の条件付き配備承認**　[対象・条件・旧版の起動先照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-258)。31,560通過、Linux候補・短時間検査・復元準備の合格待ち。未配備。MAD2発効・公開署名・支出は未承認。

**12月17日 20:55 JST　初回公開の確認範囲を改訂**　[短時間確認と公開後の実測](docs/maintenance/testnet12-release-checks-1216.md#t12-quick-1217)。今回の公開判定から長時間実測待ちを外す。従来の記録・試験合否と合意規則を維持する。公開操作は未実施。

**12月17日 20:02 JST　公開保留**　[TX-09の出金保護と選択履歴の照合を修正](docs/maintenance/testnet12-sessions-1216.md#t12-1217-255)。Mac・Linuxの合成回帰は各32件成功。実支払い・同時負荷は未測定。

**12月17日 19:03 JST　公開保留**　[MacのT-N1支払権とFinalの検査が成功](docs/maintenance/testnet12-sessions-1216.md#t12-1217-253)。通常設定での支払い試験とLinux releaseを継続中。

**12月17日 18:29 JST　公開保留**　[Mac候補CLIで旧4台からDAA 31,400の親状態を復元](docs/maintenance/testnet12-sessions-1216.md#t12-1217-252)。保存済みの671,889 Bと一致。誤ったrootでファイル生成を拒否。Linuxの実行物は未確認。

**12月17日 18:20 JST　公開保留**　[旧公開4台で過去の親状態を再取得、選択DAA 31,401で報酬会計を再照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-251)。Mac・Linux各16件成功。更新後の照合は未実施。

**12月17日 18:10 JST　公開保留**　[Linux合意ライブラリ生成とMac起動前の容量確認](docs/maintenance/testnet12-sessions-1216.md#t12-1217-250)。通常release継続中。隔離35の模擬5件成功、実会期は回帰待ち。

**12月17日 18:07 JST　公開保留**　[隔離会期の32.18 GB開始条件を撤廃](docs/maintenance/testnet12-sessions-1216.md#t12-1217-249)。空き29.66 GBで事前容量検査成功。予測不足による整理を停止。回帰合格待ち。

**12月17日 17:53 JST　公開保留**　[Macの共有領域と隔離35の開始余力](docs/maintenance/testnet12-sessions-1216.md#t12-1217-248)。当初の候補だけでは約2.15 GB不足見込み。追加候補110件の参照検査完了。回帰中、未削除。

**12月17日 17:36 JST　公開保留**　[現行設定と合成FirstEnrollmentのCLI照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-247)。Mac 26件成功。Linuxは入力照合済み、通常release待ち。オフラインの旧期限表示から登録可否を判定しない。

**12月17日 17:31 JST　公開保留**　[Mac候補CLIと旧公開4台のMAD2読取検査](docs/maintenance/testnet12-sessions-1216.md#t12-1217-246)。誤設定と古い選択点の拒否24件、関連回帰60件成功。Linux実行物・登録成立は未確認。

**12月17日 17:23 JST　公開保留**　[Mac回帰の終了見込みと隔離開始条件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-245)。Linuxは型検査合格、配布用ビルド中。公開までの作業枠は今回を含め最短3回、30〜60時間。

**12月17日 17:07 JST　公開保留**　[復旧用のDBと台帳を同一停止時点に固定](docs/maintenance/testnet12-sessions-1216.md#t12-1217-244)。模擬回帰はMac・Linux各24件成功。実機の復元と再起動は未検証。

**12月17日 17:03 JST　公開保留**　[4台の容量と停止時の復旧用保存](docs/maintenance/testnet12-sessions-1216.md#t12-1217-243)。全台で稼働中の保存を拒否。Mac・Linux模擬各19件成功。実際の停止、保存、復元、更新は未実施。

**12月17日 16:56 JST　公開保留**　[Linux修正版8パッケージの型検査成功](docs/maintenance/testnet12-sessions-1216.md#t12-1217-241)。43分01秒、終了0。通常releaseを開始。修正版のLinux回帰・実履歴復旧は未完了。

**12月17日 16:48 JST　公開保留**　[MAD2切替後の稼働確認](docs/maintenance/testnet12-sessions-1216.md#t12-1217-240)。模擬回帰はMac・Linux各38件成功。配備・発効・実登録は未実施。

**12月17日 16:44 JST　公開保留**　[報酬読取の異常分類](docs/maintenance/testnet12-sessions-1216.md#t12-1217-239)。隔離35の実行前にCLIの権限不一致検出を確認。実決済は未確認。

**12月17日 16:39 JST　公開保留**　[Walletと4台の同時照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-238)。旧版の選択DAA 31,364で16接続成功。候補への更新後に再実施。

**12月17日 16:35 JST　公開保留**　[Linux残り54件の試験準備](docs/maintenance/testnet12-sessions-1216.md#t12-1217-237)。先行回帰の合格後に実行。隔離35はMacのノード回帰待ち。

**12月17日 16:31 JST　公開保留**　[復旧の待機と旧公開4台の再観測](docs/maintenance/testnet12-sessions-1216.md#t12-1217-236)。選択DAA 31,361でMAD2認可0/7。起動・同期・MAD2等の検査はMac・Linux各113件成功。配備未実施。

**12月17日 16:19 JST　公開保留**　[Linux修正版の型検査と隔離35の入力固定](docs/maintenance/testnet12-sessions-1216.md#t12-1217-231)。Linux未実行54件は別途追跡。Macは全体回帰の完了待ち。

**12月17日 16:10 JST　公開保留**　[Mac修正版の実モデルと部分回帰](docs/maintenance/testnet12-sessions-1216.md#t12-1217-mac230)。実モデルを含む562件成功。ノード残件を実行中。Linuxは50/104件。

**12月17日 16:06 JST　公開保留**　[隔離35のビルド再照合とLinux保護停止](docs/maintenance/testnet12-sessions-1216.md#t12-1217-review35)。Mac隔離用4本を照合。Linux 50/104件、残り54件はコンパイル中に停止。

**12月17日 15:59 JST　公開保留**　[隔離35の事前検査とLinux残件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-pre35)。修正版の再接続模擬試験8件成功。実走前。

**12月17日 15:53 JST　公開保留**　[継続承認と残り3回の作業見積もり](docs/maintenance/testnet12-sessions-1216.md#t12-1217-standing)。新規隔離会期の都度承認は不要。Linux基準版50/104件、Mac修正版の送信回帰138件成功。隔離前の新候補回帰を開始。MAD2 0/7。前回の隔離はFinal 1/2、受賞・決済0/2。

**12月17日 14:34 JST　公開保留**　[第1回の終了確認と第2回の進捗](docs/maintenance/testnet12-sessions-1216.md#t12-1217-stop34)。隔離34は上限時間で停止。8台正常終了、全資料保全。残り最短3回に第2回の候補検証を含む。追加隔離会期の未使用枠0。

**12月17日 14:10 JST　公開保留**　[隔離34の4台Final、原資要求の失効と残り会期の見積もり](docs/maintenance/testnet12-sessions-1216.md#t12-1217-award)。1/2件がFinal、受賞・決済0/2、追加承認残0。Linux基準版の回帰と復旧は未完了。MAD2認可0/7。

**12月17日 13:47 JST　公開保留**　[今回を含む残り4セッションの計画](docs/maintenance/testnet12-sessions-1216.md#t12-replan-1217)。plan34は1件目が自然落選。Linuxはメモリ下限で中断後、13:46に同じソース・既存キャッシュで再開。MAD2の起動前照合を含むMac・Linux回帰各50件成功。

**12月17日 12:41 JST　公開保留**　plan34でDAA 41の切替後、48のTB1復旧を4台で照合。モデルと4席の紐付けを確認。無人合格0/2、承認残0。Linuxの対象回帰はビルド中。[隔離の検査記録](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1241)。

**12月17日 12:29 JST　公開保留**　修正後のplan34は隔離8台で開始。承認残0、無人合格0/2。統合版WASMの6検査が終了0。旧公開4台とのWallet接続16回を照合し、選択DAA 31,270で一致。Linux回帰はコンパイル中。[検査範囲と実測](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1229)。

**12月17日 12:18 JST　公開保留**　plan33はROLE切替に伴う接続交代で初回復旧の署名前に停止。無人Claim 0/2。修正後の新規隔離1会期のみ別途承認され、plan34は162入力を照合して待機。旧公開4台で先行版Walletの再接続を確認。統合版のWASMとLinux回帰は進行中。[実測と承認範囲](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1218)。

**12月17日 11:58 JST　公開保留**　plan33の隔離8台が起動し、承認残0。無人合格0/2。Macは失敗2件を含む再検査26件成功、元の終了コードは欠測。MAD2起動準備の模擬回帰は両OS各44件成功。Linux統合版の回帰・ビルドと履歴同期、停止DB復旧の実測待ち。[記録と判定範囲](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1158)。

**12月17日 11:40 JST　公開保留**　新規隔離1会期のみ承認。plan33は162入力を固定しMacの解放待ち。復旧の回帰は両OS各33件、MAD2先端観測は各25件成功。旧公開4台のDAA 31,251で履歴8分類は0。Linux統合版の実復旧、無人有償2件、公開配備と通常切替・MAD2発効は未完了。[実測と再開条件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1140)。

**12月17日 11:18 JST　統合版の回帰**　846fca09eのMac 52件中50件成功、2件はfork_id_v1の列挙試験で公開Court記述子を組み立てられず失敗。テスト専用の設定作成を修正し全件列挙を維持する。通常の起動・合意ソースは固定。Macは既存のtargetで同じfeaturesを使い、fork ID、公開Court、MAD2の関連試験を再実行。Linuxの既存104件はこの列挙2件を含まないため継続。

**12月17日 11:15 JST　公開保留**　Linux 846fca09eの型検査成功、回帰をコンパイル中。旧版4台の稼働プロセスとRPCをDAA 31,242で照合。中継の旧checkpoint設定を更新・復旧用起動処理で修正、公開側は未変更。通常切替・MAD2の実発効は未確認、PQは対象外。[実測と残件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1115)。

**12月17日 11:02 JST　公開保留**　PQを除外。通常版の `--release-100` とMAD2関連の回帰は両OS各66件成功。切替起点は未設定。旧版4台はDAA 31,236で一致、採掘認可0/7、隔離Claim 0/2。[公開範囲と実測](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1059)。

**12月17日 11:04 JST　起動設定の照合**　旧版2b67d21d6から統合版846fca09eへの通常切替。testnet12_ordinary_launcher.py で対象unit、元のテンプレート、profileと3宣言、バイナリのSHA256と埋込40桁、起動中の引数を照合する。書出しは新候補の場所だけに限定。旧DB用の復旧手順を別に保持。実機では読取検査のみ。4種の形・変更拒否・再起動中のPID交代を合成試験で確認し、配備後に同じ検査と台帳照合を再実行する。

**12月17日 11:07 JST　通常切替の通過観測**　起点の4台観測と別記したSHA256、旧profileから目標を再計算。testnet12_ordinary_follow.py は4台の選択系列を起点から現在のsinkまでページ取得し、目標を跨ぐ直前親と子、子から再構築した親状態、現在の先端と取込世代を照合する。未到達・同DAA・飛越し・再編・欠頁・不一致をfixtureで検査し、旧版の実履歴30,835と直近の未到達点で読み取りを確認する。通過と新バイナリ稼働・MAD2発効の証跡は分ける。

**12月17日 11:11 JST　起動環境とRPCの対応**　既存4台の起動中PID・開始世代、JSON/Borsh待受ソケット、peer・取込世代、appdir・外部WAL有無を起動設定と照合する。中継の環境変数はDAA 21,645の同一ブロックに旧paramsが残る。更新・旧DB復旧の双方で通常版paramsに固定し、未知の値を拒否する。実機は読取のみ。合成試験でサービスと選択観測の間の変化、旧版混在を検出。MAD2用の別承認ではIBMの引数と中継の環境変数の両方を後継paramsと照合する。

**12月17日 10:59 JST　ユーザー決定で今回の公開範囲を変更**　通常版の切替・MAD2限定初回登録の発効と公開4台の更新後確認まで。PQ専用Fence・移行・復旧は別途扱う。09:29の範囲指定と以降の旧判定に優先。公開保留。[対象と残件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1059)。 通常更新の観測は旧profileと4台の選択点を用い、選択DAA＋100を診断表示する。単独のMAD2境界は別に検査する。両OSで同一入力、先端交代・再取込・高さ上限・認可なしを確認する。

**12月17日 10:53 JST　公開保留**　877a7e60fの履歴検査をMac・Linux各27件通過。連続アーカイブの所在確認と、既存の選択状態によるPOSITION成分の独立照合を分けて進める。隔離Claim 0/2、直近の公開認可0/7。統合版846fca09eを検査中。[履歴の照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1053)。

**12月17日 10:36 JST　公開保留**　旧版4台はDAA 31,228で一致、認可0/7。隔離のClaim 0/2。Linuxは846fca09eの型検査、104件、通常release、既存受信DBの順。5b9f0da26で世代1と受理IDを固定し、再起動後に旧会計を比較する。[記録と見通し](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1036)。

**12月17日 10:19 JST　公開保留**　plan32は無人推論2回、開始間隔609.143616秒。両方落選しClaim 0/2、8台停止・DB保全。Linux回帰とMacのWASMをコンパイル中。公開4台の採掘認可0/7。[実測と残件](docs/maintenance/testnet12-sessions-1216.md)。

**12月17日 10:12 JST　公開保留**　plan32は1件目で推論し抽選落選、Claim 0/2。後継Jobの準備に移行。2件限定のためこの会期だけで合格できない。公開の旧報酬68行は台帳から再出力して一致。[実測と対象版](docs/maintenance/testnet12-sessions-1216.md)。

**12月17日 10:07 JST　公開保留**　隔離8台の資本がDAA 1,452で有効化。事前検査通過、無人の通常workerを開始。公開旧版4台はDAA 31,217、採掘認可0/7。Linuxは72c77186eの回帰をコンパイル中、846fca09eは待機。[観測と検査順](docs/maintenance/testnet12-sessions-1216.md)。

**12月17日 09:52 JST　公開保留**　72c77186e のLinux型検査は終了0、86件の回帰をコンパイル中。PQ設定・接続の修正は846fca09eで検査待ち。旧台帳の報酬68行を確認。[実測と対象版](docs/maintenance/testnet12-sessions-1216.md)。通常版、MAD2、PQの発効後4台確認はいずれも未了。

**12月17日 09:34 JST　公開保留**　[通常版・MAD2・PQの実発効と4台確認](docs/maintenance/testnet12-pq-execution-1217.md)まで今回のGoal。公開4台はDAA 31,203で採掘認可0/7。隔離会期は配賦321/321を確認しDAA 1,452を待機、無人Claim 0/2。Linux統合版を検査中。[観測記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-16　目標改訂　最小ディスクでの Testnet12 公開前検証**　[必須条件・公開後の一覧](docs/maintenance/testnet12-release-checks-1216.md#最小構成での公開前判定)。旧目標の6有償モデル同時実動、大規模負荷・Archival IBD・長期保持・24時間・7日運転は公開後に移す。実走は1モデルの連続2新規Claim、4台Final、自然受賞、報酬拘束・決済と無人後継に限定。Linux型検査・回帰、4台起動条件、資産保存・二重支払い防止、Fence、最小復旧、Court・GC2・TB1は必須。既往の例外やDAA到達を合格に数えない。現行RFCの公開条件との未解決事項も同表で管理。未配備。

**2026-12-17　09:12 JST　公開保留**　[公開4台・隔離会期・Linuxの実測](docs/maintenance/testnet12-sessions-1216.md)。隔離8台、TB1鍵4件と資本組入れ、配賦確認267/321、無人Claim 0/2。72c77186eのLinux型検査中。公開4台のDAA 31,195から旧POSITION 2行を再計算。31,197でSmolLM2のコンテナ未結合、採掘認可0/7。旧設定のidentityを確定。配備・初回登録発効値・署名・資金・PQ発効は未承認。

**2026-12-17　08:59 JST　公開保留**　[再開経緯と実測](docs/maintenance/testnet12-sessions-1216.md)。plan32の同一genesisで08:56に隔離8台を起動、初期設定中。無人Claim 0/2。Linux先行版の回帰はOOM、72c77186eの86件・通常release・復旧確認を登録。65e0ca51dの両OS関連検査成功。[MAD2初回復旧方針](docs/maintenance/testnet12-mad2-first-1217.md)を採択、未発効。公開4台は選択DAA 31,189、採掘認可0/7。配備、Fence、更新後の一致は未達。

**2026-12-17　08:47 JST　公開保留・同一会期の準備停止**　Linux先行版は回帰のコンパイル中にOOM。最新候補72c77186eで既存キャッシュを使い、同時ビルドを避けて型検査・対象回帰・通常release→隔離本文復旧と再起動を確認する。Macのplan32は容量確認、予約1件とgenesis生成後、旧plan31の作成されなかったmanifestを参照して停止。申請済みの1件を保持し、旧会期の予約・失敗証跡と全既成台帳の識別子を署名前に照合。新規生成時は予約前にも検査する。旧資料欠落と作成前中断を区別し、原期限内の同一genesisに限って未開始工程、鍵の独立性、準備後容量と起動前の通常検査を確認する。署名開始、2件のClaim、4台のFinal・決済は実動後に判定。[進捗](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　06:10 JST　Testnet12**　[分割転送の計測と未達項目](docs/maintenance/testnet12-sessions-1216.md)。a78eeff31のMac合成P2P試験で圧縮後507,228,536 Bの送受信と544件の予約返却を確認。72c77186eのMac・Linux各58件成功。実履歴の同期再開、同一候補回帰、未起動の有償会期は保留。

**2026-12-17　06:00 JST　T12-IBD-001　計測追加の試験計画**　[公開前検証](docs/maintenance/testnet12-sessions-1216.md)。分割要求を発行するpull_pruning_proof → ProofReceiver::feedの受信後に、復号成功したページのstream、位置、内側の正規protobuf長をtransport debugログに残す。通常IBDの開始と全体受領の間だけを対象に、送信側の順序・容量・予約返還と照合。途中放棄・不正ページは完了に含めない。合成再開試験と保存ログ互換を先行し、実機のヘッダー同期、本文復帰、同一DB再起動、選択点一致は別判定。既存候補は変更しない。

**2026-12-17　05:53 JST　Testnet12**　[公開前検証の進捗](docs/maintenance/testnet12-sessions-1216.md)。旧RC1の決済・Court等32件成功。8dcf31d76の追試は待機。公開4台は選択DAA 31,122一致、採掘認可0/7。Macはメモリ不足、隔離会期の新規有償Claim 0/2、公開保留。

**2026-12-17　05:39 JST　Testnet12**　8dcf31d76で手数料の選択点と仮想DAAを照合。Mac・Linux各38件成功。RPC読取世代の修正を含む候補はLinuxの型検査と48件の回帰待ち。公開4台DAA 31,116、認可0/7件。新規有償Claim 0/2件。[試験と公開判定](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　05:23 JST　Testnet12**　d09c1c98d・d7ac84b9dで同期中断時の予約拒否と再起動時の隔離維持の判定を修正。Mac・Linux各53件成功。Linuxの実機再開待ち。Macは推定メモリ約657 MB不足で新規有償Claim 0/2件。[5回計画と証跡](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　05:12 JST　Testnet12**　[Linux 03e8bfcfeの型検査](docs/evidence/palw/testnet12-fence-30835-rc1/linux-types-0512-1217.json)は終了0、対象回帰40件のコンパイル開始。Macの会期はメモリ待ち、無人Claim 0/2。公開保留。

**2026-12-17　05:06 JST　Testnet12**　Macの隔離候補でRust 1,890件成功、ノード既定除外3件。会期開始に推定メモリ約657 MB不足、Claim 0/2。e3f28a87dで同期失敗の検出を修正しMac・Linux各45件成功。Linux候補の型検査は継続。[記録と未達](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:54 JST　Testnet12**　Linux RC1で125行を復元、3種の既存WASMでWalletの成熟と担保遷移を確認。署名数の修正c62b7e271は再ビルド前。旧版4台DAA 31,100一致、採掘認可0/7。無人Claim 0/2、公開保留。[判定と残件](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:40 JST　Testnet12**　9aefe54acと1a8012c13で繰延決済2件の配分検査と停止後の再照合を修正。Mac軽量891件、両OSで対象42件成功。Linux先行35fef09fcはOOMで停止、03e8bfcfe型検査中。Mac統合回帰768件成功、未終了。無人Claim 0/2。[判定と根拠](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:25 JST　Testnet12**　b0ce022a3でMAD2とTB1の証跡の検査を修正。Mac軽量885件、Linux対象60件成功。公開旧版4台DAA 31,087一致、委員登録なし、採掘認可0/7。先行Linux型検査は当該ジョブのメモリ抑制開始を変更し継続中。[実測と未達項目](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:10 JST　Testnet12**　公開旧版4台DAA 31,083一致、MAD2未登録。Mac軽量880件成功。Linuxの有償受領追試はメモリ下限でコンパイル中断、先行型検査は再実行中。03e8bfcfeの試験と隔離同期診断を順番に登録。本文同期・参加再開・無人Claimは未達。[停止原因と追試条件](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:52 JST　Testnet12**　隔離LinuxのRC1は共有メモリ予約の競合で本文同期を中断。b65eeb3b0の送信再試行は単体4件成功、実機未確認。公開旧版4台DAA 31,076一致、MAD2未登録。新規無人Claim 0/2。[判定と証跡](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:46 JST　公開保留**　[Linux RC1で中断した本文同期を再開](docs/evidence/palw/testnet12-fence-30835-rc1/resume-trace-0345-1217.json)。同じDBと終点で23,540件を要求、仮想DAA 19,153を確認。30a2512eeで通常観測の拒否表示を修正、単体3件成功。全体への組込と同期完了は未検証。

**2026-12-17　03:38 JST　公開保留**　[4276a299bの移行検査と公開4台](docs/evidence/palw/testnet12-fence-30835-rc1/accounting-31069.json)。EXECを含む残高と支払区分の照合を追加。DAA 31,069は旧版4台の会計一致、EXEC 0行。移行関連27件はMac・Linuxで成功。[Linux型検査](docs/evidence/palw/testnet12-fence-30835-rc1/linux-check-0336-1217.json)は空き下限で中断。再試験は排他待ち。同期再開の送信側を起動中。無人Claim 0/2。

**2026-12-17　03:27 JST　公開保留**　[28e61374bの停止後6原票照合](docs/evidence/palw/devnet-seven-1216/follower-origins-1217.json)。次回生成分のG14・Final・受賞について標準出力、要求、署名済み資料と実行参照を照合。Mac軽量874件、Linux対象262件成功。生成と読込検査は模擬。現行plan32は未変更・未開始、無人Claim 0/2。実運転・合意確認の代替には使わない。

**2026-12-17　03:19 JST　公開保留**　[公開4台のDAA 31,063一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31063.json)。MAD2は未登録で期限超過、認可0/7。次回生成用の観測修正1d29c5072・a1cbb420eを含むMac軽量回帰868件成功。Macの別回帰は765件成功時点で進行中。Linux型検査中、同期再開・再編追試待ち。plan32未開始、無人Claim 0/2。[検証記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:12 JST　公開保留**　[有償履歴の再編不一致とMAD2対策](docs/evidence/palw/testnet12-fence-30835-rc1/archive-mad2-0311-1217.json)。RC1の再起動後の枝交代で不一致、cb73025c9追試待ち。Linux 35fef09fc型検査中。3090ec050のPythonはMac 866件、Linux対象254件成功。公開4台はDAA 31,061で一致、MAD2未登録、採掘認可0/7。新規無人Claim 0/2。[段階別の記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:00 JST　有償受領の再編検査を調査中**　RC1の私設試験で、正規の受領から選択承認を保存し同一DB再起動まで通過。競合枝への切替で失敗。後続35fef09fcに[試験限定の検査](consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/opv_bootstrap/paid_archive_v3.rs)を追加。分岐点のroot再現、受信側finalityの祖先関係、実累積作業量、経済優位、UTXO有効性、受信側の順位、実際の旧枝離脱、rootと承認取消をすべて要求する。EVM・PQ有効のLinuxで同じ試験と別のOPV手数料試験を実施予定。公開用の有償Claim、配備、同期回復の合格には含めない。

**2026-12-17　02:54 JST　Testnet12 第2回継続、公開保留**　[公開4台の照合](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31054.json)はDAA 31,054で一致。MAD2初回登録期限超過、認可0/7。Macは再試験763件成功の途中経過、推定メモリ約657 MB不足。新会期未起動、無人Claim 0/2。[5回の進行記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　02:44 JST　第2回再試験・第4回先行**　[ヘッダー転送の単独判定と予約の照合](docs/evidence/palw/testnet12-fence-30835-rc1/header-transfer-0244-1217.json)。105ef4da5でPython回帰Mac 860件、Linux対象248件成功。DAA 24,338の停止済みログ37頁は旧上限内。320 MiB超の実履歴、同期・復旧は未達。Linuxの有償取引履歴の回帰とMacの一括再試験が進行中。無人Claim 0/2、公開保留。

**2026-12-17　02:33 JST　第2回再試験・第4回先行**　[RC1の6時間同期失敗、正常停止と追加型検査の中断](docs/evidence/palw/testnet12-fence-30835-rc1/timeout-0233-1217.json)。本文要求220,253件のうち最後の進行ログは193,644件。再開と復元は未実証。176b03e0dのLinux型検査は空き8 GiBを割り停止。[公開旧版4台のDAA 31,046](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31046.json)は一致し、認可0/7。無人Claim 0/2。公開保留。

**2026-12-17　02:05 JST　第2回再試験と第4回の先行検証**　[同期中のRPC、CPUと再開判定の回帰](docs/evidence/palw/testnet12-fence-30835-rc1/replay-0205-1217.json)。38caa12bbでMacのPython回帰854件、Linux対象242件成功。仮想DAA 19,106、目標24,338。[旧版4台](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31034.json)はDAA 31,034で一致し、認可0/7。Mac一括再試験中、無人Claim 0/2、公開保留。

**2026-12-17　01:48 JST　第2回追試・第4回先行**　[初回回帰の2件失敗、1,314件再試験、実機37頁の集計と結合前確認](docs/evidence/palw/testnet12-fence-30835-rc1/wire-binding-mac-0148-1217.json)。139入力と制御174件成功。MacのPython回帰849件、Linux対象237件。新規ノードは仮想DAA 19,057。公開seat5のDAA 31,027でSmolLM2未結合。初回委員期限超過。無人Claim 0/2、公開保留。

**2026-12-17　01:36 JST　第2回追試・第4回先行**　[7eac788b8のPython回帰はMac 841件、Linux対象204件成功](docs/evidence/palw/testnet12-fence-30835-rc1/review-0136-1217.json)。[公開4台はDAA 31,026で一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31026.json)。実機の合意設定でMAD2登録期限超過を検出。認可0/7。新規ノードは仮想DAA 19,020まで。Mac一括回帰の通知ソケット失敗、メモリ不足、無人Claim 0/2。公開保留。

**2026-12-17　01:15 JST　第2回追試・第4回先行**　[Pruned判定のMac・Linux各27件と35fef09fcのPython回帰836件成功](docs/evidence/palw/testnet12-fence-30835-rc1/monitor-0115-1217.json)。Rust型検査・回帰は待機。[旧版4台のDAA 31,018](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31018.json)で一致、認可0/7。隔離IBDは本文処理中、無人新規Claim 0/2。未配備。

**2026-12-17　01:01 JST　第2回追試・第4回先行**　[提供者停止時のDA default試験成功と本文同期68%](docs/evidence/palw/testnet12-fence-30835-rc1/partial-0101-1217.json)。[旧版4台のDAA 31,013で観測一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31013.json)、認可0/7で判定保留。新規無人Claim 0/2。

**2026-12-17　00:30 JST　第4回先行**　[Linuxの本文同期と同一DB再開の事前検査](docs/evidence/palw/testnet12-fence-30835-rc1/ibd-body-preflight-1217.json)。e781270f2でPython 834件、Linuxの対象9件成功。取り込み世代1、DAA 18,652。本文の同期・再起動未完、時間切れ時の再開は待機中。Mac新規無人Claim 0/2。

**2026-12-17　00:21 JST　第2回追試・第4回先行**　[公開旧版のDAA 30,997で4台一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30997.json)。初回登録期限超過、認可0/7。Linux隔離同期は仮想DAA 18,637、Macは回帰中で推定メモリ約657 MB不足。新規無人Claim 0/2。未配備。

**2026-12-17　00:18 JST　第1回追加・第4回先行**　[RC1の決済・再編等の11件成功と2件の残件](docs/evidence/palw/testnet12-fence-30835-rc1/award-replay-1217.json)。初回G14は試験メモリ不足、OPVは2回時間切れ。G14は再試験成功、OPVと有償受領履歴は別実行待ち。Linux本文はDAA進捗66%。無人Claim 0/2、未配備。

**2026-12-16　23:37 JST　第1回追加・第4回先行**　[RC1の履歴整理・復旧24件](docs/evidence/palw/testnet12-fence-30835-rc1/cold-replay-1216.json)、[同期中の101組505応答](docs/evidence/palw/testnet12-fence-30835-rc1/ibd-rpc-1216.json)、03c9ddf0aのPython 825件を確認。[公開DAA 30,978](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30978.json)で未登録・認可0/7。別の決済回帰は768 MiBで失敗・時間切れ、3 GiBで再試験中。無人の新規有償Claim 0/2。

**2026-12-16　23:18 JST　第2回追試2・第4回先行**　[同期の互換性と予約解放の検査](docs/evidence/palw/testnet12-fence-30835-rc1/mixed-preflight-1216.json)。6ab504043でPython 819件成功。Linuxの本文はDAA進捗65%、混在は待機中。Macの一括回帰は途中で750成功、1失敗、既定除外1。無人Claim 0/2、未配備。

**2026-12-16　23:02 JST　第2回追試2**　[Macの再試験と起動前制御](docs/evidence/palw/devnet-seven-1216/mac-relay-1216.json)の独立レビュー後、既知の単独失敗と追加失敗を区別する監視を開始。初回回帰中、承認未消費、0/2。LinuxのDAA進捗63%。

**2026-12-16　22:53 JST　第4回先行**　[DAA 24,338の隔離送信側と移行前後の照合](docs/evidence/palw/testnet12-fence-30835-rc1/pruned-control-24338.json)。Kernel 125行、旧BASE Claim 6件、担保2件、供給量、会計・決済位置が一致。df2301cf9でPython回帰816件成功。本文のDAA進捗58%。受信DBの再起動照合は同期・予約回収・後続候補の回帰終了待ち。

**2026-12-16　22:45 JST　第2回追試2・第4回先行**　[公開4台のDAA 30,961](docs/evidence/palw/testnet12-fence-30835-rc1/fee-candidates-30961.json)で手数料3候補の金額・スクリプト・選択親での成熟が一致。初回のsink不一致を棄却。重複出力の拒否を6e538b0d5で修正、1811a7172でPython回帰810件成功。実入力選定・MAD2発効・新規会期は未実施。Linux本文のDAA進捗53%。

**2026-12-16　22:36 JST　第2回追試2・第4回先行**　[02ef84b07のMac再試験準備](docs/evidence/palw/devnet-seven-1216/mac-remainder-preflight-1216.json)。通知ソケットの55バイト事前検査、Python804件成功。初回1,314件は失敗あり、終了後に同一全件の再試験を待機。新会期の予約なし。Linuxは本文126,423件、DAA進捗49%。

**2026-12-16　22:30 JST　第2回追試2**　[MacのPQ回帰13件成功](docs/evidence/palw/devnet-seven-1216/pq-mac-106253615-1216.json)。別の一括回帰で[通知ソケットのパス長超過](docs/evidence/palw/devnet-seven-1216/mac-notify-1216.json)を再現。119バイトで失敗、50バイトで成功。個別診断のため一括回帰は未達。承認未消費。

**2026-12-16　22:13 JST　第4回先行、T12-MAD-020**　[5e22000b8の4台照合と再検算入力](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30948.json)。旧版DAA 30,948でMAD2名簿順の4出力・手数料候補を確認。初回登録期限超過と認可0/7は未解決。Python802件成功。Linux隔離同期は本文93,357件・DAA進捗表示36%。

**2026-12-16　22:08 JST　第2回追試2**　[106253615の個別再試験13/13件成功](docs/evidence/palw/devnet-seven-1216/session2-2207.json)。同時運転・全件回帰・無人有償運転の合格は未判定。PQ試験用ビルド開始。LinuxのRC1隔離同期は本文82,269件、DAA進捗表示33%。

**2026-12-16　22:02 JST　第2回追試2・第4回先行**　[5ecfdd991の公開4台・選択親の照合](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30944.json)。旧版DAA 30,944、MAD2初回期限超過、履歴8分類0件、採掘認可0/7。Python797件成功。Mac旧失敗12/13件が再試験成功、推定メモリ約657 MB不足、無人Claim 0/2。隔離同期は本文66,033件、DAA進捗28%。未配備。

**2026-12-16　21:54 JST　第4回の先行試験**　[RC1の中断・再試行後の予約照合](docs/evidence/palw/testnet12-fence-30835-rc1/join-leases-1216.json)。e2630e85fで送受信4ログの6,372件解放を確認。両試行の同期は不合格。進行中の本文54,252件、DAA表示24%。軽量回帰795件成功。Linux修正版の型検査は待機、Mac全回帰未完。公開保留。

**2026-12-16　21:48 JST　第2回追試2・第4回先行**　[176b03e0dの修正と版別の実測](docs/evidence/palw/devnet-seven-1216/real92-1216.json)。T12-MINER-002のREAL担保再検査と有償Originalの停止・復帰を分離。Python790件成功。先行Linux型検査は資源競合で中断、次の検査は隔離同期終了待ち。RC1本文21%。Mac旧失敗10/13件通過、plan32は全回帰・容量の確認待ち。新規Claim 0/2。公開保留。[手順と残件](docs/maintenance/testnet12-sessions-1216.md)

**2026-12-16　21:29 JST　第2回追試2・第4回先行**　[T12-MINER-002の親状態・署名と試験記録](docs/evidence/palw/devnet-seven-1216/gate91-1216.json)。旧版41署名と73参照を検算。全件で対象モデルの採掘認可根拠なし。既存RC1の追加2試験中1失敗。45569d829で試験データ、ff754436fで推論・送信直前の再確認を修正しLinux検査中。Mac別版の旧失敗5/13成功、標準決済の二度の再読結果が一致。軽量回帰790件成功。新会期は未署名、Claim 0/2。公開保留。

**2026-12-16　21:14 JST　第2回追試2・第4回先行**　[停止判定と資源の記録](docs/evidence/palw/devnet-seven-1216/session2-2114.json)。596a07369で停止要求後の無人合格を防止し、隔離制御421c844e5を固定。会期用174件と軽量回帰784件成功。eb47bfe70の監視は模擬プロセスのみ確認。Mac全回帰とメモリ約657 MBが不足し、新規会期は未署名、Claim 0/2。Linuxの本文13,068件、同期未完了。[5回計画・引継ぎ](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-16　21:00 JST　第2回追試2・第4回先行**　[試験内訳](docs/evidence/palw/devnet-seven-1216/session2-2100.json)と[セッション記録](docs/maintenance/testnet12-sessions-1216.md)。Macの旧失敗13件中4件成功。1,353件の全件照合を5d92c6ad6、ca4a41877で分割実行に対応。制御入力131件固定、軽量回帰770件通過。Mac全件、PQ、資源、署名後実動、Linuxの本文同期・再起動は未判定。新規有償Claim 0/2。

**2026-12-16　20:48 JST　第2回追試2・第4回先行**　[新規同期の再試験](docs/evidence/palw/testnet12-fence-30835-rc1/join-declarations-progress-1216.json)で、送信元の宣言不足解消後にヘッダー220,274件、staging確定、UTXO 86,999件の受信を確認。本文と再起動は未判定。Macの推定空きは必要量まで656,966,626 B不足。旧公開4台は選択DAA 30,918で一致。新規Claim 0/2。署名とテスト資金は承認済・未使用。[記録と次の判定](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-16　新規同期 T12-IBD-001 と第2回追試2**　[受信量・実ノードの初回試験](docs/evidence/palw/testnet12-fence-30835-rc1/join-1216.json)と[5回計画](docs/maintenance/testnet12-sessions-1216.md)。旧版の502,155,152 B超過を確認。両端RC1の隔離実機で37頁の再構成後に試験期限到達。同じDBで再試験、同期完了は未達。Mac新会期は未署名、承認は未消費。

**2026-12-16 19:45 JST**　[第2回追試2](docs/maintenance/testnet12-sessions-1216.md#第2回追試2)。新規隔離1会期の署名・テスト資金承認を受領。plan32は準備中で未消費。bf9ba4edfと7cae6d90fで復旧・決済・ROLEの判定を修正。Linux 234件、Macはb64050568で758件成功。メモリ1.34 GB不足、Court単独追試中、Claim 0/2。旧公開4台DAA 30,895で一致。IBD-001を並行実測中。

**2026-12-16 19:17 JST**　[第2回追試1](docs/maintenance/testnet12-sessions-1216.md)。d27a808c8で決済の親DAA、7d3339ddfで観測出力上限、5aca62ab1で容量見積もりの時計を修正。保存見積もりの不整合24例を拒否。Macオフライン751件、Linux217件、隔離版Rust対象21件成功。公開4台の親DAA 30,881を照合。98位置の4枠試験は実動件数に含めない。ディスク余裕6.58 GB、推定メモリ1.69 GB不足。新会期の承認待ち、新規Claim 0/2、未配備。

**2026-12-16 19:04 JST**　[5回計画の第2回、起動前で保留](docs/maintenance/testnet12-sessions-1216.md)。7673ccc7eで原資・役務上限、d7e0aee39で8台の必要量、f5aa094e4と16f622b07で制御ソース生成・停止後判定・予約前検査を修正。Macのオフライン744件、既存Rust26件、Linuxの対象210件成功。10会期の実測基準でディスク余力6.58 GB、推定メモリ不足1.34 GB。専用Genesis分を含む隔離1会期の承認待ち。新規Claim 0/2、公開DAA 30,877でMAD2の認可0/7、配備なし。

**2026-12-16 18:42 JST**　[全5回の第1回完了、第2回の準備中](docs/maintenance/testnet12-sessions-1216.md)。固定候補d423c70c4のLinux型検査・対象Rust49件・Python143件成功。別のドリルb51c8f52cのLinux再試験171件成功。第2回は隔離候補の現行資源・起動条件・復旧準備を確認する。第3回の新会期は署名・原資の承認待ち。公開前Goalは継続中。

**2026-12-16 18:33 JST**　[公開前の5セッション計画](docs/maintenance/testnet12-sessions-1216.md)で進める。第1回は固定候補のLinux検査と基準値の確定。b51c8f52cで会計の取得点・保存則・決済境界の検査を強化。Mac監査728件成功。[公開4台の同一DAAの親子](docs/evidence/palw/testnet12-fence-30835-rc1/ledger-30867.json)で会計・Courtを照合。既存債務と新規実動0/2は別判定。

**2026-12-16 18:25 JST**　[起動前の選択枝再検査](docs/devnet/seven-model-autonomy.md#起動前の選択枝再検査)を52f88331aで修正。対象133件・監査727件成功。公開4台のDAA 30,865で一致、MAD2未登録。無人0/2。[旧ビルド62件の退避](docs/devnet/seven-model-autonomy.md#macの退避と保護対象)でMacの実空き38.76 GB。

**2026-12-16 18:20 JST**　[隔離版のROLE V2起動前検査](docs/devnet/seven-model-autonomy.md#隔離ノードと検証ツールの照合)は両経路で一致。追加Python回帰56件成功、実動0/2。[旧版4台のDAA 30,861](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30861.json)は一致、MAD2原期限超過で公開不可。Linux RC1は対象Rust回帰32件と追加8件成功、型検査中。

**2026-12-16 17:49 JST**　[旧版4台でDAA 30,851を再照合](docs/maintenance/testnet12-release-checks-1216.md#4台の再確認と初回登録の期限)。4台とも停止時保存の概算余力あり。MAD2初回登録の原期限超過で事前検査は終了1。採掘認可0/7、通常版RC1未配備。既存会期と台帳は保全。

**2026-12-16 17:42 JST**　[起動前の再確認と決済の観測期限](docs/devnet/seven-model-autonomy.md#起動前の先端移動と決済観測の期限)。30c7591e2 の対象257件、267fa3e73 の監査回帰717件成功。Mac 106253615 の隔離用4成果物と旧genesis再読を確認。新しい実走・公開配備は未実施。

**2026-12-16 17:31 JST**　[隔離版の決済観測](docs/devnet/seven-model-autonomy.md#決済観測の固定と停止時の照合)を追加。106253615 CLI の引数確認、f23a1d64a のMac回帰604件成功。新規会期は未開始、無人実証0/2。[通常版RC1](docs/maintenance/testnet12-release-checks-1216.md#最小構成での公開前判定)はLinuxのPython 143件再試験成功。Rust回帰・型検査、現行DB復元余力、実動の判定を継続。公開保留。

**2026-12-16 16:48 JST**　[単一系列の計時と受賞前後の観測](docs/devnet/seven-model-autonomy.md#単一系列の計時と受賞前後の観測)。81366208bで1モデル2 Jobの計時を早期終了から分離。4台の途中観測を追加。Python 217件成功、新規実動は0件。[公開条件と復旧容量](docs/maintenance/testnet12-release-checks-1216.md)。

**2026-12-16 16:43 JST　[Mac空きと単一モデル試験の位置付け](docs/devnet/seven-model-autonomy.md#単一モデルと同時負荷の判定)**　整理後の実空き31,569,899,520 B。旧1モデル2 Jobの見積もりを600,659,770 B上回る。新会期の署名・原資・起動審査は未実施。通常経路で1モデルの決済・無人後継を先に検証する。TX-09の複数モデル負荷と全6件同時試験の判定は個別管理。d0d1e63d6のMac回帰540件、Linux通常版の隔離DB移行成功を実動に加算しない。

**2026-12-16 16:12 JST　[オフライン実行と残件](docs/devnet/seven-model-autonomy.md)**　Rust 106253615は対象32＋5件、保存済み1.7B再実行1件、Python b59c82f98は212件を確認。DAA 30,804の選択hashを固定入力にしてBASEとSmolLM2 2件をSDKで実行。Qwen 8K・2Mは原本照合と短い整数比較、2Kは再生成診断、LlamaはGGUFまで。新会期の有償決済0/12、BASE実復旧未達。[検証記録](docs/evidence/palw/devnet-seven-1216/verification.json)。

**2026-12-16 15:47 JST　[6モデルの計時・BASE分離](docs/devnet/seven-model-autonomy.md)**　755b5410eまで、Python回帰168件成功。公開4台の選択DAA 30,804までの追加42ブロックは全てHeartbeatで、登録7件の採掘認可なし。BASE復旧は未実証。有償決済0/12、同時稼働、無人後継、障害分離は未達。通常版RC1にはこれらの差分を含めない。

**2026-12-16 15:14 JST　[7件の再照合](docs/devnet/seven-model-autonomy.md)**　既存CLIで3現物のclass IDとinventory rootが一致、公開の採掘認可は未確認のまま。決済読取99b0d03f2、再起動c884edd52、停止時監視81b67c3c1。Python回帰148件終了0。新規有償決済0/12、BASE復旧・実機並行運転未達。CLIの先行試験は1c498886cを固定し実行中。

**2026-12-16 15:01 JST　[7登録の検証](docs/devnet/seven-model-autonomy.md)**　BASE復旧未実証、有償0/6件・完了0/12周期。配布記録と現物一致3件。4台で各モデルの採択元と受賞を追跡する変更を統合。Python回帰139件成功。CLI単体試験は `1c498886c` を別checkoutに固定して実行中。後続の `142121c4b`・`cc6b97620`・`955f92456` はこの実行に含まれない。未承認の署名や搬送、Genesis作成なし。

**2026-12-16 14:46 JST　新しいDevnet目標**　[登録別実動記録](docs/devnet/seven-model-autonomy.md)。登録7件をすべて追跡。利用者指定でBASEは復旧専用として別判定し、非BASE6件はそれぞれ有償Job、4台G14 Final、自然受賞、報酬拘束と決済、後継Jobを無人で2周期以上、同時稼働で600秒周期を検証する。障害分離・IBD・再編・再起動・世代交代も対象。時限条件は以下の旧会期や通常版Fenceへ遡及しない。現状は0/6モデル実証。

**2026-12-16 12:42 JST　Testnet通常版の配備**　利用者の指示で選択DAA 30,735＋100＝30,835を切替目標に固定。ローカルタグ `testnet12-fence-30835-rc1`、ソース `d423c70c4`。[固定記録](docs/evidence/palw/testnet12-fence-30835-rc1/manifest.json)・[切替記録](docs/maintenance/testnet12-feedback-1216.md#daa-30835-の通常版切替)。公開有効化と4台配備は承認済み。今回に限りLinux同一候補回帰・4台起動条件・無人有償Claim連続2件の未達を明記して進める。検証合格への読み替えなし。旧profileと合意規則を維持。公開切替はまだ行っていない。以下は各時点の記録。

**2026-12-16　目標9の改定**　Devnet、Fence、Testnet公開前後の判定から実推論開始間隔の600秒上限と換算件数を外す。過去の会期記録には当時の判定を残す。間隔は同一Miner・同一bootの単調時計で測り、性能比較に使う。時間超過だけを理由とする再試行は不要。

同一の無人運転で新規有償Claimを連続2件以上追跡し、指定EXEC到達、Panel開始待ち・完全再実行、4台での同一G14 Final、自然受賞、報酬拘束、次Jobを確認する。元期限・合意・安全条件と公開後の24時間・7日間の連続観測は維持する。[受入条件](docs/rfc/0020-devnet-release-and-migration.md#連続するjobの推論開始と累積義務の公開前判定)・[長時間の検証手順](scripts/drills/testnet_rfc_qualification.md)

**2026-12-16　Testnet 12:18版の追跡**　公開 `2b67d21d6` の26件を継続追跡。6d1d321ccでオフライン521件成功。Macで31b1f4c99のMiner試験は容量保護でコンパイル中に停止。登録時の2入力再確認、モデル照会の時点分離、費用署名前の実template再確認を追加。75fe75833を含むa6b51e477でMacのCLI検査から直列に再開。同期中断試験の実機適用は未完。DAA 30717でMAD2未登録。1 sompi診断は実額での指定席充足を保証しない。Mac隔離用ソース `a1c82e84a` で認可再判定とCLI表示を検査。DAA 2120の保護台帳の隔離コピーを2回再起動し現行17件は一致。公開Original 2件は選択枝1,257ヘッダーの全親状態で通常Claim行を持たず、Courtで受領2件・Final 1件を確認。照会範囲の相違を記録し、当初の試験終了コード3を保存。空DBからのPruned・Archivalは別途未実証。[公開前の確認表](docs/maintenance/testnet12-release-checks-1216.md)・[検証記録](docs/maintenance/testnet12-feedback-1216.md)。Fence保留。

2026-12-16 JST　[公開監査26件と隔離候補の検証記録](docs/maintenance/testnet12-feedback-1216.md)。固定版573fed011は保全。別worktreeの候補4b6bd224dで停止・IBD・RPC・Walletの対象回帰を通過。合意46件、DAA2120の単独Archival起動・再開を通過。空DB同期・複数実機・配布SDKは未判定。隔離会期での実推論開始間隔は617.038304秒。Finalは2件中1件、自然受賞は0件。Fence・公開は保留。 [公開前の残件26件](docs/maintenance/testnet12-release-checks-1216.md)。

12月12日18:07 JST、公開4台の選択先端 DAA 28,701／Blue 118,581 で未成熟報酬68行、未払18,852,985,889,712 sompi、pending anchors 15、決済済みfrontier DAA 18,348 が一致した。旧版DB・候補・再起動・旧版復帰の照合に同じ会計読取を追加した。12月4日の停止DBにはその採取時点の値を使う。[公開会計の照合記録](docs/evidence/palw/testnet12-public-accounting-28701.json)

公開前Preflightの任意入力にモデル・役務別の600秒容量比較を接続し、公開720 DAAの計測値をリポジトリ向けJSONに保存した。変更 `fa16c7f4d` は運転候補 `beec6b7f0` の後続評価用差分。Preflight回帰23件・容量回帰5件が成功。比較用入力は元のgenesis・起動条件に介入しない。公開向け実測には同じモデルと仕事条件の実開始・選出・再実行・収録を照合する。[公開4相の計測](docs/evidence/palw/testnet12-public-capacity-27360-28080.json)・[モデル別比較の使い方](docs/devnet/testnet12-public-capacity-evidence.md)

公開4台の移行前基準は共通DAA 28,669で照合した。公開720 DAAの実選択枝1,440ブロックについて、ヘッダー時間差、非coinbase取引331件の両Mass、4相別の残余を計測済み。次に同じ選択親で実際のGC2案件の需要と収録位置を照合する。LinuxのTCP統計は自己所有loopbackで送受信各5 B・再送0 Bまで照合済み。[公開容量の集計](docs/devnet/testnet12-public-capacity-evidence.md)・[移行基準](docs/devnet/testnet12-linux-db-migration.md)

## 16:56 JST　旧Court回帰で隔離開始条件を満たさず

固定候補 `86908e665` の `fresh_public_bond_service_native_public_prefix_inherited_convicts_all_custodians` は通常役務の搬送と通報を実行した後に失敗。全回帰は続行中で、失敗理由と件数は終了ログで確定する。修正後の検証と容量検査を通すまで新genesis枠は未使用。[回帰ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/private-regression.log)

隔離会期で検証する固定版は `86908e665`。後続差分 `b7daab75d` に通常CLIの接続別TCP統計と、未解放義務を含む周期容量の集計を保存した。Macの自己所有loopbackで送受信各5 B、再送0 Bの記録を確認した。Linux実接続、Courtの実資料搬送、後続差分を含む最終統合ビルドは未検証。隔離会期の成果は起動票のバイナリに対応付ける。[固定した7ファイル](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/post-session-observability.json)

公開入力で測ったサイズのTB1とCourt 2件が同一位置に重なるとtransient Massが81,052不足する。公開入力193ブロックの再集計を保存し、期限内の複数位置への振り分けを通常の共有予約で検査する。経済容量には運転開始時点の既存拘束と解放時刻を加え、期間内ピークと終端残を分けて評価する。実測したClaim・受賞・拘束額は次会期の台帳と突き合わせる。[公開枠の計算](docs/devnet/testnet12-public-capacity-evidence.md)・[経済の観測先](docs/devnet/testnet12-cycle-dependencies.md)

## 連続運転の依存関係と検証順

先行Jobの資料配送と後続Jobの通常登録・推論を並行化し、停止後の配送再開を含めて固定版で確認する。続いて実選択枝の共有枠、役務ごとのCPU・RAM、資料保持・資金拘束の増減を同一時刻に採取する。 [状態遷移と依存](docs/devnet/testnet12-cycle-dependencies.md)・[モデル別実測](docs/devnet/testnet12-model-throughput.md)・[公開枠と累積義務](docs/devnet/testnet12-public-capacity-evidence.md)

管理GCは保持中と記帳済みのClaimをIDで重複排除して累積枠を数え、未完了記録だけを起動時に復元する。元の累積承認枠を使い切ると新規受付が止まる。署名済み世代の切替、稼働中に複数受付が集中する境界、元期限における実解放は実走で確認する。配送並行化と累積枠の修正は `57c0a6aaa` で統合し、現在の検証候補 `86908e665` に含まれる。固定候補のRust回帰・Mac通常版・Linux配布物の結果は個別に記録する。[固定候補の入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/linux/preflight.json)

追加の隔離8ノードは条件付きで1会期承認済み。ソースのビルド・回帰・容量確認後に独立genesisを生成する。最大2 Job、setup 3,000秒、全体7,200秒、新規ROLE V2発効DAA 41、8台ACK・47,500ms・100倍上限。実行枠は未使用。[承認された費目別上限](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/approval.json)

通常運転のPython側は `14cd9b1f423b314255ca804964344bb2982ab3c1` に固定。ROLE descriptorのdigestをPreflight・8台のNode・Miner/Panel/受賞確認に渡す接続を変更し、関連回帰44件（23＋21）が通過。全区間47,500msの時計はsetup 0.920実秒・引継ぎ後0.475実秒。時計のオフライン回帰12件が通過。実走開始は未実施。[固定スクリプトのSHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/drill-profile-source.json)・[接続回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/ordinary-drill-regression-final.log)

先行版 `d2aab30c4` のMac隔離Node・CLI・証拠ツールは1,610.637秒でビルド通過。既存manifestへの読み取り専用照合ではDAA 40が拒否され、41〜48でそれぞれ独立のparams/schedule IDを確認した。4台の解除証跡は次の隔離会期に属する。[隔離バイナリSHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/private-artifacts.json)・[発効境界の実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-exec-window-feasibility-01/native-fences.json)

2 Jobの隔離会期は、共有モデル・Miner/G14/providerの実コピーとGC退避4件の同時重畳を計上し、停止水位込みで30,969,239,750 Bを見積もった。旧coreへの依存が確認できた中間物652件を整理し、実空きは28,370,690,048 Bから31,665,938,432 Bに増加。再測定時31,584,333,824 B。実モデルの保持付き回帰を `/usr/bin/time -l` で計測し、メモリ予算と起動時の残量も再照合する。候補のRust・容量・承認・初期設定を照合する1回限りのコントローラを準備。genesis作成前の段階。[容量の根拠](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/control/capacity-bounds.md)・[整理記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/obsolete-transitive-result.json)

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

### 同じ会期の初期セットアップの照合

4観測者がDAA 48／Blue 98で同じ復旧を確認し、KEYの選択点はDAA 53・55・59・61。モデル資本201.65333013 BILIの予約をDAA 75で観測した。実効化の確認点はDAA 1452。[セットアップ照合票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/checkpoint.json)

次候補の600秒計測では、同じ予約IDに分岐変更前の推論があるとき、選択されたEXECのanchorとslotに合致する最初の開始を使う。異なる親の開始時刻が599秒、選択側の実間隔が600秒+1 nsの例を含む対象回帰5件が通過した。実走版の計測コードは起動時のまま。[計測実装](scripts/drills/paid_inference_timing.py)・[回帰](scripts/drills/tests/test_paid_inference_timing.py)

### 公開前に残る3項目の実行先

| 項目 | 現時点の成果 | 合格に必要な次の証跡 |
| --- | --- | --- |
| [ROLE解除V2](docs/devnet/testnet12-role-v2-verification.md) | 次候補の隔離Node・CLI・復旧レビューで同一の発効記述とSHAを指定できるようにした。旧8 BILIはDAA 2033〜2035の4台で照合済み | 固定ビルド、発効済み新規契約で期限前後の解除額と4台のroot、restart・IBD・reorg |
| [Court・共有枠・経済容量](docs/devnet/testnet12-public-capacity-evidence.md) | 公開・隔離の計測元と単位を整理。次候補の公開GC2検査CLIでcalendar幅・位置別上限・Minimalサービス間隔を出力する変更を追加 | CLIのビルドと実出力、同じ選択親での競合、実搬送と6時間保持のピーク、実受賞後の会計 |
| [Linux配布・公開DB移行](docs/devnet/testnet12-linux-db-migration.md) | IBM・host95の停止DB計1,912ファイルの名前とサイズが目録と一致。先行候補1c2向けLinuxビルドの入力を照合 | 最終ソース固定後に通常Node・CLIをビルドし、DBの各ファイル内容、移行・復旧、配布SHAを照合 |

運転版 `1c2f9459d` と通常ソースを直接比較し、新たな差分は8ファイル。ROLE設定・公開容量CLI・600秒計測を含む[差分スナップショット](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-public-capacity-review/379fe6bb817e7a1471b8c63fe58ddb5dd06469225d9721c70559322ee80c1a75/candidate.patch)は17,298 Bで、同固定版への `git apply --check` が通過。Rust型検査と固定版の一括ビルドは残る。

隔離CLIの再審査で、同じ発効指定を重ねると複数引数がまとまり、指定が無視され得る経路を確認した。前身profileとROLE記述のどちらも重複を引数解析で拒否するよう修正し、1組の受理と各重複の拒否を次の固定版の回帰に追加した。構文と[更新差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-public-capacity-review/2a4fb1a025bde43c33887de074b08f9d2bc2f4d2f898aecf7e49e6603042f056/candidate.patch)の適用を確認。Rust回帰の実行は一括検証時。

<!-- t12-fence-sync-72005980 -->
## 2026-12-12 12:27 JST　追加隔離 72005980 の記録

**公開判定は保留。** 別承認の隔離1回を `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で使用。旧台帳と旧8 BILIを保全し、独立した鍵・DB・テスト資金を使用した。8ノードと4観測者はMac Studio上で1人が管理する。初回・後継ともにJoint Readyを選択枝と署名要求で照合。初回の有償推論は1件完了し、Ticketは自然落選した。後継EXECでは同居ノードのheartbeatが指定Blueを先に使用し、最後の受取先手数料の署名前に安全停止。2回目の推論開始なし。Claim・完全再実行・G14 Final・自然受賞・報酬拘束は各0件。600秒間隔は未測定。4台一致のDAA 1818／Blue 3642で8台とも終了。今回の承認枠は使用済みで、再開・署名の使い回しは行わない。次の隔離1回に限り条件付きで別途承認済み。下記の条件が成立するまでは新genesisを作成しない。 [実走と停止の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/result.json)

新規ROLE解除V2を検証用 `de92771df828be922470233c14d0acbacf97d192` で固定し、同じ38ファイルの差分を作業ツリーに反映した。Rust対象483件中480件合格、失敗0件。手動容量計測3件は未実行。旧8 BILIは元の拘束を維持し、公開網の発効DAAは未設定。今回の隔離実走は従来版のためV2の現物検証には数えない。 後継EXECの競合対策を別の検証コピー `86d8a07a676158d26e92893e18ac40f4f1d125e9` で固定し、2ファイルを反映。関連12試験が通過。実ノードでの再検証は未実施。 後継のVSS通信後の待機を含む統合版 `1c2f9459d3fa435eb52ca5c002548467aa8bf708` の同じ43ファイルを元の作業ツリーで照合した。通常Mac版ノード・CLIはROLE版 `de92771df` でビルド済み。統合版は運転スクリプト663件、実装に関連する13件、隔離時計12件、保存済みのMetal 3件が通過した。新genesisでの追加1回はビルド、回帰、実モデルの短縮確認が前提。現時点で未使用。 [検証範囲](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/scope.json)

[初回復旧と321件の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/checkpoint.json)・[実走の段階記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-fence-sync-01/runtime-eight-1797038263820667000/stages.ndjson)

- 起動前の39試験が通過。DAA 9のブロック伝播は3台で20.857〜21.006秒。120秒の再同期待ちで通過し、DAA 40で起動時の4台と再照合した。DAA 51／Blue 104で復旧取引・割当・commitmentが4台一致。復旧手数料554,025 sompi。初期KEYの4台確認はDAA 67、70、73、77。
- 321件の署名記録と送信結果の取引ID、送信額、確定記録の手数料を照合。配賦410.615 BILI、分割手数料0.8025 BILI、計411.4175 BILIで上限412.22 BILI以内。DAA 103でモデル資本201.65333013 BILIの予約を確認。初期設定の作業時間は資本実効待ち開始まで1180.597秒。初期設定上限3,000秒、実効待ちも含む全体上限7,200秒。設定済みの無人切替でHolderサービスを8台に接続した。
- 経過時間は実時計、チェーンは隔離用の加速時計。推論間隔は同一bootの実推論開始2件から測る。EXEC締切の間隔や単体試験を代用しない。外部入金、旧資金の転用、公開有効化、VPSへの配備、QF1解除はいずれも行わない。

### 初回と後継の実測

- 実効化はDAA 1452。開始許可後に通常worker 11本を自動起動。初期設定は有償運転への移行まで1,225.576秒、資本実効待ちは3,226.192秒、閉鎖までの経過は5,382.985秒。初回復旧後の手動操作なし。停止時の4台の選択点とcommitmentは再照合済み。8台の終了コードはすべて0、管理プロセスは異常を検出して1で終了。DAA 2034の役務終了境界に未到達。部分照合でClaim候補なし。未決責任、資料保全、拘束残高の完全な終了確認はできていない。新旧DB、元の鍵、署名journal、資料を保持する。
- [4台の選択履歴・VSSの席別照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/vss-live.json) はBlue 2630〜3610の981ブロック。初回PANELの2698を含む。初回EXEC・PANEL・ROLEは各交換60/60、選択受理16件ずつ。初回Joint Readyは2924。後継KEY 4席は3208〜3211、HCR 3214、権限移行3266。後継PANELは3330までに交換57/60、行12・交差45、Ready受理13件。ディーラー順に3・4・4・2席で3列が適格。後継EXECは60/60で16件受理。後継のJoint Ready搬送4件のうちMiner登録の準備元と一致したのは3605。後継ROLE 60/60、Ready窓は停止後。席別の時刻・余裕と制限付き警告を記録し、正確な再試行回数は未計測。
- 初回はBlue 2962／DAA 1478、証明2976。Job `ba13f31c…` の有償推論は11:32:54.724〜11:35:14.533 JSTで、同一ホストの単調時計差139.808633秒。Ticket `e7c590b1…` は元target以上。Originalは送信なし。PANEL締切3010の採掘ログまで約36.521秒しかなく、5本の監視workerが3011で未受付終了を記録。当選時でも同じ所要時間では間に合わない。固定入力再生・実当選・公開時計の判定を分ける。
- 後継は親 `00f28686…` の出現から785 msで同じノードのheartbeat `1af01c12…` がBlue 3642を占有。Miner登録と受取先3件、手数料0番と2番の署名は保存済み。1番の手数料は署名直前の親不一致で拒否。登録グループの封印・送信なし。元期限、署名束縛、親照合を維持する。初回と後継の指定Blueの採掘ログ差895.104秒、初回推論から後継位置まで870.114秒。いずれも開始間隔の合格証跡には使えない。
- 実走の8台合計RSSは標本最大6,819,512,320 B、空き最小26,368,086,016 B。Metalの完了3区間は12.03〜12.89 MH/s、先頭当選nonceはすべて上位半分。初回EXEC〜Blue 3610の同一DAAの隣接324組中322組はヘッダ時刻差235〜245秒、中央値239.650秒。隔離時計の指示間隔と実効進行を区別する。PoW、合意と元日程は変更していない。

### 後継EXECの競合修正と次の判定

- [反映差分とSHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/wait-applied.json)・[関連12試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/guards5/execute.log)。`kaspad/src/palw_heartbeat_miner.rs` と `kaspad/src/palw_heartbeat_miner/exec_close_wait.rs`。隔離時計有効時のpaid Devnetで、通常の空テンプレートかつ同じ選択親・全親で準備済みのEXEC指定Blueに限り、ローカルの空heartbeatの探索を1回だけ最大4秒待つ。初回の親からグループ包含までの計測3.559秒に基づく。適格な非空テンプレート・親変更・終了通知で早期復帰し、再構築する。公開網、他ノード、親変化時の拒否、送信排他、署名前照合、難易度、合意期限を維持。外部競合、遅延による不成立は残る。
- 次回は時間不足を見逃さない。通常ノード・CLIのビルド、実モデルと資料の固定入力再生、署名・包含、G14再実行、後継VSSと推論開始の全時間を評価する。今回の初回推論が受付残時間を超えたため、開発・試験profileで `misaka-palw-tir-exec` のみ最適化レベル3を検証する。検証規則、参照TIR、算術検査は維持。次回の新規費目上限や公開発効日は変更していない。

### ROLEの検証範囲

- [変更38ファイルとハッシュ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/promoted.json)・[差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/test4-candidate.patch)・[試験結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/test4/evidence/result.json)。検証用の独立コピーを使用。利用者の元ブランチとindexは変更なし。差分のSHA-256は `28a662b26e3fb455efbe9f8025ac70490c8ae4ca8853486bead7618a78618173`。
- RFC・ADR 0006と0012に沿い、受理時の版情報に割当あたり207 Bを予約。元の期限、席ごとの係争、未履行の役務、実回収と残額を照合し、1遷移最大4席を解除する。旧契約、他の役務と旧履歴のrootを維持する。旧契約には当時の確定手順を使う。
- 新規境界8件、公開・既存互換34件、共通役務41件、公開条件48件、履歴等349件。最初の試験で分かった初回予約前の原資行の有無、隔離用容量と公開設定の排他、FastFinal600の発効点、没収設定を検査するための成熟条件を試験入力に反映。発効前後の混在、回収済み元本の保全、繰り返し適用、undo/redo、Borsh状態復元とroot照合を確認。テストバイナリSHA-256は `6076d9dcd29263ca47cf6b9eb54aac927784f17b4accce5e64e54df3ab2e38f9`。
- 新版の実4台の確定・再起動・IBDは未実証。係争のため除外された席以外で、元の期限列の先頭4席すべてに未決の供給責任が残ると、後続席の処理はその解消まで遅れ得る。通常のLinux配布物作成と公開は未実施。

### 次の隔離実走の準備

- [通常Mac版のビルド](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/ordinary4b/verified.json) でnodeとCLIの埋込commitとSHA-256を照合。最初のビルド中に空き容量の監視で停止した。未完了のリンク出力を圧縮して復元ダイジェストを確認。休止中のRust試験実行ファイルとCargoキャッシュをAPFSで透過圧縮し、前後の内容・属性を照合した。再ビルド成功。最新の統合版での通常ノード、Linux配布物の合格は別途必要。
- [変更43ファイルの照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/pace-applied.json)・[13試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/guards6/execute.log)・[運転用の試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/checks6/checks.json)。13件は先の12件を含む。新規に完了した隔離VSS通信の処理時間を500 msの待機枠へ算入し、25 ms以上休む。失敗・重複・無通信時の待機は維持。隔離ビルドは既存の推論用TIR、ML-DSAとそのSHA3の最適化を検証。元の検証手順と依存版を維持する。
- [時計の差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/staged62/clock.patch)・[12試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/staged62/tests.log) は単一周期での9件を含む。前回の開始審査には約42秒を要した。隔離上限100倍、1回最大62,000 ms、全8台の応答とプロセス同一性を条件に固定する。更新判定の間隔は開始前1.2秒、承認済みの有償運転マーカーと8台のPID・manifest・genesisを照合後は一律0.62秒とする。途中のJob・当落・進行による調整なし。総時間、期限、時計の上限、難易度は維持。実際の推論開始間隔は有償推論の同一bootの単調時計で測る。

<!-- /t12-fence-sync-72005980 -->

<!-- t12-c320-role-v2 -->
## 2026-12-12 09:26 JST　隔離実走 c320e23a の停止と新規ROLE解除の採択

**公開判定は保留。** 固定版 `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で承認済み新genesis 1回を使用した。隔離8ノードの起動時は4観測者の選択点が一致した。DAA 9／Blue 19で接続を再確立する間に、4台一致を待つ20秒の制限に達した。観測3台へのブロック伝播は採掘側の記録から21.461〜21.540秒後。最終的な4台一致は未確認。273.302秒で8台とも終了し、初回復旧の署名、初期配賦、推論開始、Claimは各0件。600秒間隔は未測定。旧台帳・鍵・journalを保全した。停止時の債務の全件照合は未完了。[停止記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/holder-priority-control-01/result.json)

初回のDAA 40以上103未満に進むための署名前の読み取りに限り、同じ4台の再同期を1観測あたり120秒まで再試行する。初回境界の保存前に起動時との識別情報も再照合する。署名後の挙動、他の20秒制限、元の契約期限、初期設定3,000秒・全体7,200秒は維持。追加10試験に合格。停止したランは再開しない。次の新genesisは別途承認が必要。[観測修正の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/holder-priority-control-01/recovery-wait/validated.json)・[追加試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/observer.log)

新規ROLE限定の解除案を採択。初回・後継の受理時に発効境界で版を決める。新規分は専用期限索引に登録し、元の期限が過ぎ未決責任がない場合に限り、1遷移で最大4席の残額を一度だけ解除する。旧契約と旧8 BILIの拘束を維持し、公開DAAは設定しない。通常公開候補でも同じ確定処理を通るため、適用契約での解除と履歴互換の実証を要する。[4台の履歴照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-release-review-7d6dfb8b1-01/README.ja.md)

| 受入項目 | 通常処理と保存する証跡 | 状況 |
| --- | --- | --- |
| 新旧切替 | 共通復旧・後継の通常受付、元のgenesis・params・schedule、受理DAA、版行と4席の責任lot | 適用境界を実装中。公開発効は未設定 |
| 確定と履歴 | 事前検査・選択順序の再生・空ブロック、元期限と係争、控除後の残額、undo/redoと保存復元、親子root | 旧履歴で原因確認。新しい固定版で検査する |
| 隔離2 Job | 4台同一枝、資本実効化、通常Preflight、PANEL・Joint Ready、実推論時刻、完全再実行、G14 Final、自然受賞と次Job | 初回署名前に停止。新規Claim 0件 |
| 配布 | 同一版の通常node、CLI、Linux成果物と起動設定、4台での履歴互換と再起動・IBD | 公開前の3条件が未達。配備・有効化・QF1変更なし |

<!-- /t12-c320-role-v2 -->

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

## 2026-12-12 08:04 JST　手数料署名の前後を分けた再試行条件

実走版の MAD2 委員担保の照合は手数料署名後にRPCを読み直していた。停止点と復旧後の手数料取引の対応は [実行結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/two-job-result.json) の証跡を参照。委員4席の同意は再署名なし。保存前に失敗した手数料署名は同じ条件で1回再構成した。元のメモリ上の署名バイトとの直接比較はできない。

次の隔離候補では paid_submission の fund_mad2_service_bonds と fund_mad2_enrollment の選択点・担保照会を手数料署名前に行い、その金額で実際の署名済みパケットを検証する。元の署名後の先端確認と送信時に独立に担保を読み直す入口を維持する。ジャーナルに未解決の署名、出力ファイル、認識不能な障害があれば自動再試行しない。正常・期限移動・不足・署名後を含む全16条件と、初回2 Jobの起動前検査、後継の期限別経路とCPU・Metalの区分を統合回帰で確認する。実機の新規実走とは判定を分ける。

## 2026-12-12　未達の2 Jobと追加の検査範囲

旧版 `ead948754250f05a70be3263909ca36e5263e1a1` の同一台帳では新規2件の成立余地はない。失効済みの窓、署名journal、DB、責任拘束、資金をそのまま保全。台帳条件・仕事量・時計設定・責任期間を変更しない。成功条件は同じランで2件それぞれの実開始とClaim受付を結びつけ、同じClaimの完全再実行、G14 Final、自然受賞、拘束を4観測者で確認すること。実開始時刻の差600秒以内と次Jobへの無人移行を実測する。単一管理者での機能試験であり独立運用者の検証は別途必要。

| 判明した課題 | 入口と保全する条件 | 次の検査 |
|---|---|---|
| 初回のPANEL必須位相欠落 | ローカルのproducer・heartbeat競合を避け、4台の履歴を照合。既存の投票・期限・再編成判定を維持 | 旧履歴のBlue 2698欠落を起動前に拒否。異なる選択親の候補を破棄 |
| 後継の非公開VSS交換が期限切れ | holderのsuccessor_exchangeが最早期限と配布の依存関係を見て宛先を巡回。既存の暗号化ファイルと再開条件を維持 | 最早期限、同目的内の再試行、後続用途への公平性、期限経過、完了済み経路を回帰。実機で3用途のReadyとJoint Readyを確認 |
| 実際のブロック進行が遅い | 通常PoWのCPUとMetalの探索域を確認し、同じ候補での重複を削減。検証、難易度、承認上限を維持 | 探索範囲の端点、候補更新、検証一致、同じ入力のオフライン計測。効果は実走で別途確認 |
| 期限後も残るROLE拘束 | 事前判定と選択枝確定時の処理を区別 | 旧台帳のrootを書き換えない。新規適用境界と再生互換性を確定するまで未解決 |

候補の検査はローカル限定。追加の独立genesisを用いる実走は新しい承認枠に限定する。

## 2026-12-12 07:50 JST　bb5862d1 で発生した選択枝の欠落と隔離候補の検査計画

元の実行版 `ead948754250f05a70be3263909ca36e5263e1a1`。初回EXECのBlue 2962と後継のDAA 1822を通過し、登録0件。4台で [Blue 2699の親](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/blue-2699-merge.json) と [Readyの照合結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/exec-ready-authentication.json) を保存した。新候補は隔離専用。旧署名・旧台帳・合意・期限・抽選条件は不変。既存の稼働版への差替えは行わない。

| 合格条件 | 通常入口と担当 | 保存と復元後の観測 | 検査 |
|---|---|---|---|
| 同一ノードのheartbeatとfloorの並行送信を防ぐ | daemon → palw_heartbeat_miner / palw_producer の署名前と送信前 | 保持するのは送信区間だけの排他。再起動時は新規作成し選択親と全直接親を照合 | 同じ親の競合、キャンセル、別ノード、実際の選択枝を確認 |
| 経過済みの必須VSS位相を全て確認する | testnet12_lifecycle_preflight → 4観測者 | 同一assignment・generation、EXEC / PANEL の履歴と各hashを復元 | 既存DAA 1466の履歴で欠落を拒否し、正例・不一致・未来の境界を回帰 |
| 有償Minerが元期限で停止する | CLI paid_submission → 同一assignmentの登録journal、初回復旧または後継契約参照 | 既存登録の復元を優先。Joint ReadyなしでBlue・DAAのどちらかが閉じたら選択先を再照会し、後続へ自動代替しない | ADR-0006、0014とTB1の受付境界に沿い、前・一致・経過を検査 |
| 2 Claimと実開始間隔 | 通常worker → 完全再実行、G14、自然受賞、拘束を同一Claimごとに4台照合 | workerの実開始時刻2件と台帳受領証、支出元、拘束、次Jobを突合 | 実時計差600秒以内。未成立の場合は欠測。追加genesisには別の実行枠が必要 |

修正7ファイルのみを隔離コピーで固定し、build.rsの照合、locked offlineのprivateノード・CLI・evidenceビルド、CLIとdrillsの回帰をまとめて行う。既定の実空き下限は24,719,239,750バイト。既存のROLE責任拘束の期限後の残存は別途記録し、過去rootを変更する解放処理を加えない。

## 2026-12-12 06:25 JST　隔離実走 bb5862d1 の初期設定と復旧条件

[追加の隔離1回の承認記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/review/decision.json) に基づき、固定ソース `ead948754250f05a70be3263909ca36e5263e1a1` を独立したDB・鍵・テスト資金で起動した。[元の開始票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/one-shot-start.json) は06:06:36 JST、上限は08:06:36 JST。setup上限3,000秒、合計7,200秒。元の2 Jobと費目上限を維持。既存ランへの書込み、別genesisの追加、公開操作は対象外。

[初期設定の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/review/initial-stop-and-continuity.json) でDAA 53の復旧と58、61、65、68の初期KEYを確認した。委員同意4件を保存後、DAA 71の署名時点と担保照会の一致を確認できず停止。4台の保存点はDAA 72、Blue 145。全8台が正常終了した。分割43件のうち確認ファイルは39件。未確認4件の扱いは4台照合で確定する。委員同意を運ぶ取引は手数料署名後、保存・送信より前に失敗した。初期KEYと同意署名は保全し、手数料取引は元の署名対象と決定性、未使用入力、未送信・競合なしを確認できた場合に限って同一内容を再構成する。

[固定候補の検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/all-fixed-verification.json) に加え、監督・初期設定の回帰29件を確認した。起動前の88入力は [固定一覧](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/runtime-eight-1797023196868736000/immutable-inputs.json) に保存。

2026-12-10以降の公開候補は、同一の候補・profileで通常ROLEから支出可能残高の再投入、世代交代、障害復旧までをつなぐ。実装・回帰・計測準備は並行し、同じ署名journal・資産・選択枝への書込みは通常の所有者と排他を維持する。Macの完了判定とTestnetの実証結果を個別に記録する。[試験profile・必要な証跡・段階別判定](docs/devnet/palw-testnet-spec-audit.md#mac-testnet-qualification)

## 12月11日 通常600秒周期と自然当選率の観測範囲

旧隔離4台の保存資料を現行集計器で再計算した。600.009992084秒、各台60回、計240件の記録はすべてAPI状態の観測だった。同一run・ROLE・leaseの実開始2回を特定できず、開始間隔、推論時間、自然当選率は未実証。Blue 5706の完全な有効lease一覧は空で、過去の実開始との対応づけには使えない。照合は `mac-candidate-verification-bBMwdB1P/worker-cadence-IW2cuv/audit.json`（SHA-256 `a59633e2b129d7f612da0649ddbfe366bcc5b45176f92582e62c391ace543c1b`）。

Testnetの無人運転判定で、4台の収集開始がworker計測より1秒遅れても24時間の重なりがあれば合格するケースを再現した。固定版 `8724ac0c6` は当選率を計算するworker窓全体を4台の観測で覆うことを検査する。開始側と終了側の欠落を個別に拒否し、既存の全窓正例も通過。Mac回帰は483件成功・スキップ0件。Testnetでの24時間・7日間の実運転は持ち越し。

## 12月11日 04:46 JST 元4台の停止と保存DBの照合

元ノード4台はSIGTERMでRPCを終了し、全DBのopen ownerが0件であることを確認した。シグナルの送信元は不明。各停止DBからRocksDBと識別markerだけを個別に複製し、固定候補 `24291b0b3` のRPCでBlue 5706を読み出した。コピー4個のpost-state rootは `fd6297a506d3a85e1db10c2b7eeb256d747be2dab404ba8e48dc625321740ef1d993b3ee220564cc2e4e51ccabc1f7930c4f2f1d55332d4ab04c4e98da7e7542` で一致。Court 309行、owner0の受理1回、active担保と2 UTXOも一致した。これは元実行版a614がライブで返さなかった値を、実データ4組から候補版で読み出した結果である。Blue 5706自身のヘッダーが確約する親のbond集合にはowner0は未収載。元台帳への後続ブロック送信は未実行。

全コピーの終了後、元DBファイルのdigestを再照合した。readbackの結果は `four-original-5706-readback-j914z07b/result.json`（SHA-256 `c99912197794bfadb87130b434a28f21f20449a4ce688d6075c0541b7a28fc25`）、停止の観測は `original-four-stop-vp7y7pkp/observed.json`。元台帳の再起動手順の実空き下限24,719,239,750バイトに対し、今回の隔離読取中の最低値は20,913,303,552バイト。

固定版 `29df88e8d` のMac回帰は483件成功、スキップ0。G15/TB1初回復旧では、元3席に保存された承認本文と分離署名の全6件を選択取引に照合した。元round自体の失敗終端および後続の再編成を通じた復旧の一回性は未実証。証跡 `g15-tb1-journals-d5Sm0JBW/observation.json`（SHA-256 `5aa8b4dfd325ed44d53857d41b12d6272044381f1b244f439aa4eb9f4cb1d883`）。

## 12月11日 有償履歴の初回同期・分岐切替と通常売買の収支

固定ノード `24291b0b3` の空のPruned・Archivalで、隔離seedからBlue 5706まで通常IBDを実行した。各6回の自動再試行を経てPrunedは43.97秒、Archivalは42.96秒で完了した。切断・単独再起動後も登録の受理1件、2 UTXO、Court 309行、状態root、決済frontierがseedと一致した。safeFrontierDaaは0、settledはfalse。別の分岐試験では原Blue 5567の受理で代替5566が外れ、原5566と5567が選択された。両モードが141ブロックを受理し、再起動後も選択枝の226取引に重複はなく、未決OriginalのCourt期限167723と責任期限170725が一致した。元4台への接続、新規採掘、署名は0。これらの履歴は公開Minimal発効前の隔離契約に属する。

初回の容量停止と再起動用ポート競合の記録を保存した。完了済みビルドのRust中間ライブラリ34件をAPFS圧縮し、再読取りで全件のSHA-256が一致した。これらの割当量は計1,570,897,920バイト減少した。再試験の最低実空きは22,149,087,232バイトだった。

`38c11a82c` のMac回帰481件が合格。経済循環のTestnet判定は元の認証と後続Workの個別受付、重みの和、EXEC基点の数を照合する。旧隔離の通常売買では2件の手数料と実受取額を反映した収支が−703,989 sompi。公開条件での利益上限と必要Burn率は未確定。

| 証跡（mac-candidate-verification-bBMwdB1P内） | result.jsonのSHA-256 |
|---|---|
| native-ibd-5706-o4ihpvat | f63203e4b595e882b426d5812376d0e081bde0f8c454f76e33f8479705ee8541 |
| paid-sibling-reorg-jrijxyx8 | 0ab44285fd841dd8bb9228b5dd45aa83c042d6b792f3073dc4d2e1a2e91cffee |
| g14-integer-cashflow-8NVqXGU3 | 533edde4c206995c545353a841c6aced058ffffcfdad3e516eab5af906adb0e1 |
| mac-fixed-38c11a82c | 21c20d9e9afa11db19a3eda3d19708a54fa808ec21421db4a050745fdfb8af9d |

## 12月11日 固定版の検証結果

`24291b0b3` の通常・隔離ノードをビルドし、実行ファイルのfull commitとSHA-256を照合した。heartbeatのRust回帰は通常15/15、隔離22/22。元台帳と同じ旧版での固定ブロック受理までを下記に記録する。`ab96b1e4c` の公開Minimal移行回帰は14/14、Mac自動回帰は479/479で、いずれも終了コード0。対象テストの実測範囲は[仕様・試験対応表](docs/devnet/palw-testnet-spec-audit.md)に記録した。ローカル証跡は `native-coinbase-only-nc2ziks0/completed.json`、`native-public-transition-z44_4_hi/completed.json`、`mac-fixed-ab96b1e4c/result.json`。

## 12月11日 元のBlue 5706までの再生と、隔離コピーでのowner0登録後の状態照合

Macの隔離ノード `24291b0b3e742bd18b65e7cd261ec2c68efd397b`（SHA-256 `febc7f1d10cc44fa473f854e32f3729640d339b82b635c6dce436774bfb24381`）で4台の既確定履歴141ブロック・223取引をBlue 5565から再生した。再起動後も全141ブロックの本体、Blue 5704からの受理履歴、owner0の2 UTXOと担保が元の4台の記録に一致した。履歴RPCの最初の分割継続を既存の有界再読取器で完走した。

再生済みBlue 5706の別コピー2台で通常PoWによる同一の後続Blue 5707を選択した。子の本体はcoinbase 1件で、親から確定した資金取引も0件。子が確約する親の状態rootと、owner0のactive担保58,682,185,848,000 sompiが2台で一致した。時計は元4台のRPCで観測した最小時刻から1倍速で動き、起動後の時刻指示は0回。元4台はこの実験に参加していない。元の有償Claimの決済と元台帳での次ブロックは未確認。

元4台と同一の旧版 `a614342e3` でもBlue 5706の停止コピーを開き、隔離2台で既採掘の同一ブロックだけを通常RPCに1回提出した。Blue 5707で受理され、担保・2 UTXO・親状態の確約が候補と一致した。再署名、追加採掘、元ネットワークへの通信は各0件。検証結果は `backward-a614-5707-_doi8cll/result.json`（SHA-256 `29a0eed3bc13b20b3c518f4ebf4057479679d8eb5bef63b10bbf2bdd7010a3fc`）、固定ブロックのsubmitBlockリクエストは同じフォルダの `submit-block-5707.json`（SHA-256 `4cee9413086ca76d3b2c0d4fbe2138a3ad07a2eddc2c6d353de17baa09e1b78b`）に保存した。

別のBlue 5565コピーでも子の本体はcoinbaseのみだったが、その子で親の既存通常取引3件（合計手数料1,529,661 sompi）が確定した。元4台の当時の実子と受理列が一致する。追加支出の確認では、子の取引本体と、親から子で選択受理された取引の両方を検査する。

ローカル証跡ディレクトリは `mac-candidate-verification-bBMwdB1P`。再生は `historical-replay-pfvz8ntl/result.json`（SHA-256 `b57a6ee7a564bfc9bba59cece2ad6dbf5e5d41527652a5ac9d24f7c22e7dd67e`）、隔離子は `5706-child-loopback-36q9u87u/result.json`（`d7ee8f9f95286a443be8e211df0ab7450a40c4c058e2232778e022cc79a68210`）、親取引の再照合は `coinbase-only-readback-d50bnrfm/result.json`（`0e26837d9d3fa70e21f9fdbd7ecc05d49c7e238e64701b952945de1d9b589711`）に保存した。

## 12月11日 公開Minimalの前任・境界・会計の固定回帰

PM01–04では、合成の公開P2 V2前任を使い、descriptorの各ID、cycle・I17の欠落と不一致、親の4座標、跨ぎのDAA上限、旧creditの保留・消費済み履歴を個別に検査する。PM05では同一の親と発効子に旧Original、元の予約とsource feeを置き、別bondの新Job予約を通す。元期限の解放、予算への一回の計上、再適用時のroot・journalを照合する。実UTXOへの支払い、新Jobの署名・lease受付、実網前任での移行には別の証跡を要する。

## 12月11日 隔離devnetの後続1ブロックの試験条件

元の登録取引を再送せず、次のブロックで登録後の状態を照合するため、隔離ノードの通常heartbeat workerに、指定した親とvirtual DAAでcoinbaseだけを許すローカルpermitを追加する。通常のslot・nonce・合意検査を通し、提出前に親・DAA・permitと完成したブロック本体を再照合する。旧ノードは新書式のpermitを拒否する。

固定版で通常・隔離ノードをビルドし、書式互換、追加取引・余分な親・EVM操作の拒否を検査する。停止済み台帳の独立コピーで後続ブロックとpeer伝播を観測し、親、取引本体、提出journal、両peerの選択枝を照合する。元4台の登録後state root、残りの登録、元Claimの決済はそれぞれ実台帳の証跡を要する。

## 12月9日 最新：bc45の第5世代PREPAREDまで実行、通常CLIの市場期限検査で署名前停止

現稼働候補は `bc45dc21e16bc110792a96fb3c28e9d124d7dcfa`。Remote Desktopから既存の隔離4台を操作し、第5世代のKEY06・通常4 Bond・用途別資金・VSSを進めた。**新規Claim、Final、受賞、決済は未成立。** 現在はblue **5,564**／DAA **2,781**の同一状態で保持している。

| 工程 | 今回の実測 |
|---|---|
| Rust回帰 | 全9対象 **1,239合格・失敗0・9 ignored**。型検査とPython595件も合格。 |
| 候補導入 | bc45の固定node/CLIを隔離4台へ導入し、同一状態復元と実稼働digestを照合。 |
| Gen5 KEY06・引継ぎ | 4 KEY06、HCR、CHOを実受理。KEY06手数料は承認済み合計2,631,848 sompi。 |
| 通常4 Bond | 全件active、担保計14,225,984,448,000 sompi、登録料計1,679,748 sompi。新規lock/exposure/slashは0。 |
| Claim用資金 | 9件配置・2件分割を実選択。現在31 UTXO／44,999,000,000 sompiが未使用で4台一致。 |
| VSS／PREPARED | 実PREPAREDはblue5,563／DAA2,781。その通常子5,564でPREPAREDのstateをheader認証。 |
| Owner契約 | native事前検査が下記の期限矛盾を拒否。署名opening／owner署名journal／Claimは未生成。元nonce・未署名grantを保持。 |
| IBM/Linux bc45 | 通常native build、正規T12履歴再生、cold再起動、旧DAA24,338保存点への復旧の完了証跡をrootでも照合。Gen5の新規決済実証とは別。 |
| 公開testnet-12／Fence | 保留を継続。 |

実際の拒否は `paid quote deadline 171745 must cover the MOE3 market clock floor 174624`。採用済みCourtが許すOriginal expiryは171,624〜171,681、quoteは171,745固定。一方、現CLIがPostFinalにも適用する従来market floorは最低174,624で、2,879 DAA不足する。許される全58期限に解がなく、待機、nonce再作成、署名期限の変更では解消しない。通常CLIのprospective quote検査を、native PostFinalの保管・責任・受賞条件と一致させる2ファイル修正を完成し、独立レビュー後に既存worktreeへ適用した。新規Rust回帰はCLI8件＋core1件を準備済みで、**修正版のコンパイル・Rust試験・実運転は未実施**。稼働node/CLIの実SHAは元build receiptと一致することを再照合した。一方、`source-bc45dc21e16b` のworking treeでは元manifestとの差55件を検出した（欠落0、検査時11,524一致）。この保存パスを正本として再ビルドしない。Git内のbc45 tree `4d95e7ace3f0ab95dd4d74771aaa63a278150910` から [元ソースarchive](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/postfinal-quote-preflight-bc45-proposal-v3-20261209/bc45-exact-git-tree.tar) を作成し、[全11,579入力が元manifestと完全一致することを検証](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/postfinal-quote-preflight-bc45-proposal-v3-20261209/bc45-exact-git-tree-verified.json)した。archive SHA256は `883bd7410a02452f16e14a53c238607657f8c0abffd62ed3731d8e3a96a5e511`。元のworking treeへ戻す操作は行わず、今回依存するnative処理・規範のレビューも元Git blobへ基準を置き直した。次候補は `bc45dc21e16bc110792a96fb3c28e9d124d7dcfa` に対する [v3差分](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/postfinal-quote-preflight-bc45-proposal-v3-20261209/proposed.patch)（SHA256 `bb110036950b4ba2946cc8f510a484aee26a2ef73b4777742a1243609756fa2c`）だけを対象とする。11,579入力の [次候補manifest](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/postfinal-quote-preflight-bc45-proposal-v3-20261209/expected-inputs-bc45-plus-v3.json) は2ファイル置換のみ。並行作業中の公開profile等のmain差分を候補へ混入させない。

`AGENTS.md` の「testnet-12 有償Claim・G14・Final Goalの実行規則（2026-12-02）」に従い、この新規差分のnativeビルド明示許可を待つ。bc45の既許可ビルドを再承認対象にはしない。対象は新差分のsource固定、Macの必要な型検査・既存9対象回帰＋新規9ケース、同じfixed sourceの隔離node/CLIビルド。完了後はsource/embedded full commit/CLI・node SHA/運用pinを照合し、保持中PREPAREDと同じunsigned grant・nonceから通常経路を再開する。新source commit作成・公開操作・新しい追加Bondはまだ行っていない。

20:17:55 JSTの追加read-only照合でも、4台は同じblue5,564／DAA2,781、mempool 0、miner／pacer／通常Claimサービスなし、確認前後の先端不変だった。[最新4台保持照合](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/owner-opening-attempts/market-clock-incompatibility/short-fleet-handoff-20261209T111755Z.json)。元ソースarchive作成後20:25 JSTの空きは26,783,973,376 bytes。保持先端は `ed0012c64a40425f27a3204509bbfeceb33d5bffc5b5f22dd260bba90fe0fbc9bf06612e022755f29d64c0f625e29bd4e289941e4c7e7256e82e71eabeeaca7b`。[保持状態の全4台照合](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/owner-opening-attempts/market-clock-incompatibility/held-state-20261209T105544Z.json) ／ [4 Bond最終認証](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/ordinary-bonds/treasury-final.json) ／ [GC2専用資金](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/ordinary-gc2/run/dedicated-funds.json)

今回の差分と再開準備の正本: [設計と根本原因](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/postfinal-quote-preflight-bc45-proposal-v3-20261209/DESIGN.ja.md) ／ [build・回帰・再開手順](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/postfinal-quote-preflight-bc45-proposal-v3-20261209/BUILD_AND_RESTART_PLAN.ja.md) ／ [mainへの保全適用](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/postfinal-quote-preflight-bc45-proposal-v3-20261209/root-application-20261209T111632Z/applied.json) ／ [元Git blobによる期限・受付の独立再検証](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/owner-opening-attempts/market-clock-incompatibility/proposal-canonical-20261209T112543Z-review.ja.md) ／ [規範・支払い・容量予約の独立再レビュー](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/owner-opening-attempts/market-clock-incompatibility/independent-postfinal-canonical-addendum-20261209T112805Z.json)。正本への再帰属後も追加修正指摘0。新規Rust9件は未実行。通常Final・受賞は後続のGC2完了を待つ一律条件にはせず、実workerを並行させて各receiptを判定する。経済決済には別にGC2と正規の後続確認Workが必要で、今回の静的合格を決済成功とは扱わない。

以下の古い時点の記録は履歴として保全する。

## 12月9日　隔離R12の4台発効・通常TB1予約の実測

新規CourtとGate Cが共有するマーカーの位相・旧予約・元の期限を相互照合するR12を隔離4台に配備した。発効境界DAA 1,974の前後を正規ブロックで追跡し、blue 3,951／DAA 1,975で4台の同期・選択ブロック・PALW・UTXOが一致した。確認仕事量6・深度2、1ブロック1マーカー、旧契約とBondを維持。冷間バックアップと旧署名ジャーナル1,234件を照合した。[検証記録](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-operations/R12_ISOLATED_VALIDATION.ja.md) ／ [正規境界・会計](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-operations/prospective-boundary.json)

第3世代の通常TB1はリリースと証明を同じ期間に予約する。最小SmolLM2のCourt一時Mass 219,472、通常処理100,000、PANELの予約198,924だけで上限500,000を18,396超える。4台の実状態のネイティブ受付でも両順序が拒否された。条件付きの将来試算では元の広い期間に限り両順序が通った。新規有料登録は0件、旧受賞は成熟0/30、320,084,650,080 sompiが拘束中、POSITIONは0、手数料UTXOは61/61未使用。実Claimの6/2、決済、連続受賞、Courtの裁定・回収、最終公開候補と公開配備は残る。[発効後4状態](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-preparation/final-online-daa1975-native-preview.json) ／ [通常RPC](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-operations/quote-surface-daa1975.json)

## 12月9日　隔離R11の4台発効と新規契約の共有マーカー

容量改定版R11を隔離4台へ配備し、正規のblue 3,944／DAA 1,971から3,945・3,946／1,972、3,947／1,973を照合した。新規契約のCourt再実行期間は3,520 DAA、論理資料保管枠は640 MiB。4台が同じ選択ブロック、PALW・UTXO commitmentに到達し、境界照合時の同期表示は全台true。旧署名ジャーナル1,234件と各台の現用DB・署名履歴を切替前に保存した。[採択](../t12-candidate-88501446/rdc-p2-live-blue3710/r11/P2_COURT_R11_ADOPTION.json) ／ [冷間保存](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-operations/cold-complete.json) ／ [発効境界](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-operations/prospective-boundary.json)

旧受賞は境界通過後も経済成熟0/30。320,084,650,080 sompiは全額が元の拘束UTXOにあり、POSITION・市場・役務への配分は0。次の手数料用の61 UTXOも全件未使用。R11のCourt単独照合では既存予約を含めて新規2件が収まった。Gate CとCourtは正規ブロックの同じマーカーを必要とするため、この結果だけでは新規Claimの受付を開始できない。[4台の会計](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-operations/boundary-custody-after.json) ／ [Courtの通常予約計算](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-court-preview/native-preview.json)

利用者承認を受け、新規の隔離契約に限って双方が空き位相と元の期限を照合するR12を別の作業ツリーで実装中。基準履歴はblue 3,947／DAA 1,973、候補の適用境界は1,974。確認仕事量6・深度2、旧予約、反証権、Bond拘束、1ブロック1マーカーを維持する。新規Claimの実受理、受賞後のPOSITION増加、二件目の連続受賞、未決Courtの裁定・実回収、公開配備は未完了。

G07では安全状態を覆う履歴を持つR10の実DBから再起動し、DAA 43,244でsafe／finalized状態と、以前の保存点で前進したpruning pointを照合した。DAA 74,922の長時間試験では、試験コードがpruningのblue scoreをDAAと同じ単位で扱い、照合できる期間を通過していた。二つの長時間陽性ケースは未完了。[実DBの照合と試験条件](../t12-candidate-88501446/rdc-p2-live-blue3710/g07-native39-frontier-review-20261209/G07_NATIVE_SETTLEMENT.ja.md)

## 12月9日　隔離P2発効後の実測と次の切替点

隔離P2は4台でDAA 1,856に発効し、1,857でも同じ状態を確認した。世代3へ引き継いだblue 3,943／DAA 1,971の固定先端を再照会したところ、4台の選択先・UTXO・PALWは一致し、先端の鮮度低下で同期表示はfalse。旧Claimは成熟0/30、320,084,650,080 sompi全額が元UTXOに拘束され、POSITION・市場準備金・役務への支出は0。凍結済み署名履歴1,234件は全件照合し、現用側では1,222件が同一、12件が元内容を保った追記だった。[発効境界](../t12-candidate-88501446/rdc-p2-live-blue3710/boundary-result.json) ／ [4台の最新会計](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/four-node-current-20261208T225402Z.json) ／ [署名履歴の照合](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/journal-check-20261208T230846Z.json)

利用者承認範囲は、新規契約に限る再実行期間と資料保管枠の実測・改定・採択・隔離検証まで。旧契約は元の予約と期限を維持する。最小の新規SmolLM2仕事は9回の再実行を予約し、資料予約は1件180,898,184 B。既存R10総枠134,217,728 Bでは1件も収まらない。比較対象の新規案は6,144 DAA・総枠640 MiBで、同時3件時の旧予約を含む資料使用量は562,784,112 B。旧実Claimの再実行で4ルート・Ticket・98箇所を再現し、実TRACEは343,216,384 Bだった。この同一TRACEの独立コピー1・2・3本と旧予約相当のファイルを物理書込みし、再マウント後に全SHA-256を再照合した。実登録・自然当選・経済成熟はそれぞれ別の検証項目。[設計比較](../t12-candidate-88501446/rdc-p2-live-blue3710/panel-intake/registration-patch/capacity-design-3943/report.json) ／ [実SmolLM2の再実行](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/offline-smol-20261208T225741Z/result.json) ／ [保管と復元](../t12-candidate-88501446/rdc-p2-live-blue3710/storage-rehearsal-20261209/measured-p31tklmx/result.json)

R10のG09はIBMの正規DAGを隔離再生。DAA 24,338から24,620まで側枝込み578本体・564受理群・7資産状態を照合し、旧版を24,338に復旧した。観測時の未決Courtは0件。G10はIBMのnative Linux x86_64上で更新・復旧、953ファイルのバックアップを照合し、旧版24,338とR10の24,620から正常起動・終了した。Linux候補の埋め込みcommitは隔離用 `1708b0dd97fb155b3f1cba04b662e1c5695f428d`。最終公開commit・digestでの再確認は残る。G07はR8のDAA 61,489の実DBからR10で再開し、pruning point前進後も元のnonceの子を受理。DAA 74,922の決済 `FrontierNotCovered` は未解決。[G09](../t12-candidate-88501446/rdc-p2-live-blue3710/g09-ibm-history/rdc-cold-resume-20261209/receipt.json) ／ [G10](../t12-candidate-88501446/rdc-p2-live-blue3710/g10-ibm/artifacts/r10-native-recovery-verified.json) ／ [G07保存点](../t12-candidate-88501446/rdc-p2-live-blue3710/native39-r10-r8-checkpoint-lcjujqfo/receipt.json)

### 2026-12-09　隔離P2の稼働切替と初回テンプレートの修正

blue 3,710の既存4台を正常終了し、停止した4 DBの80・83・83・83ファイルと、署名ジャーナル317・298・316・303件（計1,234件）をMac内で保全し、原本とコピーの内容を照合した。採択済みmanifest（発効DAA 1,856、確認仕事量6、深度2）を同一digestのR8で読み込み、全4台で同期、元選択先端、PALW・UTXOルート、署名履歴が一致した。[事前照合](../t12-candidate-88501446/rdc-p2-live-blue3710/preflight.json) ／ [稼働切替](../t12-candidate-88501446/rdc-p2-live-blue3710/runtime-switch.json) ／ [4台の復元結果](../mac-devnet-short-court-rolling-three/rdc-p2-four-restored-blue3710.json)

通常採掘でblue 3,712、header DAA 1,855、virtual DAA 1,856を選択した後、4台とも最初のP2テンプレート作成で履歴エラーを返した。4台の親状態carriageは同一root、417,126 B。GC2のDBバッチ書込み後、通常読取と最新公表状態が別々に確保したRustオブジェクトを参照していた。修正版では永続バイトとsidecarの照合後に同じオブジェクトを両方へ公開する。隔離有償CLIで共通Panelとdealerの正規コマンドが入口で拒否される分岐も修正した。[通常RPCの拒否と親状態](../t12-candidate-88501446/rdc-p2-live-blue3710/r8-first-active-template-verified.json) ／ [修正版のビルド](../t12-candidate-88501446/rdc-p2-live-blue3710/r9/build.json)


12月9日、R9で4台がblue 3,712の同じDBを再開し、通常テンプレートで親状態が読めるようになった。初回P2（DAA 1,856）のテンプレートは4台でversion 2、GC2拡張なしとなり、通常投影のversion検査で停止。埋め込みcommitは `88501446af6a73820979581c89bbf532aecb8577`。同じR9による過去の隔離台帳4 DBの復元では1 LMC送金、EVM預入50,000,000 sompiと出金1,000,000 sompi、および過去の実行receiptを照合した。旧受賞の決済は引き続き0/30。[R9切替](../t12-candidate-88501446/rdc-p2-live-blue3710/r9/switch.json) ／ [R9の初回テンプレート](../t12-candidate-88501446/rdc-p2-live-blue3710/r9/first-active-templates.json) ／ [LMC・EVM台帳の照合](../t12-candidate-88501446/rdc-p2-live-blue3710/g06-r9-copies/g06-history-20261208T165011Z.json)

12月9日02:19 JST、修正版R10（Node SHA-256 `03245c46b10343d10cdae041495bc4ae083e2fcb607f2766fe71781f19f4dc41`）で隔離P2の稼働切替と発効を完了した。4台すべてが同期し、blue 3,712／DAA 1,855のversion 2から、blue 3,713・3,714／DAA 1,856とblue 3,715／DAA 1,857のversion 3へ進んだ。3つの正規ブロックで、採択したprofile、SecurityParent、受理順序、PALWとUTXOのcommitmentが全台で一致した。境界のブロックはheartbeatで、新規P2 Claimの認証仕事量6・深度2は別途実測する。[発効境界前後の4台の実ヘッダー](../t12-candidate-88501446/rdc-p2-live-blue3710/boundary-result.json) ／ [R10ビルド](../t12-candidate-88501446/rdc-p2-live-blue3710/r10/build.json)

R10で、空DBからpruned設定とarchival設定の受信ノードを個別に接続した。両方とも通常IBDが終了し、発効後blue 3,715の正規ブロック、PALW・UTXOルート、停止後の同じDBからの復元が一致した。pruned設定での整合照会は初回に更新中の一時拒否を受けたため、ブロックを固定したまま再照会し、別の空DBでもP2P側の正常終了を記録した。pruning pointを進めたスナップショット取込みは今回の結果には含めない。[pruned同期](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-pruned-co2gy4_7/result.json) ／ [pruned再起動](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-pruned-co2gy4_7/reopen-result.json) ／ [archival同期](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-archival-iw1d_sva/result.json) ／ [archival再起動](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-archival-iw1d_sva/reopen-result.json)

新規P2 Claimの通常EXEC closeは現行条件で受付不能。世代3を正規に引き継いだblue 3,943／DAA 1,971の4台で、同じ確定状態（455,875 B）を取得し、候補R10のCourt受付関数を読み取り専用で実行した。最大の1運営者を除いた後もGate Cの4席を満たす最小構成は独立3運営者・各2席で、必要な完全再実行は計9回。1回は基礎サービスに含まれ、追加8回だけで219,742,025,480検証単位／DAA、9回では少なくとも247,209,778,665。採択済み上限137,344,553,588を上回る。4台とも追加分だけで `winner service verification capacity exhausted` を返した。小さい正の対照要求は全台で受付可。旧Claimもこの選択点で0/30、元UTXO全額拘束、実支払・POSITIONは0。世代3の署名履歴と資金を保全し、後継Claimの登録支出を保留した。[4台での通常受付関数の判定](../t12-candidate-88501446/rdc-p2-live-blue3710/panel-intake/registration-patch/capacity/native-capacity-verification.json) ／ [blue 3,943の会計](../t12-candidate-88501446/rdc-p2-live-blue3710/settlement-3943-20261208T173135Z.json) ／ [世代3引継ぎ](../t12-candidate-88501446/rdc-p2-live-blue3710/panel-intake/cohort3/role-run/result.json)

G06は、専用のdevnet-v5実台帳をR10で4台に復元し、新規LMC送金10,000,000 sompi、EVM預入39,250,000 sompi、EVM内送金、deploy・call（戻り値42）、1,000,000 sompiの出金UTXOを照合した。続いて同じ4 DBを再起動し、通常のREVERT取引についてstatus 0、gas 21,040、手数料168,320 wei、nonce 10→11、送付額の巻戻しを4台で照合した。各運転の最後に全4台が正常終了した。対象は専用G06台帳であり、P2のClaimに対する経済成熟は別途実証する。[G06結果](../t12-candidate-88501446/rdc-p2-live-blue3710/g06-r10-positive/G06_R10_RESULT.ja.md) ／ [正常取引](../t12-candidate-88501446/rdc-p2-live-blue3710/g06-r10-positive/positive-result.json) ／ [REVERTの会計](../t12-candidate-88501446/rdc-p2-live-blue3710/g06-r10-positive/self-revert-verified.json)

## 12月8日　隔離4 DBの復元とT12公開前検証

修正後の隔離Nodeで既存4 DBの複製を旧P1から復元し、4台同時の接続と再起動を確認した。比較用の冷間保存点はDAA 1802、blue 3605。現用の旧P1は別運転で進み、12月9日00:57 JSTに鮮度低下で4台とも同期false、01:42 JSTにDAA 1,856へ進んで同期を回復した。02:46 JSTの観測では4台が同じ選択先端DAA 1,971、接続3/1/1/1で全台同期していた。P2採択原本がなく、最終候補の長時間回帰も継続中のため、公開総合判定は保留。R8の新Nodeで4 DBの切替前復元を再実施し、長時間3件を除いてRust 894件が重複なしで合格。確定した親状態をテンプレートに記録する修正を同候補で検証した。[G01〜G13の条件と証跡](../t12-candidate-88501446/rdc-g06-r11-20261208/gate-evidence-map.md)

12月9日02:40 JST、2量子版はDAA 61,489で終了101。選択親を固定している間にpruning pointが正規に前進し、1,200件の差分を反映した。監視用の試験コードが同じ選択親でのpruning point変更をエラーにした。RocksDBの公式保存点と親・UTXO commitment・時計・nonceを保全した。決済版と独立Claim版はこの観測時点で継続中。[保存点の記録](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r8/two-quantum/attempt-1/failure-checkpoint.context.txt) ／ [試験別の終了結果](../t12-candidate-88501446/rdc-g06-r11-20261208/r8-candidate-verification/result.json)

### 4 DBと隔離ノード

停止中に4 DBの201ファイル、165,654,705バイトを冷間保全し、コピー前後のSHA-256を照合した。元の署名journalは292・280・291・285件の計1,148件。作業中に空き容量の保護で旧4台が2回停止した。2回目は16:22:31 JSTに停止し、16:26:25 JSTまでに全4台が同じ選択先端で同期した。保存点を進めずに観測したところ、follower3台で18:37:35 JST、producerで18:38:05 JSTに初めて `isSynced=false` を観測。接続・DB・選択先端は維持された。時計・期限・保存点を手動変更していない。[冷間保全](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/result.json) ／ [2回目の復元](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/four-legacy-installed-controller-restored-20261208T072517Z-result.json) ／ [元4台の照合](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/after-native39-r2-live.json)

R4の隔離Node（SHA-256 `8e0f45c3654a818953af83e258d795c839e8d9a1eccf9fc466cbfe6c2af9a216`）で、保全した各DBの複製をpeer 0で順次起動し、すべて正常終了した。さらに別の複製4台を専用loopbackで同時起動し、peer 3/1/1/1から1台の正常停止で2/1/1、同じDBからの再起動と通常の `addPeer` 後に3/1/1/1へ復帰。選択先端、親状態、PALW、UTXO、元の手数料用UTXO・Bond、DB識別子を照合し、全プロセスが終了0、冷間保全201ファイルのSHA-256も不変だった。[R4のDB復元・接続・再起動の実測](../t12-candidate-88501446/rdc-g06-r11-20261208/p1-repeat-final-candidate/20261208T100241Z-8e0f45c3654a-wuvox3h5/final.json)

P2の採択済みmanifest・発効DAA・確認仕事量・確認深度は関連するローカル原本・受け渡し資料から特定できなかった。ランチャーに、全台でのP2固有ID・発効条件・bootstrapを照合する起動検査を設置した。単体・模擬回帰は12件合格。固定候補と現用トポロジーでの実試験では、P2情報がない場合、子ノードの起動0件で拒否した。[採択原本の探索](../t12-candidate-88501446/logs/gc2-p2-adoption-input-search-20261208T064557Z.json) ／ [起動検査の設置](../t12-candidate-88501446/p2-fleet-controller-20261208T065945Z/controller-verification.json)

21:50〜21:51 JSTに、Macで12月6日から稼働していた別の運転プロセスが現用の旧4台を再起動した。21:54:05 JSTに4台の新しい選択点DAA 1,820、接続3/1/1/1、全台 `isSynced=true` を確認した。旧ノードと同じP1設定のまま、4 DBの識別子計12件、資金UTXO、active Bond、旧署名journal 1,148件は一致。今回のRDC検証による採掘・切替・巻戻しは行っていない。候補間の比較は旧P1のDAA 1,802で冷間保全したDBを使う。[現用4台の別プロセスによる再起動と照合](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/externally-restarted-legacy-20261208T1250Z.json)

### コードと試験結果

旧候補で仮のブロックIDを使うEVM関連の11試験が失敗した。8つの試験関係ファイルを修正し、親・分岐・照会に実際のヘッダーハッシュを用いた。修正時のNode・CLIはそれぞれ旧r11と同じSHA-256を再現した。元の682件を含む840件、修正した11件、別のLMC 2件が重複なしで合格。初回の長時間3件（native39）は全件終了101。決済・2量子版は4ブロックのreorgと報酬・credit支出を通過した後、50,000個弱のheartbeatを経てテンプレート読取りで停止した。別の独立Claim版では、nativeのみの未決責任を合意処理自身のチェックポイントが拒否する実装不具合が発覚した。[初回3件](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r2/result.json) ／ [EVM・LMCの実測範囲](../t12-candidate-88501446/rdc-g06-r11-20261208/native-lmc-fixed-supplement-20261208T073346Z/g06-delta-coverage.json)

R3ではpruning中に同じ親・入力でテンプレートを再取得する試験修正を追加した。10回の一時拒否から実回復し、以前の停止点を越えた。その後DAA 38,984では3秒以内に復帰できず、終了101。R4はD3の保存形式を保ち、正規の受理・拘束・資料に由来するnativeのみの未決責任を合意処理が照合できるよう修正した。R4の直接回帰は合格し、独立Claimの実走でも前回停止したステージ75を通過した。その先では同じモデルを二重登録する旧試験の設定により、2件目の登録時に停止した。[R3経過](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r3/settlement/result.json) ／ [R4の修正差分](../t12-candidate-88501446/rdc-g06-r11-20261208/native-only-checkpoint-r4-review/native-only-checkpoint.patch) ／ [R4独立Claim実走](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r4/independent-claim/result.json)

R4は標準等840件・EVM再確認11件が合格。実Qwen2.5 A16と実SmolLM2も新しいCLIの各テスト実行体で再実行して合格した。A16はtestnet-11の登録manifestとgraph-v5@512を使う試験で、G01〜G13には機種名を指定した受入要件はない。復元・GC2設定・受賞証跡・市場照会・資源測定のPython 50件も合格した。旧checkpoint形式を扱う追加4試験の準備不備は、R4変更前の固定実行体でも同じ失敗を確認した。[R4通常回帰](../t12-candidate-88501446/rdc-g06-r11-20261208/t12-remote-g06-native-scope-r4-20261208T082540Z-standard/result.json) ／ [EVM 11件](../t12-candidate-88501446/rdc-g06-r11-20261208/t12-remote-g06-native-scope-r4-20261208T082540Z-recheck/result.json) ／ [追加回帰](../t12-candidate-88501446/rdc-g06-r11-20261208/native-scope-r4-checkpoint-template-lmc-20261208T082540Z/result.json) ／ [実モデル2件](../t12-candidate-88501446/rdc-g06-r11-20261208/p1-repeat-final-candidate/real-models-20261208T093637Z-8jx3son5/result.json) ／ [Python](../t12-candidate-88501446/rdc-g06-r11-20261208/supporting-drills.log)

R5はGit HEAD `88501446af6a73820979581c89bbf532aecb8577`、Cargo入力6,285件、digest `656093ff2c437ca4a5053e739ce71f0b2d15228cccb26fdb6b541f0eba29f521`。R4からのCargo入力差分は試験ファイル3つ。実際のpruning進捗と同一親の保持を検証し、同じ登録モデルで異なる仕事を持つ2件のMaster/Claimを投入する。旧保存形式は各版の正規writerで組み立てる。テスト用ビルド2,785.94秒・プログラムビルド135.54秒はいずれも終了0、入力変更なし。R4のノード・CLIとR5はそれぞれバイト単位で一致。元標準を含む840件、EVM 11件、checkpoint/LMC/親状態25件、pruningで重複を除いた4件、および同じテスト実行体での実モデル2件の計882件が合格した。この数字に長時間3件は含めていない。[R5検証結果とケース別判定](../t12-candidate-88501446/rdc-g06-r11-20261208/r5-candidate-verification/result.json) ／ [R5の4 DB・実モデルとの対応](../t12-candidate-88501446/rdc-g06-r11-20261208/p1-repeat-final-candidate/r5-orchestration-20261208T095648Z/final.json) ／ [R5のノード・CLIのSHA-256](../t12-candidate-88501446/rdc-g06-r11-20261208/t12-remote-g06-recovery-runtime-r5-20261208T104911Z-artifacts/result.json) ／ [固定差分と開始記録](../t12-candidate-88501446/rdc-g06-r11-20261208/r5-candidate-verification/patch-and-build.json) ／ [Cargo入力](../t12-candidate-88501446/logs/t12-remote-g06-recovery-r5-20261208T100245Z.json)

R5独立Claimでは異なるMasterに属する2仕事・2件のClaimを受理し、Gate C抽選まで進んだ。検証者票を反映するheartbeatで `StatusDisqualifiedFromChain`、終了101。固定した同じ実行体で再現したところ、報酬メタデータ検査が補助テーブル112を「未割当」と判定していた。受理済みの別々の2経路の記録と実装を照合し、正規writerが作成する `[39,117]` の保留記録（キー66バイト、値72バイト）が読取側に欠けていると確認した。決済版は前回停止したpruning区間を越えたが、親DAA 43,250でテンプレート再取得に成功した後、空のheartbeatが失格となり、3,434.91秒で終了101。R5のログにはこのブロックに対する規則名が出ておらず、独立Claimと同じ原因かは未確定。2量子版も親DAA 43,244で63.12秒・106回の再取得後、待機上限に達し、3,701.36秒で終了101。停止時のRocksDB checkpointを保全した。R5の長時間3本は合格0件。[独立Claimの実測](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r5/independent-claim/result.json)

R6は、採掘と裁定の既存writerが保存する補助記録6種類について、型・キー長・既存のデータ量上限を用いて読取側を補った。R5から変わったCargo入力は6ファイル。生成器を別々に再実行してRust 1,762ファイルを比較し、変化した生成物3ファイルの30行が修正内容と一致した。6,285入力のdigestは `162f1a80944c7274d4c10b9b7b05144420aefd766c2e6e387f0781bbec6318b8`、12月8日20:27 JSTにMacの固定ビルドを開始した。[修正と入力の照合](../t12-candidate-88501446/rdc-g06-r11-20261208/r6-candidate-verification/patch-and-build.json) ／ [正規writerと実データ](../t12-candidate-88501446/rdc-g06-r11-20261208/native39-aux-r6-review/writer-inventory-match.json) ／ [生成物の照合](../t12-candidate-88501446/rdc-g06-r11-20261208/native39-aux-r6-review/codegen-output-parity.json)

R6のテストビルドは2,400.00秒で終了0、入力変更なし。標準840件・EVM 11件・checkpoint/親状態/LMC 25件・pruningの追加4件・新規の採掘補助形式1件・実モデル2件の計883件が重複なしで合格した。実Qwen2.5 A16（78.849秒）とSmolLM2（187.519秒）はいずれもR6の新しい実行体で再実行した。長時間3件はこの件数に含めない。R5の2量子版の停止時に取得したRocksDBは90ファイル。別々の複製でRocksDBの読取専用checksumと元データの全SHAを照合した。pruning処理自身は同じ待機中に1,000行から8,000行まで進んでいた。21:00:01 JST時点の原本4台は接続3/1/1/1、同じ選択先端・資金UTXO・Bond・署名journal計1,148件を維持した。[R6の883件](../t12-candidate-88501446/rdc-g06-r11-20261208/r6-candidate-verification/rust-short.json) ／ [保存したRocksDBの照合](../t12-candidate-88501446/rdc-g06-r11-20261208/r5-two-quantum-checkpoint-diagnosis/rocksdb-readonly.result.json) ／ [元4台の最終照合](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/after-native39-r5-live.json)

R6実行用ビルドも932.46秒で終了0、入力変更なし。Node `91c88ecbc719f7ceb3c95ab2cb062b6e707645cbc0b190157e845a31198f91ed` とCLI `c390e74793233134f52591b8f60f7c3fe297a61c8d0e403fdad34ece0834a70e` を固定し、入口9件を確認した。このNodeで4 DB個別の隔離復元、4台同時接続、1台の停止・同一DBからの再起動・再接続を再実施し合格。R6独立ClaimはR5停止点を越え、7名のGate C検証者による認証とDAA 15,265での4量子receipt発行に成功。その後、試験が新形式では作成されない旧F1出生frameを要求して終了101。決済・2量子の長時間運転は継続中。G09はR6でも2 DBの保存資産・発効境界5件、G10は通常featureと公開手順のMac上の10件が合格した。[R6総合証拠](../t12-candidate-88501446/rdc-g06-r11-20261208/r6-candidate-verification/result.json) ／ [R6の4 DB実測](../t12-candidate-88501446/rdc-g06-r11-20261208/p1-repeat-final-candidate/20261208T122258Z-91c88ecbc719-jt_uoz5u/final.json) ／ [R6の独立Claim](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r6/independent-claim/result.json)

R7では、同じ親・UTXO・時計・nonceを保つ試験が、pruning中に当該ノードで実際に処理した行を観測できるよう修正した。旧F1とV20が混在する過去DBの互換性は、正規writerで構築する独立回帰へ移した。現行形式は受理時とreceipt発行後の状態および2件のClaimをcold restoreで照合する。保全した2量子DBの複製で復旧を確かめる入口も追加した。R6との差7ファイル、Cargo入力6,286件のdigest `101d78d336cac7938e1e62cbdb42cd77ed0cdffe67042f0253e8a41badd36a8e`で検証を開始。[R7の修正と入力](../t12-candidate-88501446/rdc-g06-r11-20261208/r7-candidate-verification/patch-and-build.json)

R6の決済・2量子は以前の停止点を越えた後、親DAA 44,779・44,763でそれぞれテンプレート再取得に成功した直後の空ブロックが拒否された。通常の検証ログに、テンプレートのPALW状態ルートがゼロ、検証側が取得した選択親ルートが非ゼロと記録された。R7では、事前回帰890件とDAA 43,244で保存したRocksDB複製からの復旧1件が合格。実行体のSHAは `e15251569c4146c284c9dfa31e12baf1f7f4882095fbbf20efe8327b8e1cbcb2`。同じ親・時計・nonceで通常の子43,245を受理し、11,400行の走査と第19保存点の永続化を確認した。独立Claimは正規receipt、生誕履歴のcold restore、UTXO-validなPNR9まで進み、試験の変更データに対する正しい早期拒否を旧試験が扱えず終了101。決済・2量子のR7新規実行はR6で同一本体の問題が特定されたためR8に移した。[R6決済拒否](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r6/settlement/result.json) ／ [R6の2量子拒否](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r6/two-quantum/result.json) ／ [R7の890件](../t12-candidate-88501446/rdc-g06-r11-20261208/r7-candidate-verification/rust-short.json) ／ [43,244からの復旧](../t12-candidate-88501446/rdc-g06-r11-20261208/r5-two-quantum-checkpoint-diagnosis/boundary-run-h1pyp5xc/result.json)

R8は通常PALW V2で厳密読取と旧形式の正規再構成がいずれも選択親状態を確定できない場合、テンプレートの作成側が元のローカル再取得理由を返す。親ルートを検証する側の規則は維持した。独立Claimの試験は、現行checkpointが本来早く拒否する場合にも元の資金状態・選択点・保存点の不変を照合する。R7から4ファイルの変更でCargo入力6,286件、digest `7ffb2c7ade3cc1f8cfcfe3adf7e9d3f250c42e12108d61f0fa17b356a3ce6a6e`。[R8の修正と入力](../t12-candidate-88501446/rdc-g06-r11-20261208/r8-candidate-verification/patch-and-build.json)

22:21:44 JST、外部運転下の現用P1は4台DAA 1,825・元の保存点から46ブロック追加、除去0。4台のDB識別子、資金UTXO、Bondは一致。現用journalは計1,191ファイル。元1,148のうち1,140はファイル全体SHA一致、8件は元バイト列をそのまま保持して正規の予約を追記したことを確認した。追加43件は外部運転の記録。[現用4台](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/after-native39-r7-live.json) ／ [8件の追記照合](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/external-journal-prefix-and-format-20261208T1320Z.json)

R8のMacテストビルド727.32秒、実行用ビルド241.48秒はいずれも終了0、全入力変更なし。隔離Node `cb4db670f5047f0ce2603c61a423f842c1bfdca76fff0b0a072fd8b5ac9fc46d`、CLI `c390e74793233134f52591b8f60f7c3fe297a61c8d0e403fdad34ece0834a70e`。正規親の欠落時は再取得を返し、復元後は正しい親ルートをcommitして子を受理した。関連8件中5件は既存範囲内。実モデル2件はR6での実走とR8の実行体・外部入力がバイト一致。短時間等893件＋DAA 43,244からの正規RocksDB複製復旧1件の計894件が重複なしで合格した。R8ノードでDAA 1,802の4 DBを個別・同時に再復元し、follower再起動・再接続、資金・選択状態、冷間201ファイル、P2入力欠落によるspawn 0も再確認。元の条件は現用プロセスから独立した凍結コピーを使用した。長時間3件は同一の `6b57285ca5d24f6b25e8b8933ae8cd29e477c20cb134eb013156e3a490e95658` で12月8日22:36〜22:39 JSTに開始、運転中。G09の2 DB・5境界、G10のMac側10検査もR8で再確認した。[R8総合証拠・長時間状況](../t12-candidate-88501446/rdc-g06-r11-20261208/r8-candidate-verification/result.json) ／ [R8の四台実動](../t12-candidate-88501446/rdc-g06-r11-20261208/p1-repeat-final-candidate/20261208T134051Z-cb4db670f504-imarwsy_/final.json) ／ [修正の直接回帰](../t12-candidate-88501446/rdc-g06-r11-20261208/template-missing-parent-r8-direct/result.json) ／ [R8の保存点復旧](../t12-candidate-88501446/rdc-g06-r11-20261208/r5-two-quantum-checkpoint-diagnosis/boundary-run-ef4x86pa/result.json) ／ [G09](../t12-candidate-88501446/rdc-g06-r11-20261208/g09-r8-offline/result.json) ／ [G10](../t12-candidate-88501446/rdc-g06-r11-20261208/g10-r8-normal-features/result.json)

12月9日には、G06の過去の実送金履歴をR8の通常RPCで再照合した。旧v5保存点の4 DBをそれぞれ複製し、外部接続・署名・採掘を抑止して1台ずつ起動。全台DAA 2,605・peer 0。ネイティブ1 LMC移転の選択済みブロック、EVMの5操作×4台のreceipt全項目、正規blockHashとstateRoot、各時点の残高・nonce、出金1,000,000 sompiのUTXOが旧実送金記録と一致した。全原本SHA不変、4実行とも終了0。R8自体による新規外部RPC送金の実績には算入していない。R8のRust側でも鍵更新後の支出、入出金、gas会計、再編と状態ルートを検証した。[R8での4 DB・20 receipt照合](../t12-candidate-88501446/rdc-g06-r11-20261208/g06-r8-v5-closed-reads-20261208T154348Z/result.json) ／ [LMC/EVMの操作別根拠](../t12-candidate-88501446/rdc-g06-r11-20261208/r8-candidate-verification/lmc-evm-scope.json)

12月9日00:57:00 JSTは現用旧P1が全4台同期true、00:57:30 JSTには全台falseを観測した。停止せず同じDAA 1,855・同じ先端・peer 3/1/1/1で応答しており、同期フラグを変えるための再起動はしていない。[現用旧P1の鮮度観測](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/external-legacy-1855-freshness-transition.json)

### T12移行と配布候補

G09ではhost95・IBMの保存DBをOSの書込み禁止で再読し、DAA 24338・blue 108907、Bond 26行、Claim 83行、旧POSITION 2行などが一致した。R4 CLIで旧公開profileの24339/24617/24618/24619と既定profileの24618の計5出力が全項目一致した。両DBに24339の観測ブロック・選択親・24618のヘッダーがなく、24619以降までの正規再生は保留。G10ではR5入力でNode・CLIのLinux向け通常feature依存4構成、リリース自己試験4件、実行環境検査2件を確認した。実機のLinux x86_64公開候補のビルド、実行、SHA-256、更新・復旧は保留。[G09の保存点と発効境界](../t12-candidate-88501446/rdc-g06-r11-20261208/g09-r4-offline-20261208T082540Z/result.json) ／ [G10の通常構成と環境検査](../t12-candidate-88501446/rdc-g06-r11-20261208/g10-r5-normal-features/result.json)

## GC2 通常経路の実装と固定候補の検証（2026-12-08 JST）

新規の隔離profile 2用に、通常CLIの入場と資金確保、公開workerと共通Panel、選択履歴、Court、成熟・精算を接続した。候補は既存の作業ツリー上で固定した。下記の証跡はMac上のテストとビルドの結果である。既存4 DBへのprofile 2導入とG01〜G13の実動受入は保留中。

| 通常経路 | 固定候補の実装 |
|---|---|
| PLAN3・DEAL2 | `palw gc2-plan` で元条件と5件の承認を用意し、`palw gc2-deal fund-plan` で入場料を用意する。受理後は `inspect`、4席のdealerとBond所有者それぞれの `sign`、8署名を照合する `fund` に進む。新規PLAN3と該当するDEAL2は実際の収録元ブロックのSecurityParentに署名し、後続の受理時点でも元のBondと選択枝・残高・期限を再照合する。 |
| 公開段階・Panel | VSS、PREP、CLOSE、CONSENT、release batch、CERTの各署名イベントを元の窓と用途別予算へ結び付ける。実UTXOの消費額と同一スポンサーのお釣り・receiptを受理時に同時保存する。独立workerが支払済みCERTを発見し、選択された仕事を登録済みHEX64で再実行する。署名journal、票の収集、C1の通常手数料取引と、元期限後の拘束解除を接続した。 |
| 履歴・Court | 認証済みの受理履歴からSecurityParentとconfirmed headを選択する。選択枝の経済receiptと観測済み証明を区別し、確定先端をUTXO・PALW・EVMと同じ永続更新で保存する。Courtは元期限内の同一証明に実署名した席の和集合から重複回収を除き、元の申立に49%を通算する。新規契約で元容量に予約した1,195 Bを最初の有効なFaultReceiptへ振り替える。 |
| 成熟・復旧 | 元の報酬UTXO・Claim・仕事・自分のC1を再照合し、選択された独立の確認仕事量と深度を満たすと成熟する。長い履歴は元の読取り上限内で複数回に分けて保存済み差分を戻し、受理済みSecurityParentと状態rootを段ごとに照合する。4 DBの事前診断は元のBMR1 lot・用途別拘束・期限、署名登録、実資料と欠損をDBごとに列挙する。 |

**検証対象**はGit HEAD `88501446af6a73820979581c89bbf532aecb8577` の作業ツリー。追跡済み・未追跡の対象全体 11,550 ファイルのSHA-256一覧digestは `34466dfe4b90229399e216e1b3461fca11b553cc5318d6dff6e44ce96e365a43`、Cargo入力 6,285 件のdigestは `d81829d1d5757a9d176a4f02ca85bceba1d7791b8bfffc571d2424b88c74ca04`。ビルド・回帰前後に照合した。検証後は結果を記す PLANS.md と T12_CODEX_HANDOFF.md の2文書を更新した。旧版での221件＋14件は、今回のテスト実行に含まれる。

- 隔離Node・CLIと関連Rustテストの型検査、プログラムのビルド、CLIコマンド入口の確認が合格。固定したテスト実行ファイルで 682 件が合格、失敗0件。内訳はnative 32件、core 252件、grpc 1件、flows 2件、p2p 2件、rpc 5件、wrpc 1件、daemon 7件、private 2件、cli-library 8件、cli 349件、remote 21件。標準実行で測定用 2 件を除外し、このうち実SmolLM2による既存HEX64回帰1件を追加実行して合格。実Qwen2.5 A16ファイルを必要とするモデル登録回帰1件は未実行。CLIのRustテストスレッドには16 MiBを指定した。
- 4人の署名者による重なる2証明から仕事を1回だけ計上し、裁定時に4席の合計400を回収して申立人196・焼却204を検証。別の成熟回帰では2つの異なる確認仕事を選択履歴から開き、報酬UTXOの支出、MuHash更新、元の親への巻き戻しを検証した。数値は隔離テスト用。
- Studio UIの型検査・204件の回帰・67ファイルの本番用ビルド、Studio Rustランタイムの型検査・ビルド・起動ヘルプ確認、報酬のRust回帰2件が合格。Studio UIのdigestは `d7f340f7e8fe61c769872a4e77c465e64e0f22b74430869aa29787d557a41392`。
- 署名済みjournalは4台で292/280/291/285件、全1,148件の元ファイルを再照合。稼働中の旧4台は同じtip、DAA 1802 / blue 3605、PALW・UTXO一致、全台 `isSynced=false`。profile 2の発効DAA・確認仕事量・確認深度は未指定。4 DB起動、Studio独立2利用者の実受賞、重複責任3件・実回収・成熟後支出、実運転の再起動・reorg・IBD・GC・容量/通常速度は未検証。G09の正規履歴、G10のネイティブLinux x86_64証跡も未取得。

[固定候補の一覧](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/gc2-verified-r11-summary.json) ／ [Rust回帰の個別結果](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/t12-remote-gc2-verified-r11-20261208T055002Z-tests/result.json) ／ [実行ファイルとCLI確認](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/t12-remote-gc2-verified-r11-bin-20261208T061326Z-artifacts/result.json) ／ [実モデル再実行](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/t12-remote-gc2-verified-r11-20261208T055002Z-tests/cli-registered-smollm2-real-model.json) ／ [Studio runtime](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/studio-runtime-candidate.json) ／ [旧4台の再観測](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/four-existing-before-after.json) ／ [署名journal](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/final-original-journal-integrity.json)

## 固定候補の検証前に記録した実装経緯（12月8日）

新規の隔離契約で採択した条件は次の5件。

1. 新規契約の元容量の内側に FaultReceipt の恒久記録を最大1,195 B予約し、最初の有効な裁定で振り替える。
2. 共通Panelは本人とBond所有者がGate C席数にも署名する。総担保を席数で割り、端数は席番号順に配る。G14の1件と各Gate C席を元期限まで予約する。同じClaimのG14承認者は当該Gate Cから除く。
3. PLAN3の条件付き予約は実DAAの進行に従い、署名窓の重なりを7項目すべてで計上する。選択された実ブロックで支払が成立した段階だけを消費に数える。
4. 隔離profile起点は4つの既存DBごとに元契約・未決責任・用途別拘束・資料の実体と元期限を同じ版で再検証し、全台と既存commitmentが一致して採択する。
5. 回収対象は元期限内の選択枝にある同一証明の実署名者の和集合。重複署名・同一席を1回だけ数え、49%配分は元のCourt申立ごとに通算する。

実装中の候補には、PLAN3受付から実ブロックの手数料差額・お釣りを引き渡す8パッチ、P2署名と席別責任、合意履歴・confirmed headの保存、GC2成熟の証跡と4 DB監査入口が入った。コードの導入と候補による実行結果を区別する。以前の221件＋14件は以前のソースに対するもの。

既存バイナリの4台では異なるRocksDB IDとpeer IDを確認し、全台 blue 3605 / DAA 1802、同じtip・PALW・UTXOで importStable=true、isSynced=false。4台の元署名journalは292/280/291/285ファイル（計1,148件）を既存の台帳で照合した。新バイナリによる4 DB起動・成熟後の実支出・実回収・Studio独立2ユーザーの受賞はまだ実証されていない。[4台の観測](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/four-existing-dbs.json) ／ [journal照合](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/original-journal-integrity.json) ／ [統合パッチのハッシュ](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/publication-integration.json)

## 次回 testnet-12 更新の実行計画（2026-12-03）

起点は `pre@41479b695`。更新の完了点は、候補を管理4ノードへ配備し、同一選択ブロックの台帳 commitment と資産状態が一致すること。公開 Final、ブロック生成、決済、POSITION 売買はその後も継続する。各回は以下の成果が得られたときに閉じる。署名待ち・ビルド待ちで同じ調査を反復しない。

| 回 | 工程 | 次へ進む証跡 |
|---|---|---|
| 1 | 配備対象、仕様と実装の不足、バイナリ作成前後の依存を特定。 | 確認済み。旧4席の公開manifest、SmolLM2採択root、承認済み5取引の上限を再利用。現行コード上、登録HEX64には市場移行と初回復旧の有効化が両方必要。I17に独立SCHEDULEの公開元・選択枝readerが欠けている。 |
| 2 | TB1・旧Courtの容量と期限を確定。市場移行、当選target・難易度snapshot、保存量、Court期限、対象経済契約の適用境界をまとめ、各値に実測・仕様の根拠を付けて採択を求める。後継席の公開鍵と署名可能な保有者を確認。 | 適用前後の契約表、旧責任と通常処理の余裕、担当者・採択待ちの一覧。足りない測定だけ実施。 |
| 3 | SCHEDULEの独立VSS・freeze・publication・certificate、割当とnative RateClockを選択枝上の実readerに接続。active/staging DBの双方、生成・受理・一回消費を接続。並行して登録→FOW1→G14→Court、決済・POSITIONの入口と履歴互換を統合。 | 署名者の差で割当が変わらず、reorgで別集合に再利用できないことを含む実装と回帰ケース。未採択値は公開有効化しない。 |
| 4 | 全実装統合後にソース、Cargo.lock、toolchain、target・featureを固定し、許可を得て対象試験・最終ビルドを実行。 | commit埋込みを先に照合し、原則1回のLinux配布用releaseでcommit・SHA256・試験ログを保存。 |
| 5 | 同じ候補で実台帳リプレイ、restart、reorg、archival/pruned IBD、隔離環境の実モデル経路を検証。 | 旧債務・残高・commitment一致、旧版へ戻せるバックアップの復元確認。修正した場合は候補を更新して影響範囲を再検証。 |
| 6 | 配備許可後に有効化前に4台を協調更新。各unit・DB・席固有journalを保全し、起動バイナリ、genesis、schedule、同期と同一親のcommitment・会計を比較。 | 4台分のbefore/after、共通block IDとroot、復旧可能な退避先。途中で不一致が出たら公開有効化を見送る。 |
| 更新後 | 正規3署名によるTB1再始動、独立ROLE継続、市場移行・SmolLM2結合・MAD2認可・配分、実LLM→当選Claim→G14→Court→Final。元Ticketによる実ブロックと一回消費、MOE3決済、POSITION配分・購入・売却を追跡。 | 同じClaimから4ノードのblock・決済・取引IDと前後残高を照合。実票・自然当選・流動性に依存。 |

6回は承認、採択と候補検証が順調な場合の作業配分。I17の新規接続と回帰修正を考慮した計画枠は8〜10回。長い工程は次回に継続する。稼働中Hotfixの配備digestは `c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87`。前回バックアップの使い回しを避け、次回更新直前の各台の状態から取得する。

- IBMの同期済みtestnet-12でvirtual DAA 23,734、照会前後のsink `1c591ff155403bd1bed49f94a6a413adc48bfd7304464cfc7a9324f70b194f2c5f9addc7abdb5321c2ac21aa7f7275b1d952b4c0a443faf3e6a2f10d00453117` が一致。MAD2委員会未登録、SmolLM2の認可なし・停止なし。5取引のYES受付照合では、元提案の開示に加えて同じ選択枝の登録inventory・初回container root・結合DAAを確認する。Python 26試験通過。実署名・支出なし。

- MOE3原資テンプレートを作るNode側でも選択枝の保持Originalを読み、header hash・取引Merkle root・job reference・予約済みslotを照合。保持メタデータの破損を本文欠落と区別。CLIは有効化境界前に実候補のDAAで原資契約版を選ぶ。Rust構文・差分確認のみ、実原資・売買は未実証。

- 有償HEX64のオンライン採掘とG14再実行に、同期済み候補templateのblue score・DAAを使用。推論前にOriginalの受付、Courtの四期限、供給者署名鍵・手数料・責任期限を照合し、提出時にも最新の候補で再検査する。候補時計を取得できる経路ではblue scoreに1を重ねて加えない。実推論・公開Finalは未検証。

- TB1CEV02の受付で正規取引IDと署名済み本文を席別に保存。証拠期限後かつ最終事件の終結後の担保解放で本文を圧縮し、取引IDは維持する。ROLEの4件分41,784 Bをノード・署名前レビューに追加。取引の手数料負担だけから立証者を特定できず、適格者への支払いは未実施。

- TB1CEV02の正規矛盾証拠受付で、同じ状態差分に対象席のCourt事件を開き、元のBondと世代の資料枠を保持する。事件記録の本文とlotの元outpoint・indexを照合。正規の裁定・実回収と受取資格から事件を閉じる公開経路は未接続のため、公開有効化前に残る。Rust実行未確認。

- TB1HCR01の証拠保存下限に短時間freeze・release・公開参照・用途別資料を算入。段階8の3予約を同時に収容できることを設定読込と署名前レビューで確認する。各下限と共有枠の1 B境界を追加。公開有効化・実署名は未実施。

- SCHEDULEの受理側でcoinbaseと照合したcertificate commitment・blockをseedに結合し、生成予定とEXEC消費の両方で照合する。freeze・block・commitmentの個別不一致を扱う回帰ケースを追加。実reader全体と公開Finalは未検証。

- 次回IBM候補のビルド対象をkaspad・misakaの同一Cargo実行にまとめた。運用CLIの長形式バージョンから完全commitを照合し、各SHA256と鍵照合コマンドの有無を確認する手順を追加。ビルドは未実施。

- 後継4席の準備。指定4ノードの標準CLIと /root/t12/misaka のうち存在した実行ファイルの mining help で prepare-tb1-keys の表示を確認できなかった。次の成果物に misaka-cli の misaka を含める。既存席から公開資料のみを取得する --existing-only を追加。旧4席の認可と後継4席の鍵登録は別で、実鍵生成・実署名なし。

- TB1HCR01の未発効profileに、公開VSS資料の段階8予約下限を接続。EXEC・PANEL各470,000 B、ROLEは初回証跡込み501,073 B。Nodeの設定・割当判定と署名前レビューに同じ境界を適用。Python境界試験済み、Rust実行未確認。

- FinalとMOE3原資テンプレートが選択枝に保持したOriginal本文を共用。prunedノードで元blockのRPC本文が取得できない場合にも、保持本文と正規Claim受付の一致を検査する。Rust構文と差分確認のみ。実受賞・決済は未検証。

- 採択前の固定容量表を作成。＋236案を3世代の未決保持まで署名前レビューで照合した。表は公開presetから独立。単位と最大入力の論理量を照合後に採択する。

- SmolLM2認可の5件目（YES集約）で、投票中の委員交代後でも元提案の固定rosterを照合して手数料準備を継続できるようにした。同一tipの提案・commitment・登録済みmanifest・市場移行・予算を確認する。新規提案は現在の委員会を照合する。関連運用試験26件通過、署名・送金なし。

- 更新方針。第2工程の採択対象は固定profileの論理資源上限。VPS・ストレージ固有の追加計測を再始動条件から外す。公開VSSの4種は最大470,000 B／用途。IBMのDAA 23,721（sink 3eafa738…e40d8ba、照会前後で一致）でSmolLM2のMAD2委員会未登録、有効YESなし、モデル配分行なしを確認。testnetのFinal・決済を優先し、初回3署名と市場・MAD2認可の準備を並行する。

- 初回再始動と鍵登録4件について、Nodeが書く役務・Bond・鍵・認可の台帳値を計上。3署名なら計45,065 B、4署名なら49,693 B／ノード。既存行更新を含む論理書込量で、物理DB増分は未測定。

- ＋236案の6列の必要条件を整理。公開transportは39,804 B/block以上、段階8の合意上の保存量は2世代62,150 B以上。旧割当に未決caseが残る場合、元の3用途の段階8と1割当枠が追加で必要。署名前レビューで6列と枠数の制約を表示。I/O、実効verifier予算、実資料を含む保存上限は未採択。

- PANEL close＋236案を公開まで照合。既存161窓の最速公開は開始＋118 DAAで＋119〜120に到達し、最小排他的期限は＋121。152窓がclose後600秒以内。ROLE準備と重なる場合も2件送金・Court保護後の公開搬送余裕は315,394／24,296 Mass。全6列・世代重複と実署名は未確認。

- 第2工程で、共同ReadyとEXEC closeを通る163窓をOriginal搬送まで投影。PANEL close＋228 blueでは既測CPU推論267.188秒を確保できる窓が0。＋232／＋236では各161窓で確保、残り2窓はclose欠番。＋236案のPANEL公開期限とROLE容量の照合を続ける。

- 第2工程でEXEC closeの正確なblueと排他的な公開開始DAAを署名前レビューに接続。共通190開始点のうち共同Readyまで条件を満たす163窓すべてで＋220 blueのcloseは＋110 DAAより前に存在。実登録・freeze署名・公開は未確認。

- SCHEDULE Readyを既存workerの永続outboxに保存し、再送には最初の署名bytesを使用。復元時は席・round・計画期限・選択枝上のVSS終端と暗号化shareを再照合。未保存、破損、別枝を区別する。workerでのround発見、資金付き搬送、再起動実走は未完了。

- SCHEDULEのReady署名準備で、4席のVSS公開終端をNodeと同じ受理履歴から復元し、本人のcross-check・complaint・訂正shareを照合。roundと席に結合したjournalへの暗号化保存後にML-DSA-87で署名し、tip・import世代と生成packetを再確認する。通常workerからの呼出し・搬送と実行試験は未完了。

- 第3工程の独立SCHEDULE準備で、呼出元から渡されていたdealer終端を、選択枝で受理したVSS取引から4席分再構成するよう変更。交換・complaint・reveal・consistencyの境界を事前計画に固定し、VSSとReadyの合計走査量を制限。未発効codecの変更。署名worker・公開設定・実行確認は未完了。

- Finalのオンライン署名前準備でも、同期済みテンプレートから候補DAAを取得する。EXEC証明・元期限・原資予約の検査は署名前と再送前で共用。署名前の本文入力は既存の明示ファイルを維持。構文・差分確認のみ。

- 第3工程で、公開Finalの署名済み送信前検査も候補テンプレートのDAAで行うよう変更。EXEC closeとOriginal本文は選択枝の保持資料を優先し、欠落時はブロックRPCから取得して共通Final検査へ渡す。公開Finalの実送信・prunedノードでの実行確認は第5工程以降。

- 各段階＋2案でVSS条件を満たした166窓の共同Readyを再検査。EXEC freeze＋220 blue、公開開始＋108 DAAで86窓、＋110 DAAで163窓に候補あり。残る3窓はReady境界または搬送blueの欠番。署名前の履歴レビューにNodeと同じ両時計条件を追加。

- IBM選択枝512ヘッダーでPANEL先行準備の日程を再評価。最大件数1件/blockで、固定VSS終端と搬送機会をともに満たすのは共通190開始点中、最小幅0、各段階＋1は154、＋2は166。最小幅案を署名用の推奨から除外。署名前のRPC計測に候補日程の境界欠落・搬送機会検査を追加。

- 2送金保護案でPANEL→EXEC→ROLEの準備日程を試算。公開搬送の下限は94,407／249,108。EXEC・PANEL準備だけ逆順にすると共同ReadyとPANEL訂正が重なりtransient上限を5,956超過。署名前レビューに原因となる段階とblue・DAA位置を追加。相対日程は未採択。

- Courtと通常送金1件／2件を保護した場合のVSS公開4段階の下限を各用途48／96 blueと算出。既存193ヘッダーでの到達中央値62.32／123.80分。後者は2用途の公開VSS同時予約不可。容量レビューに各窓の収容数と下限を表示。採択値は未設定。

- 第2工程の後継計画レビューで、多世代の資料保持と前任ROLE公開・後継blueピークを合算して6列を検査。通常送金2件を保護する案のTB1上限は409,801／273,404、1件案は428,799／303,716。実計画の採択と実署名は未実施。

- 第2工程の通常処理保護を、旧Court 1件と標準送金1件／2件の形状で試算。候補71,201／196,284と90,199／226,596（compute／transient）を比較し、署名前レビューに実partitionでの収容数を追加。未採択。

- 第2工程進行中。既存193ブロックから、TB1下限を常時専有すると同じブロックに入らない取引を3件確認。最大超過は41,108 transient Mass。全48取引のwireを配備版と照合し、超過3件を含む42件は旧席準備、6件は旧licenceと確認。この標本にCourt搬送は含まれず、旧義務の操作上限と期限から別途保護量を求める。選択親でつながる193ブロックの54個の42 DAA窓では、TB1下限とCourt最大形状1件がtransient上同居できる機会は各72〜75件。DAA 23,689で21件の元時計を同一tipで取得。全件turn 42、進行中Court/DA sessionは0件、7件はvoided。両Mass列およびV11操作別予算を照合。単一Court搬送の保護量は仮定した形状で52,203 / 165,972。templateは実選出carrierのMassのみを控除し、未使用TB1予約は通常取引に利用可能。標本48件でselector Massを照合。通常処理を同時に保証する保護量の採択は未確定。[容量の採択資料](docs/evidence/palw/testnet12-tb1-capacity-adoption-review.md)。

- MinerとOriginal受付は登録時の同じticket_qualifiesで判定し、target同値を拒否することをソース照合。G14承認・不一致notice・Court資料応答は送信時に直前tipのDAAを使っていたため、Originalと同じ同期済み候補テンプレートのDAAで元期限を再検査するよう修正。Rust構文と差分確認のみ。実送信・Finalは未確認。

- SmolLM2初回bindingの署名前レビューが返したselectedTipを通常CLIの資金選択・previewに渡し、送信時は再審査したtipを実RPCで各broadcast直前にも比較する。tip変更時は予約を維持して再審査。CLIと運用例の構文・差分確認のみ。実送信・ビルドなし。

- IBMの同期済みtestnet-12でvirtual DAA 23,704、照会前後のsink `7c579b35119f0341a282805b9241da5262e00271e43674e49d7a31eac6d696e758ebabc127468a56e88103c74484dc94d66cb7aab9556ca38c9294a2e08faca8` が一致。SmolLM2認可用の承認済み2 outpointは登録者script・額（6,081,608,351 / 243,264,334,061 sompi）が一致し、両方とも未消費、照会対象mempoolに競合なし。binding署名前レビューも開始・終了時のsinkを照合し、同じ親を持つ兄弟tipへの切替を検出する。Python認可・予算試験25件成功。署名・支出なし、市場移行とMAD2認可は未成立。

- SCHEDULE Ready票の準備履歴でもfreeze・releaseと同じヘッダーhash・本文Merkle root検査を使用。選択枝の受理位置と照合した有入力のlifecycle取引を対象とする。同じヘッダーのまま本文が欠落した場合の回帰ケースを追加。構文・差分確認のみ。

- 工程2・3のSCHEDULE期限を既存193ヘッダーで比較。release開始をfreeze＋7 blue、期限を開始＋5 blueとした最速モデルは共通183窓すべてに収まり、中央値795.673秒、600秒以内0窓。実収録とパラメータ採択は未実施。旧RFC-0055 §5（6eee79eda）もRateClockのorigin・認証規則をactivation recordに委ねており、現行I17へ移せる具体式の根拠にはならない。

- RFC-0014 §3の公開先行期間0を明示設定した場合に、設定検証器だけがprofileを拒否する不整合を修正。公開と割当の署名slotは別々に検査し、正のpermit寿命を維持。設定fingerprintと境界の回帰ケースを追加。稼働presetは未変更。現行RFCはRateClockをparentとprofile更新則に結び付けるが、testnet-12向けのミリ秒への具体的な変換規則は今回の照合では特定できていない。

- SCHEDULEの送信前集約で、変更前は1席の破損packetで他3席も破棄し、各dealerに総matrix予算を渡していた。席別認証と受理側と同じdealer別予算を使い、有効な3席が収まる場合はその組を搬送する。予算27/26と破損1席・2席の回帰ケース追加。構文・差分確認のみ。

- SCHEDULEのfreeze署名者とcertificate受理側でReady終了・公開開始の境界検査を共通化。freeze・release取引とも選択枝の受理位置、入力、実ブロックのMerkle rootを照合する。境界ケースを追加、実行未確認。

- 第3工程のSCHEDULEで、選択枝で受理されたfreezeに対する3〜4席のML-DSA-87公開shareを検査し、席順のTB1REL01本文にまとめる処理を追加。通常workerからの資金付き送信、収録、実reader、実行試験は未完了。

- 第3工程のI17。1つのfreeze blockで同一workを異なるroundのcredit集合へ重複登録する入力を、各集合のcommitmentが正しくても拒否。現行形式のsnapshotでも解放後のlockから同じ重複を検出し、別blockの再予約を区別。回帰ケース追加、実行未確認。SCHEDULE専用RoundRef・FreezeIdと既存の署名済みrelease集合のcertificate検証を接続。producer/validatorはfreezeに束縛されたseedを要求。事前準備用RoundRefから、roster・Ready票によるqualificationと公開時のrelease照合を接続。Ready票用の選択枝readerを追加。受理済み取引のindex・ID・受理位置を照合してqualificationを検証する。release batchも選択枝の取引受理・公開位置から引き、署名票から再構成したcertificateをcoinbaseと照合するreaderを追加。certificate候補の選択親・予定blue scoreからcoinbase markerを組み立てる関数を追加し、受理側と再構成処理を共用。heartbeat templateにprofile有効時のSCHEDULE marker照会を接続。既存markerを優先し、候補の親・blue scoreを再照合。CloseHistoryにinstanceのacceptance data読取を接続。Ready窓・資源参照・公開窓を元計画とともにRoundRefへ束縛し、certificate生成と検証で同じ期限を再計算。SCHEDULE安定化の受理記録・3辺/blue差3/DAA差1と元4席中3署名を公開前後共通の再構成経路で照合。署名準備時に選択tipの未公開freeze行・正規席鍵・確認深度を照合し、network/世代/round単位の永続ロック後に署名する関数を追加。同じ選択tip・import世代と準備済みrosterで3票を集約する関数を追加し、Nodeと個別票検査を共有。署名前にReady終了・確認3辺・証明搬送・受理が元の公開下限に間に合う最小blue差を検査。share署名関数で受理済みfreeze・公開窓を照合し、投票外の席も同じfreezeに拘束。公開本文digestの永続ロックを追加。観測tip後に搬送を開始するため最短公開幅は4。workerからの起動・投票交換、独立VSS、元計画・公開候補を解決するCarrierHistory本体は未接続。

- SmolLM2 の初回 PALWART3 結合先としてユーザーが root `2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be` を採択。未署名bindingを正本へ保存し、運用試験に使用。市場移行の発効、登録者署名、公開台帳での受理は未実施。

- IBM の同期済み testnet-12、DAA 23,684（前後同一 sink `feb6f19dad4fdb1d0ca5dad468fd55155aac2552b5a37b64931e710e7ed94651bf86a9d93acafeb619b7183d6b74895e775ed96c39309c755573e0ee397cc6dc`）で再照合。配備版 getPalwProducerFacts が SmolLM2 に TIR_CLASS_CONTAINER_UNBOUND を返した。attempt の判定は登録クラスの選択状態に PALWART3 結合行が存在しないときのもので、未結合を確認。旧 BASE executor :5 の全 claim（truncated=false）を23,593の非終端一覧と比較し、同一21 ID・同一段階、openCourts 合計0。内訳は provisional 3、panel_bound 3、receipt_licensed 15。将来の Court 保護 Mass はこれだけでは決定できない。

- TB1 再始動ツールで保護量未入力をゼロとして署名資料を出力できたため、既存 Court・通常処理用の両Massを指定してから出力するよう修正。試算と既存署名の検査は独立。

- seat7 の getServerInfo で 26314 は未同期（DAA 19,224）、26354 は同期済み（23,683）。SmolLM2 の資金準備・受理照合と MAD2 CLI の profile 確認で同期状態を検査。Python の対象16試験成功、Rust は未ビルド。

- DAA 23,682 の対象4ノードで配備 schedule ID と264項目の一覧を照合。市場移行境界は応答に含まれず。seat7 の別サービスを区別する RPC ポートを [MAD2 運用手順](docs/devnet/palw-testnet-mad2.md) に記録。

- SmolLM2 の公開登録 manifest に元の投票用 mad2TermsHex を含め、承認済み運用ツールから登録・投票準備に同じ資料を渡せるようにした。rollout 原本と正本の公開抜粋は各々の SHA256 を固定。運用回帰15件成功。公開台帳のコンテナ結合状態は未確認。

- IBM DAA 23,681 で SmolLM2 のクラス・inventory 一致、MAD2 委員未登録、YES・モデル別配分行・市場なし。配備版の照会ではコンテナ結合を判定できなかった。mad2-admission の選択状態に TIR inventory と実際の PALWART3 結合 root・成立 DAA を追加し、同じクラスの結合前後を比較する回帰ケースを追記。Rust 試験・配備は未実施。

- SmolLM2 の委員会登録 CLI が読み取る[公開 manifest](docs/evidence/palw/testnet12-mad2-enrollment-public.json)を保存。IBM の DAA 23,680 で MAD2 plan ID と一致。MAD2AU01 の 20,980 bytes は旧計画と割当 terms に分解し、専用 domain の割当 digest を旧計画の commitment と照合した。version 1、epoch 0、f=1、異なる4鍵。旧TB1と鍵集合が一致し、権限は用途別の割当で判定する。登録・投票・支出は未実施。

- TB1 初回復旧の[旧計画公開 manifest](docs/evidence/palw/testnet12-tb1-predecessor-public.json)を rollout の委員会公開記録から取得。10,520 bytes の domain 付き SHA3-512 が testnet-12 の固定 plan ID と一致し、旧4席の ML-DSA-87 公開鍵を席順に照合した。後継計画への3署名は未取得。

- 受賞原資の BFT 役務照会を決済 fold と照合。原資 DAA で BMR1 policy・期間・計画を選び、元の委員会と支払先を検査する。旧契約は従来の期間を使用。受賞証跡19件とSmolLM2売買証跡13件の Python 試験成功。Rust reader のビルド、実台帳の決済・売買は未確認。

- V11 適用時の旧BASE単発申立てを合意コードと照合。想定57,677 BはOneMoveのobject上限34,000 Bを超え受付不可。1入力1釣銭なら単一申立てのtransient上限165,972。session・通常処理・既存Finalの異議予約は別途保全する。

- IBM の同期済み testnet-12（選択tip DAA 23675、照会前後同一）で MAD2 委員会未登録・SmolLM2 未認可を確認。TB1HCR01 の予約式と既存 carrier 形状から、公開窓を分けても既存Court・通常処理へ残せる transient Mass は最大250,892と算出。旧BASE契約との適合と採択値は未確定。

- SmolLM2 の投票 CLI は、選択台帳から開いた ballot と依頼の commitment を署名・手数料付き組立ての前に照合する。manifest の policy/version は元提案と照合し、委員交代後に新しい委員会を参照して元提案を拒否する重複判定を除去。Rust のコンパイル・実署名は未実施。

- MAD2 委員交代後の SmolLM2 有償認可照合を修正。RPC は提案・決定の元 anchor に固定した委員会を返す。投票前照合、YES の照合、5取引の手数料監査でこの委員会を使用し、旧応答は従来の commitment と掲載取引で検査する。Python の認可・予算試験23件成功。Rust ビルド、公開認可・送信は未実施。

- 初回 TB1 後継計画の署名前レビュー・公開 carrier 容量の Python 回帰試験 46 件が成功。期限切れの拒否と packet 未作成を検査する試験の旧診断文を更新した。ML-DSA-87 の分離署名は試験鍵で検証。公開網の旧席署名と有効化は未実施。

- 初回 TB1 の署名前に使う Python の RPC preview でも、署名 CLI と同様に testnet-12 の genesis と同期状態を照合する。別 genesis・未同期を拒否する回帰ケースを追加。署名取得・台帳適用は未実施。

- MAD2 委員交代・投票後の証拠受付（元枝 8edd9bccd）を既存の BMR 役務計画と統合した。公開 evidence_window_daa と定足数喪失時の恒久回復規則は未確定。
- aux212/C03 の原資付き permit は cold 復元時に Original または旧認証 Final の責任期限と照合する。旧 MOE3PAY1 の残余は元契約のまま。公開 burn 開始 DAA は未設定。
- 別実装の I10〜I13（基点 3d2788820）は公開 HEX64 経路へ必要部分を移植した。既存の監視 worker、証拠分割形式、BMR1 の回収を維持し、固定 Qwen の私設 wire・別の回収キューは追加しない。資料供給者の署名、取引ごとの中継 Mass、選択枝の資料による IBD 応答を統合。生成・ビルド・実機試験は未実施。

- I10〜I13 の監視 worker、資料要求・供給、反証の分割搬送、Court 裁定と責任 lot の回収・保持を I16・I17 の当選受付・容量予約・ExecCredit と統合した（統合 48c451825、受領側補完 7ea4ac7ee・fbfff5057）。公開 profile は無効。ビルド・実働試験は未実施。同一 Claim の公開 Final・決済、restart・reorg・IBD は未確認。

- Ready締切照会の履歴読取を修正。現在tipで取得した一回限りの認可が締切と同じ選択枝の交換開始以前にあることを検証する。現在tipの4席のlease・担保lot・未使用UTXOを照合し、該当用途の予約IDを締切時のReady票と分けて返す。実容量の予約・資料可用性は未確認で、PREPARED判定には含めていない。

- custody CLIの fund-ready は指定した終端block・署名席・保管share・worker生成本文を照合し、round/dealer/席ごとの本文を永続予約して署名する。指定したtestnet手数料入力と上限で掲載用取引を作る。実鍵による作成、送信・包含は未実施。

- 締切ブロックまでの選択枝を一度読み、4 dealerのVSS終端と署名済みReadyを照合する参照経路を追加。getPalwFenceScheduleのview=tb1-successor-ready、key=用途/締切blockで各dealerの署名席とQを取得する。RPCの走査上限は1024 blue、合意規則の上限ではない。定足数成立の実測、資源予約を含むPREPAREDは未確認。

- 後継Readyは選択枝のVSS終端、全peerの照合、必要な異議の包含を確認し、訂正済みなら訂正行のshareを採用。終端anchor・transcript rootに束縛して暗号化保存・再読後に未署名Readyを用意する。実署名・掲載・定足数成立は未実測。

- 後継席のConsistent判定をholder workerに接続。選択枝の訂正終了cutで、全私信、自己異議の包含、共同異議の解消、自己訂正の有無、他席の訂正値を照合し、条件成立時のみ未署名本文を保存。実署名・包含・Ready未実測。

- 後継dealerの訂正本文生成をholder workerに接続。選択枝のcomplaint終了cutまでの署名済み異議を読み、原多項式と申立席の評価値が食い違う場合だけ当該席の行・列を未署名で保管する（Protocol 5.6 round 4）。実署名・包含・Readyは未実施。

- 後継VSSの公開phaseに専用tag/contextとML-DSA-65署名検証を接続。custody CLIは交換終了ブロックのhash・blueと3相手の相互評価を確認して不一致分の未署名異議を出力する。署名送信、訂正・Readyは未実測。

- 後継workerで各dealerの行・列の相互評価値を用途別認証通信で交換・永続化する処理を追加。custody CLIに各用途で一致した件数、照合不能・不一致の(dealer, peer)を出力する。実通信と公開complaint・訂正・Readyは未確認。

- 後継dealer通信をholderサービスへ接続。専用holderディレクトリの successor-peers.json は slot（0〜3）、peers（4席順のIP:port）、successor（認可対象ID）を指定する。lease-{slot}.borsh、channel-{slot}-{EXEC|PANEL|ROLE}.pub、ローカルのchannel-{用途}.seed、storage.key、準備済みcustodyを使用。確定済み認可と交換期限を確認して送受信する。稼働ノードでは未設定・未実行。cross-check以降は未接続。

- 後継VSS受信は行・列をround・両席・leaseに束縛して暗号化し、ファイルとディレクトリの同期後にACKする。同一再送は照合し、不一致は拒否。custody CLIで各用途の開封可能なdealer席を表示。実通信、相互照合、Readyは未実測。

- 後継dealer配布用ライブラリを追加。各leaseの用途別通信鍵を検査し、認可済みRoundRefと受取席座標から専用のrow/columnを既存ML-KEM/ML-DSA-65通信路へ渡す。受信側の永続保存・worker接続と実網配送、cross-check・Readyは未実施。

- 後継dealer用の provision/check を追加。指定ヘッダーのcommitmentと台帳receipt、後継席ML-DSA-65鍵を照合し、3用途の多項式を独立生成・暗号化保存する。再開確認は既存材料を読む。実鍵操作、ビルド、席間交換・VSS成立の実測は未実施。

- 初回後継のEXEC/PANEL/ROLE別RoundRefのencodingをRFC-0006 §9.1に記録。署名依頼CLIと認可済みreceiptのcommittee RPCに接続。独立したVSS秘密材料の準備・交換と公開testnetでの照合は未実施。

- TB1復旧署名依頼CLIは公開lease条件4件と用途別日程から後継計画・rosterを組み立て、重複担保・予約と期限の不整合を事前検出する。現行holder workerの起動は旧bootstrap用ML-DSA-87・2用途に固定されており、後継ML-DSA-65・独立ROLEのVSS経路への接続が残る。実署名・公開なし。

- 登録済みHEX64の公開Courtと操作CLIにTraceGeometryを接続。指定したタイルの開示をTicketまで認証し、登録プログラムから導出した配置と照合する。位置レコード単独の開示でも、Trace rootへの所属を確認してからタイル数、decisionの有無、最終層carryのReadout開始位置を照合できる。ビルド・公開testnetでの実行は未実施。

## 稼働Hotfixでの新規Claimと既存予約（2026-12-02）

- SmolLM2の未署名bindingをDAA 23,078の4台照合済みstateに対してnative関数で検査。既存bindingなし。登録済みprogram・tokenizer・inventoryと候補rootが一致、1,330,311 leaves。署名対象digestはSDK出力と一致。Active登録者bond :1の公開鍵とIBMローカル鍵から導出したtestnetアドレスも一致した。初回bindingのroot選択を照会中。証跡 smol-container/chain-binding-preflight.json。
- 旧ReceiptLicensed 13件すべてについて、受付ブロックの実headerをIBMから取得しhashを再計算。DAA 23,078のroot検証済みcarriage、受付時点のnonce・prefill規則とBASE-0 backendでMac上で個別に再実行し、execution/trace/outputの3 rootが13/13で一致。全13件はfreePrompt=false、workLeaves=0でクラス単位の価格を使う旧attempt。葉数比較は契約の要件外。4台とも同じ選択header 9b987c7b…で親のstate rootとcarriage長が一致（audit-state-four-nodes.json）。監査署名・台帳送信は未実施。証跡 legacy-audit-replay.log。
- DAA 23,081のvirtual UTXOを照合。IBM seat1の初期fee outpoint :42は使用済みだが、既存journal先頭の 5c2ac695…:0 は未使用の2,776,218,151 sompi。旧unitの署名鍵ファイルとround journal（4,904,004）が存在する。4ホストのkaspadプロセス引数に同一bond :1の指定は見つからなかった。別の適格席 :6 はSeat 7ホストの補助ノードでDAA 19,224・未同期。seat1再開には監査とround署名が伴うため運用範囲を照会中。隔離reorgは正規DAA 22,920のヘッダー同期を終え、受信側が53,046 bodyを要求した。
- DAA 23,078の選択親40472711…のcarriageをblock hashで固定して取得。nativeのinto_state_v3で公開state root 722aeecd…を再構築し、実装のaudit候補選出を全8 bondに適用した。旧ReceiptLicensed 13件は全件2受領中1。稼働署名席0/5/7に候補0、席1/2/3/4/6には各13件。95ホストの稼働ノードにはbond・fee指定なし。IBMの旧seat1は11月3日にOOM終了。旧unitをそのまま再始動せず、現行Hotfix・単一署名者・手数料入力・過去の役務journalとの対応を確認する。証跡 audit-candidates-final.log。
- Mac Studioで登録済みQwenの1,799,359,436バイト全体をハッシュし、実推論記録のSHA256 b73600cf…と一致。BASE-0の正式codec順に読むと PALWB0A2、28層・12 query heads・2 KV heads・head幅128（幅1,536）。RFC-0005のQF1は36層・幅4,096。語彙151,936とcontext 8,192の一致だけでは同一profileにできず、TIR用SDK入口もこのartifact形式を拒否する。
- 旧DBの退避元を当時の b0-restore-plan.json と照合し、隔離起動RPCの復元tip（18,441）を固定して再試験を開始。IBMの palw-isolated-tip-recheck-gljwecjy.service、証跡は /var/tmp/palw-reorg-recheck.gljWeCJy。旧DB・正規DBの保存manifestを再照合し、前回の作業コピーを使用する。旧tipは再起動で再現。その直後に旧ドリルの購読名がRPC method not foundで終了した。wRPCの subscribe と VirtualChainChanged scopeに修正し、IBMで購読応答・実通知のmethodとpayload、およびドリル回帰2件を確認。同じ候補の隔離再試験は palw-reorg-subscribe-ba60i1_l.service。合格には元tipの除去と枝切替後の状態一致を要する。
- 4台でDAA 23,075のTB1 pinとMAD2登録payloadのSHA256（55736eec92727523172fba223d8d451dc401dc04994dee5ff5c942f124873a23）が一致。23,076で4台ともauthorityEnrolled=false。MAD2の既定roster登録はTB1準備時刻の判定を通らないが、稼働版は旧市場があるgenesis classの登録時に移行が必要として拒否する。後継TB1の認可とは別に扱う。
- IBM候補 bda35594e2a0b5d71fa9ae58fca63cc0e213e1ba の埋込・SHA256（2825bcb2e0cb7ab1c44a66a2cf7b11b2cf89da4996dace974413d8008c14c3b3）検査成功。隔離reorgはpeer接続前に受信DBの開始sinkが予定24161fc7…と異なる7632e597…（DAA 18,441）で終了1。受信DBと元のforkの対応を再確立するまでreorg成功とは扱わない。
- IBMの同一tip（DAA 23,075）で全7登録classと非切詰めのepoch配分を照合。配分行はBASEのみ（352,000,000単位）。有償EXECが要求する固定class 64b927d0…は7件中0件。旧予約21件を同じClaim IDで再読するとvoided 4、PanelBound 4、ReceiptLicensed 13、Final 0。Qwen producerの同tipでの拒否理由は依然Court 21/21。旧予約の終端数から現在の空席を算出しない。証跡 final-path-review-23075.json。
- DAA 23,031で4台の選択tip・配備SHA256が一致。登録済みSmolLM2の実推論と別プロセスでの再実行は出力2 tokenと位置別記録が一致した。DAA 23,034の登録者bondはActive。元の登録を保持する検証用PALWART3の未署名bindingまで作成。永続結合と新規Claimの送信は未実施。
- 既存予約21件はすべてBASE classの旧契約。DAA 23,035でFinal 0、PanelBound 7、ReceiptLicensed 12、Provisional 2。Provisional 2件にはpost-commit seedがなく、backstop DAAは23,521と23,552。PanelBound 7件はapproval basis 0、receiptのphase期限は23,049が4件・23,521が3件。ReceiptLicensedの12件はbasis 1。全12件でopen Courtは0件、phaseDeadlineDaaはnull。配備版palw_claim_phase_deadline_v1はこのphaseで監査受領数が未達のときに限りnullを返す。旧契約のcapacity auditがFinal前の未達条件である。旧Gate Cの認証は全21件pending。
- 登録済みSmolLM2の実artifactをSDKで開き、配備版と同じ `ReadoutBinding::from_step_space` に渡した。語彙49,152・context 512・24層に対し固定QF1は151,936・8,192・36層を要求し、`QF1 vocabulary, positions or depth differ` で拒否。コンテナ結合の署名と有償Readoutの採択は別工程。RFC-0004 §2・0007に従い対象モデル用descriptor、checker、資源上界を結合し、BaseCompatibleの検査とBFT決定に付す。
- Claimのindexed sweepとcapacity audit待ちを表示する変更 `314a524c8` の署名・Final回帰1件が成功。配分係数は `750e13ad1` で確定epochの適用規則と旧tier参考値を分けた。切替境界回帰1件成功、統合後のRPC serviceのoffline cargo checkも終了0。実網への有効化前。
- 配分epoch 6の開始22,720はcommon admissionの切替22,760より前。配分はBASE classの1行のみ。DAA 23,037でPanel席と対象producerから取得した異なる10 bondのcapital-assignmentは全てeffective/pendingなし。検証者側の資本・過去epochの全bondは別集計。Qwenの現在値はauthorized=true・effective YESなし、SmolLM2はauthorized=false。両方の受付には固定TB1計画の期限切れ、登録済みQwen・SmolLM2と有償EXECの固定class/descriptorの不一致が残る。次epochの配分は未観測。

## 現行仕様に合わせた試験条件の棚卸し（2026-12-02）

- [Markdownの適用範囲](docs/maintenance/markdown-inventory.md)、[20組の設計要件](docs/devnet/palw-testnet-spec-audit.md)、[Rust試験の受付契約](docs/devnet/palw-rust-test-contracts.md)、[有償ドリル・CIの期待値](scripts/drills/PALW_TEST_ORACLES.md)を全担当の検査入口とする。静的分類と実行結果を別々に記録する。
- 新規の有償ドリルはproducerのネイティブ判定とモデル別配分を確認する。epochのproduced/budgetやregistryの席数からClaimの可否を推定する旧ゲートを削除した。ExplorerとSDKにはprofile別の診断を使用する。既存契約の責任・支払、旧wireと履歴の再生試験は保持する。
- G14では実際のOriginalの署名者と、別に採掘bondがある場合のproducerを選出候補から除けることを検証する。既存の固定行には登録ownerの公開鍵がなく、pruned nodeは旧bodyの取得を保証できない。既存cutから新しいrowを書いて過去のcommitmentを変える案は採用せず、将来の切替と旧履歴の再現性を実証するまで配備を保留する。
- 文書・診断の修正を理由に配布バイナリを作り直さない。必要な対象試験を終え、実装と仕様の未解決事項を閉じたcommitを最終候補とする。

## testnet-12 PALW 実証

基準 main は `f010b24a0276b3219ec3324cc80a8c001664cc84`。Hotfix のタグ対象からの差分は AGENTS.md、GOALS.md、PLANS.md のみ。ノードの配備記録は次節を参照。作業は仕様・BFT・旧経路の照合から開始し、Claim・市場・運用の担当を順次加える。主担当が統合、試験、配備、実取引を管理する。

2026-12-02 04:29 JST、IBM で候補 `bda35594e` の初回 release コンパイルが 125分04秒で終了。後段の埋め込み commit 検査でサービスは終了コード1となった。独立クローンの detached HEAD を `utils/build.rs` が解決できず、full/short hash が空だった。初回出力は隔離し、同じ commit のローカルブランチで再ビルドを開始した。再試行の Cargo 出力で full hash `bda35594e2a0b5d71fa9ae58fca63cc0e213e1ba` を確認。最終実行ファイルの digest・埋め込み照合と実台帳試験は別途記録する。

2026-12-02 01:04 JST の監視で node0 の DAA は 22,927。旧モデルレジストリのQwen readiness表示 4/7、配分 epoch 6 の残枠 0/1,000,000、Court 21/21。次の配分境界は 23,440。G14の割当、配分、Court を個別に追跡する。

DAA 23,020 のIBM実測では、同一Qwen classの `getPalwClassPanelStatus` は `G14PanelOne`、panelSize=1、requiredReadySeats=0、selectedPanelSeats=0、activeAssignments=0。対して `getPalwModelReadiness` の3/7は旧レジストリのHeld・復帰用の数値。RFC-0008の新規Claimではproducerを除く適格な1席の選出と完全再実行・承認を確認する。7席への到達を合格条件や受付拒否理由に数えない。DAA 23,019で観測した新規受付の拒否理由はCourt枠21/21であり、配分残枠は別途0だった。

[4台の基準観測と委員会計画](docs/evidence/palw/testnet12-palw-baseline-20261202.json)。DAA 22,929 の MAD2 authority は未登録。Qwen の effectiveAdmissionYes は null、MOE3 市場は未生成だが、旧市場には実残高がある。RFC-0016 に従う残高・LP・端数・供給の移行照合が必要。SmolLM2 の同じ RPC は authorized=false。公開 manifest の plan ID と assignment digest を生 bytes から再計算し、enrollment payload と4席の公開鍵順序を照合した。

TB1 初期準備の候補には blue score 107,017 かつ DAA 22,950 未満が必要。実測した selected parent は DAA 22,918 / blue 106,033 から DAA 22,930 / blue 106,058 までだった。4台が認証した境界は DAA 22,949 / Blue 106,097 → DAA 22,950 / Blue 106,098。元の準備窓は満了した。RFC-0006 §9 の新材料・新roundが必要で、公開計画の確定権限は現行仕様に未規定。[4台の境界ヘッダー記録](docs/evidence/palw/testnet12-tb1-bootstrap-expiry-22950.json)

[20組の仕様と実装の対応表](docs/devnet/palw-testnet-spec-audit.md)と[旧経路の整理記録](docs/devnet/palw-testnet-legacy-routes.md)を作成。有償ドリルの旧 Gate C/Court・市場 seed の生成を除去し、540件の Python 回帰が成功。DNS signer と独立 sidecar の新規生成入口を除去した。公開コンセンサスの切替は別工程。

4台の同一 child ヘッダーが認証する DAA 22,933 の親 state を全ページ取得した。全台の3,106,829 bytes の SHA-256、UTXO commitment と PALW root が一致。配備済み Hotfix の core ライブラリで carriage を復元し、全7クラスのうち旧市場の実体は Qwen と base の2件、holder は各1件と確認した。Qwen は在庫311,587・保有10,000・retired 178,413、base は241,077・198・258,725。各市場500,000 POSITION の保存式と8桁換算を個別に照合した。[全保有者、旧claim、4台のcommitment](docs/evidence/palw/testnet12-palw-market-precut-22933.json)

DAA 22,940 の同一 tip で [Court 予約21件](docs/evidence/palw/testnet12-court-reservations-22940.json)を個別に読んだ。予約の hard deadline は31,613〜32,921。期限当日も予約に数える。台帳の各 claim が現状のままなら配分境界23,440で空席は生じない。Final・void など正規の状態遷移により先に解放され得る。

Mac Studio の [Qwen 実行と独立再実行](docs/evidence/palw/t12-genesis-qwen-a16-local-replay-2026-12-02.json)で、既存 FreePrompt の5つの commitment と保持資料1,230,107 bytes が一致。現在の公開プロファイルに接続する FOW1 descriptor とモデル固有の Readout は未確定。SmolLM2 は登録済み artifact をローカル worker が開けたが、実台帳の MAD2 YES は未確認。

統合ブランチでは、MAD2 新規認可と旧 DNS 退役の将来切替、公開 TB1 holder、Pruned 再取得、MOE3 の資金用 template・残高照会・署名付き売買 CLI、旧 FreePrompt 新規受付の終了を実装中。将来切替 DAA は未設定。統合した Python 回帰544件と市場の準備席 UI テストが成功。Rust・実台帳検証は対象 commit ごとに記録する。

統合候補には署名付き旧POSITION引換、認証済みgenesis市場の段階移行、MAD2相反quorumによる新規権限保留、旧Kernelジョブ・receipt・Gate Cの新規入口閉鎖を取り込んだ。新規切替は公開設定で未指定。旧保有者の認証、未決債務、移行の可逆性を検証中。

IBM上の `f246652a1` のTB1 fixture検査は旧ML-DSA-65呼出しによる型不一致20件で終了101。`e7a4156e4` で修正した。統合版 `3e4e85113` のバイナリ型検査は、遷移フィールド追加に対するネイティブ資源走査の不足で終了101。`b3c59a0e7` は新フィールドと引換enumの走査を追加。修正後のビルド、実台帳再生、配備の成功判定は保留。

IBM の `b3c59a0e7` で `cargo check --locked -j2 -p kaspad -p misaka-cli -p kaspa-pq-validator --bins --features kaspad/private-integration-clock --example tb1-ready-fixture` が成功。journal SHA-256 は `2a69de468806cc6b8c9e5abfe24152c82cb75c09afe012040f34ba54a93ef6ca`。Python 回帰は `07020eea9` で546件成功、ログ SHA-256 は `8f2570bdf7d258d5270bc762a4a1a00c0c2d51fb5c52d51652fe4bb5b5a5d9e2`。Rust テスト全体と最終候補の配備判定は別途記録する。

Mac Studio の [SmolLM2 1.7B 実推論](docs/evidence/palw/t12-smollm2-instruct-local-replay-2026-12-02.json)でも、登録済みartifactを別プロセスで2回開き、実出力、5位置のtrace rootと16,384 bytes のReadoutが一致した。生成3.111秒・再実行3.066秒。公開FOW1の認可と照合するdescriptorは未確認。

[DAA 22,933 の移行試験](docs/evidence/palw/testnet12-22933-migration-regressions.json)をLinuxの `da923f485` で実行した。実台帳のコピーで15件のjournalを適用・逆適用・再適用し、両方の状態rootが一致した。Qwenの旧名義10,000 POSITIONを保存し、baseは未決21件があるため移行待ち、同じ旧名義の198 POSITIONと全claimを保存した。署名付き実取引は送信していない。関連回帰は227成功、失敗0、グループ内ignored 2件。実carriage試験は明示起動で成功した。

配備候補 `bda35594e` 自体でも、Macのcore 229件、EVM 22件、validator 1件が成功した。coreグループのignored 2件は個別に起動し、実carriageで同じ移行rootを再現した。資源probeはbaselineとone-parentで成功。署名・旧市場の選択親に関する5件と、実行形式・ログのdigestを[配備候補の試験記録](docs/evidence/palw/t12-mac-market-bda35594e.json)にまとめた。

### 完了チェックリスト（1/15）

- [ ] Qwen の epoch 更新と Court 受付枠
- [x] 現行 ADR・RFC の全経路一覧（静的照合）
- [ ] 不要経路の削除
- [ ] MAD2 統一と旧 DNS/BFT 廃止
- [ ] 全現行経路の回帰試験
- [ ] 最終候補の4台配備と同一 DAG 点の commitment
- [ ] 実 LLM 計算と Claim 受付
- [ ] G14・Court・Final 成立
- [ ] Ticket 当選と PALW 実ブロック生成
- [ ] 4台で受理、一回消費
- [ ] 報酬配分・POSITION への反映
- [ ] POSITION 実購入
- [ ] POSITION 実売却
- [ ] restart・reorg・IBD
- [ ] 監査提出用コード・証跡整理

## 耐量子性修正（2026-12-03、添付版の検証記録）

本節は添付ZIPの基点 f010b24a0 とその変更後ソースについての記録。統合先preでの試験結果は別に記録する。下記の過去のBMR1実測・配備記録は今回の検証証跡として流用しない。

1. アドレスと鍵導出を変更禁止として元ソースを保存し、既存12語復元と4 network prefixの独立固定値を照合する。
2. UTXO要素写像をV1/V2に分離し、V1の全byte契約を保存、V2はfull-input SHAKE256と専用final domainを使う。selected-parent全UTXOの再計算と旧root照合を切替・reorgに接続する。
3. DB v8→v9はmetadataだけを同期更新し、旧行・世代を保存する。V2状態のtagを永続化する。pruning point自身のDAAでimport方式を決め、streamと実表の二重検査を行う。
4. 新規乱数生成を24語に限定し、入力拒否をwalletのclose/storage書込みより前に行う。既存12語のparse、import、鍵導出は維持する。
5. ML-DSA-87の検証backendと固定長検査を揃え、MAD2の共通検証で固定roster/定足数を確認する。TB1 channelの非canonical鍵・再利用確認を追加する。RFC-0006のsuite記載を87に一致させる。
6. 固定Rust toolchainで部品・認証・方式境界・DB・通常pipelineの試験とビルドを実行し、失敗原因を残す。結果は `docs/evidence/pq-hardening-2026-12-03.md` に記録する。

2026-12-04 JSTに実装と選択対象の検証を確定した。Rust試験は重複を除く74件が成功。アドレス関連35ソース比較・7独立固定値、UTXO V1/V2とTB1 contextの参照計算が一致した。kaspad（default EVMを含む）・wallet-core・palw-remote（private-tb1-tirを含む）のcargo checkも成功した。codegenのSIGKILLを受け、17件は同じtest.rsとproduction public APIを使う依存固定の外部projectで実行し、元ソース・検証規則は変更していない。全unit/workspace suite、release build・実台帳・複数ノード試験は完了扱いにしない。TB1とLtHash構成全体の量子安全性の定量的合成評価も未完である。

公開presetの `utxo_commitment_v2` は `None` のまま。公開採用には対象networkの発効DAAの固定、全参加ノードの更新、実台帳replay・複数ノード同期・切替負荷の検証が必要であり、この作業では実行しない。アドレスの変更や旧commitmentの上書きで互換性を解消しない。

## BMR1 最終成果物と4ノード切替

ビルド対象は `e4da2f2d6b834118d8e531dde3e23b0304132dc5`、Linux x86_64 の kaspad SHA-256 は `c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87`。最終バイナリで親 ce4d0ccd から子 a65ac1e5 を選択し、再起動・再投入後も全152,302 UTXOのcommitmentと索引が一致した。最終リプレイの証跡manifest SHA-256 は `48e89aed014c6e730cfda6aacf73c1dbcd38261fc5672bd309e5da85f29bf191`。

配備前調査では全4ノードが旧バイナリで親を選択し、同期未完了だった。4台を協調停止し、旧DB・設定・バイナリと各席の役務を保全した。各サービスを別のappdirに切り替え、実行中のdigestを確認した。

2026-12-02 JST に全4ノードが同期済みを返し、DAA 22,922 で同じ sink `b05eb12f43e4a518…`、ヘッダーの PALW root `c98a570118d58d94…`、UTXO commitment `f19675bae88c98ae…` を返した。全台で障害 heartbeat が selected chain にあり、claim は Final だった。モデル担当3台で Qwen 8K と SmolLM2-1.7B-Instruct を読み込んだ。後者は登録時の変換を再現し、完成ファイルの SHA-256 `23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f`、class ID、inventory root の一致を確認した。

[Hotfix Pre-release](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-full-rfc20-mldsa87-bmr1-22920) のタグは上記ビルド対象 commit を指す。公開後に両 asset を再取得し、配備済み実行ファイルとバイト単位で照合した。DAA 22,923 では全4台が配分 epoch 6、Qwen の利用可能枠 0、次境界 DAA 23,440 を返した。次境界の到達・移行は実測待ち。

## BMR1の配備前検証

| 工程 | 合格証跡 | 現状 |
| --- | --- | --- |
| 成果物の固定 | ソースcommit、差分、Cargo.lock、ビルド設定、コンパイラ、実行形式のSHA256 | ローカル候補 `77bd42164ec6a7562dcf30627e71db6c89e50569` のreleaseビルド完了。SHA256は `625f6aaa4d316835a4164027414bdc3107bf5bc254631c783bb50abd553f0c3f`。報告済みIBM成果物は未照合 |
| 実台帳比較 | 同じ親・merge-set・受理順序・ブロックによる旧版の拒否、修正版の受理、親子の状態差分 | 同じ停止済みcheckpointの独立コピーで旧版の失格と修正版の受理を確認。実heartbeatで対象claimはFinal。通常exposureと元本の拘束解除、他claimの不変、双方のUTXOを照合 |
| 回帰と永続化 | Panel・Producer・Final・Court・slash・期限切れ、再起動・異常終了・reorg・隔離IBDの結果 | 正常再起動・同一ブロック再投入、処理途中の異常終了からの復旧、実差分の正逆適用、隔離2ノードでのcommitment一致を確認。履歴IBDで共通祖先DAA 18,892から旧枝74件を外し、新枝8,295件を選択した時点を確認。履歴IBDも障害点DAA 22,920まで完了。fixtureの索引を修正した後、BMR1対象16件と関連14件は全件成功。追加のexec_v2試験は102件成功、1件失敗、1件ignored。実行ブロックの設定を追加した再試験も102件成功、1件失敗、1件ignored。同じfixtureが過去のEXEC行を新規受付に使い、受付DAA不一致で拒否された。新規受付での拒否と、同じjournalのアーカイブ投影順・所有者を個別に検証するようfixtureを修正。再試験は103件成功・失敗0・資源計測1件ignored。前回失敗ケースの成功を確認し、同じ実行ファイルでBMR1 16件、関連14件、Court・Producer 5件も全件成功 |
| 運用 | DB互換性、復元・混在条件、手動更新手順、明示的な配備承認 | 旧版の失格記録を保持したDBは修正版で再投入しても親に留まった。実台帳の障害直前checkpointからの復元を確認済み。今回の公開段階はHotfix Pre-release。配備・公開は未実施 |

### 実台帳と回帰試験の追加記録

- DAA 22,920の途中で強制終了した隔離ノードを同じDBで復旧し、実heartbeatを再適用した。停止後のPALW状態と差分は正常終了のコピーとバイト単位で一致した。UTXO全152,302件を再計算し、総額1,007,724,449,593,467,540 sompiとcommitmentの一致を確認した。
- 履歴IBDでは、DAA 19,187から19,192までの選択チェーン198ブロックについて、受理された199件のトランザクションの順序が両ノードで一致した。区間末尾の実ブロック、selected parent、merge-set、ヘッダーのPALW rootとUTXO commitmentも一致した。続いて実ブロック本体21,728件を処理し、22,760と22,850の各境界の親子を照合した。受信側は22,920のheartbeatを選択し、両ノード停止後にPALW状態・差分が正常リプレイとバイト単位で一致した。各DBから全UTXOを再計算し、commitmentの一致も確認した。
- 障害ブロック処理後のUTXOインデックスをリプレイ側・隔離IBD側の各DBから読み、両方のvirtual parentと流通量を照合した。流通量は152,298件、1,007,522,006,053,923,528 sompi。全UTXO総額との差額202,443,539,544,012 sompiは市場のsink 4件と一致し、activation sinkは0件だった。
- 修正候補でPanel 74件、資産会計36件、モデル登録・状態遷移18件の回帰試験が成功した。ノード側reorg試験の初回ビルドはEVM限定のテストモジュール参照と署名型の不一致で失敗し、試験本体は未実行。EVM有効での再ビルドはテスト側の237件のコンパイルエラーで終了した。現行署名型との不一致と変数のスコープを診断用の13ファイルで修正し、元の67個の依存ライブラリを使ったテスト対象全体の型検査が成功した。報酬決済・reorg試験本体は元のソースと一致し、EVM有効ノードの隔離試験で2回成功。reorg後の枝Bは支払済み500,000,000 sompi、未払0、poster引落600,000,000 sompi（報酬と手数料）。元の枝への復帰、同一claim再適用、coinbase決済後も報酬と引落は各1回だった。Courtの停止・期限切れ・二重返却防止とProducer期限の追加5件は成功。
- Qwen2.5-1.5Bの8K用PALW資材で実際のCPU整数推論を実行した。20トークンの入力に対して数字4と終端を生成し、1スレッドと2スレッドで各生成ステップのトークンと整数logitが一致した。
- 障害ブロック受理後、Courtの外部申立て予約が21/21から20/21に減った。対象モデルの登録は承認済みで、ready席は1/7、対象bondのProducer担保不足額は0。新規Claimに必要なモデル配分枠は1,000,000単位、利用可能枠は0だった。再登録・再承認は行っていない。

## 旧公開準備計画（当時の実施順と保存対象）

以下の2026-11-25・27の計画は旧devnetの履歴。新規profileの試験選定には冒頭の現行チェックリストとRFC・ADR対応表を使用する。

以下は各見出しの計画に限定した決定である。

## 保存容量管理とTestnet公開完成条件（2026-11-25）

- 作業目標はPALW実装完成、Pruned Node対応、Testnet公開準備。DAA 8602のS3台帳、実受賞、決済途中の状態と対応する復元世代を保存する。
- 容量はピアのDB、Court journalと差分、期限付き資料、ログ、snapshot世代ごとに計測する。共有extentを含む論理量と実ディスク消費を区別し、低容量時は実走を停止する。キャッシュ削除の反復で実走を延長しない。
- pruning・重複排除・圧縮・世代交代は保存台帳と短時間fixtureで検証する。state root、未決着の資料と原期限、pruned IBD、再起動、reorg時の復元、報酬UTXOと決済frontierを照合する。
- Codex単独でTFO3の残決済、TB1、FOW1、QF1、MAD2、MOE2を順次接続する。同じS3の受賞から残決済を実証し、公開対象の通常経路がすべて接続されてから最終総合試験を実施する。途中で新たな長時間試験を開始しない。
- 公開有効化、QF1のREVIEW_HOLD解除、VPS配備はそれぞれ別途承認を要する。

## Testnet公開準備計画の実装・検証順序（2026-11-27 ユーザー改訂）

`testnet-launch-execution-plan.md` の今回の実装では、主担当が Step 1 と全体の統合を進め、Step 2・3・4 は各 1 体のエージェントが並行してコード実装まで担当する。3 担当ともビルドと試験実行は行わない。主担当は各 Step の実装が済んだ時点で `docs/devnet/palw-release-readiness.md` に変更内容と未検証項目を記録する。途中の短時間検証を求める従来の記述には、この計画に限り本節を優先する。

検証用バイナリの作成と試験実行は、Step 5 までの実装がすべて揃ってからまとめて行う。ビルド前に devnet の実空き容量と必要な作業領域を確認・確保し、同じ実装版で各 Step の短時間試験、統合試験、継続負荷試験の順に行う。結果・終了コード・実測値を各 Step の記録に追記し、該当する合格条件を確認した時点で検証完了とする。

## 現行の Archival IBD 用の実履歴

稼働4台の pruning point は DAA 6,350。直前の DAA 6,349 は4台ともヘッダーのみだった。Seat 7 ホストの補助ノード（loopback RPC 26314、観測時 DAA 19,224）には同じブロックの3取引が残っている。同ホストの停止済み旧DBからも当該ブロックの取引行を読み出し、51,095 bytesを保存した。補助ノードの3取引IDとヘッダーのMerkle root、旧DB行のSHA256を[照合記録](docs/evidence/palw/testnet12-archival-source-6349.json)に記載した。Archival受信側でこのブロックの3取引と順序を比較する。この1件の取得だけでは genesis からの全履歴保持は未確認。

## testnet-12 有償Claimのモデル配分（DAA 23,078）

4ノードで一致した台帳root `722aeecd1d9f…` を復元した。資本割当表は全体で0行。現行epoch 6の配分行はBASEのみ。以後の取引・Duty変更を仮定せず同じ状態で次のepochを計算しても、DAA 23,440の配分行はBASEのみだった。epoch 6中に新規の資本割当が受理された場合、seasoning 1により算入は最短epoch 8（DAA 24,160）。実際のepoch 7の観測とは区別する。再現ソースと出力は運用証跡 hotfix-final-live/allocation-census.{rs,log}。

同じ状態コピーで既存bond :1へのQwen初回割当を試算。epoch 6受理・他の変化なしの条件で、epoch 8末（DAA 24,879）の1,000,000単位に必要な割当は342,986,777 sompi。1 sompi下げると999,999単位。所有者のML-DSA-87署名・独立した手数料入力のある取引が必要。実取引は未送信。証跡 hotfix-final-live/allocation-amount.{rs,log}。

有償EXEC closeで、支払い用QF1と投票intentが同じprivate genesis判定を通り、公開testnetで固定instanceの検証に到達する前に拒否されることを配備版ソースで確認。候補では将来のcurrent protocol切替後に限り、有効な支払い用QF1をdescriptor開示検証へ渡す。混在batchの投票intentは拒否し、正規YES、資金、固定instance、checkerの後続検証を維持する。対象試験は public_paid_disclosure_respects_cut_and_excludes_ballot_intent。

SmolLM2の登録済みbinding候補は、標準の単一入力・釣銭1出力のcarrierでpayload 19,374 bytes、compute mass 37,575、transient mass 107,460。稼働版と同じfee式で469,687 sompiを見積もった。署名長を固定したローカル計測であり台帳受理は未確認。証跡 smol-container/binding-carrier-mass.{rs,log}。

DAA 23,091のIBMで登録者自身の成熟済みcoinbase 0004533d…:2（6,081,608,351 sompi）を確認。bondやseat1の署名サービス用fee journalとは別の入力候補。上記手数料で同じ署名形式を使うと釣銭6,081,138,664、storage mass 0。小額候補1,000,665ではstorage mass 3,535,927となり標準上限480,000を超える。署名・使用・予約は未実施。証跡 smol-container/fee-coin-{candidate.json,mass.log}。

有償EXECの分岐修正はcoreのcargo checkが終了0。対象回帰は切替未設定・切替直前・切替後の有償batch・投票混在拒否を検証して1件成功。同じテスト実行ファイルで切替前の履歴と切替後のfork IDの既存回帰も1件成功。公開testnetでの受付は未実証。

DAA 23,078の全claimを再集計し、Qwenへの21/21拒否を native の palw_court_ingress_claim_admits_v1 で単独再現。bucket=0はこの分岐では外部申立用の予約上限を示す固定表示。予約中はReceiptLicensed 13、PanelBound 7、Provisional 1。旧追跡リストとの共通は17件で、4件のvoid後に23,050〜23,052で受理された4件が入っていた。phaseや新規受付を固定して時刻だけ進めると31,613は21/21、31,614で最初に空く。実際は終端・新規受付のたびに全予約を再集計する。証跡 hotfix-final-live/ingress-census.{rs,log}。

稼働版 e4da2f2d6 の受付経路を照合。getPalwProducerFacts の21/21は Attempt の受付診断。認証済み有償QF1 Originalは EXEC close・certificate・PANEL準備・slot・署名を検査し、専用のintake/receiptへ記録する（utxo_validation.rs、qf1_original_carrier.rs、qf1_terminal_court.rs）。このOriginal入口は前記の旧予約数を直接照会しない。旧予約が空くまでFOW1検証を止める条件にはしない。DAA 23,078の同じrootで qf1_live_original_page を走査した結果0件（original-census.log）。過去全期間のFinal件数を示す値ではない。

FOW1有償EXEC closeの予約は `block_units=0` で、署名済みquoteの正の `max_reward` 全額（sompi）が必要。DAA 23,078の実stateではbootstrap終了、Qwen・SmolLM2ともmodel_available=0 sompi、BASEは229,500,694,107,360 sompi。342,986,777 sompiの資本割当試算は旧1量子のブロック機会を目標にした値で、今回の有償Finalの必要額には使わない。資本割当の送信は保留。証跡 model-room.log。
またremote EXEC事前見積もりのbudget_ask_atがprivate genesisを必須として、公開網の正規MOE3 quoteを市場・予算検査前に拒否していた。ローカル修正ではMOE3のみnative closeと同じ有効化条件を読み、従来planは既存の条件を維持。対象回帰を実行中。

TB1委員会の4ホストで、各seatの既存ML-DSA-87鍵ファイル（0600）の公開鍵欄・seat ID・担当ホストと公開manifestが一致。公開鍵digestは4種類、manifestは同一。各ホスト内で形式と長さのみ確認、秘密値の転送・署名は未実施。旧planの本人認証資材であって、新規ROLE/VSSの準備済み証跡・後継plan認可ではない。証跡 tb1-seat-inventory.json。

TB1 holder起動条件も確認。稼働版のenrollとHolder::openはいずれもprivateな32-byte signing.seedから鍵を再生成する。4台の確認済み委員会JSONには4,896-byteの展開済み署名鍵があり、そのままでは入力形式が異なる。/root・/etc/misaka・/var/lib/misaka の深さ5までの検索（DB・ビルド領域を除外）では signing.seed は0件。別保管の原seedの有無は未確認。後継計画の承認時には実際のholder入力・新しいround別custodyまで確認する。

公開網のMOE3見積もり修正のcargo check終了0。切替前・切替時の未登録model拒否・旧planの範囲を確認する対象試験が成功。同一実行ファイルで同module全6件（新規1件を含む）成功。公開網の署名済みquote受付は未実証。

holderの登録・再開は既存の32-byte seedに加え、同ホストの委員会鍵JSONを受理する実装を追加。展開済み鍵はseat indexとroster公開鍵を照合し、役務とは別domainのローカル鍵対検査に合格してから使用する。対象moduleの合成鍵試験2件とkaspad libのlocked/offline cargo checkが成功。実席の鍵は使用しておらず、稼働ホストの設定・custody・plan・台帳は変更していない。後継計画の認可と独立roundの準備は別途必要。

登録・再開・VSS linkはnodeの同じbootstrap plan IDに照合し、Ready時は選択先端DAAでも照合する。4台でholderと同じ向き（小さい席→大きい席）の全6組を、Mac経由の一時SSH loopback転送で疎通確認。各ペアで異なる往復データが一致し、試験用SSH接続を終了した。実VSS秘密分散・Ready・新計画の公開は未実施。証跡 holder-vss-loopback-transport.json。

IBM隔離reorg試験は観測窓3,600秒で旧tip除去通知がなく終了1（systemd failed / MainPID 0）。受信ログにはUTXO検証198件、最終照合ファイルなし。枝切替後のroot一致は未検証。公開ノードには変更なし。証跡 isolated-reorg-1h-result.json。

DAA 23,104、IBMの同じsinkに挟んだtb1-committee RPCで scheduledTb1PlanId / tb1BootstrapPlanId / mad2PlanId がすべて期限切れd352aa5b…のまま。公開設定の palw_mad2_plan_at は palw_tb1_bootstrap_plan_at の値を使用し、MAD2 enrollment のtemplate生成・候補検証双方がこれを参照する。従ってTB1 pinの単純な置換は未登録MAD2の認可payloadまで変える。復旧方針にはTB1後継の認可主体、過去の有効期間、新旧planの境界、MAD2の既存roster・署名domainの扱いを明示する。現行4席の鍵の所在やq=3だけではこの変更を認可できない。

RFC-0006 §9.1・ADR-0006にtestnet-12初回ROLE成立前の復旧規則を追加。最後の受付可能点のblue不足は920。開発HEAD 5a048ec9fとorigin/main f010b24a0の旧規則を基準とする。旧4席への専用3署名権限はユーザー採択済み。配備版の元planに符号化されているのはEXEC/PANELのみで、実際に失敗したのはこの2用途の準備。ROLEの公開失敗という実測はない。署名対象の後継planと境界、実測による容量確保は未確定。世代は1。有償FOW1では旧登録・コンテナbindingだけで不変descriptorのYESを代替できない。新規Claim・Final未成立。

旧準備窓の直近計測を補足。IBMのselected parentを128区間読み、DAA 23,047→23,110、blue 106,293→106,422、時刻差9,762,678 ms。VSSの各段とROLEの包含余裕は別途計測する。復旧署名本文を376 Bに固定し公開manifest照合付きの未署名生成器を追加。合成vectorのSHA3-512は 9a1e7b6b…、実署名0件。

隔離3ピアを既存バイナリと実Qwen3-8Bで起動。genesis c6cc755d…のDAA 2におけるpaid-proposeで、最も広い行のCourtが524 DAA必要、窓520で拒否。モデル登録・Claim前の停止。新しい隔離genesisだけに528 DAAを指定した候補を検証中。実行記録は bmr1-rollout.J2Tg2n6p/evidence/tb1-final-fast.WxU9TR/retry.log。

合成鍵による復旧3署名・4署名の検証、2席・重複・別本文・Ready署名の拒否に成功。Rust本文とPython独立vectorの長さ・digestが一致（軽量試験2件）。後継計画の実署名と合意適用は未実施。

DAA 23,111の同一IBM sinkで登録7 class、固定有償QF1 classは該当0。配分照会のvirtual DAAは23,112でBASEのみ。以前の21 Claimを個別再照会するとReceiptLicensed 13、PanelBound 3、Provisional 1、Voided 4。現在の総予約数への換算は行わない。短窓の登録資料は524 DAAちょうどでも拒否され、528で全体のnative登録事前検査成功（最大close 4,267,545 B、4,194,304 terminal MAC、5 operands）。旧診断の524は厳密不等号の境界。

登録済みSmolLM2-1.7Bで有償descriptor審査用のローカル計算。既知のテストattemptで100入力tokenから [36,2] とEOSを生成。CPU 267.188秒、別プロセスによるMetal再実行111.097秒。hex64-work-v1の四Root・Ticketを照合し、Endと位置99のReadout検査が成功、変更laneと別Ticketを拒否。候補decoder digest daeaf10f…、Ticket 3854e26b…。公開TB1のseed、MAD2 YES、実Claimは使用していない。証跡 tb1-final-fast.WxU9TR/{public-admission.json,window-preflight.log,smol-review-result.json}。

2026-12-02 方針更新。以後の試験は公開testnet-12で実施する。全実装の統合とユーザーの明示許可まで全ビルドを保留する。指示前に開始した隔離runは、ローカルdebugビルド終了0、3ピアのTB1準備後、有償EXEC closeの符号化で終了1。対象ソースを照合し、固定有償contextは4,150 B、旧受付上限は4,096 Bと判明。正規の有償形式に限定した修正を作業中。現在の公開規則での履歴検証を保つため、新規受付はcurrent protocolの有効化境界で分ける。追加コンパイル・配備・公開Claimは未実施。

有償EXECの署名対象4,150 Bを、closeの生成・読取り・予約照合で扱う実装修正を統合。4,096 Bを超えるclose行は固定有償domain・正確な長さ・資金提供者の同意署名を要求し、台帳での新規受付にはcurrent protocolの有効化を要求する。差分の静的確認のみ完了。ビルド・実ネットワークでの受理確認は未実施。

- TB1復旧計画の公開encodingとEXEC/PANEL/ROLEの順序を固定。署名依頼作成と証明書検証で同じ後継計画から両commitmentを導出するよう変更。静的差分確認のみ。台帳への一回適用・通常ROLE遷移・有償FOW1接続・testnet Finalは未完了。
- TB1復旧carrierの組立・読取を追加。旧計画と後継計画を添付し、包含DAA、block内の重複、3/4署名を検査するための入口を実装。native状態への接続と世代消費は未完了。ビルド・署名・送信・試験の実施なし。
- 復旧carrierを既存のTB1/Court処理と競合しないmarkerなし経路へ接続。親状態の準備記録・安定anchor・後継VSS開始位置を検査し、認可本文と全日程を世代1の単一行へ記録する実装を追加。有効化DAAは未設定。再起動・reorg・IBDと新計画を使うholderは未検証。ビルド・testnet操作なし。
- holder用ConsensusApiと既存tb1-committee RPCに指定tipの復旧認可・後継3日程の読取を接続。台帳読取不能・未認可・未有効化を区別。後段で拒否されるEXEC/PANEL順序は署名依頼とnative検証の両方で拒否。holderの新規VSS custody、ROLE公開、有償FOW1は引き続き実装対象。ビルド・試験・配備なし。
- RFC-0006 §3/§9.1照合で、復旧認可の旧4鍵はML-DSA-87、後継VSS認証はML-DSA-65であることを確認。TB1私信channelにML-DSA-65専用の送受信と署名contextを追加。鍵登録・所有証明、holderとの接続、3用途の秘密生成・送信は未完了。実鍵操作・ビルド・試験なし。
- TB1復旧carrierに後継4席のlease ID・ML-DSA-65公開鍵・所有署名を追加。台帳はroster開示を保持し、署名依頼ツールは席ごとの署名本文を出力。所有証明と旧rosterの3/4認可を独立検証する実装。親状態のlease適格性確認、実holderの指定・鍵準備・署名・VSSは未完了。静的差分のみ、ビルド・試験なし。

- TB1後継leaseの受付側を実装。選択親のlease・専用担保lot・bond所有者と、候補UTXOの未使用額、3用途の期限を照合する。既存DA provider leaseやPanel担保の流用を排除。lease登録・正規の容量予約・解除経路は未接続。静的差分確認のみ。
- 後継holder leaseの登録・未使用期限切れ解除を未有効化のtestnet-12受付に接続。担保所有者の署名、funding UTXO、lot連番、既存work枠を照合し、専用lotとbond別拘束額を記録。拘束額を共通の担保余力と引出し判定に加算。使用済みleaseの責任終端、容量予約の実体照合は残る。ビルド・試験・配備・署名なし。
- 有償EXEC closeのモデル照合を後継TB1日程に接続。準備親とclose親で同じ後継認可・EXEC/PANEL両日程・EXEC freeze policyが一致する場合、固定モデル以外も現行MAD2 YESと登録TIR/checker開示で検証。照合結果の再利用をモデル・descriptor・tokenizer等の一致単位に限定。既存targetを維持。SmolLM2のモデル固有Readout、後継日程の実準備・認可、公開Finalは未完了。静的差分のみ。
- SmolLM2実推論のHEX64 Readoutは最終層carryのi32列で、従来QF1の全層i16列とはcodecが異なる。decoder descriptorの正規bytesを実行器とconsensus-coreで共用し、登録class・program・inventory・tokenizer・最終carry座標・幅・入力frameを検証する関数を追加。生成CLIは --expect-decoder と --expect-registered-class で同じ照合を実行可能。MAD2でのHEX64採択、CourtのReadout/End受付、公開Claimはいずれも未実施。ビルド・試験なし。
- 既登録クラス用のHEX64開示をMAD2提案と後継EXECの両側で同一検証関数に接続。提案refがclass・inventory・台帳のcontainer・開示bytesを束縛し、登録済みTIR・layout・tokenizer・inventory枚数と照合。従来の登録候補との混載は拒否。生成CLIの --describe-decoder がlayout付きartifactの開示を出力可能。復旧境界未有効、Court/Final接続・実票は未実施。ビルド・試験なし。
- HEX64 Ticketの再計算、最終トークン・Trace終端および途中EOSの開示検証をconsensus-coreに移し、実行器も同じ関数を参照する。現行の有償Original受付は従来QF1のTicket式を使用しており、登録済みモデルのcodecを受付・Courtの双方で選択する接続が残る。公開testnetでの検証は未実施。
- 後継EXECの準備親・close親で検証済みのHEX64 descriptorと生成上限を照合し、close・採択ID別にdescriptorを台帳に保存する実装を追加。認証済みOriginalとCourtは同じ記録を読み、署名済み4根・countsのTicketを再計算し、終端・途中EOSの開示を判定する。公開経路の残りに、モデル別の語彙・contextに対応する有償EXEC登録、公開クライアント、G14再実行、他のCourt関係・開示サイズの照合がある。今回の確認は静的差分のみ。
- 登録済みHEX64専用の有償EXEC署名domainを導入。復旧後の正規roundについて、登録classから得た語彙・context・frame長・生成上限と各署名行のjob長を準備親とclose親で照合。送信側の登録preimage生成、および公開EXEC seedと署名行から実行入力を復元する処理を接続。公開CLI・実推論・G14照合は未完了。ビルド・試験・有効化なし。
- 公開用の操作コマンド `tb1-ready-fixture --execute-t12-hex64 CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT REQUEST.json` を実装。復旧有効化後、選択鎖の有償EXEC証明書とslot、モデル・tokenizer・jobを照合して実TIRを最後まで実行する。Originalは署名付き取引案を出力し、Replayは選出された1席が独立再計算した4根・件数・Ticketを受付済みOriginalと照合してから承認取引案を出力する。公開testnet向けcloseの組立、Court全関係・Finalの実装、実署名・送信・4ノード照合は未完了。コンパイル・実行試験なし。
- 公開用 `--build-t12-hex64-close CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT PREPARATION REQUEST.json` を実装。REQUESTのhex64.base・hex64.frameは採択済み開示のバイナリ。選択親に保持された準備・認可済み後継EXEC/PANEL日程からfreeze policyを取得し、MAD2採択、実artifact、tokenizer、入力、quoteを照合して、owner・funderの署名を伴うcloseと開示の2取引を生成する。開示のエンコードはdescriptor表示CLIと共通化。構文・差分のみ確認。過去の準備親と候補closeの両方で行うノード受理判定、実署名、送信、Finalは未検証。
- RFC-0004 §3–5・RFC-0009・0011に従い、登録済みHEX64用にFinalの仕事照合を追加。選択枝の受付済みOriginal・EXEC closeからdescriptorとframeを復元し、署名済みjob・実入力root・件数・仕事キーを検査。CLI、template、ノードのFinal受付が同じ検証を使い、元のCourt期限・未解決義務・1席承認・生産者分離・資金拘束・二重確定拒否を適用。ExecInputの直接反証にも同じ入力復元を接続。HEX64 FinalでTicket当選を要求せず、受賞は今回の経路から生成しない。残るCourt関係・資源/開示上限・TB1の実準備と署名、公開試験は未完了。構文・差分のみ確認。
- 登録済みHEX64のReadoutとgreedy選択の反証を公開Courtと操作CLIのchallengeに接続。Readoutでは同じTicketに束縛された最終carryの数値タイルと同一laneのReadoutを照合。選択では台帳の登録programからlogits座標を導き、選択トークンのAnswer経路、2つのlogit、同値時の小さいID優先を検査する。CLIは受付済みOriginal・元期限を照合し、矛盾成立時に提出用取引を生成する。ローカル検査とノードはタイル開示検証を共用。個々の数値演算・Trace幾何、証拠の上限と供給、実testnetでの反証・Finalは未検証。ビルド・実行試験なし。
- 公開testnet-12の4稼働ノードでvirtual DAA 23,151を観測。選択ブロック（DAA 23,150）268892148290bb382d897c9b6bd7fde9eac0fff833d09050eb72be2d7abf32f25c011cb650ea1e8e4185ca7621964ab9d06afa789d834d9295506fe51f978b1b を固定し、4台ともPALW header rootと再構成した親状態rootが a886f741d90c2df33cd58176a988a19a4850e7f6c123a2269f670eb81dd727e5b57710b91e039011292bc6b3f554b11974dd4dccd1f2e927ad5e2e796f1081aa で一致。UTXO commitmentも4台で一致。稼働データ領域の利用可能bytesはIBM 25147006976、95.111 20253040640、5.104 20993286144、169.58 63240228864。holder専用の予約・処理能力・Readyは別途確認が必要。
- RFC-0011 §2・§5の公開反証について、登録HEX64のEnd・途中EOSはノードに裁定入口がある一方、公開CLIに提出入口がなかった。challengeに end / early_eos と opening ファイルを追加し、既存export_ticket_tile.pyのPALWEND1/PALWEOS1出力を、受付済みOriginalのTicket・期限・同じ裁定関数・同じcarrier上限で検査して提出用取引を組み立てる。両関係のcarrier上限は8,445 bytes。対象descriptorと実経路の開示が収まるかは未確認。ビルド・実行試験・取引送信なし。
- 登録SmolLM2-1.7B-Instructの実artifact全体のSHA256、program・tokenizerを照合し、未署名のHEX64候補を docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json に保存。旧ローカル記録はbaseのみ。同じtokenizerの既存frameを使用し16桁のtoken IDを実語彙と照合。base 214、frame 272、layout 98、MAD2/close共通開示592 bytes。候補の生成上限2、context 512でEnd開示の保守上限は1,708 bytes（固定部・base・frameにAnswer最大1段、Trace最大10段の兄弟hashを加算）、carrier上限8,445以内。EOS未設定。採択済みdescriptorとの一致・MAD2実票・実Claim/Finalは未確認。
- 公開4ノードでSmolLM2のmad2-admissionを同じsink 8a56ee56b768a722e0240d4a765c4da22210a7ec94a9d78863909d2f9e262a6dfa7895c3134a231775ec56b79716c8787c9db2d90328c267f7ecb598a7226b36 の前後で照合。virtual DAA 23153、view DAA 23154、全台でauthority未登録・authorized=false・有効YES/anchorともnull。再利用可能な有効決定はない。未署名候補を、同一artifact・tokenizer・frameで既にCPU/Metal再実行したEOS=2のdaeaf10f…へ更新。base・frameの両digestを再計算。旧ローカル試験のEnd実測1,328 bytes、現候補の保守上限1,712 bytes。MAD2委員会登録・採否投票、後継TB1での新規ClaimとFinalは未実施。
- 配備HotfixはTB1期限後も元planのMAD2登録markerを生成・検査する。登録完了には後段のgenesis市場更新も必要。公開manifestの登録payloadは20,980 bytes。公開委員会JSONから登録取引案を作る --t12-enroll-mad2 CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT PUBLIC_COMMITTEE_JSON FUNDING_JSON を追加。選択親の未登録状態・commitment・元planと順序付きrosterを照合し、指定fee上限で支払者にお釣りを戻す。テスト資産の実UTXO指定・実署名・送信・登録receiptは未実施。公開資材のdigest・差分のみ確認。
- 公開用 --t12-propose-hex64 CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT HEX64_CANDIDATE_JSON PROPOSAL_REQUEST_JSON を実装。要求は proposalId・deadlineExclusive・任意measurementRef・異なるfees 2件。登録済みクラスのcontainer、委員会policy、次世代、kernelを選択親から取得。同一定義の有効YESを確認し、提案と技術開示の2取引をノードの共通受付関数で照合して出力する。候補は委員会登録と公開HEX64対応の有効化後に使用。コンパイル・署名・送信・実採択なし。
- 公開用 --t12-vote-hex64 CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT PUBLIC_COMMITTEE_JSON VOTE_REQUEST_JSON を追加。委員はanchor・期待する提案commitment・対象descriptor・YES/NOを指定し、自席の永続journalに予約して署名する。集約者は同じ選択枝で公開rosterと技術開示を再確認し、異なる3席以上の署名を照合して手数料付き取引案を作る。署名・取引送信・台帳決定は未実施。委員会登録の支払元と手数料上限をユーザーに照会。
- IBMのvirtual DAA 23,156、前後同じsink 3c8a6e16…でQwen・BASEの旧市場を再確認。ともにopened=true、準備金は161,246,540,513,507 / 209,621,251,435,763 sompi。配備Hotfixのinstall_genesis_marketはこうした既存市場で登録を拒否する。移行対応とその有効化が必要。公開登録CLIで選択親の全genesis classをfoldと同じ条件で検査し、拒否時は手数料署名前に終了するよう修正。SmolLM2の初回bindingはDAA 23,078で未結合だった署名前記録を照合し、永続結合先rootの選択を照会。
- 既登録SmolLM2にMOE3市場がない場合、従来のMAD2 YESは新規登録待ちポインタに入り、有償EXECが要求する有効決定にならなかった。公開HEX64の技術開示を検証した提案anchorをモデル別に保持し、同じanchorのYES時に旧市場・旧保有・移行待ちがないことを確認して一意市場と有効採択を記録するよう修正。既存MOE3市場は保全し、既存クラスの再登録を要求しない。EXECの採掘認可にも同じ有効化境界を使用。新規状態行のsnapshot読取条件を追加。静的差分のみ、実YES・epoch配分・有償Claim未検証。
- 公開Finalのtemplateとvalidatorが共用するprepare_fow1_success_finalでは、Final tagを識別する引数にprivate専用フラグを渡しており、公開testnetの候補を無視していた。現行protocol切替以降は候補DAAの公開資料scheduleでFinal・公開Endのtagを検査。切替直前と当日の既存回帰に条件を追加。予算予約の見積り・台帳更新、Original生成、Final marker・Final台帳更新も同じ切替点の有効なMAD2採択を参照。切替DAAの設定・ビルド・実行は行っていない。Panel certificate時の抽選、資料請求・裁定の外側に残るprivate policy条件は後継PANELの確定規則との照合が残る。
- 現行protocol切替後のEXEC closeでrootsを保持し、PANEL closeの生成・検証は同じrootsを使用。境界前のEXECは元のblockから復元。PANEL closeで検査した抽選入力を保持し、公開certificateでも割当を生成するよう修正。公開の資料要求・回答・不一致通知は台帳上の割当、認証済みCourt受付はOriginalの受付DAAを参照。静的差分確認のみ。後継計画・実署名、配備候補の実行、公開4台で同一ClaimのFinal確認は未完了。
- RFC-0008 §9との照合で、公開HEX64のReplay CLIはEXEC署名鍵・producer bond鍵を除外していたが、TB1の合意抽選は両鍵を候補に含めていた。現行切替後の公開Original受付時に両actor ID（producerは署名済みconsentがある場合）を保存し、1席の抽選前に除外。過去のOriginalに遡及しない。公開CLIのReplayには受付側が読むOriginal参照取引も加え、異なる手数料入力を2件要求する。別のReplay鍵とnative bondの対応、operator・capability・担保の適格性は別途照合が必要。Rust構文・差分のみ確認。公開実Claim・承認・Finalは未実施。
- 公開HEX64のEXEC close作成では、hex64.panel_directions[] に事前署名済みTB1PAY01のpayloadファイルと個別のfundingを指定可能。Replay鍵とnative bond双方の署名を、chain・freeze・actor・bond・payoutに対して既存の台帳読取と同じ処理で照合し、手数料入力の重複を拒否。これは署名済み対応をcloseに含める入口であり、支払先の指定だけでG14適格性を与えない。適格bond・operator・capabilityを抽選前に固定する合意側の接続が残る。
- 4台照合用に tb1-ready-fixture --read-t12-hex64-final CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT CLAIM FINAL_MARKER ATTEMPT FINAL_BLOCK_JSON SELECTED_CHILD_RPC_JSON を追加。公開Final receipt、同一Originalの承認・Court・attempt所有、実収録ブロック本文とmarker、選択子ヘッダーの親状態commitmentを照合する。各ノードの同一Final・同一選択子から個別に取得する。構文・差分のみ確認。4台の実測・ビルドなし。
- 後継計画に署名してから準備不能と判明する条件を修正。両Ready期限とEXEC freezeの間に共同PREPARED用のblue位置を確保し、署名前ツール・認可検証で同じ条件を適用。PANELのfreeze policyは一席完全再実行のpolicy rootと照合し、実PANEL closeでも確認する。後継EXEC受付でepochとlogical roundを検査。静的構文・差分のみ。後継ML-DSA-65 Readyの全dealer集合を永続化して公開用preparation・releaseへ渡す接続が残る。既存RetainedRoundは2592-byte旧鍵・旧RoundRefを前提とするため、そこへ1952-byte後継鍵を詰め替えない。G14の署名済み支払指示はモデル共通の適格bond poolの根拠にならない。4台でのFinal未確認。
- TB1後継のEXEC/PANEL共同Readyを台帳に残す経路を追加。TB1JRD01＋plan IDの要求に対し、選択親から両期限を探索し、全dealerのVSS終端・ML-DSA-65 Ready席を既存検証器で再構成する。両用途のdealer定足数、包含時の各leaseの担保、EXEC freeze前、未記録を検査し、用途別RoundRef・期限block・終端・席bit集合を同一の可逆な台帳行に保存。--t12-record-joint-readyで手数料上限付き取引を準備でき、getPalwFenceScheduleのtb1-successor-joint-readyに各ノードの現在のsinkを指定して読める。実役務容量・資料可用性の予約、後継用のPREPAREDからrelease・certificateへの接続、公開4台のFinalは未確認。ビルド・実送信・実行試験なし。
- testnet-12の4台でDAA 22950・23166の同一ブロックとヘッダーのpalwStateRootを照合。期限22950でblue 106098、共同準備に919不足。署名前ツールに選択親192区間の実測から準備日程を見積もる任意の読取を追加。旧EXEC freezeの推定DAA 23451は履歴からの外挿。実測は docs/evidence/palw/testnet12-tb1-clock-review.json。実容量予約・後継PREPAREDと公開・Finalは未完。
- 後継4席の役務leaseを署名準備できるよう、tb1_holder_lease.py に --encode-terms-out を追加。公開のbond outpoint・lot・owner・金額・期間、holder鍵、用途別通信鍵・予約IDを入力し、native HolderLease順の2500 Bを生成する。既存の署名要求・後継計画のleaseTermsに同じファイルを使用。構文と差分のみ確認。実予約・登録・署名は未実施。
- 復旧認可の署名前に4席の登録を確認する getPalwFenceSchedule の tb1-holder-lease（TIP/LEASE_ID）と tb1_recovery_request.py の --lease-rpc-port を追加。同じ選択tip上の実lease、BMR1 lot・未使用UTXOの担保、3用途のID重複、全round期限と共通受付区間を確認する。4件のlease登録は各1件ずつ別blockに収録し、台帳行を確認してから次に進む。同一blockの複数復旧controlは状態更新を作らない。個別予約IDの存在と実役務容量は別条件。静的確認のみ。
- 後継VSSで苦情訂正後のConsistentはノードがローカル照合して草稿を保存していたが、署名と手数料付き取引作成の入口が欠けていた。--t12-successor-custody の fund-consistent でreveal期限の状態、用途・dealer・自席、ローカル草稿を照合し、署名前journalを同期して作成。Readyと署名処理を共有し、既存のReady予約名・署名contextを維持。IBM公開testnetのpruned-storageでfinalityDepth=600を読取確認（観測点DAA 23171、blue 106545）。後継交換は認可blockのfinality到達後に始まるため、署名前の日程表に各交換期限までの概算blue余裕を追加。実容量・公開署名・Final未確認。
- 後継holderの再起動時、共同ReadyのEXEC/PANEL全適格dealerについてローカルの暗号化shareを認証して再読する。派生shareだけが欠落していれば、保持済み私信・cross-checkと元の公開VSS cutから同じ処理で再計算し、終端anchorとtranscript rootの一致後に保存して再読。欠損私信・認証不整合はエラー。reorgで共同Readyが変われば再照合する。署名・公開・PREPARED付与を伴わない。静的構文と差分のみ確認。
- --t12-fund-recovery で署名済みTB1LSE01/TB1RCV01をtestnet-12の手数料上限付き取引に変換できる。選択状態のcommitment・有効化、署名・次lot・担保、または4席のleaseと後継日程を種別別に確認し、登録bondを手数料に使わない。送信・候補時の安定anchor/UTXO検証は別工程。有効化DAAは未設定。実行試験・ビルドなし。共通容量についてRFC-0006 §10・0014 §5を照合し、既存Court義務控除後に3用途を期間別合算する方針の採択を照会中。
- 有償HEX64について、EXEC署名準備とcloseで署名枠に最短の実行traceが収まることを確認し、producer・再実行・Finalで入力数、生成数、readout、traceの整合条件を共有。EOS無効時は登録済み生成長を使う。構文・差分のみ確認。稼働中のtestnet-12全4ノードでDAA 23176・同一sink（122f52fa…aabf586）を観測。変更後の実行試験・ビルド・新規Finalは未実施。
- 後継TB1のVSS私信に値不一致がある場合、既存の complaints で列挙した順の1件を fund-complaint PURPOSE DEALER COMPLAINT_INDEX FUNDING_JSON で署名・手数料付き取引に変換できる。選択状態のcommitment・交換期限・holder鍵を照合し、保存した私信から再計算した苦情集合を署名前に固定する。差分・Rust構文のみ確認。ビルド・台帳送信・Finalは未実施。
- 後継VSSのdealer訂正を fund-correction PURPOSE HOLDER FUNDING_JSON に接続。苦情期限の選択状態に対し、検証済み苦情から保存した訂正集合と、元のdealer多項式から再生成した対象holderの内容を照合する。集合を署名前に固定し、草稿には訂正本文のdigestを保存する。Ready share・公開phase草稿の旧ファイル名は128桁のhashを2個含み、作業FSのNAME_MAX=255を超えていたため、完全なcontextから導出した固定長の名前に修正。構文・差分のみ確認。実署名・送信・ビルドなし。
- 後継の苦情・訂正・Consistent・Ready・共同Readyの作成前に、手数料UTXOが選択台帳の登録bondと重複しないことを確認する。期限切れで後継に未使用のleaseは既存のTB1LEND1を同じ手数料経路で取引化できる。復旧証明の作成前に全交換期限より前の包含位置が残っているかを照合し、4席のlease読取中にtipが変われば再取得する。役務容量の実予約・送信は未実施。Rust・Python構文と差分のみ確認。
- 後継holderに check-joint を追加。選択台帳の共同Readyを開き、EXEC/PANELの全qualified dealerに対する自席の暗号化shareを認証し、公開可能な席番号とdealer番号だけを返す。欠損・認証失敗時は用途・dealer・holderを示して失敗する。再起動復元と同じQを使用。構文・差分確認のみ。公開台帳の共同Ready、4席の実保管、容量予約、Finalは未確認。
- testnet-12の全4台で読取前後のsinkが同一（e3c4528c…ddd8bb8b、DAA 23179）。mad2-admissionでQwenはauthorized=true、SmolLM2はfalse。両方ともeffectiveAdmissionYes=null、latestProposalなし、authorityEnrolled=false。両class IDを直接指定したmodel-allocationはfound=false。一方、IBMのDAA 23180の無指定照会は配分行1件、baseAttemptBudgetModel=f1c5635c…642f623c8、availableBlockUnits=456000000、次epoch DAA 23440。class IDの照会結果を全体の残枠とみなさない。mad2-admissionに有効decisionの収録blockとdescriptor・artifact・技術登録ref・kernel・世代を追加し、有償EXECで参照する収録blockを提案anchorと区別した。Rust構文・差分確認のみ。実ビルド・署名・送信・Finalなし。
- 公開HEX64のEXEC署名前に、準備blockのRPC応答（hex64.preparation_rpc_block）とその選択親のcarriage（hex64.preparation_parent_carriage）を読む。準備ヘッダーのhash・PALW commitmentと照合し、現行のclose検証に合わせ、両状態で復旧計画、採択済みモデル・checker、MOE3市場、funding鍵を確認。quoteの起点・登録時刻を準備時点で照合し、close・program・Panel指示の手数料入力による登録bondの使用を拒否する。構文・差分のみ確認。ビルド・実署名・実送信なし。
- EXEC/PANELの既存certificate経路はshare batchの選択親と証明の選択親の両方でcloseがpruning pointの祖先であること、その後にsettlement snapshotを要求する。VSS交換開始時のfinalityDepth=600だけでは公開日程を評価できない。4台で同一選択block 639d1a11121f1d02d06811f2f50db7100e95a7930514b88dda24ed0807538a9e532a1c1aefac72ac3a201bd3265f3599b35dd03a14c9edf4ee100e00a065b2e7（DAA 23181、blue 106566）を照合。pruningDepth=74920、同じpruning pointのDAA 6350・blue 31200、差16831 DAA・75366 blue。署名前timing reviewにpruning追従と原期限までのbatch/certificate余裕の推定を追加。実際の枝・settlement照合は引き続き必要。新しい読取を4台で実行、ビルド・署名なし。
- 有償Originalを含むPANELの日程を署名前に確認する項目を追加。EXEC closeの安定確認後、release batch→証明書→実推論のOriginal→PANEL closeは選択履歴上で別々の包含位置を使う。実測pruning遅延・EXEC公開開始DAAから残るblue余裕を推定。IBMで旧計画のDAA 22949時点の実ヘッダー193件を読取り、旧freeze間隔100 blue、観測pruning遅延75497 blue、余裕推定−75401 blue。実行済み証明書を示す数値ではない。公開HEX64署名前には間隔4 blue未満の有償依頼も拒否。空batchの合意処理は従来通り。ビルド・署名なし。
- 公開testnetのgetPalwPanelSeatsは4台ともQwen 10行・SmolLM2 8行で各行eligible=true、getPalwClassPanelStatusは両モデルでG14PanelOne・事前要件0席。各ノード読取中はsink不変、観測時点はDAA 23183〜23184。これらは個別Claimの当選・独立operator数・実行能力の証跡とは別。現行の後継用DrawPolicyにおける候補の登録方式を照会。公開HEX64 replayは、独立推論の各positionのtoken・tile数/root・Readout、入力・生成列、work commitmentを担当duty別に永続化してから承認署名する。同じdutyの再試行は既存の完全一致を確認。構文・差分のみ。実署名・ビルドなし。
- 有償HEX64のG14再実行で、提出されたOriginalと異なる場合も比較記録を保存するよう変更。選出席は同一dutyの署名判断を鍵の保管ディレクトリに記録する。元の提出物への反証を確認した後、対象relationについて選出席の通知を作成できる。差分・構文のみ確認。実署名・公開試験・ビルドは未実施。
- 公開HEX64のOriginal、再実行承認、反証・通知、Final、descriptor提案で手数料入力を署名・推論前に照合する。同じ入力の重複と選択状態に登録されたbondの使用を拒否する。IBMの既存ノードでtestnet-12、DAA 23186、sink f0e64135…ee46d9dを読み取った。構文・差分確認のみ。実送信、ビルド、新規Finalなし。
- 復旧世代のEXEC closeと署名前のHEX64作成処理で、共同Readyが準備ブロック自身かその選択親までに記録されたことを照合する。準備より後のReadyでは受付不可。容量予約・資料可用性・releaseは別の未完条件。構文・差分のみ確認。ビルド・配備なし。
- 後継EXEC/PANELの公開share検証を追加。共同Readyの全qualified dealerと原期限、後継4席のML-DSA-65署名を照合し、3席以上で既存の多項式再構成・seed検証を使用する。署名contextと本文をRFC-0006に記録。nativeのPREPARED・安定freezeからの入力解決、公開batchとcertificateへの接続は未完。静的確認のみ。
- 後継公開batch TB1REL02の読取と有効化境界内のブロックtemplate用marker生成を追加。署名長、席番号、field、dealer列、サイズを照合し、読取時にcoinbase commitmentと収録ヘッダー位置を検証。公開窓をnativeのDAA・blue・段階の順序位置に統一。PREPARED・安定freezeからcertificate受付への接続、実公開とFinalは未完。構文・差分のみ確認。
- 後継EXEC/PANELのcertificate検証とminerのtemplateが、同じ選択枝のfreeze・共同Ready・公開batchからcertificate markerとseedを再構成する経路を接続。履歴読出しも後継時は収録batchを再読。選択状態に容量を含む後継PREPAREDを生成・復元する入口とholderの実公開は残る。構文・差分確認のみ。ビルド・公開試験なし。
- --t12-fund-release-batchを追加。指定closeの選択状態・後継予定・共同Ready・公開窓を読み、3〜4席分の既署名packetを照合して全qualified dealerの再構成が成立する場合だけTB1REL02の手数料付きtransactionを出力する。holderが秘密を最初に公開する際の安定freeze確認・曝露journalは別工程。構文・差分のみ確認。実署名・送信なし。
- 後継EXEC/PANEL holderの初回公開を実装。request-releaseで選択closeを指定し、オンラインholderが共同Ready全列・秘密share・pruning point・native finality・原期限を照合する。新規provision時の用途別journalを排他再開して公開本文digestとfreezeを永続化し、署名後にも選択状態を再確認。出力packetはfund-release-batchの入力。構文・差分確認のみ。容量予約を含むPREPARED、実際のholder署名・公開・Finalは未確認。
- 3担当を別worktreeで並行使用。6fa733ac7・4a998dcaeで4席のlease/担保lotと共同Readyから後継65鍵のEXEC/PANEL資格commitmentを導出し、受付・check-jointに接続。adff07e2eでrestart後は復旧receipt読取前に両署名journalを監視。fcc191fe6でSmolLM2登録tokenizerの正規化なし・個別数字→ByteLevelに対応。追加回帰テストは未実行。容量予約12識別子を具体的な資源量・原期限・保持義務に照合するnative処理と、検証済み後継PREPAREDの保存復元は未完。
- 管理対象4サービスのJSON RPC（IBM 26314、95.111 35354、5.104 26344、169.58 26354）で同一sink 5eb0596ede0be12552040783df41cdf772ff6bcafa81905793fa9fe356ed1ad64e817393297d6e16a24d47ac2798e546de7baf45658defe319240a100d097922、DAA 23193。直前のDAA 23192ブロック c6a6e74c69dd6c16e15a4c836820b5eec931943d69bdbf20470ba492a05f0e38fb954ed391acb06d3d703954589d1c2de48bffd9d4d4ea2f7bd242db4205ce92 は全4台で選択枝、palwStateRoot 12bba6c79f053fa893de8808fc089dec6ca3953a5452c41f3fb5a8791893f4db0677bd2c9f2bfac8f8ecf8c2cb06615d0426858c0cd944101231d75eaf889b32 が一致。既存Hotfixの読取。ビルド・署名・配備なし。
- 復旧署名前の4 lease照会で、各席の公開lease本文（2500 B）からIDを再計算し、後継rosterの公開鍵、EXEC/PANEL/ROLE順の予約ID、担保額・期限を照合する。RPCに公開本文を追加。旧RPCでも --public-plan の同一IDの公開ファイルを使用できる。容量予約実体やPREPAREDの成立は別途検査が必要。構文と差分のみ確認。
- 後継計画の署名前レビューにEXEC・PANEL・ROLEの各公開VSS段階の件数上限と実codec長、および指定されたblue窓に収まる段階を合算した最大平均payload量を追加。個別段階の上限は同時達成を意味しない。TB1REL02は3席・3 dealerで11,193 B、4席・4 dealerで15,200 B。取引外枠・私信・再送・CPU・I/O・保持stockは含まず、予約成立や実測値に使用しない。Python構文・差分のみ確認。
- 後継計画の期限見積り用にIBMの公開testnet-12で選択親192区間を読取。DAA 23099→23195、blue 106400→106594、ヘッダー時刻差15,219.072秒、飛び越したblueは2、最大1区間の増分2。終点3532fe185fe1a3aec4f1c7c96fe9fccb5377a73304cdd23dd125b8f5c8801bf58dd7810cc911d1dc7950f525db8187e0a40c911becf3d6b05c34a6bd35003b37が取得後も選択枝であることを再照合。資源別容量・包含保証はこの標本から導出しない。
- TB1容量の初回負荷標本（docs/evidence/palw/testnet12-tb1-resource-baseline.json）。稼働RPCのPIDを固定し4台で30秒・5秒間隔。IBM/95/5/169の1コア換算平均CPUは55.8/6.0/6.9/55.2%、標本最大RSSは11807/2939/11887/9731 MiB。通信はホスト全体、I/OはノードPID。ブロック当たり・既存Court専用の値ではない。隔離Macの既存バイナリで各5回、dealer列公開検証0.19–0.21秒、多項式復元の既存試験0.04秒、プロセス間のdealer私信試験0.06–0.09秒。全件成功。全段階を起動した後継構成での予約単価は未確定。
- MAD2委員会登録単独は1取引、公開payload 20,980 bytes。既測定の同形式1入力・釣銭1出力のmass 37,575（payload 19,374 bytes）に1,606を加えて39,181、規定relay式の手数料と推奨上限は489,762 sompi。DAA 23,205でIBM RPCの前後sink一致、登録者の成熟済み0004533d…:2（6,081,608,351 sompi）が未使用。署名前に再確認する。登録CLIに既存bondを手数料元から除く選択状態チェックを接続。提案・技術開示・投票は別費用。資金承認・送信・新規ビルドなし。
- 1件のFinalに範囲を限定。RFC-0008の正常承認にMinerとの追加対話は不要。RFC-0006 §9–10の後継4席×3用途について、lease検査は12予約IDの非ゼロ・一意性を確認し、共同ReadyはEXEC/PANELのIDをQualRootに束縛する。公開batchには既存の件数・message bytes・復元matrix上限が適用される。これらの上限から、原期限付きの役務・資料保持の予約実体や既受理Courtとの同時履行余地を導出する実装は確認できず。次は対象1計画の各窓に既存予約を割り当てて差分を特定する。通常CPU再計測、最大BPS、同時Claim数、旧対話の負荷試験は対象外。既存VSS試験15回を再利用する。
- SmolLM2の現候補のMAD2経路は登録・提案・技術開示・3署名の集約の4取引。measurementなしの既存codecでpayloadは20,980 / 2,915 / 604 / 24,346 B、同形式の1入力1釣銭のmass固定部18,201、手数料489,762 / 263,950 / 250,000 / 531,837、計1,535,549 sompi。初回container bindingは別取引469,687、合わせて5取引2,005,236 sompi。DAA 23,218の同一sinkで登録者coinbase 0004533d…:2と0002221002a2…:1を確認。提案と開示は異なる入力を使用し、各段階の釣銭は確定後に再利用する。公開投票組立も登録bondの手数料使用を拒否するよう変更。資金使用・root選択・公的投票は独立、配備と選択状態の照合前に送信しない。
- 後継holderのConsistent/Ready草稿作成では、あるdealerのInvalidDataで後続dealer・他用途の検査まで毎回打ち切っていた。該当dealerを未処理にして再試行し、同じtipの独立dealerを検査した後で最初のエラーを報告するよう変更。公開署名や定足数は変更なし。独立ROLEのVSS私信・Ready検査は存在するが、release要求とbatch組立はEXEC/PANELのみ。次roster候補の安定freezeとROLE専用公開・選出は未接続。構文と差分のみ確認。
- IBMのDAA 23,220、同一sinkで旧予約21 IDと同じexecutorの全非終端claim（truncated=false）を突合。25 ID中4 voidedを除く21件はReceiptLicensed 13、PanelBound 3、Provisional 5。旧一覧外の4件はDAA 23,050–23,052受付。全25件のopenCourtsは0。現21件のreserveHardは31,613–33,052。ProvisionalのphaseDeadlineは過去でもbindBackstopは23,652–23,683、PanelBoundのphaseDeadlineは23,521。epoch 23,440を予約解放境界に使わない。これは当該executorの既受理義務の一覧であり、TB1 controlの保証帯域への換算ではない。証跡 docs/evidence/palw/testnet12-court-reservations-23220.json。
- 1件の後継計画の署名前レビューに、資金付きcarrier 1件ずつのcompute/transient massと段階別の最少収録ブロック数を追加。各用途のReady最少9件は195,498/396,432 mass、EXEC/PANEL公開batchは3席×3 dealerで29,394/74,736、4席×4 dealerで33,401/90,764。stock 500,000上限で各用途の公開段階が個別最大なら苦情5、訂正2、Consistent 2、Ready 2ブロック以上。異なる段階の最大値は同時発生を仮定しない。DAA 23,220のsinkから選択親12ブロックは全てcoinbaseのみだったが、既受理Courtの将来の容量を空きとして割り当てない。Python計算と差分確認、署名・ビルドなし。
- 当選候補限定Panelの設計をADR/RFC-0004に採択し、RFC-0006/0008/0009/0014/0020へ接続した。公開有効化境界は未設定。登録済みHEX64実行CLIにmine操作を追加し、実推論後のTicketを元登録のtargetと比較し、落選時はOriginal署名・資金取引の生成前に空取引列を返す。旧登録用Original操作を保全。native受賞時と同じ厳密比較を使用。登録policyの版付き束縛・native受付での強制・予約付替え・回帰試験は未完。構文と差分のみ確認。
- 登録済みHEX64のowner署名文脈v2でTicketQualifiedPanelを選択。資金付きEXEC closeの登録DAAでv1/v2を検査し、後からOriginal受付時のDAAでpolicyを再決定しない。有効化DAAは未設定。v2の認証済みOriginalは四RootからのTicket一致・厳密target・producer同意が成立した後にのみPanel intakeを生成する。証明のない旧入口はv2を拒否する。Minerの既存Original操作でもv2は落選を署名しない。版別の登録キー・target境界の回帰試験を追加しRust構文と差分のみ確認。実行、予約付替え、配備は未完。
- v2当選候補は、署名済み登録から導出した元予約IDについて、選択親と受付fold中の双方で同じclose・slot、元期限、open/live、claims=1、消費ベクトル0を要求する。検証済みpublic G14とPANEL索引が欠けるときはOriginal行を書かない。既存のclose・slot単位の一意索引へClaimを結び、同じ資金を再予約しない。EXEC資金予約の検査であり、期限別Panel/Court容量の事前予約・付替えの全検証は残る。Rust構文・差分のみ確認。
- 当選限定境界の登録検査を、HEX64 v1/v2に加えて旧固定モデルPrivatePaidQf1の有償EXEC closeにも適用。有効化後の新規登録では固定モデルprofileを拒否し、CLIも登録署名前に止める。境界前の署名済みcloseと既存Claimは元規則で再生する。3種類の文脈を実codecで読み、境界前後双方の可否を照合する回帰ケースを追加。Rust構文・差分を確認、試験実行・有効化なし。
- MOE3受賞側は元Originalを再認証し同じTicketとtargetを再検算するが、モデル認可は移行境界を渡さず旧決定行を参照していた。資金テンプレート、価格anchor・原資blockでの受賞検査、台帳決済、次blockの市場再試行を各状態のDAAと現行protocol cutに接続し、CLIも同じ条件を使う。旧期間では従前の決定行を参照。claim・work・attempt・sourceの一回消費と分配式は既存処理を使用。Rust構文・差分と呼出し元のみ確認、実決済・実行試験は未実施。
- testnet-12公開committee manifestのPANEL policy本文2,813 BをSHA3-512で既存のnetwork commitment 45c05435…0b759と照合。選出1席、1 closeあたりmax_originals=16。v2登録を含むEXEC closeで、同じPANELに入り得る全slotを当選率に依存せず数え、当該policyの上限超過を登録前に拒否する。0/1/16/17、policy欠落・不一致の回帰ケースを追加。これはPANELの1 close件数上限であり、既存Courtの期限別予約・資料供給容量は別途必要。公開本文と境界はPythonで確認、Rust構文・差分のみ確認。
- 全slot落選時のPANEL closeを静的に照合。holderは資料割当0件のpolicy carrierを生成でき、native側は選択親の認証済みintakeが空の場合だけ0件を許す。certificateのdraw件数0では個別の役務を作らない。空carrier・異なるpolicy・端数の割当の回帰ケースを追加。既受理Courtの並行履行、ROLE継続、実チェーンの空closeは未実証。
- 後継ROLEの資格確認を `tb1-successor-ready` の `ROLE/selected` で実装。照会時のselected tipと復旧計画からROLE固有のReady期限を引き、既存の署名・VSS再生で全dealerを検査する。期限前／該当blue位置通過時にcutがなければfound=false。1024 blueの照会上限超過はエラー。特定cutを指定する既存操作も維持。これは資格の照会段階であり、候補lease集合の安定freeze・ROLE share公開・roster選出は未接続。Rust構文と差分のみ確認。
- 次epochのROLE候補調査に `--t12-role-lease-inventory` を追加。指定block・state root・header commitmentに一致する公開testnet carriageから署名済みlease行をIDのbyte順に走査し、指定期間を全て覆い、BMR1のactive bondと保有lotに一致する行を列挙する。callerによる候補IDの手選択は不要。実UTXO残高・未決役務との容量競合・採択済み順位規則は別途freezeで照合する。Rust構文と差分のみ確認。
- TB1のlease担保と復旧計画の用途別予約を返す照会で、selected parentを照合した後もvirtualのUTXO残高を直接読んでいた。virtual差分を逆適用して、当該親に存在した額を同一read guardで取得するよう修正。未変更・virtualで追加／消費／置換・ストアエラーの回帰ケースを追加。Rust構文・差分のみ確認。ROLE候補集合のfreeze・容量検証・公開は未完。
- RFC-0006 §4の通常後継ROLEについて、lot単位の重み・鍵重複時の選出・SHAKE streamの解釈を一意にする未採択案を同節へ追加。Python hashlibで8候補の全順位ベクトルを算出。選出4席の同時予約・安定freeze・公開は未実施。
- TB1署名前のlease照会で同一tip・blue・DAAのcommitteeを照合し、旧計画一致、旧PREPARED不在、復旧世代未使用を要求。raw planでも全releaseより前に包含できるDAAがない場合を拒否。Python模擬応答で正常1・拒否9を確認。IBMの実RPC（testnet-12、DAA 23,244）は旧形式でselectedTip・bootstrapPreparation・initialRecovery等を返さず、未使用の証明は取得不能。署名・送信なし。
- TB1復旧のstable anchorを署名前lease照会に接続。指定tipのheader・GHOSTDAG・pruning pointからfinality点を計算し、署名対象anchorのselected-chain祖先関係を受付処理と共通の関数で確認する。署名前にtip・DAA・anchor・finality点を照合し記録する。Python模擬応答で正常1・拒否6、Rust構文・差分確認。公開ノードでの新RPC実行、正規署名、配備は未実施。
- HEX64 Minerとnativeは同じ登録targetの厳密比較を使用。Mine/Originalの事前検査にnativeのPANEL締切・slot使用済み照合を共通化し、次blockの最小blueで既に受理不能ならartifact読込・推論前に停止する。実受付では候補blockの実blueで再検査する。既存の二重Original fixtureにMiner側と共通の拒否理由を追加。Rust構文・差分のみ確認。
- G14再実行と選出席の不一致通知で、native承認と同じselected parent・chain・Claimのdraw照合を使用。再実行では実Originalと署名対象、1席、producer除外、期限の照合後にartifactとinventoryを開く。Minerも署名権限の照合後にモデルを開く。Rust構文・差分のみ確認。
- 当選限定登録の資金予約をMinerとOriginal受付で署名済みquoteのbond・登録class・最大報酬・close DAA・満了DAAに照合。受付foldは既存決済と同じ差分検査で、同じblock内で元予約が置換・増減した場合を拒否。正規のwindow離脱のみ許す。これは資金予約の同一性であり、Courtの期限別calendar・資料容量の予約付替えは未実装。Rust構文・差分のみ確認。
- Court役務calendarの予約APIをslot別hard deadlineの一括入力に対応させた。既存残枠を基にbytes/work/io/controlを期限順に仮割当し、全件成功時だけ更新する。既存の単一期限の入口も同じ処理を使用。既受理Court占有・期限違反・途中枯渇・成功時割当の回帰ケースを追加。HEX64登録からの全packet導出、保持stock、個別Claimへの所有権付替えは未接続。Rust構文・差分のみ確認。
- 登録済みHEX64のEOSありモデルでは、従来の最短traceだけで当選限定登録を受け付け得た。新規登録はowner署名前とnative EXEC closeの両方で、frame＋job＋全decode limitのtrace容量を要求。Original受付でもcloseの認証済みdescriptorから四木の件数を照合し、数値当選しても不正な件数の候補はG14割当前に拒否。旧登録は元の上限。早期EOS・最長実行・件数不一致の回帰ケースを追加。Rust構文・差分のみ確認。Court packetの実割当は別途未完。
- 当選限定Originalの受付でEXEC固定のHEX64 descriptorをClaim別に保存。Court資料応答のtemplate・受理で、このdescriptor・元attempt・要求index・trace rootに対するHEX64 openingを照合し、奇数幅の木の余分な兄弟を拒否。履歴Claimの資料ケース形式は維持。Minerはv2当選時に位置別trace・Readout・入力・結果をClaim名のjournalへ確定してから署名する。落選時は一時ファイルを破棄。奇数幅・異なるdescriptor・範囲外indexの回帰ケースを追加。Rust構文・diff確認のみ。journalから任意の要求位置の応答生成、予約付替え、実testnetのFinalは未確認。
- 当選限定HEX64のCourt資料供給を追加。paid_hex64の material_request_status で選択中のClaim・actor・要求block・traceIndex・期限を取得し、export_hex64_material_reply.py が保存したOriginal journalからその位置のTB1MREP1を生成する。material_reply は選択中のEXEC slot・Original・要求blockを再照合し、nativeと共通のopening検査を通してから手数料入力で応答を構築する。3葉全位置のwire完全一致、範囲外と改変拒否のPython試験2件成功。Rust構文と差分確認済み。Rust実行・公開台帳への応答・Finalは未検証。
- RFC-0004/0009のhard-deadline bucket分を接続。EXEC closeで署名済みの当選限定slotごとに、既存のCourt要求・funded escrowと同一の上限で一行予約する。Originalのfoldで同じ行の所有者をClaimへ変更し、別Claimの資金参照を拒否する。署名済みhard DAAを過ぎた容量索引はbudget clockで削除する。固定幅キー・任意Claim値をnative wireに登録。旧登録には行を追加しない。既存義務を含む満枠、付替えの総数保存、二重付替え・誤期限、期限境界、未使用行解放のRust試験を追加。Rust構文・差分のみ確認。期限bucket一行の予約と、各段階のbytes/work/io/control・保持容量・同時受付枠は別で、後者の全接続と実台帳検証は未完。
- 外部申立ての同時受付枠が有効な区間で、EXEC closeの当選限定slotと既存のin-flight Claimを元の上限で合算。異なるhard-deadline bucketのslotも同時占有に含め、既存Claimの初回申立権と進行中sessionを保護する。登録予約のClaimへの付替えでは占有数を維持。従来の受付診断も同じ残枠を使用。旧実測21/21は現在値として未確認。期限を分けた満枠・既存session占有・付替え・期限超過のRust回帰ケースを追加、構文・差分確認済み。Rust試験、実testnet、段階別サービス量と保持stockの検証は未実施。
- 登録済みHEX64の最大decode時に必要なOriginal本文と四木のleaf原文のbytesを、descriptor・job長・Readout幅とcodecから導出。署名前の登録出力とEXEC closeで同一式を使用し、各slotで台帳に記録。Miner・Original受付で認証済みcloseから再計算して照合し、Claimへの付替え後も数量を保持。Minerは実際のJSONL長を別表示する。既存ローカル実行証跡のTicket・Readout長・codec長によるPython照合はSmolLM2-135Mで28,544 B、tiny_mixtralで28,934 B。testnet対象モデルの実績ではない。Rust構文・差分確認。物理ディスクの予約、モデル本体・索引・複製、全役務の容量上限、実testnet実行は未検証。
- SmolLM2-1.7B候補に固定された旧ローカル審査reportのSHA256（97888f47…）、descriptor・artifact・job digest、Input／Answer root・四Root由来Ticketを再照合。入力100、出力2（上限到達）、幅2048の一試行で、正規leaf＋Originalは25,728 B（本文320、入力400、答8、Readout 16,896、Trace 8,104）。同じ試験当時の公開資料の割当済みdiskはProducer 40,960 B・Panel 24,576 B、artifact本体は別。公開chainの実Claimではない。新規登録用CLIは選択親の生存slot全体を未割当／Claim割当済みに分け、正規資料bytesの合計と親block・DAAを表示する。付替え・締切の集計回帰を追加、Rust構文・diffのみ確認。総保存上限は未確定。
- TB1後継ROLE用の読み取りRPCと収集スクリプトを追加。指定した役務期間を満たすleaseの台帳担保と選択親UTXOを照合し、32行ずつ走査する。空の途中ページを継続し、先端変更・重複・カーソル停滞・未対応RPCを拒否するPython試験2件成功。Rust構文・差分を確認。候補席数の実測、roster確定、後継計画の署名・有効化は未実施。
- 当選限定の3担当を同一入力 f1b6e6dda から分離し、主作業ツリーへ統合。fdb581179 はOriginal・G14承認・資料要求/応答・Finalの各取引群を既存compute/transient Massと照合し、既存割当＋未割当＋新バッチの正規資料bytesを保存枠と照合する。公開用の保存上限は未採択。1段階の収録可能性を確認する処理であり、全slotと既存Courtが期限までに収まるcalendarの証明は残る。担当統合時に共通Original検査を見直し、署名検査前に数値落選・四Root不一致を除外。4つのRoot・attempt・descriptor・Ticket改変のRust試験を追加。
- 95846d69d は後継4席の鍵所有署名・元4席中3署名の署名依頼生成、個別journal、集約検査。81d0310c7 は有償HEX64のYES署名前に旧市場の残債と移行状態を照合し、集約取引をnative MAD2検証に通す。稼働IBMの読み取りはDAA 23,280、元計画 d352aa5b…e0999f、稼働版のcommittee RPCに初回復旧・準備の状態項目なし。全担当統合後のRust構文と差分を確認。OpenSSL 3の試験用鍵で署名検査を含むTB1 Python試験5件成功。コンパイル、正規署名、資金使用、公開適用、実Finalは未実施。
- 当選限定Originalの最終受付条件を両方のnative入口で共通化。closeのDAAが切替後なら、担保を照合済みの当選予約を伴う候補だけがOriginal索引に入る。非有償のlocal EXEC登録からPanel仕事を作る経路を遮断し、切替前登録は元規則を保つ。資料応答のMass見積もりは、正規計算時のEnd 210 Bから、Courtが開示を受理するrecord上限4096 Bへ修正。1件の差はcompute 3,886、transient 15,544（現行係数）。G14不一致通知と参照取引のMassも追加。受付境界・資料4096/4097 BのRust回帰を追加。
- 署名担当f3af1e631の後継計画検査を統合。各保有者が署名前に自ノードで安定anchor、使用済み世代、4席の担保と共通期限を検査。モデル担当8660856e3の資金付きcarrier修正を統合し、手数料控除後の実際の釣銭からstorage Massを署名前に設定。TB1・署名Python試験7件、HEX64資料応答Python試験2件、変更Rustの構文・差分を確認。新規ビルド・実署名・送信は未実施。期限別の全slot予約と公開用保存枠は未確定。
- TB1役務の共通化。RFC-0006・ADR-0006・RFC-0012に移行境界、共通資格、独立ROLE選出、既存Bondの拘束、履歴義務を記載した。TB1RCV02初回計画、旧4席による認可検査、TB1KEY01鍵束縛、TB1CRF01候補固定、TB1CRA01割当を実装。予定境界は未設定。共通方式の実署名・4ノード適用・有償ClaimからFinalまでの実証は未実施。
- 共通方式の公開Ready検査、選択枝上のEXEC/PANEL joint Ready、ROLE shareの保管・署名前journal・公開証明の検査を接続した。TB1CHO01で事前固定した日程を開き、選出済み4席の鍵を照合して次epochを記録する。TB1CEV01は同一席・同一freezeの矛盾署名を受理する。共通役務違反のCourt終端・回収額と受取資格の接続、共通EXEC/PANELの採掘側release・実Claim、異議時のVSS訂正の公開は未完。PythonのTB1試験11件成功。公開testnetの署名、ビルド、取引、Finalは未実施。
- DAA 23,333の同一ブロックを4つの異なる同期済みpeerで照合した。PALW header commitment、親状態root、UTXO commitment、params・scheduleが一致。23,335のIBMではMAD2委員会未登録、SmolLM2-1.7Bの有効認可・MOE3市場・配分行は未成立。証跡は docs/evidence/palw/testnet12-four-nodes-23333.json。
- 93ba0dd75を基点に全適格Bond保有者からの選出へ変更し、共通EXEC/PANEL batch・certificate・役務ワーカーと4ノードの有償Final照合を統合した。RFC-0006 §10の段階別予約は未実装。現行leaseのID・Bond拘束・共同Readyを資源予約の代用にしない。署名前の計画でblue/DAA別のMassと、一枝・4 Ready dealer時の保存対象別論理量を算出する。保存量は公開キャリアと役務ファイルの内訳であり、物理容量・Court競合・枝変更時の上限は別途検証が必要。共通PREPARED、実計画の3署名、実投票、公開適用、実Claim/Finalは未実施。
- 共通TB1ワーカーは確定済みassignmentの運用公開鍵から自席と相手を解決する。successor-peers.json の共通方式は listen（ローカルIP:port）と endpoints（運用公開鍵のchannel_commitment小文字hex → 相手IP:port）を指定し、channel-{通信鍵commitment}.pub に各用途の公開鍵1952 bytesを置く。各commitmentは SHA3-512(ASCII "MISAKA/TB1/testnet12/holder-channel-key/v1" || 公開鍵)。当選していない参加者は待機する。旧custodyを同じディレクトリで引き継ぐ場合は legacy_journal_slot に元の席を指定する。旧assignment固定設定は従来通り。epochが変わると進捗キャッシュだけを初期化し、露出journalは引き続き監視する。席交代のRust回帰を追加、構文確認まで。公開境界・実ROLE更新は未確認。
- 署名前の容量表示に4席のVSS私設通信を追加。実装のwire幅から、各用途でdealer 12交換×9,238 B、cross-check 48交換×9,106 B、3用途合計1,643,832 B（再送・IP/TCPヘッダ除外）。通信時間および確保済み台帳容量とは別。公開対応のMass計算には加算しない。
- 初回復旧とROLE更新で、3用途×9段階の予約と同時占有を台帳に記録する実装を統合。共通PREPAREDは確定した共同Ready・用途別予約・元の運用鍵をcoinbase markerに束縛する。EXEC close・当選Original受付・PANEL close・公開証明・Court/Finalが元登録を参照するよう更新した。ML-DSA-65の共通役務と従来のbootstrap記録は個別に復元する。公開用容量、既存Court等を守る実配分、起動境界と正規署名は未確定。Rustは構文確認まで。
- MAD2採択後に既存Bond所有者が未配分の資本を対象モデルへ割り当てるCLIを追加。既存割当とseasoningを保全する。IBMの mad2-admission 読み取り DAA 23,341 で委員会未登録、SmolLM2は未認可、モデル別配分行なし。共通復旧Python 5件、TB1履歴・署名・候補走査7件、4ノードFinal照合fixture 1件が成功。試験用署名のみ。公開取引・実配備・実Claim/Finalは未実施。
- 公開VSSの各段階で、署名済みblue窓に取引を丸ごと収録できる必要条件を予約受付に追加。苦情・訂正・整合・Readyの最大件数、release batchと証明参照を既存Massで検査する。4席・Ready窓4 blueなら最大16件に1ブロックあたり4件分の枠が必要。先端競合・blueの欠番・既存Court義務を含めた配送保証は別途確認する。
- IBM DAA 23,346で192区間の選択枝とpruning pointを実測。先端blue 106,898、pruning blue 31,800、差75,098。64区間ずつのblue/DAA差は65/32、64/32、64/32。現行のfreeze公開はfinalityとpruning ancestryをともに検証する。各区間のヘッダ時刻で換算した追いつき1回は約69〜72日相当。署名前の --timing-rpc-port は3用途の期限余裕とEXEC公開からPANEL closeまでの余裕を表示。予測で閉鎖や公開を認可しない。証跡 docs/evidence/palw/testnet12-common-tb1-clock-23346.json。
- 共通VSS通信鍵を受理済み鍵登録から復元、handover後も元の役務で期限内のEXEC/PANEL要求を処理する。MAD2登録前のモデル別の移行債務を確認する入口を追加。MOE3受賞時に有償HEX64の元Ticket・同一ClaimのFinalを照合し、売買前後のPOSITION残高を同一state commitmentで読み出せるようにした。変更範囲のRust 21ファイルの構文、Pythonの復旧・残高等33件が成功。ビルド、正規3署名、公開取引、実Final/受賞/売買は未実施。
- EXEC・PANEL・ROLEの公開後、単一枝・1割当世代・4 dealer・新規通信鍵12個に必要な役務ファイル107個の論理量は1ノード97,169 B。4ノードそれぞれでDBと同じデバイス上に同じ長さの試験ファイルを置き、ディレクトリ込み462,848 Bを実測した。未決Court、複数世代、snapshot等を含む総上限は未確定。未裁定の不一致・未回答資料・未決裁定があるClaimはhard DAA後も資料予約を保持する修正を統合。証跡 docs/evidence/palw/testnet12-tb1-custody-allocation.json。
- 共通Readyは署名対象を先に永続予約し、再起動・枝替えで元の予約と異なる終了点のshareを書き足す経路を閉じた。既存ファイルを保全。OpenSSL 3で共通復旧Python試験7件成功。Ready再試行・Court保全のRust回帰は追加・構文確認まで。SmolLM2の正式投票には市場移行後の委員会登録、提案・開示の台帳受理が先行する。
- TB1RCV02の旧4席中3署名が、初回世代の基準params ID、初回復旧・共通役務の両有効化DAA、段階別容量policy IDを同時に束縛するよう修正。署名前のローカル確認・手数料支出前の確認・台帳受付で同じ規則を再計算する。初回profileに基準IDを固定し、後続版での履歴再生時も使用する。公開profileは未設定。OpenSSL 3でPythonの共通復旧試験8件成功、変更Rustは構文確認まで。共通役務の矛盾署名の証拠受付からCourt未決索引の設定・解放までの接続は要確認。
- TB1 freeze窓のMass検査に共同Ready（EXEC枠、payload 72 B、compute/transient 18,273/30,252）と候補固定（ROLE枠、236 B、18,437/30,908）を追加。1入力・釣銭1出力の搬送に必要な下限。復旧Python試験8件成功、変更Rustは構文確認まで。ROLE矛盾署名は選択親・DAA・元freeze policyを照合する。TB1CEV01は署名した席を特定できるが立証者・受取先を認証しない。現行QF1判決は有償Original専用で、共通TB1事件の正規開閉と回収は未接続。未決索引だけの登録、fee入力先への報酬、未回収元本からの発行は行わない。
- SmolLM2-1.7BのMac上の登録済みclass（1,866,691,136 B、SHA256 23ae215b…b45f）とtokenizer（9ca9acdd…e47c）を実ファイルから照合。IBM DAA 23,357、読み取り前後同一sink ec40d4ec…c1630 でauthorityEnrolled=false、effectiveAdmissionYes=null、market=null、モデル別配分行なし。稼働版はmoe3-migration-claims-page未対応。新規HEX64提案の生成と投票では、nativeが提案受付に使う初回復旧・現行プロトコルの両有効化境界を照合する。投票先は選択親にある当該modelのHEX64開示受付anchorに固定し、停止モデルへの有償YESを拒否。Rust構文・差分確認済み、ビルド・正式投票・公開Finalは未実施。
- 公開Finalに向けて容量・有効化境界、初回3署名、有償FOW1認可を別担当Goalに設定。旧監査に現れた3 executorをIBM DAA 23,359で再照会（同一sink、全3件truncated=false）。非終端の有償AttemptはBASEに21件、SmolLM2はこの範囲で0件。21件はBASE市場の変換中に待つ義務であり、切替後の委員会登録自体の前提には含まれない。公開snapshot用監査に、実際の市場移行と同じ判定関数によるClaim別表示を追加。docs/evidence/palw/testnet12-market-claims-23359.json。
- 容量担当の採択資料を docs/evidence/palw/testnet12-tb1-capacity-adoption-review.md に統合。計画担当は元4席の公開manifestと元計画IDを再現し、DAA 23,360で既知8本のactive Bondのoperatorが相異なることを照合。後継4席の選定と正規署名は未実施。FOW1担当は同一manifestから20,980 Bの登録payloadを再現し、DAA 23,359で支払候補2本のUTXOを照合。委員会登録489,762 sompiを含む5取引合計2,005,236 sompiを支出上限候補として承認依頼。資金使用・正式投票なし。
- ユーザーはSmolLM2有償認可のtestnet資金使用を承認。使用元はDAA 23,359で照合した登録者UTXOとその確認済み釣銭。委員会登録は489,762 sompi以下、container binding・委員会登録・提案・開示・3署名集約の5取引合計は2,005,236 sompi以下。再送・再構成時も同一予算で照合する。市場移行・各署名条件を満たしてから実行。現時点で支出0。ビルド・配備の許可とは別。
- 承認上限を正規の1入力構成で再計算。binding/登録/提案/開示/3票集約は469,687/489,762/263,950/250,000/531,837 sompi、合計2,005,236。bindingのsubmit-objectに --fee-outpoint を追加し、指定外UTXOの代用を防止。提案と開示を別々にbroadcastすると単独収録で手数料だけ消費し得るため、同一親・同一markerでのローカルテンプレート包含を実装中。支出0。
- 有償SmolLM2の提案と開示について、選択親・完全な署名済み取引2本・正規coinbase受付commitmentを固定し、通常の未競合取引と同じheartbeatテンプレートでPoWへ渡すローカル入口を統合（52f04e149）。元のCourt等の取引・3軸Mass・EVM内容を保全し、束を共有mempoolに個別送信しない。対象Rustの構文とdiffを確認。実行による包含と台帳受付は未検証、支出0。
- SmolLM2の5取引について、各段階に署名済み取引ID・入力・実費を一度だけ予約するSQLite台帳を追加（87dcd8009）。提案と開示の予約は一体で、再送は同一内容のみ許容する。一時DBの回帰3件成功。heartbeatの通常取引・EVM内容と3軸Massは最終coinbaseへの変換後にも照合し、公開用packetの読取はtestnet-12の正規genesisに限定した。送信・ビルドは未実施。
- TB1の4席・1用途の正常な私信交換は60セッション・署名検証120回。段階別の公開検証回数と既存測定の適用範囲を採択資料へ追記（c99802f76）。検証workの固定値と発効境界は未採択。
- bindingはdry-runで予約した取引IDを再構成時の送信直前に照合する。残る4取引は専用CLIで許可UTXO・確定釣銭の由来・未決支出・実費を確認し、共通予算へ予約してから署名済み取引を出力する。Python対象試験5件成功。IBMのtestnet-12でDAA 23,373の同一選択親を挟んで登録者UTXO 2本の額・script一致とmempool/orphanの未使用を照合（docs/evidence/palw/testnet12-smol-funding-23373.json）。実署名・送信・ビルドなし、支出0。
- 既存Mac debugバイナリで現行ML-DSA-65 Readyの正例224回と本文/domain変更の拒否を確認。32回×7群の中央値5.464 ms/件（d01299d1d）。公開復旧の容量レビューに、割当を閉じた後も残る段階予約の台帳キー・値1,958 B/割当と共有索引を追加（49f8ccf11）。OpenSSL 3使用の関連Python試験8件成功。どちらも本番向け容量上限の採択値ではない。
- MAD2の片方がmempoolに混入した場合、その取引と本文内の子孫だけを外し、Courtを含む他の取引で採掘を継続する変更を統合（e9da6be41）。Rust回帰は追加・構文確認まで。IBMのDAA 23,375で選択親ヘッダーのPALW root・128桁の取引ID・payloadのRPC形式を照合した。公開署名・支出・ビルドなし。
- 2026-12-02のユーザー決定をPRINCIPLES・AGENTS・RFC/ADR-0006・Goalへ反映。新規の耐量子署名は全用途ML-DSA-87。上記ML-DSA-65の5.464 msは旧方式の参考記録に限定する。新しい検証鍵は2,592 B、署名は4,627 B。Ready 1件は4,839 B、4席4 dealerのreleaseと参照に必要な最低量は57,010 compute／142,360 transient Mass（06f1f2463）。署名前レビューとnativeの予約判定を更新。既存方式で発行された署名・台帳は歴史的に再検証する。共通役務の生成・受付の87移行と実行検証は作業中。
- 共通TB1の87用版付き鍵登録・VSS・Ready・release・矛盾証拠の検証（8502c0242）および共通役務の専用鍵生成・通信・Ready・release署名（f98f830db、d307267e8）を統合。資金付きReady/ShareRelease作成時の旧4 KiB読取上限をcodecに合わせた。OpenSSL 3.6.3で一時鍵のReady署名を検証し、旧domain・旧tagの拒否を確認。署名前レビュー9試験、Ready試験1件成功、変更Rust24ファイルの構文を確認した。Rust型検査・実ノード・発効は未検証。VSS不一致時の共通Complaint/Reveal/Consistentを作るローカル入口は未実装。
- 共通VSS補正の生成と署名前対象保存（a4fe2a1b5）、署名・窓・fieldを検査する資金付け入口（b41615d69）を統合。Rust実行試験は未実施。公開Finalの期限調査で、holderのpruning待ちとNodeのnative finalized待ちが同じpruning点に依存することを確認。短期の期限設定だけでは解消しないため容量採択資料へ依存関係を追記。秘密曝露の安定条件・公開境界は未変更。
- 後継計画の署名前レビューで、EXEC・PANEL各公開期限のDAA余裕と、最初の有償OriginalがPANEL閉鎖に間に合うblue余裕を合わせて表示するよう変更（829aac2e4）。EXEC公開に余裕があってもPANEL閉鎖が先行するケースを含むPython回帰9件成功。日程推定は合意判定に使用しない。公開用計画の長期日程と短期RFC改訂案のどちらを検討するかユーザーへ照会した。
- SmolLM2の公開売買検査で、市場決済の直前直後を4ノードの選択枝から取得し、元報酬の購入・LP・Miner分配と供給量を独立計算するようにした。買い・売りの各受付区間も登録モデルの価格式、手数料丸め、市場とBond残高の実差分に照合する。同じ区間に別の市場変動があり差分が一致しなければ検証は成立しない。Python対象22件成功、Rustは構文確認まで。公開約定・売却代金の実UTXO・Finalは未実証。
- 短時間TB1をRFC-0006 §6・ADR-0006に設計案として追加。DAA 23,346の192 selected-parent区間から、各closeの3辺・Δblue≥3・ΔDAA≥1の二段待機は約8.0〜8.3分、証明包含各1辺を加えると約10.6〜11.0分。EXEC/PANEL/ROLE共通の深度・固定本文・ML-DSA-87の3/4署名を検査するRust部品と回帰ケースを追加し、構文確認。旧公開条件は稼働中。署名前ロック、枝をまたぐ役務の一意性、carrier・受付fold、holder公開とNode公開の統合、実行回帰・公開実測は未完。ビルド・配備なし。
- 短時間freezeの候補profileを既存の容量表と別domainで識別し、初回復旧の署名対象へ束縛。Nodeの予約検査と署名前レビューで、3用途それぞれのclose後のcertificate枠に14,277 B・32,478 compute／87,072 transient Massを要求する。未有効化。IBM DAA 23,409の直近192選択親区間で3辺・blue差3・DAA差1の履歴を再生し、条件成立までの中央値272.551秒、さらに1辺を含む中央値320.375秒（189区間）。実証明の包含・share公開時間は未測定。Python対象11件成功、Rust構文・差分確認。証跡 docs/evidence/palw/testnet12-short-freeze-depth-23409.json。
- 短時間profileのHolder側で、計画の予約に記録したpolicy IDとローカル採択profileを照合し、EXEC/PANEL/ROLEの候補集合・深度を確認してからML-DSA-87のfreeze票を作る処理を接続。秘密準備時にだけ作成するround別journalに署名本文をfsyncし、再起動後の異なるclose・破損・journal欠落を拒否する。3用途で1席あたり追加15,255 B（論理量）。現段階ではroster・4鍵の由来を固定するためcohort準備段階でpruning履歴を要求し、その準備待ちは短いclose確認の実測に含まれない。短時間profileでのshare放出は未接続。Python回帰11件成功、Rust回帰は追加・構文確認まで。ビルド・実署名・公開有効化なし。
- TB1SFR01の3票集約を資金付き取引の作成入口とNodeの台帳遷移へ接続。元share公開と同じ選択枝のPREPARED／ROLEから署名本文を再構成し、共通役務の予約policy、元期限、3席の署名、closeの深度と鍵の由来を照合する。台帳はroundごとに受理block・close・FreezeIdを1回記録し、pruned carriageの固定幅走査も追加。票順の正規化・重複席・短い票のRust回帰を追加し、変更Rust 6ファイルの構文・差分を確認。型検査・Rust試験・実収録・share放出・Finalは未実施。
- 短時間方式のHolderで、元roundの証明受理行にclose・FreezeIdが一致してからEXEC/PANEL/ROLEのshareを署名する経路を接続。署名前の曝露予約と署名直後の再照合を共通化し、再起動時に版付きmanifest・専用journal IDを照合。closeの枝落ちは当該roundに永続停止を記録し、確実に記録できた場合は他roundの再開を妨げない。証明なし・不一致・再起動・枝落ちのRust回帰を追加し構文確認。容量レビューのmanifest差分を含むPython対象11件成功。Nodeの公開batchと最終公開証明の短時間ゲート、実行回帰、公開Finalは未完。ビルド・署名・配備なし。
- ROLE後継割当のNode検証を短時間profileに接続。元round・close・FreezeIdに一致するfreeze証明の受理blockがshare batchの選択親以前にあることを確認してから、既存のVSS再構成・ROLE選出・担保検査に進む。EXEC/PANEL/ROLEの資金付きbatch作成でも、短時間profileでは一致する証明を要求。未知の予約policyは拒否。旧ROLEは元のfinality条件で再生。Rustの証明不一致・欠落の回帰を追加し、変更4ファイルの構文と差分を確認。EXEC/PANELのNode側publication切替・実行回帰・実testnetは未完。
- 218ecc135で短時間TB1のEXEC/PANEL公開証明をテンプレート生成・台帳受付に接続。share batchの選択親までに、同じclose・freezeの証明が受理されたことを検査する。遅延・別枝・履歴欠落のRust回帰を追加し構文確認。実行は未実施。新世代の鍵登録・ROLE引継ぎblockのpruning到達待ちは別に残り、世代開始から10分の公開は未実証。
- 初回共通TB1の署名前レビュー（--timing-rpc-port）に短時間profile専用の世代準備見積りを追加。最新の割当・4鍵がpruning点に入るまでの1回の待機を共有し、3観測区間のDAA速度と各用途の排他期限から余裕を表示する。DAA 23,346の既存観測なら約69.2〜71.7日。Python回帰14件成功、合意条件・署名・配備の変更なし。
- RFC/ADR-0006に長期の世代準備待機を外す未採択案を追加。初回認可は後継の鍵資料にも署名し、通常交代は独立ROLEで決まった後継の資料を前任3/4が認証する。親世代ごとに署名を一意にロックする前提、累積鍵侵害の限界、欠員時の停止と容量・IBD試験を明記。現方式の鍵・割当の安定判定はHolderとNodeで共通化しRust構文と差分を確認。実行試験・採択・発効は未実施。
- 初回後継鍵固定・独立ROLE結果の前任3/4認証を設計採択。TB1RCV03は元計画と4席の運用鍵・用途別channelを旧4席で認証し、正規のowner登録で照合する。TB1HCR01は元ROLE、4席、鍵、次計画・元期限、容量・担保を検査し、同一親世代の後継を1回記録する。先行認証と旧役務終了後の有効化を分離。署名workerは台帳から本文を再構成し、VSS準備時に作った永続ロックへ署名前に保存する。新profileのHolder/Nodeは認証済み世代と鍵を選択枝上で確認し、毎世代のpruning待機を外す。各世代の公開証明本文・署名を台帳に保管。CLIで前任3票から資金付きcarrierを組み立てられる。4ノード間での自動収集・送信、期限後の独立回復、実運用での鍵保管終了と回帰試験は残る。Python14+2件成功、Rust構文・差分を確認。公開鍵保有者の実署名・ビルド・配備・発効なし。
- 前任4席の既存接続で、同一ROLE後継の署名を席別に検証・交換し、最初に揃った3席の TB1HCR01 を保存する処理を統合。再起動時の証明再照合、異なる本文・誤った席・2票の拒否をRust試験に追加。証明の保存先は役務ディレクトリ配下の `handover-{genesis}/{parent_authority}.packet`。資金付与は `--t12-common-role-control` の `authorize_handover_packet` と `packet_file` で別途行う。差分・Rust構文のみ確認。実行試験、実署名・収録、公開Finalは未確認。
- 初回再始動の署名本文・確認資料・carrier出力を容量policyのdigest照合に結び、TB1RCV03の席順・operator・Bond・鍵commitmentを署名前に表示。鍵を固定するprofileの時間確認から不要なpruning深度問い合わせを除去。初回carrierの4鍵分256 B、通常交代のHCV1片道4,698 B、4席の各方向に1回で56,376 B、各席の追加論理保存上限33,724 Bを反映。これらはcodecとファイル形式に基づく値で実測帯域ではない。OpenSSL ML-DSA-87を含む対象Python試験18件成功。公開署名・配備・Finalは未実施。
- 2026-12-03 JST、testnet-12の各wRPC listenerを所有するPIDからバイナリを照合。4ノードのSHA256は既配備BMR1と一致。virtual DAA 23,446でsinkが一致し、直前に観測した共通anchorのheader PALW rootも一致。SmolLM2-1.7Bの登録artifactは候補inventory rootと一致、inflight 0。G14はPanel 1・事前ready 0。承認済みの登録者UTXO 2本の額・scriptを確認。これらの照会は市場移行や有償descriptor採択を証明しない。公開候補のSHA256は65169689…、状態はunsigned candidate。署名・支出なし。証跡はdocs/evidence/palw/testnet12-smol-model-23446.json。
- SmolLM2有償認可の事前確認を段階別に修正。従来は移行済みgenesis市場にも初回登録条件を再適用し、正規の提案・投票が停止した。登録後は選択親の委員会marker・policy・versionをmanifestと照合し、各genesis市場の移行中または完了の台帳行を確認。二重登録と未登録での提案・投票は拒否。BMR1基準e4da2f2d6にはpalw_current_protocol_v1がなく、開発版の既定値もNone。公開境界は未設定。対象Python回帰8件成功、Rustは構文のみ。ビルド・署名・支出・公開有効化なし。
- 初回TB1署名前レビューで、各段階の不可分なcarrierのMassと件数、全3用途の単一割当の6列ピークをnativeの区間規則で照合する。短時間公開3用途のDAA窓を重ねると、transient Massだけで596,832が必要で500,000を超える。順次公開案を採択資料に追記。1割当が収まっても既存Court・前世代の負担と競合しないことは台帳で別途確認する。対象Python試験22件成功、公開値の採択・署名・ビルド・配備なし。
- DAA 23,449のIBM公開testnetヘッダー193件で、EXECとPANELを同じ連続系列上で順に再現。各closeでselected 3辺・Δblue≥3・ΔDAA≥1と証明包含1辺を置き、最初の包含と同時に次のcloseが可能と仮定。両方を観測できた185開始点で577.970〜736.530秒、中央値638.155秒、600秒以内5件、先端打切り8件。重なる標本であり成功確率ではない。署名・share・実推論・当選Original受付・Courtは未計時。実乱数の公開・Finalは未実施。証跡 docs/evidence/palw/testnet12-paired-short-freeze-23449.json。
- 短時間TB1の3用途で、元のclose・選択親・import世代に照合して永続ロックした自席の署名票を、既存4席の接続で交換する処理を統合。役務ディレクトリの `freeze-certificate-{round}.packet` に異なる3席の証明を保持し、資金付与CLIは証明1本または従来の3票を検査する。EXEC/PANELの対象closeは引き続き正規release requestで指定。各用途のSFV1は全12方向へ各1回で56,376 B、3用途で169,128 B（再送等除外）。容量表は席ごとの最大4票と証明ファイルを計上。Python回帰23件成功。Rustは構文と差分のみ確認し、実通信・3席署名・収録・share公開は未実施。
- 通常ROLE世代交代が期限切れとなり正規3署名を得られなかった場合の個別回復案をRFC/ADR-0006に提示。元のROLE結果・登録鍵を復元できる事故だけを個別更新で固定する未採択案。公開条件・合意コードは変更していない。元期限内のfreeze票再送では保存済み票の署名と元journalの本文を確認する処理を追加。票があるのにjournalがヘッダーだけの場合は停止し、再署名や本文の再設定を防ぐ。Rust回帰を追加、構文・差分のみ確認。公開Final未達。
- commit事前検査に既存のutils build-script実行ファイルを直接使う経路を追加。SHA256 a930793836b46dfc29afbd8ff243afe13f42b672eb73b272b29fdbc90a636d6e で、通常・detached・linked・packed refs（単独とlinked）、ref更新、期待commit不一致と埋め込み無効時の拒否を確認。Cargoは起動せず、今回の確認範囲は既存実行ファイルが出すメタデータ。Cargoキャッシュの再実行判定・配布バイナリへの実埋め込みは最終ビルド時に別途照合。
- TB1HCR01の公開carrierについて、計算・transient Massが十分でも段階の搬送枠が不足する計画を、署名前とNodeの割当受付で拒否する処理を追加。例としてPANEL Ready 16件をblue幅8で運ぶ段階は9,678 B/ブロックが下限。旧profileの履歴判定を維持。Python対象回帰24件成功。Rustの境界試験を追加し構文・差分を確認。公開値・境界の採択、実行ビルド・実台帳試験は未実施。
- 署名前の容量照合にTB1全体のpartition外に残るcompute/transient Massを追加。TB1HCR01でどちらかを使い切る表は拒否。--protected-block-massで既存Court＋通常処理の独立算出値を与えた場合、片方でも足りなければ署名資料を書き出さない。未指定は未確認として表示。V11の34,000 Bは一部で再構成量を含み、保護Massの確定値として使用できない。対象Python試験25件成功。合意値の採択・新規ビルド・公開有効化は未実施。
- IBMの同一sinkでDAA 23,455に対象executor :5の一覧（truncated=false）と全21詳細を再照合。ReceiptLicensed 13、PanelBound 3、Provisional 5、全件openCourts 0。この21件に現時点で期限切れによる解放対象なし。次のPanel期限は23,521、Provisionalのbind backstopは23,652–23,683。旧役務を進める場合の適格席と専用費用はSmolLM2用5取引の承認とは別。
- Mac Studio上のSmolLM2-1.7B実資材と既存SDKで未署名bindingを再生成。保存済みBorshと全バイト一致（SHA256 7c340b64da102b5bf72c6068d093049b1aa519fe41bea83a0f8e086e3770961d）。初回binding手順にindex・segmentの実体照合を追加し、1,869,559,364 Bの正規segmentの通過と不一致の拒否を確認。登録者によるroot指定、公開台帳でのbinding・MAD2認可は未成立。
- SmolLM2認可5取引の運用手順を更新。選択親のTIR登録とinventoryを照合し、同じcontainerの登録済み状態ならbindingへの再支出を停止。後続4取引は指定rootの台帳受付を要求し、異なるrootで全段階を停止。Python対象試験9件成功、Rustの構文を確認。公開台帳での受付、署名・支出、ビルドは未実施。
- RFC-0004の当選候補限定Panelの有効化境界は関数内定数で、将来値を設定してもfork IDに現れなかった。登録時DAAに適用する専用Paramsを追加し、既存のfingerprint・schedule・fork IDに接続。全presetは未設定。市場移行は別のcurrent protocol境界で、登録済みHEX64にはさらに初回復旧境界が必要。None/never・境界前後・他network拒否のRust回帰を追加し、構文・差分を確認。コンパイルとRust試験、公開有効化は未実施。
- aux212-c03-integrationの未コミット作業から、BMR1責任lotによる当選資料保持を5b161c2f6で統合。未解決Court、拘束中または責任期限当日のlot、モデルの退任review中の資料を容量に計上し、同じ判定でGCから除外。責任期限・別claim・欠落lot・容量と解放の回帰2件を追加。Rust構文と差分を確認。permit保持、旧MOE3PAY1残額の元契約、cold復元との一致は引き続き未確認。
- MOE3の決済receiptは購入POSITION総量だけが一致すれば、LPとminerの内訳が1 atomずれても保存額の検査を通過した。quoteとreceiptの両方で購入額に応じた同じ整数配分を適用し、総額不変のずれを拒否するRust回帰を追加。独立計算を含む既存Python証跡試験19件成功。Rust構文・差分確認まで。公開決済は未成立。
- 195896392で当選予約の一回消費記録を受賞の可逆deltaに統合。新規当選Claimの所有者・予約・元の資料責任期限を結合し、資料の容量計上とGCは同じ期限当日を含む。全状態復元時は元Original期限とCourt窓から再計算し、permitとreceiptを双方向に照合。route単体の復元は窓を持たないため構造照合まで。旧発行分の処分権限は追加していない。Rustの境界・復元回帰2件を追加し統合後の構文と差分を確認。実行はビルド許可後。
- 公開SmolLM2の売却証跡をdf2a23bb5で統合。注文txid・model・受付DAA・move indexに対応する支払行を四者の同一carriageで追跡し、売却net・coinbase出力・選択枝での受理・queue消費を照合する。同額同宛先が複数でも、先頭最大8行の台帳順とcoinbase末尾の任意のinclusion bountyを照合して位置が一意なら採用し、複数の位置が残れば拒否する。注文観測Python試験7件成功、Rustの位置境界試験を追加して構文確認。公開売買・支払実績は未取得。
- 初回TB1後継計画の署名前レビューで、公開tipから各用途の最初のblue cutまで最低2の余裕と、認可期限DAA（終端を含まない）を同時に照合。HCR01＋timing RPC指定時、選択tipが既に超過していれば署名資料の出力を停止。観測した後続ヘッダ増分で受付可能・窓超過・観測不足を区別する。対象Python試験20件成功。実計画値、正規3署名、公開有効化は未確定。
- DAA 23,469のIBMで既存21件の共通classをPALW-BASE-0/rc（build_ledger、isBaseClass=true）と照合。TIR登録が必要なTirShardCourtAccusedの計測値はこの旧契約の必須量から除外できる。署名済みローカルCourt取引のseal・filingを比較資料に追加。BASEの全搬送上限・公開容量値の採択は未完了。

- TB1 容量レビューに旧 BASE-0 の class 別 close と署名済み申立ての条件付き Mass を記録。13件の保存済み replay は三根一致、実 leaf のサイズは未測定。
- 初回 TB1 再始動の新規署名入口を鍵固定 v3 のみに限定。専用 lease の旧署名生成を廃止し、元4席の既存世代ロックと履歴デコードを維持。署名資料の生成も TB1HCR01 に統一。Rust はビルド前。
- 旧専任 lease の VSS 署名4入口・release 要求・稼働 worker の旧チャネル搬送／秘密公開を削除。共通 ML-DSA-87、旧公開済み秘密の journal 監視、履歴検証を維持。Rust 5ファイルの構文を確認、ビルドと実行は未実施。
- 旧専任Holderのrelease署名・ML-DSA-65チャネルの送受信・新規custody作成をライブラリから削除。旧custodyの検査、曝露journal再開、共通役務のML-DSA-87送受信と予約済み署名処理を保全。変更5ファイルの構文確認のみ、ビルド未実施。
- IBM の testnet-12 DAA 23,477（sink f818c6d1313a400a076a8d5a756d900b1666f0a6e53275582622da73d5cd520fe5a93d8fe05aa2227e3389b23d2cce0030da08cbd2af0345dc12b470356c6c0a）で、承認済み原資2件の額・script・未使用・mempool競合なしを照合。小額原資6,081,608,351 sompiは DAA 14,267 の coinbase。binding手順で署名前と送信前に同一親・成熟・原資を再確認する。未署名・未送信。
- 旧 TB1RCV01 の署名依頼・carrier と専任 lease の新規生成を Python CLI から削除。保存済み元席・後継席署名の検証、旧 lease の原資・予約・期限の照会を維持。復旧関連23試験成功、旧出力オプション4種の拒否と履歴 lease の読み取りを確認。
- 公開4ノードの異なるpeerでDAA 23,477の選択header・親・PALW/UTXO commitment・carriageの親state rootが一致。各carriageは1,710,071 Bの先頭ページを照合。DAA 23,479の同一先端でtb1-committeeは旧bootstrap plan、ML-DSA-87、commonAdmission/QF1 active。配備版RPCにinitialRecovery/bootstrapPreparation欄がなく、正規3署名や後継計画の成立はこの照会では判定不能。原票 testnet12-four-nodes-23477-tb1.json。
- DAA 23,477 header が拘束する親のcarriage全1,710,071 Bを公開4ノードから別々に取得。SHA256 b4e5cb2bb315257ab88b428c80f41af35ea88e6e3e9c8928c25018281eb5e1b0。配備版 e4da2f2d6 の mad2_admission_authority は aux 212 の mad2-authority を読む。from_state の省略対象は claim-local であり、当該 Borsh キー列が全体で0件なので親状態に委員会登録行は存在しない。旧・共通TB1復旧行のキー列も0件。復旧 v3 carrier の受付は配備版に未実装。証跡 testnet12-four-nodes-23477-tb1.json。

- MOE3 復元監査：新規発行契約の未決市場原資が旧単発 retry 行へ移された状態を、checkpoint・carriage 共通検査で拒否する。旧原資の期限後拘束を維持。ソース差分のみ。復元・reorg・IBD の実行確認は未実施。
- MOE3 成立時の POSITION 配分検査を ae5b8dc9e から統合。購入額と LP 配分額から整数丸めで両受取量を再計算し、合計を維持した 1 atom の付け替えを拒否する回帰ケースを収録。Rust 試験の実行はビルド承認後。
- POSITION 売却代金の照合を df2a23bb5・99dca58c6 から統合。注文由来の payout 行を coinbase の順序付きバッチ・出力 index・消費まで追う。Python の対象7試験成功。Rust ビルド、4ノード実決済は未実施。
- POSITION 実証で受理直後の選択状態 DAA と署名済み注文期限を照合。期限超過・許容窓超過は残高差が正しくても拒否。最大窓は Rust 正本から取得。Python 対象8試験成功、公開取引は未実施。
- 公開 pre の 1af96d613 を基点に TB1・有償 FOW1 系列 ce817afe2 と aux212/C03 作業スナップショット 892097de5 を統合。旧 MOE3PAY1 の期限後残額は ADR-0016 の拘束維持を適用。SmolLM2・TB1 の Python 対象試験計40件が通過した。Rust のビルド・実行、履歴復元・公開 Final の確認は未実施。
- 初回復旧の新規署名資料・carrier生成を共通関数でも TB1RCV03 に統一。旧形式の提案照会を維持し、RFC-0006 §9.1 の適用範囲を明記。ML-DSA-87 テスト鍵を用いた3席認証を含む Python 20試験成功。公開4席の鍵固定・実署名は別工程。
- 初回認可1件と後継4席の鍵登録4件について、署名前の容量照会で既存Court・通常処理の保護Massを控除し、不可分な取引が収まる最小ブロック数を算出する。保護量未指定・他処理なしの下限は同居可能と仮定して2、初回認可を別ブロックに置く場合は3。公開網の期限・保護Massは未採択。
- 前項の2／3ブロック試算を訂正。Nodeは初回認可と各鍵登録に個別の lifecycle ブロックを要求するため、実装上の最小は1＋4＝5。後継4鍵が揃ってから新規VSSを最初のexchange cut未満で準備する条件も、観測tipを使う署名前照合に追加。公開期限の採択・実収録は未実施。
- IBM の公開 testnet-12、DAA 23,485 に固定した連続193ヘッダーを照合。認可収録から4席目の鍵登録まで毎選択ブロックに1件収録する仮定では、4区間のヘッダー時刻差は189窓で中央値318.330秒、95百分位372.247秒、最大385.079秒、blue差4〜5。認可直前の親から数えた5区間は188窓で中央値410.335秒、最大525.095秒。観測最大のblue進行にも合わせるなら、最初の交換cutは認可収録blue＋6以上が必要。これは鍵登録までの標本下限で、私信・VSS・再送・公開までの10分保証は未確認。原票 [選択ヘッダーと分布](docs/evidence/palw/testnet12-tb1-key-registration-clock-23485.json)。
- 有償SmolLM2の登録前に現物を照合。Macの登録artifact（1,866,691,136 B）、候補index（129,035 B）、segment（1,869,559,364 B）のSHA256が登録資料・運用手順と一致。署名前の3点照合を[手順](docs/operations/models/testnet12-smol-binding.md)に反映し、掲載したPythonで現物を検査。4 VPSの / と /dev/shm をそれぞれ同一filesystem内の通常ファイル・同一長で検索してSHA256を比較。登録artifactはIBM・5.104.81.23・169.58.232.113で一致、95.111.236.186では未検出。候補indexとsegmentの同一ファイルは4台とも未検出。外部配信・別マウント・圧縮保存は調査範囲外。登録者のroot選択、配布、実署名、台帳受付は未実施。
- SmolLM2 bindingの事前確認で、選択台帳から合意検証と同じ関数でActive登録者を解決。元Bond outpoint・ML-DSA-87公開鍵由来のアドレスを照合し、運用CLIも署名前に鍵から同じアドレスを再導出する。受理済みbindingの後続工程には現時点の登録者状態を追加条件にしない。対象Python 9件成功、Rust構文を確認。ビルド・実署名・公開送信は未実施。
- SmolLM2手数料の釣銭を再利用する際、履歴取引のpayloadを予算予約の段階と照合。bindingでは版・class・候補container rootも照合する。公開IBMのDAA 23,483で出力を含むgetBlock応答の取引ID・金額・script型を確認。保存済み未署名Borshの識別部が一致。別段階・別rootの拒否を含むPython 9件成功。実取引・資金消費なし。
- 公開Finalの4ノード照合で、保存したG14承認ブロックの実体も検査する。Final receiptの承認block・元Claimの原資参照・chain domainを照合し、Nodeと共通の関数で選出席の署名・元期限・coinbase markerを検証する。既存のreceipt単独・Original照合モードは保持。Python収集試験1件（成功・承認欠落・reorg等）とRust構文を確認。公開Claimによる実行は未実施。
- 公開IBMの同一sink、DAA 23,490で登録7 classのAttempt診断を照合。BASEを含む4 classは外部Court予約21/21、SmolLM2はTIR_CLASS_CONTAINER_UNBOUND。後者だけからCourt余力は判定できない。前回のPanelBound 3件は引き続き同phase（期限23,521）、Provisional 5件のbind backstopは23,652〜23,683。完了前に空席として扱わない。現行preの当選限定slotはEXEC close時に reserve_winner_court_bucket から既存予約と共通の受付枠を検査するため、同状態が有効化時にも続けば新規slotは満枠で拒否される。[観測原票](docs/evidence/palw/testnet12-attempt-court-23490.json)
- DAA 23,491 の同一sinkで旧PanelBound 3件を個別確認。全件rebound済み（22,480〜22,482）、openCourts=0、accusationPending=false、receiptPause.open=false。配備版 e4da2f2d6 の sweep_deadlines は deadline < ctx.daa_score で適用する。23,521までは期限内であり、現状が続くと23,522以降の最初の適用で2回目のtimeout終端の対象になる。Voidedは外部予約の対象外。3件の自然終端、同時新規流入と空き枠は適用後の実台帳で再確認する。[Claim別の観測](docs/evidence/palw/testnet12-rebound-court-23491.json)
- 有償HEX64当選候補用のEXEC登録ツールで、選択親の外部Court予約、既存session、署名するquoteの期限bucketをモデル読込・署名前に検査する。台帳適用と同じ受付条件を使用し、実予約は収録時に再検査する。満枠・空き・Claimへの付替えの前後に事前照合を加えた。Rust構文・差分のみ確認。ビルド・Rust試験実行・公開登録は未実施。

- MOE3 発行 outpoint が結合された受賞の復元時に、原資 DAA の役務 plan と BFT 支払済みフラグ・認可主体を照合する。旧市場未配分90 sompi、BFT拘束5 sompi、翌期間のplanがあるケースの復元回帰を追加。Rust構文・差分のみ確認。ビルド・復元実走は未実施。

- 4ノードの有償Final証跡の保存前に、Python側でも登録descriptor・同一attempt・四Rootと件数から元Ticketを再計算し、署名済み257-bit targetと厳密比較する。現行登録経路の固定値は2^255。既存HEX64ベクトル2件でtarget一致拒否・1大きいtarget受理・Root順序不一致拒否を照合。対象Python試験2件成功。実Finalの採取は未実施。

- 公開4ノードの同一sink（DAA 23,496）でヘッダーPALW commitmentと追跡中の旧PanelBound 3件・4クラスの受付診断が一致。3件は期限23,521のまま、配備版の受付診断は21/21。期限超過による空きは未観測。[4ノードの実測](docs/evidence/palw/testnet12-four-node-court-23496.json)

- 初回TB1復旧の署名前レビューは、観測したselected-chainの各区間で復旧後4件の後継鍵登録まで最初のVSS cutより前に収まるかを集計する。blue飛びと観測末尾の打切りを区別し、推定だけで有効化しない。旧v1公開計画のオフライン再読時の未定義変数も修正し、オンライン世代境界の照合は維持。ML-DSA-87試験鍵を含む現行22件と履歴3件が成功。正規署名は未取得。

- TB1HCR01の1席・3用途・後継認証完了時の保存レイアウトを4台で実測。稼働DBと同じデバイス上の隔離ファイル131個で各台259,369 B logical、712,704 B allocated、ディレクトリ込み761,856 B。旧87構成の125,899 Bとの適用範囲を採択資料に明記。実鍵・台帳操作なし。複数世代・Court・DBを含む総上限は未確定。

- SmolLM2の初回binding署名前・送信前の選択台帳照合を review-binding に統合。後続4取引と同じ固定SHA256の委員会manifestを一時コピーしてnative照合に渡す。元登録者、root候補、承認UTXO・成熟・mempool・同一親を確認。変更manifestをnative実行前に拒否する回帰を含むPython試験10件成功。実署名・送信・支出なし。

- POSITION売買の4ノード証跡に、元Finalと同じclaim・attempt・close・slot・reservationを持つ受賞ブロックのcoinbase出力を追加。発行outpoint・スクリプト・金額・原資DAA・消費済み予約と照合し、直後の選択ブロックで4台の受理IDを要求する。売却代金が支払待ちでも原資照合は先に保存する。既存Python経路試験8件成功、Rustは構文のみ。実受賞・売買照合は未実施。

- RFC-0016 §2.3の登録者あり市場で、現行境界以降の売買はowner、および採用版で受取権を持つcontributorのbondを選択台帳から解決できる場合に約定する。宛先不明時の旧fee burn・ownerへの振替を防ぎ、購入は既存の返金経路を使う。端数でfeeが0になる注文も同じ受付条件。受取bond欠落・配分0のRust回帰を追加。構文・差分確認のみ、ビルド・公開有効化なし。

- MOE3市場の署名前照会を実際の約定判定に同期。moe3-market の tradingAuthorized に登録者feeの受取先条件を含め、CLIは未解決の場合に署名・資金入力選択前に理由を返す。genesisと境界前後のRust回帰を追加し、変更4ファイルの構文・差分を確認。Rust実行、公開配備なし。
- MOE3 の cold 復元・pruned IBD の共通検査で、受賞記録と消費済み attempt の一対一対応を検査する。初期実装 382d08d76 から発行時に両方が保存されることを確認。重複・孤立した attempt を拒否する回帰条件を追加。Rust 構文と差分のみ確認し、ビルド・復元試験は未実施。
- 通常の TB1 世代交代を保存済み台帳から監査する読み取りコマンドを追加。tb1-ready-fixture --read-t12-handover CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT SUCCESSOR_ROLE_ROUND で ROLE 選出結果・後継4席の鍵 commitment・前任3席の ML-DSA-87 署名を照合する。退任済み世代も round を指定可能。試験条件を追加し Rust 構文と差分を確認。ビルド、実台帳の証明書での実行は未実施。
- IBM の testnet-12 で同一 sink（DAA 23,502）の照会前後を固定し、SmolLM2 の承認済み手数料原資2件がいずれも未消費、登録者 script・想定額と一致し、当該ノードの mempool・orphan pool に競合入力がないことを確認。署名・送信は未実施。署名時に再照合する。[原資照会](docs/evidence/palw/testnet12-smol-fee-sources-23502.json)
- SmolLM2 初回 binding の署名済み object を予算 DB の隣に保存し、再開時の送信 ID・費用上限を永続予約から復元する手順に更新。lookup は既存 DB を読み取り専用で開く。SmolLM2 Python 試験11件と Bash 構文を確認。公開署名・送信なし。
- SmolLM2 の後続4取引で、署名済み取引と費用予約を同じ永続DBトランザクションで保存し、標準出力喪失後に lookup --include-transaction で同じ署名済み本体を取得可能にした。提案・開示の一括保存、再読、異なる本体の拒否を含む対象Python試験12件成功。公開署名・送信は未実施。
- 短時間TB1の採択資料にfreeze証明・batch・公開参照の3収録を含む観測窓を追加。既存193ヘッダーで1用途中央値480.255秒、EXEC・PANEL通算は181窓中600秒以内0件（最短885.747秒）。実収録・推論前の楽観試算。署名前レビューの対象Python試験23件成功。
- TB1署名前レビューに1用途のcloseから公開参照までのDAA・blue差と排他的期限の標本下限を追加。DAA 23,485までの187窓は全てDAA＋3、blue＋6〜7。最速収録仮定はclose DAA＋4、さらに1〜2ブロック遅れる標本では＋5が必要。対象Python試験23件成功。期限の採択・有効化は未実施。
- SmolLM2 の Miner・Panel 共通の tokenizer.json（2,104,556 B）を Mac と4 VPSで読み取り照合。SHA256 9ca9acdd…888e47c と長さを含む keyed BLAKE2b の登録 tokenizer ID 57c55fb2…515ac2 が一致。/ と /dev/shm の同一 filesystem 内の通常ファイルで IBM 3件、95.111.236.186 5件、5.104.81.23 1件、169.58.232.113 6件。該当パスの存在を確認した範囲で、運用中の端末の設定や実Claimでの読込みは未確認。再現手順を binding 運用文書に追加。
- 2026-12-02 17:59 UTC、登録済み SmolLM2-1.7B artifact が未検出だった 95.111.236.186 に、Mac の一致済みコピーを復元。IBM と同じ /root/bmr1-rollout-e4da2f2-20261202/models/smollm2-1.7b-instruct.class.palwtir に、受信側で 1,866,691,136 B・SHA256 23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f を照合後、上書きなしで設置。設置後の空き 18,193,674,240 B。ノード設定・サービス・台帳の変更なし。候補container bindingと実Claimは未実施。
- 有償 HEX64 の Miner・G14 再実行が、認証済み EXEC close 内の一意な descriptor disclosure から base・frame を直接取得するよう統合。従来のローカル指定は照合用に維持。SmolLM2 候補の実 wire から base 218 B・frame 272 B と descriptor の一致を確認。Rust 構文・差分のみ確認、ビルド・公開推論は未実施。
- 有償HEX64でG14完全再実行が出力したjob token IDをFinal・Awardの作成端末へ引き渡せるようにした。両端末はEXEC枠の署名対象の件数・prompt rootに照合し、規定の公開用token開示を生成する。従来の元job・tokenizer方式は維持。Rust構文・差分を確認、ビルド・公開Finalは未実施。
- 公開IBMのDAA 23,512にて getPalwNodeStatus の fenceSchedule 末尾は22,850、schedule ID は 150dfc19b6ba278259e6b672bf91e0d9d275a1ac08372ad1dd10c9f3dac43b8d。preの初回TB1復旧（登録済みHEX64認可でも使用）の関数内固定Noneを独立の合意パラメータに移し、Params・schedule・fork IDに接続。全presetは未設定。境界前後・対象network・未設定の回帰を追加し、Rust構文と差分を確認。公開境界採択・ビルド・台帳有効化は未実施。
- 共通Bond役務の境界をtestnet-12専用の合意パラメータ・fork scheduleに接続。公開初回復旧だけを先に有効にすると旧専任leaseと旧復旧carrierを受け付ける期間が生じるため、共通役務が初回復旧時に既に有効であることを設定検証で要求。RFC-0006に明記、未指定・逆順・同時境界の回帰条件を追加。Rust構文・差分を確認、公開値は未設定。
- TB1初回世代の容量表と基準パラメータIDを関数内の固定NoneからParamsへ移し、合意設定・schedule・後継計画の署名対象へ結合。共通役務の境界だけを設定した場合、短時間公開・前任認証が欠ける場合、またはTB1がブロックMassを使い切る場合を設定検証で拒否する。公開容量・DAAは未設定。既存の署名前Python試験23件成功。追加したRustの設定・ID回帰は構文確認のみ。
- 公開IBMの同一sink（DAA 23,515）で追跡中3件はいずれもpanel_bound、期限23,521。新規当選slotは外部Court受付と期限bucketを検査したうえで別途資料在庫も予約する。その在庫上限が固定Noneで全slotを拒否していたため、当選限定の有効化境界に結合した合意パラメータへ移し、署名前の検査と台帳適用に同じ値を渡す。全presetは未設定、上限未指定・0での有効化は設定エラー。境界・ID回帰を追加しRust構文と差分のみ確認。
- SmolLM2の未署名HEX64候補（docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json）と既存リプレイの「2+2=」4 tokenで、当選限定の有償試行1 slotに必要な資料予約を算出。frameは9+64+17+6=96 token、最大生成2 token、幅2,048。decoder_spec.rs の maximum_work_material_bytes に従い、Original 320 B、入力・出力ID 408 B、Readout 16,896 B、Trace 8,104 B、合計25,728 B。登録時のTrace上限は最低102葉。同時に保持する既存資料・予約に加えて25,728 Bの空きが必要。これは公開パラメータの採択値でも実ディスク測定でもなく、TB1の段階別MassとCourt枠は別に検査する。
- 資料GCと復元のpermit照合を共通化。署名済み当選登録または発行原資に紐付く受賞でpermitが欠落していれば資料圧縮を中断する。どちらの識別子も持たない履歴受賞の読み取りを維持。Rust構文と差分のみ確認。
- I16・I17受領側 5139783be を 7583caed7 に統合。通常CLIとfixtureで有償登録のCourt・保存量・target照合を共有し、受賞原資の出力上限とv1/v2境界を維持。I17の将来slot割当は独立SCHEDULEとし、公開presetの難易度・target・ExecCredit policyは未設定。競合解消後の差分・Rust構文・依存宣言を確認。実carrier/RateClock reader、正規publication、コンパイル、復元実走、公開Finalは未確認。
- I17のcold checkpoint・pruned carriage共通の復元入口で、ExecCredit発行元の受賞、予約・freeze・署名ロック、消費済みslotとcursor、取消との競合を照合。解放済み予約の履歴は保持する。回帰試験のソースを追加し、構文と差分を確認。実際のIBD・reorgは未実施。
- DAA 23,523、公開4ノードの同一sink・PALW commitmentで旧PanelBound 3件がいずれも23,522にvoidedとなったことを確認。対象executorの非終端は20件（Provisional 2、PanelBound 4、ReceiptLicensed 14）。以前21/21だった4 classの配備版診断はBASEで拒否理由なし、他3 classは当epochのモデル機会枯渇。空き3枠とは推定しない。SmolLM2は引き続きTIR_CLASS_CONTAINER_UNBOUND。証跡 docs/evidence/palw/testnet12-court-after-panel-timeout-23523.json。
- 通常Minerは落選時に正常な観測結果と空のtransactionsを返す。output-packet指定時に提出不能な空ファイルを書いていたため、落選時は新規ファイルを作らず、同じ出力先に旧packetがあれば取り違えをエラーにする。落選・空の署名段階・既存ファイル保全の回帰を追加。構文と差分のみ確認。
- SmolLM2の未署名PALWART3候補を管理4台に配置。各ノードの既存TIRから重みを再利用し、index・segmentのSHA256がMacの候補と一致することを4台すべてで確認。パスとdigestは docs/operations/models/testnet12-smol-binding.md。登録者署名・支出・公開bindingは未実施。
- SmolLM2署名前照合がcarriageの対象親をsink自身と比較していたため、sinkが選択した親と対象親を照合し、親の適用後状態をcommitするsinkヘッダーのpalwStateRootを使用するよう修正。4台ともsink DAA 23,527、親23,526、両ヘッダーのrootは異なる。旧23,523証跡のheaderPalwCommitment欄はRPCのpalwCommitmentであり、同ブロックのpalwStateRootを今回別途4台で照合した。IBMの同一sink前後でMAD2委員会未登録、SmolLM2、モデル未認可、市場nullを確認。署名前Python対象試験8件成功。支出・署名なし。
- 初回TB1復旧より後に共通役務を有効化する設定はNodeが拒否するが、署名前の計画生成は両境界より後の開始日なら通していた。署名本文の生成前に同じ順序を要求し、同時境界・逆順の回帰とRust/Python共通digest例を更新。OpenSSL 3を使ったPython対象24件成功。実鍵の署名・公開値設定・ビルドなし。
- SmolLM2のMiner・G14用tokenizerを4台の候補containerに併置。各台で2,104,556 bytesの登録commitmentとSHA256を読み戻して照合した。モデル実行・署名・台帳変更は未実施。
- TB1初回復旧の署名前評価で、4席の運用鍵登録を選択履歴上に投影する際、最後に観測できた登録blockのDAAも元の役務期限と照合する。blueに余裕があっても期限ちょうどの登録を成立可能件数に含めない。Python対象試験3件成功。公開パラメータ、署名、配備に変更なし。
- TB1HCR01の2世代同時保持をIBMの台帳と同一デバイスで測定。全channel鍵更新を想定した1席分は262ファイル、ディレクトリ込み1,478,656 B。候補の運用保存量として容量採択資料に追記。公開profile・署名は未変更。
- 初回TB1で4鍵が揃った時点のVSS開始可否を、各用途の実workerのreleaseFromDaa条件で署名前に集計。既測189窓の4選択区間はDAA＋2。登録と私信開始の境界を含むPython対象26試験成功。
- 共通TB1の実worker間隔と既測193ヘッダーを使い、4席・3用途の全VSS私信に必要な待機時間を評価。共通blue締切が認可＋6では観測完了187窓中9窓が44.5秒未満、＋7では186窓中0窓。通信時間とDAA制限を含む公開値は未採択。
- TB1の後継鍵準備と席別の鍵束縛取引を通常CLIに接続。各席の既存ML-DSA-87署名処理をfixtureと共有し、通常CLIは現在のsinkと手数料UTXOを照合、署名済みpacketを排他的に保存してから別コマンドで提出する。Rust構文と差分を確認。ビルド・鍵生成・署名・送信・公開有効化は未実施。
- 初回TB1再始動の旧席による認可を通常のmisaka mining authorize-tb1-recoveryへ接続。既存fixtureと同じ選択台帳preview・鍵読込・一世代一本文の署名journal・排他的な署名出力を使用。Cargo manifestをoffline/no-depsで読み取り、Rust構文と差分を確認。コンパイル、実署名、公開有効化は未実施。
- 初回3署名certificateの手数料付与を通常CLIへ接続。指定sinkのヘッダー・選択親・carriageのcommitment、ローカルNodeのquorum preview、手数料入力を照合してpacketを保存。既存の通常CLIから別途提出可能。Rust構文・差分のみ確認。署名・費用使用・公開適用なし。
- TB1署名前レビューに復旧certificate＋4鍵登録の5取引分の費用を追加。通常CLIの1入力1釣銭で3署名なら3,162,273 sompi、4署名なら3,220,123 sompi。Python対象26件成功。Rustの実builder回帰を追加（未実行）。SmolLM2予算に含めず、実支出なし。
- 共通役務workerの署名済みReadyを通常CLIで照合・資金付与し、提出用packetへ保存する経路を追加。既存fixtureと署名検証・手数料作成を共有。ReadyのRPCは明示cutと従来のROLE/selectedに加え、EXEC/selected・PANEL/selectedの各固有締切から集計する。構文・差分のみ確認。実署名・費用使用・公開Readyは未実行。
- 通常CLIの fund-tb1-joint-ready を実装。同じsinkでEXEC・PANELそれぞれのReady締切、round、dealer定足数、未記録、EXEC freeze前の余裕を照合し、手数料入力を検査して共同Ready取引を保存。用途・round・tip取り違え拒否の回帰を追加。Rust構文と差分のみ確認。実収録は未実施。
- 共通役務の短時間freeze証明・release batchの資金付与を通常CLIに接続。元のpurpose/closeに固定し、fixtureと組立・署名検証・復元処理を共有。選択台帳に従って各段階を個別に保存・提出する。Rust構文と差分のみ確認。実公開・支出・ビルドなし。
- 通常CLIでEXEC・PANELの公開参照取引を作成可能にした。元のclose、batch親と現在のcarriage、選択チェーン上の収録body・coinbaseを照合する。構文・差分のみ確認。実certificateの収録、Final、I17のSCHEDULE receipt接続は未確認。
- 2026-12-03 04:37 JST、公開testnet-12の4台を読み取り照合。DAA 23,547、blue score 107,308、選択block fe8e2f040cc7dad1…156642f75 で親・PALW/UTXO commitment・親state root・合意設定が一致し、4 peer IDは相異なる。169.58.232.113の対象JSON RPCは26354（26314は異なる設定で未同期）。IBMの稼働RPCは tb1-committee を返すが tb1-successor-joint-ready は unknown view。後継共同Ready・新規有償Finalは未確認。実測ファイル fleet-20261202T193723Z.json はローカル claims-evidence に保存。
- 公開IBMノードの同一sink前後（DAA 23,549）でSmolLM2のMAD2委員会未登録、effectiveAdmissionYes=null、market=null、配分行なしを確認。5取引の署名前レビューに、ローカル設定のgenesis・合意パラメータID・有効化スケジュールIDと稼働RPCの照合を追加。市場移行の採択境界をローカル設定だけで成立扱いしない。Python対象14件成功、Rustは構文のみ。署名・支出なし。
- 公開4ノードのSmolLM2受賞・売買の照合を拡張。受賞元の選択親で署名済みPanel支払先・同periodのBFT planを開き、受賞前後の受取人別未払行から、順序付きcoinbase出力と4ノードでの受理まで追跡する。既存残額との合算時は受賞寄与額と出力額を別記。BFT planなしの枠は未払いとして記録。Python対象9件成功。Rustは構文のみ。実支払・公開Finalは未確認。
- 通常CLIの有償登録・実計算前に、指定blockが選択チェーン上にあり、carriageの親・commitmentと一致することを照合。G14は採掘Originalの再実行前に受付と共通の署名・EXEC登録・四Root由来Ticket・登録時target検証を使用する。既承認・反証済み・期限後の承認処理は実推論前に終了。構文・差分のみ確認、公開推論と署名は未実施。
- 共通役務の公開VSS（complaint・correction・consistent）の署名済みpacketを通常CLIで検査・資金付与する入口を追加。用途別roster、ML-DSA-87署名、選択チェーンの先行cutとblue score、現在sink、手数料入力を確認して提出前packetを保存。各取引の手数料試算・builder回帰を追加。Rustは構文のみ確認。初回3署名・VSS送信・支出は未実施。
- 共通TB1の係数・署名journalを初期化する際、公開用markerの永続化直後に停止すると秘密材料のディレクトリが見つからず復帰できない順序を修正。割当単位の保存先を先に永続化し、同じ材料の公開だけを再開できる。旧markerのみが残る場合は再生成を拒否。中断位置2種のRust回帰を追加（未実行）、構文と差分確認。運用資料にworkerの公開VSS packet名を記録。
- TB1の署名前レビューに、鍵登録後のEXEC・PANEL公開用制御取引の内訳を追加。苦情がない場合はネイティブworkerの規則に従って公開consistentを0件とする。各用途3 dealer・各3 Ready・3 releaseなら25取引7,579,650 sompi、4 dealer・各4 Ready・4 releaseなら39取引11,744,774 sompi。ROLE・採掘・Court・再送・初回5取引を除く。Python対象27件成功、支出なし。
- TB1HCR01容量表を照合し、3用途の私信交換・苦情・訂正・整合確認・Ready・release・certificateで検証作業予約が0でも、他列が正なら通ることを確認。新profileの設定検査、初回・通常交代の割当受付、署名前レビューで拒否するよう修正。21箇所とpartitionのゼロ値を含むPython対象27件成功。実測単位・十分な予約量・有効化境界は未採択。Rustは構文確認のみ。
- I17のSCHEDULE受領側で、EXEC_SLICEがslotとcreditを占有する前に、実headerのnetwork、選択親、receiptの署名anchor・producer、slice形状・payload rootを照合する。履歴の読取失敗はローカルエラーとして返す。正常例と6種の不一致の回帰を追加。Rust構文・差分のみ確認。正規publication reader・公開Finalは未確認。
- 有償EXEC登録の通常CLIで、開いているEXECのblue score・release DAAとCourtのtrace葉数上限を鍵・artifactの読込前に照合する。登録窓はvalidatorのPREPARED照合、remoteの登録・投票と同じ判定に統一。境界回帰を追加。構文・差分確認のみ。選択headerがcommitする親stateと、次のcloseでfreezeを束縛する実際の選択親の対応は引き続き確認が必要。
- 通常CLIの有償HEX64登録で、台帳照合に使うcarriageの親と、次のEXEC closeがfreezeへ含める選択親を分離。request.parentは現在sinkに固定し、出力にfreezeParentを明示。提出時も最初の送信前にcloseをdecodeし、その親のfreezeでPANEL支払指図の署名と登録窓・sinkを確認する。ノードは引き続き実templateの親で検証する。Rust構文・差分のみ確認、取引送信・公開Finalは未実施。
- TB1共通Readyのnative検証時間を切り出す任意実行の対象試験を追加。4つの公開テスト鍵で受理・別鍵拒否を確認後、合意側のverify_common_readyを各64回・5組計測する。IBMの既存releaseディレクトリでは当該テスト実行ファイルを確認できず、今回はRust構文・差分のみ確認。実測、容量採択、後継3署名は未実施。
- 2026-12-03 05:07 JST、公開4台は同一sink（DAA 23,558）・親・PALW commitment、異なる4 peer ID。全台でSmolLM2の委員会未登録、有効YESなし、市場なし、モデル指定配分行なし。IBMで承認済み原資2件（6,081,608,351／243,264,334,061 sompi）は金額・scriptが一致し、当該入力を使うmempool取引0件。署名前チェックを公開genesisと選択親headerのDAAにも固定。Python対象14件成功。資金未使用。照会記録はローカル claims-evidence/smollm2-{mad2-20261202T200754Z,fees-20261202T200846Z}.json。
- IBMでJSON RPC 26314を所有する稼働PIDのバイナリSHA256が公開Hotfixのc06b3e6b…09ae87と一致。DAA 23,560の同一sinkで、genesis Qwen 8k旧市場はopen、準備金161,246,540,513,507 sompi。Hotfix e4da2f2d6のCommonAuthority適用は旧市場が存在すると委員会行の書込み前に拒否する。SmolLM2の登録bond・inventoryは承認対象と一致し、bondはactive。公開署名前の診断を移行境界未設定・将来DAA・市場照合欠落に分けた。署名・支出なし。生の照会はclaims-evidence/smollm2-enrollment-20261202T201138Z.json。
- 公開IBMノードで市場・holder照会の前後とholder RPCのtipHashが一致（DAA 23,560）。Qwen 8kは在庫311,587＋当該holder 10,000＋retired 178,413＝500,000 whole POSITION、baseも241,077＋198＋258,725＝500,000。Qwen準備金161,246,540,513,507 sompi。既存のDAA 22,933実台帳fixtureの市場移行回帰に、旧holderの1兆atoms償還・再償還時の差分0・他市場保全・償還単体のundoと全差分redoを追加。構文のみ確認。実市場移行・償還・売買は未実施。ローカル証跡 claims-evidence/market-holder-20261202T201328Z.json。
- 初回TB1HCR01の署名前レビューで、ROLE freezePolicyを通常交代用CommonRoleTermsから、そのnext_scheduleを400 BのScheduleOpeningから再計算する。署名対象を出力する前に役務期限・後継EXEC/PANEL順・strideと次世代への加算上限を確認。両commitmentの不一致、正しくcommitされた進行不能なstride、ROLE placeholder違反を含むPython対象29件成功。後継者は実ROLEで選出する。運用計画の値・署名・公開有効化は未確定。

- 通常CLIに ROLE 候補集合の freeze と後継席割当用の参照取引の作成を追加。freeze は選択 tip の ROLE Ready quorum と既定 policy を照合し、割当は元 freeze と選択枝の公開 batch・署名済み share を照合する。Rust 構文確認のみ。実署名・包含・世代交代・公開 Final は未確認。

- 通常世代交代の `mining fund-tb1-handover` を追加。holder が保存した TB1HCR01 を、選択 tip の実 UTXO を読む RPC から validator と共通の受付関数へ渡し、要求した後継 authority ID と一致する場合だけ手数料付き取引を作成する。実署名の取得、送信、台帳受理、後継世代の開始は未確認。変更した Rust 6 ファイルの構文と差分の空白を確認した。

- 通常世代交代の開始取引 `mining fund-tb1-epoch-start` を追加。指定 tip が commit した親状態から後継認証・公開鍵・3署名を照合して schedule opening を取り出し、旧公開窓の終了、新世代の開始窓、選出席、段階別容量を確認して TB1CHO01 を作成する。手数料付き packet の送信・包含と次世代の VSS 開始は未確認。

- 通常CLIの署名済み Original 送信時に、推論開始後の締切経過や予約失効を検出する照合を追加。送信直前の選択tipがcommitした親状態から EXEC の登録・seed を開き、同一の四Root・Ticket・固定target・署名・原資・Panel締切を再確認する。実際の包含時スコア、coinbase marker、採択はvalidatorで判定する。Rust構文と差分のみ確認。実送信・Finalは未確認。

- 通常CLIに公開testnet-12用の読み取り照会 `mining review-mad2-enrollment` を追加。公開genesis・params・scheduleと指定sinkを照合し、委員会・市場移行・登録者・containerを表示する。既存の手数料予約前レビューと読取処理を共通化した。予算・認可準備のPython回帰14件成功。Rust構文確認のみ。登録・支出・投票は未実施。

- 2026-12-02 20:29 UTC 公開4ノードのサービス別JSON RPC（IBM 26314、5.104 26344、95.111 35354、169.58.232 26354）で、DAA 23,566 の同一ブロックが各選択枝にあり、header の PALW state root と params ID が一致することを確認。4台とも MAD2 authority 未登録、SmolLM2 authorized=false。IBM の旧Qwen市場は open、準備金161,246,540,513,507 sompi。台帳書込み・署名・資金使用なし。生の照会は claims-evidence/fleet-palw-admission-20261202T202920Z.json と ibm-admission-20261202T202819Z.json。

- 通常CLIの `mining sign-mad2-model-vote` を追加。指定した公開tipのモデル・投票中anchor・期限を確認し、親状態に記録されたdescriptor・committee・commitmentに対する自席のYES／NOだけを既存journal経由で署名する。fixtureの提案照合・票集約処理をCLIライブラリと共通化。実鍵による署名、委員会登録、有償認可、ビルドは未実施。

- MAD2提案・開示のpacketで、RPCが照合した親状態とheartbeatが次に採掘する選択tipが1ブロックずれる問題を修正。両hashを保存し、minerは直接の選択親関係、期限、取引とnative markerを照合する。委員会登録・提案・集約票のbuilder出力を元の手数料予約と同一DB transactionで保持し、中断後も再署名せず復元可能。Pythonの予算・認可試験16件成功、Rust構文確認。公開収録・支出は未実施。

- MAD2の委員会登録・集約票もheartbeatのローカル入力に接続した。手数料予約DBから署名済み取引・元の親・markerを復元し、voteは元の提案期限も照合する。Pythonの予算・認可試験18件成功。Rustの単一票回帰を追加し、構文のみ確認。公開収録、台帳上のモデル認可は未確認。

- SmolLM2の `verify-vote` を追加。有効なYESのmarkerをRPCに出し、同一tipで承認済み候補のdescriptor・inventoryと世代、元の提案と集約票のcommitment、3件の予約済み署名取引と実ブロックの本文・親・期限を読み取り照合する。採掘許可・配分は別に記録。Python回帰19件成功。公開網の票・認可は未実測。

- TB1初回復旧の署名前レビューで、ROLEが固定する最初の通常後継計画にも採択候補の同じ容量表を適用する。VSS搬送・単一計画の予約ピークを照合し、初代のみ成立する計画を検出。対象Python試験33件成功。世代をまたぐ空き容量と実際の署名・収録は別途確認する。

- TB1HCR01の後継認証は前任ROLEの期限内に台帳のAllocationを照合するため、稼働予約が最低2世代分必要。署名前チェックで認証可能な最も遅いDAA・blue scoreにおける両世代の予約ピークを計算し、下限でも収まらない計画を拒否する。未決Court・他の予約・実際の収録時点は台帳で別途照合する。対象Python試験34件成功。

- I17のEXEC_TX受理で、同じpublication・署名anchor・roundからproducer用のpermitを再導出し、receiptのcredit・予約・slot・証明書・選択親と照合する。選択チェーンとmerged carrierに共通適用。座標やcredit集合の不一致を扱うRust回帰を追加し、構文確認済み。実行・実receiptでの確認は未実施。共通ROLEのScheduleOpeningは3用途の世代交代用で、独立SCHEDULEの供給実装は調査した作業ツリーから見つからなかった。

- 通常ROLEの後継認証に必要な時間を既存の193ヘッダーで再生。ROLE割当後の4鍵登録と前任認証には最低5選択ブロックを要する。両端のある182窓でfreeze→認証の中央値886.658秒、全観測窓を含む排他的期限はfreeze DAA＋7。実署名の収集・実収録は未計測。署名前レビューに集計を追加し対象Python試験35件成功。

- 公開4台でDAA 23,574の選択block・PALW rootが一致。SmolLM2のMAD2委員会未登録・YESなし・市場なし、配分行は取得されず。証跡はローカル claims-evidence/smol-readiness-20261202T204949Z.json。登録後の照合用に verify-enrollment を追加し、選択台帳の委員会marker・policy・versionと予約済み署名取引の本文・親・収録blockを確認する。対象Python試験20件成功、Rust構文確認のみ。資金未使用。

- 通常heartbeatはQF1 Originalの取引タグを認識してもclaim markerを生成せず、既存の台帳試験はそのmarkerを手入力していた。選択親で認証済みEXEC closeと公開証明の祖先関係を照合し、候補ブロックのblue/DAAで共通Original受付検査に合格した場合だけcoinbaseへClaim IDを入れるよう接続。既存試験の正常系を自動markerに変更。Rust構文と差分のみ確認、ビルド・実行・配備は未実施。

- MOE3受賞の通常CLIで、親状態を共有する別ブロックを報酬原資として指定できた。署名前に原資ブロックと指定した選択ブロックの一致を確認し、送信前にもその実body・元ClaimのOriginal・原資script・選択tipを照合する。保存済みpacketも同じ送信検査を通る。Finalのheartbeat markerは既存の共通検証を使用。Rust構文・差分を確認し、ビルド・公開決済は未実施。

- 通常CLIに mining moe3-source-template --original-block を接続。選択枝に収録されたOriginalからjobを読み、登録producerの通常宛先で原資指定RPCを要求し、返された同期済みtemplateの補助金と契約別宛先を照合する。原資要求が無効な場合の旧RPCの通常templateへのフォールバックを修正。隔離producerもSRC1/SRC2を保持し候補DAAで照合する。両版と親不一致のRust回帰を追加。構文・差分のみ確認し、公開採掘・決済は未実施。

- 公開testnet-12の通常PALW producerに、運用者が特定の親とjobへ原資を指定する入口を接続。mining moe3-source-template の producerRequest を MISAKA_T12_MOE3_SOURCE_REQUEST が指す運用者管理ファイルへ原子的に置く形式。候補DAAの契約版、coinbase実体の正額補助金・宛先、台帳上の資金条件を照合する。署名前・公表前に要求と選択tipを再確認する。過去親の要求は通常生成を妨げず、資金指定だけでは受賞やTicket消費は成立しない。構文・差分確認のみ。公開環境の設定・署名・配備なし。

### testnet-12 初回TB1認可の署名前確認

- 初回は旧4席のうち3席が、同じ後継4公開鍵を含む v3 本文の `approval_id(domain, body)` を認可する。署名CLIは配布profileの初回復旧DAA・共通役務DAA・初回容量profileから `authorized_ruleset` を導出し、旧計画、世代1、選択台帳、ローカル席鍵を照合する。現在は採択値が揃わず、署名依頼用IDを確定できない。通常世代交代のhandover票は初回認可に使用しない。
- 容量採択資料末尾の69〜72日/回は旧commitでのpruning待ちの観測。新規登録に短時間公開profileを選ぶ際はRFC-0006「短時間公開profile案」に基づいてfreeze条件と有効化境界を採択する。旧ML-DSA-65 Readyの計測値を共通ML-DSA-87の予約値に流用しない。
- TB1短時間公開の署名前レビューで、選択ヘッダの終点時刻が始点より古い区間を10分以内の件数と所要時間統計から除外。EXEC・PANELの連続区間では逆転件数と先端の観測不足を別計上する。DAA・blueによる期限試算にはこの時間フィルタを適用しない。逆転時刻の回帰を含むPython対象32件成功。
- 2026-12-02 21:03 UTC、IBMの選択親193ヘッダ（DAA 23,484〜23,579）でTB1SFR01の最短搬送順を再計算。1用途のclose→publicationは187区間で中央値468.384秒、最大563.830秒、DAA差2〜3。EXEC公開と同時にPANEL closeを置く楽観条件でも2用途合計は181区間で最短777.320秒・中央値951.312秒・最大1076秒、10分以内0件。署名収集、実推論、候補受付、Courtは時間外。10分を2用途合計の期限とする根拠は得られず。観測窓のみを覆う1用途の排他的DAAオフセット4は採択値ではない。入力と集計は claims-evidence/tb1-freeze-window-20261202T210344Z.json。
- 初回後継4席の公開鍵登録に必要な4選択子ブロックのDAA差を署名前レビューに追加。IBMの既存193ヘッダでは189区間でDAA差1〜2。旧短時間profileの枝で復旧と4登録を同時と仮定していた準備期限試算も、観測最大差を加えて最終鍵から成熟を数えるよう訂正。鍵拘束v3では観測幅を報告し、枝ごとの受付・登録機会は従来どおり個別に評価する。対象Python試験32件成功。
- 有償MinerのオンラインOriginal生成で、PANEL締切・登録期限・資金・モデル認可を、状態をコミットした選択ヘッダのblue/DAAで事前確認する。従来はその親のscoreを使い、提出時点で閉じた枠にも実推論を開始し得た。履歴Court処理と既存オフライン入口を維持。Rust構文と差分を確認、ビルド・推論・公開送信は未実施。
- G14では指定ヘッダのDAAで完全再実行前に排他的期限を確認し、直接反証のCLIにも同じ時計を適用。実推論後の署名済みPanel返信については、有償取引の最初の送信前に現在の選択枝でOriginal・未承認・Court状態・割当を再取得し、ブロック検証と共通の関数で期限、席順、全返信署名を確認する。確認中にtipが進めば既存packetを再試行できる。構文・差分確認のみ、Rust実行と公開Claimでの確認は未実施。
- 共通ReadyのML-DSA-87実測について、管理4台の /root・/opt・/usr/local の既存実行ファイルを調査。5.104のconsensus-core試験6本（うちreleaseは6,155試験）、95.111と169.58の旧debug試験でも対象の計測関数を確認できず、IBMの同範囲には該当実行ファイルなし。システムOpenSSLは4台とも3.0.13で87を列挙しなかった。今回の調査で検証単価は得られていない。次回許可済みビルドの同一最適化試験バイナリを再利用する。
- 登録済みSmolLM2のMAD2提案・program開示を通常CLIへ接続。指定ヘッダに束縛した親状態から既存builderで2取引を作り、再送用packetを保存し、送信前に最新の選択枝で同じ開示・提案を再検査する。運用手順を更新。構文・差分確認のみ、公開署名・支出・ビルドは未実施。
- 登録済みHEX64の正式投票について、既存の独立した委員署名から手数料付き集約取引を通常CLIで作成・保存できるよう接続。送信前に最新の選択枝で最初の決定として受理可能かを照合し、YESは停止状態・市場条件も再検査する。既存決定と矛盾する票は通常の認可提出から除く。Rust構文・差分確認のみ。公開投票・支出・ビルドは未実施。
- SmolLM2委員会登録などの釣銭を後続の認可費用に使う際、履歴指定のblock hashを実ヘッダと照合し、元の署名済み取引が予算DBにあれば署名を含む全取引フィールドを収録内容と比較する。RPC付帯情報は比較から除く。IDのみの旧予約は既存のUTXO・入力元・原価照合を継続。署名差替え・履歴block不一致を含むPython対象21件成功、支出なし。
- 有償Finalの署名済み3取引の提出に、現在の選択枝での再照合を追加。最初の手数料取引を送る前に、公開profile、EXEC証明、元のClaimと資金予約、Court期限、開示されたjob、G14承認・未処理義務・既Finalを合意側のFinal検査で確認する。確認中にtipが変われば同じpacketで再試行。構文・差分確認のみ、実行試験・公開Final未実施。
- IBM公開台帳DAA 23,585で旧BASE executor :5の全51行を取得（truncated=false、前後同一sink）。DAA 23,359の21件とClaim IDで照合すると当時PanelBoundの3件が23,522でpanel_unavailable終端。他の18件に加え、新規3件（受理23,522〜23,523）が現在の非終端21件を構成し、内訳はReceiptLicensed 15・PanelBound 3・Provisional 3。全行openCourts=0。Finalの1件はDAA 22,920の履歴。期限経過で3件終端しても新規受付があり、空き3枠とは扱えない。このexecutorの旧債務をTB1予約採択時に考慮する。生の照会は claims-evidence/legacy-executor-20261202T211953Z.json。
- IBMのgetPalwProducerFactsで同じexecutor :5を使い、SmolLM2（DAA 23,585）はTIR_CLASS_CONTAINER_UNBOUND、旧BASE（23,586）はhard-deadline bucket 0の21/21で拒否。各照会は前後同一sink。これは稼働版Attemptの診断。preの当選候補用予約はcheck_winner_court_roomで共有ingressと候補の実期限から求めるbucketを個別に検査する。旧BASEのbucket 0を全モデル・全期限の空き枠に換算できない。原票は claims-evidence/court-facts-20261202T212126Z.json と court-base-2d2c430d2589a212.json。
- 有償EXEC登録の通常CLIで、署名policy・target・対象期限のCourt予約・資料保存上限を指定tipヘッダのDAAで照合するよう訂正。状態を確約するヘッダと、そこから開示した親状態のDAAを診断で区別した。PANEL公開開始が登録の排他的期限以降になる要求も合意検査と同じ境界で署名前に拒否する。実際の受付時点での最終判定はclose収録時。Rust構文と差分のみ確認、ビルド・署名なし。
- I17のproducer bondのActive条件をpermit作成側からcreditの共通適格性検査に集約した。予約後にproducerが退任した場合も、merged carrierの選別と台帳消費時に同じ条件を照合する。既予約の解放・取消は引き続き可能。SCHEDULEの正規publicationを供給する具体的なCarrierHistory実装は統合先に見当たらず、公開の未来slot割当は未実証。Rust構文・差分のみ確認。
- TB1時刻観測と同じIBM選択枝193ブロック（DAA 23,484〜23,579）の実搬送を確認。coinbase以外は23ブロック・48取引、全てPALW lifecycle。配備版の取引サイズから再計算したcompute Massは全件RPCと一致。各次元上限500,000に対しピーク（DAA 23,532）はcompute 145,663・transient 496,972。実搬送に4席release batchを上乗せすると17/193、ROLE証明単体なら11/193、ROLE同時予約198,984 transientなら21/193で上限超過。空きブロックへの繰延は計算に含めていない。連続最速包含を期限保証に使えず、既存契約の残作業・期限と別途照合が必要。個別txid・両Massは claims-evidence/tb1-block-mass-23484-23579.json。
- DAA 23,484〜23,579の同一193ヘッダと実搬送をblock hashで結合。4席の短時間公開を3ブロックに順次置くと、1用途の10分以内はMass制限で178/187、既存取引との同居を避けると162/187。後者の観測最大DAA差5から、close+6を1用途の排他的期限のレビュー下限候補とした。2用途合計は両ケースとも0/181。採択・署名・配備なし。
- 短時間公開を使う有償EXEC登録の構造的な最小間隔を訂正。EXEC closeから確認3辺、freeze証明、release batch、publication、当選Originalが続き、その次以降にPANEL closeが必要（blue差8以上）。初回共通復旧の署名資料作成と通常Minerが、7以下で成立不能な計画を拒否。8は最速包含の必要条件で、推論・署名・混雑の余裕は別。境界試験を含むPython対象33件成功、Rustは構文確認のみ。
- 初回ROLEでcommitする通常交代の計画にも有償Originalの提出窓を照合。短時間公開のblue差7で署名資料作成を拒否し、8で作成する境界を確認。署名集約にも同じ開示資料を要求。対象Python試験33件成功。公開網での正規署名・Finalは未実施。
- 通常ROLE交代の期限候補を既存取引込みで再計算。193選択ブロックの182窓で、4鍵登録と前任認証までを覆う排他的下限はclose DAA＋8、割当DAA＋5。署名収集などの実時間は別途必要。各窓の包含候補を保存。
- 有償HEX64のMAD2提案と定足数取引を準備するCLIは、指定ヘッダが現在のsinkであることを照合する。提案の有効化・世代・期限、投票と集約の期限・合意更新の事前判定には、そのヘッダのDAAを使う。開示した親状態のblockは引き続き取引資料に保存。Rust構文と差分を確認。コンパイル・実署名・資金使用は未実施。
- 通常CLIにMAD2委員会登録の取引準備を接続。市場移行・共通認可の有効化、genesis市場、委員会manifest、登録者の成熟した手数料UTXOを選択先端で照合し、資金ファイルの上限内で作った取引を保存する。提出時に先端の変更を拒否。Rust構文・差分のみ確認。実署名・送信・ビルドなし。
- 通常委員会登録CLIも、指定したモデルに期待するcontainer rootが台帳で受理済みであることを支払署名前に照合する。SmolLM2用5取引の既存運用と同じ順序。運用Python試験12件成功、Rustは構文のみ確認。候補rootの採択を依頼、署名・支払なし。
- I17のSCHEDULE予約をRFC-0014 §3の未来slot条件に合わせた。包含猶予内の古い署名slotを持つcarrierでも、凍結時のRateClockが既に到達したslotには新規予約できない。slot 10のcarrierが現在slot 12で到着する境界試験を追加。Rust構文・差分を確認、試験実行はビルド許可後。独立SCHEDULE publicationと具体的CarrierHistoryの接続は未完了。
- IBMの公開testnet、DAA 23,593の同一sinkで既存Courtを再照合。23,490で追跡した8件のうち3件は23,522でPanelUnavailableによりvoided。同じexecutorの非終端一覧21件（打切りなし）には23,522〜23,523の新規3件が入り、内訳はreceipt_licensed 15、panel_bound 3、provisional 3。旧BASEのhard-deadline bucket 0は21/21、SmolLM2はTIR_CLASS_CONTAINER_UNBOUND。期限到来による個別終端を新規有償Claimの空枠として計上しない。原票の要約は docs/evidence/palw/testnet12-attempt-court-23593.json。
- SmolLM2の初回binding用にverify-bindingを追加。認証済みcarriageのclass・inventory・containerと、選択枝の受理ID、mergeset内の搬送ブロック、予算予約の入力・実費・釣銭を同一tipで照合する。対象Python試験13件成功。公開binding未成立のため本番の受理証跡は未取得。
- 初回bindingの実証を受理ブロックの前後で照合するよう更新。状態遷移は同じrootへの再提出を無変更で受け入れるため、取引IDの受理と最新状態のroot一致だけでは初回の証拠にならない。親状態の未bindingと受理後の期待rootをnative readerで照合し、両ヘッダーのcommitmentを出力する。再提出を拒否する境界を含むPython対象13件成功。公開binding未実施。
- G14承認後の有償Finalについて、取引準備と提出が同じ公開profile・work・Court・資金の検査を使うよう統一。オンライン準備は認証済み親状態を開示したヘッダーのDAAで期限を判定し、reviewDaaを記録する。親時点では期限前、ヘッダーで期限到達となる場合の不要な待機と、公開Final無効時の手数料署名を回避。Rust構文・差分のみ確認、ビルド・公開Finalは未実施。
- commit事前検査に実checkout指定を追加。独立に固定した40桁の期待値、cleanなルート、既存utils build-scriptのfull/short出力をCargo開始前に照合する。配布kitのlocal/5104ビルドにも同じ期待値を渡す。既存実行ファイルで4種類のGit配置とref更新・不一致を軽量再現。releaseは未起動。
- 有償Court資料応答の準備で、参照する親状態に加え、指定ヘッダーのDAAが資料期限内か確認する。署名済み応答の送信直前にも現在の選択枝で要求ブロック・Original・attempt・期限を再照合する。期限直前と期限当日の境界を既存試験に追加。Rust構文と差分を確認し、ビルド・実行試験は未実施。
- 初回TB1の3署名を依頼するpreviewと手数料準備で、現在のtipの次に取り込み可能な最小blue scoreからVSS準備猶予を照合する。運用側もtipが最終包含可能scoreに到達した時点で閉じる。TB1RCV03の送信前に現在の署名・期限・後継鍵を照合し、同じtipの台帳で未使用世代・anchor・担保・段階別容量を再確認する。境界試験を更新し、Rust・Python構文と差分を確認。実署名・送信・ビルドは未実施。
- TB1通常交代の容量レビューに、前任世代の未解決caseが後継の公開窓まで続く場合の6列の必要量・不足量を追加。合意側Calendarと同じくEXEC・PANEL・ROLEの保持予約を元期限後も数える。採択資料での条件付き試算であり、実際の未決件数や公開値は未確定。対象Python回帰1件成功。ML-DSA-87のnative Ready計測ログは取得できず、容量値の採択・ビルド・公開有効化は未実施。
- 公開4ノードを各自のローカルwRPCで同時照会。選択ブロックDAA 23,600でhash・親・PALW root・params・scheduleが全件一致、照会中sink不変。判定DAA 23,601でSmolLM2は委員会未登録、有償認可なし、市場なし、モデル別配分行なし。元データは docs/evidence/palw/testnet12-smol-four-node-23600.json。配備前の稼働台帳における観測。
- moe3-awardのClaim照会に、同じ受賞workから発行されたI17 ExecCreditの状態と判定DAAを追加。予約中と消費後は凍結ブロック、集合、期間、用途を表示し、消費済みなら正規certificate、署名anchor、slot、搬送・受理ブロックを保存行から表示する。発行前の受賞履歴はexecCredit=null。Rust構文・差分を確認。正規SCHEDULE供給元、実receiptでの照会、公開網の消費は未確認。
- 初回TB1RCV03の署名者が呼ぶnative previewにも、復旧収録後の4席分の鍵登録が最初のVSS交換期限より前に完了できるかの下限検査を追加。任意のPython時刻観測を使わない署名・資金準備・送信でも同じ制限が効く。最も早い用途の期限との等号・加算オーバーフローのRust境界試験を追加し構文確認。OpenSSL ML-DSA-87を使った署名前レビューのPython回帰33件成功、skip 0。公開署名・ビルドは未実施。
- SmolLM2の既存Mac実行（入力4・生成2 token、3.111秒）と193実ヘッダを再利用。既存取引を動かさず、EXEC公開後にOriginalを別blockで収録し指定blueでPANELを閉じられるかを、同じ157開始点で比較した。差8/10/12/16の成立窓は70/120/135/132。差12の22件はPANEL予定blockが使用中。公開有償推論・当選率を表さず、署名・通信・各用途DAA窓は別条件。比較原票 testnet12-smol-original-window-23579.json から全4件を独立に再計算。
- POSITIONの実売買証跡に注文取引自体のnetworkFeeSompiを追加。注文と元取引の各ブロック本文を認証し、入力のtxid・indexで参照した金額合計から全出力を引く。買いの釣銭を売りに使うケースは買いブロックから解決し、他の原資は --funding-block で追加できる。資料不足なら未解決outpointを列挙し手数料をnullにする。売買Python回帰9件成功、Rustの手数料境界試験を追加・構文確認、公開約定と実手数料は未確認。
- 初回TB1RCV03の署名後に収録が遅れた場合も、実際の収録blue scoreで後継4鍵の登録余裕を再判定する。最初のVSS交換締切までに4件を収録できない候補は一回限りの復旧を消費しない。RFC-0006と署名前の履歴窓集計を合わせ、Python対象33件成功、Rust構文確認。公開適用・実署名・ビルドは未実施。
- 初回TB1RCV03後の鍵登録4件について、DAA 23,484〜23,579の既存193ブロックで実取引を温存して収録余裕を再算出。全48取引がlifecycleのため23ブロックを除外し、後続4件まで観測できた166窓でblue差4〜7、DAA差2〜4、最大618.123秒。鍵登録だけで全観測窓を覆う最初のVSS交換締切の下限は復旧収録blue＋8。私信時間・混雑余裕を含まない。原票要約と入力digestは docs/evidence/palw/testnet12-tb1-initial-binding-headroom-23579.json。
- SmolLM2有償認可の5取引を同一選択先端で精算照合する verify-budget を追加。初回binding・委員会・正式YESの既存監査を通し、収録済み取引の入力と釣銭を承認済み2原資からたどり、予約額・各上限・総額上限と照合する。対象Python試験23件成功。実支払・公開認可は未実施。
- I17の予約時にSCHEDULE公開用の別global slotと公開先行期間が残るか照合する。これで最速の公開でも使用できない区間にExecCreditを拘束することを防ぐ。RFC-0014 §3とRust境界試験を更新、構文・差分確認のみ。正規SCHEDULE publicationとnative reader、実行試験は未完了。
- 通常Minerの有償登録準備は、署名quoteの期限が属するCourt bucket番号・DAA幅・上限と、旧Claim数・当選候補用予約数を選択台帳の受付判定から出力する。評価DAAと参照blockを併記。満杯時の拒否と共有session制限は同じ判定を維持。予約追加前の内訳の境界試験を追加しRust構文を確認、ビルド・公開登録は未実施。
- 当選候補限定の通常MinerはEXEC登録の所有者署名・資金同意署名前に、選択台帳の予算コピーで実際の見積と同じ担保・モデル別報酬予約を試す。成立時は評価DAA、配分epoch、報酬上限、必要責任額とBond額を出力し、実予約はclose収録時に行う。remoteの予算再生もMOE3に旧tierカタログを要求していた前置検査を除去し、個別quoteの正規市場検査を使用。Rust構文確認のみ。公開資金使用なし。
- 公開CourtのEnd／LastChunk資料要求を作るworkerが、正規profile有効後もprivate設定のみを見てUnsupportedとなる経路を修正。選択tipの台帳DAAと同じ公開検証境界を確認してから、draw・期限・既要求・反証状態を照合する。隔離genesisの既存条件を維持。境界前後と未有効profileのRust試験を追加し構文確認、ビルド・実要求・公開Finalは未実施。
- G14の不一致通知も通常CLIの送信直前に選択枝の担当・元Original・Court状態・期限・ML-DSA-87署名・同じ関係の既通知を照合する。ブロック検証と同じ署名検査を使用し、署名前には既反証のOriginalを除外する。選出席と対象外席、締切前と締切当日の試験を既存fixtureに追加。構文確認のみ、公開通知・ビルドは未実施。
- POSITION売却の受理前後で、同じ注文・DAA・move indexに属するowner／contributor手数料の受取先・額を既存の選択枝snapshotで照合する。見積のうちqueueで追跡できない差額は明示する。Rust・Python構文と差分のみ確認。実売買、受取人の着金、pool・burnへの差額の帰属は未実証。
- TB1初回復旧の組立者が、承認済みassignmentに対して先着1〜2席のML-DSA-87署名もオフライン照合できるようにした。検証済み旧席番号と残席数を返す。certificate生成には従来どおり異なる3席以上を要求。既存の署名試験に部分受領のケースを追加。構文と差分のみ確認、実署名未取得。
- TB1復旧のオフラインPython回帰33件成功（OpenSSL ML-DSA-87、skipなし）。使い捨て旧席鍵で1・2署名の部分照合、定足数未満の組立拒否、席番号を取り違えた署名の拒否、3署名certificateの全バイト（manifest・席順・署名列）を照合。実運用の前任署名と公開台帳での受理は未確認。
- IBM公開testnetの選択sink a4d084b495809f4c（DAA 23,611、判定23,612）でSmolLM2の委員会未登録・認可なし・市場なし・モデル配分行なしを照合。別の選択sink 1af2c4efb8d166ad で承認済み2原資（0004533d…:2＝6,081,608,351 sompi、00022210…:1＝243,264,334,061 sompi）の金額・登録者script一致、mempool／orphan poolに使用入力なし。各照会中sink不変。初回binding候補rootの採択を確認中。支払・署名は未実施。
- IBMの公開JSON wRPCを所有するkaspad実体は既配備e4da2f2版のSHA256 c06b3e6b…と一致。稼働版のParamsには市場移行用palw_current_protocol_v1がなく、統合版の公開既定値も未設定。SmolLM2のroot採択後も、5取引の支出には市場移行の発効が必要。委員会登録の共通レビューと直接の資金付きfixtureが、共通認可・市場移行の両方の発効と1件以上のgenesis市場の全件適格性を要求するよう統一。Rust構文と差分のみ確認。
- MAD2の通常CLIで委員会登録・個別投票に使っていたgenesis／合意params ID／schedule IDの照合を共通化し、提案＋開示と正式定足数票の搬送取引にも適用した。現在sinkのcarriage取得・手数料署名より前に接続先とローカル設定の相違を拒否する。Rust構文と差分のみ確認。公開取引作成・送信・配備は未実施。
- TB1初回復旧と4席の鍵登録について、5つの別ブロックで既存義務を保護した後に残る両Massの余裕を署名前レビューに追加。鍵登録の実装サイズから保護可能な上限はcompute 447,835／transient 334,180。照合用の限界値であり、公開予約値の採択ではない。負の余裕が出る案は署名資料・certificateを書き出す前に拒否。Python対象33件成功。公開値・署名・ビルドに変更なし。
- TB1初回復旧の既存193ブロックで、4鍵登録後からVSS交換締切までの余裕を、既存lifecycle取引と4席3用途のworker最低待機44.5秒を合わせて再評価。認可blue＋8では6窓が不足、＋9では締切まで観測できた161窓が全件条件を満たし最短125.916秒（末尾9窓未観測）。容量採択資料に記録。私信の完了・公開期限は未実証、ビルドなし。
- TB1共通VSSの送受信は用途別にblue交換締切とreleaseFromDaaの両方を照合する。channel公開鍵の取得時には過去blockの読取とキャッシュの永続化があり得るため、選択tip・IBD世代を再確認する位置を両鍵取得後の私信開始直前に移した。待機中に枝や世代が変われば転送せず次pollで再評価する。Rust構文・差分確認のみ。通信中の枝替えと4席の期限内完了の実動確認は未実施。
- MAD2の登録済みHEX64提案では、提案と開示の手数料入力に署名する前に、台帳と同じopen_registered_hex64で候補を開く。個別投票・定足数集約にも同じ検査を使用し、候補JSONに記載されたtokenizerIdと、投票資料のinventoryRootを選択登録・提案に照合する。旧投票資料で補助フィールドが省略された場合も元のdescriptor・開示検証を維持。Rust構文確認、周辺のSmol予算・搬送Python回帰23件成功。Rust実行・有償認可・実Claimは未確認。
- 公開Finalの4ノード照合で、Original・G14署名・Final証跡を開くローカルreader自身のgenesis／params ID／schedule ID、commitした子・親・PALW rootを、各ノードが一致したcheckpointと比較する。証跡追加後も同じreceiptを要求。readerのschedule違い・子違いを含む対象Python試験2件成功、Rust構文確認。実Final・Rustビルドなし。
- 公開Final証跡のG14署名検査に、認証済みEXEC登録のowner鍵と元Originalのproducer bond鍵からそれぞれ再導出したactorを記録し、選出された署名者がどちらとも異なることを照合。4ノード報告でも同じ条件を要求する。各除外対象との一致を拒否するケースを含むPython対象2件成功。Rust構文確認。実Finalや実参加者の独立運営は未実証。
- I17のSCHEDULE受領側で、実readerが認証するfreeze署名slot・公開署名slot・公開時RateClockを区別した。producerのpermit作成とvalidatorの消費（TX／SLICE）でfreezeと公開の別block・署名slotの厳密な順序・公開時の先行期間を照合し、TXではplanとreceiptの3座標の一致も要求。等しいslot、未来slot、先行期間不足、加算overflowのRust試験を追加して構文を確認。正規publicationの供給と実readerは未接続。ビルドなし。
- 有償MinerとG14再実行の共通入口で、任意のローカルbase/frameを認証済みEXEC開示と比較してからartifactを開く。登録済みrootとクラス定義でdecoder・tokenizer・入力条件を検査し、実際の重みのinventory rootとleaf数を照合してから推論に入る。誤った開示や入力で明示的なinventory走査を始める順序を修正。Rust構文と差分を確認、ビルド・推論・速度計測なし。
- 元Originalの保存journalからCourtへの資料応答を作る際、通常CLIのmaterial_request_status出力を直接指定可能にした。受付済み要求のClaim・actor・Trace位置を使い、descriptor・attempt・Trace root／件数・照会DAAと要求期限を照合する。送信直前の選択枝の再照合は従来どおり。Python対象3件成功、Rust構文確認。実要求・送信なし。
- 保存済みCourt資料応答の送信時に、選択枝の未決要求と期限に加えて、署名済みpayload内のTrace recordとMerkle pathを再照合する。元Originalのdescriptorと履歴互換の検証分岐は台帳処理と共用。Rust構文・差分確認のみ。実送信・Finalは未確認。
- I17の消費済みcreditの復元時にも、予約集合を固定したblockとSCHEDULEのcertificate公開blockが異なることを要求する。両者だけを同一にしたsnapshotの拒否試験を追加。Rust構文・差分確認済み、試験実行と実IBDは未実施。正規publicationとnative readerの供給は引き続き必要。
- TB1初回3署名前の計画レビューで、ROLE freezeから次世代の最初のVSS交換締切まで、初回交代と以後の反復交代の両方に最速包含でも必要なblue差14を照合する。差13の各拒否と差14の境界を含むオフラインPython試験34件成功。署名・公開有効化・ビルドなし。
- 再始動前の管理対象4ノードで、稼働testnet-12のバイナリSHA256がすべてc06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87であることを確認。選択block DAA 23619／blue 107453のPALW・UTXO commitment、各ノードの親状態root、genesis・params・scheduleが一致（docs/evidence/palw/testnet12-pre-recovery-fleet-23619.json）。IBMのDAA 23620で既存tb1-committeeは4席・ML-DSA-87・QF1 activeを返すが、後継計画のtb1-recovery-anchorはunknown view。現行配備では署名前の正規anchor照会に進めない。読み取りのみ。
- SmolLM2のMAD2署名済み登録・提案・定足数取引の送信前にノードのgenesis・params・scheduleを再照合する。登録は送信する取引そのものから台帳validatorと同じ関数でplan・委員割当を再検査し、市場移行・未登録条件と確認済みsinkを要求する。周辺の手数料・搬送Python回帰23件成功、Rust構文確認。Rustの実行、送信、実資金消費なし。
- POSITION実売買の最終証跡には買い・売り両注文の全原資outpointの解決を要求する。両方のnetwork fee、購入gross、着金確認済み売却netを用いて2注文合算の現金・POSITION増減を出力する。原資資料不足時は確認済みの支払証跡を保存し、不足outpointを示して終了。Python対象10件成功。実取引・ビルドなし。
- SmolLM2のPOSITION売却時、受理前のモデル所有者・採用提案者のbond支払先と配分率から各手数料を整数で独立計算し、注文別queue行と照合する。改善poolへの留保は有効な方針と累計phi_inの受理前後差で検査し、同一ブロックの別の入金が混在して差が合わない場合は照合不成立。受取人違い・行欠落・pool差額・ゼロを含むPython対象11件成功、Rust構文確認。実売買・手数料着金・ビルドは未実施。
- POSITION売却の所有者・貢献者手数料を注文別queueキーごとに、同額同一受取人でも個別に追跡する。支払ブロックの順序付きcoinbase出力、次の選択ブロックでの4ノード受理、queueの消去を確認し、売却元金・他の手数料とのoutpoint重複を拒否する。別ブロック支払と重複拒否を含むPython対象12件成功、Rust構文確認。実台帳での着金は未確認。
- 購入時も注文と受理DAAに固有のowner／contributorの行を特定し、買いの前後の4ノード照合済み市場snapshotで手数料・pool累計差を検査する。支払先・金額・coinbase出力・次blockの受理・queue消去まで追跡し、売却代金や売却手数料との出力使い回しを拒否。自動検索に該当行がない場合は正確なbuy move indexを指定する。Python対象13件成功、Rust構文確認。実取引・ビルドなし。
- 通常ROLE交代の前任期限と後継開始をclose DAA＋8と仮定し、既存193ブロックから鍵登録・前任認証後の実際の空き切替候補まで再計算。観測できた178窓の必要blue差は17〜20で最速下限14では全件不足。＋9・＋10の結果も容量採択資料に記録。VSS完了・発効DAA・採択・署名は未確定。新規計測・ビルドなし。
- 初回TB1の署名前レビューで、通常ROLE世代とその次世代の容量重複も照合する。署名対象のblue・DAA strideで全用途の窓と保持期限を移動し、前任証拠を保持した状態で後継を認証できる容量の下限を計算する。初回交代は65単位で収まるが通常交代は69必要な試験で、上限68の拒否を確認。対象Python35件成功。3世代以上の保持や公開台帳での認証・切替は未確認。
- TB1の2回目の世代交代レビューに、初回復旧世代の残存予約を含めた。初回証拠期限前なら3世代の同時割当数と全6列の必要量を照合する。初回と前任の双方に未決事件がある場合は、元期限後も保持するphase 8を別途試算し、新規割当が収まるか表示する。排他期限ちょうど・1 DAA前・割当上限2/3の境界を含むPython36件成功。公開設定・ビルド・署名に変更なし。
- TB1の検証作業量採択に向け、Ready単体と同じ最適化済みテスト実行ファイルで短時間freeze証明1件の通常検証（14,277 B、3席ML-DSA-87）を計時できるようにした。既存の正規証明fixtureを共用。対象名・分母・除外工程を容量資料に記録。Rust構文・差分確認済み。ビルドと計時は未実施で、所要時間・採択値は未確定。
- I17の未発効共通carrierで、固定集合・roster・policy・未来slotを含むfreeze、freeze block、独立seed、割当結果commitmentからScheduleIdを再計算する。producerのTX permit準備とvalidatorのTX／SLICE消費で照合し、異なる署名者組合せでも同じfreeze・seed・割当のIDを維持する。関連4 worktreeにCarrierHistory等の具体実装は見つからず、割当の正規再計算、publication、native reader接続は未完。Rust構文・差分確認のみ。

- G14 完全再実行で一致した Panel の保存 journal からも、選択中の Court 資料要求への Trace opening を生成可能にした。CLI は対象 Original block を返し、exporter は Claim・block・要求座標・Trace commitment・期限を照合する。不一致 journal は拒否。Python 対象試験4件成功。公開台帳での資料供給・Final は未確認。

- TB1 初回3署名前の通常ROLE継続審査で、同一strideの反復により過去の複数世代が証拠期限内に残る場合の、割当数と6資源列の必須保持量を算出する。最新の認証可能DAAでも不足する案を拒否。37件の対象Python試験成功（ML-DSA-87対応OpenSSL、公開署名は未取得）。

- SmolLM2の委員会登録・有償descriptor提案/開示・YES票の読戻しで、搬送ブロックの署名済み本文とPALWの状態に加え、選択子ブロックのnative受理IDを照合する。部分受理・重複IDは費用精算の成功扱いから除外。関連Python試験23件成功。実取引の提出・支出なし。

- I17のEXEC_SLICEは後続anchorのcovered-slice裁定でconsumptionを記録する。通常foldが搬送ヘッダ自身を受理anchorとして消費する経路を拒否し、cold/pruned snapshotも同じ組合せを拒否する。復元fixtureに自己消費の拒否を追加。Rust構文確認のみ、実行試験・profile有効化は未実施。

- TB1容量採択で未測のrelease多項式復元・証明照合について、4席のうち3/4公開席×3/4資格dealerの4組を同じ最適化バイナリで個別計時する入口を追加。Rust構文確認のみ。時間・容量の採択値は未確定。

- MAD2のモデル別配分照会を選択ブロック自身のDAAに固定し、同一epochの実在する行のみ表示する。行が欠けている場合にも選択epochと次の配分境界DAAを返し、SmolLM2の票受理監査で記録する。境界への到達は配分発生を保証しない。Python 14件成功、Rust構文確認、ビルドなし。

- 2026-12-03 08:12 JST、公開4ノードの選択sinkとヘッダーのPALW commitmentが一致（DAA 23,628、blue 107,471）。照会中のsink移動なし。4台ともMAD2委員会未登録、SmolLM2の有効YESなし。復旧anchor照会は4台ともunknown view。署名・送信なし。原票 claims-evidence/fleet-recovery-and-admission-20261202T231235Z.json（SHA256 f7d8d07e88ff8520e65bbeb1aba048f7a59cf2bdef284096a01c9d625429c7d4）。

- 当選限定OriginalのFinal後、決済資格の再読が新規採掘認可を要求していた箇所をFinalと同じ元契約の照合に統一。停止・廃止審査・Courtの拘束は維持。旧契約と新契約、停止・承認欠落を区別する回帰fixtureを拡張。有償登録CLIは証拠期限前に失効するMOE3見積もりを署名前に拒否する。Rust構文・差分確認のみ。公開決済・ビルドなし。
- MOE3市場購入の再試行2経路で、当選済みClaimの元予約の消費者を照合し、後日の採用YES更新と分離した。安全停止・廃止審査、公開Court、署名期限を維持。旧受付との分岐と停止時の拒否を回帰試験に追記。Rust構文・差分のみ確認、試験実行と実決済は未確認。
- 2026-12-03 08:20 JST、公開4ノードの異なるpeerで選択block 7a976802291f5c98…（DAA 23631、blue 107477）のPALW commitment・復元親root（08bf1d7e3d7443b5…）・UTXO commitment（3b522639c8b1143b…）が一致。全4台でscheduledTb1PlanIdは旧d352aa5b…、tb1-recovery-anchorはunknown view。Seat 7の正規JSONポートは26354、同ホストの26314は別プロセス。前任署名・取引送信なし。
- SmolLM2のMAD2採択監査で、承認候補のprogram disclosure、model、inventory、containerから登録参照を再計算し、選択台帳のregistrationRefと署名済み開示payloadを照合。Python対象試験23件成功。IBMで前後sink一致（DAA 23632）、登録者の承認済み2 UTXOは額・script一致、mempool消費なし。委員会未登録・YESなし。既配備RPCにはselectedBlockがなく、前後sink照合は採択証明に用いていない。支出・ビルドなし。
- SmolLM2採択監査で、台帳のkernel contractと委員会policy、署名時のReadout・世代・期限からMAD2PR02本文を再構成し、収録取引と照合。委員会の開設blockとroster markerを含む提案commitmentも再計算する。kernel・rosterを個別に変えた場合の拒否を確認し、対象Python試験23件成功。公開YES・有償Claimは未実証。
- 通常ROLE交代の既存193ブロック標本を再利用。前任期限をclose＋8 DAAとした案では、最初の交換締切をclose＋20 blueにすると、両端を観測した173窓で切替後の最短145.669秒、標本外9窓。4席のVSS完了時間は未実測。旧pruning待機の外挿を容量審査資料で履歴として明示。稼働設定・ビルド変更なし。
- 共通TB1 workerに、各席で用途別30件の異なるVSS送受信が成功した時点の経過時間と転送直前のtipを記録する処理を追加。再送は重複計上せず、計測値は合意判定に使用しない。4席の経路番号の回帰試験を追加、Rust構文・差分確認のみ。4ノード実測と公開Finalは未実施。
- 通常ROLE交代の前任workerが、世代2以降にも初回専用のローカル日程ファイルを開いており、ファイル不良で正規の後継認証を停止する問題を修正。初回は固定長の原本を確認し、以後は選択枝の前任receiptから日程を導出。初回4席に必要な公開資料を運用手順へ追記。回帰試験を追加しRust構文・差分確認済み。実署名・実行試験は未実施。
- 未発効I17で、同一世代・roundの実予約からworkとTX／SLICE用途を正規順でハッシュし、凍結宣言のcredit_setと台帳適用前に照合。RFC-0014に符号化を明記。独立計算した固定ベクトル、順序逆転、欠落・重複・用途変更のRust回帰を追加。構文・差分確認のみ。独立SCHEDULE publication・割当再計算・実readerは未完。
- 未発効I17の新規予約で元freeze block・世代・round・用途を履歴lockに残す。cold checkpoint／pruned carriageの共通復元時に、解放済み予約も含む全workと用途から同じcredit_setを再計算し、現存hold・消費行も用途まで照合。旧形式のfreeze・lockは旧読取を保全。解放後の用途変更と旧lockによる新freeze復元の拒否を回帰試験に追加。Rust構文・差分のみ確認。実restart／IBDは未実施。
- G14の完全再実行に合格した承認は署名バイトを含めて台帳markerを作るため、再準備時に同じdutyで別markerになる問題を修正。席の鍵と同じディレクトリに最初のML-DSA-87署名を上書きせず永続化し、完全再実行後にduty・席・domainを検証して使用する。再試行、異なるdutyの署名、mismatch判断との競合の回帰を追加。Rust構文・差分のみ確認。公開Claimの受理・Finalは未実証。
- TB1後継計画の署名前容量審査をnative予約条件に合わせ、受付blueが初回締切以上、受付DAAが公開開始以上、または公開期限が証拠保持期限を超える計画を拒否する。境界を含む対象Python試験38件成功。公開署名・有効化は未実施。
- TB1の署名済みReady（TB1RDY03）をCLIで送信する直前に、現在の選択tipがコミットする世代鍵・用途別roundと、次のblue scoreにおける受付窓を再照合。審査中のtip変更も送信前に検出する。Rust構文・差分のみ確認。公開Readyの収録、4席のVSS完了、Finalは未確認。
- testnet-12の4サービスで実行中の /proc/<MainPID>/exe のSHA256を直接照合し、全台 c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87。新workerのVSS完了ログ文字列は4台とも未収録。新workerの席・用途別計測に開始tip、転送成功直後のtip、開始・転送前import epochを追加し、締切との照合手順を更新。構文・差分確認のみ。実VSS完了時間は未測定。
- 公開4台のSmolLM2照会で authorityEnrolled=false・authorized=false（nowDaa 23640〜23641）。全台の選択履歴で同一block 364a3450f31eff26e3b258a8247f84b8b59c04c17cea8ca7860e339338e850cb97d8c7fc6c2bed8423628f9d31095b4bd24edaa9a78f56eaa86efbed380bef4d（DAA 23639）、palwStateRoot b9239a2f20d3760bb608e3dc2d9d20e0bfe7094741592f015856c7c16163be77c84e87407c3beb156b465309a7b4a908ce3fb5f7c9358da1277e91e1ce46bcbf を確認。初回委員会登録前のgenesis市場審査に、移行中・完了済みの重複拒否を追加。対象Python試験14件成功、Rustは構文確認のみ。資金使用なし。
- 未発効I17の新規roundで、最初に消費されたpermitの認証済みSCHEDULE seedと割当rootをfreeze行に記録。producer・merged slice・消費側が以後の割当と照合し、cold/pruned復元で全消費のScheduleIdを再計算。旧freeze形式の読み取りを維持。未公開の消費・割当差し替え・消費の欠落を検出する回帰ケース追加。Rust構文と差分確認のみ。正規publication供給・実reader・公開有効化は未完。
- 共通TB1のPANEL closeを通常CLIに接続。提供者が選択枝のslot順で全Originalの資料割当へ署名し、別の支払者が既存Mass・fee入力で搬送する。送信前に同じEXEC close・受付集合・署名・期限を再照合し、同期済みテンプレートのblue scoreが計画と一致する時だけrelay。旧packetの読取と登録済みG14 policyを維持。Rust構文・差分確認済み。ビルド・新CLI実行・公開網収録は未実施。
- 共通TB1のPANEL署名に必要な受付一覧を通常CLIの mining review-tb1-panel-intake から読めるようにした。指定sinkがcommitする親状態、EXEC close、期限と全Originalをslot順に提示。署名側も同じ読取で容量・各期限・行数を事前照合する。初回bootstrapの旧固定窓は運用文書で履歴と明記。Rust構文・差分確認のみ。
- 通常CLIに mining review-g14-claim を追加。指定sinkがcommitする親状態から、同一ClaimのOriginal・選出席・certificate・承認block・Court判定を照会する。署名や資金を必要としない。Rust構文・差分確認のみ。正規receiptによる実行は未確認。
- I17のfreeze受付で、署名slotより進んだRateClockからも最早公開時の先行期間を確保し、先行期間0でも公開carrier自身のslotへの割当を拒否する。RFC-0014と境界試験を更新。小範囲9,360組で式と可能な公開slotの全列挙が一致。Rust構文・差分確認のみ。実readerと公開証明は未接続。
- 初回TB1後継計画の署名依頼作成に任意の --preview-rpc-port を接続。出力前に同じ未署名packetをノードの選択tipで審査し、assignment・ruleset・DAA・tipを照合する。署名前の各席の再照合は維持。対象Python試験39件成功。公開計画の審査・署名・収録は未実施。
- SmolLM2の3票集約前に、費用journalの提案・開示2取引と選択枝での一回受理を照合し、登録した委員会・投票期限・提案commitment・要求anchorが一致する場合のみ手数料の準備へ進む。verify-proposalで署名前にも照会可能。対象Python試験23件成功。公開投票・資金使用なし。
- TB1容量採択用のVSS完了計測で、実転送後の選択tipのblue・DAAを当該用途の排他的期限と照合。枝の順序・import世代・完了tipを再確認した標本を区別する。構文と差分確認のみ。4席×3用途の公開実測値は未取得。
- 通常CLIのFinal準備・提出前照合で、台帳適用が拒否する既精算attemptを検出する。review-g14-claim に --final-marker を指定すると、同一Claimの台帳上の公開Final receiptを要求し、Final DAA・承認block・duty・Miner・支払先を照合できる。Rust構文と差分確認のみ。公開Final未実証。
- 公開4ノードの異なるpeerでDAA 23646・blue 107508の共通選択block f55db0b4824e24e6…を固定。PALW・UTXO commitmentと親stateRootが全台一致、前後のimport世代と選択親も一致。原票 claims-evidence/palw-fleet-final-baseline-djplzymh.json。読み取り専用のG14/Final照会は、先端伸長後も指定ブロックの選択状態・親・commitmentを再照合して同じ状態を返すよう修正。Rust構文・差分確認のみ。公開Finalのreceiptは未実証。
- 初回4鍵後の私信搬送量を既存193ヘッダーと原取引から再計算。締切blue差9/10/12で1用途あたり最短窓の平均下限は353,052/235,368/141,221 B毎選択ブロック間隔。署名前のオンライン日程審査にblueと公開開始DAAの先着判定・未観測の区別を追加。対象Python試験40件成功。実VSSの転送時間・公開容量の採択は未確定。
- 通常CLIの有償Mine／Originalで、親状態の使用済みslot検査に加えて、現在の選択tip自身の認証済みbodyも確認する。同じEXEC close・slotのOriginalがそのtipで既に正規受付検証を通る場合、次の選択ブロックのreceiptを待ち、重複推論と署名を避ける。Rust構文・差分確認のみ。実推論・公開Final未実証。
- 有償Originalの提出時にも、現在の選択tip本体に同じEXEC close・slotの受付可能なOriginalがあるかをMinerと同じ検証器で調べ、該当する場合は最初の取引送信前に停止する。closeとtipのhash・取引Merkle rootを照合。元の親状態と実Originalを使い、同slotと別slotを区別する回帰を追加。Rust構文・差分確認のみ。実送信・公開Final未実証。
- 共通PANELの一覧・提供者署名・資金付け・送信を、指定sink自身まで適用したノードの台帳readerへ接続。親状態に未反映の最終Originalも対象とし、署名済みpacketは同じ選択点の全受付行と通常の検証器で照合する。送信時はtemplateのDAA・正確なclose blueを確認。旧形式の提出packetを維持。Rust構文・差分確認のみ。実PANEL close・公開Finalは未確認。
- PANEL close送信直前に、複数親テンプレートのPALW状態rootを審査済み選択tipのcommitmentと照合する。異なるrootを拒否する回帰ケースを追加。実行確認と公開Finalは未実施。
- G14照会に --require-original を追加。同一ClaimのOriginal receiptから受付blockを特定し、ヘッダーのhashと期限を照合して受付DAAを取得する。--final-marker と併用する4台照合手順を記載。実Claimの証跡は未取得。
- 初回TB1の収録後に旧席署名を実収録時のDAA・blueで再検証し、署名済み計画と後継4鍵を台帳receiptに照合するCLIを追加。4ノードで照合し、鍵登録に使うdutyAssignmentを取得できる。実署名・収録の確認は未実施。
- 初回TB1のオンライン日程審査で、通常CLIが親状態から復旧役務を読めるまでの1選択区間を計上。復旧収録から4席目まで最短5区間。既存193ヘッダーの188窓ではblue差5〜6、DAA差2〜3、291.517〜525.095秒。VSS通信時間・実収録の証跡は別途必要。
- 初回TB1の送信前審査を同期済み実テンプレートのDAA・blueと親状態commitmentに接続。親の推定時刻だけでは見落とす期限切れ・鍵登録余裕不足・予約競合を再審査する。旧席の署名前previewも鍵登録CLIが親状態を読む1区間を計上。構文・差分確認のみ。
- 通常CLIの初回鍵登録と既存取引を考慮し、193ヘッダーで私信の時間枠を再計算。blue差9は6/161窓でworker待機44.5秒を下回り、差10は観測160窓すべてで確保（最短125.916秒）。用途別DAA先着と4席の実転送完了は未確認。容量採択資料に記録。
- 12月3日00:25 UTCに4台の稼働exeがBMR1 Hotfix digestと一致。各unitの直近24時間のVSS完了計測行は0件。Hotfixソースには計測点が存在せず、同じログの再監視では4席×3用途の実測を取得できない。unit別の件数を容量採択資料に記録。
- 後継鍵登録TB1KEY02の通常CLI送信を、同期済みテンプレートのDAA・選択親の状態rootに固定した受付検証器へ接続。新しい枝の席・鍵・期限・署名を送信前に再審査する。構文・差分確認のみ。公開4席の登録は未実証。
- I17のSCHEDULEで、自身のfreeze・乱数公開ブロックを同じpermitの搬送先または消費の受理先とする循環を、通常受付・状態適用・cold/pruned復元で拒否。4種類の復元回帰ケースを追加。構文・差分確認のみ。正規publicationとnative readerの接続・公開実証は未完了。
- SmolLM2の初回binding受理監査と釣銭原資追跡で、収録payload内の14,740 Bのbinding全体をMacの未署名候補SHA256に照合し、ML-DSA-87署名欄の長さと末尾も検査。実物の未署名openingを照合、予算・認可用Python試験23件成功。root採択は別途照会中。登録者署名・支出・台帳受理は未実施。
- 有償Originalの送信前に、同期済み実テンプレートのblue・DAAで登録時target、署名、PANEL締切・資金期限を既存検証器で再審査。tip blue＋1を実際の収録可能scoreとみなす経路を削除。Rust構文・差分確認のみ。実送信・Final未実施。
- TB1容量用のVSS完了標本で、各用途の30経路の初回成功時のtip間の祖先関係・import世代を逐次照合。途中で履歴が分岐した標本は完了時に元の枝に戻っても除外する。再送・役務処理・合意規則は従来どおり。Rust構文と差分を確認、実測は未実施。
- I17のmerged EXEC受付とstate適用に、受理側の署名slot・RateClockに基づく包含期限を統合。実blockは選択親を照合し、テンプレートは同じ枝の時計をreaderへ要求する。MOE3では市場消却の有効化後、買い注文の認証済み入金outpointを受理時にUTXO差分とMuHashの双方から除去する。差分検査のみ。実reader・正規publication・返金を含む台帳再生と公開Finalは未確認。
- MOE3 v2受賞原資の役務引落、市場成立時の準備金振替、期限後消却を実ブロック・virtualのUTXO差分とMuHashに接続。復元時は選択tipと未処理の役務・市場振替を照合し、受賞照会から各入力と残余outpointを追跡できる。BFT支払の有無・手数料・市場成立と失効を区別する試験コードを追加。差分・Rust構文確認のみ。実台帳での支払、売買、復元は未確認。
- MOE3 v2の市場初回評価を署名済み開始DAA・期限内に限定し、開始前の市場購入は既存の再評価待ちへ接続。復元では保持されている終端ヘッダーのDAAを受賞・元期限と照合する。期限当日の約定、翌日の消却とその逆の拒否を試験コードに追加。構文・差分確認のみ。過去ヘッダーがprune済みの場合はそのDAAの実照合はできない。
- TB1初回復旧の手数料署名前にも同期済み実テンプレートで証明書を審査。選択tip・DAA・blue・合意パラメータと、previewのassignment・ruleset・親状態rootを照合してから原資を署名する。前任席による認可時も署名journalの固定前に同期状態を確認する。実署名・資金使用は未実施。
- 初回TB1復旧の収録照会に --expected-transaction を追加。指定時は実ブロックのMerkle rootと唯一のlifecycle取引を検査し、資金署名時の取引ID・保存証明書に結び付ける。同じ固定blockでの4台照合手順を追記。Rust構文と差分を確認、公開網の実収録は未確認。
- SmolLM2の投票前審査とYES成立後の審査で同じ候補照合を使用する。投票前にも固定descriptor、登録参照、kernel、Readout、program開示、rosterを署名済み提案と照合するため、MAD2照会で現在の保留提案のopeningを公開。descriptorと開示の不一致ケースを追加。署名・支出・台帳受理は未実施。
- 公開testnet-12の4台（IBM、seat5、seat7、Host 95）の各loopback RPCでvirtual DAA 23,665、sink `880b0b5bc1f31b4d9fce6c649aeb924849313c1098ba098a4acdc95ce698030c7c17b070c5d744ce13c4b69ca34f2a7789d4c17854ae61d42ad7a4331f35c276`、同ヘッダーのPALW root `6d70ebb3a9bfe41c9d8b0617f0b67cc1364aefba983d82c02a8793b1393742b34b553c1d9bcd87f4063d80e0f2d974fb42102fc56b3777e14b7a8cfc6b5beb1c` とUTXO commitment `1f5f7411a9b2615c47138fd6e3af9b4ff98baa98db10601384b47f65bd01be4dde540e8f675afac85098a02300beaa455288d486e4365d096e210270a3123cea` の一致を確認。SmolLM2のmad2-admission照会は4台ともauthorityEnrolled=false。稼働版の応答にselectedBlockの値がなく、この照会自体はsinkに固定できない。7ed0a45a5の認可・予算Python回帰23件が成功。正規の委員会登録・採択・公開Finalは未実証。
- 上記と同じ選択ブロック `880b0b5b…31f35c276` に固定して、4ノードから親状態carriageの全ページを読み取った。ページごとにblock・parent・root・offset・全長を照合し、取得前後に選択枝を確認。親は `863a8ee2b56a23a4a0443e931d05387399dc8324ef381b0afe5a4038fe2607fe417546598e7e73f7e11afdc73a95a2f65110b440d4e4440dd8e862a23c4a76a1`、全1,729,235 BのSHA256は4台とも `0731e14caecef41fa783aa2733a71582528c4f91eec9cd4b1988b28dd859d550`。Hotfixの委員会受付が書くauxキー（table 212、Borsh Vecの長さ14、ASCII mad2-authority）は全バイト列で0件。carriageから除外され得るclaim-local表は144であり、当該親状態に委員会登録行が存在しないことを確認。DAA 22,760の共通認可有効化と実際の委員会登録は別工程。署名・支出なし。
- IBM の公開 testnet-12 で SmolLM2 の `moe3-market` と `mad2-admission` を連続照会。両応答の nowDaa は 23,737、前後の sink は同一（4d30612b4da0e0adf63040bf09b7e04cb3ef727a76c1cbc1b5fd6b884631f0b0a94aa324a73e0f7764f689d49e1697a07a11d75fd0d8a4b8a657789253cf6cfc）。対象市場なし、委員会未登録、有効 YES なし。応答は block 固定ではなく、container 結合の有無はこの RPC から判定できない。登録・署名・支出・配布は未実施。
- 同じ sink `4d30612b…253cf6cfc` の親 DAA 23,735 で、4台が返した carriage の全 1,729,235 B の SHA256 が `43fe8fb226b2988ee8b45010844bf69e91313ad50abaf79dc50087b4f4a8a1df` に一致。Hotfix の carriage は非空の staged_courts を Borsh で全件直列化する。SmolLM2 class の生 64 B は19箇所、TirContainer の必須キー（enum tag 11 + 同じ64 B）は0箇所。従ってこの親には別rootを含め初回結合行がなく、5取引のうち初回bindingを省略できない。ノード提供の状態を照合したもので、クライアント側で state root は再計算していない。稼働 Hotfix の install_genesis_market は旧市場がある genesis を拒否し、現行の送信手順が要求する市場移行の開始判定 palw_current_protocol_cut は同版にない。登録者の署名・支出は市場移行対応版の適用後に再照合する。
- MAD2の署名済み登録・提案・quorumの通常CLI送信で、同期ノードの実テンプレートから収録候補DAAを取得し、既存の市場移行・投票期限検査へ渡す。選択tipのヘッダーDAAで検査していたため、次ブロックで期限を超える取引を事前に検出できなかった。審査に使うcarriageは従来どおり固定ヘッダーの親状態。Rust構文・差分のみ確認。実登録・投票は未実施。
- TB1HCR01のROLE保持予約に、候補上限に応じたfreeze台帳行と後継4席の割当行を追加。署名前の継続計画審査とNodeのfreeze受付に接続。Pythonの復旧計画回帰53件が成功。公開容量・有効化境界・実署名は未確定。
- 通常交代後のROLE freeze作成に、選択枝のhandoverと前世代のfreezeから当該世代のtermsを導く経路を接続。初回のみ外部openingが必要。通常CLIの手数料署名前にもNodeと共通の候補保存枠検査を実施。Rust構文・差分確認、公開網での世代交代は未実証。
- 公開SmolLM2用の4台照合に --distribution-only を追加。実売買前に同一Finalの受賞原資、coinbase受付、POSITION購入・配分とMiner残高差分を既存の照合器で記録できる。受賞・注文検証のPython回帰33件成功。公開Final、配布の実測、実売買は未実施。
- SCHEDULE のfreeze投票・share解放・batch集約・certificate読取りで、汎用の資格情報を直接渡す経路を除去した。freeze blockの選択履歴からVSSとReadyを再構成した結果を受け取り、別block由来の結果を拒否する。Rust構文と差分を確認。公開profile用のnative carrier・RateClock readerと正規publicationの実動は未完了。
- 公開Final準備。TB1HCR01のROLE保存予約に4席の鍵登録と受理位置12,468 Bを一度だけ計上。EXECの共同Readyが両用途の履歴を再検証する段階にも正の検証作業枠を要求し、Nodeと署名前審査を統一した。容量レビュー回帰53件成功。SmolLM2の承認済み5取引について、各段階で確定する入力・手数料上限・釣銭を運用手順に記録。公開profileの採択、後継計画の実署名、MAD2認可、実FinalとPOSITION配布は未実施。
- 共同Readyの署名前審査で選択履歴の署名検証回数上界を日程から算出。各用途の4窓が50/18/18/18 blueの候補では1回の共同Ready読取で最大5,200回。容量単位の採択に使用できる値で、実行時間・全検証作業は別。Python回帰53件成功。
- SCHEDULE証明書読取時に署名anchorと受理側の選択親の双方から証明書blockを照合し、検査した2点をseedに保持。通常のEXECテンプレートと消費検証に接続し、異なるanchor・選択親への流用を拒否する試験を追加。Rust構文・差分のみ確認。実readerの結線・正規publication・公開FinalとPOSITION配布は未確認。
- Final後の原資準備は通常CLIの moe3-source-template から --output-request でtestnet-12 producerの選択親固定ファイルを直接作成できる。同期・補助金script照合後にatomic作成し、既存依頼を上書きしない。RFC-0014のExecCreditは成熟した仕事に由来し、その同じ仕事の初回報酬に対して将来のcredit消費を事前条件にしない。共通carrier有効時の包含検証と、MOE3の元EXEC予約・Final・成熟・市場決済の検証はそれぞれ必要。Rust構文と差分を確認。公開取引、配布、Rustビルドは未実施。
- TB1署名前審査に共同Readyの論理読取上界を追加。50/18/18/18 blue案は208本文、非coinbaseのMass算定サイズだけで上界26,000,000 B。coinbase・ヘッダー等を含まない。公開容量の1 MiB案は全履歴を再読する現実装に対して未裏付け。Python回帰53件合格。VPS再計測・公開profile変更なし。
- TB1HCR01初回共同Readyは判定後にreceiptとPREPAREDを保存する。この2行の最大1,680 BをEXEC予約に一度計上し、Nodeと署名前審査を統一した。実Borsh長のRust回帰を追加。Python回帰53件成功、Rust構文・差分確認。初回履歴走査の代替資料には使えない。
- TB1共同Readyの履歴再読にcoinbaseの出力・payload上限を反映。208本文の日程では取引部分のMass用サイズが計43,027,296 B以下。ヘッダー・GHOSTDAGと独立した値。Python回帰53件成功。公開設定・署名・資金使用なし。
- 管理4台で /root・/opt・/var/lib の深さ6まで（DB・target・Gitを除く）を読み取り確認。common-87-keys ディレクトリは検出されず、PATHのCLIから現行鍵準備コマンドも確認できなかった。別保管の有無は未確認。容量採択前に4席の公開資料とBondを署名依頼と同じ符号化で照合できるオフライン入口を追加。実鍵生成・署名・ビルドなし。
- IBM testnet-12 DAA 23,748、照会前後のsink 440b8852781b9414bc461f9c12e6d7b530a173ab733263f4cdc0d69152409c28fdb849972aa4a4aa121f60e380dd709c5dd72e3d835fb75932b851eda2467e34。getPalwBondDetailでgenesisの0〜7すべてactive、異なる登録operator IDを確認。現行Hotfixはtb1-common-candidates照会未対応。8件ともgenesisの所有鍵とoperator鍵が別で、従来の候補抽出は全件を除外していた。未発効のTB1HCR01で登録原本のoutpoint・所有鍵・operator IDを照合するよう初回と通常ROLEの共通入口を修正。8件の正例・別outpoint・誤IDの拒否をRust回帰に追加。構文・差分のみ確認。役務鍵、実資金余力、4席選定・署名は未確認。
- 公開testnet-12 DAA 23,749で4台の異なるP2P IDが同じsinkとgenesis Bond 8件の観測値に一致。getPalwAcceptanceReadsで全8 outpointが各93,906,321,001,040 sompiの現存UTXO。各Bondの台帳担保をカバーする。全8件に既存lockがありwithdrawalHeld=true。8件の比較はTB1資格判定のUTXO額条件までで、個別のWork gate余力・BMR1予約・対象exposure・全候補集合・後継4席の確定は別。証跡は docs/evidence/palw/testnet12-genesis-bond-backing-23749.json。
- SmolLM2の承認済み手数料原資をIBMの同期済みtestnet-12で再照合。DAA 23,750、前後のsink 6d41b495e16ffd758c9eefe52549e56c40e535deb83bc5cda4c40166bce1b9f854b6e28bc9352ad6852bb295b24d84fe63e7830db89a4dc2dbee8fd99f50db93 が一致。登録者宛の2出力は6,081,608,351 sompi（DAA 14,267）と243,264,334,061 sompi（DAA 7,742）で想定scriptと一致し、同ノードのmempool・orphan照会で競合支出なし。市場移行発効、登録者署名、送信直前の資金再照合は別。署名・送信なし。
- DAA 23,750、IBMの同期済み選択sink 6d41b495…f50db93 の前後一致で getPalwModelRegistry は bondsActive=25、bondsWithHeadroom=14。Hotfix の registry は全Bondを走査してActiveを数えるため、この時点の全TB1候補数には25という上界がある。14はready用の担保倍率を使う別の集計。後継4席を決める根拠には使わない。容量案でこの時点の全Activeを収容する場合、ROLEの候補保存の可変項は132×25=3,300 B（他の固定項は別）。8件のgenesis Bondだけを母集団とせず、署名前・収録時の実候補集合を共通判定器で確認する。
- SCHEDULEの通常TX producerが参照するpermit一覧と署名直前の再照会に、同じ選択sinkのtemplate RateClockを接続。未来・期限超過slotは署名対象から外し、時計履歴が読めない場合はview取得失敗を返す。包含時には別途、受理carrierより前のslotを要求する。境界回帰を追加しRust構文・差分確認。具体的な公開CarrierHistory reader、公開FinalとPOSITION配布は未確認。ビルド・配備なし。
- TB1署名前レビューは通常ROLEのcommitmentと突合したtermsから公開証拠の保持下限を表示する。候補上限25の例はEXEC 506,637 B、PANEL 504,885 B、ROLE 609,311 B。計1,620,833 B/割当。容量レビューのPython回帰54件成功。合意値の採択・公開署名・配備なし。
- 初回TB1共同Readyの署名前容量レビューにBorsh取引一覧の論理読取上界を追加。208本文の日程は50,373,024 B以下で、ヘッダー・GHOSTDAGを含まない。容量レビューPython回帰54件成功。公開設定は未変更。
- Nodeの共同Ready・用途別Readyで、選択親だけが必要な走査をcompact GHOSTDAGの親リンク読取に接続した。テンプレート・受理ではmergeset全体の外部形式へのコピーを省き、同じcut・blue score・祖先の検査を適用する。Rust構文と差分確認。実測・ビルド・公開有効化なし。
- 並列統合。旧4席とは別の後継候補のoperator順を :7/:0/:5/:6 として公開outpointと照合（候補JSON SHA256 6e164a2ac1346b706f76906655b2afc2714106c882ae06c0aeb1d5e19474e679、528 B符号化）。ユーザーが役務鍵の未作成を確認。候補資格と正式選定は未確定。SmolLM2の初回支出前に対象市場もYESと同じ関数で照合し、同じFinalの受賞CLIは専用補助金の選択tip本文を直接取得できる。モデル認可・予算Python回帰26件、受賞・POSITION照合33件成功。実署名・公開取引・配備は未実施。
- 後継候補の鍵はユーザー確認で未作成。既設testnet CLIの同一digestの key pubkey を用い、秘密を各運営端末に保ったまま4役務鍵と独立storage.keyを現行形式で準備する手段を追加。既存keysetへの再生成を拒否。公開テストseedでIBM CLIとOpenSSLの2,592 B公開鍵digestが一致。ローカルfixtureでcommitment・権限・上書き拒否を確認。実席への保存配置は別途確認。
- 署名済みMOE3受賞の送信時に、最初の手数料取引を送る前に3件のmarker・原資参照・実開示を再解析する。専用補助金、保存済みまたは認証済みのEXEC closeと同一ClaimのOriginalを使い、合意側と同じresolve_moe3_award_workで照合。Rust構文と差分確認。公開受賞・資金使用・Rustビルドなし。
- 分離保管の鍵登録を統合。役務端末は4鍵の所持署名、Bond所有者端末は選択枝の席・初回commitment・全署名を照合し専用journalに固定して既存TB1KEY02を認可する。CLIの分離2段階と従来の同居入口を保全。Rust構文・差分のみ確認。SmolLM2のtimed v3、job 1〜447 tokenの場合、同じClaimのFinal手数料750,000 sompi＋受賞783,750 sompi。実額は署名した入力と釣銭で照合する。公開鍵配置待ち、公開署名・資金使用・配備なし。
- ユーザー指定の4台に後継候補の役務鍵を新規作成。IBM :0、5.104 :5、Host95 :6、169.58 :7、各ホストの /root/testnet12-tb1-successor-bond-<index>/common-87-keys に保存。各席の役務・EXEC・PANEL・ROLEとstorage.keyは各0600・32 B。公開JSON4件のSHA256を各保管元と照合し、署名前の共通検査で全16公開鍵の長さ・非重複・commitmentと席順 :7/:0/:5/:6 を確認した。公開資料は docs/evidence/palw/testnet12-tb1-successor-public/。Bond所有者の署名・候補資格の最終照合・旧席3署名・有効化は別工程。秘密は各端末に保管、公開取引なし。
- 初回後継候補の署名前公開資料にgenesis、元計画ID、世代1、4席順のroster commitmentを併記。生成には既存の復旧本文と同じ符号化を使用。共同Readyの選択枝走査で必要なblue scoreをcompact headerから読み、署名前レビューには日程から求めた親リンクとscoreの読取回数上限を表示する。表示bytesはこれら2項目の論理量で、本文取得・祖先照会を別計上。容量レビュー54試験成功、Rust構文を確認。署名・ビルド・公開有効化なし。
- 共同Readyの受理・template経路は候補blockのhashでcompact blue scoreと既存の通常／保持本文を読み、全headerの再取得を省く。50/18/18/18 blueの日程で共同Ready単体の候補を64 MiB、ML-DSA-87検査8,192回として容量レビューに記録。総partition・有効化境界は未採択。
- 初回と通常ROLE交代の日程について、署名前レビューに共同Readyの論理読取上界（本文＋compact ancestry）、実予約、上界を覆うための追加bytesを表示する。各日程から独立に計算し、署名検査回数と未採択のwork単位は別欄で扱う。公開policy・署名本文は変更していない。
- SmolLM2初回bindingの登録者鍵の保管をIBMで確認。DAA 23,763の同一sinkで4ノードのBond :1公開鍵（ML-DSA-87、2,592 B）が一致し、そのaddress payloadと承認済み原資script、IBMで鍵から導出したアドレスを照合。採択済み14,740 B openingから署名messageを再計算。4台ともMAD2未登録・有償認可なし。署名・送信なし。
- DAA 23,764の同一sinkで後継候補4席のBond所有公開鍵・operator・Work gateの入力を4台で照合し、各所有者端末で同じアドレスを導出。:6はHost95で所持署名、169.58で所有者認可。運用中の鍵は64文字hex（:6は末尾LF）で従来のraw専用所有者readerでは登録不能。TB1所有者と有償CLIの入力にhex対応を追加し、役務鍵のraw形式を維持。Rust構文・差分確認。実署名・配備・ビルドなし。
- 旧4端末の既設委員会JSONの公開鍵を元TB1 planの同番号席と照合。既設ディレクトリに通常readerが要求する2種の既定ファイルがなかったため、TB1初回署名・MAD2採否票で対象席固有の既設ファイルを読めるよう修正。署名journalの位置・domainは維持。ML-DSA-87対応OpenSSLの模擬3票集約を含むPython回帰54件成功。Rust構文と差分を確認。実票・ビルド・送信なし。
- ROLEのfreeze・選出結果公開の各履歴再読を含め、初回・通常交代の6列容量表候補を更新（公開未設定）。＋236日程の3世代カレンダーで論理I/O 99 MiB、検証作業12,672、保持9 MiB。候補partitionは128 MiB／16,384単位。既存Court・送金のMass余裕も照合。Python回帰54件成功。
- ROLE段階7はReady履歴とbatchを含む105本文、対象読取25,437,082 B、ML-DSA-87最大2,604回、復元最大80セル・乗加算360回・逆元16回。初回・通常交代の署名前レビューに反映。Nodeではbatchの親だけを読み、有効な公開条件を確認してから本文を取得。Python回帰54件成功、Rust構文・差分確認。公開署名・変更配備なし。
- testnet-12のTB1HCR01段階表を設計値として採択。新規署名依頼・本文・証明書の出力を採択済みstagePolicyIdに固定。発効境界・旧席3署名・公開有効化は未確定。
- Node側にも初回復旧の採択済み容量表を実装。共通役務を有効にする設定の検査で別表を拒否する。Rust宣言の28行を採択済みJSONと照合し、署名前ツールと同じpolicy IDを再計算。Rust構文確認のみ。公開presetの境界は未設定。
- 公開4台でDAA 23,770（blue 107,758）の選択親・PALW/UTXO commitment・復元state root・旧params IDを再照合。初回後継計画が参照する旧params IDと採択容量表をtestnet-12 presetに保持し、共通役務・初回復旧の発効境界は未設定。証跡は docs/evidence/palw/testnet12-pre-recovery-fleet-23770.json。
- TB1共通役務・初回復旧の発効DAA算定方針を採択。実装統合・ビルド許可時の4台の最大virtual DAA＋512を共用。4台観測CLI、Node設定、署名依頼の出力に反映。数値固定・ビルド・公開有効化は未実施。
- TB1署名本文・依頼・証明書の出力時に、ビルド許可時の4台観測を再読し、最大virtual DAA＋512と計画の両境界・旧paramsを照合。別の境界で出力を拒否する回帰を含むPython対象59件成功。境界の具体値と署名は未確定。
- 有償Miner・G14・Court・Final・受賞CLIのEXEC close／Original入力にblock hash指定を追加。選択枝の保持本文、未保持なら同hashで認証したRPC本文を使う。Original送信時の再照合も保持済みcloseに対応。既存のファイル入力を保全。Rust構文確認のみ。
- MAD2の登録前レビューと採択後の監査で、旧市場の移行workerが次の有限ページで待つ実Claim IDを照会できるようにした。SmolLM2のYES票・市場生成・移行中・モデル別配分を同じ選択tipで別々に確認できる。承認・予算Python26件成功。Rust構文のみ確認。
- SmolLM2の署名済みMAD2提案・YES票について、レビュー後に選択枝が伸びてから収録された場合の照合を通常提出経路に合わせた。元tipから実収録親への同一枝上の連続、正確な署名済み取引、子による一回受理を検査。委員登録の親固定は維持。Python対象27件成功。
- I17のSCHEDULE準備は、freezeブロック適用後の選択状態から世代・roundの予約行を読んで全freezeを保持する。freeze署名・share公開・certificate再構成で同じ内容を照合し、同一ブロックの別予約への準備結果の流用を拒否する。Rust構文と差分のみ確認。公開profileと実reader接続は未完了。
- I17の時計選定で、Nodeの仮想先端のPMTと指定ブロックのPMTを区別した。既存の `calc_past_median_time_for_known_hash` は指定枝の候補値を与えるが、親PMTだけを全carrierの時刻にすると、同じ親で中央値が進まず、cursorがそのslotを消費済みの間は次のheartbeatも作れない場合がある。公開profileの時計規則を決める際は、同一親からの次slot生成、許容timestamp上限、分岐・IBDでの同値を一緒に検証する。TB1の＋512境界はこの時計選定に依存しない。
- testnet-12の現行プロトコル（MAD2・MOE3等）はTB1共通役務・初回復旧と同一DAAに切り替える方針を採択。Node設定検査で部分設定・異なる境界を拒否し、4台観測ツールに3項目を出力する。公開presetの具体値はビルド許可時の観測待ち。後継署名・モデル認可・公開取引は未実施。
- SmolLM2の署名前レビューにも3境界を接続。稼働Nodeとparams/schedule IDを照合したCLIの市場移行・共通役務・初回復旧のDAAが欠落、不一致、未到達なら資金使用前に停止する。TB1署名用rulesetも同じ境界を要求する。認可・予算のPython対象27件成功。実署名・台帳認可は未実施。
- 有償登録のCLIと選択枝の登録を再読するMiner・Panelの出力に、同じ登録key・難易度snapshot・33 byte target・当選候補限定policyを表示。最初のtarget確認はモデル読み込みと所有者鍵の使用前に移した。既存有償経路は厳密なTicket < 2^255。新しい公開profileの初期targetに同値を使う方針は採択照会中。Rust構文・差分確認のみ。
- 有償登録CLIとNodeのEXEC close受付でCourt契約の発効、BMR1責任の開始、署名期限・資金期限を同じ関数で判定する。Nodeが拒否する期限でCLIが役務鍵を読み、署名済み登録を作る食い違いを解消した。候補限定Panelを設定してCourt policyが欠落したprofileも設定検査で拒否する。境界の回帰ケースを追加し、Rust構文と差分を確認。公開preset・実行試験は未変更。
- SCHEDULEのVSS・Ready・freeze・release取引の読取は通常のblock本文が枝刈り済みの場合に同じhashの保持本文を参照する。どちらの本文もヘッダーhash・取引Merkle root・選択枝の受付index/取引IDを照合する。保持本文の正常／欠損回帰を追加してRust構文・差分を確認。全必要本文の保持およびpruned IBDの実動は未確認。
- 枝刈りはSCHEDULE検証に使う取引本文に加え、各ブロックのacceptance dataも削除する。現行Courtの台帳保持はOriginalとEXEC closeに限定され、SCHEDULEのVSS・Ready・releaseの受付履歴全体を復元する根拠にはできない。選択枝の状態・GHOSTDAG・受付データの読取でDB障害をpanicさせず、欠落とDBエラーを呼出側へ伝えるようにした。SCHEDULE専用の期限付き保存とpruned IBDの実証は残る。Rust構文・差分確認。
- SCHEDULEのfreeze集合がそのcarrierの適用終了時にも拘束されるよう、同じworkのfreezeと解放・取消を同一carrierに含む組合せを状態書込み前に拒否する。逆順・3種類の終了操作・別workの独立操作を対象に回帰を追加。別blockでの正規再予約と履歴読取を維持。Rust構文・差分確認、実行未検証。
- 初回復旧のオフライン本文生成でも、共通役務が初回復旧より早い旧候補を署名前に拒否する。発効DAAの前後両方向と、3境界が一致しても4台観測からずれた計画を個別に試験。旧rulesetの符号化ベクトルを維持し、新しい同時発効の照合値をRust/Pythonに追加。関連Python 59件成功。1入力1釣銭の現在の見積式では正規3署名の復旧1件554,025 sompi、4席の鍵登録が各652,062 sompi、初回5件計3,162,273 sompi。SmolLM2の承認済み5件とは別で、支払元・実署名・送信は未確定。
- DAA 23784 の同一選択親でIBMの公開RPCからTB1初回5取引の手数料候補を確認。復旧はIBM、鍵登録は各Bond所有者の1入力。所有者script・非coinbase・未使用・mempool競合なし・Bond登録なし・SmolLM2原資除外を確認した。総上限候補3,162,273 sompi、釣銭は元所有者。支出承認待ち。候補は docs/evidence/palw/testnet12-tb1-initial-fee-candidates.json。
- TB1初回5入力と総額3,162,273 sompiの手数料上限をユーザーが承認。固定した証跡から各席の未署名FUNDINGを生成する運用入口を追加し、5入力の独立・上限合計・支払script幅を照合。通常CLIは資金署名前にmempoolとorphan poolの競合も確認する。3署名、公開配備・有効化は別工程で、支出なし。
- SCHEDULEの既存割当はquantum発行経路であり、公開候補の受領readerが要求する凍結済みExecCreditの割当式は未確定。RFC-0014 §3.1に保護枠を除いたslot集合とcredit集合の独立順位付け案を記載し、PythonとNode.jsで同一の割当・rootを確認した。採択・実装・有効化は未実施。
- 承認済みTB1初回5入力を4台のローカル予約込みPALW拘束一覧とstake bond全件に照合。各台が元のDAA 23,784を選択枝に保持し、同ブロックのPALW・UTXO commitmentが一致。IBM 180、seat5 173、seat7 166、Host95 25件の各PALW一覧と指定5入力の交差は0、stake bondは各台0件。観測時の非拘束を確認、署名前に再照合する。証跡は docs/evidence/palw/testnet12-tb1-initial-fee-lock-review.json。
- SmolLM2有償登録のモデル別配分をソースで追跡。共通認可のepoch更新は当該枝で採掘認可を照合し、有効Bond割当などの適格資本の期間平均が整数で正となるモデルに行を書く。新規割当にはseasoningがある。MAD2採択だけでは行生成を保証しない。公開確認時は同一選択親で認可・割当の有効epoch・モデル行を照合し、有償登録CLIの fundingAtParent で指定額の予約可否を確認する。実台帳でのSmolLM2配分成立は未確認。
- IBMのtestnet-12、DAA 23,789でRPC照会前後のsink一致。SmolLM2はMAD2未認可・委員会未登録、モデル別配分行なし。epoch 7の配分行はbaseの1件のみ。照会した同一取引のBond :0〜:7は全件effective・pendingとも空。該当8出力の外の割当は未調査。証跡 docs/evidence/palw/testnet12-smol-capital-23789.json。
- 資本割当の受理はActive Bond、登録済みclass、割当総額、増加sequenceを検査し、MAD2採択前でも準備可能。epoch 7内で受理された新規割当は720 DAA・seasoning 1の条件でepoch 9（DAA 24,880）から反映可能。公開用候補のcapital-assignment照会に保留割当の反映epoch・DAAを追加し、foldと同じ待機式を使用。未設定・保留・反映後の回帰を追加。Rust構文と差分のみ確認。割当の所有者署名と独立手数料原資は別途必要で、取引は未作成。
- DAA 23,790のIBM同一選択先端で8 Bondともproducer floor不足0、SmolLM2受付理由はTIR_CLASS_CONTAINER_UNBOUND。epoch 7観測の他モデル総weight固定・SmolLM2初回7期平均・未予約なら、20,165,333,013 sompiの資本割当で反映epochの2番目のDAAに1ブロック相当の枠。1 sompi少ない場合も独立計算して境界を確認。将来の報酬枠・実登録の保証ではなく、Bond・手数料原資は未指定。証跡 docs/evidence/palw/testnet12-smol-assignment-sizing-23790.json。
- SmolLM2結合・MAD2手数料の署名前照合で、登録者Bondを含む署名ノードのPALW拘束一覧も調べ、指定入力または釣銭が拘束中なら拒否する。DAA 23,791に4ノードで承認済み2入力と各拘束一覧の交差が空。Python対象28件成功。署名・支出なし。証跡 docs/evidence/palw/testnet12-smol-funding-locks-23791.json。
- 通常CLIに bond assign-capital を追加。指定Bondの初回割当（sequence 1）を対象に、同じtipで登録クラス・Active Bond・未割当・担保内金額・登録者公開鍵を確認してML-DSA-87署名済みobjectを新規ファイルへ出力する。手数料入力と上限を指定する既存のlifecycle送信経路で使用可能。既存割当の置換・自動送信なし。RPCのtip・Active表示に回帰表明を追加。Rust構文と差分のみ確認。
- SmolLM2初回資本割当の独立候補は登録者Bond :1、割当20,165,333,013 sompi、sequence 1。承認済みの両5取引の固定入力を除外し、4ノードで非coinbase・同額同script・PALW拘束なし・stake登録なし・mempool/orphan競合なしの22件から最小額を選定。1入力1釣銭・payload 4,786 Bの上限候補287,337 sompi。指定入力、元所有者釣銭、4台の観測は docs/evidence/palw/testnet12-smol-assignment-funding-23792.json。採択待ち、署名・支出なし。
- SCHEDULEのVSS・Ready走査で、native受付履歴がindex 0の1件のみのgroupは、既存のbody検証規則上coinbaseのみと確定する。件数を走査予算に算入した後、当該bodyの保存・読出しを不要にした。他の取引を含むgroupは従来どおりbodyと受付座標を照合。枝刈り済みcoinbaseのみの成功と通常取引本文欠損の拒否を対象に回帰追加、Rust構文・差分確認のみ。受付履歴自体の保存とpruned IBDの実証は残る。
- TB1のNode側close検証はcoinbase markerを通常・保持済み本文の双方から役務側と同じnative codecで読む。ヘッダー、本文、受付、GHOSTDAG、祖先照会で行欠落とDB障害を区別し、破損を枝刈り扱いする経路を除去。欠落・不整合の回帰ケースを追加。Rust構文・差分確認のみ。SCHEDULE受付履歴の期限付き保存・IBDは引き続き未実証。
- TB1のテンプレートと検証で、通常DB・本文キャッシュに行がなければ、処理中の枝の状態に保持したQF1資料から本文を復元する。復元側は指定block hash・ヘッダー・取引Merkle rootを検査し、EXEC close・Ready・coinbase markerで同じ本文を使う。旧bootstrapは枝状態を渡さない。破損時は停止。Rust構文・差分確認のみ。復元可能な対象はQF1が実際に保持した本文であり、SCHEDULE受付履歴全体の保持は別途必要。
- QF1本文を2件で共有し、1件の保持終了後にcarriageへ直列化し、native preflight・期待state rootを指定したcold復元・本文全bytes照合を行う回帰ケースを追加。最後の保持終了で削除する差分を巻き戻し、元rootと本文を復元してから再適用する。Rust構文・差分確認のみ。実行試験、公開網のrestart・IBDは未実施。
- TB1初回後継計画の署名前previewに --preview-pay-address を追加。同期済みtemplateのDAA・blueをNodeへ渡し、同じtip・時計・親PALW commitmentについて計画が受付可能か照合する。将来期限の見積りだけを行う従来モードも維持。IBMの現行ノードでtemplate取得成功（DAA 23,796、blue 107,810）。公開後継計画の受付判定・署名は未実施。対象Python 55件成功。
- 旧席のcommon-authorizeでも鍵を開く前に同期済みのローカルtemplateを取得し、選択親・親commitment・実blue score・計画本文をNodeのpreviewと照合。発効済みで計画の受付開始前ならDAAだけを有効開始まで進めた見込み確認を許し、支払時は実時計で再検査する。登録済み旧席公開鍵からtemplate宛先を導出。署名・支払が同じ応答検査を使用。Rust構文・差分確認、関連するオフラインPython 55件成功。Rust回帰ケースは実行前。公開署名・支払なし。
- TB1初回復旧の旧席署名と資金署名前に、ローカルNodeのconsensus schedule IDも照合する。指定5入力の未署名Fundingを5064a2f35の証跡と照合し、入力・額・承認DAA・個別上限と総額の一致を確認。公開署名・送信なし。
- 初回資本割当CLIは予算開始とモデル別配分開始が異なる場合、配分epochを確認してから所有者署名へ進む。配分未設定・開始直前・epoch 0のRPC表示を既存回帰に追加。手数料搬送は既存の明示outpoint・合計上限・tip照合を利用する。Rust構文と差分を確認。資本割当署名・支出なし。
- モデル別配分RPCは、候補DAAが新epochに入り選択親がまだ旧epochの場合、旧weightから新枠を外挿していた。切替前の残枠0と、切替後に集計待ちの未確定値（null、allocationRollPending）を区別し、既存の台帳受付規則に合わせた。Rust境界ケースを追加、構文・差分のみ確認。
- SCHEDULEのVSS・Ready走査でnative受付索引が枝刈り済みでも、選択親本文のcoinbase 1件で受理ヘッダーのaccepted ID rootを再現できれば、役務取引がない区間を通過する。通常の台帳検査と同じroot関数を共有し、走査枠は1件消費。他取引を含む区間、本文欠落、DB障害は通過しない。境界回帰を追加しRust構文・差分を確認。実pruned IBD、通常取引を含む受付履歴の復元は未確認。
- SCHEDULEのVSS・Ready走査で、受付索引欠落時に単一親・全件受理の区間も復元可能にした。保持本文、全tx ID、受理ヘッダーの完全なaccepted ID rootを照合してから本文順に役務取引を読む。走査残枠とMerkle作業領域を先に検査する。部分受理・複数親から役務の受付順序は推定しない。順序・部分受理・複数親の回帰を追加。Rust構文と差分のみ確認。一般の受付索引保持と実pruned IBDは未完了。
- SCHEDULEのfreeze証明とrelease batchの読取りにも、枝刈り済み受付の選択親本文照合を接続。受理ヘッダーが裏付ける範囲で、指定搬送block・一意の取引ID・funded lifecycleを検査する。本文にあるだけの部分受理、異なる搬送block、coinbaseでは公開扱いしない。該当ケースを既存回帰に追加。Rust構文・差分のみ確認。複数親・部分受理の一般復元、実pruned IBDは未完了。
- SCHEDULEの一般履歴を調査。with_accepted_archive_v2 は枝刈り対象と同じAcceptanceData DBキーを参照するため、独立した復元元にはならない。RFC-0014 §3に復元可能な2条件とarchival・pruned照合対象を記録。通常起動でwith_exec_carrier_readerを呼ぶ箇所とCarrierHistory具体実装も未確認。初回有償ClaimのFinalと、受賞後のExecCredit割当に必要なこの実装を区別する。
- DAA 23,804の公開4ノードで各照会の前後のsinkと同一ヘッダーのPALW state rootが一致。SmolLM2はMAD2委員会未登録・未認可、モデル別配分行なし、登録者Bond :1は割当なし。epoch 7の総weight 154,618,351,126,956は割当候補の算出時と一致。Host169の公開JSON RPCは26354で、同居の26314は別プロセス。署名・送信なし。証跡 docs/evidence/palw/testnet12-smol-allocation-review-23804.json。
- IBMの公開testnet-12 DAA 23,806で前後同一sinkのもと既知のexecutor Bond :0〜:7を照会。8件とも打切りなし。旧reserveに影響し得る非終端Attemptは :5 のbase classに21件（receipt_licensed 15、panel_bound 3、provisional 3）、SmolLM2は0件。移行workerは該当モデルの元債務を待機する。委員会登録後の認可事前確認はgenesis市場の移行中状態も受理するため、これら21件の終端をSmolLM2の認可前提にしない。全Bond横断調査ではない。証跡 docs/evidence/palw/testnet12-market-claim-review-23806.json。
- 公開Final証跡の読取りで、元のEXEC closeのDAAに対する当選候補限定policy・難易度snapshot・257-bit targetを署名済み登録と照合する。snapshotとclose DAAを証跡に保存し、4ノード収集側は保存済みcloseヘッダーのDAAと照合後にTicketを再計算する。境界を取り違えた証跡を拒否するケースを含むPython 2試験成功、Rustは構文確認のみ。初期targetの新規採択・有効化・ビルドは行っていない。
- SmolLM2の報酬配分・売買の証跡収集時に、認可準備と同じSHA256固定の候補定義を読み、Finalの元登録に由来するclass・descriptor・inventory・tokenizerの全件一致を要求。各識別子を個別に取り違えたケースを含むPOSITION 15件と認可19件のオフラインPython試験成功。Rustは構文のみ。候補の固定は台帳認可を代替しない。
- 有償EXEC登録CLIが親のDAAでtarget・資金・Court条件を固定していた。オンラインでは同期済みtemplateのDAAで評価し、そのblue scoreがEXEC closeと一致することをNode受付と同じ条件で署名前に確認する。早過ぎる・遅過ぎるblue、公開DAA到達、無効期限の境界ケースを追加。Rust構文と差分を確認。ビルド・Rust試験・公開署名は未実施。
- 署名済みEXEC closeの提出直前にも同期templateのblue・DAAを取得し、Nodeと同じclose位置を照合。Panel支払指示の有効期限も同じDAAで確認する。TB1共通Readyのオンライン資金署名・提出ではtemplateのblueでVSS受付窓を判定し、DAG上でblueが複数進む場合にも対応。Rust構文・差分確認のみ。公開取引・Rust試験は未実施。
- 通常heartbeat minerは空のextra dataでtemplateを取得し、EXEC closeを完全検証してから選択親に結合したfreezeをcoinbaseに格納する。templateとNode受付で、blue・公開DAA・round期限に対する同じ位置検査を準備履歴復元前に実施。Nodeはcoinbaseのfreeze不一致も履歴読取り前に棄却する。Rust構文・差分確認のみ。公開網の同梱・受理は未実証。
- 有償EXEC登録のcloseとprogramは同一ブロックが必要だが、CLIの通常送信は取引単位。testnet-12の既存heartbeatパケット読取りを拡張し、register-paid-hex64の出力を直接指定してclose・program・最大3件のPanel支払指示を一括掲載できるようにした。選択親・元署名bytes・異なる費用入力・Mass・Nodeが生成したfreezeを照合する。専用の回帰ケースを追加。Rust構文・差分確認のみ。公開採掘・実行試験は未実施。
- 通常heartbeatのローカル掲載経路を当選Originalにも接続。CLIが保存した3取引（資料供給ありは4取引）から署名済み登録期限とClaim IDを取得し、四RootのTicket・固定target・所有者署名を照合。選択親に対する完全なNode受付検査とcoinbaseのClaim markerを経て、全取引が一致した候補だけを採掘する。Rust構文・差分確認のみ。実LLMの当選、公開Original受付とFinalは未実証。
- G14の完全再実行で一致した場合に限り、CLIの保存パケットにClaim・duty期限・承認markerを含める。通常heartbeatは1席の承認とClaim参照を同時収録し、Nodeが選択枝のdutyと署名から生成したmarkerを確認する。通常RPC送信でも新形式の期限・markerを照合し、旧形式は既存検査を維持。形状・Claim取り違えの回帰ケースを追加。Rust構文・差分のみ確認。公開G14・Finalは未実証。
- 公開Court終端後のFinal要求・元Claim参照・work disclosureの3取引を通常heartbeatに同時収録する経路を追加。CLIは選択枝の審査結果からFinal markerと元EXEC予約の失効DAAを保存し、RPC再提出時にも両方を再照合。minerは全3取引とNodeが生成したmarkerを照合する。欠落・別Claim・空disclosureの回帰ケースを追加し、Rust構文・差分を確認。公開Final・決済は未実証。
- MOE3受賞のCLI準備・署名と送信前検査で、原資blockのDAAに加え同期templateの決済DAAでも同じOriginalの予約・Court・未消費条件を確認。原資の支払scriptは原資blockに適用された契約で照合し、子で予約が失効する場合は送信前に止める。オフラインでは原資DAAを下限とする。Rust構文と差分のみ確認。実決済・資金使用なし。
- SmolLM2の承認済み手数料入力を確認する際、各outpointをgetStakeBondでも照会する。stake行あり・応答形式不明を拒否するオフライン試験を含む関連Python 28件成功。IBMの公開testnet-12 DAA 23,815で照会前後のsink一致。元入力2件は額・所有者script一致、mempool/orphan競合なし、PALW拘束一覧に該当なし、stake RPCのavailableはいずれもfalse。観測はIBM 1台。署名・支出なし。証跡 docs/evidence/palw/testnet12-smol-admission-inputs-23815.json。
- 新規有償登録の初回難易度を採択できるよう、testnet-12 genesis・Ticketの整数順・厳密比較・33 byte targetを docs/evidence/palw/testnet12-initial-ticket-difficulty-candidate.json に固定。提案するsnapshot IDはファイル全bytes（末尾LFを含む）のSHA3-512、743d8c130582c901da91b9ce0bccf5542c626b7232dde7287b748bb7b0fa12933df70b0623181a26eae6b41502db0823d3c0a0330441112a9bb0d5ccb576fa93。PythonとNode.jsで一致。RFC-0004 §4の式にD=2を代入した2^255と、直前・一致・直後の判定を照合。ユーザー採択待ち。公開設定・発効DAAは未設定。
- I17の選択枝readerで、搬送枠を報酬検査へ渡す前にnetwork・世代・RateClock・容量を台帳適用と同じ関数で検査。templateでも将来・期限切れの受付slotを拒否する。native履歴の具体readerと公開有効化は未接続。
- RFC-0014 §3.1候補のslot集合commitment、work・slot順位、割当rootの計算を実装。101→TX、105→SLICEの例とrootをPythonで独立再計算。Rustの構文確認のみ。割当policyは採択待ちで、公開readerへの接続・公開設定は未実施。
- SmolLM2の正規YESを照合した同一選択tipで、登録者Bondの初回資本割当のclass・金額・sequence、保留／反映、実epochのモデル別配分を照会する verify-assignment を追加。異なる枝・epoch・割当の拒否を含むPython関連29件成功。公開網の割当・署名・支出は未実施。
- testnet-12 DAA 23,820で初回復旧・4鍵登録の承認済み5入力を4ノードで照会。各照会前後のsink、4台のsinkとヘッダーPALW state rootが一致。5入力とも所有者script・額・確認DAA・非coinbaseが一致し、mempool/orphan競合・PALW拘束・stake登録は観測されず。使用時は再照合する。署名・送信なし。証跡 docs/evidence/palw/testnet12-tb1-initial-inputs-23820.json。
- 初回TB1の公開certificate組立は、4席から届いても全署名を検証し、元席番号順に3席だけを収録する。Mass事前審査も実収録3署名に合わせ、承認済み復旧手数料上限554,025 sompiを超える4署名形式の生成を回避。試験専用ML-DSA-87鍵による4席・不正な第4票の拒否を含むPython 55件成功。実席署名・公開送信なし。
- 初回TB1復旧のノード設定検査と署名対象ruleset生成で、既配備params IDと採択済み段階表をともに照合する。旧params IDを取り違えた候補が別の署名対象を生成できた箇所を修正。固定値をDAA 23,770の4台の証跡・署名前の運用検査と照合。関連Python 60件成功。Rustは構文・差分確認のみ。発効DAA・署名・配備は未実施。
- 公開Finalの4台照合で、元EXEC closeとG14 dutyの証明書に一致するEXEC・PANEL公開を同じFinal状態から取得。両certificateとPANEL closeの選択枝ヘッダーを保存し、EXEC closeからFinalの子まで8段階のblue score順を検査する。公開順逆転を含むオフラインPython対象2試験成功。Rust回帰を追加し構文のみ確認。公開Finalは未観測。
- 当選Original受付でexecutor・producerのG14除外IDをその登録契約に基づき保存。PANEL抽選で当選Originalの除外行またはproducer IDが欠けると旧候補集合に戻れた分岐を閉じた。既存の旧契約の候補と重みを維持。両ID欠落・片方欠落・適格席のみの選出候補・旧履歴のRust回帰を追加。Rust構文と差分のみ確認、公開抽選・ビルドは未実施。
- G14承認CLIが元duty期限だけを見てCourt hard期限後にも完全再実行・署名し得たため、選択台帳のhard終端（当日を含む）と元期限の早い方を再実行前・送信前に適用した。旧packetも実送信時に同じ終端を照合する。資料要求workerとG14不一致noticeも初回／継続の申立期限に合わせた。Rust構文と差分を確認。ビルド・公開実行は未実施。
- 初回SmolLM2のCourt予約下限を固定済みdescriptorのbase・frame双方のBLAKE2b commitmentを確認して算出。現行check_evidence_stockはinventoryの1,330,311葉 × PARAM_FRAGMENT_BYTES 34,820 Bだけで46,321,429,020 Bを課す。最短jobを1 token、max_position_tilesを楽観下限1とすると、4木の件数97/2/64/99、98位置のtileと4木のopeningがさらに1,613,712 B、合計46,323,042,732 B以上。実際のtile数・仕事資料・2つのsource blockは別途必要。これはこのモデルの現行検査式による論理量で、採択値や物理ディスク量ではない。TB1保持9 MiBをCourt上限に流用できない。公開Court profileの検査に、少なくともOriginal本体・2つのsource枠・証拠枠が1件収まる条件を追加し、登録時と同じchecked算術を使用。境界・overflowのRust試験を追加し構文のみ確認。未採択・公開設定なし。
- Courtのパラメータ断片予約を、各葉の最大搬送量の積から、登録programの全テンソル実体長・各葉の4 B索引・各Merkle経路の64 B siblingの総和へ訂正。全葉を異なる提出者が提出しても各葉1回分を予約する。SmolLM2の1,330,311葉では索引と経路が1,771,037,084 Bで、テンソル本文と他のCourt資料は別に加算する。0〜256葉で総経路数を葉ごとの独立計算と照合。実openingとのRust回帰を追加（未実行）。公開値・署名・支出の変更なし。
- SmolLM2の登録program BLAKE2b・tokenizer IDに一致するPALWTIR1のheaderを読み、重複のない1,332 tensor instanceの長さを合計した。採択済みrootのPALWART3 pack記録（index SHA256を再照合）のweights.bytesと一致し、inventory root・葉数も登録資料と一致。Courtの全parameter断片1件分は本文1,866,642,528 B＋索引5,321,244 B＋27,589,310 sibling × 64 B＝3,637,679,612 B（3.388 GiB）。最短jobかつ1 tile/位置という既出の下限でも他openingを含む証拠枠は3,639,293,324 B以上。実際のposition tile、Original・source枠、既存の義務は別に確保する。公開profileへの値の設定は未実施。
- 登録SmolLM2の最短job（98位置）でCourtのtile数を確定。roundtrip PALWTIR1のprogram BLAKE2bが登録descriptorと一致することを確認し、Borshのblock・commit・shape・scheduleを末尾まで読み取った。DecisionLogits::for_nodeと同じく各commitを64 lane単位で切り上げ、各位置0〜97でpre 32＋layer 832×24＋post 800＝20,800 tile。max_position_tilesをこの最小適合値にした場合、check_evidence_stockの現行式は98×20,800×(4,170＋15×64)と4木・全parameter断片の合計14,095,876,664 B（13.128 GiB）を要求する。証拠枠のみであり、Original・source枠・既存義務・時計条件は別。台帳設定・ビルド・署名は未実施。
- SmolLM2では証拠枠を13.128 GiBに増やすだけで受付可能にならない。登録programの最短jobを独立にデコードし、check_evidence_stockが時計検査より先に呼ぶhex64_history_bounds::checkのopening漸化式を照合。attn+mlpのcommit node 25（Clamp、入力node 24、出力2048 lane）は1 laneの上界12,289 openingで、MAX_TILES=512を超える。これは静的拒否条件であり、実際に12,289個の異なるtileが必要という測定ではない。実readerは(position,tile)を重複排除する。既存codec内に収まるかは、value依存の選択肢も含む一意座標数・parameter piece・元素数・termsの上界を検証する必要がある。別に現行時計式は最短jobで2,038,662資料座標×要求応答2回、data最低4,077,324 DAA（daa_per_service_unit=1）を要求する。どちらもTB1の公開待機とは別。公開時計・stockの採択前にこの二条件を解決する。ビルド・台帳実行なし。
- Courtの1反証に必要なopeningの受付上界を実readerのキーに合わせた。同一位置では「現在のtoken＋直前occurrenceのcarry tile＋当該blockで対象nodeより前のcommit tile」の全座標数でも上限を取る。履歴KV・前位置のstate writerの参照は別に加算し、この上限を適用しない。登録SmolLM2のattn+mlp node 25では現在位置の上界が12,289から33になり、512件枠でのこの過大評価を解消。モデル全体の受理・時計・parameter pieceは未確認。履歴込み512/513境界のRust試験を追加し、構文と差分を確認。ビルド・公開有効化なし。
- Courtのparameter断片数を各param instanceのinventory葉数で制限し、rank-2 MatMulの直接左辺では各出力laneが読む1行内の断片数を使用。右辺の列読みにはこの短縮を適用しない。登録済みSmolLM2最短jobのprogramを独立にデコードして3 blockの全17 commit nodeを照合。node 42の断片上界は2,083から6（6個の別param各1葉）になった。現在の数値検査で拒否される定義は9から2に減り、残りはlayer node 159（elements・terms・履歴opening）と265（opening上界833、上限512）。公開clockの受付判定は別途未解決。Rust構文・差分を確認。ビルド・台帳検証は未実施。
- Courtの同一位置のopening上界が512を超える場合、対象laneの演算から全入力を逆にたどり、実際に到達できるcommit出力・carry・tokenだけを重複排除して数える。登録SmolLM2のlayer node 265ではnode 246の128 tile＋node 178の32 tile＝160。既出の833件による拒否を解消。node 159は現在位置で96 tileだが履歴参照と演算量の上限は引き続き超過する。重複分岐・commit境界・tokenを含むRust回帰を追加し構文と差分を確認（Rust試験は未実行）。公開受付・期限は未変更。
- 登録program（BLAKE2b 0352ec7c…）のlayer node 159を1出力laneから独立に逆展開した。H=98で同一headのQ109が1 tile、K124・V76が各98 tile、合計197入力＋対象1。scoreのnode 132は98×64項、138・144・153が各98項、計6,566 terms。Gather 134/155のdataはconstで、index値は履歴座標を変えない。memoと同じ(node, element)単位で数えると20,366演算要素。H=1/2/64/97/98の各lane 0/63/64/2047を座標展開で照合し、それぞれの値は207H+80要素、67H項、2H+1入力tileと一致。Rust実評価・全programの一般的受付判定ではない。現行の静的受付拒否は残るため、重複を扱う一般的な上界を、登録時の計算費用も制限して実装する必要がある。既存parameter_coverは旧step binding／dissection leafを要求し、この入口では直接利用できない。
- Court静的検査の演算量に、Demandの(node,element) memoに対応する一般上界を追加。共有入力への要求を逆順で合算し、各nodeの異なる要素数までに抑える。commit済み入力で停止し、別contextに移るFixed stateは従来の上界を使用する。SmolLM2のH=98・node 159の式を独立計算し、867,844,693要素／124,234,110項から633,143要素／207,074項に縮小した。まだ1 head内に固定される軸を区別しないため、各131,072の上限を超え、受付拒否は継続。共有入力とstate境界のRust回帰を追加、構文・差分確認のみ。
- 単一laneの需要で固定された軸に由来IDを付け、broadcast・transpose・縮約・MatMulのbatch軸等で同じ座標が保存される範囲だけ演算量の上界を絞った。複数入力経路で由来が異なれば固定を解除し、履歴長を表す可変軸から固定幅を差し引かない。登録SmolLM2を独立にデコードして同じ軸規則を適用すると、H=98のnode 159で20,366要素・6,566項となり、前回の座標展開と一致。両演算量は各131,072の範囲内。履歴tileの受付検査はなお拒否し、Court期限も未解決。軸の回帰試験を追加（未実行）、Rust構文・差分を確認。
- Courtの履歴tile上界を修正。HistAppendの[H,row]を[H,groups,width]へreshapeし、同じgroupが固定され、幅が64 lane単位で整列する場合に、各過去行で参照可能なwriter tileを数える。別経路の参照は加算し、不整列・group未固定は従来の読取回数を上界とする。登録SmolLM2最短jobのnode 159で、H=98のK・Vは各97履歴tile、現位置上界96と合わせて290入力tile（上限512）。独立した座標展開の197入力tileもこの範囲に入る。登録programの静的な数値上は最後のnode 159も収まる。Rust受付実行、Court期限、署名、有償認可は別途未確認。整列・未固定・H=1等のRust回帰を追加し、構文・差分を確認。
- Court監視workerのTrace探索を追跡。外側の位置recordは順に読み、初めて異なる位置で兄弟hashから最初の異なるtileへ降下する。資料待ちのたび同じ探索を再開しても、照合済みのローカルtileとMerkle経路を1位置・深さ＋1件まで再利用するよう修正（SmolLM2の20,800 tileなら最大16件）。選択枝の公開資料・要求状態は毎回読み直す。別位置・競合枝での上限・取得失敗のRust回帰を追加（未実行）。これで同じ先頭からのLLM再実行の繰り返しを削減する。全要求者の保存義務と単独反証者の期限を区別しており、公開時計の値は未変更。Rust構文・差分のみ確認。
- SmolLM2最短jobで、同一選択枝・1人の監視者が最初の反証までに要求する異なるopeningの保守的上界を算定。外側4木262、Readout対応tile最大64、選択tokenと期待tokenのlogits最大4、初回の異なる位置のMerkle降下16、局所証拠の入力＋出力513、計859。20,800葉の各不一致位置で降下回数が16以下であることを独立確認。応答ごとの再送、他者の合法な要求・処理枠、包含遅延、既存資料義務を含む期限保証ではないため、これを根拠に4,077,324 DAAを置換しない。監視workerは同じtip上で認証済みHistoryWorkのattempt、Ticket、四Rootをtile照合で再利用し、tileごとのOriginal本体の再読込を除去した。公開openingの両経路認証と監視結果返却時のsink・import epoch確認を維持。Rust構文・差分を確認、ビルド・公開実行なし。
- 同一DAAで複数Claimの資料要求が競合すると供給者に帰責できるmarkerは1件だけだが、応答workerは座標hash順の先頭64行だけを走査していた。選択枝の既存の予約索引から候補DAAの対象を1件取得し、期限内・未応答・元Claim一致を確認してworkerが最初に試すよう変更。固定支払元・提出資料の検査を維持し、対象外・供給不能なら通常の走査を続ける。ページ内重複を除き、同じtipでもvirtual DAAが変われば再照会する。合意上の予約・既存の期限は変更なし。Rust構文・差分を確認、実供給・ビルド未実施。

### 当選候補限定Courtの公開設定候補（SmolLM2最短job、未採択）

| 設定対象 | 推奨する扱いと適用範囲 |
|---|---|
| 資料取得 | 単独監視者の初回反証まで最大859座標。全要求者に認める座標は2,038,662。現行の予約式は data ≥ 4,077,324 × daa_per_service_unit。署名済み供給者に帰責する場合、正の包含遅延より間隔が長いため最小間隔2でも8,154,648 DAA。公開設定は保留し、全Claimで競合した際にどの要求が期限内に搬送できるか確定する。 |
| 資料保持 | 最短job・1位置20,800 tileの証拠枠下限は14,095,476,628 B。旧式14,095,876,664 Bから、親Traceの応答前予約と応答後に可能な全子tile予約の重複400,036 Bを除いた。Original・参照元2枠・既存義務は別途確保する。TB1の9 MiBは別枠。誤ったTraceの反証にも使うため、正常時のtile数で署名済み上限を切り下げない。 |
| 期限・料金 | 初回申立後に取得・再実行・提出・裁定・包含を収容し、保持・責任を裁定期限以上かつ資金期限以内に収める。正の包含遅延、保護Mass、搬送料、供給者の署名済み支払条件が揃うまで公開profileを無効に保つ。 |
| 分割搬送の接続 | 直接反証を分割するとき、最初の有償openingを準備する段階で、同じClaim・索引に既に保持したパラメータ断片を本文まで比較する。一致した断片は再送不要、不一致は支出前に拒否する。未登録・一致・不一致の回帰ケースを追加。実行前。 |

- Court資料要求の見積りと受付が搬送候補のDAAで同じバッチ期限を使うよう統一した。workerは設定内の座標を最大16件ずつ見積もり、先行要求の応答待ち中も別の座標群を要求できる。期限・Mass・支払・既存予約は各搬送で照合する。全落選・混合・全当選の予約付替えと期限後の二重解放、Trace親子の予約ピーク、バッチ境界・重複・枝変更の回帰ケースを追加した。Rust構文・差分確認のみ、実行前。全Claimが競合する際の期限保証と公開設定は未確定。
- Court資料要求は、同じ親を必要とする座標と既要求を除いた後、同一枝上で最大16座標を一度照合し、期限・保持枠に収まる最長の先頭部分を見積もる。供給契約がある場合、台帳writerと同じ開始DAA式で先約を照合し、先に競合しない座標を送れる場合はその範囲を選ぶ。先頭から競合しても第三者供給は可能であり、供給者への帰責は実際の包含機会を要する。監視者側の半数ずつの再照会を除去。全Claim走査中の一時的なOriginal本文欠落は他Claimを妨げず再照会する。予約競合と本文回復の回帰ケースを追加、構文・差分確認のみ。
- 有償Challengeの通常CLIで relation=tir_lane は witness に完全なPALWHCW1、relation=exec_input は disclosure にEXEC入力反証を指定する。Nodeと同じ判定で直接提出、または最初の不足opening／パラメータ断片と元Claim参照を準備する。分割時は各段階の台帳受理後に同じwitnessで再準備し、finalFilingがtrueの段階で裁定用の反証になる。オンライン署名前・公開Court反証の再送前に候補DAAと選択枝の初回／継続期限を照合。workerも分割搬送・応答期限をvirtual DAAで判断し、同じtipでDAAだけ更新されれば公開要求を再走査する。旧走査journalの読取と部分走査の進捗を保持。大きなwitness入力・誤った形式・時計更新と再開の回帰ソースを追加。Rust構文・差分確認のみ、実送信・裁定未実証。
- 分割反証の署名済み2取引を送信する直前に、元のClaim・Original・時計と現在の選択枝を突合する。パラメータ断片はNodeの包含処理と同じdescriptor・inventory path・重複・残容量の検査を使用する。第三者が持ち込むopening（0x83）はブロック受付と同じwire解釈・四Root／tile照合・応答予約の付替えを使用する。枝または候補DAAが検査中に変化した場合は送信前に再確認を求める。通常要求との識別、単一座標・別Claim・受付期限の回帰ケースを追加。資金とmarkerは従来どおりNodeで包含時に検査する。Rust構文・差分確認のみ。
- Courtの登録時再実行見積りで、history軸を持つ出力は各位置の実行範囲 min(position+1, window) を合計する。98位置・window≧98なら1本のhistory軸は9,604から4,851軸単位へ訂正。固定軸、複数history軸の残り、各laneの最大演算費用、全提出者の搬送・保持枠は維持する。単独監視者の859座標を登録時の再実行回数の上限には使用しない。局所反証workerは不足した最初の入力座標を記憶し、同一Claim・Original・import世代の同じ選択枝で資料が届くまでは、モデルを開き直さず現在の台帳で要求を再見積りする。別枝・再import・資料到着後は通常の検証に戻る。history窓飽和・複数軸・overflow・枝変更の回帰ソースを追加。Rust構文と差分を確認、実行前。
- 新規の署名済みCourt時計を持つ全登録slotについて、EXEC公開前に裁定期限の取り得る区間と共通の同時処理枠を予約する。CLIとNodeは署名条件から同じ区間を求め、旧Court・他slot・受理済みOriginalを含む最混雑区間の余裕を確認する。DAAの全数走査は行わず、実在する義務の区間端で集計する。当選時に同じ予約を実期限とClaimへ一回だけ付け替え、未提出分の資料枠は元の資金期限後に解放する。旧形式の未割当stockは元の受付条件で処理する。復元時の所有行・正の資料量・期限の関係、全当選／全落選／混在、満杯の中間区間、再送、差分の再適用・巻き戻しの回帰ソースを追加。ソースと差分の静的確認のみ。複数Claim間の資料搬送Mass・検証量・供給者の包含機会を期限まで保証する全体の割当は別に残る。公開値は未設定。
- 新規の期限区間付きEXEC予約から成立したClaimでは、有償資料応答の割当に先約済みの他Claimと既存Courtの処理予約を反映する。最大16座標を元の順序で収容し、各座標の区間内に署名済み包含遅延を確保する。バッチをずらす余裕は hard − (notice + data + reexecution + filing + adjudication + inclusion) の未配分分だけとし、実際に使った余裕をClaim別の可逆な行から一度控除する。先約同士の競合で枠が取れない座標も第三者による供給を受理できる。供給者への帰責には実ブロック・原資・料金・期限の観測が必要。早期の適格応答では当該座標が所有する未来のmarkerを解放する。旧Claimの期限式を維持。256配置の全探索との照合、既存Courtと他Claimが同時に予約済みの例、期限端・残余ゼロの試験ソースを追加。コンパイル・試験実行は未実施。EXEC公開前の全登録分について搬送量・検証量を期限別に確保する残件は継続。

### SmolLM2最短jobの容量・期限比較（旧 pre aa1ad0f61、改訂 f07221882、公開値未採択）

SmolLM2最短jobの登録済み幾何を使用する。入力97、回答2、Readout 64、Trace 99、98位置、各位置20,800 tile。候補は局所反証2件、各859 opening・16 parameter leaf、同時未応答は最大16。独立した分割反証は2事件・各4,394,899 B・断片16,384 Bを候補とする。全申立者がこれを越えても成功 Final を保証するという意味ではない。

| 資源 | 旧契約 | 新契約の候補値・算定根拠 |
|---|---:|---|
| Nodeの証拠予約/当選Claim | 14,095,476,628 B | 通常 2 × (859 × 5,130 ＋ 16 × (34,820 ＋ 364)) ＋ 独立分割 9,124,850 = **19,064,078 B**。全証拠枠で **99.8648%減** |
| 合計保持予約/slot | 旧証拠＋仕事資料＋2 source | 証拠19,064,078 B＋仕事資料25,482 B＋2 × 採択したsource body上限。モデル共有時も最後の保持者の責任をカバー |
| 共通モデル重み | 証拠枠に全断片3,637,679,612 Bを計上 | 登録済み重み本文1,866,642,528 Bを提供者で共有。Nodeに搬送した認証済み断片はinventory root・leaf別に1本文 |
| 提供者のTRACE | 各tileの最大応答・個別認証経路を証拠予約に算入 | 2,038,400 tileをoff-chainで各1回保存。rank ≤ 4、64 lane × 4 B、frame 20＋4×rank B、長さ2 Bより、tile本文ファイル ≤ 599,289,600 B。位置・入出力journalは別。実測使用量ではない |
| 資料取得 | 4,077,324サービス間隔 | 2件枠で3,436間隔以下の直列搬送予算。最小間隔1なら3,436 DAA、帰責の例で間隔2なら6,872 DAA（旧8,154,648 DAA比99.9157%減）。包含・裁定・再実行・noticeは別 |
| 独立再実行 | 資料取得ごとの全量再実行を予算化 | 深さ15で1件あたり最大17回の全量相当と688,914,432局所評価単位。実行費用の式は登録programとjobに依存 |
| 搬送・裁定 | nativeの本体・参照・手数料を計上 | 本体と参照のMassは維持。独立分割は1ブロックに断片と参照。最大断片の2取引は24,180 Bと7,731 B。合計compute 53,331／transient 127,644。slot全体の予約は全段階の各軸最大。実入力のstorage Massも包含時に検査 |
| 提出・裁定期限 | 元clockに固定 | 資料用断片32＋通常事件2＋独立分割2×269で提出572間隔、裁定4間隔以上。資料取得を含めると計4,012サービス間隔。notice、再実行、包含を加えた値をhardの下限とする。元のnotice・hard・material・liabilityを個別保存。未解決の元義務を保全 |

算定根拠は `local_evidence::check`、`split_case_stock_bytes`、`winner_service_rate`、`NativeCarriageMassParamsV22::non_contextual_envelope`。最大断片のnative本体は署名済み取引の固定部分7,491 B＋manifest・index等305 B＋16,384 B、参照は7,491 B＋240 B。testnetの係数から、2入力合計のcomputeは31,911＋2×(10,000＋71×10)、transientは31,911×4。1回の終端検証には署名済みreplay rateに加えて5,787,664単位/DAAを予約する（局所裁定上限262,144＋1,048,576、本文4,394,899、269×305）。登録の再実行予算は2件合計で34回の全量相当＋1,377,828,864局所単位を収容する。旧契約について同尺度の比較可能な検証ピーク・実効Massの実測値はない。

採択候補の費用は既存relay料率を `r` sompi/1,000 Massとして導く。最大断片ペアの非contextual分は本体・参照それぞれ最低 ⌈96,720×r/1,000⌉、⌈30,924×r/1,000⌉ sompi。分割契約の最低手数料は最大断片の本体側を候補とし、予算を立てる際は最大538ペアを数える。実際の支払には正の手数料・元の上限・合法な釣銭・実入力のstorage Massを照合する。供給者側は別に1,718応答ペアを確保する。期限の候補は採択するサービス間隔 `d` に対し、data ≥ 3,436d、filing ≥ 572d、adjudication ≥ 4d。帰責用の例 `d=2` なら6,872、1,144、8 DAA。包含余裕と再実行速度を加えたhard以前に正常に収容できることを確認して採択する。発効は全検証後に別途固定し、既存登録には元の期限と義務を適用する。

受入ソースには重複・奇数葉・破損snapshot、共通断片の最終参照、全当選・混在・失効、算術境界、Mass不足、署名時のclockと実予約、座標の有償枯渇、TRACEの上限と再認証を含む。公開採択にはモデル毎の境界・供給手数料・包含遅延・通常交通の保護量と容量表が必要。今回の比較は静的な算定。ビルド・実行試験・実testnetの結果は後続工程で記録する。

- 通常の監視workerは選択枝の資料と、提供者から直接取得したopening／Original・Panelの保存journalを四Rootで再認証する。新契約の数値tileはオフチェーンファイルの位置索引から取得し、資料提供のたびのLLM再推論を省く。局所反証は一括で組み立て、元の搬送上限を超えれば同じ証拠から不足分を段階提出する。
- CLIの登録見積りと `getPalwCourtState` は署名時clockとClaimへの実予約量を表示する。`misaka palw court-archive save|restore|gc` はdigest付き保存、再取得、明示GCに対応する。GCには同一Claimの確定済み決済と現在枝での責任終端、照合済みバックアップが必要。回収可能性が不明な資料は保持する。
- 新規slotのCourt予約は既予約のTB1 Massを除いた余裕を利用し、後続のTB1計画もCourt予約に照合する。両時計の対応が定まらない区間はピークの重なりを保守的に計上する。包含保証の実測は未実施。

- 独立分割契約を含まない旧登録では、先行する有償要求がClaim全体のopening枠を使い切ると、不足断片がある分割反証の裁定・回収は保証できない。一括で検証できる直接反証の経路は残る。RPCにこの区別を追加した。独立分割契約を署名した登録の上限と受付条件は下記を適用する。
- 有償供給契約は新しい局所profileで全応答分の署名済み手数料原資を検査する。2件×859座標なら応答取引と参照取引の各手数料合計×1,718以上を明示承認し、2入力ごとに全turnの支払後も正の釣銭と必要Massを確保する。最低手数料は各取引の実効Mass × 採択relay率 / 1,000 の切り上げである。登録preview・再送・template・合意で同じ資金条件を用いる。公開料率は未採択。

### 通常要求から独立した有償分割反証

新規登録では通常要求と独立に局所TIR反証を複数ブロックで搬送する。登録previewと受理時に署名済みの事件数、最大本文・断片長、保持量、各軸のMass、検証量、必要な搬送・裁定期間を照合する。署名後に通常要求が満杯になっても、専用枠が空いている反証者はnoticeまでに開始しhardまで同一支払者で継続できる。専用事件数を超える任意数の反証者への包含保証はない。費用は各搬送ペアにかかり、初回断片だけでは回収を発生させない。

静的な容量比較例（公開profile未採択）。通常証拠9,939,228 Bに、2事件・各最大4,394,899 B・断片16,384 Bを仮定すると、1事件269断片、専用保存量は計9,124,850 B、証拠枠の合計は19,064,078 B（18.18 MiB）。専用枠には本文・事件ヘッダ・各断片の索引と支払記録を含む。この値はNodeの証拠領域の算例であり、共有モデル、供給者の台帳外TRACE、元本文その他のClaim保持量は別途扱う。公開profileにはモデルの許容演算、Mass、元期限内の全段階、既存義務と包含余裕を満たす設定が必要。今回ビルド・動作確認・公開適用は未実施。

現行native Courtマーカーは1ブロック1件のため、新規の分割対応slotは期間の重なる別slotがある間は登録を待つ。同一EXECバッチやhard当日でも同じ受付規則を用いる。この保守的な制限は公開時の並行度に影響する。

### 統合後の型検査・対象回帰（866f32db7 に対する修正）

`cargo check --locked --offline -p kaspad --bin kaspad -p misaka-cli --bin misaka` は終了コード0。TB1・MAD2・Courtを対象に、次のコマンドで62件成功、失敗0、無視0、対象外6,250件。公開設定の変更はない。実台帳リプレイ、4台への配備、公開Claim以降の決済はこの検査の対象外。

```sh
cargo test --offline --locked -p kaspa-consensus-core --lib -- palw_tb1::common_rebootstrap palw_tb1::common_role palw_tb1::common_keys palw_tb1::winner_capacity palw_tb1::winner_clock qf1_terminal_court palw_winner_service_vector_fold_v1 current_protocol_config_tests palw_tb1::stage_capacity palw_tb1::rebootstrap mad2 claim_court_admission split_prefix
```

### 初回 Ticket と G14 後継 policy の採択・回帰

testnet-12 新規有償登録の D=2、target=2^255、snapshot 743d8c13…576fa93 を採択。旧 PANEL 候補順を公開 close が拒否する現象を再現し、同じ3候補・重み・提供者を規定順にした後継 commitment ea8f2bbb…441fd81 を採択した。RFC-0004・0008、ADR-0008 に記録。新規登録の適格性、元 EXEC に基づく policy 選択、CLI・RPC、履歴契約の境界を接続した。公開 preset の有効化境界は未設定。

kaspad と misaka-cli の型検査は終了0。TB1・MAD2・Court の拡張対象試験は109成功・0失敗、手動資源計測3件は既定の ignore。実行フィルタは `palw_tb1:: palw_court_capacity_fold_v1:: mad2 claim_court_admission split_prefix qf1_terminal_court palw_winner_service_vector_fold_v1 current_protocol_config_tests`。公開網の Final は未実証。

### MAD2証拠窓と資本割当入力の再照合

DAA 23,389〜23,485 の既存193ヘッダーから、32 DAA と64 DAAの経過時間を算出し、採択照会用の比較を docs/devnet/palw-testnet-mad2.md に記録。公開4台を読み取り専用で照会し、全台同期、virtual DAA 23,932、同一sink 3a41189a11b0b4a3c2ae9f23f64cd9f5b24634c40ecb4c7697844a90b77595b7a46b9d2c54e5de81bcf9d2f32da46615b6660e58e628afc8f5c8b8a444b880e5 を確認した。SmolLM2の委員会登録と有償認可は全台とも未成立。testnet12-smol-assignment-funding-23792.json の指定手数料入力には2,776,218,151 sompiが残り、4台ともPALW拘束・stake・mempool消費は検出されなかった。登録者Bondは既知かつ拘束中。送信直前に再照合する。

### testnet-12 初回委員会の役務鍵と資金

MAD2証拠期間64 DAA、SmolLM2初回資本割当20,165,333,013 sompiと指定入力の手数料上限287,337 sompiを採択。別取引 MAD2BD01 の指定入力と手数料上限721,562 sompiも承認済み。4台のDAA 23,934の照合結果を専用入力原票に記録した。IBMと169.58では既存 serviceSeats JSONを確認できず、指定順で4台に各2個のML-DSA-87役務鍵を生成。CLI digestと既知の公開鍵導出ベクトルを照合し、公開部分のみ集約した。未署名manifestと用途別assignmentはMAD2手順書を参照。担保額、役務終端、所有者の同意、公開有効化は別工程。登録搬送20件・手数料予算10件の対象回帰成功。

### 初回MAD2役務の採択

4台で同一sink 0f216fb994631f79dac1a11e9c1bad34a3732f692ee61acaec6d16189c30a1536d62e41c80f365e89bb3c0bac53c997d1ed0644de90f5a148d4c5a2a27d7f9b2、virtual DAA 23,938。:0/:5/:7/:6の順で Work の上限から committed を引いた余力の最小値は45,745,484,890,319 sompi、全席のproducer floor不足は0。各席20,165,333,013 sompi、役務終端は発効＋4,096、通常の解放可能点は＋4,160を採択した。署名前の独立照合器を4席の実公開鍵・試験用境界で照合し、額・終端・証拠期間・席順の不一致を拒否した。実境界、実署名、台帳拘束は未実施。

### testnet-12 初回MAD2のモデル制御と廃止審理

新規公開profileのモデル停止・解除はBFTに限定する。停止・解除のburn取引をモデル制御に取り込まず、署名・受付とも操作ごとの鍵割当とdomainを照合する。初回4席には廃止審理開始・恒久廃止決定の両権限を付与し、開始時に固定する審理期限の上限を64 DAAとする。開始と最終決定は別々の定足数証明を要する。採択値はRFC-0017 §10とMAD2運用手順に記録した。個別Claimは元のG14・Court・期限に従う。

kaspad・misaka-cli の型検査は終了0。TB1・MAD2・Court等の対象回帰は110件成功、失敗0、手動資源計測3件はignore。公開presetの発効DAAは未設定。公開配備、実署名、資産操作、公開ClaimのFinalは未実施。

### 初回MAD2設定の配備前照合

固定serviceSeats manifestから初回ModelGovernanceProfileを出力できる。仮の境界100,000でRust型の全16項目・型、停止/解除の割当、4件の既存同意digestとの一致を確認した。旧full protocolと同時の発効、担保解放DAAのオーバーフロー、manifestの変更を拒否。初回委員会と担保同意の2取引を同時収録する際の残りMassを運用手順に記録した。境界と公開presetは未変更。

### 担保付き登録ペアのheartbeat搬送

専用heartbeatの担保付き2取引に、旧TB1計画の存在だけで候補化される経路があった。新公開MAD2 profileの発効、policy一致、役務終端前を候補作成時に要求する。登録者の取引と別枠同意の手数料入力をともにmempool・PALW拘束・stake・成熟の照合に含めた。候補の再構築前後でcoinbaseを含む実取引のcompute・transient・storage Massを既存検査が照合する。実鍵で署名した公開取引の収録は未実施。

kaspad・misaka-cliの型検査は終了0。heartbeatの対象試験7件、SmolLM2運用試験31件、TB1・MAD2・Courtの対象試験110件が成功し、手動資源計測3件はignore。

### 初回TB1共通役務の通信先準備

4ホストの後継鍵の保管ディレクトリをファイル名で照合した。IBMはBond :0、5.104は :5、169.58.232は :7、95.111は :6。各VPSの自ホストIP割当、候補TCP 26217のlistenが空であること、各指定先に既存のtestnet12-successor-custodyがないことを確認した。公開鍵と候補bindingsに結合した4設定をMac上で準備し、各自のlistenと4つの到達先（自席を除く12方向）をオフライン照合した。VPSへの設置・ポート開放・VSS実通信は未実施。共通復旧レビューの対象試験54件成功・1件skip。ROLE交代後に新しい役務鍵が選ばれた場合は当該鍵の配送先を照合する。

### SmolLM2最短jobのRust受付式での再現

登録クラスのBorshメタデータ13,938 BをローカルのSmolLM2-1.7B-Instruct PALWTIR1から抽出し、既存候補JSONのdescriptor・class ID・inventory・program・tokenizerを `DecoderSpec::open_registered` で再照合した。1 job token、固定frame 96、2申立枠で通常CLIとEXEC受付が共用する `check_registered_winner` を試験した。全資料を要求する旧契約は同じclockを拒否し、新しい局所契約は通過した。

区間1 DAA、各source上限500,000 Bという試験条件で、合計予約20,089,560 B（通常・分割証拠19,064,078 B、仕事資料25,482 B、source 2件）。直接反証搬送のピークはcompute 49,837・transient 113,668。資料取得3,436 DAA、提出572 DAA、通常証拠9,939,228 Bの各下限を1だけ下回ると受付を拒否した。再実行予算の積は17,579,362,038,244単位で、1単位不足も拒否した。これは決定的な仕事量で、1 DAAで実行可能という計測ではない。公開clockには別途、実装で賄える再実行期間、通知・包含余裕、資料保持・責任を満たす原資期限が必要。

`cargo test --offline --locked -p kaspa-consensus-core --test smollm2_court_admission` は1件成功。候補の公開設定と稼働ノードには変更なし。

SmolLM2の登録済みHEX64 descriptorを指定して、Mac上の既存workerで1 job token、frame込み97入力の最短jobをオフラインで計測した。2出力・98位置のTRACEとReadoutの再照合が成功。プロセス起動込みで生成11.157秒、再実行11.144秒（各1回）。公開VPSの負荷・包含時間を含むCourt期限は未確定。再現入力とdigestは [計測記録](docs/evidence/palw/testnet12-smollm2-framed-replay.json) に保存した。

公開4台の既存実行物をSSHで照会した。各台のrolloutにSmolLM2のPALWTIR1が存在した。調査した配置で見つかった単体の `palw-tir-generate` は5.104の旧debug版（SHA256 a07bb81a4fcbd1f2278623eac7a05e7faff797b9502248586126c49df43bd603）で、登録frame・descriptor照合・全位置TRACE・Readout再照合のCLI引数を備えていない。今回のVPS上の再実行は未計測。

公開候補の `misaka mining paid-hex64` はCLI内の `infer` を呼び出す。公開予定の最短jobを隔離検証する際は、artifact inventory照合から、98位置のtile保存、再実行journalのflush・保持までを含めて測る。別プロセスのMac計測で一致した四Root・件数・元Ticketを計測記録に追記した。これは固定のローカルattempt用の比較値で、自然当選や公開Claimの証跡には使わない。

### 有償CLIの実モデル再実行とCourt資料の読み戻し

misaka-cli単独の対象試験で、Unixの通常Court資料readerが必要とするtir-execがoptionalのためリンク前に失敗することを確認し、Unix依存にnode機能を指定した。kaspad・misaka-cliの型検査終了0。既存TB1・MAD2・Court対象回帰110件成功、資源計測3件はignore。

Macの非最適化test profileで、実SmolLM2を開き、登録済みクラス・descriptor・inventoryを照合して通常CLIのinferを1回実行した。固定attemptの四Root・件数・Ticket・出力は既存の独立workerの結果と一致。98位置のjournalと343,216,384 Bの役務用tileファイルを永続化し、先頭・末尾位置の全tileを読み戻して各rootを再構築した。inventory照合まで6.141秒、役務資料の同期・保存完了までを含む合計119.879秒。これは台帳外資料の実サイズである。公開Linux版の期限やNodeの合意予約値には転用しない。再現コマンドは `PALW_SMOL_ARTIFACT=/path/to/smollm2-1.7b-instruct.class.palwtir cargo test --locked --offline -p misaka-cli --lib shortest_registered_job_retains_authenticated_tiles -- --ignored --nocapture`。公開取引・署名は使用していない。

### 公開受賞原資の期限

有償登録CLIのquote期限照合を、MOE3市場支払時の証拠期間と報酬拘束の両方に合わせた。拘束終了DAA当日を含む契約では、資金を次のDAAまで使用できる必要がある。登録可能なOriginal受付期間内の発効を考慮し、署名前に不足を拒否する。受理後の契約・合意規則に変更はない。資金期限の算例はSmolLM2運用手順を参照。kaspad・misaka-cli型検査終了0。支払側の境界試験を含むTB1・MAD2・Court関連111件成功、手動計測3件ignore。

### 初回SmolLM2の搬送と旧Courtの同時収容

有償供給を含むv3登録本文4,327 B（固定長15 hash、ML-DSA-87所有者鍵、両policyタグ、Moe3Atoms quote）、99葉、1 slotの既存受付fixtureで `winner_service_rate` を照合した。段階ピークはcompute 91,949／transient 200,460、fixtureの再実行率で検証17,579,367,825,908単位。両軸500,000から採択済みTB1 partition全量と同時に引くと、通常取引・既存Court・coinbase等に残るのは308,051／39,540。SmolLM2の直接反証だけのMassを使うとこの余裕を過大評価する。対象回帰1件成功。

IBMの同一選択tip DAA 23,975で、既知の旧Claim 21件はreceipt_licensed 13、panel_bound 1、voided 7。全21件で進行中Court・DA sessionは各0。voided以外の14件は全てnotice期限前で、将来の要求・元の予約を保全する。既存193ブロックの非coinbase取引を同時に足す静的比較では、TB1全枠と新1件の併用で23ブロックが残余を超えた。観測96 DAAには各々少なくとも1つ残余内のブロックがあった。包含保証・旧義務の将来のピーク・公開上限の採択は未確認。[対象Claim・比較条件](docs/evidence/palw/testnet12-smol-winner-mass-23975.json)

### 新Claimと旧Courtを別ブロックで搬送する場合

当選1 slotと標準送金1件は110,947／230,772 Mass、旧Courtの34,002 B搬送1手と標準送金2件は90,199／226,596 Mass。各ブロックに必要な保護量を両形状の列ごとの最大にすると110,947／230,772。採択済みTB1容量digestを署名前レビューで照合し、全TB1 partitionを引いた後も289,053／9,228 Massが残ることを確認した。初回の外部保護量として採択を照会中。

既存193選択ブロックの両端のDAAを除き、各42 DAA窓で元取引を残し、TB1全枠を保護した。各DAAで新Claim用に1ブロックを選び、そこを旧Courtの候補から外して数えた。53窓すべてで新Claim用42枠を確保でき、旧Court用は別に30〜33ブロック。これは観測列で各旧Claimが1手を要すると仮定した収容例。将来のブロック生成、手数料、複数手の順序、実際のUTXOのstorage Mass、期限内包含を保証しない。候補や署名本文の出力・公開有効化は未実施。[形状・原票digest・窓別集計](docs/evidence/palw/testnet12-smol-winner-mass-23975.json)

### SmolLM2初回Court設定の採択案

[公開設定候補](docs/evidence/palw/testnet12-smol-court-profile-proposal.json) は登録1 token、当選1 slotを対象とする。全 `from_daa: 1` は型付き検査用の仮値。公開presetには設定していない。

- notice 3,120 DAAは公開Batchで使った初回申立幅を維持。帰責用包含猶予1に対してサービス間隔2は現行設定検査を満たす最小の整数。通常2申立×859座標の要求と応答に6,872 DAA、32モデル断片・通常2 filing・独立538断片に1,144 DAA、4裁定に8 DAAを計上した。再実行128 DAAは2事件×17回のprefix再実行を含む候補値。Macの非最適化最短job 119.879秒を34回繰り返す参考値は約68分。128 DAAは旧窓の速度で約5.7時間だが、VPSでの局所演算、配信、包含の上界は未実証。壁時計を合意判定には使わない。
- 末尾包含に32 DAAを確保し、全段階の合計11,304 DAAに再割当余裕256を足してhard 11,560。material・liabilityは14,562。最短登録期限はOriginal＋11,561。観測済み市場証拠期間3,000と最終日までの報酬拘束を含めると最短原資期限はOriginal＋14,562。これは余裕ゼロの資金下限であり、実際には最新Original受付、受賞・決済ブロック向けに原資期限を延ばす。過去64 DAAの中央値170.53分で外挿すると最短登録期限まで約21日、原資下限まで約27日。
- 1件の論理予約20,089,560 Bに対して総stock案32 MiB（残余13,464,872 B）。旧義務の予約を優先し、不足時は受付を待つ。1件の署名contextに対する3軸需要は91,949／200,460 Mass、137,344,553,588検証単位。公開前に他の保護枠と現台帳を再照合する。
- 既存の製品relay料率10,000 sompi/1,000 Massを使用。最大16 KiB断片の最低本体料金案967,200 sompi、参照の非contextual最低309,240 sompi。供給者応答ペアの非contextual Massは62,772＋30,924＝93,696。保護上限案100,000の残り6,304は入力固有storage Mass等の余裕。実費・資金入力・包含・支出許可は別途必要。
- 最短jobのRust受付式、局所／分割予約、供給者との間隔、段階別サービス需要、元期限・原資の等号と1 DAA不足を対象試験1件で照合した。公開網の有効化、署名、Linux公開候補での全体検証は未実施。

初回Court案で異議がない場合も、`qf1_court_outcome_at` は `qf1_hard_end = hard_until + 1` まで Pending を返す。初回申立期限（Original＋3,120）の通過だけではFinalを作成できない。最短のDAA下限はOriginal＋11,561で、選択枝上の期限処理による `HARD_CLOSED`、G14承認、未解決義務なし、原資とproducer資格の継続も必要。約21日は過去の速度でこの下限に達するまでの外挿であり、Final取引の包含予定ではない。根拠は `consensus/core/src/palw_state_v2/qf1_terminal_court.rs` の `fow1_public_final_cut`、`qf1_court_outcome_at`、`HARD_DUE` 処理。公開設定の採択前に静的確認した。

2026-12-04　新規契約の事後Courtを採択。従前の11,560 DAA案は正常Finalの公開設定から外す。RFC-0009とADR-0009に状態遷移、旧契約、DAA窓、経済・合意リスクを記録。実装では登録版を署名時に固定し、公共Finalの認証、MOE3受賞／精算、ExecCreditが共用する `qf1_court_outcome_at` の呼出しを用途別に点検する。受賞後の市場支払い・既決済を後発Court状態で無効化しない。公開値、実装・回帰・公開実証は未完。

事後Court実装 056626854・101aad1db。EXEC v4署名本文はFinal最終DAA、Final起点の申立幅、Miner・Panel責任額を拘束する。新規Originalの予約と期限を照合し、選択枝上の登録・責任lot・G14承認に基づくFinal、申立期限更新、受賞時の元Final照合を接続。資産exportの時計と責任拘束を分離し、既存の原資・export cap・成熟検査は維持。旧版受付は元の契約述語を使用する。v4の公開受付は閉じている。

101aad1dbでkaspad・misaka-cli型検査終了0。TB1・MAD2・Court対象回帰は113成功・手動計測3件ignore。新規試験は署名契約、Final後の受賞可否と反証後のreceipt保全、責任期間中の支払と期限短縮拒否を含む。非最適化テストで既存の設定試験が既定stackを超過したため、同一テストバイナリを32 MiBのテストスレッドstackで再実行した。全経路の正規登録からの統合試験は未実施。未決事件の拘束・回収完了と解放、不正者の新規採掘資格、公開profileの認証とCLI、新規行のreorg・IBD、正規署名・有効化は後続工程。

2026-12-04　v4計算反証の裁定時に、署名Minerおよび虚偽承認したPanelのoperator・Claim・役割・決定blockを選択枝に記録する。同じoperatorの別Bondを含む新規v4 Originalを拒否し、供給者不提出・旧契約は元の処理を維持する。snapshot検査は停止行と元の裁定・契約を双方向照合する。資料GCはv4のMiner・Panel・供給者の実lotも確認する。最終差分のkaspad・misaka-cli型検査終了0、TB1・MAD2・Court回帰114成功・計測3件ignore。未決事件に対する期限後の拘束と回収完了後の解放、実ノードのreorg/IBD、公開有効化は未実証。

2026-12-04　事後Court契約のFinal収録時にMiner・承認Panelの解放予定を初回申立最終DAAの翌DAAに設定する。期限内noticeの継続権、未解決の資料・反証、廃止審理、計算違反の未回収がある場合は拘束を維持する。元の責任期限を越えて残る役務は選択枝の保留行に移し、毎ブロック順番に1件を再確認する。型検査（kaspad・misaka-cli）終了0、TB1・MAD2・Court対象回帰115成功・3件ignore。新規回帰は残額ゼロの2件で未決拘束、別件解放、事件解消後の解放を確認した。正額の担保での期限後回収、公開profile・実Claim、reorg／IBDは実動未確認。

2026-12-04　事後Courtの正額担保を状態遷移で確認。Miner 101・Panel 99 sompiを個別Bondに予約し、未決事件により元期限20で保持した後、DAA 21で回収処理を実行した。元期限と同じDAAの申立では回収0、期限内DAA 7の申立では計200を回収し、立証者用留保98・burn 102。再処理後もBond・残額・回収receipt・累計は一回分だった。TB1・MAD2・Court対象は116成功・0失敗・計測用3件ignore。この試験は裁定から呼ばれる回収関数の境界であり、実取引による受付・署名検証・立証者出力作成・公開Finalは対象外。

2026-12-04　事後Court profileを合意設定、EXEC close検証、通常の有償登録CLI、RPC照会へ接続。設定のない網の既定値はNone。新規有償HEX64はclose時点の版・責任額・Final期限・申立幅と一致する署名本文を要求し、報酬上限、実予約可能なMiner責任額、PANEL公開開始を検査する。kaspad・misaka-cli型検査成功。TB1・MAD2・Court対象回帰117成功・計測用3件ignore。署名対象の版・金額の不一致と、発効・設定IDを検査した。公開用経済値の採択、実設定による署名済み登録、公開網でのFinalと決済は未実施。

2026-12-04 03:25 JST　4台でvirtual DAA 24,064と同一sinkを確認。IBMの選択親193ヘッダー（DAA 23,968〜24,064）の64 DAA重複窓66件は167.02／170.16／172.87分（最短・中央値・最長）。既出候補3,783 DAAの外挿は6.86／6.98／7.10日。1週間の設計値採択を照会。公開切替DAAの算定には別途ビルド許可時の4台を使用する。[選択枝とcoinbaseの実測](docs/evidence/palw/testnet12-post-final-clock-24064.json)

同じ枝の直近12件のcoinbase宣言補助金は全て0 sompi。MOE3の正額原資は適格な選択親のworker補助金からsplit・既拘束額を控除し、対応する実出力も照合する。この12件から有償Claimの実払額は算出できない。ソース上の初回サイジング例は、120秒presetの初年度総補助金上限444,562,014,000 sompiをquote上限Rに置くと、export上限250‰の現行予算式ではMiner予約が4R＝1,778,248,056,000 sompi。quote上限と実支払額は異なる。Panelに同額を仮定し全額回収可能なら、立証報酬49%が同一主体に戻る保守的ケースで、純損失は単独2.04R、共謀4.08R。最大不正利益をRと置いた例の損益境界は検出・立証・回収確率49.02%／24.51%。外部利益、検閲、DAG選択への影響を含む安全性や検出率は未実証。報酬・両者の拘束額は未採択。実運用にはmodel別予算、BMR1のminer_cap・panel_principal、Bondの予約可能額と受賞原資の再照合を要する。

2026-12-04 03:30 JST　公開4ノードの同一sink（virtual DAA 24,065、RPCの次DAA 24,066）で、SmolLM2の委員会未登録、有効YESなし、登録者の割当なし、epoch 7のモデル別配分行なしを再確認した。8 Bondの表示上の exposure ceiling − committed は45,745,434,890,319〜46,270,553,296,090 sompi。初回候補1席1,778,248,056,000 sompiを各々上回る。実際の原資・他の義務・gate room・席の適格性は収録時の検査を要する。将来の配分epochで、既出の初回割当試算どおりSmolLM2のweightが他モデル合計と同じで既予約0なら、報酬上限444,562,014,000 sompiを予約できるepoch累計原資の下限は889,124,028,000 sompi。1 sompi少ない場合は配分が1 sompi不足する。現在epochの累計額を次epochへ繰り越す前提は置いていない。[実測・条件付き算定](docs/evidence/palw/testnet12-post-final-quote-24065.json)

2026-12-04　公開前に同じ設定ファイルを鍵・RPCなしで照合する `misaka config review-paid-profile --daa DAA` を追加。通常の有償登録、実計算、署名済みstage送信で、override指定の有無を問わず、既存の同期・genesis・params ID・schedule ID照合を通す。省略した設定で別profileの署名準備に進む経路を閉じた。kaspad・misaka-cli型検査成功。公開既定profileの両ID、非有効状態、不正な設定ファイル拒否のCLI対象試験1件成功。ソース同一の既存バイナリでTB1・MAD2・Court対象回帰117成功・3件ignore。採択値入り最終設定の照合、配備、実登録は未実施。

2026-12-04　事後Court設定を通常のJSONから読み込み、testnet-12の起動時合意検査と発効前後のfork IDを検証した。従来のoverrideが既存の経済安全条件を落とす問題を修正し、native設定が同一の有償profileで元の条件を保持する。未来の事後Court・供給者・BMR1設定を発効前の接続識別値から外し、SCHEDULE宣言は設定のfingerprintに含める。試験用の小さい予約でMiner・Panel別の担保不足を拒否。kaspad・misaka-cli型検査終了0。TB1・MAD2・Court・fork ID回帰120成功、計測3件ignore。実公開値での起動、公開Claim・Final・決済、実ノードのreorg・IBDは未確認。

2026-12-04　SmolLM2最短jobで新規登録v4を再算定。旧Court候補のcompute 91,949では署名対象が4,327 Bから4,359 Bに増えた1枠を収容できない。同じ供給・分割・検証条件で必要な予約はcompute 91,981、transient 200,460、検証137,344,553,588単位。公開採択前の算定。旧候補JSONはv3の記録として保持。3,783 DAAの事後申立案は旧notice 3,120では登録拒否。登録開始からFinal最終点までをF DAAとし、旧案の裁定・保持余裕を維持する場合、notice＝F＋3,783、hard＝notice＋8,440、material・liability＝hard＋3,002。Fは後継計画のPANEL公開・G14収録に必要な幅を含む。Rust対象試験のF＝16は算式を確認するfixture値。早いFinalの申立期限は実FinalのDAAから起算。最短jobの受付・予約試験1件成功、公開網での経過時間は未実測。

2026-12-04　＋236 blue案の既存512ヘッダーでEXEC closeからG14承認・Final候補までを投影した。PANEL公開後に完全再実行時間を置き、承認とFinalを別の選択ブロックに載せる条件。Darwin実測11.144秒を仮定すると259窓で11〜13 DAA（最短29分16秒）、旧CPU試行267.188秒の感度比較では257窓で13〜14 DAA（最短31分54秒）。いずれもEXEC closeから10分以内は0件。候補F＝16 DAAはこの標本で後者の最大値に＋2 DAAの余裕がある。署名・資金・実収録・全VSS条件・完全な公開workerの処理時間は未検証。早期Finalのソース経路はあるが、10分周期はこの日程で実証できない。署名前reviewに任意の再実行時間を渡せるようにし、Python回帰54成功・環境依存1件skip。[標本・日程・除外条件](docs/evidence/palw/testnet12-post-final-panel-projection-23715.json)

2026-12-04　PANEL締切の候補を同じ512ヘッダーで再比較。署名前レビューは各窓でEXEC公開からOriginal搬送までのMiner時間も検査できる。EXECは＋220 blue・公開DAA [110,116)、PANEL closeは＋228／232／236 blue、公開DAAは順に[116,122)／[116,122)／[118,124)。前任と初回の未決事件を含む3世代容量検査は3案とも成立。MinerとPanel各267.188秒の感度ケースで、Finalまでの観測窓は0／261／257、最短は算出不能／26分42秒／31分54秒。＋232で観測したEXEC closeからFinalまでの最大は12 DAA。実測フレーム時間（Miner 11.157秒、Panel 11.144秒）でも最短は＋228で20分15秒。10分達成を目的に切替日程を詰める作業はここで区切る。＋232は比較候補、実際の署名対象と公開日程は未確定。段階別VSSの実搬送・自然当選・実収録はこの投影の対象外。[観測と容量比較](docs/evidence/palw/testnet12-smol-panel-calendar-comparison.json)

2026-12-04　固定serviceSeatsから導く実際のMAD2割当・初回Ticket snapshot・v4最短SmolLM2の容量候補を同一JSONに入れ、通常CLIの設定読み込みと合意起動検査を確認。試験境界100,000の直前は3機能が未発効、境界では最大quoteのFinal期限100,016と申立幅3,783。CLIにactiveWinnerTarget・activeWinnerServiceCapacity・activeModelGovernanceを表示し、旧targetと新規登録targetを区別した。公開値や実台帳の受付を示すものではない。CLI対象試験1成功、kaspad・misaka-cli型検査終了0。BFT役務支払計画の権限付与は照会中。委員会の登録・廃止権限と個別に確認する。

2026-12-04 04:07 JST　対象4サービスのsystemd MainPIDから実行ファイルを読み、全台でBMR1配備digestに一致した。各専用wRPCで同じsink（DAA 24,079）、同じヘッダーのUTXO commitment・accepted ID Merkle rootを確認。Host113には別appdirの旧nodeとpinnerも稼働している。次の4台更新対象は同ホストの seat7 / JSON 26354。席別unitとappdirは[更新前の実測](docs/evidence/palw/testnet12-preupgrade-units-24079.json)に記録した。前回の backup_stopped.sh は before.json の旧DBを参照し、既存の rollback/cold-complete があれば実行を終了する。次回は旧rollbackを上書きせず、承認された停止時に現在の active/ と席固有journal・実効unitから新しい復元世代を採る。今回確認したのは前回の記録の存在まで。現DBのコピー・復元・停止は未実施。この観測DAAは発効境界の算定には用いない。

2026-12-04　初回有償Claimと継続運用の担保需要を分けて算定した。[DAA 24,065の8 Bond](docs/evidence/palw/testnet12-post-final-quote-24065.json)で表示された各Bondの（exposure ceiling − committed）を、1役あたりの候補責任額1,778,248,056,000 sompiで整数除算すると、outpoint :0〜:7の順で26、25、25、25、25、25、25、25役分。表示余力をすべて利用でき、各ClaimにMiner・Panelの2役分のみが必要という静的試算では同時100 Claim相当。実際の受付には選出席・各役の資格、当該枝のWork gateと責任lotの検査を要する。7日間拘束したまま10分ごとに新規Finalを1件継続する場合は1,008 Claim・2,016役分を同時に支える必要がある。期間内の資本増減、期限後の未決事件、実DAA速度はこの比較に含めない。初回1件を試すために継続時の担保総額を事前調達する条件は追加しない。

2026-12-04　4台のHotfix復元対象を各unitのMainPIDから照合。全台で現用appdir配下の meta、consensus-001、utxoindex のDBロックを確認した。systemdの実効DropInPathsには /run/ 上の設定がIBMで6件、Host95で1件、Host5で3件ある（Host113のseat7は0件）。停止前に各unitのFragmentPathとDropInPathsの実ファイル・元パスを控え、/etc/のみを復元元としない。IBM・Host5・Host113の /run/misaka-palw はtmpfs上のホスト共有メモリ予約台帳。署名journalは席別に保全し、過去のホスト共有予約を稼働中の別プロセスへ上書きしない。3台の資料provider指定は同じHost113のHTTP endpointで、8088のlistenerはseat7とは別のpalw-evidenceプロセス。seat7更新中も既存資料を供給するこのプロセスを更新対象に含めない。今回は起動引数・DBロック・unit・listenerの読取りまで。応答資料の完全性や新設Courtの供給能力は別途実証する。

2026-12-04　初回testnet-12検証用に事後申立3,783 DAA、quote上限444,562,014,000 sompi、Miner・承認Panel責任各1,778,248,056,000 sompiを採択。MAD2初回委員のBFT役務計画認証権限を有効にする設定を用意した。支払周期64 DAA、役務任期4,096 DAA、3/4署名、既存5%と登録席の受取先を使用。固定公開manifestと発効境界から同一の設定を組み立てる手順は docs/devnet/palw-testnet-mad2.md。仮境界100,000でCLIの発効前後の設定照合1件、境界移動を含む設定生成1件、Smol準備用Python試験31件が成功。kaspad・misaka-cliのlocked/offline型検査終了0、TB1・MAD2・Court等のRust対象回帰は重複なし139件成功・失敗0、手動計測3件ignore。実発効DAAはビルド許可時に4台から算定する。公開release・署名・配備・支出・実Finalは未実施。

### 2026-12-04 Mac Studio 隔離 Devnet（開始時点）

単一の作業ツリー `mac-devnet-2b67d21d6` を detached HEAD `2b67d21d62e08d232139eed1afa4c9e1469e9e29` に固定。Cargo.lock SHA256 `f15ae74bdcd56a6520679f3b94476b66c5951375baa769286c7d435aa0b8e92d`、指定 Rust 1.93.0。隣接する `mac-devnet-state-2b67d21d6` に専用saltと4席別のdb、keys、journalディレクトリを作成。初期観測の空きは16,803,152 KiB、モデル照合後は15,800,408 KiB。12 GiBを保つためにこの時点で追加使用できるのは約3.1 GiB。既存targetは `/private/tmp/palw-g14-admission-sdk-target` で別作業のCargo利用を観測。

SmolLM2-1.7B-Instructの既存packageを読み取りで照合した。manifest 129,035 B、SHA256 `6c312bc26bc3a669071853053a8ef36620845490cf1ae86f65496628ac6dc6f2`。segment 1,869,559,364 B、SHA256 `abc008b8fad3e2cad8f66be89fa81c81257dfa5034faff8f334674abb9211af6`。パスを含む両ファイルの照合結果は状態ディレクトリの `shared-model.json` に保存。モデルの台帳登録・実行は未実施。

`shasum -a 256` と `file` によりLinux候補kaspad（x86-64 ELF）のSHA256は `145099f419dcf57e74d34d84bc2fb0c23a0a0e4899b79007f63b1def8572d05a`。既存Mac診断用misaka-rfc12-private-nodeは `608d92875fd034691c56eaa0fb4e8c824b110dff729abfe12459a6facf3128bf`。同一候補版であることは未確認。後者を `--testnet --netsuffix=12 --private-probe-profile=native-v1 --private-probe-salt=<ローカルsalt> --print-private-probe-profile` で起動すると終了1。provider courtの発効までにprobabilistic constraintsが必要という起動時エラーを返した。これは旧ローカル実行ファイルでの観測。

候補ソースでも別に制約を確認。`Params::validate_palw_current_protocol_v1` は共通TB1とTicket付きPanelの発効に公開testnet-12 genesisまたはgenesisで認証されたmainnet paid profileを必要とする。`palw_t12_initial_recovery_cut`、MAD2の `public_model_profile_at`、fixtureの `read_state` も公開用に束縛される。既存fast paid profileは旧Qwen3用で、close後のpruning待機を含む。隔離SmolLM2の受理条件を実証するには専用genesisに前任plan・役務・発効条件を結び付け、ノード、署名者、読取ツールで同じ条件を導く実装が必要。4ノード未起動。Claim ID、Final、受賞block、決済ID、POSITION、事後Court、復元実測は未取得。

同じSmolLM2 packageのPALWART3索引からmagic、版3、header長、末尾64バイトを読み、作成時のpack.logと照合した。container rootは `2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be`。実測した索引SHA256と単一segmentの名前・長さ・SHA256もpack.logに一致。重みinventory rootは作成記録上 `d1d5fad69a2b91fab49cbd95539a5a5e93134fc277e70dd6eefb7c7a6b67c685d0f9a51ec36cdaa19f39f8c455a268d69a7e6c060197490b1150b3fd8ad3ca81`。今回の照合範囲はファイルの同一性まで。

Devnet専用差分が承認されたため、既存の4席別鍵ディレクトリにローカルのML-DSA-87 seedを作成し、公開部分を devnet-1 の初期manifestにまとめた。`python3 scripts/drills/mac_paid_devnet_genesis.py ../mac-devnet-state-2b67d21d6`。対象ファイル `paid-genesis-v1.borsh` は85,812 bytes、SHA256 `3cda7d027af179aea1d05e26a9a94ce1b1e087810f375522197d6d20508a31e6`。初期案の `genesis.manifest` は診断作業中に生成した別ファイル。実行に使うのはMAD2の鍵を含む前者。manifestに前任4席、8組のBond owner/operator、資金用公開鍵、MAD2投票・停止・解除各4席を収録。候補のprofile.jsonのSHA256も固定。full DAA 64、初回復旧DAA 128は隔離実装の初期設定で、実際の発効と4台の合意は未確認。

Mac候補 `0af744b3ddcb00a54583c97ec943ee2f7ff2ec7a` でprivate nodeのoffline locked check・buildが終了0。MacバイナリSHA256 `440d4097f59ceed9e4d62c3923e5f0c71f87f885a198043f13419c34aee6ba3e`。状態ディレクトリの `inspect_candidate.py <binary>` でMainnet・公開testnet-12・異なるmanifest digestを各終了1で拒否。正しいdevnet-1も初回検査では終了1。短窓Devnetのclaim_retirement_daaがepoch_length以下のため、確定Claimを集計前に失う組合せを起動検査が検出した。4ノードの台帳試験開始前の結果。

`a92cf868bf89ead61d13383f66a93bbcd96d636d` でDevnetの保存期間とBond下限をRCと同じ選択にし、軽量な検証CLIを追加。`cargo build --offline --locked -j 3 -p kaspa-consensus-core --features private-integration-config --example verify-paid-devnet` 終了0。正しいmanifestでのCLI検証は終了1。先の保存期間検査を通過し、次はkernel-routeの発効記録照合で停止した。`palw_probabilistic_constraints_v1` の既存記録は公開testnet-12のgenesisとDAA 18,400に束縛されている。コマンド・終了コード・拒否本文は状態ディレクトリの `verify-a92cf868b.json`。Devnetに同じ発効記録を流用した実績はない。

実装候補 `4cc1e28544bdfabc6f636826c969794450aaf1d2`。private node、読取CLI、前任署名者のmanifest digest・genesis検査を共通化。後継者の通信先は隔離用の共通役務設定でloopbackに限定。選択台帳の初回復旧と所有者認証済みの役務鍵からローカルroundのdomainを再構成する。Macで `cargo check --offline --locked -j 3 -p kaspad --features private-integration-clock --bin misaka-rfc12-private-node --example tb1-ready-fixture` は終了0。OpenSSL 3を使った `test_tb1_common_recovery_request.py` 既存回帰55件は全件成功。公開網上の署名や送信は行っていない。

起動を拒否したkernel-route発効記録は、genesis・DAAの組と証跡を照合する。既存の公開記録には公開testnet-12限定の免除と推定値も含む。実装者から独立したレビューが要件に含まれる（`consensus/core/src/palw_kernel_route_arming_v1.rs`）。この隔離genesisに対する記録は未確認。さらにfull DAA 64には、ModelOne・retention・G14の先行発効とbundleのmirrorの一致が必要で、現状の組み立ては公開網用の先行DAAを引き継いでいる。今回の起動拒否より先の検査については静的確認。4台のノード、実台帳復旧、Claim・Final・受賞block・決済・POSITIONはいずれも未実証。

### 2026-12-04　隔離Devnetの前任・後継鍵と発効順

基準 `2b67d21d6`、実装候補 `e97e26e3824e8ab10fbb50c72edc38c6a55f40f3`。同じmanifestをネイティブローダーで照合したgenesisは `d586019eafa1e10ab374939c63c449df90c95bbb448fe9613de7e20ff9e1d1e29faf8ac9cbb5bd2e00ed90e1c53d84cb6c17f9471180902dec3fe7cee604e722`。前任planは10,520 bytes。再生成時のmanifest SHA256は既存値と一致し、前任plan IDはnative値に一致した。

同じ4席のjournalに共通役務の通常鍵作成・読取関数で後継者鍵を作成した。署名と4用途計20公開鍵の重複なし、同一journalの再読込一致。ループバックの相互接続先を4席に設定。状態ディレクトリの `prepare_seats.py`、`seat_bindings.py`、`check_seat_bindings.rs` が各工程。初回の後継候補には各席の先頭Bond（出力0～3）を用い、operator順に並べた。4件ともnativeのowner/operator素材、operator ID、outpoint、各93,906,321,001,040 sompiのgenesis出力、後継鍵commitmentを照合。4件の未署名候補表SHA256は `8cf1ee7e9493b3bf4fa6e41d1b5d37584f1ec06bdfd146750903d259acecfd5a`。選択台帳上の適格性・拘束・復旧署名は未実証。成果物 `devnet-prestart-report.json`。

`1fc07a7a8` で歴史的な発効リストの共通setterを使用し、隔離genesisのfull DAA 64に先立って順番に発効するよう修正。DAA 60 G14、61 ModelOne、62 retention、63共通受付。既存Macライブラリの個別検査による順序照合ではModelOne・retention・admission・fullの4件が成功。全体検査は発効記録を要求する。通常の記録照合関数の結果は公開genesis×18,400のみ受理、公開genesis×60、隔離genesis×18,400、隔離genesis×60は各 `NoRecord`（`check-kernel-record.log`）。既存ドリルには記録検査等を省略する別のgenesis markerがあるため本候補では使用していない。

共通復旧のPython CLIにも `--paid-devnet VERIFIER MANIFEST SHA256 RELEASE_PROFILE` を接続。公開経路の既定値を維持し、隔離側は鍵commitmentと復旧bodyに固有のnetwork/genesis/predecessorを反映する。候補表出力には4ノード同一checkpointの観測が必要。既存回帰55件および復旧レビュー3件が成功。実Devnet manifestを既存検証バイナリへ渡した復旧準備CLIは発効記録不足で終了2。中間候補a866eab6aの検証CLIはcrate内限定APIを参照してcheck終了101。認証済みmanifestの公開getterへ改修し、e97e26e38の `cargo check --offline --locked -j 3 -p kaspa-consensus-core --features private-integration-config --example verify-paid-devnet` は終了0。現候補のノード実行バイナリは未作成。4台のDBは空のまま。公開testnet-12上の操作は実施していない。

### 2026-12-04　隔離devnet-1の試験開始条件

基準は `2b67d21d62e08d232139eed1afa4c9e1469e9e29`。Mac候補 `6e1a3cdc3f49aca7f9221c78fce30ceee4dd2751` のprivate nodeを既存targetにlocked・offlineでビルドした。SHA-256は `f8a747d59e4b95f74e292d65fcad4e910830f73d343951f4a0672fb9215b61a1`。Nodeの `--print-paid-devnet-genesis` と独立した検証CLIの両方が、同一のgenesis・params・scheduleを返した。manifest SHA-256は `3cda7d027af179aea1d05e26a9a94ce1b1e087810f375522197d6d20508a31e6`、paramsは `fa89ff55512314e42ea0c86f0c86c456b7323f22c114f48f860b3890fefe7fbc`、scheduleは `13f2bc8043d8afb9a7043c9f0e2529f9f07c8d5471764012b2a0a071031119ac`。前任4席、初期Bond 8件、G14発効DAA 60、full DAA 64、復旧DAA 128。Nodeで同じmanifestをtestnet-12・Mainnetに渡した検査とdevnet-1でpinを変えた検査は各終了1、正しいdevnet-1は終了0。公開網との通信は行っていない。

1台目の起動はロガーの二重初期化で終了101。private node入口の重複1行を削除した候補は `2eba09fcfccdaedee05a4d62c44f34d9e1f0de56`。共通復旧リクエストの回帰試験55件が成功。独立レビューは未実施。Linux公開配布候補の検証は対象外。

修正後のMacバイナリSHA-256は `10311c00dcc46897c3351d2618f90867a0821f19a32d3c449acf335bba5317c1`。同じ4件のprofile受理／拒否が再現した。起動コマンドは `PYTHONPATH=scripts/drills python3 ../mac-devnet-state-2b67d21d6/start_four.py /private/tmp/palw-g14-admission-sdk-target/debug/misaka-rfc12-private-node`。各ノードのRPCでgenesis、params、scheduleを照合した後、loopbackで接続した。2026-12-04 13:02 JSTにnode 1がheartbeat `d96332d3d5f04e469d9baf6296209c0d378841cc3266343d5bcb28bf854f16fa32d9e249d2f8732bb090535143788e8bdf32479f7d44ca4acb4e57454c5850bc` をsubmitし、node 2〜4もrelayで同じブロックを受理した。ログ4本と `../mac-devnet-state-2b67d21d6/four-node-heartbeat.json` に受理時刻を保存した。

12 GiBを保護する容量監視が12.25 GiBで4プロセスを停止した。停止後の実空きは 13,147,312,128 bytes。ビルドのリンクと旧バイナリ保存が重なった時点には12,565,316 KiBを観測し、12 GiBを17,596 KiB下回った。DB、鍵、journal、モデルは保存した。最初のheartbeatは次のブロックがclockを進めるためのもの。TB1の3署名再始動、MAD2、実有償Claim、G14、Final、PALW受賞ブロック、決済、POSITIONは未実証。4台の選択状態root・UTXO commitmentを同一checkpointのRPCで実測する作業も未完了。

容量停止後、同じmanifest SHA-256を照合し、格納済みの前任plan（10,520 bytes）を取り出して、4台のjournalにある既存signing.seedからOpenSSLで導出したML-DSA-87公開鍵と席順に比較した。4/4が一致。署名・journal更新は行っていない。復旧署名者の通常経路は `confirm_common` で稼働中の選択台帳を照合してから署名するため、停止中の鍵照合は初回復旧認証の証跡に含めない。

### 2026-12-04　候補2eba09fcfの4台再起動・初期復旧準備

指定された別作業のCargo target 4件を削除し、42,364,829,696 bytesを回収。同じMacバイナリ・genesis・DB・鍵・journalの4台を再起動した。初回heartbeatを全台で再読し、同じ選択ブロック・親・PALW state root・UTXO commitment・params・scheduleを確認。さらに再起動後の新しい選択ブロック `f3f7b0071ba0f1a71fe6dd38b9a9dc46c13a6b655d229f7a799752d18754a60dbaa4f62a2f6378ecf8dba6c4ef0ea2d5b1912c7d04c9cec83ae81de1e13a6cc2`（DAA 1、blue 4）で同項目と4つの異なるpeer IDをRPC検証した。状態ディレクトリの restart-heartbeat-selected.json、live-recovery-fleet-boundary.json。4ノードの接続数は中心3、他は各1。genesisのBond担保0–7と別に、各owner宛の手数料出力41–48（各10,000,000,000 sompi）を4台のUTXO indexで照合した。four-node-fee-floats.json に保存した。

復旧カレンダーの未署名ドラフトは、最初の同時VSS案ではcompute容量100,000に対して140,889を要した。固定容量表を保ちPANEL・EXEC・ROLEのVSS期間をずらした案で、共通CLIによる初代・後継・ローリング世代の予約検査を通過。通過案の採用・署名・支出は未実施。DAA 128前のネイティブpreviewは通常の発効検査で拒否された。実際のblue/DAA、未決責任、発効後の状態・資金・アンカーを照合してから署名する。独立レビュー未実施。

### 2026-12-04　隔離Devnet運用CLIの接続検証

候補 3b64eecb761be3a6b76a3382ecc50378d85bb5bd のMac用 misaka を単一targetでビルドした。SHA-256 は 36156fde1930b55809159b37aec638de19188776516e2348a2702d6febc051df。DAA 7で同じ選択ブロックを返す4台のうち1台に対し、PYTHONPATH=scripts/drills python3 ../mac-devnet-state-2b67d21d6/check_committee_cli.py で5ケースを検査した。公開2網と非loopbackはRPC接続前に拒否し、誤ったpinはmanifest読込で拒否。正しいpinで実ノードの選択状態を照合し、発効前のMAD2担保同意レビューは funded MAD2 profile is inactive で終了した。committee-cli-profile-results.json に選択ブロック・CLI digest・全終了コードと出力を記録。担保同意、委員登録、投票は未成立。独立レビュー未実施。

### 2026-12-04　隔離モデルの初期登録条件

候補 513964d79 のMac Node（SHA-256 `23c118875366052c27a0f1ae50806ce85abd8c577edc24f7e41d04c9e475d69e`）とCLI（`52d62703a72a52a6ed19cc5a70bc7337631b24769b387b058f34d85da55cc895`）を一括ビルドした。従来の隔離manifestのgenesis・params・schedule・容量IDを再照合し、運用CLIでは公開網選択を拒否、隔離G14照会では存在しないブロックを拒否した。operator-build-checks-513964d79.json。既存4ノードのDAA 10でBond 0がactive、担保93,906,321,001,040 sompi、拘束ゼロ、別の手数料出力41が10,000,000,000 sompiであることを照合。registrant-bond-and-fee-four-node.json。

現行3クラスには実行対象SmolLM2-1.7Bがない。発効後の登録に必要なBFT新規クラス審査はReadoutBindingのcontext 8192を要求し、実物のlayoutは512。既登録HEX64審査では元クラスと同じinventory・container bindingを要求する。発効前に登録する手順を採らず、未送信の登録準備を取り止めた。既存隔離genesisの台帳・鍵・journalを保持している。

RFC-0007 §2に沿って、保存済みのprogram、layout、inventory、tokenizerから同じclass IDを再構成した。Devnet用v2 manifest案に14,002 bytesのモデル情報を含めた。SHA-256 `ef5fe170b34d19c33580e4e46130685faeecc8ea85661c32bd680cea7c4b2707`、初期機能DAA 16、復旧DAA 40。既存v1 manifestも元のdigestを再現。v2のモデルはgenesis登録候補で、HEX64の委員決定・実行・受賞は未実施。独立レビュー未実施。

### 2026-12-04　SmolLM2を含む隔離genesisのネイティブ検査

基準は 2b67d21d6。候補 e55346b69 は通常のgenesis検査で IR class が拒否された。候補 3a475475891a7defa8ccc789343c473f54d4f1ef は隔離manifestに結合された1件のモデル情報を照合した。Mac用Node・CLI・検証用exampleの同時ビルドは9分46秒、終了コード0。NodeのSHA-256は `38f88c5b6b81715d183822384b9d36787a17854f0f97c9fadf9a7de1210bd8d9`、CLIは `b24345b21ea3e1dfbb347b2d225a08156e543a2d98ee7b9294c44258db523fe2`。両方で埋め込みfull commitを照合した。検証用exampleは `8d3ab760c5b0e5c961b02ee6f60dbeaaf37795f7ffd65e658d3ad6126cb06807`。example自身にfull commit文字列は見つからず、同じビルドログと実ファイルdigestで識別する。

`probe_model_genesis.py 3a4754758` でv1とv2を受理し、取り違えたpin、mainnet、testnet-12を拒否した。`check_model_opening_tamper.py` でtokenizer改変、モデル欠落、v1への追記、サイズ超過を拒否した。v2 genesisは `82ee0ee52a281e96133d39a8bccb201d190bc9d0b5166575fe865c0213298f142146d54d132f3ae1ae27b8b2ff54e1df00762cba0ef6a2b02bedf062db141ad2`。旧4台の共通選択ブロックはDAA 19、blue 39、`b54f608a2c8fd524623495149e46d987b2fb78fa0b36094138ef69e7dc3f7cda96c481d41d304b7e1a3c8b39d308f0be3d6895f230973a9ef7a59f4f3fbd4f16`。切替前の親状態・UTXO commitmentは last-v1-checkpoint.json に保存した。旧台帳を保持して同じ4ポートをv2に切り替えた。Linux配布候補の検証、独立レビュー、有償ClaimのFinal・決済は未実施。

同じMac用Nodeを使う4台が新しいgenesis・params・scheduleで同期した。初回heartbeatの選択ブロックは `7b97789f8d744398c0978c574c4ed1c9f017c2f5fec8312a236c709cbde3c44665c9ccd6fd966e8f111ce49eca0bb0aeab5e16a073086fcf164cd557d783f888`、DAA 0、blue 1。異なる4 peer IDのPALW・UTXO commitmentが一致した。4台のクラス台帳にSmolLM2を含む4件、UTXO索引に専用treasuryと8件の手数料出力を確認した。証跡は live-recovery-fleet-boundary.json、four-node-model-registry-v2.json、four-node-fee-floats.json。SmolLM2の初回container bindingは専用出力41で411,850 sompi、compute mass 32,948の見積り。genesis-smol-binding-quote.json のdry runは台帳受付前。unsigned-seat-bindings.json は4席の鍵とBondの未署名照合。TB1カレンダーの初代・ローリング世代のROLE handover余裕は158 blue、最小14 blue。これは署名・復旧取引前の容量審査である。

### 2026-12-04　隔離TB1の資金準備と運用CLI

候補 3a4754758 の4台で、各custodyの既存鍵から導出した公開鍵と前任planの4席を照合した。v2-predecessor-custody-check.json。署名はまだ行っていない。CLIによる復旧取引の費用見積りは3署名で554,025 sompi、鍵登録は1席652,062 sompi。通常Court 1件と送金2件のMassを別途確保した。前任署名・担保登録・通常世代交代の受付証跡は未取得。

手数料UTXO 46、47、48をそれぞれ同じ所有者への16出力に分割した。各取引は同一候補の ValidatorKey::build_funded_split_tx を使い、Devnet manifest・genesis・元UTXO・所有者を照合。最初の250,000 sompi提示は手数料不足で拒否され、全台で未使用を再確認した。実際の最低額301,560 sompiで3件を送信し、DAA 4 / blue 10で全4台の索引に48出力、合計29,999,095,320 sompiを確認した。3件のtxid・全出力・選択rootは four-node-worker-fee-outputs.json に収録。手順は publish_worker_fee_splits.py と observe_worker_fee_splits.py。モデルbinding、委員登録、TB1復旧の予定入力とは重複しない。

資本割当とMOE3 POSITION売買の既存CLIはDevnet用プロファイル引数の対象外だった。専用CLIでこれらの操作を許可し、genesisモデルの初回割当ではmanifestが指定したモデルと最初の採掘Bondを照合する変更を追加した。資本割当を資金化する際のMAD2正式YES、descriptor、MOE3市場、所有署名、金額、UTXO検査は維持。公開網の指定は従来どおりDevnet用プロファイル読込前に拒否する。この時点の署名・割当・売買は未実施。

CLI専用候補 1649f88fedec199afecafd5f205929ad44533e91 は8分52秒でビルド終了、SHA-256 `10441a1ad7021407298327386f0fb28c90d50913a6b20cb04f374c48507eceef`、埋め込みfull commitを確認した。Nodeは同じ 3a4754758 のまま。check_capital_cli.py の9ケースで、Devnetでは資本割当の金額0と期限切れのPOSITION売買を通常条件で拒否し、mainnetとtestnet-12では3操作ともDevnetプロファイルの指定を拒否した。capital-cli-1649f88fe.json。保存した4本のMAD2公開鍵と各席のballot鍵を照合し、TB1と別の署名journalを準備した。独立レビュー未実施。

4台のネイティブSDKが同じ選択headerに対してRPC carriage全ページを取得・復元し、親状態のcommitmentを検証した。read_model_duty.py --prior の実測は親DAA 8、TB1復旧前の結合済み席0。対象のSmolLM2 binding fenceは、4台のgetPalwFenceScheduleで `palw_tir_container_identity_v1` がDAA 12に設定されていることを確認した。four-node-container-fence.json。

SmolLM2のgenesis container bindingを通常の有償取引で送信し、選択DAA 13、blue score 27で4台すべての登録DAAとcontainer rootが一致した。手数料411,850 sompi、txid `ab004c05c4eb3b51e272556241a0f0096a3fccddd3407e81b926fc87bf1fbd9e74fd98a1c89d63c8c55232f673d321b49b1b7459f0b646b77467c3b1d77f524e`。four-node-genesis-container-binding.json に選択block、PALW・UTXO commitment、4台の照合結果を記録。これは隔離候補の初期bindingの実測であり、MAD2採択と有償ClaimのFinalは別途検証する。

SmolLM2 bindingの実際の釣銭から第1署名者用に16個のUTXOを生成した。選択DAA 13・blue 28で4台の各16出力と総額9,999,286,590 sompiが一致した（four-node-first-worker-fee-outputs.json）。4署名者合計64出力のうち60個をReady・freeze・release等の手数料用に指定し、各署名者に独立したSCHEDULE通信鍵のpeer設定を適用。同じ4 DBで再起動し、同じblock・PALW commitment・UTXO commitment・genesis・params・scheduleを再取得した（worker-reload-before.json、worker-reload-after.json）。4台のSDKによる親状態の復元も一致、DAA 13で後継の登録済み席数0。専用台帳以外への送信は行っていない。

実行予定の入力をUTF-8の `Hello`（改行なし）とし、保存済みSmolLM2 tokenizerとgenesisの登録commitmentを照合した。ネイティブの登録済みdecoderでtoken ID 19556、frame 96 token、最大生成2 token、必要なtrace容量99葉。採択済みのCourt条件で当選時の予約量20,089,560 bytes、直接反証のcompute mass 49,837・transient mass 113,668を計算。手順は inspect_paid_job.rs、実測は paid-smol-job-01-geometry.json。モデルの正式YES・EXEC乱数・当選・Claimはこの準備測定の対象外。

4台のcapital-assignment照会で元Bond :0はactive、未割当。SmolLM2のselectedEpochAllocationは空。実行中のmanifestから組み立てた配分policyは起点DAA 12、epoch 720 DAA、seasoning 1 epoch。epoch 0で初回割当を収録すると通常の昇格条件 `submitted_epoch + 1 + seasoning_epochs` により発効下限はDAA 1,452。初回TB1役務の終端DAA 395を越える。これは初回割当の発効下限の計算であり、資本割当・最初の予算確保・実受賞の実測値は引き続き各世代の選択台帳で照合する。証跡 paid-job-allocation-profile.json と pre-recovery-capital-clock-*.json。

選択DAA 16、blue 34の4台で共通admissionとQF1 fenceの発効を確認した。tb1-committeeのinitialRecoveryはinactive、currentProtocolActiveはfalse、G14設定は1席。QF1機能の発効とSmolLM2有償枠の正式な認可を区別する。four-node-qf1-fence-before-recovery.json。capture_common_preparation.py --before は同じ候補のネイティブSDKで4台の親台帳を開き、初回復旧前のcohort authority、successor、EXEC/PANEL共同Readyの3件がすべて空であることを確認した。

### 2026-12-04　隔離devnet-1の可変速時計

基準は `2b67d21d6`、Mac用候補ノードのソースは `765b0b4a0493c6429dacb2a5c1915e6fa890dba4`、実行ファイルの SHA256 は `40307df225c29b4368eecf608e5fa53ec023c68b2314bd1fd474d99d107530c6`。直前のノードは `3a4754758`、有償CLIは `1649f88fe`。時計の追加差分は `git show 765b0b4a0` で確認できる。既存のプロセス内試験時計を、専用バイナリの manifest 認証済み paid Devnet 起動経路から利用する。起点からの累積時刻は実時間の100倍以内で、1命令の上限は既存のheartbeat間隔120秒。通常のheader timestamp・PoW・DAA・各合意期限を用いる。生成許可は親ブロックとvirtual DAAを固定する。公開設定の追加変更は0件。このバイナリによるgenesis照合で mainnet、testnet-12、誤ったmanifest digestの3件を拒否した。

保存した同一4台の通常速度の観測区間は14:48:46からの1,624.139秒。21本の選択heartbeatの最初と最後の差は20ブロック・10 DAA（14→24）、1ブロック平均81.21秒、1 DAA平均162.41秒。証跡は作業領域の `mac-devnet-state-2b67d21d6/variable-clock/{before,baseline,artifact}.json`。独立レビューは未実施。Linux配布候補の試験結果には算入しない。

4台の既存DBを引き継ぎ、選択DAA 24・blue 49から、32本の正規heartbeatを経てDAA 40・blue 81の同一ブロック `d54e45ef0ed57eabf1484933d19a45071a7e8f7db2686af2f49d04f2eebdaa74ffedd17e51fac92b469781b47eb4ad035ca195d573d0258d4039f59c1bf7b2fe` に到達。実時間40.891秒、0.783 block/s、0.391 DAA/s。通常区間比は双方63.55倍。PoWには既存の並列探索・Metal探索を使用し、devnet-1のnetwork IDで計算したnonceをCPUとノードで検証した。各ノードで選択ヘッダー・UTXO commitment・復元したPALW状態を照合した。証跡は `variable-clock/rates-to-40.json` と `variable-clock/checkpoint-81.json`。

初回復旧tx `576b4058603ed0c91f9272bf7192f1503da269928579a3153d7e7fef12bd0021a7dc760ffefaeb724286fbb02788fdcbcb99bec5802fe0c359b534f92b7dd880` は旧genesisの選択DAA 40、blue 82で4台一致。前任席0・1・2の署名、後継4席の鍵結合、DAA 44で委員登録、DAA 46でSmolLM2の正式YESとminingAuthorizedを確認。資本割当の取引と2つの資料供給者手数料UTXOも4台一致。旧台帳の確認位置は `mac-devnet-state-2b67d21d6/preserved-before-final-calendar.json`。初回スケジュールではEXEC closeがDAA 252より前、Final有効幅が3799−3783＝16 DAA、PANEL公開がDAA 295。最大でもFinal期限267で、後継も同じDAA差を保つ。署名前の検査がこの食い違いを見逃していた。非公開プロファイルの日程検査に初回・後継それぞれの必要条件を加え、旧日程の拒否、境界等号とその1 DAA超過、既存の55テストを確認した。

ユーザー承認に従い旧4台を停止してDB・journalを保存し、同じ4台・同じポートを新しい隔離genesisに切り替えた。新genesis `728920a9d64794335eb99552ac6d363efe2260965dc03627b8990e661f6ed9d674f614dc6e1a8c1dd7b62ccdf2e1dc5b5353ed770bbb886c898dda325e056ef2`、manifest `aea8329aff8d675d3355591665f87ec54da3d4c432b958d5181531759e1bb15a`。前任の初回署名journalは世代1を端末単位で固定するため、新genesis専用の前任鍵を生成した。8 Bondの所有者・運営者、後継の用途別鍵、委員鍵、資金鍵は再利用した。候補日程はEXEC close blue 492、公開DAA 248、PANEL close blue 504、公開DAA 254。後継のオフセットは680 blue・340 DAA。実測のFinal証跡は未取得。

新genesisでの実測。SmolLM2のコンテナ結合とworker用の64手数料UTXOを4台で照合し、このうち60入力をworker設定に割り当てた。連続したblue 49〜81（DAA 24〜40）は36.432秒、0.878 block/s、0.439 DAA/s。旧genesis通常区間比71.33倍。新genesis前任の席0・1・2による初回復旧取引 0fc3fb0a776883ab5b90179380fc1ba824a2967805ed50e2d7bfa83ed41f5fcd6e27e5fcb5bc63a6e1d38ece4ebcf11a2b802ba8a8a8f37b45cbfcea9f29a090 をblue 82、DAA 40の選択ブロックで4台とも確認。証跡は mac-devnet-final-calendar/variable-clock/rates-to-40.json と four-node-funded-recovery.json。操作者の日程検査の回帰56件成功。

新genesisで委員会のBond同意・登録をDAA 42、3席の正式YESとSmolLM2の有償FOW1認可・MOE3市場をDAA 44で4台照合した。DAA 46で元Bond :0の20,165,333,013 sompiの割当申請を確認し、資料供給者の独立した2入力も照合した。選択blue 99で4台の親台帳を再構成し、初回復旧の後継4席と用途別鍵・登録Bondの結合を確認した。証跡は同作業領域の four-node-mad2-enrollment.json、four-node-model-yes.json、four-node-capital-assigned.json、four-node-supplier-response-inputs.json、four-node-initial-operational-keys.json。

後継4台でEXECとPANELについて、各席の暗号化VSS記録16件（各用途64件）の存在を用途別ラウンドIDと照合。PANELのReadyは4 dealer × 4 holderの16署名を実ブロックの有償carrierで確認した。4台一致のReady取引の未使用change 16件を抽出。原本は variable-clock/PANEL-ready-inclusions.json と four-node-paid-claim-fees.json。

新genesisの共同PREPAREDは世代1、選択ブロック 3e98d20c18e7368bc8185ee3a7abb0502830a4fd4bffafd28dcf7369168a6ddd09861730a8cea1e247b64a0c3b8b0a2debbfc7d5caf8e63c5661322b96acfaad。EXEC/PANEL各16件のReadyを確認した。EXEC close用の有償5取引とPANEL候補3席の真正な受取同意を準備し、通常のPoWでblue 492・DAA 245の候補 0ebe5203dde6ae1d8c698d5d1198e1f362c154d6cb97efe08f8b543895c9800a0af9e25040165dc72d9abd88a16dad4a80417442bfe41603468c1279d22908b3 を生成。選択はblue 491。状態遷移は「TB1 EXEC close has no preparation」で候補を除外した。Qf1TerminalUpdate::CommonJointReadyはCOMMON_PREPAREDを書き、同::ExecCloseは旧Pキーを無条件で要求する。正規の共同Readyは旧キーを書かない。証跡 mac-devnet-final-calendar/four-node-exec-close-refusal.json。EXEC certificate、実推論、Ticket、Finalは未成立。

ユーザー承認後の隔離Devnet候補は `99995de6a729948a9857284dfe398110e2c5b8c1`。ノードのEXEC closeはmanifestで認証したdevnet-1で既存の共同PREPARED検証を呼び出し、CLIは同じプロファイルで署名済み事後Court契約を読み、既存のFinal判定に渡す。通常網の旧PREPARED・Court期限の条件を維持する。ノード・CLIをMac Studioの既存targetで一括ビルドし、完全commitを事前照合し、両バイナリへの埋め込みを確認した。ノードSHA256は `e940f12fa4309bb08139821b62a8b119d27d4da6c0dcdfbc69495efd6d8b5c8c`、CLIは `d19afbc3eb531761e2a4af3a4b2ba69f103ac7a9a81a4c97f893ddf73e3f3980`。両方で同じ隔離プロファイルのMainnet・testnet-12・不一致manifest digestでの使用を拒否した。ビルドログとプロファイル照合は `mac-devnet-final-calendar/build-99995de6a.log`、`profile-e940f12fa4309bb0.json`、`variable-clock/artifact-99995de6a.json`。TB1日程検査56件成功。独立レビュー未実施。

`99995de6a` で4台が保持していたblue 491に復帰。元の有償5取引をCLIで再投入し、実PoWのblue 492候補 `d3a0426becacc52ef76d1a0daf5366fceb2285e2e787ca74864781d52b89cf0c793d21b6f46255ee7900d7828d8e2e6a095f5c2b8008e93d3d221c98d9bac827` を生成した。3台のDBのtipに候補が記録された直後、状態の再読込が `unallocated TB1 Court row key` で停止。4台目は候補時刻とノード時計の差による同期待ちで、親を保持。DBのtipを読み取り専用で比較し、追加された8行のうち `BMR1/QF1/1/` のEXEC権利行（識別子12、modelとreservation、bool）が既存のnative事前検査ではBMR1専用scannerに渡るが、Borsh復元では同scannerに渡らないことを特定した。既存の型・キー長の検証を両入口で共有する復元修正 `c7b98cc545763fa7486a4c51e3504f131b6752bf` を追加した。この時点の4ノードの一致とFinalは未確認。

`c7b98cc54` のMac用ノードSHA256 `2e26b822e32c3f1553f4e19d19e4dd4b45425b357529cf945cb875bdb736ca5a`、CLI SHA256 `1f2558f1993efba5da05dc8954213dec7ef1ef45ada18518103c78d9d1ec3888`。両バイナリで埋め込みcommitと認証済みプロファイルを確認し、Mainnet・testnet-12・不一致digestで隔離プロファイルを拒否。旧DB・journalをそのまま起動し、同じ署名済み5取引を含む保存済みPoWブロックを通常のsubmitBlockで再投入した。4台がDAA 245・blue 492の同じEXEC closeを選択し、5取引を全台で照合した。証跡は `mac-devnet-final-calendar/paid-close-b0611f3358ada371ece4864388b6ca565adb6353a95ba650d6e6c3358341e2ad76bf7cfd1254c597166cf67fd3cd0a05ffa83576ba94c8ee7d087e78dad59230-funded-included.json` と `variable-clock/artifact-c7b98cc54.json`。

復元後、4台で通常のEXEC freeze（`TB1SFR01`）、release batch（`TB1REL03`）、certificate（`TB1CRT01`）取引を順次収録した。選択certificateは `9f0b40b2b46b738febb038b71a59fa3f7c47a450798ce8fbc19d4b783502d405545b50b1ef7c7ab9b41a8e40275c625eca186b4217e61ef66b8b43d1433c90ae`（DAA 249・blue 501）。4台の証跡は実行領域の `EXEC-d3a0426becacc52e…-TB1{SFR01,REL03,CRT01}.json`。操作者スクリプトのファイル名がAPFSの上限を超えたため、ファイル名中の親IDをその全バイトから計算したSHA256で置き換えた。元のClose、親、取引参照はそのまま使用し、追加ブロックを出さずblue 502・DAA 250で有償slot 0のSmolLM2を実行した。

実SmolLM2の初回計算は122.273秒。D=2の正規targetで自然当選し、Claim `822fe2a3f32c1b9c978c26d8fac68815bb792016036a116e231fc00d88eb2b0f62a4a159664b8400b26443f95fba01eceaa76c83d04a34c67d1ca9932d405d84`、attempt `67ed6462dd70e9d5d650cd55c9c52f75f73b21d8d49a170758df0f11c5341f08`、実Ticketとトレースを保持した。Originalの初回PoW候補 `2c0e4ec4d62d82e45abc27b3b6212c8e3d344a90ac2c9d377f60105cebe04899657bbf8b78587969d59e1ef23bb36a6dbb5718d307d0c1bd1e2834bbf042f5e6` は `QF1 liability differs from accepted contract` で選択されなかった。供給者のBondのBMR1 sequenceは1で、申請したlot 492は誤り。4ノードの認証済み親stateを照合して次のlot 2を確定し、同じClaim ID、attempt、Ticketを使用する再提出を開始した。照合記録は `mac-devnet-final-calendar/four-node-supplier-lot-before-original.json`。

資料供給者のlot 2で署名し直した実SmolLM2計算は、初回のClaim ID、attempt、Ticketを含む計算bodyと完全に一致した。最初の除外候補に由来する受付済み取引キャッシュが再提出時に残った一方、4台の4入力はすべて未使用だった。既存DB・同一バイナリの通常再起動後、lot 2の4取引をDAA 250・blue 503のOriginal `0919afb3a6f002960d162cf17cac68495c4ba4d29f8d2c9f35fa286890544a31691b39d0f042574d1d2cc9cd23cc116ab63bf16e1218b593bf714dfae1f14b01` に収録し、4台で選択を確認した。証跡は実行領域の `mine-*-supplier-lot-2-packet-included.json`。PANEL準備でClapの全体出力形式と出力ファイルのIDが衝突するため、CLIだけの修正 `f5b6e2bd8ea08633ef0c583702834e7d63c6cf02` で個別出力を `--output-assignments` に変更した。PANEL close境界blue 504の直前で台帳を保持。

4ノードのCLIによるPANEL intake照合も成功し、blue 504で選出すべきOriginalが上記Claim 1件だけであることを確認した。証跡は `mac-devnet-final-calendar/four-node-first-original.json`。CLIで旧 `--output` の別名を加えると全体オプションと衝突することを実行で確認したため、別名を外した `cc5d81ee2769bf52b2665eee5077ecfce6302a73` をビルドしている。ノードは `c7b98cc54` のまま、blue 503で保持。Final・PALW実ブロック・MOE3決済・POSITION配分はこの時点で未確認。

CLI `cc5d81ee2` はビルドと `prepare-tb1-panel-assignments --help`、公開網・不一致pin拒否を確認。ノードは `c7b98cc54` を継続使用。PANEL close `7c21f5a0e96d03b1adabd904b284a13b0ea55075ecd2fb29a6d3b47a7ac623e078e51eedcf590f53ad956a89753c61473d5728880cf21ddbb7891c924f9461cb` をDAA 251・blue 504で4台が選択し、通常のfreeze・release・certificateを収録。PANEL certificateは `646bd9bd1fb073feb79ff6129f5c07b2d24c083f573366c886ee25bbfdaa64667c5861c7711b0fe9708115fea24bb7147191c2a97dfe9c11f6e8b15e1f5040ca`（DAA 255・blue 513）。DAA 256・blue 514で、台帳で選出された1席の実SmolLM2再実行を開始。証跡は `mac-devnet-final-calendar/resume-panel-cli-cc5d81ee2.log` と `variable-clock/artifact-cc5d81ee2.json`。

PANELで選出された席はBond :2。実SmolLM2完全再実行でOriginalの計算body・Ticketと一致し、G14 marker `1f4bc2ddae45f7265b9266d09bb18a599bef4f6becd785368db7532bdd558b89fdbf52d1bf35d9abc0ef670f8e61975a5a02917e9ba3c282ddfc77efc627a2e4` を生成した。候補 `fa10c997a52bf47345b09dbd5d722eaecf3c9b3dc9e61b63ab353dab51d366473493a9a13c00e2eb0a036eb624700897b43fcdb83714cd12eac33872b00c50f5` は必須の `G14LOT01` 同意をCLIが出していないため通常のBMR1検査で拒否。CLI `79866b9cf8ed07adce052a04ebadc55558b662b8` は同じ台帳から責任条件を取得し、選出席と独立Bond所有者の署名を別の有償carrierとして同梱する。ノードは同じ検査を適用する。台帳はDAA 256・blue 514で保持して再提出を待つ。

選出席とBond所有者のG14責任同意を含む3取引をDAA 256・blue 515の `d3097e5593a0ed7a844ff687d85aeccd053d91446ffb06c0dba869302ffe314324e106086600e4f77422d61a9185434a5092921efcb0a00d1957b8c4267762bd` に4台とも収録。再計算body・answer・G14 markerの一致を確認した。Finalの3取引はDAA 257・blue 517の選択ブロックに入ったが、DAA 258時点でFinal receiptは存在しなかった。ノードの `prepare_fow1_success_final` が署名済み事後Court契約でも旧Original期限で早期復帰し、coinbaseにFinal markerを積まないことが原因。隔離Devnetで台帳の事後Court契約を既存の `final_from_disclosure` に通すノード修正 `2352dcdb5a3a422fde20005a0c4e34c00b16fe4f` を追加した。再提出用の3入力は先の3取引の未使用changeで、4台で照合した。再提出では採掘許可前にテンプレートのcoinbaseに正規Final markerがあることも検査する。現時点でFinal成立は未確認。

### 2026-12-04　隔離Devnetの有償Finalと高速な再開点

同じ4 DBを保持し、Final再提出の署名済み3取引をheartbeatの通常経路から収録した。先の検査は汎用 `getBlockTemplate`（algo 6）のcoinbaseを見ていた。Final markerは `heartbeat_adapt_block_template` がその後に設定するため、汎用RPCでは3取引の同梱を確認し、選択された実ブロックでmarkerと3取引を再照合した。Mac用ノードは `2352dcdb5a3a422fde20005a0c4e34c00b16fe4f`、SHA-256 `8ae752fdf63c19194ef91d26089dd0aa73d7b9b9c48d16674b85bb4e30e0ffc4`。有償CLIは `79866b9cf8ed07adce052a04ebadc55558b662b8`、SHA-256 `64d204c803007f2e9e31a430c3986c201739f24e3bf295ba5a9d1cdf29a7f588`。この工程で新規コンパイル・DBコピーは行わなかった。

同じClaim `822fe2a3f32c1b9c978c26d8fac68815bb792016036a116e231fc00d88eb2b0f62a4a159664b8400b26443f95fba01eceaa76c83d04a34c67d1ca9932d405d84`、元Ticket `5a0db2c0ca989562ebe6b6efa4eb9d3186a33b5e6b174a7399f98ce9d664fc12`。Finalブロック `39c4e2d6164281815406edd07d06115192ea3aace5257f52b169aeab28e7511e828c4bfe852c7a3908afdf3cc4df1d83ae35bf4ccadc7299c241c89018dfa3e4`（DAA 258、blue 519）。その直後の選択子 `3978409fed4d7fa6c1a566193ec46e438a39951884e6be4d69112319e881d298be6389e0e7547cad987a1feb4e0bc0e1d8e34c60c8c0b3454b04c9a46cd568c4`（DAA 259、blue 520）で、4ノードのFinal receipt、元Original、G14承認、選出actor・duty、親PALW state root、UTXO commitmentが一致した。Final markerは `7eb8c7e5675877df1c6e772087f8eb0a9d0f4972cde305fd6295ac19be081673f6affe9e656bce1a80856b1e98ec867a7d0985eec6dfd55b738852980782d247`。証跡は `mac-devnet-final-calendar/four-node-final-*.json`、`resume-final-native-heartbeat.log`、`variable-clock/blocks.ndjson`。Original選択からFinal選択まで1,883.231秒、G14承認選択からFinal選択まで1,110.452秒。再起動・診断を含む実時間。初回復旧境界から4台の照合完了まで6,196.400秒。事後Courtの3,783 DAAはFinalの前提待機に使っていない。

RFC-0020 §4に従い、DAA 26,000の直接初期化の代わりに、正規ブロックで進んだ同じ早期発効プロファイルと4台の保存済みcheckpointを再利用する。manifestから初期Bond・隔離資金・SmolLM2のclass opening・初期委員会を組み立て、固定プロファイルはDAA 12〜40に発効境界を持つ。容量表はmanifestと認証済み経済設定から解決し、難易度・blue・累積work・成熟・epoch・pruningの履歴は各DBに保持する。後継結合、MAD2の認可、資本割当、担保・使用資金の確認は上記の実台帳証跡に基づく。初期manifestに置いたBond、初期資金、SmolLM2 class openingについては、その初期値を検証済みとし、通常の新規登録・資金移転・公開網のDAA 26,000までの履歴の検証には算入しない。通常速度は0.012314 block/s・0.006157 DAA/s、現行genesisのDAA 24〜40の高速区間は0.878360 block/s・0.439180 DAA/s（71.33倍、同区間で換算した待ち時間の98.60%短縮）。

同じDAA 259の4台で元FinalのMOE3原資テンプレートを事前検査し、現行 `MOE3SRC1` の申請を受理、候補の宣言subsidy 444,562,014,000 sompiを確認した。検証時の選択ブロックやPOSITION残高への変化はない。この事前検査は実原資・受賞・決済の証跡に算入しない。

再開用の `scripts/drills/paid_devnet_resume.py` を追加。保存済みの4 DBを使い、genesis・設定のpin、選択headerとPALW・UTXO commitment、累積work・難易度・pruning point、TB1・モデル・資本・市場・手数料UTXOを同一tipで再読する。DAA 259で実行し、4台一致の結果を `mac-devnet-final-calendar/resume-checkpoint-daa-259.json` に保存した。現行profileの発効、TB1初回復旧、SmolLM2のartifact bindingとMAD2有償認可、開設済み市場、active Bond、有効な非coinbase手数料入力を確認。資本割当申請20,165,333,013 sompiは発効予定DAA 1,452で、DAA 259のeffective assignmentとselected epoch allocationは空。今回の再開点を資本割当の成熟証跡には算入しない。

同じgenesisの100倍設定区間を連続した32選択ブロックで個別に計測した。blue 297〜329の24.329秒で1.315302 block/s・0.657651 DAA/s、通常区間比106.81倍、換算待ち時間99.06%短縮。手続間の保持や再起動を含む全区間の倍率とは別に、継続生成時の実測として `mac-devnet-final-calendar/variable-clock/rates-steady-blue-297-329.json` に記録した。

4台で同じ姿勢のFinalから作成した `MOE3SRC1` を起点に、既存バイナリの標準BASE producerへ、既存Bondの所有鍵と台帳で確認した別手数料UTXOを指定した。2026-12-04 17:45:30 JSTに通常の抽選を通ったalgo 6ブロック `d9498f318e5c74fcb14221c7d9e53c5b42f05a4930195a118d62770fbf9d5d841bc038e46e21d0dba7610cfb87ff0d084d1d60d68eb112e83218bec7de932eb2`（DAA 259、blue 521）を4ノードが選択。元Final専用の宣言subsidyは444,562,014,000 sompi。通常の署名済み受賞3取引を同じ親へ提出した。これは報酬原資の選択と搬送の証跡であり、受賞ブロックの選択とは別に計測する。

4台の選択headerがcommitするBMR1状態から、元Claimに対するMiner Bond :0とPanel Bond :2の責任lot 2を照合。双方の予約上限と残額は1,778,248,056,000 sompi、契約の元期限はDAA 15,492。Panelの責任行のactorはFinal receiptの再実行承認actorと一致し、Lotは両方ともheld。証跡は `mac-devnet-final-calendar/four-node-responsibility-3978409fed4d*.json`。

受賞候補 `bdba633768aedd8151714176a64d65755e80eb0a29256f0f2bd10e13ffef7858fb2d9f03b1d285d2399203b175b3f702d696eb477b75cacd12ed0cf7c7566663` を2026-12-04 17:49:07 JSTに実生成。4台で元原資の子として本文を取得したが、選択枝では `MOE3 source subsidy already allocated` により除外。原資ブロック自身のBASE claimの実エスクローは320,084,650,080 sompiで4台一致。旧候補はV3 R-capでworker予算全体を留保するため、専用宛先を持つだけではMOE3のcoinbase出力が生じない。4台の選択は同じ原資 `d9498f318e5c…`、DAA 259。Ticket消費receipt、MOE3決済、POSITION増加は未確認。候補生成を受賞実績には算入しない。証跡は `mac-devnet-final-calendar/four-node-first-award-refusal.json` と4台の `node.log`。

候補ソース `01f389661beeb989eeaf032d363fede599a799e7` は、認証済み隔離profileの正規受賞候補で、原資が元仕事専用スクリプトに結合され、同じFinal・原期限・未使用予約・Courtの検査を通った場合に、原資自身の記録済みエスクローとskip carveを控除したworker予算だけを受賞のcoinbaseへ割り当てる。テンプレートと検証が同じ計算を用い、役務や元の承認・成熟・支払い条件は保存する。通常網では既存の留保額を使用する。既存の親固定producer運用を認証済みDevnetにも適用し、再起動後は同じ原資に対する署名済み3取引がテンプレートに揃ってから1回の採掘を許可する。`retry_award_with_candidate.py` に再開手順を準備した。既存build.rs実行ファイルで候補full commitを確認。候補のコンパイル・動作検証は未実施、起動中候補のSHA-256は `8ae752fdf63c19194ef91d26089dd0aa73d7b9b9c48d16674b85bb4e30e0ffc4`。

候補 `01f389661` は撤回。選択枝の `palw_dns_retirement_v1` は未発効で、発効済みoverlayのworker枠72%は実エスクロー320,084,650,080 sompiと同額。未使用のworker残額がないため、この案はビルドしなかった。旧原資の予約は保存する。

後続候補 `de7225394f6f939813c403d88eb72e67620a4c61` では、認証済みpaid Devnet限定で、新規原資ブロックのcoinbaseを `MDVSRC01` と元Claimに結合する。原資ブロックの正規BASE workと親状態の有効な元Finalを検査し、同じ原資からBASEの別作業報酬を予約しない。直後の選択子が同じ元予約・同じ原資スクリプトでMOE3受賞を検証する場合に限り、そのworker枠を使う。旧原資、全既存エスクロー、通常網、Final・責任・成熟・消費の規則を変更しない。ユーザーからMac Studioの隔離ノード1本のビルド許可を受け、同候補のfull commitを既存build.rs実行ファイルで照合後、`cargo build --locked --offline -j 3 -p kaspad --bin misaka-rfc12-private-node --features private-integration-clock --timings` を開始した。CLIは既存の `79866b9cf` を使う。

旧producerは受賞候補の除外後に通常BASEブロック2本を生成した。停止直前の4台一致のfull hashは `4af29913a9469f37e5aec32109359d190d5aa80b5aef6d8fb2e0ec94028d2fa1a31f84345004f4d1d893d5ceab8bf1d4b494a612e4de1df21d7cb359c10b6d79`（DAA 260、blue 523）。この位置で新規受賞receiptがないことと、旧原資・同じFinalが選択履歴にあることを確認した。保存済みDBを通常終了。新候補では親固定運用を使う。証跡は `pre-marked-source-common-tip.json` と `pre-marked-source-stop.json`。

保存済みOriginalと正規G14の再実行結果をJSONから独立に再照合。4つのroot、各要素数 `[97, 2, 64, 99]`、回答、元Ticketが一致した。Bond :2の再実行の観測時間は123.298秒。`mac-devnet-final-calendar/mine-*-supplier-lot-2-result.json` および `replay-*-responsibility-{result,timing}.json`。

`de7225394` のMac隔離ノードは既存targetで9分41秒、終了0。バイナリSHA-256 `27176e4469c0ff755e4a88df9732cf628c3173a293cd6d269d067b4480566770` と埋め込みfull commitを照合。隔離devnet-1の元manifestを受理し、mainnet・testnet-12・変更pinをローカルの起動前検査でそれぞれ終了1と確認した。証跡は `build-de7225394.log`、`build-preflight-de7225394.log`、`profile-27176e4469c0ff75.json`、`marked-artifact-de7225394.json`（すべて `mac-devnet-final-calendar/`）。

候補 `de7225394` で元4 DBのDAA 260・blue 523を同じcommitmentで再開。4台が2026-12-04 18:14:58 JSTに通常生成されたalgo 6の専用原資 `e90fc834f4ad54dba0a088813db1935822e6b4133a4dbbd692ed412a97adcd36f69ea1ac8f0714f8027e9474226410ea2b1e5ca4b713296d7b3e2b600ea4c155`（DAA 260、blue 524）を選択した。元FinalのClaimを `MDVSRC01` で照合し、このBASE作業について別の報酬Claimが作られていないことも4台で確認。証跡 `marked-moe3-source-de7225394.json`、`marked-source-no-own-escrow-de7225394.json`。

旧受賞候補に含まれた手数料取引は後の通常ブロックのUTXO受理で元入力を消費していた。新原資への初回送信はorphanとなったため、各元取引の同じ所有者・スクリプトの釣銭3件を4台で確認して署名し直した。3件のmempool受付と、汎用テンプレートに3件すべて・同じ新原資・worker出力320,084,650,080 sompiがあることを照合し、同じ親でPALW採掘を許可した。証跡 `four-node-award-marked-fees.json`、`marked-award-template-*.json`、`marked-award-stage-ready.log`。この時点の原資出力はテンプレート上で検証した値。

2026-12-04 18:17:34 JSTに、同じFinalと新原資を使うalgo 6の受賞候補 `6e40b78a64a0a067ab2306a91f6f3d3f9d15c851edb512bb0ae0446e49cb8acd03da0e1592aa3f14befc7f0d0ecd0d444fbab5d2d942e1de627180985a94122d` を実生成した。4台で同一本文を取得し、原資重複割当の検査を通過した。4台とも `FOW1 export awaits settled-anchor maturity` で選択枝から除外した。4台一致の選択は専用原資 `e90fc834f4ad…`、DAA 260、blue 524。再採掘許可ファイルは退避しており、同じ候補の再生成は停止している。証跡は `marked-award-refused-6e40b78a*.json`、`marked-award-settlement-ready.log` および各ノードの `node.log`。

元Final直後と現在の選択親がcommitするFOW1仕事receiptを4台で開き、当該G14 Finalと結合した仕事のsettled-anchor基準値がどちらも0であることを確認。4台の現在値も0、次ブロックの有効深度は30、休止判定はfalse。受賞receiptなし、市場の実準備金・minerのPOSITIONはともに0で、元Final直後から変化なし。現行の `SuccessFinal` の公開G14分岐は仕事receiptへ基準値を書き込むが、実装済みのsettled-anchor加算箇所へ接続していない。heartbeatのDAA進行だけでは加算されない。受賞時の検査は `moe3_award.rs` の `check_anchor_maturity` で、事後Court 3,783 DAAの経過とは別の条件。元Ticketの一回消費、選択枝でのMOE3決済、POSITION配分と再消費拒否は未実証。

保存済みcheckpointの再開検査に `--award-claim` と `--award-work` を追加。4台の親state commitment、kernel aux commitment、元G14 Finalへの結合を照合し、受賞receiptとsettled-anchor値を読み取る。現在の選択点で実行し、未成熟の資本割当とepoch配分を `--require-ready` が引き続き終了1で報告し、存在しない仕事も拒否することを確認。証跡は `four-node-award-anchor-clock-de7225394.json`、`resume-checkpoint-award-clock-de7225394.json`。

候補 `ebf9a3030037ed22d88fed733e725611d37adb83` で、元隔離genesisのDAA 261以降に受理した後続G14成功Finalを正規のsettled-anchorカウンター・ringへ一度ずつ計上する。元FinalとDAA 260までの保存済み履歴に遡及せず、新規Finalの基準値は自分の加算後に記録する。受賞に必要な深度30、G14承認・Courtの条件および公開網の合意規則は維持する。Rust構文の解析、`git diff --check` と既存build.rsによるfull commitの照合を実施。ユーザーから当該候補の隔離ノード1本の追加ビルド許可を受け、同一targetで `build-ebf9a3030.log` に記録を開始した。

後続の正規G14手続と資本成熟に必要な初回ROLEを進めた。既存4台でblue 543を保持し、4席ともROLEの私的交換記録16件が揃っていることを確認。blue 544・592・616の各VSS区間を正規ブロックで進め、各境界で公開訂正packetの有無を確認した。blue 642・643で署名済みReady 16件すべてが4台の同一選択枝に入った。証跡は `role-vss-entry-543.json`、`role-vss-phases.log`、`four-node-role-ready.json`。blue 664からの汎用テンプレートには、blue 702限定の署名済みROLE freeze取引が先行して入った。取引を `role-freeze-staged-blue-664.json` に保存し、同じ手数料入力で期限内に再掲できるようblue 664で生成を保持した。

`ebf9a3030` の許可済み隔離ノード1本のビルドは9分41秒、終了0。SHA-256 `88cf6413df1e1bb48c2cfd4c32a84fa2c786aa6003be53c4321aa7438bee7345` と埋め込みfull commitを確認。起動前検査でdevnet-1の同じmanifest・genesis・params・schedule IDを確認し、mainnet・testnet-12・誤pinを拒否した。blue 664で、4台のネイティブROLE Ready cutと全4 dealer適格を再照合し、後継の鍵結合用4入力とepoch-start用1入力を確保済みと確認。証跡は `profile-88cf6413df1e1bb4.json`、`four-node-role-ready-cut-664.json`、`four-node-role-successor-fee-preflight-664.json`。

稼働切替の最初の試行では、旧BASE producer向けに保存していた候補のうち起動時の手数料照合を通る入力がなく、3台のobserverを正常終了した。現在のROLE進行はBASE producerを必要としないため、同一4 DBをheartbeat構成で起動した。早期取り込み防止のため、保存済みROLE freezeの手数料行1件だけをローカルworker起動構成から一時保留。署名済み取引と元設定の両方を保持する。証跡は `g14-anchor-fleet-ebf9a3030.log`、`g14-anchor-fleet-heartbeat-only.log`、`g14-anchor-fleet-heartbeat-only.json`。

候補 `ebf9a3030` の4台で保存済みDAA 329・blue 664の選択headerとstate commitmentを照合。元G14 Finalの仕事receipt、基準値0、現在のアンカー値0、受賞receiptの不在を再確認した。切断した1 peerは既存の隔離P2Pへ再接続し、同じ台帳上で進行を再開。予定のblue 702・DAA 348で元の署名済みROLE freeze取引を取り込み、4台でブロック `d8959f4c07c5f8a0d87c4f83b3ad4330137c02292e2bbb19a418e487b502c2b594743da9ff6ead8a536cccc2d2cb757b4f6285e9460a5ad050ca054c03c6d85c` を選択した。次headerがcommitしたfreeze行と4 dealer適格のmask 15を照合し、保留していたローカル手数料設定を復元した。証跡は `g14-anchor-resume-original-final-ebf9a3030.json`、`four-node-role-freeze-block-702.json`、`four-node-role-freeze-state-702.json`。

ROLEの実行窓で `TB1SFR01`（blue 730）、`TB1REL03`（731）、`TB1CRA01`（732）を4台の選択枝に順に入れた。旧補助readerはROLE行の読み取り時に `unallocated TB1 Court row key` を返したため、4台のheaderがcommitするaux rootを再計算して、後継割当 `2b6e55ec56e0cb6e47d941dc7bf3799101c758157a943d91f80f27fca3021aeb74b74f37ce7dcd15dca084541cc5e6ffc7dd910b0c92a749e77c63b150a3419c` とBond席 `:3, :0, :2, :5` を照合した。既存CLIの正規possession・owner署名を使って4鍵結合をblue 734〜737で受理し、blue 738のcommitmentで4台の `TB1KEY02` 行と署名済み取引の本文が一致した。証跡 `four-node-role-TB1*.json`、`four-node-generation-2-selected.json`、`four-node-generation-2-operational-keys.json`。

旧委員席0・1・2の後継認可 `TB1HCR01` がblue 738で選択され、次headerのaux commitmentから署名済み証明packet・後継authority・元委員からのedgeを4台で照合。既存の復旧取引の釣銭を使ったepoch startをDAA 395・blue 796のブロック `3c2d3c4846aca39573208d17b9cd443049db485a5d6465bce3251a28691bb237664bffe28ecb30378ed644a7bbb3a5125260bca192302ec68a9e3385af630428` で受理し、後続headerの第2世代handover行を4台で読み取った。証跡 `four-node-generation-2-certificate.json`、`four-node-generation-2-handover.json`。

第2世代の既存非coinbase手数料候補を4 workerで各16件照合し、重複のない60件をReadyとfreeze・release・合流制御向けにステージした。署名日程上、次のPANELの最初の境界はblue 860、EXECの最初は1,012。blue 859・DAA 427でPANELの私的交換記録16件ずつが全4席に存在することを確認し、既存CLIでReadyを搬送する手順を起動した。証跡 `four-node-generation-2-worker-fee-inventory.json`、`generation2-worker-fees-staged.json`、`generation2-panel-ready.log`。

### 2026-12-04　既存4ノード隔離Devnetでの受賞・決済再開

- 同じ Mac Studio の `devnet-1` を保存済みDBと署名journalから再開。稼働ノード `ebf9a3030037ed22d88fed733e725611d37adb83` の SHA-256 は `88cf6413df1e1bb48c2cfd4c32a84fa2c786aa6003be53c4321aa7438bee7345`。既存CLI `79866b9cf8ed07adce052a04ebadc55558b662b8` の SHA-256 は `64d204c803007f2e9e31a430c3986c201739f24e3bf295ba5a9d1cdf29a7f588`。実行には既存の認証済みgenesis限定G14アンカー計上を使う。`resume_generation2_role.py` は署名済みのローリング日程と既存CLIを使って次のROLE取引を搬送する。
- 第2世代PANELのReady 16件が4台の選択枝に収録された。DAA 477・blue 959で、元Claim `822fe2a3f32c1b9c978c26d8fac68815bb792016036a116e231fc00d88eb2b0f62a4a159664b8400b26443f95fba01eceaa76c83d04a34c67d1ca9932d405d84` と元Ticket `5a0db2c0ca989562ebe6b6efa4eb9d3186a33b5e6b174a7399f98ce9d664fc12` の保存済みFinalを照合。Finalブロックは `39c4e2d6164281815406edd07d06115192ea3aace5257f52b169aeab28e7511e828c4bfe852c7a3908afdf3cc4df1d83ae35bf4ccadc7299c241c89018dfa3e4`。受賞に必要な後続アンカーは0/30、受賞receiptは空。元Finalは資本配分反映前に成立した。台帳でSmolLM2のMAD2認可と開設済み市場を照合。割当20,165,333,013 sompiの昇格予定はDAA 1,452、effective assignmentとepoch配分はともに空。証跡は `mac-devnet-final-calendar/first-award-resume-blue-959.json`、`four-node-generation-2-PANEL-ready.json`。
- 通常の参照速度は0.012314 block/s・0.006157 DAA/s。既存のMetal nonce探索とネイティブPoW検証を使った連続区間は1.315302 block/s・0.657651 DAA/s（106.81倍、待機99.06%短縮）。元Finalまでの実測は上記6,196.400秒。選択枝での受賞ブロック、決済ID、POSITION増加量、受賞実時間は未成立。
- DAA 702・blue 1,409 の4ノードの親state commitmentから、元Claimの `G14CLK01` と `G14SVEC1` を照合。元Original受理DAA 250、事後申立の終端4,041、専有Court処理枠の終端12,489（当日を含む）、資料・責任の原期限15,491、資金期限33,013。現行規則では後続の激突しない新規有償登録はDAA 12,490以降。資本割当反映だけでは受付可能にならない。証跡は `mac-devnet-final-calendar/four-node-award-service-clock-1409.json`。
- 正規ブロックによる再開区間blue 980〜1,223は243ブロック、122 DAA、226.598秒。1.072385 block/s・0.538399 DAA/s、参照DAA速度の87.44倍、換算待ち98.86%短縮。第2世代ROLEのReady 16件と予定blue 1,382のfreezeは4ノードで収録を確認した。証跡は `mac-devnet-final-calendar/variable-clock/rates-resume-blue-980-1223.json`、`four-node-generation-2-ROLE-ready.json`、`generation-2-role-freeze-included.json`。
- 署名済みローリング日程のEXEC受付上限をCourt枠の終端と照合。第37世代のEXEC release開始DAA 12,488は現行のCourt枠内。次の適格候補は第38世代（EXEC closeはblue 25,652、release開始はDAA 12,828）。これは署名済み日程と現在の枠からの算定で、選択枝での資本・枠・受付を登録前に再照合する。元Claimの受賞成熟は別に同一枝で確認する。
- 第2世代のfreezeから、短縮freeze証明、正規release batch、ROLE選出参照を既存CLIで順に収録。第3世代の選出4席の鍵を登録し、前任席1・2・3の証明とepoch startを4台で照合。第3世代はDAA 735・blue 1,476のブロック `efdb294c088b1cf07fc2e2eea95682f80a425fe17b818781692e3ab2a0738689fd5ee62ff32e53b3cbac90f2a26f9500baa583abae6431e3db87f2666cbd9046` で開始。2件の使用済み釣銭は、同じ所有者の4台一致の未使用出力に署名前に差し替えた。証跡 `four-node-generation-3-{selected,operational-keys,certificate,handover}.json`。既存のループバックRPCとPoWのみで、`advance_role_to_epoch.py` を第3世代から第38世代までの境界付き実行として起動した。
- 新規SmolLM2仕事用に同じartifactとtokenizerで1 byteの別入力 `A`（語彙ID 49）を準備。旧供給者lotの2入力を使い回さず、既存CLIで同じ隔離供給者の受取先に各2,200,000,000 sompiの新規応答UTXOを作成。各手数料250,000 sompi。DAA 966・blue 1,937で4台一致し、commit済み責任台帳で2入力が未割当、次の供給者lotが3であることを確認。証跡 `four-node-next-supplier-response-inputs.json` と `next-supplier-fund-*-sent.json`。登録時には新しい選択親で再照合する。
- 第3世代から第4世代への正規ROLE引き継ぎを自動手順で実走。旧契約のReady・freeze・短縮freeze証明・release・後継選出・4鍵・前任3署名を選択枝で扱い、第4世代がDAA 1,075・blue 2,156の `ecb1ddbdeaed1ddeab383c9b8623e91b11ef741002ef0479a016b0f1b0e1b7eb9aa6c8735fb5d6d503ec58e0357451670e07946ca7cc002d60f6b8c80dd8d7ed` で開始。one-block親commitmentの照合と再起動を伴わない搬送は `four-node-generation-4-handover.json`、運用計測は `role-advance-3-through-38.log`。第3世代の連続426ブロックは403.054秒、1.056930 block/s・0.528465 DAA/s。照会間隔を短縮した後続区間は別に測定する。

### 2026-12-04　保存済みFinalからのPALW受賞を再照合

4台の選択ヘッダー `30ff9f254d3c02896d5b44b9064529197fb1fc2eff3fe6754c7ba0e3555774d5b57d5945d756804c92083e1c2e00072ab19a2ab509549abb1068ce061d3da276`（DAA 5,305）で元Claimの受賞receiptは空、後続アンカーは0/30。SmolLM2の資本割当とepoch 7のモデル配分は有効。配分残高162,282,917,590,560 sompi。元登録の資金期限はDAA 33,013。既存producer手数料候補16件は使用済みで、同じ財布で4台一致の非coinbase候補16件を確認。元Original用の原資テンプレート照会は成功。実原資の生成や受賞の証跡には算入しない。

親commitmentに結合する元ClaimのMiner・Panel責任lotは、両方とも `held=false`、残額0。元契約の事後申立終端は4,041。解除済みの元lotを維持中として示すことや、遡って同じ期限を変更することはできない。RFC-0011は新G14 profileにも各効果が要する成熟を維持し、RFC-0015 §2は受賞時の成熟検査を要求する。実装は同一受賞遷移で `Fow1CertifiedPaymentV1::check_anchor_maturity` と予算消費・出力計上を実施する。RFC-0015 §5の決済frontierは別の条件。現行profileの30を削除してよい根拠は確認できず、heartbeatはアンカーを増やさない。コード・設定・台帳は変更せず、受賞ブロックとTicket消費は未成立。証跡 `original-award-recheck-5304.json`、`original-award-funding-and-bonds-5305.json`、`original-award-source-preview-5305.json`。

4台の同じDAA 5,305で、元EXEC close・Original・Finalの3ブロックが現在も選択枝にあることを確認した。元Ticket `5a0db2c0ca989562ebe6b6efa4eb9d3186a33b5e6b174a7399f98ce9d664fc12` のslot 0に結合されたepoch 0の予約はopenかつlive。報酬予約444,562,014,000 sompi、予算消費は全項目ゼロ、予約・Claim・attempt・workのMOE3消費行はいずれも不在。予約の `reuseNotBefore` は965、排他的失効境界は33,014。これは元予約が残る証跡であり、別に0/30の受賞成熟と解除済み責任lotの制約が残る。根拠は `mac-devnet-final-calendar/original-ticket-unused-at-5305.json`。

4ノードの履歴ヘッダー（DAA 4,041〜4,043）がcommitする親状態を開き、両責任lotの実解除を特定。DAA 4,042・blue 8,089のヘッダーでは親のMiner :0・Panel :2のlot 2が各1,778,248,056,000 sompiで拘束中。直後のblue 8,090のヘッダーがcommitする状態では両方が0・held=false。解除を取り込んだ選択ブロックは `e4b71dbb27f0697ee60ad411c45664943d61e79a6eef0d2c25aa35a9cea7063f1b5d8293ed8c722f954e83732a5cdc92124b152a23b4ce38269be8c90bc8824c`。証跡 `mac-devnet-final-calendar/original-bond-release-boundary-4042.json`。同じ選択枝のアンカーカウンターは正方向に単調増加し、現在0のため解除前にも後続アンカーは成立していない。既存の責任予約は同じClaim・役割の契約行がある場合に再予約を拒否する。

### 2026-12-05　新規有償G14契約の受賞・経済成熟・Court共有容量

採択した候補1・3・4と通常ネットワークでのG14アンカー計上を、[RFC-0004](docs/rfc/0004-fow1-execution-and-ticket.md)、[RFC-0009](docs/rfc/0009-court-and-claim-final.md)、[RFC-0011](docs/rfc/0011-gate-c-and-consensus-credit.md)、[RFC-0014](docs/rfc/0014-exec-schedule-and-capacity.md)、[RFC-0015](docs/rfc/0015-dag-blocks-and-settlement.md)、[RFC-0016](docs/rfc/0016-position-market-and-rewards.md)および対応ADRに反映した。後続深度30は新契約の受賞条件に使わず、経済側の隔離検証値として扱う。受賞へ合意weight、frontier、EXEC creditを直接付与しない。既存の署名済み契約と解除済みlotは元状態で扱う。

| 接続順 | 実装入口と検証 |
| --- | --- |
| 1 | `config/params.rs`、`palw_tb1/exec_registration.rs`、`palw_tb1/moe2_exec_close.rs`で新しい受付版、policy digest、署名、共有暦の発効を結合する。旧設定・旧wire・旧予約のreplayはそのまま検査する。発効値と搬送・経済深度はネットワーク単位で固定する。 |
| 2 | `qf1_terminal_court.rs`の`SuccessFinal`と`transition_builder.rs`の認証差分をつなぐ。G14成功Finalの一回帰属、元Final位置、有効な後続認証の投影をrootに含める。旧アンカーに依存する席・Bond・vestingの経路と、新しい正規G14経路を検証する。 |
| 3 | `moe3_award.rs`の`apply`と`utxo_validation.rs`で受賞・原資拘束の原子遷移を実装する。元Miner・Panelの両lot、元期限、親と適用中のCourtを再検査する。既存の即時役務支払・市場反映を新契約に適用する前に成熟へ移し、通常spend・redeem・exportを全入口で照合する。 |
| 4 | `palw_winner_service_vector_fold_v1.rs`、`palw_court_capacity_fold_v1.rs`とCourt搬送で期限別枠を予約・消費する。旧exclusiveの保証を既予約として反映する。最遅の適格申立を含む全段階を検査し、満杯・DAA飛越・undo/redoを比較する。 |
| 5 | `palw_bond_budget_v1.rs`の`release_due`とTicketの状態記録をつなぎ、新契約の未受賞失効・予約解放を一回化する。同じ候補のCourt優先と期限境界、保持・責任の連続性、再送拒否を確認する。 |
| 6 | 同じ候補版の4ノードで正常Claimを複数連続受賞させる。保護期間が重なること、未成熟の支出拒否、正規成熟後の一回決済、後発反証、restart・reorg・archival/pruned IBDを照合する。検証commit、候補バイナリdigest、Claim・Ticket・Final・受賞hash、実測を記録する。 |

この改訂で確認したのは規範文書間の参照とソース上の接続点。実装・発効・新契約の実台帳検証は未実施。旧隔離Devnetの元Ticketおよび解除済みlotはこの変更で復元しない。

2026-12-05　実装に着手。新規有償HEX64 v5のEXEC署名本文にpolicy digestと受賞期限上限を追加した。v4の署名本文・規則は維持し、v5の受付は会計・Court容量の接続まで拒否する。Originalからv5条件を保存し、正規G14成功Finalの一回帰属と同じfoldに、選択位置付きの新契約アンカーと元Claimからの逆引きを追加した。旧認証時計とは別の名前空間を使い、snapshot取込み時に連番と元Finalへの結合を検査する。Rust構文と差分を確認。型検査・回帰・実ノードの検証は未実施。

同日の追記。原資templateと受賞foldの双方からv5の元Final・受賞期限・元Miner/Panel責任lot・未決Courtの検査を呼ぶ。受賞foldは親と適用中の両方を検査し、拘束原資の遷移に未接続のv5は拒否する。次の接続は `moe3_award::apply` の原資拘束と、`utxo_validation.rs` のUTXO差分。実際の受賞、4ノード受理、型検査は未確認。

2026-12-05　v5の受賞foldに、元Ticket・予約の一回消費、受賞receiptと拘束原資を同じ可逆差分で記録する処理を接続した。v5では役務支払queue・POSITION市場・EXEC creditを受賞時に更新しない。元quote、原資の出力額と報酬外残額、役務の宛先と金額を保存する。専用coinbase出力はgenesisと元jobに結合した通常支出不能スクリプトで作成する。RPC・producer・CLI・受賞検証で版を照合し、PQ出力の例外を専用の発効境界とcoinbaseに限定した。復元時は拘束行と元Final、受賞、原資、役務を照合する。専用スクリプト、ネットワークとslot結合、発効前後と通常tx拒否の回帰を追加。Rust構文と差分を確認済み。v5の受付、Court共有容量、Ticket失効、経済成熟後の決済、型検査と4ノード実証は未完。

2026-12-05　v5の未受賞権に、Original時の受賞期限索引、成功Finalによる元契約内での期限短縮、受賞と排他的なExpired記録を接続した。期限の次の選択点で通常の予算掃引と受賞検査に先行して、未使用報酬を現行会計窓と該当する元epochへ戻す。Court予約・資料保持・BMR1責任lotは各自の処理を続ける。復元ではPending・Consumed・Expiredの排他、期限・予約・元Finalとの結合を検査。未使用報酬の一回返却、受賞済み枠の拒否、予算差分のundo/redo回帰を追加した。Rust構文と差分の確認まで。Court共有容量、v5受付、対象回帰の実行と4ノード実証は未完。

2026-12-05　v5用Court共有容量に、EXECの予約順で未使用のマーカー位相を割り当てる処理を追加した。従来のcompute/transient Mass・検証量・保持stock検査は継続する。旧専有契約は保護中の競合を拒否する。予約行をOriginalへ付け替え、通常Court搬送と供給者の予約候補をその位相に限定する。復元時に容量行・所有者・位相の競合を照合し、重複窓と旧契約を対照にした回帰を追加した。現時点の位相はDAAで表した搬送機会であり、実ブロック包含の保証は別途必要。最遅の適格反証、選択枝での実際の枠供給、優先度と時計条件の検証が残る。v5の受付は停止中。Rust構文と差分を確認した。

2026-12-05　v5の設定境界、署名側とEXEC closeの契約導出を接続した。genesis、経済深度、裁定時計・搬送暦、資料・分割反証・容量の採用値をpolicy digestに含める。Court枠の幅はDAAが1点ずつ進む仮定から外し、通常mergeset上限以上の幅を確保する。経済状態のRPCは、受賞位置より後の有効G14アンカー、事後Courtの終端、safe frontierを照合する。拘束原資の支出は引き続き不可。型検査の初回はメモリ計量の新規フィールド漏れと失効行の所有権エラーで終了101。両方を修正し、同一キャッシュで再検査した。現行Macプロファイルの2 DAA/役務単位は新しい共有暦を満たさず、v5発効値はまだ設定していない。

再検査は終了0（2分03秒）。対象はMac隔離ノード `misaka-rfc12-private-node`、`tb1-ready-fixture`、CLI `misaka`。型検査ログは `/private/tmp/misaka-v5-mac-check-1796435894.log`。同じキャッシュで合意coreの対象回帰を開始した。実ノード・署名・DBの操作は行っていない。

2026-12-05　統合回帰の最初のコンパイルで、v5試験のHash64参照・供給者枠のテスト呼出し・従前のDevnet規則追加に追随していなかった2件の明示的なfixtureを修正した。同じキャッシュに対する合意core回帰は再実行中。旧v1/v2 manifestと公開設定を保持し、隔離v3 manifest `7d3492493fdbb7aa498a9b92f6035a67369a914466359a36c0ae82abd6a2001f` を公開v2入力から再現した。v3のみ共有Courtの2位相と経済深度30を設定し、搬送期限を合意上のDAA増分上限に合わせて算定する。事後申立幅3,783 DAAは既存値を引き継ぐ。v3の4席に新規DB・journalのパスを割り当て、元のモデル登録データと席鍵を再利用する構成を `../mac-devnet-v5/local-nodes.json` に保存した。v3の起動、DB作成、署名は未実施。元の4ノードの状態と旧証跡を保全した。

2026-12-05　旧DevnetのEXEC作成スクリプトがCourt hard値12,239とquote幅32,768を固定していたため、v5用の作成手順を分離した。候補ノードの起動前照会に、検証済みv5の署名時計・受賞発効境界・搬送周期・資源上限を含める。v5用EXEC作成は4ノードでgenesis・params・scheduleを照合し、元Finalの最終DAA、Court hard、資料・責任の保持範囲を正式に読んでquoteと登録の終端を算出する。資本割当の照会対象もv3のpremineに結合する。Pythonの算出と不正境界の拒否、差分を確認。合意coreの回帰コンパイルはPID 70572/70573で継続中（ログ `/private/tmp/misaka-v5-mac-regression-1796436173.log`）。この時点のv5起動・署名・受賞は未実施。

2026-12-05　v2とv3 manifestの公開鍵ブロックおよびSmolLM2 class openingがバイト一致し、manifestの版・隔離nonceが異なることを照合した。v3側では同一の公開モデル入力だけを準備し、既存DB・署名journalの複製や起動を行っていない。旧ノード／CLI／照合バイナリはAPFS cloneで保全。旧ノードのSHA-256は `88cf6413df1e1bb48c2cfd4c32a84fa2c786aa6003be53c4321aa7438bee7345`。読み取り専用の起動前照会で旧バイナリは保存済みv2のgenesis・params・scheduleを再現し、v3を拒否した。回帰は同じcargoジョブを監視中。

2026-12-05　合意coreの対象回帰8件が成功（失敗0、6319件対象外）。署名契約版、Court枠、拘束出力、未受賞失効と予算差分の巻戻しを含む。候補commit `a0817360e8cbbd226a7d31db9b23f335c8ecd706`。既存のbuild.rs実行ファイルが同じ40桁を解決することを確認し、Rust 1.93.0／aarch64-apple-darwin、Cargo.lock SHA-256 `f15ae74bdcd56a6520679f3b94476b66c5951375baa769286c7d435aa0b8e92d`、既存targetで隔離ノード・CLI・TB1補助ツールの単一ビルドを開始した（ログ `/private/tmp/misaka-v5-mac-build-1796438810.log`）。v3の起動前検証と、既存のMetal nonce探索を使う隔離時計の準備手順を配置した。まだv3時計の初期化とノード起動は行っていない。

2026-12-05　v3のpredecessor計画が新manifest内と一致することを確認し、4席の既存運用鍵から署名・EXEC・PANEL・ROLE・SCHEDULEの公開情報を読み取り専用で再導出した。全席で保存済みの公開鍵・commitmentと一致。鍵ディレクトリのsymlinkは既存のcustody検証が拒否したため、v3の0700ディレクトリに鍵ファイルだけをAPFS cloneした。署名記録・役割のロック・資金状態・台帳は複製していない。v3のloopback連絡先を準備し、候補ビルドを引き続き監視する。

2026-12-05　候補ビルド完了を待つ起動前照合ジョブを開始。完全commit、バイナリSHA-256、v3 manifest pin、3,783 DAAの事後申立幅、共有Court設定を照合した後にのみv3専用時計を初期化する。旧バイナリを与えるとcommit不一致で拒否し、v3のsummaryと時計は作成されないことを確認した。既存の4台起動手順とMetal探索を使うv3起動に、既存loopbackポートがすべて空いていることの検査を追加。旧4ノードは稼働を維持しており、v3は未起動。

2026-12-05　候補ビルドは終了0、所要10分25秒。検証commitは `a0817360e8cbbd226a7d31db9b23f335c8ecd706`、MacノードSHA-256は `0c542b8f936f6c6d6cb8612d8c9b736a12cb1db1dc1992a4dc4405676221d63e`。読み取り専用の起動前照会で、隔離v3のgenesis、consensus params・schedule、新契約の発効DAA 40、Courtの2位相と各180 DAAの搬送帯、3,783 DAAの事後申立幅、経済深度30を取得した。証跡は `../mac-devnet-v5/manifest-summary.json`。同じ合意coreをリンクした照合例で、同じgenesis・params・scheduleと前任params IDを確認した。

旧台帳の4ノードは切り替え直前に同じ選択DAA 5,305・block・PALW state root・UTXO commitment・再構成した親状態を返した。同期フラグはいずれもfalse。RPC観測を `../mac-devnet-v5/v2-before-handoff.json` に保存してから旧4ノードを正常停止し、元DBと署名journalを保存。同じloopbackポートで隔離v3だけを起動した。最初の起動はPythonモジュールの参照パス不足でノード起動前に終了し、既存drillのパスを指定して再実行した。新genesis・Bond outpointと既存4席の鍵から未署名の後継結合を作成し、初代・ローリングROLEの未署名カレンダーを容量検査した。

2026-12-05　v3の4台でgenesis・params・scheduleのRPC照合が完了し、最初の正規heartbeatを4台が受理した。低DAAの複数のfork境界では通常P2Pの再接続が入り、遅れた場合は検証済みのcoinbaseのみの同じブロックを4台の隔離RPC内で再搬送した。再搬送は `allowNonDAABlocks=false`、同じgenesis・params・scheduleと直前の親を検査して行う。この実測をPALW受賞のP2P伝播証跡には含めない。CLIのSHA-256は `5ffb063eea095fda0680f0e27879055aadcaafd1cc577be1d999cdbcd3597c6b`。

配分の季節条件から、epoch 0の割当が有効化される最短DAA 1,452に28 DAAの予算形成余裕を置き、未署名の初回EXEC closeをDAA約1,480／blue 2,962、EXEC公開をDAA 1,483、PANEL公開をDAA 1,489に設定した。初回復旧受付はDAA 40～102、初代の役務終端はDAA 1,630。旧カレンダーをこのgenesisで署名しておらず、初回のROLE交代前に受賞へ進める構成。配分が実際に有効になり、必要な予算と原資があることはEXECを署名する時点の選択台帳で検査する。

2026-12-05　v3がDAA 40／blue 81の同一選択ブロックに到達。DAA 20〜38は35.779秒、1.006 block/s・0.503 DAA/s。旧4台の通常観測値との比較で81.71倍、同一進行量の待機時間を98.78%短縮した。初期の起動・接続待ちとfork再接続を含むDAA 0〜40は361.784秒、17.96倍。証跡は `../mac-devnet-v5/variable-clock/rates-to-40.json`。v3のtreasuryと独立した手数料UTXO 8件を4台で確認した。

初回のCLIパッケージ指定に `paid-devnet` が欠けていたため、署名前に引数検査が停止した。同一commit・同一キャッシュを用いて22.29秒で作り直し、CLI SHA-256 `1cd4dda7b58d6480a332befabe6f4e03bab23a0eb7ffb85b3c2f62af089ec859` と稼働中のノードのSHA-256が同じことを確認した。前任の署名鍵4本をgenesis内の前任planと照合し、鍵のみ新しい保管先へ配置した。前任0・1・2席の署名で通常の初回復旧を実施。復旧取引 `2ce88d929c864fca5231670aaf0ab93622fb8f6476fadc0f38e834bf4a06b20642b42a88b0327971a0ec29f897765dc537da513ba97bd1c0d4588bc89eaff269` はDAA 40／blue 82の選択ブロック `20a3fe4a1b98a1f37a6635eec3d260d499910750ac563c74b09e4c8b307d455290dd4d22e70dfe9f7cd8a92b63e922af1470b569c3dcb886104cca5387bd61a4` で4台一致。直後の子から復旧receiptを全台で照合した。証跡は `../mac-devnet-v5/four-node-funded-recovery.json`。旧署名journalの行は持ち込んでいない。

2026-12-05　隔離v3のSmolLM2 artifact bindingをDAA 41で収録し、子のDAA 42で4台のcontainer rootを確認。MAD2の4席の担保同意と委員会登録はDAA 43の選択ブロック、3席の正式YESはDAA 45の選択ブロックで収録し、DAA 46の4台で有償FOW1認可と開設済み市場を照合した。資料供給者の返信と参照用に独立した2出力、TB1 worker用の手数料権限60件も4台の台帳から準備。証跡は `../mac-devnet-v5/four-node-genesis-container-binding.json`、`four-node-mad2-enrollment.json`、`four-node-model-yes.json`、`four-node-supplier-response-inputs.json`。候補coreにリンクしたネイティブ照合で、同じSmolLM2 tokenizer、入力ID 19556、96 token frame・最大生成2 token、四Root構築に使う99葉、20,089,560 bytesの当選時予約量を確認した。実推論・G14・Finalの証跡とは別の事前検査である。

v3専用の有償carrierペーサーは、要求取引がmempoolにあり、4台のgenesisと選択親が一致している間に、親のheartbeat時刻から計算した通常の1区間を進める。取引指定つきの採掘許可は維持する。commitmentが親状態を指す照会では必要な子ブロックも通常生成してから台帳状態を確認した。

2026-12-05　SmolLM2の割当20,165,333,013 sompiはDAA 48／blue 97で4台一致、epoch 0受付・epoch 2反映予定、正規昇格境界DAA 1,452を台帳で確認した。旧4席由来の後継鍵については、4件のOwner結合carrierと各釣銭を同じ選択枝で照合した。手数料と認証済みVSS連絡先を読み込むため同じ4 DBで再起動。DAA 50／blue 101の選択ブロック・PALW・UTXO commitment・親状態が再起動前後に一致した。子のblue 102で4席の結合、genesis、初代assignment、EXEC・PANEL・ROLEのround IDを4台の親状態から再構成した。証跡は `../mac-devnet-v5/four-node-capital-assigned.json`、`four-node-initial-key-carriers.json`、`four-node-bound-after-reload.json`、`four-node-initial-operational-keys.json`。

2026-12-05　初回PANELの私的VSS記録を4席×16件で照合し、公開境界まで既存Metal探索と正規heartbeatを使って進行した。DAA 100〜400の300 DAA／600選択ブロックは541.555秒、0.554 DAA/s・1.108 block/s。旧通常観測比89.97倍、待機時間98.89%短縮。始点・終点の選択ブロックとコミットメントは `../mac-devnet-v5/variable-clock/rates-daa100-400.json`。これは資本配分・VSS境界への進行区間である。

2026-12-05　DAA 1,480／blue 2,961でSmolLM2の有効配分と共同PREPAREDを照合した。EXEC登録はv5本文4,439 bytesの符号化時に `Limit` で拒否され、署名・登録前の同じ選択点を保持した。原因は `exec_close_carrier.rs` の搬送長上限と符号化長一覧にv5の固定長が欠落していたこと。両入口を修正したcommitは `6f20e6edd89fbd066fc09f55eeb9088f5d1e6291`。同じキャッシュでノードと有償CLIを再ビルド中。PANEL・EXECのReady証跡と既存DB・journalを保持し、ビルド後に同じ点から再開する。

2026-12-05　修正版commit `6f20e6edd89fbd066fc09f55eeb9088f5d1e6291` のノードSHA-256は `259c9795f2ee6476b98439527d3a87fa28523c9147a76a4e536d9c80296c4654`。保存していたDAA 1,480でv5 EXEC登録を収録し、EXEC freeze・release・certificate、実SmolLM2計算、Original、PANEL certificate、選出1席の完全再実行、G14成功Finalを成立させた。FinalはDAA 1,492、Claim `b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc`。4台の同一選択点による証跡は `../mac-devnet-v5/four-node-final-b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc.json`。受賞用source templateと独立した手数料入力の事前照合は完了。source producerはclass `f1c563...623c8` の当該epoch機会不足で待機中。PALW受賞ブロックとTicket消費は未確認。

2026-12-05　有効配分を持つSmolLM2を通常producerへ指定し、同じFinalの原資候補 `ae7e377b8b1b7bd8510b11fb5fbebb2257f4bac51cff5c8391c918ca85bddc2b767cdf1a76bae8856e2fa4d397c868755924dea0997aaf318bebe9d0aaabe4c2` が自然当選した。body検査がcoinbase本文の拘束スクリプトをPQ標準外として拒否したため、選択枝への収録は成立していない。v5発効時の固定された拘束スクリプト形状を本文にも受理する修正commit `711464ad2809258a86ce59c4f9b0eb26267140d6` を追加した。発効前・別スクリプトの拒否を回帰対象に含める。元Claim・Finalと4 DBは保持し、同一キャッシュで候補を再ビルド中。

2026-12-05　coinbase本文の修正版 `711464ad2809258a86ce59c4f9b0eb26267140d6` はビルド成功、ノードSHA-256 `a77668c20032d5ec0e2d8135696b50252698471dd9de6a9dc3f38ba766a4b2a0`。発効境界の対象回帰は `kaspa-consensus` の既存テスト全体のコンパイルでEVM featureに依存する未解決import、既存型推論とPurpose網羅漏れにより終了101。対象テスト自体は未実行。ログは `/private/tmp/misaka-v5-custody-regression.log`。

同じFinalに対するSmolLM2 source候補 `8e8cc05c2a6cad545dc81a02ae720121a83db56c1246133ee95a13b90477ed862ca38ed1dfe6bbda0c83ecda9da58897d6c0e7722d0df6c646c7d2a74ee9c0c9` はbodyを通過したが、隔離sourceが要求するBASE workと一致せず選択枝から除外された。BASE sourceの合意foldはそのworkを新規Claimとして計上しない一方、producer事前検査は新規Claim用のモデル機会枠を要求し、資本未配分のBASEを停止していた。producer側に、隔離Devnet・BASE・機会枠拒否・親を固定したsource要求に限定し、元Final・Ticket・責任・原資を通常APIで検査してから残りのproducer資格を再検査する修正 `0453206c88f89e241879504a5639070638ea9e12` を追加し再ビルド中。BASEの抽選・署名・sourceの合意検査は引き続き実行する。

2026-12-05　修正版 `0453206c88f89e241879504a5639070638ea9e12` のノードSHA-256は `3322b52212a05c7bc695e5f49730b6d43c0faf6edbfb0299f2d26cc1025542a0`。BASE原資ブロック `5972e50e02976b694d1f9130f704c07262d2eccca64f363da42ba2a8b643395f7375397796e02ec6c97aed734fc8167d5663a80349d5230620e6001e016fe1b3` は4台の同一選択枝に収録。元Finalの受賞carrier 3取引を収容した自然当選候補 `63b3b3119af5d8f0631cb79afa929e13e57a72881b66497f59222e62fe980a19073ed9f371e2bd4fb55178e55a968d98060c54a3a723d20df5e8d7bf45a2127b` の処理後、4ノードは状態再読込の責任期限不一致で停止した。4台受理・Ticket消費は未確認。原因は新契約で保存したCourt責任期限を復元時に旧契約のOriginal期限から再計算していたこと。署名済みPost-Final Court時計、Final subject、資金attemptの所有関係を照合する修正commit `2fe9a6db08c8fecacd777605c8486ad8045ab3f0` を作成し、同じDBとビルドキャッシュで再開準備中。旧契約の検査は維持する。

2026-12-06　受賞候補本文を4台のDBから読み出し、同一のcoinbaseと署名済み受賞3取引が存在すること、3取引のIDが送信記録と一致すること、選択親が上記BASE sourceであることを確認した。元Ticketは `50c545cba5deada7e72077af81e3e110d19257a3179bff7996cb5b964de9b069`。候補はDB上にあるが4台ともまだ非選択。証跡 `../mac-devnet-v5/saved-award-candidate-four-node-before-reselection.json`。責任期限修正版 `2fe9a6db08c8fecacd777605c8486ad8045ab3f0` はビルド成功、ノードSHA-256 `b9d90e844c850cdd9a6aa8069ae3add21e2f528d8e6e186dee043e299eb9bf1e`。同じ4 DBで再起動できたが、PALW tipは候補、virtual選択親はsourceというクラッシュ途中状態が残り、親状態の厳密照合でテンプレート生成が保留された。保存済みdeltaを使ってvirtual親の状態とrootを再構成する修正、旧テストのfeature条件・型・Bond分類修正、責任期限の復元回帰をcommit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` にまとめた。対象回帰を実行中。

今回の専用BASE sourceのマーカー、source workを新規Claimに計上しないfold、機会枠のproducer例外は `is_paid_devnet()` とprivate featureに限定される。一方、元Finalに結合するsource template・原資スクリプト・通常合意検査は公開経路にも存在し、公開側は `public_source_active` の有効化条件を使う。今回の成功を公開ネットワークで同じBASE例外が使える根拠にはしない。

2026-12-06　4台に残っていた候補を変更せず、各ローカルRPCの `submitBlock` で再提出した。4台ともsuccessを返し、`63b3b3119af5d8f0631cb79afa929e13e57a72881b66497f59222fe980a19073ed9f371e2bd4fb55178e55a968d98060c54a3a723d20df5e8d7bf45a2127b` を同一選択枝に採用。元々候補本文は4台に伝播・保存済みで、今回の再評価は各台への明示再提出で行った。正規heartbeat子 `08619274ebb54352ad3248d5815ea1ba413f5ae6f93e6fc9872206fe1dd4492f0c2126ed3950f6d8c6324cb6ff233f940de50754f9ce9d800951e5e128484d7d` の同一親状態で受賞receipt、元TicketのworkConsumed、再消費templateへのAlreadyConsumed、原資 `320084650080` sompiのcoinbase UTXO拘束、経済成熟0/30、G14アンカーordinal 1を確認した。MinerとPanelの元lotは各 `1778248056000` sompi以上でheld。Final DAA 1492、受賞DAA 1494。Court時計に結合されたlot終端はDAA 1457619で、3,783 DAAの申立幅より長い採用済み搬送・責任時計に拘束される。証跡 `../mac-devnet-v5/four-node-deferred-award.json`、`../mac-devnet-v5/four-node-responsibility-08619274ebb54352ad3248d5815ea1ba413f5ae6f93e6fc9872206fe1dd4492f0c2126ed3950f6d8c6324cb6ff233f940de50754f9ce9d800951e5e128484d7d.json`。受賞後の再起動照合と対象回帰は未完了。

2026-12-06　選択子のstate proofを4台で取得し、署名済み時計の責任offset `1456133`、Original受付DAA `1485`、保存済みCourt責任期限と受賞permitの包括DAA `1457618`、Miner・Panel lotの解除境界DAA `1457619`、同じFinal subjectを照合した。証跡 `../mac-devnet-v5/four-node-award-signed-clock.json`。同じ選択点でMiner bond予算表示も4台一致し、受賞後window reward `1084731314160` sompiを記録した（`../mac-devnet-v5/four-node-award-budget.json`）。この値には当該受賞以外の予約も含まれるため、単独の受賞額として扱わない。

2026-12-06　commit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` の `kaspa-consensus` 非EVM既定featureで対象テストバイナリがコンパイルされ、coinbaseの拘束出力・発効境界回帰 `deferred_custody_output_requires_coinbase_and_its_own_fence` は1件成功、終了0。従前の未解決import、型推論、Purpose非網羅のコンパイルエラーは解消。ログ `/private/tmp/misaka-v5-integrated-custody-test.log`。同commitのMacノードを単一cargoジョブでビルドし、受賞後DBの再起動照合を準備中。

受賞参照の詳細: EXEC close `da9922334b43cd57cc32f2a608e08196163497871285bdca9167277ccde0c8d86423f06504fdc2d08ffdc9024e1d2a5a8b82f55c5b7057f91879c8a93cd376db`、G14承認 `1e2e3210b6f8d29ae57f5bba7893d99f9fd4715fadf0684733d0214f233f4d45132c4546234ebafafc50b961e32533097bce7fbe4ae9d75400b6c62eec2f5626`、Final marker `e3de08913166ee255bac8a3c6ffcd149afaf16327ef20761ca660d8311b528e10f3b7684b101def2e66b17b1cc562a9609e350868eb5d799b2748368c23b9757`、拘束原資outpoint `2569fdd90f71ba552c6b2026f94d5bcf7477e3ac28dfb364343b0ae6f3e44ca0e5fce236d406d62bd65ac394c95cd6f6550885e581ea5d4c59e2e6efb24e1094:0`。Final記録完了2026-12-05 20:33:51 JSTから候補再提出による初台受理2026-12-06 01:23:51 JSTまで実時間約4時間50分。この間には不具合解析、ビルド、停止・再起動を含む。旧0/30問題の解消後、後続30アンカー待ちやCourt満了待ちは発生していない。restart deltaとreorg delta、受賞予約再オープンの既存テスト各1件も成功（`/private/tmp/misaka-v5-restart-delta-test.log`、`/private/tmp/misaka-v5-reorg-delta-test.log`、`/private/tmp/misaka-v5-award-store-test.log`）。

2026-12-06　commit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` のMac隔離ノードビルド成功（10分27秒、SHA-256 `ba7940ff7b7ce58b3641b09f3600d6eb4a7d18fe0076db649ef15d15795a910a`）。同じ4 DBとjournalを使い受賞後に4台を再起動し、同一選択子 `08619274ebb54352ad3248d5815ea1ba413f5ae6f93e6fc9872206fe1dd4492f0c2126ed3950f6d8c6324cb6ff233f940de50754f9ce9d800951e5e128484d7d`、PALW受賞ブロック、receipt・Ticket消費、拘束原資、両責任lotと署名済み時計が再起動前と一致することを確認した。証跡 `../mac-devnet-v5/four-node-award-after-restart.json`。新しい責任期限の対象回帰を単一cargoジョブで実行中。

2026-12-06　同commitのcore回帰 `post_final_permit_horizon_restores_signed_clock_and_requires_its_final` は成功（ログ `/private/tmp/misaka-v5-final-permit-test.log`）。同じテストバイナリでsource受付profile、原資scriptと元slotの結合、旧受賞permitの復元、旧原資権利、共有Court位相と旧専有維持、重複窓、未受賞予約の失効を対象とする7件も成功（ログ `/private/tmp/misaka-v5-final-selected-regressions.log`）。実台帳の受賞後再起動時にはcoinbase拘束UTXOも4台で再起動前と一致した。共有Courtのこれらは予約・容量の回帰であり、複数の実Claimの連続受賞実証ではない。

2026-12-06　4台の同一選択点で元EXEC予約ID `b5413ab7401a3ad29d11b15cc9c3240b216a051ff2444c38f3fceccf342feafbe2d3da8d49976c59611b051899c9237b8ce05cd18f495dd5aeeeaf6a8af65834` の `claim-budget` 行を照合した。署名済み予約上限 `444562014000` sompiのうち、受賞receiptと拘束UTXOに等しい `320084650080` sompiがconsumedに計上される。証跡 `../mac-devnet-v5/four-node-award-reservation-consumed.json`。同じ選択状態のCourtマーカー予約は4台一致で周期2・位相0・幅180 DAA、位相1は未予約（`../mac-devnet-v5/four-node-court-marker-reservations.json`）。位相の空きだけでは全資源を確保した別Claimの実受付を証明しない。同commitのCourt service vector回帰8件は全成功（`/private/tmp/misaka-v5-court-capacity-full.log`）。

2026-12-06　共有Courtを追加照合。既存の合意遷移回帰 `claim_court_admission_workspace_v2` 10件は成功し、複数slotの資源予約、過負荷拒否、割当、delta適用・巻戻しを確認した（`/private/tmp/misaka-v5-court-admission-transitions.log`）。これらはv5共有マーカー指定の実Claim受賞を示さないため、v5位相指定で2 slotを同一transitionに予約し、3軸容量・位相重複・delta replay/revertを検査するテストを追加して実行中。既存受賞Claimや署名済み期限は変更しない。

実装範囲の監査: `moe3_award.rs` のv5拘束出力は通常scriptが `OP_FALSE` で終わり、`moe3_deferred_award_status` は経済条件の計算結果と別に `spendable: false` を返す。今回の受賞・拘束と再起動実証は成立しているが、成熟receiptの生成と成熟後にこの出力を一回だけ解放・支出する正規経路の実証には使えない。支出・経済成熟後の実証は今回の対象外であり、公開前の別途検証を要する。RFC-0014 §共有容量とRFC-0015 §11.3にある複数の実Claimの並行・連続受賞および境界試験も今回の1件の証跡では証明されていない。

2026-12-06　受賞後・再起動後の同一state proofで、元Claimに紐づく `G14ANCH5` が各ノードに厳密に1行、対応する `G14ACLM5` がordinal 1であることを確認した。証跡 `../mac-devnet-v5/four-node-award-g14-anchor-unique.json`。これは本Claimの実台帳上の一回計上を示し、後続reorgやIBDの全経路を実ノードで実証したものではない。事後Final関連の元lot、反証とreceipt、契約境界、credit復元の既存回帰5件も成功（`/private/tmp/misaka-v5-post-final-extra-regressions.log`）。

2026-12-06　v5の周期2・幅3を指定する合意予約入口 `reserve_winner_service_vector` の追加回帰 `shared_marker_slots_reserve_capacity_together_and_replay_atomically` が成功（終了0、`/private/tmp/misaka-v5-shared-slot-transition-test.log`）。2つのslotについてstock・3軸serviceと別位相を同一transitionへ書き込み、2枠満了と資源上限の拒否、snapshot検証、同一deltaの適用と巻戻しを確認した。テストのみのcommit `e871dd3ea`。実証に使用したノードは前記commit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` のままで、テスト追加によるノード再ビルド・再起動は行っていない。このfixtureは2つのEXEC slotの予約を確認するものであり、複数の実Original/Claimの受付や連続受賞を示さない。

2026-12-06　4台の過去選択ブロックのstate proofを検証し、Finalブロック `438292f03dbf979885778eacd9b90851cd5b432e8fd2ba1357afbb37543ffced5affda270f16ec2aaab06482954b9880a982546dfd8ae6e93c1b94d8e4cca65d` の適用前後に元ClaimのG14アンカーが0→1件となることを確認した（`../mac-devnet-v5/four-node-g14-anchor-transition.json`）。同様にPALW受賞ブロックの前後で、受賞receipt、元予約の消費permit、原資、拘束の4行が同じ状態遷移で不在→存在へ変わることを4台で照合した（`../mac-devnet-v5/four-node-award-atomic-rows.json`）。予算消費額は別途 `four-node-award-reservation-consumed.json` で4台一致し、合意foldの `consume_exec_slot_reward` は同じtransition builderで実行される。前後state proofから予算行の差額自体を直接証明したものではない。G14承認の復元・reorg、source予約の一回性、旧原資、未受賞失効の既存4回帰も成功（`/private/tmp/misaka-v5-restoration-followup.log`）。

2026-12-06　署名済みCourt時計の下限を実ClaimのEXEC登録資料と4台のstate proofに照合した。実SmolLM2の登録geometry `[97,2,64,99]` は1件859 opening、同時2件で、依存する要求・応答を各座標で逐次収容するため `2×2×859=3436` service turnを要求する。v5の同じ合意profileはperiod 2、DAA幅180で、`marker_calendar` はservice delayを少なくとも360 DAAとし、署名値は361 DAA。したがって同profile・同需要を維持した資料取得の保守的下限は `3436×360=1236960` DAA、実署名のdataは `3436×361=1240396` DAA。3,783 DAAは事後申立幅であり、この資料取得・裁定時計を含む責任lot全体の期間ではない。並行opening 16は依存する逐次最悪ケースの要件を短縮しない。証跡 `../mac-devnet-v5/signed-court-clock-lower-bound.json` と `/private/tmp/misaka-v5-court-clock-bounds.log`（geometry・逐次期限の既存回帰2件成功）。この下限は今回profileと現行規則に限定し、他の採用済みprofile一般の下限とは扱わない。現Claimの署名済み時計は改変しない。

2026-12-06 訂正: 先に「Miner・Panel lot終端／解除境界がDAA 1457619」と記載したのは不正確。これは両lotの元契約上の最大deadlineであり、無条件の通常解除予定ではない。Final `1492` の受理時に `schedule_final_release` は、事後申立幅 `3783` のinclusive noticeまで拘束し、その翌DAA `5276` にMiner・Panelそれぞれのrelease sweepを予約する。受賞後・再起動後の同一選択状態で、この2つのexpiry entryが `5276` にあることを4台の認証済みstate proofで確認した。supplier役割14のexpiry entryは `1457619` に残る。証跡 `../mac-devnet-v5/four-node-liability-release-schedule.json`。sweep時に適時noticeに基づく追完権、未決Court・資料義務、関連reviewまたは未回収の反証がある場合、元契約のdeadlineまたは解決まで保持される。未決がなければ予定境界でrelease可能だが、DAAを進めて実際に解除したわけではなく、今回のGoalは解除を待たない。旧記録の1,456,133 DAAは資料取得・追完の最悪時を収容する署名済み時計として正しいが、正常時のMiner・Panel一律拘束期間ではない。競合する未決義務がlotを保持し、他のreleaseを妨げない既存回帰を含む3件は成功（`/private/tmp/misaka-v5-liability-sweep-regressions.log`）。

2026-12-06　並行受付の検証準備として、受賞済みv5台帳を維持し初代ROLEの正規handoverを実施。blue 3013から、4台の隔離clock更新を受理履歴に沿って再同期した上で進行。64件の私的VSS記録、既存の16手数料入力、署名済みReady 16件を4台の選択枝で照合（`../mac-devnet-v5/four-node-generation-1-ROLE-ready.json`）。ROLE freezeはblue 3172、certificateとrelease batchは作業者が既に正規搬送した取引を4台で照合し再利用、次世代4席の鍵結合と前任3席の署名certificateを確認（`../mac-devnet-v5/four-node-generation-2-certificate.json`）。世代2 epoch startはDAA 1630・blue 3262、block `b2d588d42c1f5d66dec39499fadbd1a721ef5e4a13c752fc8988c560260134659fdc9d7edb0c61a44193e65b5d77a3a780190a70e5a8715e0a033bd2a368ba0c`（`../mac-devnet-v5/four-node-generation-2-handover.json`）。使用済みだったfreeze費用入力は、同じ署名者の選択済みReady釣銭から4台一致で置換（`../mac-devnet-v5/parallel-role-freeze-replacement.json`）。まだ第2の有償Originalは登録していない。

2026-12-06　第2世代のEXEC・PANEL・ROLEについて、同一選択親blue 3263までに4席すべての私的VSS交換が完了したことを各node logで確認した。4台のUTXO照会で一致する未使用のworker費用入力を60件準備し、先のClaim・受賞・資料供給者に割当済みの入力と重複しないことを確認（`../mac-devnet-v5/four-node-generation-2-worker-fee-inventory.json`、`generation2-worker-fees-staged.json`）。並行受付の検証は進行中で、これだけでは第2 Claimの受付を示さない。

2026-12-06　第2世代のPANELおよびEXECの署名済みReady各16件を4ノードの同一選択枝へ収録した（`../mac-devnet-v5/four-node-generation-2-PANEL-ready.json`、`four-node-generation-2-EXEC-ready.json`）。共同Readyはblue 3603の `b4344c4f2ebca455ac61476a96c82f49a7ffcf0216f8bfda75738a8c3e25ebb1b6abb6656f3645de340ee9c02f355752f16ff4ac2cf60faf2d569649c290a60e` に収録し、子の4台でholder maskと元のparent stateを照合した。Python 3.9の整数API差異とmacOS標準LibreSSLのML-DSA非対応は隔離用スクリプトとOpenSSL指定で解消した。

同じ既存SmolLM2 geometryによる2件目の登録は、blue 3641の4台共通選択親 `47d8a5d0abee92be2f452b670c5f0e97c24e93afc651e1599e098821e69de04cd51c937bcc716f4c4bd32d53af5e87d3c21c082e60cc55e133372c99e2ab1eff` で、署名前の通常CLI事前検査が `winner service transient Mass exhausted` を返し成立していない。既存ClaimのCourt保護は維持され、新しいClaimや取引は登録していない。v5の署名済みservice capacityはtransient 239999、実Claimの要求は200460であり、追加のTB1未使用枠も含めた同時容量検査は両需要を収容できなかった。位相1が空いていることと3軸容量が十分であることは別条件である。短縮geometryの試行は、登録済みdecoderまたは資金条件との不一致で容量検査より前に拒否され、容量不足を解消したとはいえない。保存済みの元Claimやその責任lotを変更していない。複数slotの合意transition回帰は成功済みだが、このprofileでの複数実Claim受付は未実証。

2026-12-06　同じ第2世代close候補DAA 1820でのtransient不足を、署名済み需要とTB1予約表から定量化した（`../mac-devnet-v5/parallel-court-capacity-bound.json`）。元の実SmolLM2 slotの署名前reviewでは1 slot 200460、同一geometryの2 slotは400920。Court基礎枠239999とTB1枠260000に対し、既存EXECのDAA [1823,1828) のphase 6・7だけで111852+87072=198924を確保済みである。実装の `future_mass_peak` はこの将来peakを残し、残余Court枠は高々301075、2 slotに対して少なくとも99845不足する。ほかのTB1予約によって実際の残余はさらに小さくなり得る。これは現行の保守的集計方式に対する上界であり、すべての安全な期限別スケジューラで並行処理が不可能という証明ではない。RFC-0014 §新規有償契約の要求する依存関係・期限別の実枠割当と、現在の `remaining_winner_rates` が実施する生存slotのベクトル合算とは区別する。マーカー位相だけを根拠に一律割引したり、TB1の将来義務を取り除く修正はしていない。

2026-12-06　実測profileの数値による回帰 `smol_parallel_slots_require_real_tb1_headroom_despite_distinct_marker_turns` を追加した。先行slotに位相0が存在して位相1が空いていても、TB1 releaseの予約198924がある場合は2件目がtransient不足で拒否され、TB1枠が実際に全て未使用という仮定では同じ3軸需要が受付可能になることを検査する。このtestは現行の保守的実装の安全境界を固定するもので、実際の第2 Claim受付や期限別スケジューラの実装を示さない。関連修正の統合前のため未コンパイル・未実行。今回の関連修正をまとめてから検証する方針に従い、ノード再ビルド・再起動は行っていない。

2026-12-06　共有markerのfixtureを拡張し、2 slotを別々の合成Claimへ付け替えた際の各位相、state delta適用と巻戻しを検査するコードを追加した。実署名Originalの受付を再現するものではない。単一Cargoジョブで2件の追加回帰を試験しようとしたが、変更crateのテストバイナリ生成が約28分継続したため、合意修正をまとめてからビルドする今回の方針に合わせて中断した（終了130）。したがって追加分はコンパイル・実行とも未確認。既存バイナリ、4 DB、journalは変更しておらず、並行実Claim受付も未成立。最初にキャッシュ設定が合わず開始された依存コンパイルも数秒で中断した。`git diff --check` は成功。

2026-12-06　RFC-0014の期限別予約に向け、`consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs` に単一段階の予約部品を追加した。呼出側が保証済み選択系列候補とDAA上下限を明示し、marker・bytes・compute/transient/storage Mass・検証量を各候補で検査する。必要数を確保できない場合は入力を変更しない。候補順・DAA境界・資源不足・原子性の単体fixtureを同梱した。DAAからブロック数を推定しない。これは未接続の部品であり、候補位置の合意上の保証、各stage間の依存、stock、登録順と期限順、既存TB1・旧契約の予約、state deltaと復元の統合は未実装。今回のノードには反映していない。rustfmtと `git diff --check` のみ成功し、コンパイル・テストは未実行。

2026-12-06　期限別予約の未接続部品に複数slot・複数stageのバッチ選択を追加した。各slotの次stageを期限、登録順、slot ID、stage番号で選び、前段の最遅完了DAAと応答間隔・選択blue後継を満たす候補を使う。全段階が確保できた時だけ入力の資源残量へ反映し、途中不足・重複slot・演算overflowは変更なしで拒否する。入力長と反復量は制限する。合成fixtureで優先順、依存間隔と途中失敗時のrollbackを記述した。候補位置の保証、旧契約とTB1予約、保持stock、on-chain状態遷移・undo/IBD、および合意発効への接続は未実装であり、この部品だけで受付可能と扱わない。rustfmtと `git diff --check` は成功、コンパイル・テストは未実行。

2026-12-06　期限別予約部品だけを子moduleとして読み込む軽量harnessで `rustc --test` を実行し、枠不足時の変更なし、選択位置とDAA上限、複数slotの優先順・stage依存、重複slotとdelay overflowの4件が成功した。harness生成・コンパイル・実行の終了0。最初のファイル単独コンパイルはmodule階層がなく `pub(super)` を解決できず終了1であり、親moduleを設けて再実行した。これは当該独立部品の検査で、合意crate全体の型検査や先の2件の統合回帰、実Claimの受付を示さない。独立unitsだけを同一stageにし、依存するunitsは別stageとする制約を明記した。既存nodeバイナリ・DBへの適用は行っていない。

2026-12-06　期限別予約部品に、保持stockと全stageの一括確保を追加した。要求stockをchecked加算・減算し、stock不足またはstage確保失敗時に双方を変更しない。独立harnessでstock不足、成功後の残高、stage失敗時のstockと暦の不変を含め計5件が成功（終了0）。このharnessは合意crateの統合試験ではない。確認した現行 `DeferredAwardPolicy::signed_terms` はCourt時計・暦・capacityをdigestに含み、既存EXEC closeには将来選択位置の保証を表す一覧がない。既存署名の意味を変更したり、DAAから仮の未来ブロックを生成したりして新部品を受付へ接続していない。実台帳での並行受付と復元は未確認。

2026-12-06 訂正: 未接続の期限別予約部品が使う候補位置を `blue` から、固定した親に対する選択ブロックの順序番号 `ordinal` へ改めた。選択blue scoreは飛び得るため、将来の固定blue値を各ブロックと同一視しない。前記「選択blue後継」はこの部品の現行表現としては選択位置の後継を意味する。各位置のDAA上下限、位置が期限内に現れる仮定、reorg時の親固定は依然として呼出側が正規に保証する必要があり、今回生成・仮定していない。独立harness 5件は修正後も成功、合意経路は未接続。

2026-12-06　未接続の期限別予約部品に、親DAAと明示された選択ブロック当たり進行上下限から各ordinalのDAA範囲をchecked arithmeticで生成する処理を追加した。下限0を受理し、実測速度から正の進行下限を推定しない。各位置の容量から既存義務を差し引き、選択ブロックの出現と入力boundsが採択されたnetwork policyに基づくことは呼出側の責任であり、この部品は保証しない。marker容量異常、上下限の逆転、overflowを拒否する。独立harness 6件成功、合意crate・実台帳への接続と検証は未実施。

2026-12-06　未接続の期限別予約部品の候補位置に、totalから通常枠、TB1、既存Courtを各資源軸ごとにchecked subtractionする `PositionBudget` を追加した。どの軸でも既存義務が容量を超える場合とmarker二重予約は拒否する。残余を与える位置生成と、全6軸超過・marker占有のfixtureを含む独立harness 7件成功、終了0。TB1の既存 `Resources` とCourt部品の資源単位・軸順の対応付け、選択状態からの正規な予約読取、連続するclockの保証、合意受付および復元は引き続き未接続・未検証。入力されたbudgetの真正性はこの部品では検証しない。

2026-12-06　新規有償契約のMass受付を、生存slotのベクトル合算から共有マーカー位相のピークへ切り替えた。`winner_exclusive_marker` は分割反証policyの有無のまま残し、専有拒否は共有暦を持たないcloseに限る。CLIの共有Court事前検査は `check_shared_winner_service_vector`、EXEC closeの `reserve_winner_service_vector` は暦があるslotを同じ位相ピークで検査する。compute/transient Massは、共有暦の新規slotについてはそのslot自身と全ブロックを専有する旧予約だけを足す。別位相の既存slotは同じブロックに載らないため合算しない。位相を持たない候補は最混雑の既存turnに載り得るため、そのピークを加える。検証量は生存slotを合算する。旧契約でマーカturnのない行は全ブロックを専有し続ける。TB1の `future_mass_peak` は減算せず、後続TB1予約は `tb1_mass_fits_winners` でCourtの最混雑turnを保護する。6軸の `deadline_calendar` は単位が異なる未接続部品のままで、合意受付には使っていない。対象回帰はソース上の `shared_turns_do_not_sum_mass_and_still_sum_verification` までで、コンパイル・実行・4ノード再起動・第2実Claimは未実施。先行Claimの責任期間中に別Claimを通常経路で受け付ける実証は未了。

2026-12-06　資料要求の搬送位置とCourt搬送の受理が、他の生存予約が持つ主要マーカーを避けるようにした。`court_marker_held_by_other` は、共有暦の行についてはその位相のDAAだけを、turnのない旧行については生存中の全DAAを、所有者以外に対して使用中とみなす。`supplier_marker` と分割反証を含むCourt搬送のfoldは、自分の予約turnに加えこの条件を使う。template生成とUTXO受付は従来どおり `transition_tag_with_split` で1ブロック1主要マーカーを検査する。`another_reservation_holds_only_its_own_marker_phase` は未コンパイル・未実行。

2026-12-06　template選択が、ノード受付と同じ `transaction_primary_tag` で主要マーカーを1ブロック1件に制限するようにした。先に収まったEXEC close・PANEL close・証明書・Original・Panel応答・Court・分割反証・公開Final・MOE3受賞は残し、同じtemplateの後続主要マーカーはpoolに残して次ブロックへ回す。VSS・Ready・releaseは主要マーカーに数えない。分割反証は公開資料と分割policyが有効なときだけ主要マーカーになる。`admission_and_template_share_one_primary_marker_per_block` は未コンパイル・未実行。特定DAAの位相へproducerが再配置する処理はまだなく、空いた次templateへの繰延である。

2026-12-06　`two_overlapping_smol_slots_fit_in_the_remaining_transient_room` を追加した。実測の2 slot（transient 各200460）は、TB1を引いた残余の上界301075に対して別turnなら受付側を通る。この301075は上界であり、他のTB1予約で1 slot分の200460を下回れば2件目は拒否する。空のcloseに2 slotを並べる場合と、位相0が既にある台帳へ2件目を `admit_shared_winner_service` する場合の両方を含む。1 slotを400920に膨らませた需要は同じ残余で拒否する。位相を持たない検査は2件目を足して拒否する。未コンパイル・未実行。4ノードの第2 Claimは未実施。

2026-12-06　期限を過ぎてservice vectorを解放したブロックでも、復元時と同じ `validate_service_vector_snapshot` を通す。turnだけ残る、または同じ位相の重なりが残る解放は受理しない。未コンパイル・未実行。

2026-12-06　Originalが共有予約をClaimへ付け替え、時計を書いた直後にも、復元時と同じ `validate_service_vector_snapshot` を通す。付替え後の所有者、hard、Claim turnが予約と一致しないOriginalは受理しない。未コンパイル・未実行。

2026-12-06　共有暦を書いたEXEC closeの末尾で、復元時と同じ `validate_service_vector_snapshot` を通す。重なる予約が同じマーカーturnを持つこと、Claimへ付けたturnが予約と一致すること、定量行にvectorがあることを、そのブロックの受理前に拒否する。未コンパイル・未実行。

2026-12-06　空いているマーカーturnがないEXEC closeに加え、予約turn外のCourt搬送も、templateが主要マーカーに選ぶ前に外す。award referenceは残す。Finalと受賞が同じ参照を使うためであり、参照自体は主要マーカーではない。未コンパイル・未実行。

2026-12-06　`a_legacy_row_blocks_shared_admission_through_its_inclusive_hard_daa` を追加した。turnのない旧予約はhard DAA当日まで共有受付を止め、その次のDAAからは新しい共有slotを受け付ける。未コンパイル・未実行。

2026-12-06　共有暦を持つslotが一つもないcloseは、書く前の一括検査もCourt容量の読み出しもしない。旧形式のcloseを、共有容量が未設定であることだけで拒否しない。

2026-12-06　一つのEXEC closeに入る共有slotは、stockと資金を書く前に `preview_shared_winner_slots` で全部見る。先行slotの検証量は加算し、Massは別turnのまま、位相は先に取ったものを使用中とする。不足ならclose全体を書かない。`one_close_previews_every_slot_before_writing` は未コンパイル・未実行。

2026-12-06　定量前の旧service windowも、hard後は `qf1_unresolved_post_final_duty` が残る間は新規予約を止める。資料義務が閉じても分割反証かopening exhaustionが残る旧契約を、定量済み予約より先に空き枠へしない。未コンパイル・未実行。

2026-12-06　`shared_admission_accepts_a_free_turn_and_stops_when_the_calendar_is_full` を追加した。旧専有行がある間は共有受付を拒否し、1位相が空いていればMassとturnを同時に通し、period分の位相が埋まった次のslotはturn不足で拒否する。未コンパイル・未実行。

2026-12-06　CLIの共有Court事前検査とEXEC closeの予約が `admit_shared_winner_service` を共有する。Mass、検証量、空いているマーカーturnを同じ順で見る。close側だけ、今書き込んだ未定量のservice windowを既存の旧予約とみなさない。未コンパイル・未実行。

2026-12-06　service vectorのhard後の生存条件を、マーカーturnと同じ `qf1_unresolved_post_final_duty` に揃えた。資料義務、未完了の分割反証、opening exhaustionのいずれかが残る間はMassをTB1との共有枠に残す。資料義務だけが閉じても分割反証の搬送枠を先に手放さない。期限を過ぎたbucket解放も同じ義務が残る予約を消さない。未提出slotに所有者はいないので、資金期限後の失効は従来どおり行う。未コンパイル・未実行。

2026-12-06　templateは、採ったCourt搬送（資料要求・応答・直接反証・分割反証・parameter・terminal）が選択親の予約turn外、または他の生存予約の主要マーカー上にあるとき、その搬送だけをpoolへ戻す。award referenceは残す。EXEC close、証明書、Original、公開Final、MOE3受賞はこのturn制限の対象外で、1ブロック1主要マーカーの繰延だけを受ける。未コンパイル・未実行。

2026-12-06　新規TB1予約のMass検査は、Courtの最も忙しいturnのcompute Massとtransient Massだけを既存TB1ピークに足す。Courtのverification unitsが上限を超えていても、その理由だけではTB1を拒否しない。Court側の受付は検証量を従来どおり加算する。未コンパイル・未実行。

2026-12-06　重なる2件の資料保持は、各予約のbytesを一度だけ足す。`overlapping_claims_share_material_stock_until_the_cap` は、実測の約9.9 MiBを2件置いたあと、64 MiB枠の残りちょうどまでは受け、1 byte超過は予約を書かずに拒否する。未コンパイル・未実行。

2026-12-06　マーカーturnを失ったservice vectorは、再び全ブロックのMassを専有する。共有受付はturnがある間だけ別位相のMassを足さない。`dropping_a_marker_turn_returns_the_row_to_every_block` は未コンパイル・未実行。解放処理自体はturnとvectorを同じ遷移で消す。復元時の `check_winner_stock_snapshot` は、Court slot・stock・service windowの同一予約を二重所有者として拒否し、service vectorの対応も検査する。この経路は既存のcheckpointとpruning carriageの検査に接続済みで、今回その呼び出しを変更していない。

2026-12-06　受賞バイナリ `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` の `remaining_winner_rates` は、マーカー位相に関係なく生存中の全service vectorのcompute Massとtransient Massを同じ残量から引いていた。現行の `service_occupancy` は、共有turnを持つ行のMassを候補のturnへ足さない。検証量は足す。turnを持たない旧行は全ブロック分として残す。この差分は未コンパイル・未実行。停止中の node-1 の最新WAL `000243.log` では、同じ予約が37回とも次の値だった。期限 1457629、turn `(2, 0, 180)`、service vector は close 1480、hard 1454616、compute 92061、transient 200460、verification 45785376306。別の位相は無かった。SST `000242.sst` にも同じマーカーキーが2回ある。これは選択tipの状態復元ではなく、書かれた予約が位相0を持つことの記録である。同じWALの `G14TRCL5` は Claim `b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc` を期限 1457629 と turn `(2, 0, 180)` に結んでいる。`G14CLK01` の hard は 1454616 で vector の hard と一致し、accepted 1485 は close 1480 以上である。`G14VCLM1` は compute 92061、transient 200460、verification 45785376306 で vector と一致する。したがって現行の所有者検査はこの行を壊れた予約として拒否しない。位相1は空いている。2件目は同じ幅180ならこの transient を足さない。検証量は2倍の 91570752612 になる。`live_phase_zero_assignment_admits_the_same_rate_on_phase_one` はこの形を、assigned stock・時計・rate・Claim turn ごと再現し、位相1への同じ rate の受付と、位相を持たない検査の拒否を見る。同じ Claim の搬送は DAA 1820（位相0）では自分の turn であり、DAA 1980（位相1）では外れる。最新WALでは期限 1457629 の `G14SSLT1` が37回あり、値は `Some(Claim)` に版タグを付けた66 byteである。`G14SWIN1` と `G14CSLT1` は0回なので、所有者検査は割当後の stock 経路を通り、版なし stock としては拒否しない。未コンパイル・未実行。

2026-12-06　`two_shared_slots_reserve_when_only_one_slots_mass_fits` は、実測の1 slot分のtransientしかない容量へ、共有カレンダー付きの2 slotを `reserve_winner_service_vector` で書く。合算すると拒否される需要は、書込み前に拒否する。未コンパイル・未実行。

2026-12-06　先行ClaimのCourt hard 1,454,616は、Original受付1,485に採用プロファイルのhard 1,453,131を足した値である。`deadlines` は `hard_until = accepted + policy.hard`。公開テンプレートの原時計は notice 3,799、data 6,872、reexecution 128、filing 1,144、adjudication 8、inclusion 32、hard 12,239、単位2 DAA、slack 256、supplier delay 1である。v5の `configure_deferred_award_duty` はマーカー周期 `180 * 2 + delay = 361` を新しいサービス単位にし、data・filing・adjudication を `ceil(原期間/2) * 361` で伸ばす。dataだけで 3,436 * 361 = 1,240,396 DAAになる。reexecutionは3倍の384、inclusionは周期360へ上げる。合計hardは 4,799 + 4,012 * 361 = 1,453,131。1,485 + 1,453,131 = 1,454,616。materialとliabilityは原時計のhard超過分3,002を足し、1,485 + 1,456,133 = 1,457,618。予約キーの1,457,629は資金期限であり、このhardではない。マーカー暦が実際に要求するのは単位361以上、inclusion・filing・noticeが周期360以上であることだけで、6,872 DAAのdata期間を約181倍する必要はない。ただしこの長い時計は既にgenesisの合意パラメータと先行Claimの署名期限に入っている。ここで式を戻すと既存DBの再生と先行契約が別プロファイルになる。今回の検証ビルドではこの式を変えず、先行期限を維持したまま第2 Claimの受付へ進む。

2026-12-06　型検査と対象回帰。`cargo test --locked -p kaspa-consensus-core --lib` は HEAD `e871dd3ea09f7ed55d0462391cbeb045df4e9673` を期待commitにして実行した。作業ツリーは未commitの差分を含む。`live_phase_zero_assignment_admits_the_same_rate_on_phase_one` を含む11件は各1 passed、失敗0。初回の試験コンパイルは `candidate_carriage` の試験が兄弟モジュールを `super` で参照して失敗し、`super::super` に直したあとの再実行である。`cargo check --locked -p kaspa-consensus --tests` は、templateのタグ参照を8 byteの値にしてから成功した。exit 0、dev profile、1m10s。`cargo build --locked --release -p kaspad --bin kaspad --timings` は exit 0、13m59s。成果物 `target/release/kaspad` の SHA256 は `2f8ccb49e5b6b99c790e67aa8f96734d4070614c2896d0a10a901c3bcc4034d7`。このバイナリは `--print-paid-devnet-genesis` を持たない。4ノードの起動入口 `misaka-rfc12-private-node` を `--features private-integration-config` で release した。exit 0、12m21s。SHA256 は `1cd4c88bba3cb1240d77b4fc06a99a9a5b9db43f56fb5e46d165fc76ac38de94`。`--print-paid-devnet-genesis` の consensusParamsId は `ac6dc59b62a722e139aae09801d998d2a0bb299854213fc230afe8bb50107322`、schedule は `c572b29d820b48e0fa8c36fe7bb11ce77ef442306de1ee52a66d195a431b6e92` で、既存devnetのcheckpointと一致する。時計は hard 1453131、単位361、幅180、周期2。4ノードを既存DBでこのバイナリから起動した。4ノードともRPCのconsensusParamsIdとscheduleが一致し、選択sinkは `47d8a5d0abee92be2f452b670c5f0e97c24e93afc651e1599e098821e69de04cd51c937bcc716f4c4bd32d53af5e87d3c21c082e60cc55e133372c99e2ab1eff`、virtual DAA 1820で、checkpoint-3641と同じである。選択tipの状態carriageは4ノードとも state root `4758635c16acd236056318b2fc7ecfdc1827d1f4f9928ddc87e3180c6d78c752e8f8fa8d23e175aed5cb486aa709a1e9a7c7bae9babbf5451f3dd4df4d08a57f`、389,398 byte、header DAA 1820、blue 3641。node-1のcarriageには先行Claimの行が各1件ある。`G14CLK01` は accepted 1485、notice 5275、hard 1454616、materialとliability 1457618。`G14SVEC1` と `G14VCLM1` は close 1480、hard 1454616、compute 92061、transient 200460、verification 45785376306。`G14TRCL5` と `G14TRSV5` は期限 1457629、turn `(2, 0, 180)`。`G14SSLT1` はそのClaimを指し、`G14HARD1` は 1454616。第2 Claimの受付は未実施。`misaka` を `--features paid-devnet` で debug ビルドし、exit 0、8m00s。既存の登録要求（parent は sink `47d8a5d0…b1eff`、preparation `b4344c4f…90a60e`）に対する `register-paid-hex64` は、Court容量の前に `paid HEX64 registration differs from the registered decoder or funded terms` で終了した。exit 1。台帳への提出はしていない。decoderの `max_new_tokens` は2で、保存要求の decode limit 1 と max leaves 98 は全文decodeの必要量に足りなかった。decode limit 2、max leaves 99 にした要求で `register-paid-hex64` は exit 0。registration key `2c30b8be70529634340379a5409429591e15e9e1fe5c4c9d744c0cbbc655824444fec3bc868633dd`。需要は compute 92061、transient 200460、verification 45785376306。受付時の残余容量は compute 189555、transient 250891、verification 137344553588。Court bucket は既存予約1、上限10。これはCLI事前検査であり、EXEC closeの台帳受付、Original、Final、PALW受賞は未実施。

2026-12-06　停止原因はCourtの合意受付ではなく、再起動時に可変クロックが付いていなかったことだった。`misaka-rfc12-private-node` を `--features private-integration-config,private-integration-clock` で release した。exit 0、13m58s。SHA256 は `a8096738041207cfbe89bcb558c92b38b5bfdc2f405b96ffbad311e97d412fed`。型検査、11件の回帰、それ以前のreleaseは再実行していない。`start_four.py` は `variable-clock/origin.json` と `clock.json` があるとき、4ノードへ `KASPA_TEST_CLOCK_ISOLATED=1`、`MISAKA_PAID_DEVNET_CLOCK`、`MISAKA_PAID_DEVNET_CLOCK_FROM_MS`、heartbeat permit、nonceディレクトリを渡す。保存クロックは選択tipのtimestamp `1796714275528` より229ms遅れていたので、再起動前にそのtimestampへ合わせた。OS時刻、既存header、DAA、時刻検査は変えていない。4ノードのRPC identityは一致し、仮想時刻は壁時計より先行した。選択tipの次heartbeat slotは120秒先で、約48時間の壁時計待ちには戻らなかった。登録キー `2c30b8be70529634340379a5409429591e15e9e1fe5c4c9d744c0cbbc655824444fec3bc868633dd61d9e2ae9c0281e151f49ebbbc4718dc716c3fd29e13a1d9` の既存packetは、期限 `deadline_exclusive` 1454968、quote deadline 1457969、親 `47d8a5d0…b1eff`、5つの未使用資金入力、再提出で同じ5つのtransaction idを返し、作り直していない。Metal heartbeat scannerを同じクロックのnonceディレクトリに対して起動した。4ノードの選択枝はブロック `7c175034961d6680443d7705ddb3813e85fe6bd2e91f7f7f38a4c33c89a81b11916087eb99b708370f673cfe00ac50f9273abbf5685e8caecf17051d2bc96093`、親は元のsink、header DAA 1820、blue 3642、virtual DAA 1821、timestamp `1796714531111`、algo 8。state root は4ノードとも `b8a8bf3e0b0b112cf6e9264d12b0562c1f1a46836bb0cef1b89a2c37ac668fff51bbc43b92e51c1fef1d6b6ac2922a5ada9a26868b95fd4ae812d34bf41a6689`。ブロックは `TB1EXC01`、`TB1PAY01` 3件、`FOW1MP01` を含み、coinbase extraは64 byteで `d80d40e5…` から始まる。証跡は `../mac-devnet-v5/paid-close-second-shared-funded-packet-included.json`。選択状態の `G14CLK01`、`G14SVEC1`、`G14VCLM1`、`G14TRCL5`、`G14TRSV5`、`G14SSLT1`、`G14HARD1`、`G14MBYT1` は各1件のままで、先行Claimの行は残っている。第2 Claimのservice vectorは増えていない。Originalの既存手順は、先行のsupplier response入力が `G14SOWN2` として残っているため同じ入力を再利用できない。先行lotを維持する `fund_next_supplier_inputs.py` の追加入力はまだ無い。Original、G14、Final、PALW受賞、Ticket消費は未実施。

2026-12-06　先行supplier lotを残したまま、`fund_next_supplier_inputs.py` で応答出力を2件追加した。1件目はblue 3644、2件目はblue 3645に収まり、`four-node-next-supplier-response-inputs.json` を4台の選択枝で確認した。この入力で `paid-hex64` のmineを実行すると、推論の前に `missing selected EXEC certificate` で終了した。参照は `tb1_certified_exec`。closeブロック `7c175034…96093` は4ノードの選択枝に残っているが、証明書は無い。heartbeat permitは仮想DAAを1つ先にずらして置き、次のslotがquote期限へ進まないようにしてある。現在の4ノード選択sinkは `bbd4181af4d8737dd20dc7c6b3f355453a2a4d186691f59ab784495e303b54d6d954af864e06939d560e4287c59811fe60ec78da54cf838e711dc5743b5b89b2`、virtual DAA 1822、blue 3645、state root `d974acb48e96a185f66e07f0053c1f48dce4a9e6b589b77a1ec3895fd3abb657d8d7367fefe862815abf2558fd17597ad105ac8d291cdb29250b48e3e5a76854`。G14、Final、PALW受賞、Ticket消費は未実施。

2026-12-06　可変クロックで選択枝を header DAA 1823、blue 3647、sink `e8ef0f6ccc5923b56024ef675175b2f32a03c3e36d76743dcbb27314fe4a9d437cefb16af4c5b22f4585fffc2ca1e029abb36af7c2c4328b07a995a61249aa23` まで進めた。4ノードの選択状態には第2 Claimの行が増えている。`G14SVEC1` と `G14TRSV5` は各2件、`G14MBYT1` は2件、`TB1/exec-hex64/` は2件、close `7c175034…96093` の receipt キーは1件ある。証明書キーは0件。node-1のjournalは同じ時刻に `TB1SFR01` の freeze certificate packet を書いた。未使用のgeneration-2手数料 `44716b04…8705fe:0` で `fund-tb1-release --stage freeze --purpose EXEC` を実行すると、`successor release outside the published interval` で拒否した。選択状態に残る mining round は close blue 3642、release DAA 1823、deadline 1828 である。公開検査 `resolve_release` はこのDAAをその公開区間に含めていない。Original、G14、Final、PALW受賞、Ticket消費は未実施。heartbeat permitは仮想DAA 1824に置き、tipを1823に止めている。

2026-12-06　公開区間は選択状態の親DAAで見る。header DAA 1823のtipでは親が1822のため区間外だった。1ブロック進めた親DAA 1823で、generation-2の手数料をnode-2のready-fee.seedで署名し、4ノードの選択枝へ順に収めた。freeze `TB1SFR01` は blue 3649、release batch `TB1REL03` は blue 3651、証明書 `TB1CRT01` は blue 3652、transaction `d4948eb39532ce6dc64d69c46e26b859dff96f0584155738746a007d0410070a4353ddb41a89f3e2cc4ccab8ecfd2b5dfd67d121e8ff2cf4a94a38c38009e6ac`。次のblue 3653で receipt キーと証明書キーが各1件になった。`paid-hex64` のmineは `QF1 Original arrived at or after PANEL close` で終了した。PANEL close blue は3654で、証明書が見える状態の次の子はblue 3654になる。Original、G14、Final、PALW受賞、Ticket消費は未実施。tipは `ce372085721d55bbbe635c987d3fec8605eb16cd3f9fbd81b0baf640dd31fa49323768d05ea43c4dffeca373fa1191b1ec02e6391c9e419363b5394a227d1219`、header DAA 1826、blue 3653。

2026-12-06　第2 ClaimのOriginalを拒否する規則は `Qf1OriginalAdmission::check_certified_slot_open` である。選択状態の準備済みPANEL roundについて、候補ブロックの blue score が `close_blue_score` 以上なら `QF1 Original arrived at or after PANEL close` を返す。CLIは同期済みtemplateの blue をこの候補値にする。templateは選択tipを直接の親にし、blue は親より大きくなければならない。4ノードのRPCは一致した。sink は `ce372085721d55bbbe635c987d3fec8605eb16cd3f9fbd81b0baf640dd31fa49323768d05ea43c4dffeca373fa1191b1ec02e6391c9e419363b5394a227d1219`、header DAA 1826、blue 3653、blue work `0x200e44`、timestamp `1796716761319`、state root `8d84e5dd9e8b1a300731ef87106253057e013c3372219df0e236fceec1479f72f603bc74b2abe0c5fb523125a3132a15a496e312e403f2285f03496aa6de389a`。tipは1つで、virtual parent もこのsinkである。同期済みtemplateの子は blue 3654、header DAA 1826、blue work `0x200e45`、親はこのsinkだけである。選択枝は一列で、blue 3642 が第2 Claimの EXEC close `7c175034961d6680443d7705ddb3813e85fe6bd2e91f7f7f38a4c33c89a81b11916087eb99b708370f673cfe00ac50f9273abbf5685e8caecf17051d2bc96093`、blue 3649 が `TB1SFR01`、blue 3651 が `TB1REL03`、blue 3652 が `TB1CRT01`、blue 3653 はcoinbaseのみである。証明書を処理した状態をcommitしているのは blue 3653 のheaderで、その次の選択子は blue 3654 になる。3654 はPANEL close以上なので、この子にOriginalを載せられない。証明書ブロックを親にする同blueの兄弟は blue 3653、blue work も `0x200e44` になり、選択sinkを置き換えるにはfork choiceで現tipより重くなければならない。現行templateはその兄弟を作らない。兄弟は提出していない。Original、G14、Final、PALW受賞、Ticket消費は未実施。Goalは未完了。

選択状態の予約は4ノードで同じ220行だった。close receipt `E` と証明書 `S` は、第2 close `7c175034…96093` と先行close `da9922334b43cd57cc32f2a608e08196163497871285bdca9167277ccde0c8d86423f06504fdc2d08ffdc9024e1d2a5a8b82f55c5b7057f91879c8a93cd376db` に各1件ある。未処理root `e` は第2 closeだけにある。`TB1/exec-hex64/` は2件。先行Claim `b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc` の予約は `b5413ab7401a3ad29d11b15cc9c3240b216a051ff2444c38f3fceccf342feafbe2d3da8d49976c59611b051899c9237b8ce05cd18f495dd5aeeeaf6a8af65834`、資金期限 1457629、turn `(2, 0, 180)`。service vector は close 1480、hard 1454616、compute 92061、transient 200460、verification 45785376306。`G14CLK01` は accepted 1485、notice 5275、hard 1454616、material 1457618、liability 1457618、evidence bytes 9943324、source body 500000、tiles 20800。`G14TRCL5`、`G14SSLT1`、`G14VCLM1`、`G14HARD1` はこのClaimに残る。第2 Claimの予約は `46a768e8c99bf858b17556118bca7586af1a86e062e4c50f6ee0288fa69218ed1e81c294f6afbba6ddda00b6bb93e10992961bf18139bbc0f89793e8fcc856e1`、資金期限 1457969、turn `(2, 1, 180)`。service vector は close 1820、hard 1454967、compute 92061、transient 200460、verification 45785376306。`G14MBYT1` は両予約とも 20098776 byte。第2 Claimには `G14TRCL5`、`G14CLK01`、`G14SSLT1`、`G14VCLM1` が無い。

2026-12-06　空heartbeat差し替えの引き継ぎ確認。隔離v5の4 RPC（38120〜38123）で getBlockDagInfo、getBlock、getPalwStateProof（kernel-aux-v32）を再照合した。全台のsinkは blue 3653（ce372085721d55bb…、coinbaseのみ）。第2 close の証明書行 S はこのheaderの親状態に1件、その選択親 blue 3652（dfa9747696c004ba…、2取引）のheaderの親状態に0件。paid_hex64::candidate_clock は選択sinkを直接の親に持つ同期済みtemplateを要求するため、3652を指定して3653の兄弟を作る通常CLI経路はない。3653を指定すると候補は最短でも3654でPANEL締切に達する。この判定は現行の通常経路に限定する。3652 headerの状態は3652本体の適用前なので、そこに証明書行が無いことだけで仮想的な兄弟の合意違反を判定することはできない。兄弟の生成・送信、DB変更、再ビルドなし。第2 Original・G14・Final・PALW受賞・Ticket消費は未達。

## 2026-12-06 自律採掘Goalの通常経路

基準は pre 88501446a。上記blue 3642–3654は過去の隔離実行記録。新日程の不成立拒否や予約権は新規契約版・明示fenceが必要。公開profileの発効値は未決。旧契約の期限・責任・既知seedを再利用して再登録しない。

| 現行RFCと対応する同番号ADR | 通常の実装入口・復元 | 実装と回帰の進捗 |
| --- | --- | --- |
| 0006 §6.1、0014 §3 | qualification / stage_capacity / release_batch_carrier / qf1_original_carrier | 規範追記。PREPARED・登録・closeの全工程共通検査は未接続。厳密締切、同一DAA、blue飛越、部分予約なしを確認する |
| 0006 §7、0019 §5 | successor_exchange::scheduled_mining_close → ConsensusApi::palw_tb1_prepared_mining_epoch → 選択状態の元assignmentのJointReady・PREPARED | 自動探索の現世代制限を解除するソース変更。元funded duty・署名journalで再検査。世代交代・再起動・再送の回帰未検証 |
| 0019 §2–5 | paid_hex64::prepare_with_tip → read_certified_exec | CLIでstate不在・tip不一致・receipt未可視・certificate未可視・close/freeze不一致を区別。包含済み未可視の積極判定には本文照合が別途必要 |
| 0014 §3–5、0018 §7 | deadline_calendar / private_moe2_settlement / candidate_carriage / service vector snapshot | 期限別予約の通常受付・供給・復元は未接続。既存turnと別に原子的な全slot確保、最遅反証、TB1競合を検証する |
| 0004 §3、0008 §3、0009 §7 | Mine・Original・Replay・Final、元slot・G14 duty・Court | 規範追記。自動発見・有限費用・失効・再送の連続経路は未完 |
| 0015 §11、0016 §4 | Award・producer・MOE3原資と責任lot | 規範追記。通常profileの原資発見と一回会計の接続を要確認 |
| 0018 §7、0020 §6 | journal/outbox、import、通常workerの連続運転 | 契約別復元規範と連続試験条件を追記。対象回帰・4台実証は未完 |

変更対象は各RFC・対応ADR・両INDEX、規約・Goal・方針書、上表の元計画探索とCLI診断のRust入口。静的なgit diff --checkを実施。コンパイル・試験・ノード起動は未実施。

### 自律採掘の日程下界と契約互換

RFC-0006 §6.1の、親状態commitmentが必要な通常Minerの下界を qualification::check_original_window に実装した。短時間freezeでは既存の選択親3辺とDAA安定条件を参照し、freeze carrier、release batch、certificate、可視化header、Originalを順に数える。close + 8 が最小Originalで、同blueのPANEL closeは拒否する。release DAAは独立の半開区間で検査する。旧CLIの8 blue差の判定は可視化headerを計上していなかった。

新規契約を識別する容量policy digestとMainnet genesis trailer FOW1TB02を追加した。従来profileの値・FOW1TB01・既存台帳の受付規則は維持する。通常の計画予約（Reservation::make）、PREPAREDのtemplateとblock検査、CLI登録、EXEC closeの検証へ接続。合意入口は新policy限定。検査は最短正常経路の必要条件で、実推論時間・遅延・他の予約があるときの期限内供給を保証しない。記録済みblue 3642→3654はこの下界を満たし、実際のcertificate遅延で残余が尽きた事例。期限別割当・実供給・Testnet移行fenceは別途接続が必要。

回帰ソースはqualificationの締切同値・DAA境界・overflow、stage_capacityの旧新予約境界、mainnet_paid_profile_uses_its_own_capacity_target_and_committeeの旧新genesis読取。静的なdiff --check通過。コンパイル・回帰・4台実証は未実施。

RFC-0008/0009/0015の部分接続。G14 Replayの生成と提出時再検査（paid_hex64 / paid_submission）は、認証された元ClaimのBMR1責任行から必要な同意carrierを決める。3取引の場合は責任carrierの検査を通した後、先頭2取引を元dutyと照合する。通常網の事後Court付きFinalは、新policyを署名した元assignmentと元Claimの事後契約を permits_early_paid_final で照合し、CLIとprepare_fow1_success_finalで同じ受付境界を用いる。fow1_public_final_cutの承認・lot・Court・期限、既存一回性検査を経由する。全worker接続、通常の原資取得・実受賞、履歴復元時の回帰は未検証。新policyは公開未有効化。

### 元cohortのfreeze・share・費用付き公開の再開

RFC-0006 §7、0019 §5、0018 §7。holderのscheduled_mining_closeは選択状態の元PREPAREDを使い、既受理freezeからcloseを再発見する。未freeze時の検索は正確なblueを選択親64辺単位で探し、再開cursorの枝を照合する。同一DAA・blue飛越でも近い別blockに代替しない。先行世代のfreeze票・公開済みshareは元assignmentを付けて同じholder接続で運ぶ（SFV2/SRP2）。受信側は元journal・選択PREPARED・元席の鍵を照合し、freeze票/公開shareの元の検証器を通す。現世代の既存SFV1/SRP1も保持する。旧世代向け搬送には両端のworker更新が必要。roundごとにfreeze票を保管し、別世代の同purposeが同時に存在する場合の上書きを防ぐ。

common-fees.jsonの指定assignment・packet・outpoint・上限で、退任後のEXEC/PANELも元の有償義務を解決してfreeze/batch/referenceを構成する。certificateのbatch検索cursorは費用entry単位。送信前の完全な取引bytesを一意の支払入力別に保持し、再試行時は現行認可で決定論的に再構成して全bytes一致を要求する。履行の証拠は通常の用途receipt。設定済みoutpointの枯渇や未割当で新資金を調達する機構は今回の変更に含まれない。

対象は successor_exchange.rs、funding.rs、freeze_votes.rs、release_packets.rs、common/release.rs。回帰ソースは公開packet名・roundへの束縛、再起動後の同一取引再送と変更拒否。世代交代・同時公開・4台通信の実証は未実行。rustfmtによる構文解析とgit diff --checkを実施。ビルド・ノード操作なし。

### 元PREPAREDの周期Court契約とOriginalの期限診断

RFC-0014の期限別予約について、登録署名とEXEC closeの双方で元PREPAREDの容量policy IDを参照する。新契約に限り、最遅notice後の資料要求と応答、提出、裁定に必要な主要marker数を各段階のDAA窓と照合する。幅W、周期Pの位相でn回の異なる機会を待つ保守上界は n×P×W + W−1。DAAの停滞は追加供給に数えず、包含・進行は別途必要。元契約が旧版ならdeferred-award署名digest v1、新版なら元容量policy IDを含むv2を使う。全slot同時の多軸割当とstock・供給実績への接続は残る。

MinerのMine/Original準備では、元closeと候補blueでPANEL締切を先に評価し、締切後にcertificate未可視だけを返す動作を修正。その他の工程は元のcertificate検査を通す。変更対象はexec_registration.rs、moe2_exec_close.rs、deadline_calendar.rs、winner_capacity.rs、paid_registration.rs、paid_hex64.rs。周期・位相境界の回帰ソースを追加。静的差分検査のみ。ビルド・試験・ノード起動は未実施。

### 自律採掘Goalの残りセッション計画（2026-12-06）

今回を1回目として標準9回、見積り幅8〜12回。単一担当・同じworktreeで続ける。以下の回数は作業量の目安で、承認待ちの時間は含めない。各回は実装入口・静的確認・未検証項目をここに残し、未達条件があれば次回の先頭へ繰り越す。第7回までの終了条件はソース上の接続、第8・9回は実行結果で判定する。

| 回 | 対象 | 終了条件 |
| --- | --- | --- |
| 1 | EXEC日程の残余窓 | 計画予約・PREPARED・登録・closeが元契約を参照し、公開下限とblue締切を同時に満たせない新計画を拒否。境界・旧契約の回帰ソースを確認 |
| 2 | Court共有予約 | 全slotを既存義務・TB1・通常取引・保持量と照合し、失敗時は部分予約ゼロ。Original付替え、template、block、供給記録・解放・importを同じ契約に接続 |
| 3 | Miner・holder | 初期認可から有償登録、元roundのfreeze/share・証明書の用途受理、実推論・自然当選・Original提出までworkerを接続。手動request作成を除く |
| 4 | PANEL・G14・Final | 元PANEL公開から選出1席の再実行、承認・反証と正規Final提出まで状態を監視。費用枯渇・期限切れを識別 |
| 5 | 原資・受賞・経済 | 通常profileの原資と元Ticket・責任lotを照合。受賞生成から原子的な拘束・消費・未受賞失効へ接続。原資契約に要採択事項があれば特定して提示 |
| 6 | 復元・診断 | restart・reorg・重複送信・世代交代を各workerの入口に接続し、元署名・未決Court・一回性と次動作を照合 |
| 7 | 回帰・隔離試験準備 | 上記の通常入口に対する回帰、2 Claim・4台の障害試験と起動manifestを用意。未接続箇所を再点検し、揃ってから対象commit・binary・featuresを示してビルド許可を求める |
| 8 | 明示許可後のビルド・回帰 | 残容量・commit・成果物digestを確認し、必要な対象を一括ビルド。対象回帰の実行結果・不合格の修正を記録 |
| 9 | 隔離4台の実証 | 手動stage操作なしで、先行責任期間中に後続Claimも受賞。障害復旧後を含め4台の選択枝、state root、元Ticketの一回消費・責任・会計を照合 |

見積りの主な変動要因は、Court多軸割当と既存台帳の互換、通常網の原資取得契約、初回ビルド後に判明する統合差分、自然当選と隔離4台の復旧。第2・5・8回の終了時に実績で残数を見直す。公開網操作は行わない。

第1回の実績。短時間freezeのcarrier自身が元release DAA以降にしか受理されないため、観測headerのDAAから公開下限に達するまでの最小選択辺数と、その後の4辺をPANEL締切と照合した。qualification::check_short_release_reachableをReservation::make、元assignmentのcheck_paid_window経由でPREPAREDのtemplate・block、登録CLI、EXEC closeへ接続。準備前の観測DAAと将来のEXEC close blueを同じ位置として計算しない。旧容量policyにこの新しい拒否条件を課さない。RFC-0006 §6.1に計算根拠を追記。締切同値、1辺の余裕、DAA差の切上げ、overflow、旧契約と新契約の同一計画の予約回帰を追加。変更したRust 6ファイルをrustfmtで構文解析し、git diff --check通過。回帰実行・コンパイルは許可後。第2回へ引き渡すのは、日程に収まる位置の実資源割当と未供給時の扱い。

第2回の途中経過。既存のfold_exec_close_v1は書込み前に全slotの保持量を合算し、共有slotについてはpreview_shared_winner_slotsで検証量を合算、異なる位相を予約していた。通常templateでは空き位相が1つあるかだけを照合していたため、空き1つに共有2枠を要求するcloseを残す一方、全占有時は共有0枠のcloseまで除外していた。exec_close_carrierで元payload内の共有契約行だけを数え、通常・refill両方で受付と同一の位相集合の空き数に照合した。署名・容量・stockの最終検査は従来のblock foldが行う。

資料供給の単一座標・複数座標バッチでは、元Claimの周期位相の先頭へ直接進み、正規範囲内で既存資料予約・旧Court役務・他Claimと照合する。元の応答期限と包含遅延は維持する。snapshot/import・Original付替えに共通のvalidate_service_vector_snapshotは、閉区間が重なる予約のperiodまたはwidth不一致も拒否し、旧予約の終了後は別のcalendarを認める。追加回帰ソースは混在closeの符号化、位相到達・overflow、snapshotの締切同値と翌DAA。対象5 Rustファイルの構文解析とgit diff --check通過。コンパイル・試験は未実行。

第2回の終了条件は未達。任意の選択位置に対する段階別・複数slotの配置を通常受付と状態行へつなぐ作業、非供給・解放の照合を継続する。現時点の稼働経路は依然として周期位相に基づく。原計画の第2回完了時に残数を再見積もりする。

第2回の続き。新しい短時間freezeの元policyに限り、署名済みの最遅noticeとdata/reexecution/filing/adjudicationの各DAA幅、段階別marker数をPeriodicCourtStagesに導出した。各slotについて、元位相に属する次の完全な周期窓、最後の選択位置のDAA上限、段階締切を配置する。CLI署名前は全位相、EXEC closeのfoldは選択親と同バッチ先行slotから割当てた位相で、最も早いhard期限までに全段階が収まるかを書込み前に検査する。受付・保持の新行は既存G14TRSV5の74バイト形（旧10バイト）、付替えはG14TRCL5の83バイト形（旧82バイト）。元行の寿命と解放処理を継承。既存のstockとMass・検証役務の上限検査を併用する。

Original付替え・snapshot/importで元phase、所有者の版、段階の期限を再照合し、資料状態CLIは選択状態から各段階の最初と最後のDAA・元期限・marker数を返す。最新noticeのための周期枠配置であり、経過した周期を実供給と認定しない。旧新2slotのfold/付替え/undo/redo/snapshot検査と版欠損の拒否、完全位相の締切・overflow回帰を追加。位相をまたぐ共通枠への多軸割当、TB1主要markerの競合と追完の検証は残る。

Original受付では元予約から読み出した段階条件を、元の署名済みservice clock・local/split上限・post-Final契約から再導出して照合する。対象Rustの構文解析とgit diff --checkを実施。型検査・回帰実行・隔離4台は未実施。

第2回・資料応答枠の追完。段階別予約を持つClaimでは、予約位置が空、別の主要marker、またはDAA飛越で過ぎても、未応答の座標を元の包含遅延・応答期限・費用権限内で次の空き位相へ予約する。元G14MTRN1を保持し、追完中だけ逆引きG14MRTY1と追完識別付きG14MTD01を保持する。満了時は追完予約を外し、回答そのものの未決状態は既存の期限・裁定処理に委ねる。回答受理時は同じ座標の将来枠を取り消す。追完を空block観測や供給者defaultの根拠にはしない。選択枝上の差分でundo/redoし、importで追完枠と逆引き、元区間、費用付き包含遅延、位相、未応答状態を照合する。旧契約に追完枠を発行しない。

通常templateとrefillでは、候補に含まれる署名検査済みの応答・参照が元slot、actor、予定位相、署名済み入力・手数料・残予算、予約Massと公開資料に一致したとき、その応答を他の主要markerより優先する。確定済みmarkerのあるtemplateへのrefillは既存選択を維持する。通常holderのscheduled opening検索が同じ追完枠を読み、CLIの資料状態は元区間と追完DAAを区別する。これは候補生成の局所優先であり、採掘者による実包含を保証しない。

追加した回帰ソースは2slotの選択状態から元割当87を飛び越え、候補88で89へ追完する例。予定が尽きても未応答が残ること、retry位置の空blockでdefault観測が生じないこと、snapshot・枝の巻戻しを照合する。静的差分検査と対象Rustの構文解析を実施。ビルド・回帰・ノード起動は未実施。第2回の残りは、時間が固定されたTB1 close等を新規Court受付の位置選択に反映し、逆向きの受付でも保護すること、資料以外の段階と共通枠の検証。

第2回の続き。TB1の既存stage行からEXEC/PANELの固定close blueとrelease DAAを復元し、段階別Claimで具体的な資料応答・追完を探す際にclose可能区間を飛ばすようにした。逆方向ではOriginal日程policyのTB1 assignment受付と台帳foldで、同区間の既存G14MTD01を範囲検索し、競合時は書込み前に拒否する。blue差・最大DAA進行・排他的release・経過済みblueの境界を回帰ソースに追加。静的確認まで。EXEC closeでの全slotの段階位置の確保、実要求前の段階枠の逆向き保護、共通資源の配置と統合回帰は残る。

同じ競合検査を具体的な応答予約に加え、最新noticeに対して予約する取得・filing・裁定の段階枠へ接続した。EXEC closeの全slot書込み前と個別予約でTB1のclose候補区間を照合する。逆向きのTB1割当では、未経過の段階予約を期限順に引き、段階の先頭から末尾までの範囲内で所有位相に一致するDAAだけを競合とする。2slot回帰ソースにOriginal付替え前後の段階両端と直前の別位相を追加。別の空き位相への再配置、共通資源の多軸割当と実行検証が残る。

第2回・複数slotの再配置。元policyから段階別日程を導出する通常登録CLI、EXEC closeのtemplate/refill、全slot受付で同じplan_court_phasesを参照する。全体のstock・Mass・検証量を検査した後、空き位相と各slotの全段階期限・TB1固定closeから適格集合を作り、最大16位相の増加路で異なる位相を全slotに割り当てる。台帳への書込みは選んだ位相を再検査し、同じ位相を保持する。段階契約なしのcloseは従来どおり。通常登録は単一slotの現時点の見通しであり、将来の予約を確約しない。2slotの制約付き再配置・全体拒否、16位相上限の回帰ソースを追加。構文解析と差分の空白検査のみ実施。通常取引・TB1・Courtを差引いた候補位置への多軸割当、期限別の共通枠と供給実績は引き続き実装対象。

第2回・候補位置での実供給。通常templateの予約済み資料応答は、全候補から一意の参照を先に要求すると別Claimの参照1件で優先選択できなくなっていた。選択状態の予約ID・元Original・slot・未決caseのattempt・供給者の署名済み両入力から対象の組を選ぶように変更。個別実取引のcompute/transientとUTXO由来のstorage Mass、標準取引上限・手数料、組の保護Massを照合し、refillで選択済みの参照を保護する。競合参照と別主要marker・通常の付随取引が同時にある分類回帰を追加。git diff --checkと対象Rustの構文解析を実施。コンパイル・回帰未実行。対象は実供給候補の選択であり、将来位置の全軸事前割当と4台の実証は残る。

第2回・取得開始の繰下げと段階別Mass。固定TB1 closeと最初の資料取得枠が重なる場合に、同じ位相の次の完全な窓へ進んでも全段階が元期限内かを登録・template・全slot受付で照合する。繰下げ時のみG14TRSV5に実際の開始DAAを追加し、元10/74バイト行と新82バイト行を読める。付替え、snapshot、後続TB1割当とCLIは同じ配置を復元する。各段階のDAA区間で同時になるTB1のcompute/transient Massを共用枠から差し引く。通常取引の外枠と独立の検証量上限は維持する。期限内繰下げ・期限超過・不正開始行、異なるblue/DAA窓の半開区間境界の回帰ソースを追加。変更Rustの構文解析とgit diff --checkのみ実施。bytes・contextual storageの全段階の事前確保、実行検証は残る。

第2回・搬送bytesと実入力。登録CLIは段階別のnative推定bytes、slotの需要と空きを既存transient係数から導出する。参照付き有償グループはoutbox保存前と送信前に、重複入力とcompute/transient/storage commitmentの各合計を検査する。既存Claimの供給予約入力を登録・Original・一般の手数料から除き、所有Claimの応答は元ペアと元料金を使う。再提出時にも選択状態の予約を照合する。

Moe2PreDrawQuoteには全提出者のfee outpoint・釣銭条件がない。SupplierFundingで保証する応答以外の将来storage枠には、元署名で拘束する入力条件またはstorage予算とprofile上限の決定が残る。実入力での包含検査を登録時保証には数えない。bytesの切捨て、storage合計の上限同値・超過、保存前の拒否を回帰ソースに追加。構文と差分のみ検査した。

第3回・登録から採掘までの通常CLI。register-paid-hex64 の初期認可に --mine-request と --original-output を渡すと、登録slot照合・登録packetの永続化・通常送信に続き選択状態を監視する。既送信の登録には follow-paid-registration を使える。元freeze親の子と、選択状態の準備・freeze・EXEC証明書・認証済みbody内の署名済み登録取引hashを照合する。PANEL closeに達する候補では期限切れ。mine認可のclose_blockは探索結果から設定し、既存の推論、自然当落、署名済みOriginalの保存・送信を使う。初回のPREPARED探索、holderとの連続稼働、落選の永続記録、送信後の包含確認と自動復旧は残る。第2回の将来storage予算も未決。ビルド・試験は未実施。

第3回・Originalの包含と再開。通常Minerは自然当選した署名済みgroupを保存し、選択親のClaim受付、同じEXEC証明書、認証済みOriginal本体の全署名済み取引、Ticket選出PANELのslot受付を照合して original_included を返す。tip自身がOriginalを含む間は次のheaderの状態commitを待機する。既存groupの再送でも署名と元期限を維持する。follow-paid-registrationの再起動では既存Originalを登録のclose・slotと突合し、submit-paid-hex64 --follow-originalでも同じ包含監視を再開できる。落選は出力packet名に .miss.json を付けた別ファイルへ原子的に記録し、同一登録tx・genesis・close・証明書・slotと元targetを照合して再計算を省く。履歴が利用できない場合の復元、PREPARED探索、holderからFinalまでの連続動作は引き続き対象。静的確認のみ。ビルド・試験・4台の包含確認は未実施。

第3回・初期認可からのPREPARED検出。通常CLIの mine-paid-assignment は対象common TB1 assignment・有償登録条件・Miner認可を一度読み、選択状態のjoint ReadyからPREPAREDとEXEC/PANEL組を特定する。PREPARED headerの親台帳をRPCのcommitmentと照合して保持し、登録親・quote anchorを省略した初期認可では、それぞれclose候補の選択tipとPREPAREDの選択親を署名前に束縛する。明示anchor、金額、元期限、モデル条件は既存検査を通す。候補templateのblue/DAAがEXEC closeを満たす時だけ署名し、登録保存・送信から既存Minerの当落・Original包含確認まで接続。既存の固定親指定CLI・オフラインのPREPAREDファイル検査を維持。初期認可と固定親要求のJSON互換を回帰ソースに追加。構文・空白検査のみで実走未確認。PANEL方向署名を要する契約の取得、役割の実接続と後続Claimの自動開始は残る。

第3回・PANEL方向署名。MOE3受賞は原資の1/20が正なら選出actorのEXEC close時点の両署名を必要とする。通常Minerに候補別の署名コマンドを接続。各actorは自身の選択状態・割当と登録bondを照合して台帳の支払先を署名し、Minerは既存TB1PAY01の検証を経て手数料付きcarrierを登録groupへ追加する。固定済み方向ファイルとの混在も同じ検査を通す。両方の自動登録入口で候補別の署名範囲を確認し、未被覆の独立候補が残る登録を送信しない。候補除外・不足の回帰ソース追加。RFC-0019に実際の入出力を記録。ビルド・署名者間通信・実枠内での包含・4台実証は未実施。

第4回・G14/Finalの通常担当。follow-paid-claimで各担当は初期のassignment・slot・既存replay/final認可から選択枝の元EXECとOriginalを検出する。資料請求済みの有無に依存しないslot索引を既存材料dutyと共用し、PANEL証明書・選出席と照合。選出1席は既存完全再実行・責任署名を通し比較不一致を保存、Final提出者は通常受付を再評価しながら別の費用認可で提出。再起動時に保存groupと元Claimを照合し、選択親のG14受付またはFinal receiptで判定する。資料請求済みのslot解決と空slotの回帰ソースを既存fixtureに追加。変更Rustの構文確認とgit diff --checkを実施。ビルド・回帰・4台実証は未実施。資料不足時の自動請求、比較不一致からの根拠別のCourt提出、通常受賞builderの接続は残る。

第5回・通常受賞builderの接続。follow-paid-claimのaward認可は元assignment/slotのOriginal・attemptを選択親のFinal receiptに結び、moe3_funding_statusの成立を待つ。既存の専用補助金を利用し、producerの初期認可があれば通常templateで検査した親別依頼を永続化する。依頼数はgenesis・予約ごとに明示上限を持ち、同じ親の競合では先着を保持する。既存の単独依頼ファイルも読める。元の署名済み受賞groupを保存し、再送は現在の専用原資と元workを通常受付で再検査。受賞receipt・Ticket/attempt/workの消費・原資・会計保存を照合して初めて受賞を報告する。producerの親別読取りとbuilderの依頼枠・中断復元・競合の回帰ソースを追加。構文と差分を確認。実行検証・2回連続受賞、経済台帳の障害復旧試験は未実施。

第6回・有償登録の中断復元。mine-paid-assignmentの既存出力一律拒否を修正。読み込んだ同一の初期認可から登録記録を特定し、署名済みgroupをfsync/no-clobberで保存した後に登録出力を同一inodeとして公開する。既存署名の送信、部分送信後の再開、進んだ選択枝の包含監視に同じ入口から戻れる。登録の一部だけが入ったブロックを採掘の根拠にしない。実推論前のclose・証明書の拘束を永続化し、reorgで別seedに進む経路を止めた。確定済み登録からOriginalを復元するとき、元context・証明書からattemptを再計算する。G14・Final・受賞も保存済み取引を選択親に対して再検査して送信する。復元公開の競合・別認可・二重抽選拒否の回帰ソースを追加。受賞原資依頼の枠ファイル名が一般的な255バイト上限を超える問題も修正。Rust構文と差分のみ検査、実行試験未実施。

第7回・連続受賞の4台照合ソース。隔離Devnet限定の読み取りCLIを追加。4つのloopback RPC・異なるP2P ID・同じ選択tipを要求。第2登録直前に先行miner lotを検査し、第2受賞直後の状態commitで両受賞の責任lot、原期限、予約、EXEC/PANEL証明書・承認・Final・別々のTicket消費、署名済み原資条件、受賞coinbase実出力と会計を照合する。現在tipと履歴の証拠を4台で独立に再構成し比較する。期限同値の拒否を回帰ソースへ追加。構文と空白のみ確認。実台帳、正常workerの起動・障害時の再起動・reorg、Prunedでの観測に必要な履歴の取得可能性は未検証。

第3・7回の繰越。通常Minerに mine-paid-series を追加した。既知の異なる割当を初期認可し、先行の自然落選または選択Originalの包含後に次の登録を監視する。各割当の既存署名journalを再利用し、別genesisを拒否する。再起動時は各割当の元の選択履歴を再確認する。重複割当拒否の回帰ソースを追加した。未知の後継割当の発見、先行履歴をPrunedで取得する条件、4台での2受賞は未検証。

残りの見積りを標準6セッション（5〜9）に更新する。作業単位の1〜7には着手済みだが、実走合格した工程はない。今後は (1) Courtの共通容量・保存予算・供給記録を照合、(2) 資料不足と再実行不一致から請求・反証・期限処理へ接続、(3) 後続割当発見と再起動/reorg・Pruned履歴の復元を接続、(4) 4台起動manifest・障害回帰と仕様/実装の突合せ、(5) 実装完了と明示許可後に一括ビルド・回帰実行、(6) 隔離4台の連続受賞・責任重複・会計・復旧の実測を行う。前半4項目の欠落または実行不合格は繰り越す。許可待ちと自然当選までの経過時間は回数に含めない。

残り計画1・共有Courtの資料応答。追完枠の作成で元の供給契約だけを読んでいたため、応答・参照の2入力の現所有者と残額を調べる通常workerと同じ qf1_current_supplier_reply_funding を使うようにした。費用不足では次の枠を消費せず、元の請求・期限を保つ。通常template/refillでは、応答と参照の入力を使う他取引も競合とし、refill前に残った取引との衝突も照合する。通常CLIの生きた請求の診断に、正規の予約行・現在の支出認可・予約時刻に基づく状態と、元枠の空block観測を追加。回帰ソースに残額ちょうど/1不足、両入力それぞれとの競合を追加。Rust構文とgit diff --checkを確認、実行前。全段階のcontextual storage予算・隔離4台の実台帳での供給量は未確認。

残り計画1・通常workerの実搬送量。段階別契約の登録見積りとEXEC closeで、G14責任同意（席・bond所有者の2署名）を含む承認3取引と、登録context付き参照を含む受賞3取引のcompute/transientを計上。CLIの段階内訳にも追加。通常の署名済みEXEC登録・参照付きgroupでは、保存・送信前に個別標準Massと入力重複、組全体のcompute/transient/committed storageを検査する。標準上限480,000の2取引だけでも計960,000となり、標準設定のブロック上限500,000を超えるため、個別上限から全段階の将来storage確保は導出できない。実承認payload長、二段階の軸別最大、個別・合計境界の回帰ソースを更新。変更Rustの構文とgit diff --checkを確認、型検査・実行試験は未実施。

残り計画1・登録前のOriginal資金検査。通常の単発/連続Minerとmine-request付き固定親登録では、PANEL支払方向も揃ったEXEC groupから対象slotを復号し、owner・選択producer bondとbeneficiary、登録・将来Original・供給応答間の手数料入力重複、既存bond・Court入力予約を照合する。署名済みcloseを同じ親へ再送する入口でも再検査。Originalは初期認可にある3入力（供給同意付きは4入力）について、slotの実context長と各carrierの通常手数料から支払後の釣銭を計算し、個別標準上限・group全体のcompute/transient/storage Massを登録前に検査する。入力額は初期認可値であり、将来のUTXO予約・全役割の経済保証を示すものではない。回帰ソースに費用の段階間重複、供給者の入力・bond競合、手数料上限不足と過小釣銭を追加。構文と差分検査まで、実行検証前。

残り計画2・G14不一致の引渡し。選出席にhistory_filing_directoryを初期設定すると、登録jobのEXEC入力反証が通常Court検査を通れば、元Claim・Original block別の本文を永続化する。Answer/Readout/Trace差では端末レコード調査の依頼を公開資料holderへ渡す。holderは現枝のHistoryWorkから末尾Answer・Traceを解決し、資料不足を通常有償請求、認証済み資料をEnd/TraceGeometry検査へ接続する。終端に矛盾がない内部差は既存history_model担当の局所化が必要。選出席の復元は元dutyのmismatch決定と元blockの引渡し記録を要求し、選択枝上のRefutedまたは元期限を監視する。引渡しだけで裁定済みにしない。旧history.filing読取りを維持。回帰ソースは同一再保存・異なる本文の拒否・別block・資料要求の分離。構文とgit diff --checkを確認、ビルド・資料往復・4台実証は未実施。

残り計画3・後継割当の自動発見。CLIのmine-paid-assignment・follow-paid-claim、連続Minerのmanifest、PANEL方向署名者が既知の先行cohort authorityから選択枝上の唯一の後継行を参照できる。割当側authorityとの一致を照合し、genesis・先行authority・後継割当・後継authorityを各出力先にno-clobberで保存。異なる後継が選ばれた場合の再認可・再抽選を防ぐ。元の割当直指定との互換を維持。連続Minerは異なる指定が同じ実割当に解決された場合も2回目の登録を拒否する。各担当の初期認可には先行authorityが必要。準備前の行欠落、旧指定、競合する枝と再起動時の拘束を回帰ソースに追加。構文・空白のみ確認、署名・受賞の実台帳試験前。

残り計画3・Pruned Minerの登録復元。署名済み登録の親blockの子一覧を毎回取得していた。試行記録がある場合はそのclose、短窓freezeが選択台帳にあればそのcloseを使い、短窓契約の公開待ちには過去親を要求しない。receiptの親・準備・freeze、選択EXEC証明書、元の全署名取引組を照合する。既存試行と異なるcloseは拒否。旧日程の初回発見と保持本文がない場合はRPC履歴に依存する。試行記録のslot分離・再読込の回帰ソースを追加。実台帳・Pruned IBD・再起動は未検証。

残り計画3・G14/Final/受賞担当の復元。通常 follow-paid-claim は共通割当の元policyで短窓freezeを要求する場合、選択台帳のround→close行を待ち、公開前に過去の親をRPCでたどらない。毎tipで短窓記録の準備・freeze・公開blockを検査し、reorg後は旧closeのcacheで代用しない。元EXEC公開期限まで記録がない場合と、Originalの期限後にも選択G14 dutyを取得できない場合の停止理由を分けた。Miner・holderと同じ元policy判定を使用する。期限直前/同値/再起動後、別freeze・失われたcloseの回帰ソースを追加。旧native-finality日程の履歴探索は残る。Rust構文と空白のみ確認。ビルド・実行試験・4台受賞は未実施。

残り計画4・隔離4台の通常worker起動入口を追加。外部start_four.pyの単一原資要求ファイルとbuilderの親別directoryは別入口だった。リポジトリ内のpaid_autonomous_four.pyでnode/CLI/topology digest、埋込node commit・時計feature、genesis/params/schedule、原資要求先、4 DBとportを照合。同期後にmine-paid-seriesと各割当のfollow-paid-claimを初期設定から起動する。時計制御・Claimの手動stage操作は含めない。構文・差分検査まで。実manifestの鍵/資金/role配置、CLI featureの動作、障害復旧、2件の自然受賞とも一括ビルド後の確認を要する。

残り計画4・隔離4台の連続受賞採取。任意の --award-report を起動入口に追加。各builderの終了出力から異なるClaimを特定し、受賞blockの選択blue順で通常のreview-continuous-awardsへ渡す。独立の4台照合後に新規JSONを原子的に保存。同一tipの伝播・第2受賞の状態commit待ちだけを次の共通tipで再試行する。照合中に先端が伸びても元検査点が選択枝にあり4台の終了時sinkが一致することを確認。自然落選等で対象Originalが無い場合は登録時のPANEL closeを過ぎた選択状態と認証済みintake indexの両方から監視終了を判断し、抽選結果は推測しない。順序・重複・証跡上書き拒否の回帰ソースを追加。構文と差分のみ確認。実走・故障復旧・連続受賞は未確認。

残り計画4・連続受賞の責任lot監査を修正。責任中の最終DAAを排他的上限として1早く落としていた。署名済みCourt clockのliability_until+1と実lot期限を照合し、最終DAAと翌DAAの回帰を区別。Originalの当時の親状態・EXEC本文で通常の受付と供給者同意を再構成し、同意の有無・bond・lot・principalを照合する。選出G14席とbond所有者の原署名、Final時のnotice再計算、実lotの主体・原本・モデル・期限を照合。第2登録前から第2受賞直後まで先行Miner lotが同一であることも検査する。供給者任意の契約・欠落・余分なlot・内容不一致の回帰ソースを追加。変更Rustの構文とgit差分の空白検査のみ。Prunedノードから承認前carriageを取得できるかを含め、実行検証前。

残り計画3・4。通常Minerが証明書を固定した後、候補template・供給者UTXOの照会中にtipが変わると終了していた。tip変更を型で返し、同じ初期認可のコピーと永続試行を使って選択枝の照合から再開する。別入力・費用不足等は元の拒否。隔離4台起動に任意の --restart-miner を追加。自分が起動した系列Minerの初回試行だけをEXEC証明書の永続記録後、結果生成前に停止・再起動する。報告には署名済み登録・試行の不変digestと4台の登録取引hash・close・証明書・slotが一致した受賞を要求。自然落選・別Claimの受賞だけでは復旧実証にしない。試験注入の単発性と別署名取引・試行上書き拒否の回帰ソースを追加。Rust/Python構文・差分検査のみ、注入・実採掘・再起動実証は未実施。

残り計画3・4。系列Minerは選択枝で確認できた受付失効を専用終了コード38で扱い、次の認可済み割当へ進む。選択先端の変化、保存済み署名との未解決の不一致、履歴不足は失効として処理しない。native EXEC closeの期待blueではreceiptが欠けているときに本文のcarrier不在も照合する。隔離4台の再起動試験は、復旧後Originalファイルの署名付き取引組と供給者同意の有無を各ノードの受賞元で照合し、同じファイルのSHA-256を報告する。実行結果は未取得。

残り計画3・4。隔離起動で全workerの --inspect-authority を実行する配線を追加。CLI自身で全系列の登録・採掘slotとowner、手数料認可と支払鍵、登録・PANEL支払・Original・供給応答入力の重複、各G14/Final/受賞担当の自身の手数料入力をローカル照合する。重複と鍵不一致の回帰ソースを追加。通常系列でも全登録の形式とslotを初回送信前に読む。EXEC履歴エラー時、元の照会tipが枝から外れたことをRPCで確認できれば新しい枝で再探索する。作業ディレクトリ直下の3環境にあるlocal-nodes.jsonは各4台だが、いずれもargvに --palw-produce がなく、連続受賞用の初期配置は未確定。実行前。

残り計画4。mac-devnet-v5の標準local-nodesとは別に、local-nodes-award-v5.jsonにproducer（node 0）、鍵ファイル、bond 5d4b4387…82e5:0と候補費用入力0c42b050…40c82:0（624705411 sompi）があった。bondはcapital-owner-reviewと一致し、費用入力は保存済みfour-node-source-feeの行と一致、当時の受賞3手数料とは別。観測はblue 2987・DAA 1493で、保存されたproducerPinnedTipの先端とは異なる。現時点での未消費・登録状態は未確認。隔離起動スクリプトがこの単一候補形式を読めるよう変更。3台の指定tip・UTXO全行と照会後のtipを再照合してから指定producerを起動する。異なる指定、UTXO欠落、枝移動の回帰ソースを追加。実走・受賞は未検証。

同じ起動検査に、登録/Original・G14・Final・受賞の認可済み手数料/応答outpointを接続。2件の割当について各工程の入力が重複せず、producerの指定費用入力も残る組合せを検査する。選出前の候補席は代替を許す。両件の実当選・全候補の資金存在の証跡ではない。重複のみ・代替候補あり・producerと競合の回帰ソースを追加。Rust/Python構文・空白を確認、実行前。

隔離4台の連続受賞照合を更新。先着2件で照合を開始すると、中断対象のMinerが3件目に受賞した場合や先行責任期間が終わった場合に、有効な後続ペアを検査できなかった。通常builderの結果にEXEC closeを含め、選択枝の受賞・Original・登録の順序、責任期間の最終DAA、中断対象のclose/slotからペアを選定する。実証は引き続き4台の署名・台帳照合を要求する。候補が後から揃う場合、期限同値、孤立した旧受賞の回帰ソースを追加。静的確認のみ。

通常のG14候補が非選出を最初に観測して直ちに終了するため、承認前reorgで自席に変わっても監視者がいなくなる箇所を修正。元の受付窓が開き承認未包含なら候補として監視を続ける。CourtがFinal前にRefuted/Unverifiedで終端した場合は未署名のFinal/award担当も当該Claimの結果を出す。選択済みFinal/受賞・保存済み後段パケットには各段階の既存照合を適用。ソース構文確認のみ、枝変更・複数Claimは未実走。

通常builderの親別原資要求を修正。同じ親で2件のbuilderが競合した際、枠の確保と親別依頼の公開を共有ディレクトリのロック下で行い、通常の同時到着で公開できない側の依頼枠を温存する。依頼枠を使い切ったときは新規依頼を増やさず、元の認可で利用可能な原資を選択枝から監視する。許可枠の同時競合・上限到達の回帰ソースを更新。4台報告はClaim IDに加え、builder通知の受賞・Original・EXEC close・slot・原資・work・予約・Final marker・期限と4台再構成の一致を要求する。静的確認まで。

受賞builderは未受賞失効receiptをG14 draw発見前にも検出し、Original由来のclose/slot/予約、親状態DAA、受賞とTicket消費の不在を照合してから、台帳に記録された解放量を報告する。署名済み窓にheaderだけが先に達した場合の解放報告は抑止。モデル停止時は次の選択状態を監視し、通常の原資検査がCourt反証を返した場合は当該caseを記録して終了する。

計画3・通常RPCの遅延と応答喪失。wRPC内部タイムアウトを切断・サーバ拒否と型で区別。Miner/G14/Final/builderのsink監視、carriageページ、候補時計・供給UTXO頁、関連する本文読取が同じ引数で最大3回再試行する。workerのsink再取得後はgenesis・params・scheduleを照合。署名送信の応答喪失はmempoolで署名込みhashを確認し、結果が不明なら終了39として識別。通常workerだけが元の保存済み組を使い全受付と選択tipを検査し直して有界に再送する。支払先・署名・Ticketは変更しない。サーバ拒否との区別、回復、上限の回帰ソースを追加。構文と差分の静的確認まで。実遅延注入・4台受賞は未実施。

計画4。隔離4台の連続受賞に --delay-builder INDEX MS を追加。対象builderだけにloopback中継を設け、新規受賞パケットの保存後、既存接続のbinaryフレーム配信を一度保留する。試験controllerは署名・取引・時計を変更しない。報告には対象builder自身の受賞を要求。review-continuous-awards --observed-award は全4台の選択受賞本文と保存済み3取引の署名込みhash・jobを照合し、保留時点のファイルdigestに結ぶ。握手・ping除外とbinary保持の回帰ソースを追加。P2P遅延、reorg実走、ACK喪失の証拠は別途必要。Rust/Python構文と差分空白を確認、実行前。

計画4・連続受賞のreorg証跡。隔離起動に --require-reorg NODE_INDEX を追加。通常worker稼働中、指定ノードの選択tipが実際に除去された経路を観測する。先行受賞以降に分岐し、後続受賞までに新枝へ移ったペアに限り、元の責任重複・Ticket・会計と4台のpeer ID、除去系列、共通祖先、置換枝最初のblock・親rootと受賞照合tipを突合する。直線延長・任意区間の外の枝変更・1台のroot不一致の回帰ソースを追加。Python構文と差分空白のみ確認。枝の注入・実際のreorgと受賞は未実走。

計画4の通常経路点検で、common TB1のshare中継とbatch・証明書公開が短窓のfreeze証明書を必須としていた箇所を修正。現役割当と履行中の旧採掘割当に元のpolicyを適用し、native finalityではcloseの安定性とbatch親時点のfinalityを読む。短窓は証明書包含を待つ。選択枝から得た採掘closeをローカル依頼より優先する。静的確認のみ。残りの計画は①通常workerの引渡し・公開権限の照合と境界回帰、②Courtの保存・未解決債務・復旧経路、③4台入力と実装の最終突合、④明示許可後に一括ビルド・対象回帰、⑤隔離4台で連続受賞・会計・再起動・reorgを実測。修正と再検証には追加枠を見込む。

計画1・通常TB1公開の受付照合。nativeのEXEC・PANELの合意受付は、batch親のpruning境界とPALW settlementのfinalized履歴を要求する。ROLEのrecovery finalityとは異なる。公開workerが3席以上のshareからbatchを作る前と、再起動後に選択枝のbatch参照を復元する時に、それぞれの親で合意側と同じsettlement再構成・検査を使うよう修正。短窓割当は元の証明書を使用。後の親のfinality、別枝、finalizedなし、読取失敗の回帰ソースを追加。構文・空白の静的確認のみ。

計画2・複数Claimの資料探索とPruned復元。通常の資料応答workerは選択枝の延長中に途中ページを完走し、前方に追加された請求・予約を同じtipでも再探索する。indexed openingは同じtipでの候補DAA変更も対象。G14の資料要求担当も選択枝の延長では後方ページに進み、枝の交代では最初から台帳を読む。回帰ソースに枝の延長・置換・候補DAA変更・再走後の静止を追加。Pruned IBDはOriginalとEXEC closeの本文を通常の99件単位で取得し、取引本文が残っていてもヘッダーが要求する非空のEVM payloadが欠けていれば再取得する。既存の本文・payloadの認証を通した後、保持済み取引のメモリ二重格納を省く。Rust構文・差分空白のみ確認。Pruned再起動・4台の責任重複と受賞は未実走。

計画3・隔離4台の初期入力。local-nodes-award-v5.jsonが参照するgenesis・profile・4台のappdirは存在。mac-devnet-v5とmac-devnet-state-2b67d21d6の直下にはseries/autonomous名のJSONは見当たらず、実際の2件分の認可は未確認。従来の起動前検査はG14候補を入れ替えて入力の重複を解消できることにしていた。Minerの検査出力に隔離genesisと採掘認可の鍵から求めた適格席を追加し、各席のreplay認可と、2件の全選出組合せでの手数料入力の分離を起動前に照合する。別人の認可・片方の席でのみ費用が競合する回帰を追加。Rust/Python構文と差分空白を確認。ノード・CLIの実行と署名は未実施。

計画3・隔離入力の実体確認。mac-devnet-v5とmac-devnet-state-2b67d21d6のJSON（DB・ログを除く、200 KB以下）を項目で探索。v5には登録6件、Mine 3件、Replay・Final・Award各1件。登録は2つの既知親、登録期限1454628または1454968、Mineは既知close、後段は既知close/Originalに固定されていた。自動発見用series・起動manifestはこの探索範囲では未確認。元の認可・資金・期限を転用していない。通常の新規Minerは登録認可と採掘認可のjob本文・tokenizer・token列を事前照合する。隔離inspectではreplay等についても照合し、Final/awardが元のtoken ID開示を使う場合はそのrootを確認する。別jobのFinalと元のtoken開示の回帰ソースを追加。Rust/Python構文、差分空白を確認。ビルド、4台での実行・会計照合は未実施。

計画3・登録後の再起動と日程失効。選択EXEC close/freezeはあるが公開期限までに証明書がない場合、PANEL受付索引も作られず後段workerが任意の監視上限まで待つ経路を修正。選択親のDAAで元のEXEC期限を照合し、未署名の後段担当は理由とcloseを報告して終了する。連続Minerは自分の署名済み登録と一致する証明書が無い場合に次の認可済み割当へ進む。保存済み登録のPREPAREDが枝交代で見えなくなった場合は元期限まで同じ割当の復帰を監視し、試行記録・Original・落選記録があれば期限通過を自動継続に使わない。期限の等号・既存証明書の遅い発見・3種の保存記録に対する回帰ソースを追加。Rust構文と差分空白のみ確認、実行前。

計画1・RFC/ADR整合。対象10組は全て差分あり。ADR-0019のEXEC照会判断を具体化し、通常Consensus API・remote計算入力・連続Miner・後段監視でread_certified_execの原因を維持した。認証状態に行がない場合と、復号不能・孤立証明書・freezeやcloseの不一致を区別する。後者を期限通過による正常終了へ変換しない。固定wireの不正行、結合不一致、待機可能な欠落、io::Errorからの原因取得の回帰ソースを追加。構文・差分空白のみ確認、ビルド前。

計画2・共有Courtの予約所有者。Original受付のassign_winner_stockと受賞時の所有者検査を照合。snapshot復元でも、残存するCourt予約の所有者と受賞窓のClaimを突合し、同じ予約を複数Claimの受賞窓に割り当てる状態を拒否する。期限後にCourt予約行を回収した状態は引き続き復元対象。Finalの期限は署名済みlast_final_daaまでで、受賞窓の末尾はそれより後に設定される。Rust構文・差分空白を確認。復元・期限解放の実行結果はビルド許可後に取得する。

計画3・2件分の初期資金。mac-devnet-v5の4台観測JSONで、award-fees 3件、first-worker-fee-outputs 16件、paid-claim-fees 16件、paid-generation-2-claim-fees 16件、worker-fee-outputs 48件、2世代のsupplier-response-inputs各2件の計103個の相異なるoutpointを確認した。過去の観測値であり、現在の未使用残高や新しい支出認可は未確認。paid_claim_stage.pyは選択済みEXEC close・Original・Finalを読み段階ごとに認可を生成していた。連続採掘の起動前検査を、2件の都合のよい資金組合せの存在確認から、起動対象全件の独立workerが使える費用の突合に修正。3件目の登録による先行受賞費用の消費、同一席の別認可に残る競合、排他的な席間での費用共有の回帰ソースを追加。Python構文と差分空白のみ確認。新規2件の認可確定・実走は未完。

隔離入力の継続調査。local-nodes-award-v5.json指定のJSON RPC 38120–38123にLISTENはなかった。mac-devnet-v5直下の270個のJSONを読み、前回の103 outpointとsignatureScriptが空でないpreviousOutpointを照合すると28件で一致。award-feesの3件全て、paid-claim-feesの16件全て、generation-2の5件、worker-fee-outputsの4件。残る75件は当該記録内に署名済み入力を見つけなかっただけで、現在のUTXO・Court予約・支出許可は未確定。

再起動と枝交代の同時発生。後続割当を固定して署名journalを書いた直後、公開outboxへのリンク前に停止し、再起動先の選択枝で後続割当が消えている場合に、登録期限で別の割当へ進み得た。保存済みのgenesis・先行コホートを照合し、元の署名journalを探して通常の復旧処理に渡す。新規署名には引き続き選択状態上の後続割当を要求する。別genesis・別先行コホートの記録を拒否する回帰ソースを追加。Rust構文と差分空白を確認。実走はビルド許可後。

一括ビルド許可前の候補照合。基準HEAD 88501446af6a73820979581c89bbf532aecb8577。RFC 20本中10本とADR 20本中10本、両索引に変更。変更済み・新規のRust 61ファイルを個別にrustfmt --emit stdout（childrenなし）で解析し、Python 3ファイルをAST解析。git diff --check成功。型検査・試験・実走は未実施。変更済み/新規 .rs/.toml/.py 65個をパス順に path + NUL + 内容SHA256(生32バイト) で連結したSHA256は fe084e935dd7d5ca894e0af7fbeebac3116608703e87257498284a7d1932d154。Cargo.lockは変更なし、SHA256 c3761bbaaf35f491a721011371e7f65f6ad3ff61d3e0a2d98132749090cd2db0。Macの空き33 GiB、既存targetはduで55 GiB。toolchain 1.93.0。対象は通常featureのconsensus/core・consensus・P2P・SDK/remote・CLI/holder対象回帰、その後の隔離用kaspad --bin misaka-rfc12-private-node（private-integration-clock、既定EVM維持）とmisaka-cli --bin misaka（paid-devnet）。同一targetで重い処理を直列化し、12 GiB下限を守る。実行直前にsource・空き容量とRUSTY_KASPA_EXPECTED_COMMITを再照合。4台の新規認可・残高確認は未完。ビルドの明示許可待ち。

ビルド許可待ちのキャッシュ照合。現worktreeのtarget/releaseにkaspadのdefault+evm+private-integration-clock+private-integration-configのfingerprintがあり、target/debugにmisaka-cliのpaid-devnetのfingerprintがある。いずれもnative、rustflagsは空。隔離用nodeはrelease、CLIはdevの既存領域を優先する。これらは以前のビルドの記録で、今回の変更を含むbinaryの証跡ではない。新規ビルド・実行なし。

## T12候補実証 G01–G10（2026-12-06）
明示許可により隔離試験に移行。基準88501446a＋既存差分。証跡は作業ツリー外の ../t12-candidate-88501446/logs/ に置く。G01進行中。Python test_paid_autonomous_four 初回12/13（Mac一時パスの /var と /private/var の比較）。fixtureの期待パスを正規化し再実行13/13、test_paid_*.py全体88/88（paid-regression.log、終了0）。通常CLIのpaid-devnet型検査でNativeHeapV1のPalwTransitionExtrasV1に既存のpq_authority_profile・pq_authority_carriers・pq_vacant_addressesの列挙漏れを検出。網羅列挙を更新、再型検査対象。G02–G10は今回の候補では未判定。以前のnodeの読取専用genesis照会はdevnet-1、params ac6dc59b62a722e139aae09801d998d2a0bb299854213fc230afe8bb50107322、schedule c572b29d820b48e0fa8c36fe7bb11ce77ef442306de1ee52a66d195a431b6e92。旧binaryにはbuild欄がなく今回の実動用binaryとしては未認証。

G01型検査の再実行。cargo check --locked -p misaka-cli --bin misaka --features paid-devnetは上記3フィールド追加後に終了0（cli-check-r2.log、2分01秒）。同じtarget内で合意coreの対象回帰を開始。隔離4台の準備として保存済み75候補すべてのscriptを各1個の観測済みアドレスに対応付け、historical-utxo-candidates.jsonに保存。これは実残高ではない。SmolLM2資材1,866,691,136バイト、2件のjob・tokenizerの存在を確認。変速時計のoriginとcommand、heartbeat permitは存在し、permitのsinkは保存済みblue 3653の4台観測と一致する。以前のproducerFeeの固定tipはこれと異なるので、新規署名前に選択台帳で再照合する。

G01：合意coreの対象回帰128合格（core-regression.log、終了0）。同じ実行ファイルでservice_vector、moe3_award、short_freeze、exec_registration、candidate_carriage等39合格（core-funding-award-regression.log、終了0）。manual TB1 capacity measurementは既定ignoreの1件。Pythonの隔離時計・障害時の進行停止10/10（historical-clock.log）。G09前提調査：既存のhost95とIBM停止時T12 datadirはローカルにあり、それぞれfiles.jsonのSHA256がverified.jsonと一致し959/953ファイルの存在とサイズを確認。各ファイルの内容照合、履歴再生、発効と資産継続は未試験。元DBの変更なし。

G01隔離node型検査：cargo check --locked -p kaspad --bin misaka-rfc12-private-node --features private-integration-clock,evm 終了0（node-check.log、2分38秒）。short_freeze87容量測定もcoreテスト実行ファイルで個別に実行して合格（short-freeze-measurement.log）。debugの32証明書/96署名×5試行は0.689–0.730秒/試行。実ブロック速度・通常速度の検証には数えない。次はpaid-devnet CLIの対象回帰、CLI debug、node releaseを直列実行する。

G09保存元の完全性を読み取り専用で再検証。host95 959件、IBM 953件の停止時DBについて、manifest SHA256、パス集合、各ファイルのバイト数とSHA256がすべて一致した（t12-stopped-database-check.json）。移行候補はまだこれらのDBを起動していない。履歴再生と資産・旧契約照合は未実施。

G02資金準備。過去の候補75 outpointごとに保存済み支払鍵への参照を特定し、既存6鍵のML-DSA-87公開鍵から導出したスクリプトが75件すべての保存済み出力と一致した。秘密値は報告や証跡へ出していない。照合に使うOpenSSLはML-DSA対応のHomebrew版。現在のUTXO・責任予約・支出額と用途は4台の選択状態で別途確認する。型検査修正後の65ソース/試験ファイル差分SHA256は62e7b0ecd072c5424579dbe37d26f3a64575fc3be15e0fff93c1a876f7edc7c3（compiled-source-inputs.json）。Linux環境には停止中のColima arm64プロファイルが存在。公開候補のtarget ABIと実行環境はまだ未確定。

G01 CLI paid-devnetのRust回帰はlib 7件とbin 25件が合格、実SmolLM2資材とscratchを必要とするretained replayの1件は既定ignore（cli-regression.log）。debugビルドは成功（cli-build.log）。CLI埋め込みcommit 88501446af6a73820979581c89bbf532aecb8577、SHA256 eddc55426a70dde63d66ef58b4d1b3891fb513504a59aaf96375c885ee9e9772（cli-artifact.json）。Git commitは基準HEADで、ビルドに含めた未コミット内容は上記ソース差分SHA256とファイル別ハッシュを参照。隔離ノードreleaseビルドは同じ直列ジョブで稼働確認。マシン空き30 GiB。

G02復元の初回観測を組んだ。作業ツリー外のrestore_observe.pyは既存の4 DB・genesis・時計ファイルを利用し、全公開待受をloopbackに限定して、候補のcommit・private-integration-clockと4台のnetwork IDを照合する。最初の観測はheartbeat/受賞生成なしの一定tipで行い、候補75件のUTXO行とcommit済み親状態の資料応答予約を4台で照合する。確認後は起動した4プロセスを停止する。releaseジョブ成功後に同じ候補で実行する直列の待機ジョブを開始。実走結果はまだない。

G01追加：既存の合意core対象バイナリで通常網の発効境界・Mainnet profile・計算/搬送/保持軸・Court原子的予約拒否・原資返金/復元の17ユニット回帰が合格（profile-and-economics-unit.log）。実台帳でのG03/G05/G09の合格には数えない。

G01隔離ノードreleaseが13分47秒で終了0。default/EVM/private-integration-clock/private-integration-config、埋込commit 88501446af6a73820979581c89bbf532aecb8577、SHA256 588c2eca43a265e123db68c15fe48013d31d4a53f9c687509cee6aebfeed1cb0（node-artifact.json、node-release.log）。統合実動・全G01判定は保留。

G02既存4ノードを候補releaseで復元。4台が同じgenesis/params/schedule、選択tip ce372085…d1219、header DAA 1826、blue 3653、virtual DAA 1826、親state root 8d84e5dd…e389a、UTXO commitment d992abe9…80961で一致。時計コマンド1796716725550 msを4台が復元した。75候補中15が未使用、うち2は認証済み親状態に資料応答予約あり。その他13の内訳は第2世代claim手数料11と次世代向け資料応答入力2。13件は現tipの完全な資金用途を確認する前の候補で、2件以上の独立工程を賄うには出力追加が必要。復元照会は終了0・4台停止。次heartbeat slot、資金分割・成熟と連続受賞は未検証。証跡 restored-utxo-observation.json、restore-node-{1..4}.log。

## G11 StudioのNode不要採掘（必須）
G01–G10に追加。公開T12への接続・配備・送信は行わない。既存の隔離4ノードをStudioの複数ユーザーが共有し、Studioごとに別のローカル鍵・支払先・認可・journalを使う。Studio本体の通常UI/APIから実LLM推論・有償登録・Original提出・通常のG14/Final/受賞まで進み、4台の受賞/報酬状態と各Studioの表示が一致することを要求する。CLI単体、mock、旧free-prompt railでの成功だけではG11を合格にしない。

既存Studio checkoutは /Users/wata/Downloads/MISAKA-Studio（HEAD d2197d4）。指定元 MISAKA-BTC/LLM-Studio の main 27b5a1d を同一checkoutの llm-studio/main に取得。HEADと21/7コミットに分岐し、取得先の差分が既存未コミット7ファイル中6ファイルと重なる。既存差分を保全。現時点では両側のremote_miner.rsに有償登録〜Originalのmine-paid-series呼び出しがなく、既存palw-remote-minerとfree-prompt gateway/railは別の入口。Studio側は、Nodeの合意受付・証明書/登録/受取先の認証・署名journalを受け持つ通常有償workerを起動し、その診断と選択済み受賞を表示する接続が必要。既存のCLIローカル署名を利用し、シードやmnemonicをRPCへ送らない。

検証では独立した2ユーザーの通常受賞と報酬照合に加え、Studio再起動、RPC切断、別の正規peerへの変更、同じpacketの再送、期限切れ、reorgについて、元登録・元期限・署名バイト・受賞/報酬帰属を確認する。誤network/profile・古い証明書・異なる受取人で先へ進めないことを確認。UI/APIの受理・選択枝の受付・受賞・経済成熟を区別して記録する。release候補完成判定はG01–G11全合格を要する。

初回Studio変更：通常リモート採掘の設定で、json+指定、大文字ホスト、既定ポートで表記を変えた同一wRPC URLを複数ノードとして渡すことを拒否する。異なるポートは既存のpeer ID照合に委ねる。対象Rust回帰を既存target領域で開始（studio-remote-regression.log）。有償worker接続とG11実動は未実施。

G11 Studioローカルのremote_miner対象回帰は終了0。test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 258 filtered out; finished in 0.01s 公開T12へ接続する既定ignoreは実行していない。

G11有償worker起動をStudioの既存remote-miner開始・停止APIに接続。Node設定のmisaka_cli_path・明示Borsh endpoint、remote.paid_seriesのローカルmanifest・通常checkpointを使用し、misaka mining mine-paid-seriesを動かす。隔離ではNodeNetwork::Devnet＋genesis manifest/SHA256/economics＋numeric loopbackの組だけをdevnet-1に送る。既定outboxを旧remote-minerから分け、設定値・コマンドに秘密値を載せない。ローカルCLIのcheckpoint追加は選択headerとそのPALW状態carriageを同じBorsh接続で認証し、新規登録署名前、保存済み登録再送、Original生成前、Original追跡・再送時に照合する。旧worker起動は既存経路。Studioの対象回帰11合格（studio-paid-worker-regression.log）、CLIのpaid_submission回帰22合格（cli-studio-checkpoint-regression-r2.log）。初回CLI試験は内部follow関数に渡す引数の宣言ミスでコンパイル停止し、修正後に全対象合格。CLI、UI、Studio runtimeのビルドを直列実行中。Studio APIの実機起動・支出認可・2ユーザーの実受賞・報酬表示・復旧は未検証。公開T12への操作なし。

G11ビルド完了。misaka paid-devnet debug SHA256 5c8167272da186478bae1c8ef11e87d158235fc9ed53d91b97bc2039ada94ec6、misaka-studiod debug SHA256 67c6c3dea14e098578299140f994ad7882c0143bcfb5d2e261286e072aadb01c、Studio UI build成功。既存4ノード候補binaryは変更なし。ローカルHTTPのStudio通常開始APIを立ち上げ、実binaryのCLIを起動し、空の認可をRPC接続前に終了1で拒否、その結果がStudio APIの状態とログに返ることを確認（studio-paid-api-smoke.json）。このguard試験のみmock backendを指定し、推論は実行していない。正規の新規認可を使った起動、4ノードの実受賞、報酬表示と障害復旧は引き続き未検証。

G02正規資金準備。4台で既存11手数料入力の残高・owner・同一tipと認証済みbonds/auxを照合。2件の別用途の資料応答入力および既存Court予約は使用しなかった。通常のML-DSA native送金で各5出力、各500,000 sompi手数料の11取引を作成し、署名済みintentを保存後にrelay。templateの容量に合わせblue 3654–3657の4 heartbeatで全55出力を選択枝に包含。分割後合計6,861,023,992 sompi。再起動で残りを再送した際のmempool重複は、RPCのmempoolEntry名を修正し署名済み取引の内容と照合した。最後のtip eeb5ebff…6175f、blue 3657、header/virtualともDAA 1828が4台一致。候補 node 588c2eca…1cb0を使用し、全ノード停止を確認。加速は最後の計測区間で時計コマンド261.930秒／実21.745秒（約12.0倍）。100倍目標は未達。Metal探索は起動したが、採用nonceをMetalが供給したという証跡は未確認。保存先はfund-split-completed.jsonとfour-node-normal-fee-inventory.json。55出力のClaim/役割への割当、現在の正規PREPAREDから作る新規認可、連続受賞は未完。

G02資金・稼働コホート。未署名のunsigned-funding-allocation.jsonに2件分の通常carrier用36入力、producerアドレスと一致する別の候補2入力を分離し、17件を未割当として保持。資料応答の入力と資金上限は新しい署名済み条件に従って別途照合する。生成2のfee stagingにあるROLE carrier 21件の全入力を4台の選択状態で未使用かつ既存資料応答予約なしと照合。4つのready-fee.seedから公開支払scriptを導出して照合し、既存各common-fees.jsonの入力・packetを全て残したままROLEの21件を追加。旧版はrole-fee-plan-backupに保存。採掘用38候補とのoutpoint重複なし。

blue 3657・DAA 1828の4台で同一の認証済み状態を確認。現コホートは第2世代 b926f4d21035…、EXEC close blue 3642・締切DAA 1828、PANEL close blue 3654。過去2件のPREPAREDは存在するが、新規登録には両者とも閉じている。第2世代ROLEの窓はblue 3694/3742/3766/3790/3814/3852、公開DAA 1937、締切1969。ROLE freeze・抽選・次代コホートはまだない。旧common-readerはfunded permit horizonで停止した一方、今回のCLIは4台とも既存Claimの選択carriageを検証し終了0、同じ現行SDKで上記roundを4台照合（funding-cohort-observation.json、current-cohort-native-review.json）。閉じた期限・seedは変更せず、通常の時計とブロック生成で第2世代ROLEの開始直後blue 3695に進めるジョブを開始。結果 role-pace-fleet.log。新規２件の認可・受賞は未達。

G02第2世代ROLE開始を既存4台で実証。補充したROLE費用21件を読み込んだ同じDevnetを起動し、blue 3657から3695まで38個の選択ブロックへ進んだ。終了0、4台でheader DAA 1847・tip a9e6ba2e9c00…592c、停止確認。観測区間35.496秒、時計コマンド進行2,654.014秒（約74.8倍）。既存時計の通常上限・1回120秒制限とclock permitを使用。holderのROLE VSS完了ログはnode 3・4で確認。node 1・2の完了と4台のReady包含、ROLE freeze、次代handoverは未確認。既存ROLE期限と署名は変更していない。証跡はrole-clock/checkpoint-3695.json、role-clock/blocks.ndjson、role-pace-node-*.log。

G02 ROLE通常holderのReady実証。blue 3695で4席のprivate VSS custody 64/64ファイルを確認し、通常holderのfee authorityからReady 16件が4台のmempoolに到達した。blue 3808までに16/16が4台の選択枝で受理、close直前blue 3851の認証済みReady cutは4 dealerとも適格。証跡 role-ready-by-peer.json、role-ready-selected.json。

ROLE closeを止めた原因。4台で対象fee outpointを逆引きすると、通常holderがTB1CRF01をblue 3816/DAA 1907で搬送し、署名済みROLE freeze位置blue 3852より早くfeeを消費。blue 3851/DAA 1925でも認証済みfreeze行は存在しない（role-freeze-early-relay.json）。previewはReady cut直後から署名を許し、合意はexact blue 3852でだけfreezeの効果を適用していた。RecoveryRoundの既存受付境界を共通化し、通常holderの生成を候補blueが元のcloseでvirtual DAAがrelease前の場合に限定。合意条件・期限は従来どおり。早すぎる3815、直前候補3851、正常3852、遅い3853、DAA締切同値の回帰ソースを追加。修正版releaseビルド開始（node-role-freeze-fix-build.log）、まだ未検証。4台はblue 3851で停止、正規closeは未通過。旧fee消費済みのため置換入力を選択台帳で再照合してから再開する。

G02資料応答資金。blue 3808時点、同じsupplierのアドレスで親状態の資料応答予約・coinbase・指定Bondを除外した候補は2,200,000,000 sompi×2件（supplier-response-inventory.json）。現行local policyの2×859回の有償応答を両Claimに別々に賄える入力は未確定。正常fee・受賞原資・ROLE feeの候補と区別する。

G02 ROLE修正版の再開準備。既存の早期carrierの同一支払scriptへのchangeを、元入力・選択ブロック・現UTXO・Bond不在・資料応答予約不在について4台で照合する手順を用意。成功後に既存planのrole-freeze.packet 1行だけを同じholder署名権限のchangeへ替え、元planと旧署名journalを保全する。修正版release build（node-role-freeze-fix-build.log）終了0後に、同じ隔離4台で照合・停止・置換・blue 3852限定の通常holder実証を直列実行するジョブを開始。修正版ソース差分SHA256 1039b643c3f9a4df0844ae45edbdd9b04ea064cb89b3e08f01c388b76d603ddb（role-fix-source-inputs.json）。結果未確認。

資料応答資金の試算。現行manifestのnative carrier Massで reply 62,772、reference 30,924、1件あたり2×859=1,718応答。現在の2,200,000,000 sompi×2を、それぞれscriptを維持した通常自己送金（手数料500,000）で1,275,000,000および924,500,000 sompiへ分け、各ペアのreply/reference手数料650,000/325,000 sompiとすると、両出力が最終changeの保守的Mass下限を上回る。ペア最大1,675,050,000 sompi、protected pair Mass 93,696。根拠 supplier-capacity-estimate.json、supplier-pair-funding-plan.json。ここでは未署名・未送金。現在のROLE closeを先に実証し、その後に選択枝を再照合して実行する。

G01 ROLE freeze修正版の隔離releaseは終了0（13分16秒、node-role-freeze-fix-build.log）。埋込HEAD `88501446af6a73820979581c89bbf532aecb8577`、コンパイル対象差分SHA256 `1039b643c3f9a4df0844ae45edbdd9b04ea064cb89b3e08f01c388b76d603ddb`、バイナリSHA256 `a0ff90195b4e42e6b8af343e6f0b00521765ca23a24de16119fecdc51c52e8e5`。featureはdefault・evm・private-integration-clock・private-integration-config。隔離genesis、params ID、schedule IDは node-role-freeze-fix-artifact.json に記録。追加の締切回帰は別途実行結果を記録する。

G02検証手順。ROLE freezeの認証済み行を確かめた後、既存supplierの2入力を通常送金で各2出力へ分ける。残高だけでなく、親の選択状態証明を4台で照合し、Bondおよび既存Court予約を除外する。専用の送金補助は既存debugキャッシュのnativeトランザクション実装に対しコンパイル済み。署名・送信・選択枝包含は別途証跡で判定する。ROLE公開では、同じ4台で通常holderが生成・送信するfreeze certificate、release batch、certificate referenceの搬送と、認証済み次世代4席の確定を確認する。

G02 ROLE freeze修正を4台で実動確認。旧早期carrierのchange（624,481,152 sompi）が4台の選択枝で未使用で、owner scriptが一致し、Bondと資料応答予約に無いことを確認。holder 3の既存fee planの該当1行だけを更新し、元planと署名journalを保全。初回の復元ランナーは既存証跡を再作成しようとして止まったため、読み取り専用のchange照合を呼ぶようランナーのみ訂正して再実行した。通常holderはblue 3851・DAA 1925で同一取引を4台へ送信し、元のclose blue 3852・DAA 1925の選択枝に包含。blue 3853・DAA 1926の4台の認証済み親状態で同じfreeze行とmask 15（4 dealer）を確認。証跡 role-freeze-fee-replacement.json、role-native-freeze-mempool.json、role-native-freeze-selected.json。公開DAA 1937、締切1969のまま。

G02資料応答用の通常送金2件がいずれもblue 3854・DAA 1926で選択され、4台で元の2 UTXOの消費と、1,275,000,000＋924,500,000 sompiの出力ペア2組を同じ支払scriptで照合した。各500,000 sompi手数料。署名前に同一の認証済みbonds/auxとUTXOを全台で確認。実際の後続Claimへの予約・応答・回収は未実施。証跡 supplier-pair-send-intent.json と supplier-pair-selected-outputs.json。

G02通常holderによるROLE公開を4台で実証。公開下限DAA 1937に到達後、freeze certificateをblue 3876、release batchを3877、certificate referenceを3878で受理。blue 3879・DAA 1939の親状態証明で、第3世代assignment `e1bfa0390979f2c4…` と選出4席を全台照合。ROLE公開ランナー終了0。証跡 role-native-release-certificate.json、role-native-release-batch.json、role-native-release-reference.json、role-native-successor-selected.json。役割世代の選出までで、運用鍵の登録、世代発効、PREPARED、2件の有償Claimと受賞は別段階。

ROLE手動CLIのfund-tb1-role-freezeにも合意と通常holderの同じ判定を適用。締切より前の候補に関連費用を署名できた従来のCLIプレビューを、次候補が署名済みcloseと一致し公開前のときだけ進める。追加ソースは隔離ノードの上記digestに含まれないCLI限局差分。対象の追加型検査は未実施。

G02第3世代の運用鍵4件を通常のTB1KEY02で登録。各carrierのfee UTXOは同一選択状態で未使用・同一payer script・Bondなし・資料応答予約なしを照合し、後続Claim候補、受賞原資、既存fee planを除外。blue 3880〜3883に4件を選択、blue 3884・DAA 1941の認証済み状態で4席のowner、assignment、各鍵を照合。ランナー終了0（bind-generation3-fleet.log、Devnetのgeneration-3-binding-*-included.json、four-node-generation-3-operational-keys.json）。

G02第3世代が発効。第2世代の4席が生成した定足数3の通常authorizationを4台のpreviewで同じauthority `a8395cd7106a6186…` に照合。同じfeeの保留Txを先に通常holderが送信していたため、CLIの二重支出拒否後に、既存packetの完全一致を検証して同じ取引を再利用。blue 3885・DAA 1942に選択し、認証済み後継rowを4台で確認。元服務開始DAA 1970に通常CLIでepoch startを行いblue 3942・DAA 1970に包含。blue 3943・DAA 1971の4台で第3世代のcurrent handover・親・前世代round・assignmentを照合。証跡 generation-3-authorization-selected.json、generation-3-start-selected.json、four-node-generation-3-handover.json、activate-generation3-fleet-r2.log。公開接続なし。

第3世代holderの手数料候補数はworker 1/2/3/4で24/13/19/14。UID別の既存plan・Claim/原資候補・選択枝の資料応答予約を除いた計数で各15の初期枠に対しworker 2が2件、worker 4が1件不足。次の選択tipでBondを含め候補を再照合し、通常送金で不足分を補う。証跡 generation-3-holder-fee-stock.json。既存Claim/Studioユーザーの枠、受賞原資は別途確保する。

### T12＋Studioの残りセッション見積り

第3世代発効時点で、残り標準6セッション、見積り幅5〜8。各回は同じworktree、同じ隔離4台を前回の確認点から再開する。新しい不具合や自然当選の実測で見積りを更新する。

| 残りの回 | 終了条件 |
| --- | --- |
| 1 | G01の修正回帰と、第3世代の費用・通常holderのReady/PREPAREDを確認。独立する2件の新規有償採掘を登録し、EXEC公開からOriginal締切までを確認 |
| 2 | G02の2件連続実受賞とG03の並行受付。G11ではStudio本体を使う2ユーザーの受賞・報酬・再起動・接続先変更を実証 |
| 3 | G04〜G06のCourt実回収、経済・市場、ネイティブ送金・現行EVM |
| 4 | G07の障害、reorg、署名journal、archival/pruned IBD、GC |
| 5 | G03/G08の容量境界、長期負荷、時計・profile・容量を公開T12設定に合わせた通常速度 |
| 6 | G09/G10の保存済み正規T12履歴の更新リハーサル、Linux配布候補、発効条件・更新・復旧手順 |

今回の差分回帰とCLI検査は同じtargetで直列実行。成功後に同じ4台を起動して不足holderを通常自己送金で補充し、既存の予約・Bond・先行fee権限を除外して60件を確認する。既存4台の停止中に新しいfee planの各15行を追記して再起動し、通常holderのVSS・PANEL/EXEC ReadyとTB1JRD02を観測する。現時点はランナー準備までで、回帰・補充・PREPAREDの実績は別に記録する。

G01追加回帰 `palw_tb1::rebootstrap::tests::role_freeze_accepts_only_the_signed_close_before_release` は1合格・失敗0。テストバイナリのコンパイル12分58秒、実行0.00秒。早期・直前・署名済みclose・遅い候補・公開DAA境界を照合。証跡 role-freeze-boundary-regression.log。追加CLIのソースSHA-256目録 `63fdff6e45ad496f76dd2d76ea4553abf6b44ac9729dd63718140c2cec8edbf8`。隔離ノードのソース目録との差は paid_submission.rs のCLIプレビューのみ。

G11のコード点検で、従来のStudio有償起動はworkerのOriginal包含までを追い、受賞・POSITION計上を同じローカル認可に結び付けて再照会する表示が未接続と確認。認証済みの選択状態から、手元の署名済みOriginal、元Ticket、Final、受賞、POSITIONを一緒に照合する読み取り処理を準備中。既存のネットワーク・RPC・合意受付を使用する。Studioの実受賞として計上した件数は0。

G01 paid-devnet CLIの追加型検査は終了0（2分01秒）、debug buildも終了0（5分48秒）。ROLEの次候補制限を含むCLI SHA-256 `18bc0adf81bb70191375e2035eeb57614f8f9744e520700c67f5a1b25fbefe43`。証跡 cli-role-freeze-check.log、cli-role-freeze-build.log、cli-role-freeze-sha256.txt。

G11 StudioのNetwork画面と通常runtime APIに、同じBorsh接続とチェックポイントで既存outboxの報酬を照合する入口を追加。表示結果を照合時の選択tipに紐付け、再照会や接続先変更では古い結果を使わない。POSITIONは8桁の精度を保持して表示する。UI型検査は終了0、Studio runtime・CLI連携のビルドと実台帳の確認は個別に記録する。

G02 holder補充の初回起動は、旧inventoryを配列順でworkerに対応付けたためnative署名前にpayer不一致で停止。各workerの旧署名権限と一致する既存fee planから正しいownerを復元し、手数料候補はworker 1/2/3/4で19/24/14/13と訂正した。worker 3・4の通常自己送金がblue 3944・DAA 1971で2件選択。4台で同一の出力10件を確認した（generation-3-fee-refill-selected.json）。各holder用の15件、合計60件のBond・予約・未使用を再照合し、第3世代のfee planを既存行と署名journalを保全して追記済み。直後の再起動はローカルTCPポートの予約待ちで開始前に止まったため、待受の停止を確認し同じ4台を再起動する。

G11 同一の受賞・会計照合をnode CLIのread-onlyサブモードと既存Studio APIへ統合。CLI debug SHA-256 `f1e06e868262844471b8221c4dbe2328b527f1a4d88233cb8dd3c6ae4d05907a`、Studio runtime SHA-256 `f9df72153d50f8c07d2e43e66c4b05d9ea66bda884ed9970426c57cb31d3201a`。Studio remote_minerの対象回帰12合格・失敗0、runtimeとUI build終了0。証跡 cli-studio-rewards-build.log、studio-paid-rewards-regression.log、studio-paid-rewards-runtime-build.log、studio-paid-rewards-ui-build.log。G11の2ユーザー実採掘・受賞は未検証。

G11 Studioの通常APIの読み取り実動。2つの別データ領域で `GET /api/v1/network/remote-miner/rewards` を実行し、既存4ノードの異なるBorsh peerへ接続。各Studioを停止・再起動し接続先を切り替えて、同じ隔離genesis・選択tip・state rootを認証した。フルNode追加なし、ローカル採掘outboxは空、実採掘・受賞・報酬0件の読み取り試験。証跡 studio-live-reward-smoke.json。

2026-12-07 G02 第3世代のPANEL準備は不合格。復元直後に高速時計を進め、私がprivate VSSの完了を確認する前に元の第一境界blue 4010を通過した。blue 4011・DAA 2005を4台で保持して調べた結果、PANELのprivate custodyは選出4席で9/10/11/12レコード、4 dealerの完全holder数は2/0/0/0。認定には3 dealerが各3 holder以上を必要とする。正規private transferはblue 4010以降に再送できず、公開補正packetは0。EXECとROLEは各64/64を保存済み。次世代ではprivate custody照合を第一境界より前の必須条件にした。元の規則で第3世代ROLEと次世代の受付へ継続する。証跡 prepared-generation3-fleet-r2.log、generation-3-native-rounds.json、gen3-prepared-node-*.log。

別途、後続2件の独立認可では、既に分割した応答UTXOが別々でも、同じsupplier Bondのlotを順番に先取りすると、先のTicketが自然落選した場合に後続だけで先頭lotを確定できない。正規受付の `reserve` が先端の次lotと完全一致を要求するため、後続Jobの前に独立するsupplier認可・未拘束のBond枠を確認し、必要な応答資金をそれぞれの支払scriptに用意する。

同じ隔離4台のblue 4011の認証済みQF1行で、先行責任に拘束されている既存BondのindexはMiner 0、Panel 2、資料供給4と確認した。異なるローカル鍵を持つ候補からMiner 5・7、資料供給1・6を選び、各Bondはactive、Slash額・予約額・登録時拘束・稼働中lockは0と事前照会した。資料供給1と6には、それぞれの既存source sequenceから導出する次の独立lotを使う。費用は現在未予約の応答用現金UTXOだけから通常送金し、旧Bondは支出しない。証跡 disjoint-paid-bonds-4011.json。新しいsupplierへの送金・新規承認は別途実行結果を記録する。

G02第3世代のROLEはPANELとは独立に完走。64/64 private custody、16/16 Ready、元のclose blue 4532、公開DAA 2277からcertificate（blue 4556）、batch（4557）、reference（4558）の通常holder搬送を確認。blue 4559・DAA 2279で第4世代の認証済み4席が一致。証跡 role-generation3-fleet-r2.log、generation-3-role-native-ready.json、generation-3-role-freeze.json、generation-3-native-successor-selected.json。

G11既存の実PALW受賞の表示照合。第1世代で既に選択された署名済みOriginal（Claim b3993e6a…）を読み取り用outboxに置き、Studioの通常APIが現在の選択状態と照合。Studioを別のリモートpeerへ切り替えて再起動後も同じ受賞block 63b3b3119af5…、原資320,084,650,080 sompi、POSITION pendingを取得した。既存の受賞の再照会であり、新規Studio受賞としては数えない。証跡 studio-historical-award-verified.json。

G02資料供給の独立化を実動確認。未予約の応答用現金UTXOから、先行責任に使っていないsupplier Bond 1と6の支払scriptへ通常送金4件を行い、blue 4560・DAA 2279の4台で確認。各1,274,500,000＋924,000,000 sompi、各送金fee 500,000 sompi。認証済みsourceの次lotは独立して2および3。元supplier Bond 4や先行責任lotの支出はなし。証跡 disjoint-supplier-payment-selected.json。第4世代の運用鍵4件もblue 4565・DAA 2282で認証済み状態を照合（bind-generation4-fleet.log）。

G02第4世代を元のDAA 2310で発効。blue 4623の4台を最初のPANEL VSS境界より前で保持し、既存workerのprivate custodyが揃うまでクロックを進めない。世代交代前blue 4011と発効後blue 4623の認証済み親状態で、先行ClaimのMiner・Panel・supplier 3責任行が元lot・元期限を含め全台で同一であることを確認。証跡 generation-4-old-responsibilities-preserved.json、activate-generation4-fleet.log。新規受賞はこの保全確認と区別する。

G02第4世代のprivate VSS in-flight対策を実証。blue 4623・DAA 2311を保持した期間に、既存holder 4台でEXEC・PANEL・ROLE各64、計192の認証付きcustody記録が揃った。最初のpublic PANEL境界blue 4690には達していない。各holderの費用候補数は `generation-4-holder-fee-scan.json` に記録。不足を通常自己送金1件の5出力で補いblue 4624で選択した。Bond、旧予約、Claim・producer用資金を除外した独立60入力の検査は4台一致。証跡 generation-4-before-public-custody.json、generation-4-holder-refill-selected.json、generation4-worker-fees-staged.json。Ready・PREPAREDは別段階。

G11読み取り復旧の追加実動。保存済みの実受賞に対するStudio報酬照会は、設定先Borsh peerが到達不能の間にHTTP 502となり受賞結果を返さなかった。別の既存peerへ切り替えたStudioの再起動後、同じoutboxから現在の選択stateを再検証し、同じ実受賞と原資を返した（studio-reward-rpc-recovery.json）。採掘中の切断、重複送信、reorg後の受賞確認は別試験として残す。

G02原資producer用の独立fee cashも、通常native送金2件で既存の先行責任に使っていないBond 3の所有scriptへ移し、blue 4625・DAA 2312で4台一致（fresh-producer-payment-selected.json）。同じ世代のPANEL境界blue 4690を、192件のprivate custody照合後に通過した。第4世代の通常PREPAREDとStudioの新規Originalへ続ける。

G02通常holderで第4世代PANEL・EXEC Readyを各16件4台の選択枝に包含。TB1JRD02がblue 4963、親state proofはblue 4964・DAA 2481で一致してPREPARED成立（generation-4-native-prepared.json）。直後の登録前資金照合が、supplier Bond 6向けの別用途UTXO 2件と未署名の将来ROLE fee planの重複を検出。両方とも今後のROLE用なので、同一payer scriptの別未予約出力に差し替え、両supplier入力の残高と元ROLEの署名journalを保全する。新規有償登録はこの照合を通してから行う。

G02登録前の重複修正完了。4台で同一所有scriptの未使用・非Bond・未予約2入力を選び、未署名の将来ROLE fee 2行だけを入れ替えた。再起動後、2件のClaim carrier 36入力、producer 2入力、supplier 4入力を同じ選択枝で独立・未使用・非Bond・予約なしと確認した（generation-4-paid-inputs-verified.json）。署名済みcloseの直前blue 5001に到達。最初のローカル認可作成はOSのOpenSSLでML-DSA公開鍵を導出できず終了したため、確認済みのHomebrew OpenSSL 3.6.3を使い、同じ親から再開。受付・署名はまだ行っていない。

G02/G11第4世代のStudioユーザー2件分の初期採掘認可を作成。blue 5001の同一親で正常template候補blue 5002・DAAを4台で照合してから生成。別々のローカルMiner鍵・受取先・Borsh接続・outboxと、一意の新規nonceを設定。個別のCLI authority検査が両方成功し、各slotのfunding集合は互いに素、executorとproducerもユーザーごとに異なることを確認。正規G14・Final・受賞権限を別の担当に用意。証跡 generation-4-paid-authorizations.json、authorize-gen4-at-close-fleet.log。登録の包含を別に判定する。

G02/G03/G11第4世代の通常Studio登録は不合格。2ユーザーとも署名・送信前に停止。slot 0は `winner service verification capacity exhausted`。slot 1は私が古い短縮入力のdecode上限1・葉上限98を採用したため、登録フレームに一致せず拒否された。登録済みフレームと同じ上限2・99、新規nonce、別のローカルoutboxでslot 1を再実行し、デコーダ検査を通過してslot 0と同じ検証容量拒否に達した。新規登録・Original・受賞は0件。4台で同一のblue 5001・DAA 2500を再起動後に確認し、元EXEC closeのblue 5002とPANEL closeのblue 5014は未通過。証跡 `generation-4-studio-intake-capacity.json`、`paid-studio-generation4-fleet-r4.log`、`diagnose-gen4-intake-fleet.log`。

4台の認証済み予約では、段階別予約以前のCourtマーカー位相 `(2,0,180)` と `(2,1,180)` が両方使用中。前者は先行受賞Claimに割当済み（hard DAA 1,454,616、資金期限 1,457,629）、後者は第2 Claimの受付で予約されたままOriginal未成立（hard DAA 1,454,967、資金期限 1,457,969）。1件あたり45,785,376,306検証単位、2件差引後の上限は45,773,800,976。現在のprofileは旧予約2件と競合し、後続2件の登録を収容できない。同じprofileのマーカー位相上限も2。既存契約を保全し、期限経過による解放と新契約の段階別共有をどの試験profileで検証するかは別途記録する。

G06 同じ隔離4台をblue 5001で再起動し、EVMのchain ID `0x4d534b`、EVM block 5001の本文・state root、gas price、zero addressの残高・nonceが4台で一致。EVM RPC観測と残高・receipt・市場読み取りのPython回帰19件が成功（`g06-four-node-evm-rpc-baseline.json`、`g06-evm-market-reads-unit.log`）。Rustの受理済み市場処理再生は4件合格。同じバイナリのEVM core全体は103合格・失敗0・既定skip 3件で終了0。native原資照合付き入出金、署名付き転送、revert、gas・nonce・receiptの対象を含む（`g06-evm-accepted-market-replay.log`、`g06-evm-core-regression.log`）。4台の実入出金・送金・deploy/call/revertは未実施。

G07 既存core試験バイナリSHA-256 `58861e4a6e73f16a93f0dd05a394440468fb1a267042011fd57a2fa875a8ca85` で、未割当枠の元期限後の解放、未受賞報酬予約の一回返却と再生、復元後も残る取得枠の保護が各1件成功（`g07-expiry-replay-regression.log`）。保存された隔離台帳上の期限経過・reorg・IBDは別途検証する。

G09/G10の配布条件の根拠を確認。現行リリース手順はLinux x86_64を静的musl、ARM64をglibc 2.39以上と定義し、`kaspad` と `misaka` のdigestとネットワーク識別子を各配布成分に要求する。`kaspad` の既定featureはEVM。隔離候補と公開候補の配布成分は別に検査する。停止済みColimaはARM64で、Linuxの候補ビルドと保存済み正規T12履歴の移行は未実行。

残り計画を更新。現genesisで元契約を自然に満了させる経路は、3件以上の同時受付を実証できないため、全合格までの回数見積りから除く。RFC-0020 §4に対応する短窓の隔離genesisを採用する場合は、短窓profileの設定・境界回帰を加え、残り6〜8セッションを暫定見積りとする。その最初の回は署名前にOriginal枠・期限別Court枠・検証容量・資料保持と鍵domainを固定し、元4台のDBとjournalを停止保存したまま同じ4台を順次起動する。通常時計の実動と公開用Linux・履歴リハーサルは以前の受入条件を満たす必要がある。

G03 新しい段階別Court予約では、EXEC close時に認証済みPREPAREDから元PANEL closeのblueを取り出し、未割当枠に保存する実装を追加。選択枝がそのblueに到達し、Originalがない枠について、マーカー、検証容量、保持stock、未使用報酬を同一deltaで解放する。Originalが成立した枠は元の責務と会計に引き継ぎ、従来の予約は元の失効処理を使用する。初回コンパイルで試験側の位相一覧のmoveを修正し、再実行で合意coreの対象回帰12件成功・失敗0。締切前・締切当日・再走・未割当と割当済みの区別・delta再生とundoを確認した。同一バイナリのservice vector・未受賞の予約解放・Original日程境界の22件も成功。バイナリSHA-256 `acef4ea4ae649c932db253cca0750f55232c59a322da0bb2bd8b6f4df7ba5ba1`（`g03-staged-unused-original-expiry-r3.log`、`g03-g07-cutoff-related-regressions.log`）。既存隔離台帳の予約解放は未実施。

G11 設定済みの `DAA:block` からDAAがCLI呼び出し時に落ちていたため、Studioで両方を引き渡し、CLIで選択ヘッダーをハッシュ検証してからDAAを照合するよう修正。有償worker起動と報酬照会で同じ入口を使い、従来CLIのブロックハッシュ単体入力も受け付ける。Studio画面にローカル有償採掘認可manifestの設定欄を追加。RPC設定を変更して元に戻した場合や変更前の応答が遅れて届いた場合に、以前の報酬表示を復活させない。Studio runtime対象回帰12件合格、UI型検査終了0（`g11-studio-checkpoint-daa-regression.log`、`g11-studio-paid-authorization-typecheck-r2.log`）。CLI回帰・新バイナリによる実動は別途判定する。

変更ソース目録は `g03-g11-cutoff-checkpoint-source-inputs-r2.json`。Node/CLIの基点は `88501446af6a73820979581c89bbf532aecb8577`、変更入力SHA-256 `6a92959d26095a08ef01d877f3a4a6f75e6fdd82c556aa36dbe0273250c49d4d`。Studioの基点は `d2197d4744b817fb476eb02a0b1cb0000aef263b`、変更入力SHA-256 `19ef6ec378dc53d85588213d31eac1cccee5d824ce57cc7be407e1ec303e5a96`。4台は引き続きblue 5001で停止している。

G08 停止時の4台でDB・WAL・ノード内資料保持ディレクトリ・署名journal・ログを計測。対象2,902ファイルの論理合計282,492,059バイト、inodeの重複を除いた割当291,598,336バイト、実ボリューム空き25.76 GiB。割当値にはAPFS共有extentが重なる可能性がある。停止時に残ったRocksDB WALは合計144バイト。応答者の別領域や実走時のpeak、合意台帳上の保持stockはこの計測の対象外（`g08-v5-stopped-storage-baseline.json`）。DB複製なし。

G11 有償CLIの回帰23件成功・失敗0。Studio UIのproduction buildとStudio runtime・paid-devnet CLIのdebug buildは終了0。CLIの埋込みcommitは `88501446af6a73820979581c89bbf532aecb8577`、SHA-256 `554c33baaad821035f3fe6ddc571354182ba7ae29efd7333c1b95346e9a8a2dd`、Studio runtimeのSHA-256 `a0ab37dff496ca46c9b61ff3eebc9423ed182afabf28ebafc0ba154ad4f38260`。証跡 `g11-cli-paid-submission-regression-r3.log`、`g11-studio-ui-build.log`、`g11-studio-checkpoint-daa-artifacts.txt`。

G11 新CLI・Studio runtimeを既存4台の隔離台帳に接続。ブロックに対応しないcheckpoint DAA 1972を報酬APIがHTTP 502で拒否し、通常Studioから起動した有償workerも、実在の未署名採掘認可をロードした後にDAA不一致で停止した。新outboxに署名済みファイルなし。正しいDAA 1971に直して別peerに切り替え、Studio再起動後に保存済み受賞block `63b3b3119af5…` と原資320,084,650,080 sompiを再確認。同じruntimeが有償採掘認可欄を含むUIアセットを配信した。終了後に4台停止を照合（`g11-studio-checkpoint-daa-live.json`、`g11-checkpoint-daa-fleet-r2.log`）。新規登録・Original・Studio受賞の計上は0件。

G01/G07 未割当枠の修正を含む隔離用ノードreleaseは12分07秒で終了0。埋込みcommit `88501446af6a73820979581c89bbf532aecb8577`、SHA-256 `0f6253c1590b30dab5b9bbd0bb0d4d895386006262aaaaf7ad8f433a0a0f83c0`、default/EVM/private-integration-clock/private-integration-config。genesis・parameter ID・schedule ID・旧capacity policyは前バイナリと一致。証跡 `g03-cutoff-node-release.log`、`g03-cutoff-node-release-artifact.json`。

G07 新releaseで同じ4 DBを開き、blue 5001・header/virtual DAA 2500の選択tip・親・PALW/UTXO commitmentを照合。旧Court予約2件の元期限・位相・割当有無・service vectorと、保持stock各20,089,560バイトが4台で一致。新契約のOriginal失効索引は旧予約に作られなかった。確認後は全台停止。証跡 `g03-v5-cutoff-compatibility.json`、`g03-cutoff-compatibility-fleet.log`。実台帳の旧履歴全体の再生、reorg、pruned/archival IBDは未判定。

G07 pruned schedule 2件、archivalの時計・受付policy 2件、複数GC境界の判定3件は成功。QF1資料の「本体なしと破損を区別する」試験と「再起動復元・最後の所有者GC・undo」試験は、kernel route未設定の試験環境で初期化に失敗した。前者は今回のCourt修正前と修正後の試験バイナリで同じ失敗を確認した。両fixtureへ同モジュールの有効化済み設定を適用し、隔離releaseと互換性確認が終わり次第、対象回帰を直列実行する。証跡 `g07-pruned-archival-retention-diagnosis.log`、`g07-source-cold-restore-fixture-r1.log`。実台帳IBDとGCの合格は未判定。

試験設定を修正したQF1資料回帰は2件とも成功。prunedでの本文欠落と破損の区別、共有本文のcold restore、最後の保持ownerのGCとundo/redoを確認した（`g07-qf1-source-fixture-r2.log`）。4台の実IBD・GC検証とは別の結果。

G04 分割申立の署名済み断片が元Claimの搬送予約に限定され、座標・所有者・ネットワーク・末尾断片の長さに結び付く回帰2件が成功（`g04-split-filing-transport-regression.log`）。隔離台帳上の裁定・Slash・実回収は未実施。

### G09–G10 更新・復旧リハーサルの入力と照合順

保存済みの公開T12履歴は、前回rolloutの4台一致点DAA 24,339、前回発効の実観測DAA 24,618、旧本文の再取得確認点DAA 13,494を照合に使う。履歴側のparameter IDとschedule IDはリポジトリ既定の `release.json` と異なる。再起動前に保存履歴のgenesisと前回の有効profileを両方固定する。停止DBの論理サイズはhost95 6,563,663,976バイト、IBM 6,548,965,088バイト。計測時の実空きは26.61 GiBで、12 GiB下限を残して大きい方を1世代展開すると余裕は約8.50 GiB。候補の新しい発効DAAは未確定。証跡 `g09-saved-history-rehearsal-inputs.json`。

新CLIで前回配備profileをオフライン再構成した。既存4台の観測とgenesis・parameter ID `448983ff…623d`・schedule ID `771fa22b…1669` が一致し、今回評価したDAA 24,339・24,617では有償受付targetと容量が未有効、24,618・24,619で有効。前回profileには遅延受賞の共有Courtが入っていない。保存済みT12履歴をこの照合で起動・再生したわけではない。証跡 `g09-t12-previous-profile-*.json`。

今回の段階別Court予約に必要な `original_window` は署名済みcapacity policyの識別子に含まれる。T12と既存隔離genesisの初代復旧検査は旧初代policy IDへ固定されているため、数値を変えた隔離clockだけで新契約の受付を検証できない。旧IDで受理された世代と予約を読み続け、新契約の発効境界から別IDを選ぶ手順が必要。Mainnetの署名済みgenesis profileで新旧IDの読取り、T12旧復旧境界、新しい日程検査を含む対象回帰3件は成功（`g09-signed-capacity-profile-regression.log`）。公開T12の新profileと発効点は未確定。

1. 旧履歴の元manifestを再照合する。使用する停止DBは1世代に絞り、保存元を保持した上で使い捨ての復元領域で起動する。公開ピア、公開用署名、DNS seedを使用せず、選択tipと公開履歴のprofileを起動時に照合する。
2. 発効前の同一選択点で旧版・候補版のheader、PALW/UTXO commitment、EVM state root・nonce・残高、Bond、TB1、MAD2、POSITION、未決報酬予約を照合する。DAA 13,494では保存済み本体digestと取引順序を比較する。pruned側の欠落と取得失敗は別々に記録する。
3. 新しい境界が採択されたら、境界直前・境界・最初の適格な後続点およびその再起動後を照合する。元契約の当事者・残高・予約・期限が保持され、初回の新規処理だけに新規条件が適用されることを確認する。新規発効に使う値は候補のgenesis、parameter ID、schedule ID、Linux両ABIの実バイナリdigestと一緒に固定する。
4. 発効前に差異があれば先へ進まず、旧版で取得した停止時のDBと同一設定で復元して元のrootを確認する。発効後の分岐や会計差異では、現DBと非巻戻しjournalを保全する。版を戻す操作は、旧設定で再生できる最後の保存点と採択済みの復旧境界を照合してから隔離でリハーサルする。

### G02・G11 Court容量不足時の通常worker

第4世代のStudio有償workerが終了した原因を、登録署名前のCourt容量拒否まで追跡した。CLIで認識済みの容量拒否を型付きで返し、同一tipに留まる間は再署名・再試行をせず、選択親が変われば同じ認可・checkpoint・元期限を再照合するよう変更した。選択枝の異常は容量不足と区別し、元登録journalが先に保存されていた場合は元packetを復元する。2ユーザーの有効な既存認可と別々の空のoutboxを使い、4台のblue 5001を維持してStudio通常APIから待機理由と終了操作を確認する。回帰・CLIビルド・実走は直列実行中。発効条件と容量上限は元台帳の値を使用する。

登録回帰2件、paid_submission回帰23件、paid-devnet CLIビルドが成功。CLI SHA-256 `96c65d8f18b18319daccee38dae697567b801b8eb6188e2cfa718a2bd407ce84`、Studio runtime SHA-256 `a0ab37dff496ca46c9b61ff3eebc9423ed182afabf28ebafc0ba154ad4f38260`。差分ファイルは `g11-court-capacity-wait-source-files.json` に記録。

同じ隔離4台と通常Studio APIで、2ユーザーともblue 5002・DAA 2500の候補について検証容量不足を1回報告し、tipがblue 5001に留まる間は動作中のまま待機した。明示停止後のoutboxには署名済みファイルなし。4台のtip一致、全台停止を確認。新規登録と新規受賞は0件。選択親の変化後に実登録へ復帰する試験は未実施（`g11-studio-court-capacity-wait-live.json`）。

G10 `cargo tree --locked --offline` で、Linux ARM64 GNU・x86_64 muslの `kaspad` と `misaka-cli` の本体・ビルド依存を確認した。両ABIで通常 `kaspad` にEVM実行とEthereum RPCが含まれ、隔離時計・隔離設定・paid-devnet・試験fixtureは4件の配布用依存グラフに含まれなかった。試験依存には現れるため別に記録した。成果物のビルド・起動・ABI確認は未実施（`g10-public-default-feature-evidence.json`）。

### G10 Linux ARM64 通常構成のビルドと隔離起動

基点 `88501446af6a73820979581c89bbf532aecb8577` とその未コミット差分を固定し、Rust 1.93.0・Zig 0.16.0で `cargo zigbuild --locked --offline --release --target aarch64-unknown-linux-gnu.2.39 -j 4 --timings` を対象別に直列実行した。`kaspad --bin kaspad` は24分07秒、`misaka-cli --bin misaka` は16分21秒で成功。package既定featureを使用し、`kaspad` はEVM・Ethereum RPCを含む。隔離時計・隔離設定・paid-devnetは含めなかった。完全な基点commit、tracked差分SHA-256 `07a3c0a94b4022a173185c54a89ddcf2e512f5d131526704eca520c387887241`、未追跡ソースSHA-256、Cargo.lock、toolchainを `g10-arm64-source-inputs.json` に記録。ビルド前後のソースを照合した。

| 実行ファイル | SHA-256 | ABI |
|---|---|---|
| `kaspad` | `28fd3fc2ae53a124bd9d6326deefab8e18a5a6b99c3405b262d726eb97d42d36` | AArch64・glibc 2.39 |
| `misaka` | `7c04dc6f6b8ca660c436ac83f8094998e360c050f307bb8b7d22b667512cab19` | AArch64・glibc 2.39 |

既存Colima環境の欠落したUbuntu 24.04 base imageを同一配布物から復元し、公開assetのSHA-256と一致を確認した。Ubuntu側でもバイナリのSHA-256が一致。経路なし・loopbackのみのネットワーク名前空間で `misaka` の設定確認と `kaspad` の起動・停止を実施した。新規の試験用DBだけを開いた。両者のgenesisとparameter ID `4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e`、schedule ID `150dfc19b6ba278259e6b672bf91e0d9d275a1ac08372ad1dd10c9f3dac43b8d` は `release.json` の既定値に一致した。12秒では起動時モデル検査の途中だったため50秒で再試験し、ノードの起動・停止を確認した。証跡 `g10-arm64-verified-artifacts.json`、`g10-arm64-ubuntu-node-identity-r2.log`、`g10-arm64-kaspad-zigbuild.log`、`g10-arm64-misaka-zigbuild.log`。

この既定設定は前回T12配備で使ったparameter ID・schedule IDと異なり、前回発効DAA 24,618で有償受賞target・容量が無効。ARM64のビルドと隔離起動は成功。保存履歴での移行、採択済みの発効境界、x86_64 muslは未検証。G09/G10の合格判定は保留。公開T12への接続・送信・配備なし。

### G10 Linux x86_64 musl 通常構成のビルドと隔離起動

同じ基点commitと同じ製品ソースで x86_64 musl の `kaspad` と `misaka` をビルドした。ARM64固定時からの差分は上記の `PLANS.md` 追記。Rust 1.93.0 のx86_64 musl targetを使用し、既存targetに両製品を一括で `--locked --offline --release -j 4 --timings`、package既定featureでビルドした。Zig 0.16.0の内蔵リンカーは `.cargo/config.toml` の `--allow-multiple-definition` を受理せず両製品で終了101。Rust/C++の静的PIEの小さなリンク試験を通した上で、ZigのC/C++コンパイラを維持し、リンクのみClang 22.1.3＋rust-lld 21.1.8に切り替えた。元のフラグを維持し、Zigのx86_64 libc++ / libc++abiを静的リンクした。リポジトリのビルド設定は編集していない。再試行は25分10秒・終了0。ソース固定情報、リンカーアダプタ、初回と再試行のログは `g10-amd64-musl-source-inputs.json`、`g10-amd64-linker-check/clang-musl-lld`、`g10-amd64-musl-zigbuild.log`、`g10-amd64-musl-zigbuild-r2.log`。

| 実行ファイル | SHA-256 | ABI |
|---|---|---|
| `kaspad` | `75364633c3f0e3129eacf091290895fb9c2bf1e52f0e606810194ff3830f999d` | x86_64 musl・静的PIE |
| `misaka` | `e3b46c6a546318170d8a94c73065c7728d6234ce9fedb6265f077d24946670bc` | x86_64 musl・静的PIE |

両方のELFに動的ローダー、動的依存、GLIBCのversion要求がないことを確認。ARM64 Ubuntu 24.04上のRosettaで、外部経路なしのネットワーク名前空間を使用し、CLI設定確認とnode起動・停止を実行した。初回85秒はモデル検査が続いていた。再試行は識別子が揃ってから停止し終了0。両バイナリのgenesis、parameter ID、schedule IDはARM64と一致。再試行では新規の試験用DBを使用した。x86_64ネイティブ環境の試験と公開履歴の移行・発効は未実施。証跡 `g10-amd64-verified-artifacts.json`、`g10-amd64-ubuntu-node-identity-r2.log`。両ABIのビルド・隔離起動は成功し、G09/G10全体は未合格。公開T12への接続・送信・配備なし。

### G06 隔離4台の通常LMC・EVM実動

隔離 `devnet-1` の既存4 DBをblue 5001から再利用した。通常ウォレット・入出金ロック系CLIが隔離プロファイルのコマンド許可リストから漏れていたため、UTXO list・sendとEVM deposit-lock・claim・refundを許可対象に追加した。数値loopbackと `devnet-1` の制限、およびwallet接続時のgenesis・parameter ID・schedule ID認証を使用する。別networkと非loopbackの負例は接続前に拒否。node SHA-256 `0f6253c1590b30dab5b9bbd0bb0d4d895386006262aaaaf7ad8f433a0a0f83c0`、paid-devnet CLI SHA-256 `3beaaabeaf424d25cc5556bfc26682527ffc2984fabf606726f0fe15307875fb`。CLIビルド終了0（`g06-cli-paid-wallet-build.log`）。

既定の最大額優先選択の上位UTXOは今回の未割当在庫に含まれなかったため、4台で未使用・所有・Court予約なしを照合した未割当outpoint 1件を指定し、通常のML-DSA-87送金ビルダーで1 LMCの送金を作った。`submitTransaction` で競合する別送金を拒否し、元送金をblue 5002で全4台が選択した（`g06-live-native-selected.json`、`g06-live-native-conflict-rejected.json`）。

同じ台帳で0.5 LMCを通常CLIからlock・claimし、4台でEVM残高を照合した。使用済みlockの再claimは拒否した。EIP-1559送金、deploy、成功call、revert、F002の1,000,000 sompi出金を通常のEthereum JSON-RPCで実行。署名鍵は隔離用に生成しローカルに保管。送金のraw payload包含はblue 5005、その後の選択ブロックでreceipt成立。最初の試験は包含時点にreceiptを要求して失敗したため、後続選択での受付を別に検査した。4台のnonceは5、receipt・EVM state root・出金UTXOが一致。blue 5014・DAA 2506で、入金500,000,000,000,000,000 weiと送金者・受取人・出金・gasの合計が一致。gas 1,214,984 weiのうちbase fee burn 1,063,111 wei、producer tip 151,873 wei。既存Court予約2件の期限・turn・搬送枠・資料stockを照合した。旧第4世代のPANEL close blue 5014に到達したため、その採掘認可の再利用を試験前提にしない。証跡 `g06-live-final-accounting.json`、各 `g06-live-evm-*-selected.json`、`g06-live-evm-withdraw-native-utxo.json`。G06の隔離実動は合格。公開T12への接続・送信・配備なし。

G07追加実動。取引完了後に既存4 DBと同じ可変時計で全台を停止・再起動した。新しいpeer IDの全4台でblue 5014の選択tip・PALW/UTXO commitment、既存Court予約2件、EVMの5 receipt・state root・残高・nonce・出金UTXO・会計が再起動前と一致した。検証後は全停止。証跡 `g07-post-evm-restart-accounting.json`、`g07-post-evm-restart-comparison.json`。工程途中のrestart、reorg、pruned/archival IBD、GCは引き続き別判定。

### G07 同じ隔離4台での選択枝再編と空DBからのIBD

既存4 DBの共通点 blue 5014／DAA 2506を使用。既存の2台ずつを順に起動し、それぞれで同じ隔離EVM送金者のnonce 5を使った別送金を通常JSON-RPCで受理した。短い枝はblue 5016／DAA 2507、長い枝はblue 5019／DAA 2509。4台を既存DBで開いた後、長い枝の5ブロックを通常 `submitBlock` で渡して収束を確認。短い枝側で `getVirtualChainFromBlock` が2ブロックの除去と5ブロックの追加を返し、短い枝のreceiptおよび受取残高が消え、長い枝のreceipt・残高・nonceが直接受理した2台と一致。完全な4台再接続後も同一tipを確認。分岐前のEVM receipt 5件、F002出金UTXO、Court予約2件の元期限・turn・保持stockを保全。選択header、PALW/UTXO commitment、PALW補助状態、EVM state rootは4台一致。PoW・時計は既存Metalと可変時計を使用。DB複製なし。証跡 `g07-live-reorg-result.json` と両枝の `g07-reorg-{a,b}-branch.json`。

同じ4台目のポートに空DBの受信ノードを順に起動し、通常P2Pで3台の既存状態に追いつかせた。4台目の元DBは保全し、空DBからの再構築をpruned構成・archival構成で直列実行した。各受信者はgenesis・block/header count 0から5,020本のblock bodyを処理し、IBD成功をログで確認。接続指示後の照合までpruned 11.520秒、archival 11.497秒。両構成でblue 5019の選択tip、PALW/UTXO commitment、EVM state root、receipt 6件、F002出金UTXO、PALW補助状態、採取3点のblock bodyが既存peerと一致。証跡 `g07-live-ibd-pruned.json`、`g07-live-ibd-archival.json` と各受信ログ。受信DB実割当は63 MiB・65 MiB。検証後は全台停止。公開網への接続・送信・配備なし。

G07の実reorgと通常IBDの両構成は合格。この台帳のpruning pointはgenesisのため、非genesisのpruning proof／snapshot import、複数GC周期、各採掘工程途中の障害復旧は未判定。以後の既存台帳再開点はblue 5019／DAA 2509、選択tip `c4efe2a652310b00…`。Court検証枠は旧2件が引き続き使用中。

### G08 既存4台の時計実測とheartbeat継続負荷

既存 `devnet-1` の4 DBをG07完了点blue 5019／DAA 2509から起動し、通常のheartbeatを96本ずつ2回生成した。両回とも既存Metalワーカー、4台の時計反映、ネットワーク設定・状態carriage照合を使用した。2回目は4台の独立した読取RPCを並行化し、ポーリング間隔を60 msから30 msにした。合意・時計の上限・署名済み契約は同じ。blue 5211／DAA 2605で、2件の旧Court予約と各20,089,560バイトの保持stock、分岐後に選択済みのEVM receiptを4台で照合した。検証終了後は全台停止。

| 実測項目 | 1回目 | 2回目 |
|---|---:|---:|
| 選択heartbeat・header DAA | 96本・+48 | 96本・+48 |
| 計測実時間 | 86.587秒 | 87.621秒 |
| 設定倍率／実測倍率 | 100／77.99倍 | 100／77.05倍 |
| header DAA / 秒 | 0.5544 | 0.5478 |
| 4台の合計RSSの観測ピーク | 1,058,029,568 B | 1,095,811,072 B |
| 4台の合計CPUの観測ピーク（1コア=100%） | 277.2% | 289.8% |
| GPUデバイス全体の観測ピーク | 97% | 97% |
| Metalの探索hash数／有効nonceを得たbatch数 | 1,633,681,408／96 | 1,722,023,936／96 |
| P2P送信合計／受信合計 | 295,190 B／295,190 B | 1,486,177 B／1,486,177 B |
| WAL割当の観測ピーク | 111,280,128 B | 130,170,880 B |
| 同一tipを確認したサンプル | 31／31 | 31／31 |

ディスク実空きの観測最小値は16,314,515,456バイト（15.19 GiB）。DB・WAL・node内retention／TRACE・署名journal・ログを区別して記録した。今回の負荷には新規Claimがなく、対象node内ディレクトリのretention／TRACEは0バイト。選択状態上の保護済みCourt保持stock 40,179,120バイトは別計上で、元の量を保持した。2回目のjournal論理サイズは4,376,051から4,665,143バイトに増加。割当ピークはサンプリング値で、APFS上の共有extentと物理使用量を同一視しない。GPU使用率はデバイス全体、nonce探索量はMetalワーカーの実測。証跡 `g08-steady-resource-summary.json`、`g08-paced-resource-summary.json`、対応する `*-observed-result.json` とメトリクスNDJSON。

4台の並行照合では時計倍率が改善しなかった。2回の実測header DAA速度をそのまま外挿すると、先行予約の元期限1457629まで約30.6日。今回は100倍目標未達。多数Claim・Court搬送を伴う負荷、通常T12設定での自律採掘、複数GC周期の実証は残る。公開T12への接続・送信・配備なし。

### G11 実際に再編されたチェックポイントでのStudio復旧

G07で外れたblue 5016／DAA 2507の短枝を、G08後の既存4台（選択blue 5211／DAA 2605）で検証した。短枝ヘッダーが所在し選択枝から外れていることを通常RPCで照合。既存のStudio runtime SHA-256 `a0ab37dff496ca46c9b61ff3eebc9423ed182afabf28ebafc0ba154ad4f38260` とpaid-devnet CLI SHA-256 `3beaaabeaf424d25cc5556bfc26682527ffc2984fabf606726f0fe15307875fb` を再利用した。

別々のStudioデータ領域2件で、通常settings APIからpinを書き換え、両方の報酬APIが外れた枝をHTTP 502で拒否し受賞内容を返さないことを確認した。同じStudioを動かしたまま正しいpinと別peerへ変更し、さらにStudioを再起動した。既存Originalを保持するユーザーは以前の実受賞（320,084,650,080 sompi）を照合でき、別ユーザーの空outboxには報酬を返さなかった。各outboxの内容は同一。別々の第4世代採掘認可でも通常Startを実行し、短枝のpinでは署名前に停止、正しい選択pinへ切り替えると元のEXEC close期限を `paid_window_expired` と判定した。両者とも署名済み出力0件。元契約・元期限を流用せず、4台のtipは同じまま。公開P2P・RPCへの接続なし。終了後にStudio・隔離4台を停止した。

証跡 `g11-studio-real-reorg-recovery.json`。本試験での新規Studio受賞は0件。選択枝から外れたpinの拒否、接続先変更、再起動後の既存報酬照合、元期限切れの署名前停止は実証済み。2ユーザーが通常Studioから新規受賞するG11の必須条件は未達。

### 短窓genesisへの切り替えと残りの検証順

ユーザーの切り替え許可後、v5の4台を選択blue 5211／DAA 2605の観測後に正常停止した。既存のDB、Court予約、署名journal、G06・G07・G08・G11等の証跡を元の場所に保全し、4台分のファイルツリーと証跡のSHA-256を `v5-preservation-before-short-court.json` に記録した。旧ノードとCLIの同一バイナリも保存した。G05の旧台帳でMOE3市場・取引許可・既存受賞の経済保留状態を4台で読取確認した。買付・売却の署名や送信は行っていない。

新しい `MSKPDV04` は別のgenesis manifest、鍵、DB、署名journalと時計を使う。4台の既存loopbackポートと既存Metal探索を再利用する。isolated profileでのみmerge-set上限を10とし、4位相の期限別Court予約とOriginalの日程検査を有効にした。公開T12と既存v5のprofileは元の設定を使用する。Courtの個別証拠・分割・sourceの上限、同じ署名検査、経済成熟30 anchorを引き継ぐ。再実行予算はレートと窓の積を維持し、部位ごとの必要ターン数から期限を計算する。compute・transient MassはTB1領域を差し引き、保持stockを独立して計上する。実際のstorage Mass、選択枝上の最遅申立て、必要手数料と3件の重複受賞は実動で判定する。型検査ログ `short-court-core-check.log`。回復レビューの既存Python回帰は3件合格（`short-court-recovery-review-test.log`）。

初回releaseビルドは終了0。起動前のgenesis検査が、DAG設定の照合で短窓専用のmerge-set値を拒否した。組み立てと検証が同じgenesis固有の正規設定を参照するよう修正し、再ビルド前に軽量の公式genesis verifierで検査する。公開網および旧profileの既定値の照合は従来通り。Python回復レビュー3件と、段階ポリシーを取り違えた場合の拒否・PANEL締切の等号拒否を確認した（`short-court-recovery-review-r2.log`、`short-court-stage-policy-pins.log`）。

修正版の公式verifierはdebugビルド終了0。新genesis `e41ff0b08d27d46a…`、parameter ID `e51cfc6dc620f782…`、schedule ID `be99eaa4bdf6b188…` を取得。旧v5のgenesis、manifest、parameter ID、schedule ID、capacity policyが保存済み記録と一致。公開Mainnet、公開T12、誤ったmanifest pinは拒否した。新profileのhardは165,898 DAA、資料保持・責任は168,900 DAA。最遅notice後について、取得3,436・提出572・裁定4のマーカー機会と工程依存を4位相×40開始位置の160通りで計算照合した。署名前の初期・後継TB1日程レビューも終了0。EXECとPANELのclose差は48 blue、初期PANEL公開の開始はDAA 1509、契約の最遅Finalの試算は1546。4台内の受付、資金、署名済み取引、実推論、受賞の証跡はこれから取得する。証跡 `short-court-real-genesis.json`、`short-court-placement-review.json`、新Devnetの `recovery-calendar-unsigned.json`。

修正版のEVM・private-integration-clock付きMac releaseビルドは12分23秒で終了0。埋め込みcommit `88501446af6a73820979581c89bbf532aecb8577` と未コミット入力の目録 `short-court-node-source-inputs-r2.json` を記録した。ノードSHA-256 `e696194a972f3e867d8c20c3ee50fa3e6c208e718e07e84507f386c974f4b42d`。新4台が同じgenesisと識別子でloopback接続し、EVM chain IDは全台 `0x4d534b`。最初の2 heartbeatがDAA 0の同じ中継slotに入ったため、2番目は3台へ通常 `submitBlock` で同一ブロックを搬送した。受信3台が通常合意で受理し、その後のblue 3と4はP2Pで4台が選択した。DAA 40を目指した初回の走行は実空き12.25 GiBガードでblue 4／header DAA 1の直後に停止。古い再生成可能なdebug incremental cacheを2か所整理し、旧v5のDB・journal・証跡と新DBを保存して再開した（`short-court-disk-headroom.json`、`short-court-disk-resume-headroom.json`）。G02・G03・G11の新規受賞・重複受付はまだ計上していない。

再起動後に4台のblue 4と認証済み親state rootを再照合し、同じDB・時計でblue 81／header DAA 40へ到達した。初期の連続発効境界で旧handshakeを切断する規則が働き、同じloopback peerを通常 `addPeer` で再接続した。4台の選択tip、親state root、UTXO commitment、virtual DAAが一致。DAA 2→40全区間は23.75倍、発効境界の集中区間を過ぎたDAA 20→40は61.03倍。100倍目標は未達。新genesisのtreasuryと未使用fee float 8件を4台で照合し、正規テンプレートblue 82／候補DAA 40で初期TB1復旧の署名前プレビューが成功した。証跡 `short-court-four-node-recovery-cut-resume.log`、`short-court-fork-peer-reconnect.ndjson`、`short-court-initial-speed.json`、`short-court-fee-floats.log`、`short-court-initial-native-review.log`。

paid-devnet CLIのdebugビルドは5分16秒で終了0。埋め込みcommit `88501446af6a73820979581c89bbf532aecb8577`、SHA-256 `c943be0a291536cfc6aeb3e8be247737ea462048b4d7b9c3edc4b8f686ba8c83`。新genesisの前任4席のうち3席が、通常の内容照会とローカルjournalを経てTB1初期復旧を正規に署名。専用fee floatから支払い、取引 `86bdd89d19b0f0590…` をblue 82／DAA 40で包含した。blue 83／DAA 41から4台で復旧取引・承認assignment・担当assignmentを照合した。証跡 `short-court-paid-cli-sha256.txt`、`short-court-initial-recovery.log`、新Devnetの `four-node-funded-recovery.json`。

新台帳でSmolLM2のgenesis containerを通常取引により束縛し、MAD2服務委員の登録、実モデルのBFT YESと採掘許可を4台で照合した。初回票の署名は新規journalへのローカル鍵配置漏れで停止した。genesisに対応する4席の公開鍵と一致することを照合して配置し、既に包含された提案を再利用して元の期限内で票を集めた。独立した資料応答用の2出力を選択し、モデルへの資本配分を登録。配分はepoch 2／DAA 1452で有効化予定。初期workerの手数料60件は重複なし。4席の運用鍵束縛4件を通常取引で選択し、blue 101／DAA 50まで4台一致。署名済み期限を変更していない。証跡 `short-court-mad2-activation-resume.log`、新Devnetの `four-node-model-yes.json`、`four-node-supplier-response-inputs.json`、`four-node-capital-assigned.json`、`four-node-initial-key-carriers.json`。

同じ4台を停止・再起動し、blue 101の認証済み状態を復元して初期TB1服務開始のblue 209／DAA 104に到達。Studio候補の2ユーザー（Bond 6・7）へ新genesisの通常treasury送金で50 LMCずつ入れ、通常の分割取引2件で各12、合計24の互いに素なnative UTXOを確保した。blue 212／DAA 105で4台の選択枝・所有先・明細を照合。ユーザー別ローカル鍵・outbox・別Borsh peerの設定を作成した。Studioの有償認可は正規PREPARED後に作成する。最初のPANEL準備が開くblue 2650の手前、blue 2600へ同じ4台を高速進行中。停止位置で4台のtip・state rootを再確認する。証跡 `short-court-service-role-checkpoint.log`、`short-court-studio-24-fee-outputs-selected.json`、`short-court-pre-panel-pace.log`。

切り替え時点の見積りは標準6セッション。第1回の短窓profile起動、TB1・MAD2、初期資金の確認まで実施した。残りは標準5セッションの見込みで、自然当選と現行T12との移行差分の実測で更新する。

| 回 | 終了条件 |
| --- | --- |
| 1 | 短窓profileの型検査・ビルド、4台の同一genesis・parameter ID・schedule ID、通常資金と初期TB1・MAD2の復元 |
| 2 | G02・G03・G11を優先し、Studioの2ユーザーの実受賞、3件以上の責任重複、Ticket一回消費、報酬照合 |
| 3 | G04・G05の最遅申立て・搬送・Slash・実回収、経済成熟、POSITION発行・売買 |
| 4 | G07・G08の工程途中の復元、IBD・GC、資源・容量負荷、通常速度 |
| 5 | G09の保存済み公開T12履歴・資産・旧契約の再生と発効境界 |
| 6 | 最終ソースのG01・G06関連回帰、G10のLinux通常featureとx86_64ネイティブ検証、更新・復旧手順 |

短窓Devnetのblue 460（header DAA 229）で、新genesisとparameter ID・schedule IDを固定し、通常RPCの `tb1-successor-joint-ready` を4ノードで照合した。全ノードでまだ受付前。観測記録は `../mac-devnet-short-court/joint-ready-3a82f92e7a4f43697ccedce6fab8d773ef7a16f9d9183c0626515f1f732375830e0307264c6081ccc2cf1cbf8909e651ebe0f903c1df50c91561824489e97505.json`。初期workerの手数料設定には共同Ready提出用の独立入力があり、通常holderがEXEC・PANEL両方のReadyを確認して提出する。PREPARED包含とその親のstate carriageの取得は実動確認待ち。

短窓Devnetでは、2件のClaimに割り当てる資料応答資金を別々のsupplier Bond（4、5）に用意した。新genesisのtreasuryからBond 5所有者への通常送金2件（各50 LMC）はblue 582、592の選択ブロックに包含された。4ノードで実取引の入力・出力・釣銭が事前照合値に一致し、blue 592でBond 4の既存2入力とBond 5の新規2入力をすべて未使用かつCourt未予約と照合した。証跡は `../t12-candidate-88501446/logs/short-court-two-supplier-pairs.json`、`short-court-supplier-5-selected-transactions.json`。各Claimでの資金拘束、最遅申立に対する資料応答と受賞は未検証。

短窓Devnetのblue 724で、StudioのBond 6・7を対象に各18件、計36件の通常手数料入力を割り当てた。1ユーザーにつき登録・program 2件、Original 3件、supplier公開1件はユーザー側、Panel受取先指定3件、G14再実行・責任拘束3件、Final 3件、受賞3件は専用のworker手数料口座が負担する。2つのworker口座は隔離treasuryから各50 LMCの通常送金を受け、各12出力に分割した。4ノードで所有者・未使用状態・Court予約を照合し、36件相互、既設holderの60入力、資料応答の4入力と重複なし。ローカルの割当は `../mac-devnet-short-court/unsigned-funding-allocation.json`、資金の選択枝収録は `../t12-candidate-88501446/logs/short-court-worker-24-fee-outputs-selected.json`。工程ごとの実支出と受賞は未確認。

新genesisで実際のStudioユーザーディレクトリ2つを使い、通常のStudio報酬APIを照合した。Bond 6の設定は2番ノードのblue 796、Bond 7の設定は3番ノードのblue 802を返し、それぞれのgenesis、選択block、PALW state rootを4ノードで確認した。両outboxのClaimは0件。登録・採掘・受賞の試験は未実施。証跡 `../t12-candidate-88501446/logs/short-court-studio-two-user-initial-view.json`。両ユーザーのseriesは現在のduty assignmentとローカルの登録・採掘権限ファイルの配置先を参照する。

同じCLIの依存物でリンクした既存のjob検査器で、新genesisのSmolLM2クラス・disclosure・tokenizer・jobを照合。登録済みdecoderでdecode limitは2、必要traceは99 leaves、1件の予約は20,089,560 bytes、直接反証のcompute massは49,837、transient massは113,668。両ユーザーがこのjobを使う場合は同じ上限を採用する。証跡 `../mac-devnet-short-court/paid-smol-job-geometry.json`。同時受付容量と実推論の成否は未判定。

短窓DevnetのPANEL規則は1席、1つのEXEC closeにつき最大1件のOriginal。合意受付は同じcloseの登録件数全体にこの上限を適用する。blue 952の4ノードでkernel-auxのcommitmentを検証し、初代assignmentに対応するcohort authorityと後継未確定を確認した。Studioユーザー6は初代、ユーザー7はこのauthorityから確定する直接の後継を指定する。両方とも各closeのslot 0。初代の責任期間中に後継の受賞を実証するための設定で、受賞件数は未加算。証跡 `short-court-studio-cohort-selection.json`。

2ユーザー分のG14候補3席・Final・受賞の権限ファイルを通常CLIの `follow-paid-claim --inspect-authority` で10件すべて検査した。初代用のPanel受取先指定も準備した。後継用の受取先署名はassignmentが正規に確定してから行う。実再実行、Final提出、受賞ブロックは未実施。証跡 `../t12-candidate-88501446/logs/short-court-follow-worker-preflights.json`。

初代Studio Claim用の通常 `follow-paid-claim` を5プロセス起動。G14候補3席、Final担当、受賞担当が隔離ノードのBorsh RPCへ実接続し、EXEC前から選択枝を監視している。接続先と同時点の4ノードcheckpointは `../t12-candidate-88501446/logs/short-court-claim1-live-followers.json` に記録した。観測時点のworker出力packetは0件。Studio登録権限作成の事前確認はblue 1177で正規のclose親待ちとなり、権限ファイルを作成する前に終了した。

初代4 holderの永続journalで、EXEC・PANEL・ROLEについて各holder 16件、用途ごとに64件、合計192件の非公開VSS交換記録の存在と非空を確認。旧genesisの記録は参照していない。証跡には公開round、件数、4ノードのcheckpointのみを保存した。公開Ready包含・joint PREPAREDは別途検証する。blue 2600の既存ブロック生成終了後に同じ4ノードを引き継ぎ、公開Ready搬送を実際の選択ブロックで照合する時計制御を待機させた。

短窓genesisの資料供給Bond 4・5について、4ノードごとにSDKで同一選択blockのstate carriageを復元し、実UTXOと `SupplierFunding::covers_registration` を照合した。各入力対が1,718回の応答・参照を賄い、各回650,000＋325,000 sompi、総上限1,675,050,000 sompiで保護対象ペアのMass上限100,000に収まる。最終釣銭はBond 4が3,882,814,219／4,441,164,219 sompi、Bond 5が3,883,300,000／4,441,650,000 sompi。総上限を1 sompi下げると全8組で受付関数が拒否。読取検査に署名・支出は伴わず、各回の実搬送、期限内収録、Slash・回収は実動試験待ち。証跡 `../t12-candidate-88501446/logs/short-court-supplier-capacity-verified.json`。

初代Studioの制御は、4台一致のEXEC close親で初期権限が確定してから、Studioの通常HTTP APIで採掘を開始するよう待機中。同じ1台のMetal探索を前工程から引き継ぎ、登録グループ・EXEC証明書・自然当選時のOriginalが選択枝に含まれる位置を照合する。実提出・受賞は未実施。

blue 1536でG08の初代PREPARED前の資源基準値を採取。測定時の各ノードDBの割当は20,709,376 bytes、そのうち数字名のRocksDB WALは3,391,488 bytes。各ノードのprocess・connection・bandwidth・consensus・storageのRPC値とjournalの割当を `../t12-candidate-88501446/logs/short-court-resources-before-first-prepared.json` に保存した。負荷時・長期稼働・通常速度の判定は継続。

受賞原資を生成するproducerの手数料入力を準備した。短窓DevnetのBond 3所有者へ各50 LMCを通常送金し、blue 1611で2出力の選択を4ノードで確認。blue 1652で未使用・Court未予約、Bondの稼働状態と対象クラスを再照合し、初代用の1入力と隔離ノード1の起動設定を記録した。初代・後継のaward workerは同じproducer要求ディレクトリを使い、後継の権限検査を再実行した。現稼働ノードにはまだproducerを有効化していない。Final後の実補助金取得・受賞・原子的会計は未検証。隔離profileのsource markerを正規T12 featureの動作証跡に流用しない。証跡 `../t12-candidate-88501446/logs/short-court-source-producer-preflight.json`、`short-court-successor-award-queue-check.json`。

後継への引継ぎで、通常holderが認証済み後継のepoch-startを送るための専用入力が、初代の既設60入力に未設定だった。短窓Devnetのtreasuryからノード2の正規手数料支払者へ50 LMCを送金し、blue 1727で4台が同じ出力を選択。blue 1745で所有権、未使用、Court未予約、既設入力との非重複を確認し、初代assignmentの `epoch-start.packet` に限り上限700,000 sompiでノード2の通常fee planへ追記した。元の60件と署名journalは保全。稼働中のholderは起動時に設定を読むため、反映は次回の計画再起動時。後継確定・epoch-start包含はまだ。証跡 `../t12-candidate-88501446/logs/short-court-initial-epoch-fee-plan.json`。

初代PANEL closeの通常受付を確認。closeの親で選択済みOriginalの全件に対応する資料供給者署名が必要で、署名を含むTB1PNC01がない場合はPANEL receiptが成立しない。Bond 0側に通常送金で各50 LMCの手数料入力を2件準備し、blue 1897の4ノードで未使用・Court未予約を照合した。初代の供給者処理はblue 3009で4台のintakeとjournal・tilesを照合し、既存CLIのprepare・fund・submitで搬送するよう待機中。今回は隔離ホスト上の資料を参照し、リモート利用者から別ホストへの資料配送は未検証。供給者署名・PANEL包含・G14は未実施。証跡 `../t12-candidate-88501446/logs/short-court-panel-provider-fee-inputs.json`。

初代のPANELからFinalまでの観測を開始。Studioからの登録結果を待ち、選択済みOriginalの供給者署名、PANEL close、freeze・release・certificateの各carrier、選出1席のG14、Finalについて通常workerが作成した取引と4ノードの選択ブロックを照合する。blue 2145ではまだ初代の公開Ready前で、これらの包含・受賞実績はない。隔離supervisorには、実際のFinal包含後の再起動でのみ使用するproducer設定を追加した。起動時に3観測ノードの選択先端・Final・手数料UTXO・Court予約・Bondのクラスを照合する。既存の稼働中supervisorは引き続き初代holderのまま。再起動時の通常worker復帰と原資取得の合否は実動後に記録する。

blue 2564（virtual DAA 1282）でディスク空きが停止基準12.25 GiBを下回り、高速生成・4ノードが停止。直前200ブロックの仮想時計／実時間は83.91倍。空きが回復した後、同じDB・journal・時計で再起動し、旧permitによる先行生成を抑止した上で、異なる4 peerの選択ブロック、親state root、UTXO commitment、DAA、genesis・params・scheduleが停止時の値と一致した。証跡 `../mac-devnet-short-court/four-node-restored-2564.json`。同じMetal探索でblue 2600へ到達し、PANELの段階別検証を再開した。

この停止で、待機中の通常Claim follower 5件はWebSocketの短時間再試行を使い切って終了した。同じ初期権限で5件を再起動。待機中のtip読取で通信再試行を使い切った場合に、通常CLIが接続を作り直し、元のgenesis・parameter ID・schedule IDと照合した上で選択状態を取り直す修正をビルド中。署名・送信の再実行はこの検査の対象外。長時間のRPC切断と復帰を別途実際の隔離ノードで確認する。

初代PANELのReadyをblue 2749、EXECのReadyをblue 2901までに各16件確認した。両用途とも4 dealer × 4 holderの署名済み公開packetを16個の別々の取引が2ブロックで搬送した。全取引のpayloadとローカルの公開packetのバイト一致、各ブロックの選択状態、4 peerの独立したIDと合意識別子を検証した。証跡 `../t12-candidate-88501446/logs/short-court-initial-PANEL-ready-four-peers.json` と `short-court-initial-EXEC-ready-four-peers.json`。blue 2925で4台一致のjoint PREPAREDと親state carriageを取得。SmolLM2のepoch 2はDAA 1452開始、4台でminingAuthorized、11,000,000 block unitsの配分が有効。Claim登録・受賞は別判定。

短窓初代Studioで通常のremote-miner APIを起動。blue 2961で選択PREPAREDを開き、Studio側の初期認可から作成した有償登録5取引がblue 2962（DAA 1480）に4台で包含された。EXECのfreezeはblue 2968、release batchは2969、証明書参照TB1CRT01は2970（DAA 1484）。可視化用の子blue 2971で時計を維持した。PANEL closeは3010で、次候補2972から3009まで38通りの包含位置が残る。証跡 `../t12-candidate-88501446/logs/short-court-studio-6-registration.json` と同ディレクトリの `short-court-studio-6-certificate-reference.json`。

Claim followerの再接続修正版CLIの既存paid-devnet debug構成でのビルド成功。基点88501446af6a73820979581c89bbf532aecb8577を埋込み確認、SHA256 62b6fb16c933bb17e88a92aaa9fbb1f28f9e9f390a3a89e62774c59bcc611650。初回はincremental設定の差で別のcrate fingerprintを生成したため中断し、そのコンパイラが作った未完のworkingディレクトリ2件を取り除いた（2.35 GiB）。既存キャッシュのfingerprintを使用するCARGO_INCREMENTAL=0で完了。実Studio採掘は修正前に起動したCLIを使用中。修正版については同一Devnetを使用した9秒のRPC切断試験を開始した。

初代Studioの実推論を完走。EXEC証明書参照blue 2970、可視化した子2971から採掘し、`ticket_misses_target`で終了。署名済み33バイト閾値は上位バイト0・下位256ビットが2^255、実Ticket先頭はe1。Originalは0件。PANEL closeをblue 3010、空intakeの証明書参照を3022で4台の選択枝に確認した。前回のblue締切超過とは別の結果。先行登録の期限・責任を維持し、後継を正規ROLEで選出中。証跡 `../t12-candidate-88501446/logs/short-court-studio-6-natural-miss.json`、`short-court-initial-panel-close-selected.json`、`short-court-initial-panel-certificate-reference-selected.json`。

Claim待機中のRPC断は修正版CLIで合格。Studioユーザー7の後継用認可と隔離ノード1台のwRPCを使い、DAA 1496に起動。9秒間通信を遮断し、同一プロセスが2本目の接続を作成してDAA 1510で指定どおり期限終了した。署名packetは作成されなかった。本試験は待機中の通信復旧に限る。証跡 `../t12-candidate-88501446/logs/short-court-follower-reconnect-result.json`。

12月7日の短窓初代試行後の残り作業見積りは標準6セッション、目安5〜9。①後継ROLE・独立した採掘認可の反復と最初の実受賞、②2ユーザーの受賞・報酬、責任が重なる3件以上の受付・受賞・Studio復旧（G02/G03/G11）、③Court実回収・経済決済と既合格G06の関連回帰（G04〜G06）、④障害復元・IBD・GC（G07）、⑤長期負荷・通常速度と最終回帰（G01/G08）、⑥公開T12保存履歴での移行リハーサル・native x86_64 Linux候補・更新復旧手順（G09/G10）。自然抽選の回数と不具合修正で変動する。第1試行の自然落選を受賞件数へ加えない。

第2世代ROLEについても、16件の公開Readyを4台で確認した。通常holderのROLE freezeはblue 3172、ROLE証明書参照は3199。選出4席の鍵拘束後、先行世代の署名済み引継ぎがblue 3206で包含され、epoch-startが元の日程DAA 1630（blue 3262）で成立した。第2ユーザーが指定した先行authorityに対する後継assignmentを4台の状態から確認。旧世代の手数料61入力に対応する選択済み専用釣銭61件を照合し、新しい費用計画に割り当てた。各UTXOは4台で未使用、Court未予約、各actorの支出先・金額が一致。旧計画を保持して4ノード再起動、blue 3263・virtual DAA 1631で状態一致。証跡 `../mac-devnet-short-court/four-node-generation-2-handover.json`、`generation2-worker-fees-staged.json`、`four-node-gen2-fees-resumed.json`。第2世代の正規EXEC close blue 3642、PANEL close blue 3690。第2ユーザー用の通常worker 5件を起動した。第2ユーザーの新規登録・受賞はこの時点で未実証。

第2世代ではEXEC・PANEL・ROLE全用途で4 holder × 16件の私信交換を再確認した。blue 3331の各ノードDB割当は54,382,592〜54,386,688 bytes、WALは各17,862,656 bytes。2人目はblue 3421（virtual DAA 1710）のPANEL Ready直前。空きが12.25 GiBの停止基準を割り、4ノードと時計生成が正常停止した。4台で最後に観測したブロック・UTXO commitment・親state root・仮想時計・各fee planのdigestを保存。再開時は同じDBとjournalでこの選択点を照合し、PANEL Ready→EXEC Ready→PREPAREDから継続する。2人目の有償登録・受賞は未実施、実PALW受賞は通算0件。証跡 `../t12-candidate-88501446/logs/short-court-generation2-disk-stop-3421.json`。

後続試行のworker用50 LMCの独立した2出力はblue 3419までに4台で確認。これらを分割する2取引は署名済みで、容量停止時には24出力の選択確認が完了していない。再開時に保存済み取引ID、24出力、mempoolと入力の現況を確認する。証跡 `../t12-candidate-88501446/logs/short-court-following-worker-initial-funds.json` と `short-court-following-worker-fees-split-intent.json`。旧Claim・署名journal・旧Court予約は保全。

blue 3421からの再開処理を準備し、停止時のcheckpoint・仮想時計・4件のfee plan digest・隔離releaseバイナリdigestを現物と照合した。後続向けの署名済み分割2件について、再開時の選択済み出力とmempoolを先に確認し、未使用入力の場合だけ保存済みの同一取引を送る。保存済みpacketを使ったRPC模擬回帰で、4台の選択済み出力、mempool既知、同一取引の再送、別支出済み入力の拒否を各1件確認。実DB復元と24出力の照合は別途記録する。再開用スクリプトは `../mac-devnet-short-court/resume_generation2.py`。

同じ4ノードをblue 3421から復元。停止直前に永続化された直接のheartbeat子blue 3422も各peerで選択済みだったため、3421の保存済みstate・UTXO commitmentと3422の親・ブロック種別・時計を4台で再照合して継続した。保存済み2取引の24手数料出力はblue 3424で4台一致。第2世代PANEL Readyはblue 3430で16件が選択枝に入り、再開時にpayload全件を4台で再照合する。次のEXEC段階へ進む途中、blue 3468（virtual DAA 1734）で容量保護が再作動し4台停止。旧DB・journal・時刻を継続使用し、現行の空き基準を維持。第2Studioの登録はまだ。証跡 `../mac-devnet-short-court/four-node-restored-3421-verified.json`、`../t12-candidate-88501446/logs/short-court-following-worker-24-fee-outputs-selected.json`、`short-court-generation2-PANEL-ready.json`、`short-court-generation2-disk-stop-3468.json`。最新の復元事前照合はblue 3468で成功したが、再起動条件は実空き不足。

停止中に第2世代PANELの公開Ready 16件をローカルjournalと既存のcarrier記録から再照合。packetのタグとSHA256、dealer・holderの組合せ、取引IDの一意性、Ready窓内の搬送位置を確認した。再起動後は同じ検査に4 peerの選択ブロックと取引payloadの照合を加える。保存済みの4台照合結果がある場合も毎回RPC結果を照合する。証跡 `../t12-candidate-88501446/logs/short-court-generation2-PANEL-ready-offline.log`。blue 3468の復元事前検査は合格、Macの実空きは約11.6 GiBで4ノード起動は未実施。

容量停止の再確認。本番前の隔離fleetはblue 3468・virtual DAA 1734の保存点で停止したまま。Macの実空き12,475,899,904 bytesは起動・稼働下限13,153,337,344 bytesを677,437,440 bytes下回る。同じAPFSコンテナ以外に書込み用ボリュームは確認できず、保存済み公開T12履歴の移行試験にも復元先の容量が不足している。直前の稼働は空き約14.7 GiBから再度容量停止に至ったため、短時間の空き回復と安定して使える容量は区別する。旧DB・journal・Court予約・証跡・既存キャッシュを維持。容量確保後の最初の照合対象はblue 3468と第2世代PANELの4台payload、次にEXEC Ready、PREPARED、有償登録。

12月7日のユーザー指示に従い、Mac Studioの不要な作業生成物を定期整理できる条件を元checkoutと稼働worktreeのAGENTS.mdに追記。停止中に過去のdebug用consensus core incremental中間物2件を個別削除した。対象の割当は計10,431,509,888 bytes、実空きは27,068,895,232 → 34,227,605,504 bytes（約6.67 GiB回復）。本体・CLI、依存rlib、現行キャッシュ、DB、署名journal、Court予約、モデル、証跡は保全。実空き32 GiB前後でblue 3468から再起動を開始。証跡 `../t12-candidate-88501446/logs/short-court-mac-generated-cleanup-3468.json`。

同じ4台をblue 3468で復元し、停止前と選択ブロック、state root、UTXO commitment、仮想DAA、3つの合意識別子が一致。第2世代PANEL Ready 16件を保存済みpacketのpayloadと4台の選択ブロックで照合した。証跡 `../mac-devnet-short-court/four-node-restored-3468-verified.json` と `../t12-candidate-88501446/logs/short-court-generation2-PANEL-ready-four-peers.json`。同一の通常Claim follower 5件がRPC復帰後に動作中。

第2世代のEXEC Ready 16件の取引payloadをblue 3581までの4選択枝で確認した。joint PREPAREDはblue 3604。2人目のStudio本体から開始し、専用認可・独立資金による有償登録5取引がEXEC close blue 3642（DAA 1820）で4台の選択枝に入った。証跡 `../t12-candidate-88501446/logs/short-court-generation2-EXEC-ready-four-peers.json`、`short-court-second-user-initial-authority.json`、`short-court-studio-7-registration.json`。認可スクリプトの標準出力が初回ユーザー番号を固定表示していたため、実際の設定値を表示するよう修正した。登録とPREPAREDの保存証跡はユーザー7の権限を使用。

2人目のStudioでEXEC証明書参照をblue 3650に確認し、同じ通常CLIが実SmolLM2推論を実行。自然当選したOriginalがblue 3652で全4台の選択枝に含まれた。署名済みPANEL close 3690に対し38 blue前。Studio本体が当該Originalを `awaitingAward` と報告。生成したtilesの割当は約327 MiBで、資料・journalは保全。証跡 `../t12-candidate-88501446/logs/short-court-studio-7-certificate-reference.json`、`short-court-studio-7-original.json`、`short-court-studio-7-initial-claim-receipt.json`。現時点の受賞は0件。Final確定後の既存producer有効化を待機させた。

第2世代のPANEL closeはblue 3690、証明書参照は3702。選出Panel 1席の実SmolLM2完全再実行によるG14と、正規Final workerが作成したFinalを4ノードで選択確認した。実運転ではPANEL参照可視化後に仮想時計を止め、再実行中の待機を確保。blue 3703のDB割当は47,288,320〜47,312,896 bytes、WALは各4,395,008 bytes。証跡 `../t12-candidate-88501446/logs/short-court-generation2-g14-selected.json`、`short-court-generation2-final-selected.json`、`short-court-resources-gen2-during-g14.json`。Final後は同じ4ノードを既定の原資producer設定で再起動する。受賞・Ticket消費は別判定。

第2世代の最初の実PALW受賞を確認。最初の原資producerはSmolLM2を指定していたため、隔離profileが求めるBASE work検査で原資候補が選択枝から外れた。4台のRPCでBASE classとBond 3の権限を照合し、producerを既定BASEに変更して同じDBで再起動。通常award workerが要求した親に対して原資ブロックがblue 3708で選択され、受賞取引はblue 3710で4台一致。blue 3711を基準に、4台の署名検証済み状態から、元Ticket/予約slot、attempt、workの消費と受賞額の保存則を既存のreceipt検査で確認した。Studio本体を再起動し、通常の報酬APIで同じOriginal・受賞ブロック・受賞総額320,084,650,080 sompiの `awarded` を確認。責任期限DAA 170725は維持中。採掘ユーザーは7、最初のユーザー6は自然落選、総受賞は1件なのでG02/G03/G11は合格前。証跡 `../t12-candidate-88501446/logs/short-court-generation2-funding-and-ticket-confirmed.json`、`short-court-generation2-award-selected.json`、`short-court-studio-7-awarded.json`。採取スクリプトは受賞が選択された後にPathのimport漏れで一度終了したため、修正して同じ選択済みブロックから証跡のみ再取得した。

初受賞・Studio報酬再表示の確認後、同じ4台で第2世代ROLEの通常進行を開始。blue 3713まで選択確認。次の認可と受賞は、DAA 170725の先行責任が残った状態で検証する。稼働中の記録は `../t12-candidate-88501446/logs/short-court-generation2-role-progress.log`。

初受賞後、第2世代ROLEのReady 16件、freeze blue 3852、後継選出と4席の鍵拘束を通常経路で選択した。第3世代用18件の新規手数料、先行自然落選側の未予約・未使用資料応答入力、PANEL支払用の専用釣銭を4台で確認。blue 3882の4台の通常報酬読取で先行受賞とTicket消費を再確認。

第3世代のTB1HCR01は未包含。4台の認証済み状態とoutpoint読取では旧席・次席とも4/4の責任Bondが有効、署名文は構築可能だが `successor_ready=false`。証跡はblue 3887のheaderが公開する親（blue 3886、DAA 1941）で取得。先行Claimの実Court取得予約の最初はDAA 2160、turn (4, 0, 10)。次世代の署名済みPANEL close blue 4370・release DAA 2189に対し、`tb1_close_overlaps_material_turn` の到達上限は2188。認可DAA 1937〜1968の全域で2160が範囲に入り、既存のマーカー・close条件では両立しない。合意や署名済み日程は変更せず、時計をblue 3887で保持。第3世代の発効・登録・受賞は未実施。証跡 `../t12-candidate-88501446/logs/short-court-gen3-handover-verified-placement.json`、`short-court-gen3-entire-authorization-window.json`、`short-court-gen3-election-prior-award-retained.json`。

現行RFC-0014 §6との突合せでは、この拒否は新しいTB1割当から既予約を保護する規則に沿う。後続を通すため既予約を繰り下げたり、競合検査を外したりしない。連続処理の実装候補として、現在の割当時に確定している後継closeの上限を、新しいCourt予約の段階別配置へ署名前に取り込めるかを検証対象とする。後継開示の固定部分とまだ未確定のrole/状態を区別し、取得・応答・再実行・filing・裁定の元期限、位相、全容量軸と先行各義務を事前に検査する。保存済み第2世代の受賞と旧契約は移行・拒否の回帰証跡として保全。

blue 3887の4台の認証済みaux行から、取得3436・提出572・裁定4枠の署名済みCourt配置を再計算。後継第3〜5世代のclose上限2188、2528、2868を、新規予約を置く時点で既知として扱う反実仮想では、同じ位相0の取得開始2200、2560、2880がそれぞれ成立し、全段階の枠数と期限は同じ。既存契約には適用していない。40 DAA周期と取得最終期限143066では、位相0の最新取得開始は5640、同じ340 DAA strideで先取りできるclose上限は第13世代まで。単発の先取りだけで無期限の世代交代は保証できない。証跡 `short-court-gen3-prospective-marker-layout.json` と `short-court-continuous-role-runway-bound.json`。

合意の受理可否を保ったまま、TB1の予約検査を型付き理由付きで呼び出せるようにした。通常holderのdebug診断で、既予約とのmarker衝突、共有資源不足、日程不成立、既予約などを区別する。通常受付のOptionと結果は従来どおり。EVM・private-integration-config付きkaspa-consensusの型検査成功。短窓の実数値による配置回帰を実行中。既存liveバイナリは保存。

G05前半を第3世代の引継ぎ停止点で読み取り確認。受賞原資320,084,650,080 sompiと購入・LP・Panel・BFTへの配分の合計、MOE3の小数8桁と発行量=在庫+保有+retiredを照合。4台の `getMoe3Position` は一致し、ユーザー7のbalanceは0かつmarket terminal未成立。30アンカー成熟とPOSITION発行・売買は未実施。証跡 `short-court-gen2-award-g05-pending-market.json`。

G05の同じ選択点で通常 `moe3-award` RPCの保管状態も4台照合した。blue 3710の受賞原資は拘束中、適格後続アンカー0/30、safe frontier未到達、Court経済条件未成立、支出不可。受賞成立と経済成熟の別進行を同じ実受賞で確認した。証跡 `short-court-gen2-award-g05-custody.json`。

診断変更と配置回帰の結果。kaspa-consensus型検査は終了0（1m37s）。実測の段階数・期限での配置と過大予約の拒否を含むdeadline_calendarの11件が合格。再利用した同一core試験バイナリでTB1 stage capacity、Original資格、ROLE認可、共有役務の14件も合格。計25件、失敗なし。最初の試験起動ではfixture差し込みがエラーになり、試験crateのコンパイルを止めて差し込み後に再実行した。証跡 `short-court-role-capacity-diagnostic-check.log`、`short-court-prospective-court-calendar-regression-r2.log`、`short-court-role-capacity-related-regression.log`。live fleetは初受賞、旧Court予約と第3世代選出票を保持したblue 3887。新しい期限やmarker配置を発効していない。

### G02・G03・G11の残件と同一EXECでの複数受付

blue 3887の選択tipから、4台で一致した認証済み親状態（blue 3886、DAA 1941）を既存合意の配置・資源・保持stockの各previewに入力した。既存1件を残したまま、実登録と同じ需要で追加3件分の独立位相 (4,1,10)、(4,2,10)、(4,3,10) が成立。取得・filing・裁定の各最終時刻は対応する期限内。登録済みstock 20,089,560 bytes、同じ需要で4件合計80,358,240 bytes、上限134,217,728 bytes。追加4件は独立markerと役務検証量の軸で拒否。以前のROLE引継ぎ衝突と別の同一EXEC受付の事前結果であり、実署名済み複数登録の合意受付、全stageのstorage Mass・資料応答資金・実受賞は未検証。証跡 `short-court-multi-claim-capacity-preview.json`、`short-court-multi-claim-native-stock-preview.json`。

実選択EXEC close blue 3642の登録carrierは14,331 payload bytes、compute Mass 32,532、RPCのmass 10。PANEL payee方向3件は各11,986 payload bytes、各compute Mass 30,187。実PANEL close blue 3690のcarrierは7,576 payload bytes、compute Mass 25,777。既存1件の数値。証跡 `short-court-existing-close-wire-size.json`。

通常CLIは各ユーザーが署名したcontext・資金同意を1行ずつ持つが、単独の入力集合rootとEXEC carrierを組み立てる。合意では1ブロックに1つのEXEC carrierを要求し、そのcarrierにはslot順に複数行を格納できる。通常workerは保存済みの単独carrierと選択bodyの完全一致で再開する。複数ユーザーを同じcloseに載せるには、既存producer側で同じPREPARED・closeに対する各署名済み行を集約し、slot・資金入力の一意性、通常のモデルprogram搬送と全Mass軸を検査する。共通rootとfreeze確定後に通常のPANEL支払方向を集め、Minerは認証済みの選択bodyで自分の署名済み行・予約・証明書を照合して続行する。この接続は未実装。秘密鍵をproducerやリモートNodeに渡す必要はない。

隔離用 `MSKPDV05` を用意。既存v4と同じ短窓の時計・期限別Court規則を使い、PANELのOriginal枠を4件に設定。各OriginalのG14適格席は引き続き1席。既存manifestをpinで照合し、識別子と派生nonceだけを変えて別genesis用manifestを出力する。同じ入力の再実行で同一出力、誤pinは拒否。生成したmanifestのSHA256は `5cc3331564c12ed4dc191251219de7da6c02129e724352087e73e2e1f282d886`。私設profile付きkaspa-consensusの型検査は終了0。固定された旧DB・署名journal・責任予約を保持したまま、選択点はblue 3887。新profileの起動は保留。G02・G03・G11は判定前。

既存の合意loaderでv4・v5を別プロセスで読み込んだ。v4のgenesis・parameter ID・schedule IDは稼働中の4台の証跡と一致。v5のgenesisは `c84dd8ad8652bd3a236d2580bedc7df1e9f69ff8a84cb3d2e59420c2b5cb4e3d42615dfef671e1da0bea8567692cbd4a35bc847e8e1f84bc8409272ad1a710cb`、parameter IDは `6dcd907dc02043f04f0f7da3b0a862880c85cc3a8e8553eba37b81f706e2de1c`、schedule IDは `4cdd8d27374e63445c5d45933569b55863a8104c39ff5d2569ddbf2047ac22d8`。Court時計・stage容量policy・有効化DAA・Bond数は一致。v4 pinを使ったv5読込は拒否。証跡 `short-court-multi-claim-genesis-loader-comparison.json`、`short-court-multi-claim-genesis-cross-pin-rejected.log`。

同じ長さの4登録行、同じcarrier入出力、同じ共有payee/programを仮定したEXECの計算値はcarrier payload 55,635 bytes、集合compute Mass 183,266、1件時からのtransient Mass増分165,216。1 descriptorにつきprogramは1件を共有でき、同descriptorの再搬送は既存合意が拒否する。producerが実際に選んだ資金、異なるdescriptor、storage Mass、候補bodyの最終検査を別途確認する。証跡 `short-court-aggregate-close-size-preview.json`。

単独の通常登録CLIも、署名済み行列から共通入力集合rootとEXEC carrierを構成する既存型の処理を使うよう変更した。slot順と重複を先に検査し、失敗時は受け取ったfreeze課題を書き換えない。既存のcarrier署名・合意受付・署名journalの経路は維持。CLI型検査と対象carrier回帰を直列実行する。リモートからの署名済み行の収集、共通freeze承認、選択後の行単位復元は残件。

## T12公開判断までのセッション計画（2026-12-07更新）

現時点から候補完成まで標準7セッション、目安6〜10。G01〜G11全合格後、公開実施には別途の明示承認と1セッションを見込む。公開日は発効境界と更新枠の確定後に決める。公開発効・配備・公開資金支出の許可は現在の範囲外。見積りの主な変動要因は自然当選に要する試行数、複数登録の通常経路の修正、既存T12履歴の差異、x86_64ネイティブ隔離環境の確保。

| 判定 | 確認済み | 合格までに残る作業 |
|---|---|---|
| G01 | 先行候補のMacビルドと対象回帰、最新短窓profileの型検査とloader照合 | 追加修正を含む最終ソースの統合回帰・ビルド、実行ファイルのdigest |
| G02 | Studioの実SmolLM2・自然当選・Original・G14 1席・Final・実PALW受賞を4台で1件確認。Ticket一回消費と会計を照合 | 通常workerで最低2件の連続受賞、3件目と責任重複 |
| G03 | 先行1件に対する追加3件分の役務・位相・stockを実状態でpreview。旧予約との後継ROLE競合を再現 | 3件以上の実受付・受賞、期限別共有・上限超過・解放後再受付、実Mass・資金 |
| G04 | 反証・搬送の対象回帰 | 最遅適格申立、資料応答、裁定・Slash・実回収と配分、二重回収拒否 |
| G05 | 実受賞の原資拘束、保存則と市場保留状態を4台で照合 | 30アンカー成熟、報酬支出、POSITION発行・売買、モデルとROLEの経済処理 |
| G06 | 既存隔離台帳で通常LMC、EVM入出金・送金・deploy/call/revert・receiptを実証 | 最終候補の関連回帰 |
| G07 | 4台再起動、実reorg、archival/pruned IBD、状態一致を確認 | 採掘・Court工程途中の復旧、非genesis pruning、複数GC周期と再送 |
| G08 | 4台同期下の時計、heartbeat、DB/WAL・保持stockの初期実測 | 長期負荷、容量飽和・解放、通常時計・通常profileでの自律採掘 |
| G09 | 公開T12の停止DB 2世代の内容digest、旧profileと旧境界を照合 | 隔離再生、旧契約・資産保全、今回の発効前後、parameter ID・schedule ID |
| G10 | 先行ソースの通常feature Linux ARM64/x86_64をビルド。x86_64候補はRosettaで隔離起動 | 最終ソースの候補、x86_64ネイティブ実行、発効・更新・復旧手順 |
| G11 | Studio通常API・リモートNodeで1ユーザーの実受賞、再起動後の報酬表示。先行隔離履歴で接続先変更・reorg・期限停止を確認 | 別ユーザーも実受賞、複数ユーザーの帰属照合、同じ最終候補で復旧 |

| 回 | 作業 | 次へ進む条件 |
|---|---|---|
| 1 | 既存CLI・producerの複数行EXEC集約、資金・PANEL承認・選択後復元を接続。現行v4保存点を照合し、隔離v5を起動するための対象回帰を揃える | 複数署名行、重複と再送、選択bodyの照合が通る。旧DB・journal・予約の保存を照合する |
| 2 | 必要な一括ビルド後、単一4ノードでv5を運転。Studioの独立ユーザー2人以上で実受賞、3件以上の責任重複を実証。先行責任の下での後継ROLEと次回受付も検証 | 4台がOriginal、G14、Final、PALW、Ticket消費、報酬を同一結果として認証する。単独受賞履歴は別保存 |
| 3 | Courtの最遅申立、資料応答、段階別搬送、実裁定・Slash・回収、容量上限と解放。Court並行中の正常受賞 | 受理・拒否、回収配分、二重回収拒否と解放を4台実台帳で確認 |
| 4 | 経済・モデル市場、30アンカー成熟、報酬支出、POSITION、G06関連回帰 | 成熟前後と全資産の保存則を4台で照合 |
| 5 | 署名・EXEC〜Court途中のrestart/reorg、IBD、GC。長期負荷と通常時計 | journalと台帳が復元され、二重処理がなく、通常時計で自律採掘と資源上限を確認 |
| 6 | 保存済みT12で旧履歴を隔離再生し、新旧profile・資産・旧契約、今回の発効境界と復旧を照合 | 境界前後の状態を固定し、旧署名済み条件の継続を確認 |
| 7 | 最終commitを固定しG01〜G11を集計。通常feature Linux候補とnative x86_64を実行、digest・発効・更新・復旧を記録 | G01〜G11全合格で公開判断用候補を提示 |
| 8 | 公開枠 | 候補全合格と別途の明示承認後に実施 |

セッション1を開始済み。旧4台のblue 3887／virtual DAA 1942と同一tipを再照合。Mac実空きは約30.8 GiB。v5と旧稼働v4の識別子を照合し、通常CLIが共有入力集合を組み立てるコードを対象回帰にかけている。現行4台とその証跡を保全しながら、この順序で残件を進める。

セッション1追加。実選択済み5取引のサイズを現行式で再計算し、RPCのcompute Massと全件一致。1件時の集合compute／transient／storage Massは141,962／353,648／43。既存と同じ入出力・共有program・payeeを仮定した場合、3行の集合transient Massは463,792で通常500,000以下、4行は518,864で上限超過。単体carrierの標準上限だけではこの超過を検出できない。初回の複数登録は3行を上限候補とし、実際の候補bodyと全入力でさらに検査する。4つのPANEL枠を実運用の4件同時受付能力として扱わない。通常のMass上限を維持。証跡 `short-court-aggregate-close-size-preview.json`。CLI paid-devnet型検査は終了0（1m50s）。最初のcore回帰コンパイルは試験変数の同名使用で失敗し、名前を分けてwireの既存encodeとの同一性assertも追加して再実行中。

セッション1の統合検査点。PANEL支払方向の既存signerは資格済みEXEC、選択親、候補DAA、assignment、actor・Bond・台帳支払先を照合してから共通freezeへ署名するため、集約側でこの入口を再利用する。専用carrier追加を前提にせず、既存の登録署名と資金同意、通常のfunded lifecycle groupを使う。再開時は同じgenesis・PREPARED・slotの自分の署名済み行と選択済み受付を認証し、別のowner、候補親の変更、期限到達、重複送信、選択枝外れを診断する。Studioは既存の通常 `mine-paid-series` 起動を使うため、接続と報酬確認は引き続き実Studioで検証する。

セッション1回帰結果。core対象再実行は終了0（11m19s）、carrierの4件が合格。単独と複数行の入力集合root、旧encodeとのwire一致、同slot拒否を同一試験で確認。完成した同一coreバイナリで、EXEC program開示2、PANEL受付4、期限別Court calendar 11、TB1 stage容量10も合格。計31件、失敗なし。実profile切り替え、複数ユーザーの署名配送・集約と複数件受賞は残件。証跡 `short-court-multi-claim-signed-batch-regression-r2.log` と `short-court-multi-claim-signed-batch-related.log`。

### セッション1共有EXECのMiner側照合

通常CLIの `follow-paid-registration --shared-exec` を追加。保存済みpacketと、既存の認証済み選択枝のclose receipt・証明書・本文を照合する。closeを組み立てた親、PREPARED、qualified rounds、元のRoundRef、QualRoot、policy rootとslot内のcontext・owner署名・資金参照・資金同意が一致する場合に、異なるconsumer-set rootのEXECを追跡できる。採掘前にローカルowner・選択枝のproducer Bond・beneficiary・Original Massを元の認可と再照合する。元のローカルpacket hashによる既存journalを維持し、実際に観測したcloseと証明書を記録する。差し替わったclose・証明書での再抽選を既存の停止条件で拒否する。通常の単独登録・再送およびStudio `mine-paid-series` は現在の厳密なpacket一致を使用する。共有EXECは既存の通常合意受付を経る。producer側の署名済み行収集・一括送信とStudio自動接続は残件。

同じ4台の選択tip、blue 3887、virtual DAA 1942、PALW state root、UTXO commitmentを再照合。時計、DB、旧予約、署名journal、および選択点はそのまま。証跡 `short-court-shared-exec-follower-live-baseline.json`。CLI型検査と、共有入力集合・別scope・別署名を区別するcarrier回帰を直列実行中。

集約されたEXECでは外側の資金付けやcarrier hashが変わっても、所有者が署名した登録行は同じものとして扱う。そこで、既存のpacket別記録に加えて登録keyとslotから同じoutbox内の試行を引けるようにし、実推論前に同じclose・証明書を束縛する。既存記録は、当該選択枝で元のpacket・close・証明書と一致した時に登録key側にも記録する。元の買付・受賞証跡や過去のpacket別記録の形式は保持。最初の型検査は、この監査で記録単位を修正するため停止し、修正版のCLIおよび試験ターゲットを再度型検査している。

CLIのpaid-devnet構成と試験ターゲットの型検査は終了0（1m48s、`short-court-shared-exec-follower-cli-check-r2.log`）。先行の試験記録は保持。coreのcarrier回帰は続行中。なお、producer側は共通closeの実候補DAAで登録の署名済みCourt条件を照合し直す必要がある。PANEL支払方向も同じ選択親と共通freezeが必要。最終親が確定してから長い資料処理を始めると搬送窓を失うため、候補前に再利用可能な登録検査を済ませ、実親で行う照合・署名・通常搬送の所要時間をセッション2で別測定する。

共有短窓profileの起動前点検。新manifestのpinとloader出力を照合し、既存4台のloopback 20 endpointを使うtopologyを生成した。DBと署名journalパスは旧運転と重ならず、新運転の状態ディレクトリは未作成。証跡 `../t12-candidate-88501446/multi-claim-genesis-preflight/local-nodes.json`。通常heartbeat producerの永続packet入力は、選択親・元のcarriage・exact bodyとfreezeを認証した上で、すべての署名済みcarrierを一括で通常の候補ブロック検査に渡す。共有EXECもここを再利用する。

前回のMiner側carrier回帰は終了0、4件合格（11m19s、`short-court-shared-exec-matching-regression.log`）。同じ署名済みslotは異なる入力集合rootでも一致し、別PANEL policy・別署名・未登録slotは不一致。CLI側の登録keyによる再抽選防止テストは同構成の型検査を通過している。

### セッション1 producer側のEXEC集約

`assemble-paid-exec` を既存の有償採掘CLIに追加。固定された同じgenesis、選択tip、認証済み親とPREPAREDに対する単独登録packetを受け取り、slot順に共通rootを作る。各owner署名・資金同意を通常のEXEC検査で照合し、資金提供BondはPREPAREDの認証済み状態から読む。descriptor単位で同じprogramを共有し、同じdescriptorの別の開示は拒否する。既存の候補日程とCourt位相を検査し、producer自身の専用入力で1件のcarrierを資金付けする。共通freezeのPANEL支払方向を元のsignerから集め、既存の重複入力・Bond・予約・3軸Mass検査を通して、通常producerの親固定packetを一括で永続化する。

通常heartbeat producerのローカル入力も、現行PANEL policyに収まる複数登録・複数programを読めるよう変更した。既存の共通候補テンプレートが選択UTXO、署名、候補body、freeze、Massと完全なcarrier集合を照合する。旧単独募集のprofileは、その時点のPANEL容量を使用する。CLI・Nodeの試験ターゲット型検査とcore集約回帰を直列で実行中。Studioの通常workerから署名済み行を届け、producerが選択状態に応じて自動集約する接続と、4ノードでの複数実受賞が残る。

通常速度の残検査。既存heartbeat producerは別の専用レーンや入力競合がある場合、その通常テンプレートを優先する。共有EXECが通常取引と合わせてMass上限を超える場合も、候補検査が失敗する。isolated fleetで時計を保持して集合を作れることに加え、その公開時計下の競合判定と元のcloseまでに搬送できることを実測する。現行のCourt優先順位を保持し、失敗時も署名済み期限は変更しない。

producer実装の現行srcで `cargo check --locked -p misaka-cli -p kaspad --features misaka-cli/paid-devnet,kaspad/private-integration-clock --tests` は終了0（2m07s）。符号順に届かない単独登録の結合・署名済みslotの保持・複数行packetを単独draftとして拒否するcore回帰を実行中。既存4台の選択先端とstate root／UTXO commitmentは引き続きblue 3887・virtual DAA 1942で一致。新profileを起動していない。証跡 `short-court-shared-exec-producer-check.log` と `short-court-shared-exec-producer-core-regression.log`。

producer coreの前回回帰は終了0（11m18s）、4件合格。逆順に渡した単独行のslot順序、元の行の保持、既に集約されたcarrierを単独登録として再投入した場合の拒否を確認した。

### セッション1 Studio通常workerからproducerへの登録配送

共有EXECの接続準備。Nodeの通常wRPCに署名済み単独登録とprogram取引だけを受ける入口を設ける。Node上のoperatorが指定するinboxに、現genesisと選択tipごとの上限内で保存する。要求への応答は登録keyとslot。SDKやStudioが受理・当選とみなす根拠は引き続き選択枝のreceiptと証明書。署名者の鍵、mnemonic、ローカル認可ファイルは要求に含めない。Producerは同じinboxから選択親が一致する登録件数を待ち、既存の共通freeze検査を通した集合だけを通常候補へ渡す。Studioの既存起動コマンドは、通常 `mine-paid-series` のジョブ設定を読み込む。

実装を追加した。wRPC op 207は `MISAKA_PAID_EXEC_DRAFT_INBOX` を設定したNodeで受け付ける。PREPAREDの認証済み親state rootから資金提供鍵を取得し、従来のEXEC行検査でowner署名と資金同意を検査する。programの記述子と通常手数料入力を確認し、親ごとの件数・byte上限を適用。データを原子的に保存し、全署名込みで同じ送信を受けた場合は同じ行を維持する。CLIの `assemble-paid-exec --inbox ... --expected-drafts ...` が設定件数を待つ。Studioのジョブに `shared_exec: true` を指定する経路は、ローカルjournalへ常に先に保存し、単独carrierをmempoolへ送る経路の代わりに通常のwRPCで署名済みdraftを届ける。単独型のジョブ設定との互換は保持。RFC-0019・ADR-0019にも通常配送と選択受付の判定を反映した。CLI・Nodeの試験ターゲットを型検査中。4ノードは既存blue 3887を保持し、新genesisは未起動。

共有EXEC配送のCLI・Nodeと試験ターゲットの型検査は終了0（2m01s、`short-court-shared-exec-remote-staging-check.log`）。旧NodeとCLIをAPFS cloneで退避、元の両binaryとbyte一致を確認（`short-court-v4-retained-before-remote-shared-exec.sha256`）。公開release用の事前スクリプトは未コミット差分を拒否したため、今回の隔離ビルドは既存utils build scriptを実checkoutで直接起動して固定した40桁commitを確認し、トラッキング済み差分と新規ソースのdigestを別途記録した。EVM既定feature・private-integration-clockの隔離Node release、続けてpaid-devnet CLI debugを同一targetで直列ビルド中。成果物のgenesis・識別子・feature・埋め込みcommit・SHA256を起動前に記録する。ソース入力の証跡は `short-court-multi-claim-build-inputs.log`。既存4台の停止、新4台の起動、G02/G03/G11の合格判定は未実施。

新profile用launcherを準備した。稼働中の既存4台に対して、署名のないprofile確認用スタブを使って安全側の起動条件をテストした。loopback 38100の使用中を検出して終了し、新しいDB・journal・時計領域を作成していない。実起動時は隔離Node実バイナリでgenesis・pin・parameter ID・schedule ID・PANEL枠を照合し、空き容量・ポート・新DBパスを確認する。共有EXEC inboxは既存producer席のNode 1だけに渡す。証跡 `short-court-multi-claim-single-fleet-guard.json`。

### 共有短窓Devnetの起動前・復旧準備

v5 manifestに含まれる前任4席、8 Bondのowner/operator、MAD2 12役、treasuryの計33公開鍵をローカルcustodyと照合した。元のseed自体はローカルで別custodyへ引き継ぎ、旧DB・署名journal・時計は引き継いでいない。新journalで運用・チャネル公開鍵20件を生成し、再読で一致。新genesis・premineに結合した未署名席拘束とMAD2 enrollmentを生成した。新旧世代の未署名日程で後継gapは各158 blue（最小14）、証明書観測から最速Originalまでの日程検査を通過。復旧レビューの初回は新しい `common-public.json` の公開レコードが足りず停止したため、新journalの公開鍵から出力して再確認した。まだ新しいDB・復旧署名・発効はない。証跡 `short-court-multi-claim-genesis-custody-preflight.json`、`short-court-multi-claim-bootstrap-review_initial-r2.log`。

停止切替の順序を準備した。新Node・CLIのdigestと新profileを照合し、旧4台で保存点のtip・state root・UTXO commitment・仮想DAA、受賞証跡を確認する。プロセスを旧fleetの親に限定して正常停止し、全待受が解放された後でDBとjournalの保全manifestを採取する。その後に同じポートで新4台を立ち上げ、既存Metal探索と可変時計で回復境界DAA 40まで進めて保持する。 launcherの構文を確認。現時点では旧4台が稼働し、Node releaseビルドを継続中で、停止操作は未実施。

### 2026-12-07 添付方針によるGC2・G12/G13追加

添付の `LLMARKET_GATE_C_SECURITY_RFC_DRAFT_2026-12-07.md` を、既存RFC・ADRの各主管節へ反映した。基準の添付RFC-0011は変更前の正本と一致。G14一席の完全再実行と即時PALW生成は維持し、新規GC2の合意creditには同じPanel母集団の別担当による独立認証を要する。旧契約の不遡及と公開未発効、公開m/q・発効境界・bootstrap信頼仮定の別途評価を明記した。G12同一Claimの独立事後反証・実回収、G13の認証仕事・履歴選択、GC01〜GC26・CT01〜CT20をRFC-0020の実動検証条件に追加。従来のG01〜G11も継続する。

GC2実装の先行検証。固定幅WorkContext、anchorを含む実効seed、実入力用の64 token全byte写像、計算同一性・認証subjectの分離、厳密257 bit targetと512 bit加算・比較を実装し、先行ビルド中はcheckout外の同一ソースでnative単体を確認。anchor変更と入力、prompt結合、target境界、過大加算、無credit子の候補除外、同一計算のID保持を含む4件が合格（`gc2-canonical-identity-preflight-r3.log`）。最初の単体起動はRustのshift引数型、続く起動は単独rustcのBorsh derive用Cargo環境設定で失敗し修正した。通常受付、実SmolLM2 runtime、Gate C抽選・署名、fork choice全consumer、Court実回収と経済・IBDまでの接続は残件。共有EXECの隔離候補ビルドはGC2変更前の実動基準として扱い、G12/G13合格に数えない。

GC2の着手順は、契約・数値入力と認証主体の固定、共通Panel登録・独立割当・資格／元本／保持の認証、認証indexと全履歴選択consumer、Court有限終端と実会計、成熟・外部API、長期復元の順とする。旧比較器の実参照箇所は `palw_fork_authority_v2`、`palw_fork_choice_commitment_v1`、`palw_fork_choice_rule_e_leaf_v3`、`palw_state_v2/chain_state` およびvirtual processorを確認。旧認証の `reverse_convicted_final` では既存weightを取り消す処理があるため、GC2のFaultReceiptは別契約にする。前回の公開候補セッション見積りはG01〜G11を対象にしており、GC2の実装・実動G12/G13・公開安全性評価を含まない。

2026-12-07の追加指示により、GC2実装に1体の実装エージェントを追加した。同じworktree内で認証票・役務割当のモジュールに担当を限定し、主担当が切替・ビルド・統合とその他の合意入口を担当する。対象試験の追加・ビルド・複数fleet起動は各担当で重ねない。RFC・ADRは各20本のまま、GC2参照先27件、GC01〜GC26・CT01〜CT20をファイル上で照合した。

共有EXECの比較用隔離Node releaseは12m37s、CLI debugは5m09sで終了0。Node digest `ee65aad54b9395409b3b909acc9a08434e254316e087f236e712334f2fd42750`、CLI digest `6d548704f1f8ddb8acbec620851ef75d69b278e3e306841c3c9b3d7b89a5eda0`。Node実バイナリがv5 genesis・parameter ID・schedule ID・PANEL4枠を返すことを照合。この版はGC2の基礎モジュールを統合する前の共有EXEC比較用候補。GC2の基礎モジュールをworktreeに登録し、既存ビルド終了後にcore回帰を開始した。

旧fleetの切り替え直前照合では4台のblue 3887・virtual DAA 1942とstate root、UTXO commitment、初回受賞を保全した。最初の停止処理は待受解放後のプロセス終了を待つ前にassertで停止した。4プロセスと親の終了を改めて確認し、保存済みチェックポイントから再開して旧DB・journalのファイルdigestを記録した。証跡 `short-court-v4-before-multi-claim-cutover.json`、`short-court-v4-stopped-preservation-manifest.json`。v5 fleetの起動と初期復旧を順番に進めている。

実装エージェントの第1差分は `consensus/core/src/palw_gc2/attestation.rs`。共通Panelの役務・資格、凍結済み選出・別担当・複数割当位置、元本金額を参照する責任lot、元期限とML-DSA87肯定票を結合する。元G14・Minerのactor/operatorの除外、元実行anchorからのAttempt、実計算のWorkKeyの再照合を含む。元G14用domainからの転載、署名部分集合・順序の違い、独立した責任予約、期限、anchor・計算入力の差し替えを含む単体10件がローカルnative事前試験で合格（`gc2-attestation-native-preflight.log`）。native選出・予約検証器が引き渡した資格と独立drawを前提とする。実装エージェントは次に、一回credit・anchor別重み・undo/redoの状態管理を担当中。パッケージ側の統合回帰は主担当が直列で行う。

共有EXEC v5の実Node 4台が同一genesis・parameter ID・schedule ID・genesis UTXO commitmentを返した（`short-court-multi-claim-live-genesis.log`）。初回時計補助は `g08_paced_pin` の依存参照漏れで、最初のブロック生成前に4台を正常停止。元の4 DBと時計を復元し、依存のない実証済み `pace_to.py` で再開中。GC2用には既存SmolLM2 tokenizerの正規commitmentを照合し、256種類の非special tokenで64 byteを64 tokenへ写す隔離候補を作成した。既存frame 96 tokenに対し候補160 token。新入力での実モデル再実行、TRACE・Mass・Court保持stockは別途再計測する。証跡 `gc2-implementation-preflight/isolated-smollm2-seed-alphabet.json`。

v5の同じ4 DBを復元してgenesisの完全一致を再確認し、時計補助を `pace_to.py` に替えて最初の選択heartbeat blue 1・DAA 0を確認した（`short-court-multi-claim-live-fleet-r2.log`、`short-court-multi-claim-resume-pace.log`）。依存読込失敗からの復旧でDB・日時・genesisの再生成は行っていない。回復境界への進行と通常署名による初期復旧を同じsupervisorで続行中。

### GC2加点の事前回帰と短窓Devnetの復旧

WorkKey・Attemptの二重加点防止、元Originalとの一致、ExecutionAnchor別の重み、巻戻し順・再適用、Uint512上限での原子性を実装した。ML-DSA署名を用いた加点4試験と従来の10試験は同じソース写しのnative試験で14/14合格。証跡は `gc2-credit-native-preflight.log`。選択履歴への永続化と実ノードでの加点は未検証。

隔離v5で2個目のheartbeatだけがproducerで選択されて他の3台が親に残った。既存の再配送手順で選択済みの同一heartbeatを通常のsubmitBlockに渡し、3台すべてが成功した。4台の共通tipがblue 2を越えて進行した。証跡は `short-court-multi-claim-genesis-relay.log` と `short-court-multi-claim-resume-pace.log`。旧profileの台帳と鍵を確認した保存点は保持。新規のモデル登録前に必要な手数料分割補助をv5のmanifest digestへ固定した。

### G12・G13追加後の残セッション見積り

現在の作業枠を含め候補提示まで標準10枠（目安8〜14）。旧7枠の見積りに、GC2の入力・認証・永続化、合意履歴選択・障害復旧、G12/G13の独立実証を追加した。各行は実際の合格証跡で進め、枠の終了で合格としない。公開作業は全ゲート合格と別途承認を前提にさらに1枠。独立選出の秘密供給、通常速度の保持量、自然当選、公開パラメータの採択とnative Linux環境によって前後する。

| 残作業枠 | 到達条件 |
|---|---|
| 1（進行中） | v5の有償初期復旧・資金、GC2基本実装・対象回帰を照合 |
| 2 | v5の共有EXECとStudio複数ユーザーで連続実受賞、3件の責任と予約の重複を照合（G02・G03・G11） |
| 3 | GC2入力を実推論・G14で照合、独立抽選・署名・資格・加点を実台帳へ接続 |
| 4 | SecurityParent、frontier、抑止・復元・IBDで同一状態を導出、G13の正常例を確認 |
| 5 | G04・G12の同一Claimで資料搬送・反証・双方の実回収。G13の未認証時の寄与と他の正常Claim継続を実測 |
| 6 | G05経済成熟、支出・POSITION・モデル市場。G06現行EVMなどの関連回帰 |
| 7 | G07の工程別再起動、reorg、非genesis pruning・IBD、複数GC周期。G13の復元境界を照合 |
| 8 | G03・G08・G11の容量境界、解放後の再受付、通常時計、Studioの復旧と端末ごとの報酬を照合 |
| 9 | G09保存済みT12を隔離再生し、旧債務・全資産・発効境界を照合 |
| 10 | G01最終回帰、G10 native Linux x86_64と通常feature、digest・更新・復旧手順、G01〜G13総合判定 |

4台でblue 20・header DAA 9の選択ブロック、PALW・UTXO commitment、復元した親state rootを照合した（`short-court-multi-claim-common-blue-20.json`）。v5専用の署名付き手数料分割補助を既存CLI依存から再リンクした。digestは `short-court-multi-claim-fee-helper-link-r2.log`。GC2基本4件はpackage Cargo回帰でも合格（`gc2-core-contract-regression.log`）。共通Panel選出・認証票・加点を親moduleに登録し、選出不足・凍結順を含む実装写し17件のnative事前試験が合格（`gc2-draw-integration-preflight.log`）。新しい独立TB1 seedの署名受付、選択台帳からの母集団復元、実受賞への接続が残る。

v5起動時にMetal nonceの受渡しディレクトリが作成されず、最初のheartbeatはCPU探索で成立していた。稼働中に専用ディレクトリを作成し、既存Metalプロセスの起動、正規header work、8 byteの応答を確認（`short-court-multi-claim-metal-start.json`）。v5起動器と通常の隔離4台起動器を修正した。欠落ディレクトリの起動回帰を含むPython 14件合格（`v5-autonomous-launch-nonce-regression-r2.log`）。個々のblockでGPU解が最初に採用されたかは未測定。

隔離v5の初期TB1復旧が4台で成立した。既存pace子プロセスが625秒の上限に到達したため、4 DB・時計・署名状態を維持して再開し、blue 81・header DAA 40で共通tipを照合。blue 33〜81の仮想時計は3,402.158秒進み、実時間53.553秒、平均63.53倍だった（`short-court-multi-claim-bootstrap-clock-rate.json`）。4台でTreasuryと8件の未使用手数料UTXOを照合。初回署名ではcustody内のsigning.seedが欠けていたため、席ごとにgenesis公開鍵を再照合して各席の保管済み鍵に接続した。旧journalは維持した。3席が同じ新genesisのassignmentに署名し、復旧TX `f5e81b73…e89c6da6` をblue 82・header DAA 40で包含、4台のCLIが同一TXとassignmentを検証した。証跡は新fleetの `four-node-funded-recovery.json` および `short-court-multi-claim-recovery-r4-include.log`。モデル採用・複数Claimの実受賞はこの記録に含まない。

v5ではSmolLM2のcontainer bindingを4台が選択し、各workerへの手数料出力と60件の重複しない入力割当を確認した（`four-node-genesis-container-binding.json`、`four-node-worker-fee-outputs.json`）。Studioの利用者6と7にv5専用の設定と空のoutboxを準備し、同じblue 82・DAA 40の信頼checkpointを設定した。両者の通常Studio APIから異なるリモートNodeへ接続し、blue 87の同一state rootと初期の空の報酬履歴を照合した（`short-court-multi-claim-studio-two-user-initial-view.json`）。両者ともこのgenesisでの初受賞前。通常の共有EXEC使用設定で次の署名済み認可・資金確認へ進む。

隔離v5でSmolLM2のMAD2採用YESを3席の正規署名付きで4台が選択した（blue 93、DAA 46、`four-node-model-yes.json`）。供給者の応答入力2件、20,165,333,013 sompiの資本割当（blue 97、DAA 48）、初期4席の鍵登録（blue 101、DAA 50）を照合。資本有効化はDAA 1452待ち。Studio利用者2人に各50 LMCを通常送金し、各12件・合計24件の手数料出力を4台で確認（`short-court-multi-claim-studio-24-fee-outputs-selected.json`）。供給者2人の入力ペアも選択済み（`short-court-multi-claim-two-supplier-pairs.json`）。実ジョブの事前計測はcompute 49,837、transient 113,668、受賞1件のstorage 20,089,560 bytes（`paid-smol-job-geometry.json`）。G02/G03/G11の実受賞は未確認。

GC2の識別子・選出・認証票・一回加点のpackage回帰は17件合格（`gc2-draw-credit-package-regression.log`）。通常CLIに共有EXEC向け署名済み登録を別の認証済みproducer RPCへ転送する経路を追加。Studio利用者の状態観測と報酬照合は各利用者の接続先を使う。独立TB1公開の回帰・更新CLI・実ネットワーク経由の提出結果は個別に記録する。

blue 115・DAA 57で利用者2人分の登録・Original・供給者公開・G14・Final・受賞用入力を合計36件割当。4台で所有者、金額、未使用、Court予約との重複を照合した（`short-court-multi-claim-allocate_paid_fees.log`、v5の `unsigned-funding-allocation.json`）。原資producerには別の正規入力2件を確保し、選択済み資金とBondを4台で確認（`short-court-multi-claim-source-producer-preflight.json`）。epoch開始手数料を元の60件と別に設定。同じ4 DBの再起動前に、選択tip・state root・UTXO commitment・仮想時計を `four-node-before-operator-restart.json` に保存した。

資金と役割を設定した同じ4 DBを再起動し、blue 115・DAA 57で再起動前後のcheckpoint・4台のvirtual DAA・時計が一致した（v5 `four-node-operator-restarted-1796615921265096000.json`）。原資producerをClaim受付前から起動した。blue 115→247の実時間111.17秒に対する仮想時計は9,310.55秒、実測83.75倍。EXEC・PANEL・ROLEの各4席で既存の秘密交換記録を各16件確認した（`short-court-multi-claim-operator-clock-progress.json`）。ここで確認したのは交換記録の存在で、公開証明書・G14・受賞は後続の選択ブロックで判定する。

GC2の独立TB1公開を含む `kaspa-consensus-core --features private-integration-config --lib gc2` は19件合格、0件失敗（`gc2-native-publication-core-regression.log`）。従来の17件を含む。実際の署名quorum・certificate markerの照合を通す回帰が追加された。4ノードの選択履歴でGC2 creditが発生した証跡はまだない。新genesisのblue 500・DAA 249からG08の運転中計測を開始し、最初の4プロセスRSSは307、174、169、167 MiB、各DBのWAL割当は20,049,920 bytes（`short-court-multi-claim-pre-vss-resources.ndjson`）。同時にCargoを実行しているため、GPUと空き容量はホスト全体の測定値として扱う。

共有EXEC試験に2つのStudio API、通常のproducer集約、2組のG14・Final・受賞workerを接続する観測手順を準備。Originalと各後続stageは通常templateが採用した完全な署名groupを個別に追跡する。複数件が別々のブロックに入る場合にも、各利用者のoutbox・選択Original・受賞ブロックを独立に照合する。隔離fixtureのPANEL資料索引作成は利用者のローカル保管物を読んでいるため、別ホスト間の資料搬送はこの試験単独では検証できない。

Studioの実プロセス（利用者7、採掘前）で通常の `/api/v1/network/remote-miner/rewards` を試験した。新CLI `a715992244a2cfe5e749a39e70d8e21326bc23c0dd62d510713f5bba5c9075aa` の共有EXEC transport設定回帰1件が合格。保管したチェックポイント、同じmanifest・outboxを利用し、設定の試験コピーでStudioを再起動。元Node接続200、RPC停止を模した未待受loopbackで502、別の稼働Nodeで200、同じblock hashに誤ったDAAを指定すると502、元Node・正しいpinに戻して200を確認。成功3回の回答はいずれも4台の選択状態rootと一致（`short-court-multi-claim-studio-before-claim-failover.json`）。実行中Claimの再送・切断中の受賞・報酬復元は後続試験に残す。

追加の実装点検で、共有producer指定にも有償Devnetの数値loopback限定を適用した。IPv4・IPv6 loopback、ポート0、通常ホスト名、外部アドレス、通常網との区別を回帰に追加。上記digestはこの追加制約を組み込む前のCLI。別途直列で再テスト・再ビルドする。

G13に向け、確定済みSecurityParentをたどり、認証indexのOwnを祖先ごとにchecked 512bitで合計する比較器と回帰2件を作成した。未支持の中間block、同点hash順、親読取不能・循環・予算超過・加算溢れを対象とする。moduleの結線とCargo試験は先行ビルド後の直列キューにあり、現行4台の履歴選択にはまだ使用していない。GC2専用の有限割当を読むworkerとfoldの統合パッチは現在の作業ツリーで適用前検査に合格。v5の発効設定とは別であり、専用の正規資金・容量予約の受付と実動試験が残る。

GC2 dealer custody のpackage回帰3件が合格、0件失敗。書込み中断時に同じ多項式を復旧すること、再起動・競合枝で元割当を維持すること、異なるslot/RoundRefでの同じdealer定数を拒否することを確認した（`gc2-dealer-custody-regression.log`）。Devnet loopback制約を加えた共有producerの設定回帰も1件合格（`gc2-shared-producer-loopback-test.log`）。

G03/G11の共有EXECでの2件受賞と、G02の先行責任期間中の新規受付は別の実証である。通常の連続受賞検査を保ち、同じ選択closeでの異なる2 slotについて、4台でEXEC前後の保持予約と第2受賞時点の両Court日程、元のTicket・原資・会計を照合する `review-continuous-awards --shared-exec` を追加。Studioの隔離試験は2人の受賞が揃った際にこの検査を実行する。受賞出力・4台会計の結果はまだない。

共有EXEC対応CLI（SHA256 1930a58d2c9458683556102571681335561ebaa83a8f41aefa16d5173b6182ce）の実行試験で、Studio利用者7の報酬照会が数値loopbackで成功し、ホスト名指定は想定した受付エラーになった。blue 1402 / DAA 699 のsinkとstate rootを別々の4 peerで確認した。新規Claimと報酬はこの時点で0件。証跡 short-court-multi-claim-shared-producer-profile-check.json。GC2のdealer funding・予約foldパッチを統合し、ネイティブ資源計数の不足と funding parser の型エラーを修正。対象回帰を再実行中。

G08途中計測。短窓v5のblue 500〜1553について、4台で両端の選択header timestampを再取得。実時間962.5秒、仮想時計の実効倍率76.79倍（目標100倍）。対象はVSS開始前の資金成熟で、同じMacでCargoも稼働。採掘時の負荷・通常速度の評価は未了。4台別の最大RSS、P2P送信量、最小空き容量を short-court-multi-claim-pre-vss-performance-1553.json に記録。

G11の受賞後復旧試験を2利用者のStudio運転に接続した。受賞者ごとに同じローカルoutboxを参照してStudioプロセスを起動し直し、RPC切断、別の隔離ノードへの接続、誤ったチェックポイントの拒否、元接続の復帰を検査する。成功時には再起動前後のClaim識別子・受取先・受賞額・POSITION数量が一致し、受賞ブロックが4ノードの選択枝上にあることを要求する。受賞後の実行は新しい実受賞待ち。先行の受賞前切断試験の証跡は保全した。

短窓v5のblue 1805 / DAA 900で、第3件以降の手数料を選択状態と照合した。登録済み配分・TB1 journal・資料応答入力の計101点を除外すると、利用者6と7にはそれぞれ未配分の通常入力が6件あり、先行2件用のworker手数料口には未配分が0件。4ノードのUTXO、ローカルの所有鍵から導出したアドレス、選択状態のCourt占有を照合した。証跡 short-court-multi-claim-following-claim-fees-1805.json。後続用worker資金の準備はEXEC producerへの通常送金の釣銭を引き継ぐよう修正し、VSS開始前に直列で送金・分割するよう接続した。後続用の出力包含は未確認。

GC2の選択状態から旧Court・TB1・GC2予約を読む処理と、署名検証後の候補受付への接続を既存worktreeに統合した。DAAの同値・飛越しを許す現行規則での期限成立性、正規grantとfee-lockの発行、終端後の解除が未確認。第3パッチ統合前に起動したcore回帰と、統合後の型検査を区別する。

GC2の計画受付パッチを統合した。元のslot・資金・期限から予約IDを導出し、将来のfunding carrierの親hashを先行計画に要求していた循環を解消。計画とfunding carrierはそれぞれ実際の選択parentを署名・照合する。未起動のまま元の保持期限が終わった計画の解放処理を追加した。起動済みの責任にはRFC-0009・0012の事件終端・元lot・回収を照合する必要がある。既存の旧TB1相反署名型はGC2 RoundRefを対象にしていない。実台帳でのGC2計画成立、起動済み資金の回収・解除は未確認。

GC2 core対象回帰は25件合格、失敗0、他6373件はfilter対象外（gc2-funded-core-keyfix.log、実行0.33秒、ビルド12分36秒）。対象はdealer資金・予約・信用履歴の先行統合版。後続のprocessor/calendar・PLAN・終端パッチはこのバイナリの検証範囲外。private-integration-clock,evmのnode型検査は後続パッチを含めて開始した。

共有EXEC producerの50 LMCをblue 2601、後続worker 2口の50 LMCずつをblue 2603、その各12件への正規分割をblue 2605 / DAA 1299で4ノード照合した。24件は全て異なるoutpointで各416,625,000 sompi。証跡 short-court-multi-claim-exec-sponsor-selected.json、short-court-multi-claim-following-worker-initial-funds.json、short-court-multi-claim-following-worker-24-fee-outputs-selected.json。後続Claimの署名・受賞とは区別する。

GC2 funding・PLAN・経済監査・相反share検証を結線した隔離ノードのcargo check（private-integration-clock,evm）は終了0、1分57秒（gc2-economic-share-node-check.log）。署名済みfunding termsの親不一致は候補拒否とし、本当に親状態を取得できない場合の再試行と区別した。第5・6パッチを含む最新core回帰はgc2-economic-share-core-regression.logで実行中。稼働中の短窓v5は従来の検証済みnodeバイナリで、GC2を発効していない。

短窓v5の初回PANEL VSSは、4 dealer × 4 holderのReady 16件をblue 2748（10件）と2749（6件）で選択した。各署名済みローカルpacketのSHA256と選択済み取引・本文payload、DAA、state rootを別々の4ノードで再照合した。資料の中身や秘密shareは証跡へ書き出していない。証跡 short-court-multi-claim-initial-PANEL-ready-four-node.json。独立照合は同じ手順でEXEC Readyを待っている。

初回EXEC VSSも4 dealer × 4 holderのReady 16件をblue 2900〜2902で選択した。各ブロックの取引IDとpayloadのSHA256が署名済みpacketと一致し、4ノードで選択枝とstate rootを確認した。証跡 short-court-multi-claim-initial-EXEC-ready-four-node.json。別の4台照合では予定のDAA 1452で20,165,333,013 sompiのモデル配分が有効になり、採掘認可と選択済みepoch配分を確認した。証跡 short-court-multi-claim-epoch-activation-pending.json、short-court-multi-claim-epoch-activation-active.json。

初回のStudio共有EXECは、4ノードで選択されたPREPAREDを確認し、blue 2961で利用者6・7へ独立した有償認可。2つのStudio通常APIからCLIを起動し、署名済みドラフトが同じproducer RPCへ届き、slot 0・1をまとめた5取引のパケットを作成した。直後のblue 2962 / DAA 1477は4ノードともcoinbaseのみで、EXECは0/5（short-court-multi-claim-studio-exec-close-missed.json）。失敗原因は、隔離可変時計のpermitが存在する時にlocal_mad2_heartbeatがoperator packetを読み込まず、空templateを許したこと。隔離paid Devnetのpermitに署名済みローカルパケットを必須とするモードを追加し、パケット検証を通ったtemplateが得られるまでそのslotを待つよう修正した。既存の取引指定permitとは排他。Studio試験driverもこのモードを要求する。型検査は直列実行中。通過したcloseは保持し、同じ台帳の署名済みROLE窓へ通常手順で進行を開始した。新規登録・Original・受賞は未実証。

G11の資料搬送に向け、providerが受領済み資料の選択Original・四Root・全tiles・digestとsizeを確認してPANEL署名する入口と、セッションごとの署名付き分割フレーム型を統合した。送受信workerの通常入口への接続は実装担当が継続中。

同じ短窓v5のROLE Readyは4 dealer × 4 holderの16件。blue 3114までの選択ブロックと署名済みpacket payloadを4ノードで独立照合した（short-court-multi-claim-initial-ROLE-ready-four-node.json）。署名済みROLE freezeは予定のblue 3172に包含し、以後のfreeze証明書・公開・ROLE証明書から次の4席を選出。blue 3207で4 peerのstate proofを確認した（four-node-generation-2-selected.json）。鍵拘束と引継ぎは通常経路で進行中。

GC2の最新対象回帰28件は全件合格、実行0.35秒（gc2-economic-share-core-regression.log）。隔離の有償パケット必須permit、資料搬送の相互認証・分割転送・再接続を統合。provider archiveのmodule参照ミスを修正し、隔離ノードのcargo checkは終了0（private-integration-clock,evm、g11-paid-packet-permit-node-check-r2.log）。CLI型検査と搬送実動は未了。

第2世代の4席の運用鍵を通常取引で拘束し、blue 3212で選択stateを照合。署名済みROLEの切替DAA 1630に達した後、blue 3269で第2世代の役務を4台で確定した。元の役務を終えたoperator手数料は、選択枝の釣銭55件と、未使用・Court未拘束・mempool未収載を確認した期限済み入力6件を選び、次世代用に計61件を準備した。証跡 four-node-generation-2-operational-keys.json、four-node-generation-2-handover.json、generation2-worker-fees-staged.json。ステージした設定は稼働中のjournal設定には未反映。

blue 3270で引継ぎをcommitted viewに反映。旧v4のcurrent_cohort実行ファイルはv5 manifestを開けなかったため、旧バイナリの結果を次世代日程の証跡に使っていない。資料搬送CLIの型検査は終了0（g11-provider-archive-cli-check-r2.log）。現在はprovider archiveの対象回帰、CLI debug、隔離ノードreleaseを単一targetで直列実行している。

第2世代の有効日程を、handover取引を含むblue 3268と、それをcommitする選択子blue 3269のstate proofで4ノード照合した。現行RustのBorsh型に合わせて後継者列・authority・各roundのcutを照合し、blue 3271でも同じ世代が有効であることを確認した（generation2-native-calendar.json）。EXEC closeはblue 3642、公開DAA 1823〜1843。PANEL closeはblue 3690、公開DAA 1849〜1872。ROLE closeはblue 3852。旧v4読取バイナリの失敗後にこの方法で取得した。

blue 3271の4台で、新しいworker設定の61入力と異なる36件の採掘・replay・Final・受賞用手数料入力を照合した。Studio利用者6・7のoutboxと世代別ログ・EXEC受信先を分け、元の認可と署名証跡を保存。G11搬送回帰4件は合格（g11-provider-archive-remote-regression.log）。通常Studioからの受信・再開・PANEL、受賞観測へつなぐ第2世代の隔離試験driverを準備した。候補のdigestと4ノードの現行tipを検査してから既存DBで1回だけ再起動し、元のoperator fee設定を退避する手順を待機中。新バイナリでの起動・G11実搬送・PALW受賞は未確認。

G11第2世代の試験driverにmacOSプロセス単位のファイルアクセス制限を追加し、providerから4つの新旧Studio利用者ディレクトリの読み取り、Studioから4つのノードDBパスの参照を実OSで拒否することを確認した。対照としてStudioの自分の設定、providerの公開日程ファイルは読める。資料搬送CLIのdebugビルド完了（g11-provider-archive-debug-build.sha256）。稼働中の隔離profileに候補CLIのproviderを起動し、Studioの2利用者の読み取り専用報酬照会をblue 3274で4ノードと照合した。結果はいずれも0件で、署名・送信・資料受信は未実行（g11-generation2-provider-preflight.json）。

blue 3270の後に通常producerのcoinbase-onlyの選択ブロックが進み、blue 3274 / DAA 1632で4台が一致した。再起動直前に選択tipとoperator入力61件、署名済み選択履歴を再取得し、source producerの拘束と手数料入力も4台で照合。再起動後に同じtip・state rootを確認するため、launcherは時計ログの末尾ではなく検査済みの再起動checkpointを参照する。候補releaseのビルドとdigest待ちは継続中。再起動後のG08サンプラーは既存のCPU/GPU/RSS/P2P/WAL/保持量に加え、受領providerの資料保持容量を別に採取する。

第2世代driverで、EXEC公開DAAを待つ際に署名済みPANEL closeを越えないよう隔離時計の停止境界を追加。公開マーカーはblue上限とは別に各roundの署名済み排他DAAを、候補と選択済み本文の両方で照合する。blue 3277 / DAA 1634の4ノードで、次blueを境界にした操作がブロック生成を要求せず停止し、選択tip・時計・permitが保持されたことを実測した（g11-generation2-clock-blue-boundary-control.json）。

G10の通常配布向け依存関係をGC2統合後に再確認。Linux x86_64 muslとARM64 GNUのkaspad・misaka-cli計4グラフのnormal/build依存に隔離設定、隔離時計、paid-devnet、試験用featureは含まれず、通常kaspadでEVMも確認した（g10-post-gc2-public-feature-evidence.json）。Linux候補の再ビルドとネイティブx86_64検証は別工程。隔離候補のベースcommit、Cargo.lock、追跡差分と未追跡ファイルのdigestをg11-generation2-build-source-observation.jsonに採取した。起動前にノードの埋め込みcommit、各バイナリdigest、genesis、parameter ID、schedule IDを検査・記録する。

隔離release buildは終了0、12分40秒。SHA256 c9ce0be7b07585d6425437151e9484de0e04d727989530897d5050519d9f48e4、基点commit 88501446af6a73820979581c89bbf532aecb8577、private-integration-clock,evm。候補CLIと併せてgenesis・parameter ID・schedule IDを照合し、blue 3277 / DAA 1634で既存4DBを再起動した。再起動前後に各4個のP2P IDを観測し、共通IDは0個。4台で選択tip・state root・UTXO commitment・virtual DAA・可変時計を照合。元fee設定は保存し、第2世代の61件用設定を読み込んだ。証跡 g07-v5-generation2-restart-attested.json。再起動後のVSS・Studio試験と負荷サンプラーを起動。

第2世代スポンサー送金のpacerが、選択親のPoW種別が6のときに待機窓の時計を進めず停止しかけた。署名済み取引のmempoolと通常候補テンプレートを照合してから、隔離時計の許容範囲で進める処理を追加。旧pacerだけを終了し、同じ送信済みintent/ackで再開。50 LMCの出力をblue 3278で4台確認し、第2世代PANEL・EXECのVSS運転へ合流した（short-court-multi-claim-generation2-exec-sponsor-selected.json、short-court-multi-claim-generation2-vss-and-studio-r2.log）。まだStudio新規登録・実資料搬送・PALW受賞はない。

第2世代のPANEL・EXECは各16件のReady（4 dealer×4 holder）を4ノードの選択本文と署名済みpacket SHA256で照合した。選択内訳 [('PANEL', [(3428, 10), (3429, 6)]), ('EXEC', [(3579, 1), (3580, 3), (3581, 10), (3582, 2)])]。証跡 short-court-multi-claim-generation2-PANEL-ready-four-node.json と short-court-multi-claim-generation2-EXEC-ready-four-node.json。G08途中測定はblue 3287〜3468で仮想時計70.19倍、実時間180.5秒（g08-generation2-initial-vss-performance.json）。通常速度や受賞時負荷の確認は未了。

新releaseで第2世代Studioの独立2ユーザーがblue 3641で別々の有償jobを認可し、両者の署名済みdraftを通常producerへ送った。隔離の必須packet permitを使い、blue 3642 / DAA 1816の選択EXEC closeでslot 0・1の5取引全てを4台で同一IDとして確認した（short-court-multi-claim-generation2-studio-registration.json）。前回失敗した空closeを越え、元EXEC公開下限DAA 1823に到達。Original・資料搬送・受賞は引き続き確認中。

第2世代のEXEC公開でfreeze証明書、release batch、TB1CRT01を、それぞれblue/DAA [(3657, 1823), (3658, 1824), (3659, 1824)]で選択し4台照合した。公開証明書の子blue 3660まで進行してから、PANEL closeまでの選択位置を温存してStudioの実推論を実行中。2利用者の通常minerプロセスが動作し、各outboxの元登録・試行journalは保存済み。自然当選・元Claimの選択確認は未了。

第2世代の2人は実LLM推論後、利用者6が自然落選、利用者7のOriginalはblue 3661に選択。受領側はStudio利用者ディレクトリへのOSアクセスを拒否した状態で、blue 3662に利用者7の署名済み資料を検証・確定した（PANEL close blue 3690未満）。受領先からBLAKE2b-512とサイズを再確認し、JSONL 58548 bytes、tiles 343216384 bytes。証跡 g11-generation2-first-remote-archive-verified.json。G14・Final・受賞は未了。

受領資料から通常PANEL closeを作り、選択順は [('panel-close', 3690, 1840), ('panel-freeze-certificate', 3709, 1849), ('panel-release-batch', 3710, 1850), ('panel-certificate-reference', 3711, 1850)]。4台のG14通常RPCでOriginal、PANEL証明書、選出1席、選択親state rootとCourt pendingが一致した（g11-generation2-g14-selected-duty-pin.json）。G14成功・Final receiptは未確認。

利用者7のG14完全再実行は隔離PANELの選出1席（worker panel-3）が実行し、承認がblue 3713に選択。通常Final workerの提出はblue 3715に包含された。選択子blue 3716で4台の署名済み元Original・G14承認・Final receipt・state rootを再照合（g11-generation2-g14-final-four-node.json）。通常原資workerへの依頼も出力済み。受賞ブロック・報酬計上・Ticket消費は確認中。

blue 3716の4台でFinal receiptを取得し、署名済み原資依頼が同じ選択親へ作られた。旧releaseでは通常producer自身の旧Claim 16件がverification backpressureを発動しており、元Finalを消費する原資生成も待機していた。隔離paid Devnetの原資markerが新規Claimを発生させないことを根拠に、選択parent・DAA・元Final・原資契約をネイティブに検査した依頼に限り、このproducerローカル待機を解除するよう修正。依頼削除・変更時は通常の新規drawへフォールバックせず、既存の署名直前・公開直前のparent再確認を維持する。通常producerのNode型検査は終了0。release再ビルド中。元Final・元署名journal・原資依頼を保全して同じ台帳から受賞だけ再開する手順を準備し、候補digest待ち。G02・G03・G11に必要な複数の実受賞は未達。

原資待機修正の隔離releaseは4分51秒で終了0、SHA256 c1bed6dad11c9d454147bf2c95d2ff671d53d2911acb89219900f49e3d314ea3。同じ4DB・blue 3716のstate rootと時計を復元（g11-generation2-source-restart-attested.json）。保持した元Finalの通常producerが原資ブロックをblue 3717、自律award workerが実PALW受賞をblue 3718に包含。4ノードで元Ticketの一回消費、役務期間の保持、320084650080 sompiの計上、購入・LP・Panel・BFT配分の合計保存を確認した（g11-generation2-award-ticket-and-accounting.json）。利用者7の実受賞は1件、利用者6は自然落選。これでG11の単独リモート受賞まで確認し、2人目の受賞と責任期間が重なる次件は未確認。

第2世代利用者7の実受賞後、Studio通常APIで元RPC 200、切断502、別ノード200、誤DAAのピン拒否502、元RPC復帰200を確認。3回の正常照会で同じ受賞・受取先・金額と4ノードの選択枝が一致（short-court-multi-claim-generation2-studio-7-after-award-failover.json）。旧ログ名に関数名が入る記録処理を修正し、検証済み証跡を正規名で保存した。後続ROLEを固定cutまで進める処理を起動済み。

公開候補の残作業はあと9〜14セッションを見込む。最短側の配分は、責任重複の後続受賞・複数Studioと容量2回、通常Court実回収およびGC2の認証credit/選択順序・復元2回、経済・EVM関連回帰1回、障害復元・負荷・通常速度1回、保存済み公開T12移行1回、Linux x86_64通常候補と更新・復旧手順1回、最終統合判定1回。自然当選の幅、GC2の合意実装・発効条件、移行差異で追加を見込む。全合格後の公開配備は別承認の1セッションで、候補完成と配備を区別する。

隔離v5で第3世代のROLE選出をblue 3891までに4台照合し、4席の鍵拘束をblue 3897・header DAA 1942で確認。最初の鍵証明は選択先端が進んだためCLIが拒否し、4台の共通先端確認後の再試行で成立した。通常TB1HCR01の待機は180秒で終了し、後継認可・発効は未包含。

同じ4台の認証済み状態をT12候補と同じ有償profileを認識する読取診断に渡した。blue 3897のheaderがcommitする親blue 3896・DAA 1942で、旧席と次席の責任Bondは各4/4有効。署名文は構築できるが、通常の `Allocation::review` が `TB1 close conflicts with a reserved Court marker` を返した。後継closeの到達上限2188に対し、既受賞Claimの取得予約はDAA 2170、位相 (4,1,10)。この範囲に個別応答予約はなく、衝突は段階予約自身から生じる。既受賞の通常RPC結果も4台で一致。証跡 `g11-generation3-native-handover-diagnostic.json`、`g11-generation3-court-marker-conflict.json`。

現行の段階配置は有効になったTB1割当のみを先読みする。後継ROLEの署名済みscheduleを受付時に考慮できる仕組みと、保存済み契約の移行境界が残る。連続受賞の受入条件に、先行予約と後継ROLE認可の両方を同じ台帳で照合する手順を追加した。既存v5のtip・DB・署名journalを保持。G02・G03・G11の複数受賞は未達。

v5で観測した衝突に対し、新規受付時の後継日程を照合する隔離profile `MSKPDV07` を実装した。初回はgenesisでpinしたopeningを選択済み初回ROLEの署名済みpolicyと照合し、以後は選択済みhandoverのopeningから算出。CLI、templateの位相検査、選択closeの合意foldで同じ上限を使い、元の各段階期限と必要枠数を維持する。将来TB1用のMassを貸し出さない。今回の未署名候補は後継3世代を照合し、manifest SHA256は `453600e57eb0302ce22d0fff5cb514298269422c61a94a64e2579c2d33ce962c`、同一入力の再生成も一致した。v5・v6のgenesisと既存予約を保全し、v7はまだ起動していない。node・CLIの型検査は終了0（`g03-rolling-court-type-check.log`）。対象回帰とnative loaderでの互換確認を続ける。有限世代の保護は無期限の世代交代や最遅の実応答を実証するものではない。

隔離v7の事前生成では、同一入力の再生成に加え、誤った元manifest pin、ROLE opening差替え、後継保護世代数0・17の拒否を確認した。v5と同じlocalhostの4ノード運用枠を共有し、別のデータパスを使うトポロジーを準備済み。既存4プロセスはv5のまま稼働し、新しいDBは作成していない。

隔離v7の対象回帰は25件合格、失敗0。内訳は後継日程上限1件、期限別calendar 12件、共有Court受付・復元12件。blue 3897で採取したv5の取得・提出・裁定枠から、3世代分のPANEL上限DAA 2868を含めると、取得開始が2170から2890に移り、全段階の必要数と元期限が成立することを回帰で照合した（`g03-rolling-court-regression.log`）。v5のNode・CLIは元SHA256で保全。v5/v7のnative loader比較と未署名起動準備を開始し、通過後に隔離用NodeとCLIを直列ビルドする。v5の4ノード選択枝はblue 3897・DAA 1942で一致。実動の世代継続と複数受賞は判定前。

隔離v7のnative loaderで新genesis `c80022f4…4ebf58dc`、parameter ID `07f7af1e…731f2920`、schedule ID `9c0cfcae…b99cd0` を確認。v5の識別子は以前の証跡と一致し、v7は誤pin・保護世代数0を拒否。両profileのCourt時計・PANEL受付上限4件は同値（`g03-rolling-court-profile-compatibility.json`）。初回担当4席の新しい運用・チャネル公開鍵20件を照合し、未署名の通常復旧プレビューで初回・後継の引継ぎgap各158 blue、最低14 blueを確認（`g03-rolling-court-v7-offline-unsigned-recovery.log`）。v5の4台は既受賞と選択tip blue 3897を反復照合済み。v7のNode・CLIビルド成功およびSHA照合後に、旧fleetの停止・保全manifest生成・同一ポートの新4台起動を順に実行する処理を起動済み。

G09の旧公開T12保存DBについて、host95の959ファイル・6,563,663,976バイト、IBMの953ファイル・6,548,965,088バイトの実ファイルを保存manifestに照らし、全SHA256が一致した（`g09-stopped-public-t12-snapshot-reverification.json`）。採取後のDB完全性を読取確認した段階。候補でのDBオープン、履歴再生、各資産・契約・発効境界の照合は未実施。

G10のx86_64向け通常featureをv7変更後に再確認。NodeのEVM依存を確認し、Node・CLIのrelease依存グラフにはpaid-devnet、private-integration-config/clock、test-clock、import failpointが含まれなかった。初回の確認ではCargoの開発依存まで含めていたため、release向けに開発依存を除外して再実行した。証跡 `g10-post-v7-*-release-features.log`。最終ソースのLinux成果物とx86_64ネイティブ実行は判定前。

隔離v7のrelease Nodeは12分34秒でビルド成功。SHA256 `e923e3c0feb344ae45b975bea084dc8f10da70db6fcb5b33ea775ca909d8f2d6` の候補を実行して、loader証跡とgenesis・parameter ID・schedule ID、埋め込みbase commit `88501446af6a73820979581c89bbf532aecb8577`、隔離clock featureを照合した。作業差分とCargo.lockのハッシュは `g03-rolling-court-v7-release-node-attestation.json` に記録。CLIは同じtargetを使い直列ビルド中。v7向けSmolLM2資材のnative再計測、初回の起動・復旧・手数料準備、同じ4台でのworker有効化とStudioの資料搬送・受賞・後継ROLE確認を、バイナリ検証後の処理に接続した。これらの実動結果は未確定。

隔離v7のdebug CLIは5分11秒でビルド成功。SHA256 `3ec1e3e299445d633ccb31e8eac6de4281ca9543585fcd90843bac5792980f5e`。初回の切替準備はjob計測補助が参照するidentityファイル名の不一致で停止し、参照名を修正して同じバイナリで再開した。新Node単体でも稼働中v5のgenesis・parameter ID・schedule IDを読めることを確認済み（`g03-rolling-court-v7-release-node-v5-compatibility.json`）。v5を正常停止し、選択blue 3897と先行受賞、4台のDB・署名journal合計1,542ファイルのSHA256を保全（`g03-v5-stopped-preservation-manifest.json`）。

隔離v7を既存の4台運用枠で起動。固有P2P IDを持つ4台で新genesisと、その後の共通選択状態blue 8・header DAA 3、PALW・UTXO commitmentを認証済みの読み取りで照合（`g03-rolling-court-v7-four-node-live-attestation.json`）。実SmolLM2ジョブのv7用事前計測はcompute 49,837、transient 113,668、受賞用storage予約20,089,560 bytes。これは候補資源の計測で、採掘・受賞を示すものではない。初回復旧DAA 40へ進行中。起動直後のDAA fenceでは既存のfork-ID再検査で接続が切れ、通常の再接続周期により約28秒ずつ停止した。4台のgenesis・parameter ID・schedule ID・共通tipを確認した上で、切断した既存loopback peerに通常AddPeerを発行する手順を開始した。再接続後に選択枝が進行。初回復旧と実測時計倍率の最終結果は未確定。

隔離v7の初回TB1復旧carrier `525d21aa…5164e2e3` はDAA 40・blue 82に選択。4台それぞれの通常CLIで認証済み復旧を確認し、選択ブロック本文の取引IDも4台で別途照合した（`g03-rolling-court-v7-recovery-transaction-selection.json`、`g03-rolling-court-v7-live-recovery-inclusion.log`）。隔離時計のheader時刻差と実時間差の比は、初期fork再接続の通常待機区間6.57倍、明示的な通常AddPeerによる再接続区間15.85倍、初期の密なfence通過後のblue 42〜81が61.65倍（`g08-rolling-court-v7-bootstrap-clock-rate.json`）。実測は100倍の目標未達。初回復旧から通常のSmolLM2採用・新規資金準備へ継続している。v7の後継ROLE発効、複数Studioの受賞、最遅反証、G02・G03・G11の合否は引き続き判定前。

v7のSmolLM2 container bindingをblue 85・DAA 42の選択枝で4台確認し、通常worker手数料の48出力を同じ新genesisで照合した（v7 datadirの `four-node-genesis-container-binding.json`、`four-node-worker-fee-outputs.json`）。モデル採用投票、Studio利用者の資金・受付、受賞は引き続き実行中の検証範囲。

v7の有償モデル採用提案を4台の選択枝で確認。投票CLIが参照するMAD2専用journalディレクトリがv7初期配置から漏れており、最初の投票はファイル未検出で停止した。各席の検証済みv7 ballot鍵を同一席の専用journalへローカルでリンクして、元の提案・投票期限を維持したまま再開。3席の投票署名を採取し、通常CLIでquorum取引を提出した（`g03-rolling-court-v7-live-model-and-funds.log`、v7 datadirの `model-quorum-submitted.json`）。4台の選択枝での採用確定・資本配分はこの記録時点では判定前。

隔離v7のMAD2取引を含む選択枝で、SmolLM2の採用YES・市場登録・採掘認可を4台で照合（blue 93 / DAA 46、`four-node-model-yes.json`）。2系統の資料応答用入力を含む取引はblue 94で選択され、blue 95 / DAA 47で4台の未使用状態を確認。モデル向け資本配分はblue 97 / DAA 48で4台一致（`four-node-capital-assigned.json`）。稼働中の同じ4台と隔離Node・CLIのdigestを再検査し、初回の担当鍵binding、Studioの初期照合、利用者・workerの正規資金準備を再開した。次の再起動は同じDBを使い、共通tip、UTXO commitmentと可変時計を前後で照合する。

4席の通常担当鍵bindingをblue 101 / DAA 50で確認（`four-node-initial-key-carriers.json`）。最初のStudio起動で、設定JSONにCLIの `devnet-1` を記載していたためdaemonが拒否した。Studioの設定値を `devnet` に修正し、同じgenesis・CLI・RPCで再実行。4台のローカルDBへのアクセスがOSで拒否されることを先に測定し、別々のRPCへ接続したStudio 6・7の通常報酬APIで、両者のgenesis、blue 101、状態root、空のClaim一覧を確認した（`g03-rolling-court-v7-studio-two-user-initial-view.json`）。使用Studio SHA256 `a0ab37dff496ca46c9b61ff3eebc9423ed182afabf28ebafc0ba154ad4f38260`。2利用者の独立した資金出力はblue 102・103で4台選択済み（`g03-rolling-court-v7-studio-initial-funds-selected.json`）。実採掘・受賞は未判定。

G08の起動時計測をblue 103で採取した。4ノードのRSSは227,856、193,696、194,048、198,656 KiB、観測した各DBのWAL割当は9,539,584 bytes、ホストの空きは28,534,542,336 bytes。GPU・P2P・ストレージ計数は `g08-rolling-court-v7-bootstrap-resources.ndjson`。単一時点の基準値。負荷・通常時計・継続使用量は未判定。

第2世代向けに、先行利用者の支出済み入力および責任予約を流用せず、正規treasury changeから資料応答の2入力ずつを新規調達する手順を隔離driverへ追加。第2世代の受付前に、4台の選択枝で未使用と予約の不存在、VSS開始までの余裕を照合する。隔離scriptの構文のみ確認。第2世代の発効・資料応答・受賞は未実行。

隔離v7で通常workerを有効にする前に、2人分の登録・Original・資料公開・G14・Final・受賞用に異なる36入力を配分し、epoch開始用と受賞原資producerの入力を4台の選択枝で確認した。既存4 DBで再起動し、blue 116 / header DAA 57 / virtual DAA 58、選択tip、PALW・UTXO commitment、可変時計が前後で一致（`four-node-before-rolling-court-operator-restart.json`、`four-node-rolling-court-operator-restarted.json`）。P2P IDは再起動で全台変わり、再接続時に4つの固有IDを確認した。G07の通常起動・復元の部分証跡。工程途中の障害、reorg、IBD、GCは別途検証する。通常worker稼働下でblue 2600へペーシングを開始した。G08の連続計測は `g08-rolling-court-v7-pre-vss-resources.ndjson`。

第2世代への再起動手順は、先行選択枝・固定された4 DBと時計・新規fee planのdigestを検査し、停止後に以前のfee planを保存してから切り替える。v7のgenesis・feature・バイナリdigest・ディスク条件まで事前検証済み。第2世代への切替と新規入力での採掘は未実行。初回に実受賞があれば、後継発効の前後で先行Award・責任期限・Court予約・service vectorを4台から採取する監視を開始した。

通常worker起動後のG08区間 blue 116〜257では、端点それぞれの選択headerを4台で照合し、約118.5秒に対してheader時計の進行は83.21倍（設定100倍）。`g08-rolling-court-v7-post-worker-clock-rate.json` に両端点とモデル時計の計測値を保存。100倍目標、資料搬送・受賞負荷下の速度、通常時計での動作は引き続き判定前。

隔離v7の連続受賞の照合を、別EXEC窓をまたぐ2件と、同一選択点でCourt責任が重なる3件以上に対応させた。Studioの報酬APIで観測したaward blockを、既存の通常CLI `review-continuous-awards` で4台から再構成し、別のTicket・仕事・原資・登録順を確認する。その後、同じ選択点で全Claimの期限・Court予約・service vectorが同時に残ることを照合する。順不同の入力・未受賞除外・受賞ブロック不一致拒否をfixtureで確認。ライブ受賞証跡は未取得。第3世代まで同じ4 DB・元のROLE期限で継続する準備と、新規資料応答入力を別の正規資金から取得する処理を接続した。バイナリ等の事前検査と構文を確認済みで、実切替は未実行。

通常workerの稼働とVSS準備に向けた進行を継続し、直近計測点blue 539で4台の選択tipが一致（`g08-rolling-court-v7-pre-vss-resources.ndjson`）。VSS準備点はblue 2600。実推論・Original・受賞、G02/G03/G11の合否は判定前。

### G09 保存済み公開T12停止DBの候補コードによる読み取り

隔離v7候補のCargoキャッシュから既存の型付きRocksDBストアをリンクした読み取り専用ツールで、host95・IBMの停止済みconsensus DBを開いた。OSで両保存元への書き込みとネットワークを拒否し、別領域にRocksDBの診断ログを置いた。ノードは追加起動していない。両DBは選択tip `eb716341…f92b9e3`、blue 108907、header/virtual DAA 24338で一致。保存headerのhashを現行コードで再計算し、PALW・UTXO・EVM commitmentを照合した。選択tip適用後の保存PALW carriageは1,072,419 bytesで、rootとバイト列のSHA256が両DBで一致。旧DAA 13494のheaderは両DBの選択indexにあり、保持されたbodyの取引ID順が既存のarchival記録と一致した。証跡 `g09-stopped-public-t12-selected-anchors-r2.json`、ツールSHA256 `e70497743b212ac8f09e618254dbecea89ce87e5072a977f62b34fc83130837c`。

保存DBのtipは前回起動後のDAA 24339の選択点ともその選択親とも異なる。前回起動後の選択点と旧発効点DAA 24618のheaderは両保存DBに無い。起動後・発効後の観測JSONは点の比較に使えるが、中間DAGや起動後の状態を再生する入力にはならない。旧発効境界までの候補再生には、その区間の保持DAGか、境界を越えた正規の保存DBが必要。今回の候補発効DAAは未確定。DBオープンと基準点の照合は実施済みで、旧境界の再生、個別資産・契約の照合、新しい境界の検証は未実施。

### G10 既存x86_64成果物の再照合とネイティブ検証の準備

既存の `kaspad` と `misaka` x86_64 musl releaseを再ハッシュし、旧ビルド記録のSHA256・サイズと一致。ELF64 x86-64静的PIE、動的ローダー・動的依存・GLIBC version要求なし、両バイナリ内に記録済みの40桁commitが存在することを確認した。同じ基点commitとCargo.lockでも、旧ビルド時の未追跡Rustソースのうち4ファイルの内容が現行と異なり、v7の未追跡Rustソースには旧ビルドの記録に無い25パスがある。旧成果物を最終候補に流用できない根拠を `g10-x86_64-historical-artifacts-provenance-recheck.json` へ保存した。

既存のrelease smokeを使うネイティブ向け手順 `g10-native-preflight/native_identity.sh` を準備した。Linux x86_64とCPU資料、成果物のdigest・ABI・埋め込みcommitを記録し、ネットワーク名前空間を分離して経路が無いことを照合してから候補のnetwork、parameter ID、schedule IDを検査する。既存release smoke・release infoのselftestは双方成功。Mac Studioのarm64環境を拒否して候補を起動しないことも確認。手元のColimaは停止中のaarch64ゲストで、旧バイナリの動作記録はRosetta実行。ネイティブx86_64での候補起動、最終ソースからのビルド、G09・G10の合格判定はこれから。

### G07 保全済み隔離v5の受賞・責任・署名journalの照合

現行候補のネイティブcodecとv5固有のgenesis・parameter ID・schedule IDを使い、停止保全した旧4 DBを読み取り専用で開いた。OSで保存元への書き込みとネットワークを拒否した。4 DBでblue 3897 / header DAA 1942 / virtual DAA 1943、選択tip、PALW・UTXO commitmentが停止時の記録と一致。候補codecで保持状態のrootを検査し、既存Awardの資金outpoint、Ticket一回消費、MOE3の会計保存則、320,084,650,080 sompiの報酬が拘束中であることを照合した。

Courtの段階別マーカー数は3,436・572・4、周期40 DAAで一致。Claim裁定のhard DAA 167723、責任期限170725、受賞原資の予約期限170780を別フィールドで確認し、Miner・Panel・Supplierの3 lotを保持。最初の照合では裁定期限を原資予約期限と比較して停止したため、ネイティブの各フィールドに比較先を修正した。読み取り後、DB 255ファイルとjournal 1,287ファイルのサイズおよびSHA256が旧保全manifestと全一致。証跡 `g07-v5-candidate-readonly-award-court-preservation.json`、ツールSHA256 `a40700257ea259d9f817de8adeb0f762975767e0244e0b286934e4807e800c9e`。新規受賞、支出、Slash、reorg、IBD、GCの合格証跡には含めない。

隔離v7の初回EXEC・PANEL日程を、同じgenesisの4ノードが選択した `TB1RCV03` の本文まで照合した。日程と後継鍵commitmentから通常encoderで再構成した1,708バイトのbodyが、3席署名の証明書と選択取引のpayloadに一致。EXEC closeはblue 2962、PANEL closeは3010で差48、現行のOriginal日程受理に必要な下限は9。EXEC公開窓はDAA [1483, 1504)。この検査で署名済み日程を確認した。実際のEXEC証明書観測・Original包含までに選択枝がたどるDAAとblueは判定前。証跡 `g02-rolling-court-v7-signed-original-window.json`。

G08のVSS前継続計測はblue 119〜1569で42回、各回4台の選択tipが一致。計測両端の選択headerを4台で照合し、実測82.67倍、平均70.60 blue/分。RSSピークは各ノード540,304・329,072・332,112・349,280 KiB。ホストGPU利用の標本ピーク96%。最終ディスク標本blue 1534で4台合計の割当はDB 66,363,392、WAL 98,713,600、保持資料9,633,792 bytes、TRACE 0。区間のノード1 P2P送信は17,676,730 bytes。最低空き28,279,877,632 bytes。起動後VSS前の実測であり、資料搬送・実受賞の負荷、長期定常時の使用量、通常速度は別途取得する。証跡 `g08-rolling-court-v7-live-pre-vss-summary.json`。

通常workerのVSS開始前に、4台の各選択プロセスが同じPIDで担当seatのloopback TB1ポート（38200〜38203）をlistenしていることを確認。blue 1734で4台の選択headerを照合し、EXEC・PANEL・ROLEの各roundで4席それぞれ16件の非公開交換記録の存在を確認した。記録内容・鍵・shareは読み出していない。公開Readyと証明書の包含は未確認。証跡 `g02-rolling-court-v7-pre-vss-holder-readiness.json`。

初代・後継・ROLEの公開Ready試験は、既存のquorum照合に加え、選択ブロックの取引IDとpayload digestを4台すべてで照合して記録する。既存選択のTB1 recovery取引を使った読み取り試験では4台の正しいdigestが一致し、期待digestを変えた比較は拒否された。本番の公開Ready試験は署名済み窓に到達後に実行する。

隔離v7のStudio利用者7で、ローカル4ノードDBをOS sandboxで読めなくした状態の再起動・RPC切替を実行した。通常RPC（blue 1829）・別peer（blue 1847）・元peerへの復帰（blue 1855）で通常の報酬APIが200を返し、各応答のgenesis・状態rootを4台の選択枝で照合。待受なしのループバックRPCと、同一hashに誤ったDAAを指定したcheckpointは、各々の接続・認証エラーで502を返した。設定変更は一時ディレクトリ内で行い、元設定・空のoutboxを確認した。証跡 `g03-rolling-court-v7-studio-before-claim-failover.json`。Claim提出前のG11復旧証跡。提出途中と受賞後の復旧、重複送信・reorgは判定前。

初回の有償受付前にblue 1977の共通選択tipを4台で固定し、Studio 2人の36入力、資料応答・PANEL provider・EXEC sponsor・受賞原資、通常holderの61手数料entryを突合。epoch開始用の1入力がholder planにも記載されるため一度だけ数え、106個の異なる入力が4台のUTXOに同じ額・script・受理DAAで存在することを確認した。選択Court auxに既存予約がある入力は0。最初の比較に混じっていた担当鍵binding用の4入力は、既に選択済みのbinding取引に使われた別枠として除外した。署名・登録・資金移動は伴わない照合。証跡 `g02-rolling-court-v7-live-funding-and-reservations.json`。実行時の利用条件と受賞原資の発行・会計は後続の選択証跡で判定する。

公開Readyの隔離試験driverで再開処理を共通化した。署名済みReady窓の途中でdriverが再起動した場合は現在の選択blueから再開し、記録済みquorumは4台のpayloadを再照合する。元の窓が閉じた場合は新しい投入をせず、元の候補親で採取した認可のみ再利用する。初代・後継に同じ処理を接続。fixtureで窓途中からの再開、選択証跡の再利用、窓終了後の拒否を確認した。ライブのVSSとPREPAREDでの動作は判定前。

隔離v7はblue 2600に到達し、後続世代workerの資金出力をblue 2602で4台確認した。初代PANELはblue 2749、EXECはblue 2901までに各16件の通常 `TB1RDY03` を選択枝に包含し、全payloadを4台で照合（`g03-rolling-court-v7-initial-PANEL-ready.json`、`g03-rolling-court-v7-initial-EXEC-ready.json`）。PREPAREDはblue 2923、2人の通常有償登録認可はblue 2961を共通parentとして準備した。

初代のStudio workerはそれぞれ署名済み登録をoutboxに保存したが、設定されていたRPCが共有EXEC草案の受付を持たず、通常RPCが `this node has no configured shared EXEC producer inbox` を返した。待機中、通常producerのalgo 6ブロックがblue 2962に選択され、4台で共有EXEC carrier件数0。初代には登録・Original・受賞なし。証跡 `g03-rolling-court-v7-initial-studio-exec-close-missed.json`。署名済み期限、選択済みブロック、先行journalをそのまま保全した。

後続世代の試験driverは、各Studioの元設定とoutboxを保持し、採掘開始時に通常の共有EXEC受付を持つproducer RPCへ接続するよう変更。worker失敗と親の進行は組立待ちの段階で検出する。隔離ノードは既存の `MISAKA_PRIVATE_FLOOR_PARENT` を使い、受賞原資の要求がある選択親にだけ通常producerへ採掘機会を渡す。これは隔離運転上の制御で、公開合意・署名検査・当選条件は変更していない。修正済みdriverでの後続登録は判定前。同じ4 DBを再起動し、blue 2962と時計・virtual DAA・commitmentの一致を確認して、初代ROLEを通常経路で再開した（`four-node-after-initial-missed-close-*.json`）。

初代ROLEの公開Ready 16件をblue 3114で4台照合、ROLE freezeは3172。第2世代のhandoverをblue 3265 / DAA 1630に包含し、子blue 3266 / DAA 1631で発効を確認した。61件の後継worker fee planへ切り替えて同一4 DBを復元。別途、2人の36件の支出入力と4件の資料応答用入力を用意した。照会RPCは利用者ごとに従来の38131・38132を維持し、採掘manifestの既存 `producer_rpc` に38130を指定して草案だけを共有受付へ届けた。

第2世代のStudio利用者2人の登録はslot 0・1で同じEXEC close blue 3642 / DAA 1819へ包含。4台で5取引を照合した。通常holderによるfreeze証明書3651、release batch3652、EXEC証明書3653を確認し、3654で証明書を参照可能になった。PANEL closeは3690で、元の署名済み日程内。2人とも通常minerが自然抽選の落選を記録し、Original・G14・受賞は0件。証跡 `g03-rolling-court-v7-generation2-studio-registration.json`、`g03-rolling-court-v7-generation2-studio-certificate-reference.json`、両利用者の `natural-miss.json`。

落選後のPANEL進行中に、4台のうち2台が高速時計の1heartbeat上限を超えた更新を拒否。旧driverは動き続けるRPCの時刻で確認しており、各プロセスがその時計コマンドを適用したことを保証できなかった。driverを各watcherのコマンド受理記録を待つ方式に修正し、blue 3658で選択・署名・時計の証跡を保全した。再起動時は4台で採取した最大観測時刻を初期値とし、既存4 DBの選択枝・全4時計の受理を照合して復旧。空の通常PANEL closeは3690、PANEL証明書は3705、受賞なしの終了を3706で確認した。第2世代末ROLE freezeは3852、3代目の選出は3883。証跡 `g03-rolling-court-v7-generation2-clock-recovery.json`、`g03-rolling-court-v7-generation2-studio-no-award.json`。現在、第3世代の発効を進めている。

第3世代のhandoverを選択し、子blue 3945 / DAA 1970で発効を4台確認（`four-node-generation-3-handover.json`、`generation3-native-calendar.json`）。後継worker資金表の作成で、初代のepoch開始入力が静的な原資表から漏れ、その入力の選択済みchangeを次の世代へたどれなかった。保存済みの正規epoch開始funding receiptを原資表へ加えて再実行し、61件の第3世代fee planを作成・照合した。第3世代の新規資金準備と同じ4台での切替を開始。次の登録・自然当選・受賞は未確認。

第3世代のMiner・worker資金、supplier 4組、EXEC sponsor、PANEL providerを正規経路で準備。blue 3959 / DAA 1977で61件のfee planを切替前検査し、同じ4 DBを再起動した。切替前後の選択checkpoint・時計・virtual DAAの一致を確認。証跡は `g03-rolling-court-v7-generation3-restart.json` と `four-node-generation-3-restarted.json`。第3世代のVSS・Studio登録の進行を開始。

公開fence到達に向け、単一worktree・既存4ノードを維持して並列検証を開始。実台帳の進行・署名・重いビルドを主担当に集約し、保存履歴、Linux候補、fence回帰の照合を分担した。第3世代のPANEL Ready 16件をblue 4110、EXEC Ready 16件を4262で4台照合。Studio利用者2人のslot 0・1登録が同一EXEC close blue 4322（DAA 2159、5取引）に入り、証明書を4333（DAA 2164）で選択。証跡は generation3-PANEL-ready、EXEC-ready、studio-registration、studio-certificate-reference 各JSON。
G09追加調査では保存DB7件の最高virtual DAAは22920で、対象24339・24618の期待headerはいずれも未収録。別途、24340のBond 4件、24342の4台の資金・Bond、24361の入力3件とMAD2 3件の保存観測を照合し、移行比較用の基準に追加した（g09-offline-bmr1-local-history-inventory.json、g09-saved-public-asset-reference-points.json）。G10の候補照合に採択済みfence DAAと有償機能の検査を追加。旧x86_64 CLIの保存出力を拒否し、正1・負8 fixtureを確認。最終Linux native実動は未実施。

第3世代の自然抽選は利用者6が当選、7が落選。利用者6のOriginalをblue 4335で4台が選択し、署名済みPANEL close 4370までに資料1件のprovider受領を確認。PANEL証明書はblue 4385。Studio受取履歴ではこの段階で awaitingAward。証跡は generation3-studio-original-6、6-original-receipt、7-natural-miss、provider-archives-selected、panel-certificate-reference。

第3世代利用者6は正規G14をblue 4387、Finalを4389で選択。正規原資取得を経てPALW受賞blockを4392で4台が受理し、Studio受取記録は320084650080 sompi。4393で元Ticket消費後のCourt予約・責任（liabilityUntil 171065）と資料応答用UTXO 2件を4台で照合。StudioはローカルNode DBへのアクセスを閉じた条件で、受賞後のRPC切断と別ノードへの切替・復帰を完了。証跡は generation3-studio-single-award、generation3-studio-6-after-award-failover、generation3-prior-obligations、g04-rolling-court-v7-generation3-response-inputs。v7の受賞は現在1件。次の登録窓の受賞・3件の重複責任・Court裁定と回収は未確認。

第4世代への引渡しに向け、第3世代ROLE Ready 16件をblue 4473で4台照合し、ROLE freezeを4532、通常freeze証明書を4560で確認した。第3世代受賞後も、source producerの設定済みfee inputが4台で未使用と確認できた。
G05はblue 4558の同一選択点で、第3世代受賞の4配分が320084650080 sompiに一致。経済成熟は0/30、frontier未到達、報酬は拘束中で支出不可（g05-rolling-court-v7-generation3-owner6-market-4558.json）。現行deferred会計はLockedAwardを書き出す一方、通常foldに解除を適用する入口がなく、成熟の深度を読む診断もspendable=falseを返す。通常POSITIONの買い・売りは既存CLI経路があり、受賞金の自動解除・実支出を別途検証する。
第4世代のROLE選出はblue 4564で4台照合。blue 4566で、第3世代の受賞・Court予約・原期限・責任の証跡をblue 4393の記録と再照合し一致した（g03-rolling-court-v7-generation4-election-prior-obligations.json）。第4世代の運用鍵binding、handover、登録・受賞は進行中。

公開fenceの設定回帰は現行の歴史境界を固定したまま修正し、対象6件すべて合格。公開・unpinned DevnetでのGC2無効、既存fenceのarming、公開履歴のparameter境界を確認（g12-g13-fence-preflight/PublicFenceCoreRegression.log）。GC2認証・creditの通常受付と公開候補の実動は別判定で未確認。最新の隔離profile・GC2・fenceの統合回帰は実行中。
G05は経済成熟のfrontierが受賞blockと照合対象のstate tipを結ぶ選択枝上にあることを検査するようにした。同じblueの別block・別枝・比較不能を未達として扱う。7境界の対象回帰を追加し、構文とdiff検査を実施した。認証済み後続仕事の台帳記録、成熟receiptと実UTXO引落しの同一blockへの結合、解除と支出の実動が残る。

第4世代運用鍵4件を選択枝へ包含し、handoverの子blue 4627 / DAA 2311で第4世代発効を4台照合。新しい日程はEXEC 4842–5002、PANEL 4690–5050、ROLE 5054–5212。通常workerのfee planを準備し、新しいStudio利用者用の資金準備を開始。発効後にも第3世代の受賞・元予約・責任を4台で再照合し、受賞直後の保存記録と一致した（generation4-native-calendar.json、g03-rolling-court-v7-generation4-handover-prior-obligations.json）。

第4世代の通常資金準備を完了し、blue 4641 / DAA 2318で61件のfee planを照合。既存4 DBを再起動し、同一checkpoint・virtual DAA・時計を確認した（generation4-restart.json）。第4世代VSS・Studioの通常経路を開始し、G08用に同じ4ノードのCPU/RAM/GPU・RPCカウンタ・台帳/資料容量の採取を開始（g08-rolling-court-v7-generation4-resources.ndjson）。
G05の独立POSITION売買用に、blue 4664で成熟済み通常coinbase、Court予約と役務fee表からの分離、通常のKIP-9 Massと手数料条件を4台照合。最初の候補はstorage Mass条件が不足し、資金案を実行可能な二入力分の独立した送金に置き換えた。証跡は g05-rolling-court-v7-exact-position-funding-4664.json。送金・売買・実会計の照合は未実施。
既存GC2 dealer状態のsnapshot・IBD読み戻しで、共有scannerが正規aux行を拒否する問題を特定し、既存の型付き行だけを認識する修正と対象回帰を追加した。対象回帰の実行結果は未確認。

第4世代のPANEL Ready 16件をblue 4789で4台照合。G08の暫定計測ではblue 4641–4805の7サンプルすべてで選択tip一致、header時計は実測63.32倍（100倍目標は未達）、最小実空きは27,148,775,424 bytes。集計表示の誤ったキー参照を修正して終了0を確認した（g08-rolling-court-v7-generation4-vss-verified.json）。同じ環境でEXEC・Studioと測定を継続。
GC2のOriginal受付記録を通常journalに保持する処理と、選択済みcloseの親state rootを照合する履歴readerを追加。既存dealer行と新しい受付記録の復元・再送・undo/redoの対象回帰を一括キューへ渡した。Rust回帰、署名済みGC2登録を検証する通常受付との接続、4台の認証credit計上は未確認。

第4世代のEXEC Ready 16件をblue 4941で4台照合。Studio利用者2人の正規登録が同一EXEC close blue 5002に入り（slot 0/1、5取引）、freeze 5012、release batch 5013、EXEC証明書5014 / DAA 2504まで選択。証明書を参照できる子blue 5015で、第3世代の受賞・Court予約・責任が受賞直後と一致することを4台で再確認（generation4-exec-prior-obligations.json）。第4世代の自然抽選・Original・受賞は未確認。必要時に同じ4台で第5世代の通常handoverを進められるよう、隔離ドリルの世代選択を拡張して構文確認した。
GC2・隔離profile等のRust対象回帰は37件合格。正規Originalの証明書による履歴選択、別Original拒否、undoを含む単体回帰を確認した（GC2AndPrivateProfileCoreRegression.log）。後続の状態復元・経済frontierの回帰を同じtargetで直列実行中。通常受付からの実台帳への認証credit計上はまだ未確認。

第4世代はStudio利用者7が自然当選、利用者6が自然落選。利用者7のOriginalがblue 5016で4台の選択枝に入り、5017でproviderが資料1件を受領。先行する第3世代の受賞・Court予約・責任は同じ5017の4台照合で受賞直後の保存値と一致した。正規のPANEL close 5050に包含、公開とG14を進行中。証跡は generation4-studio-original-7、generation4-studio-provider-archives-selected、generation4-original-prior-obligations、generation4-studio-panel-close。第4世代のFinal・受賞は未確認で、連続受賞の判定は継続。

第4世代のPANEL証明書はblue 5066、選出Panel 1席のG14完全再実行3取引は5068で4台が選択。G14がmempoolから選択枝へ移った瞬間、隔離ドリルがgetMempoolEntryのnot foundを失敗として停止した。既存4台の選択本文を照合し、監視側で同じtipから再観測する修正と、署名済み登録・Original・PANELを保持してG14以降を再開する入口を追加。再開後、Finalを5070、利用者7のPALW実受賞を5073で確認。Studioで320084650080 sompiと受賞後の接続切替・復帰を確認した。
blue 5074で第3・第4世代の受賞2件と同時に残るCourt責任を4台で確認し、先行責任は元の値と一致。第4世代応答資金2件も照合した。通常CLIの組合せ検査 review-continuous-awards は QF1 liability differs from accepted contract で失敗。独立した4台の状態観測は成功したがG02/G03の正式回帰は保留して原因を調査中。証跡は generation4-combined-prior-obligations、generation4-studio-single-award、generation4-studio-7-after-award-failover、g04-rolling-court-v7-generation4-response-inputs。
GC2復元・Original journal・frontierを含む凍結core回帰40件が合格。通常consensus readerのprivate-integration-config型検査も終了0（GC2RestorationAndDeferredFrontierRegression.log、GC2ConsensusReaderTypeCheck.log）。G08のblue 4641–5067は31/31サンプルで4台のtip一致。PANEL入りまでの計測時刻で33.30倍、GPU利用率の最大95%。計測点の一部はheartbeatの記録時刻がないため、両端とも同じサンプラー時刻を使用（g08-rolling-court-v7-generation4-panel-start.json）。

連続受賞の責任重複判定を訂正。blue 5074の4台のstate proofから、先行第3世代ClaimのMiner lot 7とPanel lot 4はheld=false・残高0・active dutyなし、supplier lot 8のみ拘束中と確認。第4世代Claimは3役とも拘束中。第3世代は異議なしでnoticeUntil 2448の直後に正規解放し、第4世代受賞はDAA 2533。先行の署名済み最長責任期限171065、Court予約行、受賞の履歴が残っていても当該Bondの拘束は継続していない。通常CLIの拒否が妥当で、2件の実受賞は成立、G02/G03の責任重複条件は不合格（g03-v7-gen4-award-overlap-live-bond-lots.json）。第4世代のnoticeUntilは2788。同じ隔離4台で第5世代の正規ROLE進行を開始し、同一または十分近い受付窓で複数当選・受賞を狙う。署名済み期限は保全する。

第5世代の運用鍵4件と通常handoverを選択。子blue 5308 / DAA 2651で4台の新世代と日程を照合（EXEC 5522–5682、PANEL 5370–5730、ROLE 5734–5892）。同一EXECに3利用者を入れる隔離ドリルを統合。第3枠はMiner Bond 0・slot 2・資料供給Bond 2・別Studioの通常認証を使用し、Miner Bond 1はPanel payeeとの役割競合のため候補から外した。資金／worker／provider／ Studioと3件の受賞記録の構文・名簿と資金連鎖をオフライン照合し、4台のROLE・資金適格性を現在枝で再照合して通常資金準備を開始。3件の有償登録・自然当選・実受賞は未確認。検証時には同じEXECのslotと実Bondを通常CLIで照合する。

第5世代はStudio 3利用者・資料供給3組の正規資金を準備し、利用者用54の新規手数料入力と運用fee plan 61件をblue 5328 / DAA 2661で照合。provider支払鍵とMiner Bond 0の所有鍵が同じになる問題を、専用provider payerと既存operatorの分離で修正。最初の宛先照合はraw seedをUTF-8のkey-fileとして扱い停止し、支出前に既存のkey-stdin経路へ修正。確定済み支出を再送せず、専用provider資金がblue 5322で4台に選択された。同じ4 DBの再起動で選択checkpoint・virtual DAA・時計が一致し、第5世代VSSと負荷計測を開始。3利用者の実登録・当選・受賞は未確認。

第5世代はPANEL Ready 16件をblue 5470、EXEC Ready 16件を5621で4台照合。3利用者の通常PREPARED認可と同一親への署名済みdraft 3件を確認したが、正規producerが Court marker turns不足で共有EXEC closeを組み立てず、登録は0件。4台は署名済みcloseの親blue 5681 / DAA 2837に留まり、draftと既存予約を保全した（g03-rolling-court-v7-generation5-three-draft-close-rejected.json）。上限4枠だけでは3件分の実効容量を保証できない。期限別の不足箇所を調査中。第5世代のVSS計測はblue 5328–5497で79.16倍（g08-rolling-court-v7-generation5-vss-interim.json）。
GC2はEXEC初回share前のWorkContextを登録・anchor・実効順序・予約と照合する型付き検査を追加。新規2回帰は既存targetで実行中。通常の新版headerから照合入力を供給する接続は残る。

第5世代3件拒否の原因を元選択親で確定。周期4・幅10で第3・第4世代の旧予約がphase 0・2を占有し、空きphase 1・3の2枠に対して3枠を要求していた。段階別見積りに入る前の正規拒否。空いている2枠では資料取得・反証提出・裁定の各期日を満たせるため、G02の独立確認を続行。元の3件のinbox SHA-256を保全し、署名内容が同一のslot 0・1の別入力を使い、通常producerでblue 5682に2件を包含した。3件同窓のG03は不合格のまま。新版producerの容量拒否に要求数・残数・planner由来の拒否理由を返す差分を追加し、受理条件は維持。対象回帰は未実施。G05用の読み取り事前検査を全現用・保存fee planへ拡張し、同親で成熟coinbase 9本と、通常walletの1入力／250000 sompi fee／change 0のdry-runを確認。実送金・売買は未実施。

第5世代slot 0・1のEXEC証明書をblue 5695で選択し、両利用者の通常推論後の自然落選を確認。PANELを通常経路で閉じ、blue 5748でOriginal 0件・受賞0件として終了（generation5-studio-no-award.json）。G02は未合格。G03は空の独立隔離genesisで同一のv7期限別ルールと3利用者計画を再現する読み取り専用準備入口を作成。公開入力でmanifest生成・native ID照合と4回帰が合格（plan_v7_run.py、test_plan_v7_run.py）。新genesisの起動・3件受付は未実施。
G05の通常POSITION市場。専用traderへの2,342,000 sompiの送金2件をblue 5749・5750に包含。初回previewと実送信のtxidが異なったため、4 mempoolで実TXを復元し、再送せず包含した。買いは5751、売りは5753で4台に包含。親状態を返すgetMoe3Positionは各子5752・5754で照合し、保有99,369 atoms→0、在庫回復、発行量保存、準備金1,987,400→20 sompiを確認。売却net 1,888,011 sompiの実UTXOは未確認（現在の2,092,000 sompiは売却手数料のお釣り）。証跡 g05-rolling-court-v7-position-{buy,sell}-selected.json。経済成熟後の受賞金支出は別の未完了項目。

G05の通常POSITION売却代金1,888,011 sompiをblue 5755のcoinbase出力とtrader UTXOで4台照合。5756の選択親をコミットした証跡でqueue keyが消費済みとなり、同じ支払UTXOが1本だけ残ることを確認。5753は売却取引の本文包含、5754で選択親のmerge-setから注文が確定し、同時点のgetMoe3Position（tip後状態）とgetPalwStateProof（headerがコミットする親状態）の観測差により当初はqueueを確認できなかった。5755では親のqueueと払出しを同時に照合した。投入2,092,000 = 買いburn 104,600 + 売りburn 99,369 + 払出し1,888,011 + 準備金20（sompi）。証跡 g05-rolling-court-v7-position-sell-payout-selected.json、g05-rolling-court-v7-position-sell-payout-consumed.json。通常POSITION売買・払出しのこの試験は合格。30アンカー後の受賞金解除・実支出、T12経済全体の合格はなお未確認。

新しい隔離genesisへ切り替えるため、現行v7の停止前チェックポイントを4台のblue 5756 / DAA 2875で照合した。第3・第4世代の受賞と残っているCourt予約行、POSITION売却の払出しUTXOが保存記録と一致。時計、4台の運用fee plan、拒否済み3件の証跡、2件の受賞・払出し証跡にSHA-256を記録（g03-rolling-court-v7-pre-cutover-live-pin.json）。この時点では既存fleetは稼働し、停止後のDB・署名journalの封印と新genesisの起動は未実施。
G08第5世代の55サンプルはすべて4台の選択tipが一致。blue 5328–5756の27.09分を通じたheader時計は18.84倍。実推論中の待機と市場取引を含み、VSS区間の79.16倍とは分けて記録。GPU最大96%、最小実空き25,267,785,728 bytes、最終DB実割当約281 MB、WAL約16 MB（g08-rolling-court-v7-generation5-summary.json）。100倍・通常時計・長期飽和条件は未合格。
GC2のEXEC前固定target回帰は2件合格。anchor・実効順序・登録契約の一致と、anchor時点の予約有効性を確認（GC2PreShareAnchorCoreRegression.log）。後から追加したCourt容量の詳細診断は別回帰を起動。GC2通常受付につなぐ新版headerと、公開発効条件は未確定のまま。

G03の新隔離run用に、当選結果から選ばない新規公開isolation commitmentを先に固定し、既存native verifierで異なるgenesis・parameter ID・schedule IDと現行v7のCourt規則を照合した（g03-rolling-court-v7-three-user-new-run-plan.json）。現行4ノードについて停止直前に選択checkpoint・時計・証跡・手数料表を再照合し、同じ親の変化を拒否する停止／DB・journalインベントリ化の入口を用意した。検査モードはblue 5756で成功。新runディレクトリ作成、現行ノード停止、新ノード起動はまだ行っていない。初回3利用者用テンプレートを並行検証中。

現行v7の4台をblue 5756の保存checkpointと照合して正常停止し、DBと署名journalのファイル別SHA-256を封印した（g03-rolling-court-v7-stopped-preservation-manifest.json）。同じ運用枠・loopback portと既存release・Metal資材を使い、別genesisの4台を起動。旧DBや過去の署名journalを新runへ複製せず、32バイトの承認済み鍵の公開対応と、4席の新規運用鍵を照合した。4台が同じgenesis・parameter/schedule ID・genesis UTXO commitmentを返した（mac-devnet-short-court-rolling-three/four-node-genesis-checkpoint.json）。初回3利用者のテンプレートを新runのみに導入し、正規TB1復旧点DAA 40に向けたheartbeatを開始。3利用者の正規受付・自然当選・実受賞は未確認。

新genesisでは4席の20運用・公開channel鍵の相異と再実行時の一致、unsigned初回／rolling ROLE日程の必要間隔14に対する158、前任4鍵のgenesis planとの一致、MAD2公開登録資料を照合。新runのpin専用の通常TB1復旧・モデル資本／費用のスクリプトを配置し、旧runのfee splitterバイナリを新genesisで流用しないようhelperの入力pinを更新した。実ビルドは既存core検証後に直列で行う。開始直後にはVSSとは別のheartbeat搬送に遅れがあり、受理済みのブロックを既存コントローラで再搬送して4ノードの同一選択枝を維持。blue 16 / DAA 7まで進行を確認。DAA 40の共通checkpointとnative preview後に正規TB1復旧を提出する処理を待機させた。
Court容量の詳細診断・期限calendar・予約の原子的反映と再生・Mass／保持量境界のcore回帰17件が合格（CourtCapacityTemplateCoreRegression.log）。新genesis専用のfee splitterは同じ既存CLI依存から正常にリンクした。正規TB1復旧を4台で確定後にMAD2採用・資本と運用鍵登録を進める処理を待機させた。通常復旧・モデル発効・3件受付の実動は継続中。

新しい3利用者用genesisの通常TB1復旧トランザクションをblue 82 / DAA 40に包含し、子で4台の選択枝を照合した（mac-devnet-short-court-rolling-three/four-node-funded-recovery.json）。genesisモデルのcontainer bindingと48件のworker初期費用を4台で確認し、費用計画には重複のない60入力を割り当てた。MAD2 authorityをblue 88 / DAA 43で照合。既存提案の投票は初回に隔離run内の署名用ディレクトリ不足で停止したため、このgenesisの既存委員会鍵を所定の3個のjournalに接続し、同じ提案anchorから再開した。3席の署名を作成し、通常quorumの選択包含を確認中。3人の実ジョブの事前検査はcompute Mass 49,837、transient Mass 113,668、受賞者1件のstorage見積り20,089,560 bytes。G02/G03/G11の実受付・受賞・責任重複は判定前。

同じMAD2提案の正規YESをblue 93 / DAA 46、2本の独立した資料応答入力をblue 95、資本割当をblue 97 / DAA 48で4台照合。既存の通常CLIで4席の運用鍵登録をblue 101 / DAA 50までに確認した（four-node-model-yes.json、four-node-supplier-response-inputs.json、four-node-capital-assigned.json、four-node-initial-key-carriers.json）。Studio 3利用者のローカル設定を用意し、4台で未使用・予約なしを照合したtreasury changeから通常送金を開始。受賞用producerの事前検査が成功した後、同一DBと時計の4台再起動を実行するよう待機中。

Mac Studioで、対象の2 Git commitから再生成可能な一時ZIP 2本を全blob照合し、未使用を確認して289,702,549 bytesを削除した。実空き24,401,719,296 → 24,691,421,184 bytes（mac-devnet-short-court-rolling-three/evidence/temporary-pre-archive-cleanup.json）。ノードの資料保持用空き容量基準に近いため、実受賞前の使用量を引き続き測る。

3利用者への通常資金送金はblue 104、対応する3 workerの独立費用はblue 107で4台が確認した。blue 106 / DAA 52の起動時G08標本は4台のtip一致、各RSS 201,984・175,824・173,616・167,552 KiB、実空き24,674,848,768 bytes。証跡 g08-rolling-court-v7-three-user-bootstrap-resources.ndjson。資料応答・EXECスポンサー・provider・受賞原資を通常経路で準備中。現runで判明したmanifest配置、専用splitter、3利用者のsource queue、MAD2 journalの事前条件を再生成テンプレートにも反映し、公開入力のfixture 4件が合格した。G05の成熟判定と原資清算の未接続箇所、対象回帰を g05-v5-maturity-and-spend-map.md に整理した。清算は未実装。

隔離4台で3供給者に資料応答用の2入力ずつをblue 113、EXECスポンサーを114、PANEL搬送専用費用を115、受賞producerの2入力を117、epoch開始入力を118で確認した。Studio側の通常手数料出力は各12件、合計36件をblue 121までに4台で照合。署名済みのEXEC・PANEL・ROLE用VSSのローカル保有資料は、4席それぞれ16件を確認した（pre-vss-custody-counts.json）。選択枝でのReady・freezeはこれから。

資料保持閾値の余裕を確保するため、停止済み隔離runの過去の再実行資料と搬送資料9コピーについて、元ファイルとSHA-256一致を確認しAPFS cloneへ置き換えた。パス、バイト列、mode、owner、mtime、ACL、拡張属性を再照合し、旧4台の封印対象には触れていない。各操作で合計約3.09 GB解放し、最終実空き27,741,356,032 bytes（historical-replay-extent-dedup.ndjson）。

G13通常経路の監査で、認証済みWorkContextへ渡す実効取引順と実行anchor後状態の認証が通常header経路に欠けることを確認した。PALW rootがblock hash自体を含むため、同じheaderに自己のpost-state rootを直接追加すると循環する。既存の親状態rootを維持し、検証済みの直接子でanchor後状態を開く候補と、証明到着順と独立したcredit・経済receiptの接続順を g13-ordinary-callsite-audit.md に記録した。新版wireの実装・GC2の4台実証は未了。

blue 124 / DAA 61で合計72件の分割手数料出力を4台で照合し、そこから工程別に重複のない54入力を配分した。Replay・Final・受賞の3件分を構成し、通常受賞producerの原資・Bond・3 workerの共通queueを選択枝で事前検査。既存4 DBを再起動し、同じ選択tip・PALW/UTXO root・virtual DAA・可変時計を照合した。証跡 four-node-before-initial-three-worker-restart.json、four-node-after-initial-three-worker-restart.json。通常worker起動後、VSS準備点blue 2600に向けて100倍設定で進行中。G08の採取を開始し、実効速度は区間終了時に評価する。旧v7封印対象3,324件・307,712,829 bytesは空き容量整理後に全件SHA-256再照合済み（historical-dedup-seal-verification.json）。

G08の再起動後の速報はblue 124–305、6標本すべてで4ノードのtip一致。両端の選択header timestampを4台で確認し、実効84.55倍、毎分72.46 blueを測定。試験設定100倍に対して実効100倍の目標は未達。最小空き27,656,105,984 bytes、ノードRSSの標本最大242,912・196,912・196,736・199,408 KiB、ホストGPU最大96%。末尾時点の合計割当はDB 17,371,136、WAL 21,200,896 bytes、保持資料とTRACEは0。証跡 g08-rolling-court-v7-three-user-early-summary.json。VSS前区間の速報であり、資料搬送・G14・受賞時の性能は引き続き採取する。

G05の現行RPCで、元契約を照合した後のCourt・選択枝frontier・認証アンカー数の判定を型付きに集約した。30アンカー、深度0、未到達、Court未確定の境界を含む対象core回帰を既存targetで起動（G05DeferredEconomicReadinessCoreRegression.log）。原資の同一block清算と実支出は未接続。容量確認で旧中断ビルドの未使用object 88本のみを整理し、実空きを約90 MB確保した（stale-core-compile-objects-cleanup.json）。

初回Studioの結果確定後に同じgenesisで正規ROLE引継ぎを実行できるよう、第2世代の手順8ファイルを現run専用に配置した。既存ファイルとの衝突なし、bundle digest照合、fixture 3件合格（second-role-template-install.json、second-role-template-fixtures.log）。先行予約と未決義務から選択親の空きCourt位相を読む入口を含む。第2世代のROLE実行・費用設定reload・新規署名・受付は未実施。G08はblue 2600から初回VSS・Studio・資料搬送・実受賞の別区間を採取する監視を待機させた（initial-three-live-resource-sampler.log）。

G05の通常foldは、受賞原資の候補を親状態で見つけた後、当該blockのCourtとfrontierを反映した状態で受賞・後続アンカーを再検査する必要がある。無効行を読取予算に含める探索と同block取消の境界fixtureを g05-v5-bounded-maturity-entry.md と g05-bounded-maturity-post-court-fixture.patch に用意。fixtureは構文・適用前検査済み。実際の選択原資の減額・支払いは未実装。

G05の有界アンカー読取・再照合と、G13のローカルpre-share用の直接子開示をレビューし、現行のG05回帰が合格した後に差分適用と対象回帰を直列実行するキューを用意した。G05は無効行も読取予算に計上し、同じordinalに別ブロックが現れた場合や当該blockでのCourt取消を区別する。G13は既存のheader hashとPALW状態証明が同じroot適用条件を使う。競合枝のcreditにはローカルsink条件を流用せず、新版のSecurityParentと実効取引順を別作業として扱う。公開パラメータ・発効境界は未確定で、現行隔離4ノードは既存バイナリで採掘準備を継続する。

同じ隔離4ノードの第2世代ROLE引継ぎを、初回の結果と各受賞者のStudio復旧が確認できた後に実行する待機処理を起動した。初回runner失敗時は既存状態を調査できるようその場で停止し、稼働中の4台へ別genesisや第2世代の費用設定を先回りで投入しない。0〜3受賞、復旧未完了、競合receipt、別genesisを使った入口試験に合格（second-role-continuation-fixtures.log）。

G08の継続測定はblue 124–1179、30標本すべてで4台のtip一致。header時計85.20倍、毎分72.73 blue、ホストGPU最大96%、最低空き27,656,105,984 bytes。既存100倍設定でのVSS前測定。証跡 g08-rolling-court-v7-three-user-1000-blue-summary.json。VSS・実推論・PANEL資料搬送中の測定は別記録とする。

G08で100倍未達の切り分けを実施。blue 124–1353の614組で、選択blueが2進む実時間中央値は1.518秒。時計制御ログから全区間85.18倍を再算出した。区間末はgenesis基点の100倍上限に対して162,689,307仮想msの余裕があり、全体上限に張り付いて停止した現象ではない。隔離バイナリは1回につき通常heartbeat間隔以内の時計進行を要求する。現行runの進行設定と署名日程は保ち、搬送・推論が入る区間を分けて計測する（g08-three-user-clock-controller-budget.json）。

G08の時計搬送をblue 1594–1628の18回で実測。10ms刻みで時計指示、4台の反映ログ、選択枝更新を照合し、指示から最終ノード確認までの中央値99.1ms、最初と最後のノード確認の差59.6ms、指示から選択更新まで402.6msを観測した（g08-three-user-clock-ack-latency.json）。通常の1 heartbeat刻みとgenesisの100倍上限を維持したまま、隔離バイナリの時計指示pollを100msから25msに変更。実行中の4台は既存バイナリを継続し、修正版の再計測は他の必要修正と同時にビルドした後に行う。修正版の実効100倍達成は未確認。

VSS前のblue 1641で時計ペーサーが進行待ちになった。4台は時計指示を反映しており、ノード3の確認行だけが別ログの書込みで分断されていた。元ログを保持したまま、確認prefixと次行の対応を復元し、反映時刻が指示より進んでいる通常ケースも認識するよう修正。途中行、対応しないsuffix、指示より古い反映を含む回帰に合格（clock-ack-parser-fixtures.log）。隔離Rust側でも出力前に確認行全体を組み立てる変更を追加。修正版Rustバイナリは未ビルド。

通常ブロックを照合すると、同じ時計の間にblue 1643へ進んでいた。4台の共通tipと時計確認を保存し、ペーサーとGPU nonce scannerだけを入れ替え、既存4台・DB・署名journalで再開した（clock-ack-recovery-cut-1796754739487.json、initial-three-clock-ack-resume.log）。再開後に4台の選択枝が進行し、blue 2600のVSSを引き続き待つ。再開後のG08標本と、初回完了後に進む第2世代ROLE待機も再設定した。

G05の最初の対象core回帰は6件合格、失敗0（20m37s、G05DeferredEconomicReadinessCoreRegression.log）。続けて、G05有界アンカー読取・同一候補のCourt再照合と、G13ローカルpre-shareの直接子開示の差分を適用し、同一targetで直列回帰を開始。G05の実清算とG13の通常ネットワーク合意接続は未完了。

G09で既存releaseの依存キャッシュから読み取り専用の資産比較器をリンクし、保存済みhost95・IBMの停止DBをネットワークと保存元への書込みを拒否した状態で開いた。DAA 24338の同じ選択tip、header/body、PALW post-state carriageを再照合。Bond 26行、Claim 83行、旧POSITION 2行など、型付き資産分類の件数・digest・金額が一致した。この保存点のMAD2決定、MOE3 POSITION、EVM決済の該当行は0件。比較器SHA-256 7652869b66aa76dc9c67d23b53a60498324177748cbc86bc4adf12522c0d5ed5（g09-saved-t12-assets-24338-two-sites.json）。24339以降の不足する正規履歴、旧発効点24618をまたぐ再生、新発効境界での資産・契約の保全は未確認。

### 総合合格までの残セッション見積りの更新

着手できる保存履歴とLinux環境が揃う前提で、現在の作業枠を含め残り10〜15枠を目安とする。G01〜G13を同じ最終候補に結び付けて判定する。

| 残作業 | 目安 | 確認する結果 |
|---|---:|---|
| G02・G03・G11 | 2〜3枠 | 初回のStudio 3件同窓、自然当選後の実受賞、責任が残る間の別EXEC窓での後続受賞、報酬帰属と復旧 |
| G04・G05 | 2〜3枠 | Court資料応答・裁定と実回収、元契約の経済成熟・原資一回清算・受賞金の実支出 |
| G12・G13 | 3〜4枠 | GC2の通常認証・版付き履歴選択・復元への接続、同一Claimの事後Court、4ノード実証と安全性条件 |
| G06・G07・G08 | 1〜2枠 | 最終候補のLMC/EVM関連回帰、工程途中の復元・reorg・IBD・GC、通常時計と負荷 |
| G01・G09・G10 | 2〜3枠 | 保存済み公開T12の境界前後の再生、Linux x86_64ネイティブ、最終digest・更新・復旧手順 |

見積りの変動要因は自然当選を伴う連続受賞、GC2の履歴選択との統合、DAA 24338より後の正規履歴、native Linux x86_64環境、今回の公開発効条件の確定。外部入力が不足する間は準備済みの工程を継続する。総合合格後の公開Testnet配備は別途明示承認を前提にさらに1枠を見込む。候補の隔離更新・復旧手順を docs/operations/releases/release-process.md §5 に、G12/G13をGOALS.mdの受入表に反映した。

blue 2149で4台の選択状態を照合し、初回の署名元日程はEXEC close blue 2962、PANEL close blue 3010、EXEC公開DAA 1483以上1504未満と確認。Originalはblue 3009までが最終包含位置。現時点の照合は署名日程と現在の選択枝であり、証明書公開・Originalの実時間を計測した結果ではない（initial-three-cutoff-pre-vss.json）。

第2世代のreload前後照合、費用、Studio認可の9本を現runの未使用パスへ導入した。最初の資金候補は初回providerの支払changeから、後続2本のproducer送金とepoch開始送金を経た最新changeへ訂正した。保存済みの3送金連鎖と既存保護対象123 outpointを照合し、資金・金額・genesis改変を拒否するfixtureを実行した。現時点の選択枝で当該出力が使用可能かは送金前に4台で確認する。初回完了前に第2世代の署名、送金、reload、Studio起動は行っていない（second-cohort-epoch-source-install.json）。

### 垂直統合と一括検証

ユーザー指示に従い、作業worktreeとMISAKA-testnetのAGENTS.mdを更新。未接続の通常経路を先に入口から保存・復元・外部観測まで統合し、差分レビューと試験準備を済ませてから、固定したソース版で回帰・候補ビルド・4ノード実証をまとめて行う。G05の清算・支出とGC2の通常受付・履歴選択・復元は、部分差分の納品ごとのビルドを追加せず、担当の成果を統合する。開始済みのcore回帰と既存バイナリによる隔離Devnet運転は証跡として継続する。

新しい隔離環境でblue 2600 / DAA 1299を4台の同一選択tipとして保存し、PANELからVSSの公開段階へ移った（variable-clock/checkpoint-2600.json）。時計ペーサー復旧後のblue 1684〜2608は28標本すべてで4台のtip一致、実効80.08倍、毎分68.28 blue、最小空き27,678,289,920 bytes。VSSに入る区間は別採取を開始済み（g08-rolling-court-v7-three-user-resumed-to-vss.json）。

PANEL用VSSのReady 16件がblue 2749 / DAA 1374までに選択枝へ載り、4台で包含本文と資料digestを照合した。各holderの私的交換記録16件も照合済み。証跡 mac-devnet-short-court-rolling-three-initial-PANEL-ready.json。続けてEXEC側のVSS、PREPARED、Studio 3人の共同EXEC受付へ進行中。

方針改訂前に開始済みのcore検証が終了0。同じ試験バイナリで、経済成熟・Court再照合7件、GC2ローカルpre-share直接子2件、既存のpinned-header状態証明1件が合格した（g05-g13-grouped-core-test-binary.sha256）。GC2の新版header・SecurityParentによる通常受付と、G05の受賞原資・役務・市場の一回清算は、通常経路へ統合した後の一括ビルドにまとめる。

EXEC用VSSのReady 16件をblue 2901 / DAA 1450で4台照合し、blue 2925 / DAA 1462でPREPAREDを確認。Studio利用者6・7・0へ同じ選択親blue 2961で通常経路から認可を渡した。3人の有償登録は同じEXEC close blue 2962 / DAA 1480のslot 0・1・2に包含され、5取引が4台で一致した。選択子blue 2963がcommitする受付直後状態で、Court期限別予約3件が異なる位相0・1・2を確保し、位相3が空きと確認。受付前状態の予約は0件（initial-three-registrations-and-court-reservations.json）。実推論後の当選・Original・G14・Final・実PALW受賞は未判定。

初回3件のEXEC freeze証明書はblue 2968、release batchは2969、EXEC証明書参照はblue 2970 / DAA 1484で、通常holder経路から4台の同じ選択枝に包含された。選択子blue 2971を観測し、PANEL close blue 3010の手前でブロック進行を保持したまま、各Studioの実計算と自然抽選を待機中。証跡 mac-devnet-short-court-rolling-three-initial-studio-{freeze-certificate,release-batch,certificate-reference}.json。3件の登録・予約と共有EXEC証明書を確認済み。Original以降の合否は別に記録する。

初回Studio利用者7は実推論後の自然抽選に当選し、Originalの4取引がblue 2972 / DAA 1485に入り、4ノードの同じ選択枝で一致した（mac-devnet-short-court-rolling-three-initial-studio-original-7.json）。PANEL close blue 3010までに包含。利用者6は自然落選（initial-studio-6-natural-miss.json）。利用者0の結果と、G14・Final・実PALW受賞は引き続き観測する。

利用者0のOriginal packetでは、本人のTB1ORG01は4台のmempoolに到達したが、添付のMOE2REF2・FOW1PR01・G14SUP02の3取引は、payloadと入力照合で利用者7のblue 2972包含分と一致した。Studio 0の通常CLIはそのうち1件の既受理エラーで終了。隔離driverは新規4取引の同時包含を待っており、選択枝はblue 2972を維持。利用者0のOriginalは未包含。署名済みpacketと利用者7の選択結果を保持し、通常CLIの添付取引組立てと、成立済み利用者7のPANEL以降への再開条件を調査する。

blue 2972の本文を4台で再照合し、直前の「利用者7と同一取引」という記述を訂正する。利用者0と7の保存済みpacket同士の重複は0件。選択blockには利用者7の4件に加え、利用者0自身の補助3件が別の取引として包含されていた。未包含は利用者0のOriginal本体1件。packet SHA-256と照合結果は original-carrier-identity-recheck.json。分割包含の原因と通常受付での復旧条件は調査中。

blue 2972を指定し、現tip状態を読む通常PANEL intake RPCを4台で照合した結果、正規Original行は0件だった（initial-original-panel-intake-at-2972.json）。利用者7の4取引は本文に包含されたが、合意上のOriginalは成立していないと訂正する。ネイティブ受付は候補本文のMOE2REF2を読み、複数あれば拒否し、利用者0の残り本体だけでは必要な同一本文の補助取引が不足する。両者の自然当選と取引包含は記録し、正規Original・G14・受賞の合格に計上しない。通常の空PANELと正規ROLEへの引継ぎを準備する。

blue 2972の本文から、Original本体1件と、2候補のMOE2REF2・FOW1PR01・G14SUP02各2件を4台で照合し、通常templateの取引束の回帰入力として保存した（initial-original-template-group-regression-input.json）。初回の待機driverを終了し、同じ4 DB・時計・鍵で空PANEL再開を実行。close親blue 3009の四台PANEL intakeは空、通常providerの空PANELをblue 3010に包含した。PANEL証明書公開後に通常ROLEの引継ぎを実行する待機処理を起動した（empty-panel-recovery.log、second-role-after-empty-panel.log）。先行の自然当選・取引本文包含を実受賞には計上しない。

空PANEL後の通常ROLEでReady 16件をblue 3113までに4台照合し、署名済みcloseに従ってROLE freezeをblue 3172 / DAA 1585へ包含した。通常の後継公開と発効を続行中（second-role-after-empty-panel.log）。第2世代のreload用空inboxを作成し、初回受賞が成立しなかった台帳で既存producer費用出力2件が4台すべてで未使用と確認した。reload直前にも再照合する（generation2-producer-fee-inventory-precheck.json）。

通常ROLEの後継選出はblue 3201 / DAA 1600で観測し、選出席の鍵登録を既存4ノードで続行中（second-role-after-empty-panel.log）。発効とreloadは別に照合する。

G02・G03・G11のOriginal修正として、通常producerのtemplateに署名済み4取引の一体選択を統合した。最初の選択と補充で同じ取引集合を使い、後段の制約で一部が落ちた場合は手数料列も含めて集合全体を外す。保存済みblue 2972の2 packetを照合した結果は original-template-packet-preflight/preserved-original-template-review.json。差分と逆適用の静的確認は通過。初回候補に4件が揃わない高負荷時の継続受付と、同じ親状態での4台PANEL intake、再送・reorg、他用途REFと旧契約の回帰は未検証。一括ビルド前に通常mempoolからの候補供給を照合する。

Originalの一括除外処理を通常selectorの呼び出し契約に合わせた。refillが始まるたびにselectorの拒否通知先は最新batchへ切り替わる。前のbatchに属するOriginalの取引を最後にまとめて外す際は、本文と対応する手数料からのみ外し、古い取引IDをselectorに再通知しない。受入試験は初回選択の取引が後段の制約で落ち、refillも走るケースを含め、panicなし・部分包含なし・手数料対応を確認する。型検査と実動は一括検証で行う。

Originalの一括除外を通常templateから呼ぶ処理に切り出し、既存のpacket回帰に完全4件の保持と、不完全packetに挟まる無関係2件の手数料対応を追加した。Rust構文整形と差分確認は通過し、回帰は候補の一括ビルドで実行する。隔離Devnetは後継鍵登録処理の次の発効待ちへ移り、blue 3221 / DAA 1610まで観測した（second-role-after-empty-panel.log）。

第2世代ROLEがblue 3263 / DAA 1631で発効。後継暦と4台の正規引継ぎ行を照合し、61件のworker費用入力をstagingした。再起動前検査では4台の選択tip、virtual DAA、時計ACK、旧・新設定digest、費用入力の重複とCourt予約への非該当を確認した（four-node-generation-2-handover.json、four-node-generation-2-pre-reload.json）。再起動後の同一状態照合は未実施。

第2世代のworker設定を既存4台へ反映。旧4設定は worker-config-generation1-pre-generation2 に退避してSHA-256を照合し、旧supervisorの正常停止と全listener解放の後、既存バイナリ・同一4 DBで起動した。四台でblue 3263 / DAA 1631の同一チェックポイント、virtual DAA、時計ACK、発効済みROLE行、費用設定4件のdigestを復元後に照合した（evidence/second-reload-verified.json）。時計はその位置に保ち、新規Claimの通常投入はOriginal修正を含む候補で検証する。

復元後の隔離4台で第2世代資金準備を開始。通常wallet送金の前に同一選択枝上の財源、所有、既存予約を照合し、送金ごとの意図と受付結果を保存する。miner・worker・supplier・sponsor・providerの準備とStudio 3件分の設定までを順次実行中（evidence/generation2-funding-and-fee-staging.log）。Claim登録・抽選・Original提出はこの資金準備に含めない。

第2世代のStudio利用者3人（6・7・0）に各50 LMCの通常送金が選択枝へ入り、blue 3266で4台の未使用出力を照合した（mac-devnet-short-court-rolling-three-generation2-miner-initial-funds.json）。worker向け送金も進行中。容量・報酬・Claim受付の合格判定には計上しない。

第2世代のworker資金3件もblue 3269で4台の未使用出力を照合した（mac-devnet-short-court-rolling-three-generation2-worker-initial-funds.json）。miner側と合わせて6宛先がすべて異なることを確認。supplier向け送金へ進行中。通常templateで初回選択から漏れたOriginal補助取引を供給する経路の差分作業を分担し、既存の署名・UTXO・期限検査を統合条件とする。

第2世代のEXECスポンサーについて、署名鍵から既存のbond 3所有アドレスを導出し、送金先との一致を送金前に必須にした。PANEL提供者の費用アドレスが既存の参加者アドレスと異なることも既存CLIで確認。隔離driverの構文検査は通過。資料提供者向け送金はblue 3273まで進行中（generation2-funding-and-fee-staging.log）。

資料提供者3席への資金6出力（各50 LMC）がblue 3275で4台一致。EXECスポンサーへの送金を続行中。次のStudio費用分割driverは署名済み意図を送信前にfsyncし、再実行で既存の結果を上書きせず、その出力と4台で観測した元チェックポイントを再照合するよう修正した。構文確認済み。分割実行は進行中の資金準備に続く。

EXECスポンサーの50 LMC出力をblue 3276、PANEL提供者の50 LMC出力をblue 3277で4台照合した。設定ファイルのoutpoint・額・scriptが実出力と一致することを確認し、続けてStudio miner用の費用分割へ進んだ（generation2-funding-and-fee-staging.log）。

Studio miner側の費用分割がblue 3280までに完了し、3利用者各12件、合計36件の通常UTXOを隔離4台で照合した。worker側も最初の12件をblue 3281で照合し、残りの分割と設定生成を続行中（generation2-funding-and-fee-staging.log）。

第2世代の費用分割をblue 3283で完了。minerとworkerが各36件、計72件の通常出力を4台で照合し、そのうち54件をStudio 3人の各工程に重複なく割り当てた。Studio個別設定とG14・Final・受賞workerの設定を生成。第2世代のPANEL監視driverは発効済み後継暦と認証済み既存provider鍵を参照するよう修正した。Studio統合driver全体とOriginal修正候補での実動は別途検証する。

第2世代のStudio起動・役割workerを後継暦と生成済み3人分のslot設定に接続。各Studioの独立outboxから本人の既存署名鍵を参照し、別利用者の領域、Node DB、PANEL提供者の鍵へのアクセスを隔離する。macOS sandboxで3アカウントの許可・拒否と提供者側から利用者鍵を読めないことを実測した。対象日程のEXEC close blue 3642も照合済み。候補バイナリでの採掘は未実行。

第2世代EXEC/PANELの前提となるVSS私的交換を各holder 16件ずつ確認した。既存の正規workerを使い、署名済みの窓内でPANEL・EXEC Readyを4台で照合し、PREPAREDを観測した位置で停止するdriverを起動した。登録認可やOriginal提出は行わない。実行ログは generation2-vss-until-prepared.log。

Original packetの通常mempool供給を統合。初回選択で補助取引が揃わない場合、役割別の有界索引から候補を取得し、同一選択親・UTXO・証明書・既存規則で完全4件を認証した場合だけ通常templateへ供給する。予約済み資料応答、正規native turn、先に選ばれた別primaryの優先を維持する。差分・逆適用確認済み。型検査、初回選択漏れを再現する回帰と実際の4台PANEL intakeは一括検証で行う（original-candidate-supply-preflight/INTEGRATION.md）。

第2世代PANELのReady 16件の本文をblue 3429 / DAA 1714までに隔離4台で照合した。署名済みPANEL closeはblue 3690のまま。EXEC Readyと合同PREPAREDに向け進行中（evidence/mac-devnet-short-court-rolling-three-generation2-PANEL-ready.json）。

第2世代のEXEC Ready 16件をblue 3581までに4台で照合し、blue 3605 / DAA 1802の合同PREPAREDとその親状態を確認した。driverは予定どおり停止し、署名済みEXEC close blue 3642まで37ブロックの位置を保持する（joint-ready-8d87e0bfd7923abcb1f1d4e0ed09e65bcb597f4d06dad448ab586dc2fad1bc2fde1ddf69341a85261aa29a990171f1af97c72e8bb7ceb23531dfdb1e59b722b8.json）。Original候補供給の統合後6ファイルをRust構文解析し、差分・逆適用の確認は通過。型検査とClaim実動は一括検証に残る。

PREPAREDの固定tip blue 3605で、第2世代Studio 3人の費用入力54件すべてが4台の選択枝上で未使用かつCourt保持用予約外であることを再照合した。期限別マーカーに3件分の事前検査余地があることも確認した。実際の予約受付は未実施（evidence/generation2-prepared-funding-court-precheck.json）。並行で、G05は残額・pruned復元と通常UTXO接続、G12/G13は認証結果の通常保存・再起動復元を担当分けした。

Studio統合driverのOriginal判定を強化した。各勝者の4取引包含後、同じ選択ハッシュとEXEC closeを指定して4台すべての通常PANEL intake RPCを照合する。選択本文と正規受付が食い違った場合は期待slotと4台の受付行を保存し、G14・Finalへ進まない。blue 2972と同種の本文のみ包含を合格に計上しない。driver構文確認済み。候補での実行は残る。

第2世代の4台照合済みPREPAREDと発効暦を照合。RFC-0006の3辺安定化と公開・認証・包含の構造下界を適用すると、EXEC close blue 3642に対して最速Originalは3650、最終候補は3689（PANEL close 3690の直前）。EXEC証明書のDAA受付窓は[1823, 1844)、PANEL releaseは1849。blue 3650–3689は構造上の範囲であり、実際に証明書を認証できた選択tipから残余窓と実推論・搬送を確認する（generation2-prepared-signed-window-review.json）。

Studio試験はEXEC証明書の包含と後続headerを観測した直後に、同一選択tipを固定して4台の通常template候補blueを取得する。元PANEL close未満の残余blue位置を記録し、4台不一致または枠消滅なら証跡を残して停止する。第2世代driver構文確認済み。証明書公開・実推論・受賞の実動は未実施。

一括候補への切替前の実機比較基準を保存。既存4ノードでblue 3605 / DAA 1802の選択tip・PALW/UTXO commitment・virtual DAA・genesis/parameter/scheduleを再取得し、可変時計ACKとheartbeat permitを照合。稼働済みノード・CLI・Studioバイナリおよびworker設定4件のSHA-256を記録した（evidence/generation2-candidate-handoff-baseline.json）。候補バイナリでの同一4 DB復元は未実施。

G05の旧隔離受賞2件の保存証跡を確認した。どちらも原資は320,084,650,080 sompi、sourcePolicyはoriginal-v1。v5 Court契約と原資発行時のv1/v2規則は独立しており、旧原資にv2の期限後burnを適用できない。選択OriginalのEXEC closeとslotを再照合する修正版は git apply --check を通過した。通常候補への接続、残余額の保全、およびpruned復元の一体検証は残る（g05-v5-issued-source-settlement.patch）。

G05の現行実装で、manifest候補は厳格なPALW準備からUTXO commitmentを検査し、非manifest候補では先にUTXO commitmentを検査してからPALW準備を行うことを参照元で確認した。通常精算の接続は、元契約に基づく対象選択とpruned復元をそろえ、両方の候補が確定前に同じ精算差分を反映する必要がある。Studio検証では自然当選が0件の場合もPANEL受付を4台照合し、空結果を同じtipの証跡に保存するよう修正した。Python構文確認済み。

第2世代Studioの役割workerは起動前に、発効済みassignmentと利用者別slot、およびG14・Final・受賞の各設定が一致することを確認する。隔離driverの読み取り専用modeで利用者6・7・0のslot 0・1・2に対し各5設定、計15設定を照合した。署名・送信・worker起動は伴わない。

Original候補索引の追加・削除が通常mempoolの共通入口を経由することを確認した。既存の有界候補回帰に、資料提供者の取引を削除すると候補供給を保留し、同じ取引を通常再投入すると候補索引へ1件だけ復帰する確認を追加。Rust構文と差分確認済み。reorgでの再送を含む実動と回帰の実行は一括ビルドに残す。

G11第2世代の登録前復旧を既存Studioバイナリで実行。接続成功200、RPC切断502、別の隔離peerへ切替200、誤ったcheckpoint DAAを502で拒否、元peer復帰200。成功時のgenesis・状態rootを4ノードで照合し、元設定と空outboxを確認した。Node DBと他walletを読み取り不可にした状態で実施（evidence/mac-devnet-short-court-rolling-three-generation2-studio-before-claim-failover.json）。受賞後の照合先も世代別証跡へ修正済み。受賞後の実行は未実施。

第2世代G11の登録前RPC切断・再起動・別peer切替・誤DAA拒否・元peer復帰を利用者6・7・0の全員で照合。各人の成功応答3件、計9件すべてのcheckpointがblue 3605で一致。既存バイナリでの読み取り復旧で、受賞後の復旧は未検証（evidenceの世代別studio-before-claim-failover証跡3件）。

G09の旧T12発効境界で、保存済みprofile評価5件を照合した。旧配備profileはDAA 24617までPostFinalなし、24618・24619で有効。同じgenesisの別配布profileはDAA 24618で無効、parameter/schedule IDも両方異なる。このため復元の比較基準はgenesisだけで固定せず当時の両IDとDAAを伴う。元JSON 5件のSHA-256を g09-archived-activation-profile-comparison.json に記録した。設定評価の照合であり、DAA 24339以降のDAG再生と資産保全は未検証。

G10のnative Linux検証手順に、指定commitと作業ツリー一致の検査、およびCargo.lock・release manifest・SHA256SUMS・照合スクリプトのdigest採取を追加した。bash構文とrelease smokeのselftestは通過。保存x86_64ノード・CLIは静的PIE ELFであることを再確認。現MacはDarwin arm64で、ローカルColimaもaarch64のため、最終候補のnative x86_64実行は未検証。

G12/G13のGC2認証受領記録を状態fold・可逆journal・snapshot復元に統合した。認証済みの入力を同一選択親のGC2 Original/G14と照合し、WorkKeyとAttemptContextKeyを対で保存する。片側欠落の拒否、別署名集合での重複防止、undo/replayの回帰を含む。通常producer側の正式入力は未接続で、選択carrierに依存しない認証伝播とfork-choiceへの接続も残る。適用・逆適用・差分検査は通過、Cargo未実行（gc2-selected-receipt-preflight/INTEGRATION.md）。

GC2状態入力の通常受付・同期・テストで、新フィールドを明示する初期化と既定値を使う入口を静的に照合した。snapshot回帰を拡充し、WorkKey行だけの欠落、AttemptContextKey行だけの欠落、AttemptContextKeyが別WorkKeyを指すケースを個別に拒否することを検査する。Rust構文と差分確認済み。回帰実行と通常producer経路の入力は未検証。

G05の元契約付き精算処理を現worktreeに統合。選択済OriginalのEXEC close・slotと原資属性を照合し、v1原資へのv2期限後burnを除外する。全原資を精算できる場合のPALW行、実UTXO差分、MuHashを候補内で対にする処理と、元役務plan・quote・数量を復元時に照合する処理を追加した。適用・逆適用・差分の検査は通過。通常processorからの呼出し、部分残額とpruned同期の接続、型検査・実受賞精算は残る。

G05の原資debit回帰を拡充。元DAA、額、coinbase属性がそれぞれ食い違う候補について、拒否後にUTXO差分とMuHashの両方が変わらないことを検査する。正常な一回減額・二重減額拒否・逆差分は同じfixtureで照合する。Rust構文検査を通過し、回帰実行・候補本体への接続は残る。

G05通常候補の次の統合差分は、元受賞契約のeconomic_depthと決定論的なG14 ordinal順を使用し、親と候補で同じアンカー、選択枝、同一候補のCourt処理後の適格性を再確認する。診断用の全走査を候補ごとの合意処理には流用しない。既存ページからの有界選定と、両commitment確定前の呼び出し差分を並行実装に回した。未採択の仕事上限と刊行済み原資の処分規則は別に扱う。

一括ビルド前に、既存のPython検証driver 4 suiteを同じ現行checkoutで通し、32件合格・終了0。対象は隔離4台起動と独立worker grant、実debitと回収の証跡検査、可変時計の4台ACKと停止、GC2隔離genesisの独立pin・境界（t12-integrated-drill-regressions.log）。ローカルfixtureであり、Rust統合候補や4台での新規受賞の判定に数えない。

GC2 Originalの保持・snapshot復元で、記録されたTicketが元WorkContextのtargetを満たすかを既存work_weightで再確認するよう修正した。旧Original/G14 rowへの照合だけではこの条件を確認できなかった。保持とsnapshotの不適格Ticket回帰を追加し、Rust構文・差分確認済み。通常受付での認証済み計算入力の供給と型検査は残る。

G08の第2世代VSS区間を保存時計ログから再計測。設定100倍に対しblue 3284–3605は実効73.66倍・63.02 blue/分、PANEL Ready区間68.38倍、EXEC Ready区間60.09倍。時計停止と搬送待ちを含むモード時計の計測で、100倍目標は未達（evidence/g08-generation2-vss-speed.json）。

G05の固定Claimについて、元契約の必要深度まで選択親のG14 ordinalを有界に読み、同一候補のCourt後にまだ適格なアンカーだけを実原資精算へ渡す処理を統合した。読取枠を使い切った状態と、検索を終えても適格件数が不足する状態を区別する。適用・逆適用・差分確認は通過。全ノード共通の成熟Claim選定・読取枠、processor接続と実動は残る。

G05の固定Claim精算入口は、呼出し元のslot指名を廃し、選択親の元EXEC closeに紐づく認証済みPANEL intakeから一意のslotを復元する。既存のPANEL最大件数を超える状態と同一Claimの重複slotを拒否し、精算本体で元登録・consent・Original・原資を親と候補の両方から再照合する。Rust構文・差分検査済み。候補を選ぶ通常processorと実動は残る。

G05のslot復元に、対象Claimが1件、対象なし、異なるslotへの重複、PANEL容量超過の回帰を追加した。通常候補で使う同じ終端判定を試験する。Rust構文・差分確認済み。回帰の実行は一括ビルドに残る。


## T12 Remote引継ぎ再開（2026-12-07）

Desktop Commander Remoteから現worktree HEAD `88501446af6a73820979581c89bbf532aecb8577` を確認。既存差分・未追跡ソース、同一4 DBと第2世代の鍵・署名journal・資料を継承する。通常採掘/Studio、Court/経済、GC2を同一worktreeの非重複範囲で分担し、主担当が共有pipeline・統合・ノード運転・一括検証を管理する。新しいNode checkout/Devnetは作らない。PLANSの既存明示許可（G01開始記録）とT12_CODEX_HANDOFF.mdの既許可範囲を使用する。

開始時の読取RPCで既存4台のblue 3605/DAA 1802、selected tip、PALW/UTXO commitment、genesis/parameter/schedule ID、virtual DAAと時計ACKが保存基準に一致。実空き25.92 GiB。証跡は `../mac-devnet-short-court-rolling-three/evidence/t12-remote-resume-baseline-20261207T123427Z.json`、内容digest目録は `../t12-candidate-88501446/logs/t12-remote-resume-source-20261207T123729Z.json`。旧binaryでの現況確認であり、今回の候補の合格証跡には数えない。

公開接続・配備・資金支出・fence発効・REVIEW_HOLD解除は引継ぎの対象外。未規定の合意条件は採択済みと扱わず、当該工程の必要判断を具体化して独立工程を継続する。

Remote再開の独立修正。Originalのproducer/supplier各最大8候補を総当たりすると、正規組が存在しても曖昧性検査を含む32回予算を使い切って保留する。template_packet.rsで元registration/slot/beneficiaryに対する既存producer署名検査を先に行い、共有32回予算内で候補を絞るよう修正。旧非ticket契約、4取引の完全認証、supplier資金、UTXO、曖昧組拒否と通常優先を維持した。8slotの実署名・改竄・予算不足回帰を追加。GC2 anchor.rsでは、申告WorkContextとopeningの自己整合だけでなく、検証済み直接子のcommitmentと申告rootを一致させる検査・回帰を追加した。

G05調査中のIssuedFunding.source_daaと実UTXO.block_daa_scoreの等号追加案は撤回した。前者は原資の選択親、後者はcoinbaseを取り込む候補の時計であり、等号を要求すると正規決済を拒否する。追加コード・テストは担当の変更分だけを戻し、従来実装を保持した。

utilsの既存build-scriptを実checkoutで実行し、期待full commit 88501446af6a73820979581c89bbf532aecb8577の出力を確認。初回統合cargo checkはgc2_certification::foldへctx参照を渡す既存型不一致1件で終了101。palw_state_v2.rsで値*ctxを渡すよう修正後、同一Node/CLI対象のr2は110.46秒・終了0、ソース変動なし。通常EVMと隔離clockを維持した。証跡は ../t12-candidate-88501446/logs/t12-remote-integrated-check-20261207T125004Z.* と t12-remote-integrated-check-r2-20261207T125323Z.*。r2のソース目録digestは074d0f5163cb727dd738fd748b62444f56ae9472aaf475a9136770288dd03189。これは既存dirty差分を含む開発候補であり、clean releaseや全ゲート合格ではない。

続いてconsensus-core/private-integration-configとminingのlib回帰binaryを一括作成中。既存のtest cacheとディスク下限に合わせCARGO_PROFILE_DEV_DEBUG=0、CARGO_PROFILE_TEST_DEBUG=0を明示し、Cargo.tomlの最適化と安全検査は維持。実空き12 GiBを監視し、同targetのCargoは直列。未規定のGC2/header/acceptance/認証入力、G05成熟探索・残額・失権・receiptと必要外部入力はT12_PENDING_PROTOCOL_DECISIONS.mdに整理。Courtの既定8段階順そのものを未定義とは扱わない。

### Remote再開中の追加判断（2026-12-07）

ユーザーから、未定義だったGC2隔離header・履歴順・認証形式とG05成熟報酬の循環選定・探索継続・残額保全をRFCへ具体化して実装を進める許可を受領した。旧v1へのburn不遡及、公開T12接続・配備・fence発効の別承認を維持する。反証時に失権させる報酬legの内訳はこの許可に含めず、具体案を提示してから扱う。仕様値・互換性・資源上限を正本へ明記した後、その実装と検証を同一候補へ統合する。

G09/G10についてユーザーが不足入力を確認。保存旧T12 DBはhost95・IBMともDAA 24338までで、24339以降から旧発効24618を越える再生可能なDB/DAGの所在は未確認。隔離native Linux x86_64環境も未確認で、Macと既存Linux VMはARM64。過去Rosetta実行はnative合格に数えない。この2項目は最終合格の未達として残し、入手待ちの間もG02〜G05・G11〜G13と現環境の検証を継続する。公開側へ取りに行く許可として解釈しない。

2026-12-07のMac Studio容量整理。Cargo/rustcが動作していないことと対象に開いたファイルがないことを確認し、12月6日の再生成可能なdebug incremental中間物2件（kaspa_consensus_core-0db3gunx036kx、kaspa_consensus-1mhnnytm81pco）だけを削除。割当計2,686,128 KiB、実空き17,739,620 → 19,660,712 KiB（約1.83 GiB回復）。現行バイナリ、最近のビルド中間物、DB、鍵、journal、Court予約、モデル、証跡を保全した。

Remote初回固定ソースのcore/miningテストbinary作成は897.6秒・終了0、ディスク下限停止なし、ビルド中ソース変動なし。直後の対象回帰は100件合格・失敗0。Original packet 2、GC2 39、moe3_award 16、bounded award/Court再検査1、Court受付12、共有service容量19、stage容量10、通常mempool Original供給1。証跡 ../t12-candidate-88501446/logs/t12-remote-integrated-core-mining-tests-20261207T125615Z.* と t12-remote-regressions-20261207T131345Z.json。初回実行スクリプトは存在しないservice_vector filterで70件通過後に停止したため、実binaryの一覧から正しいfilterを確認して再実行した。これは製品テスト失敗とは分ける。現段階の単体回帰であり、新worker、header v3、通常4nodeの新規受賞、G01〜G13全達成は未検証。

初回回帰の確定後にソース凍結を解除。provider常駐化の4file差分を主担当が全体レビューし、各preimage SHA一致・git apply --check後に統合。既存ServePaidPanelArchivesへ有限local fee authorityを追加し、既存prepare/fund/submitを直接呼び出す。元PANEL windowと署名bytes/outboxを保持し、選択PANEL receiptと全署名付き本文の双方で完了を判定する。合意規則や期限は変更しない。patch SHA256 6efc3d6115727e6f9b048a6e045e69718227f0cd845d541b46f38850f8a1292e、../t12-candidate-88501446/remote-handoff-mining-preflight/provider-follow-patch/applied.json。新差分は次の一括型検査・回帰対象。

### T12 remote continuation — 統合中の追加差分（2026-12-07、未ビルド）

- ユーザーの追加回答「不足仕様を具体化して実装を進める」に基づき、GC2 header v3、実効順序、独立した隔離profile、新しい署名済み登録wrapperと、G05の有界成熟探索・残額保存をRFCへ具体化している。公開T12への接続・配備・fence発効・REVIEW_HOLD解除は行っていない。反証時の新たな報酬没収legも未採択のまま。
- 旧MSKPDV07 paid genesis、旧parameter/identity/schedule、既存4 DBを維持する。独立MSKGC201 manifestを絶対pathとSHA256で有界読込する入口を追加。Paramsへのinstallation後にも原network/genesis/identity/scheduleを再検証する。GC2のactivation_daaと成熟sweepのfrom_daaは別値。新manifestを現4ノードへ配備・発効した事実はまだない。
- Header v0/v1/v2の旧wire/hashを保ち、v3のみ固定192B拡張を追加。rootはHeaderProcessorでprofile・版・shape・hash・raw parent内SecurityParentを検査する入口を追加。EVMの発効条件はheader v3の版番号から独立させた。SecurityParentを実ledger親・選択へ接続する作業は引き続き未完了であり、これらの入口だけでG13合格とはしない。
- P2P VersionMessage tag17、IBD候補summary tag5に独立profile IDを追加。旧public presetのfieldは空。接続とIBD候補選定で厳密照合する。RPC fence-scheduleのisolated-gc2-profile-v1 viewを追加し、paid Devnet CLI/workerも照合する。既存header wire番号は変更していない。
- DB互換gateは8/9から10へのmetadata-only更新を用意し、旧rowの書換えを行わない。historical header measure、元EXEC証跡の独立Borsh decoder、mixed v2/v3 rowのcold read回帰を追加。現4 DBに対するupgrade実行は未実施。
- resident EXEC workerとprovider close followerの差分を統合。EXECは予約済みmanifest、署名済みpacketの同一bytes再送、receiptと本文の別検査、実接続状態によるreconnectを用意。署名intent後・packet保存前の不完了は保護停止であり、全工程の自動復旧合格はまだ示していない。
- G05の非manifest検証をcommitmentsとその他のcontext rulesに分離。新maturity cut以後のみ、rules→PALW/Court/maturity→UTXO/acceptedID commitment→state/diff commitの順にする。旧cut以前は従来順。成熟sweep本体とtemplate projectionはまだ接続作業中で、この時点では原子決済の実行試験未完了。
- root追加22 Rustファイルはrustfmtのemit stdout/skip_childrenによる構文解析で0失敗。実ディスク空き18.598 GiBを観測。これは型検査やコンセンサス検証の成功証跡ではない。直前の対象100回帰合格は追加差分前の固定ソースに対するもので、今回差分へ流用しない。
- 差分前後hashとpreimageは候補dirのroot-gc2-config、root-gc2-entrypoints、root-gc2-network、root-maturity-atomic、root-gc2-registrationに保存。登録wrapper patch SHA256は0cc00948efb49fcf71bb53f58e30c2ba4f835adab6d72bc58a61a869dc3985ee。各担当統合後にソースを固定し、同じ候補で一括build・回帰・4 DB復元を行う。

#### 反証時worker原資処分の追加承認

ユーザーは `T12_REWARD_FORFEITURE_PROPOSAL.md` の具体案に対し「この案を採用して実装を進める」と明示回答した。新規GC2署名登録の明示profile/cutに限り、未成熟・未執行worker購入予算 D=purchase-lp_cash を失権・burnする実装を進める。LP・役務・feeは元契約を保全し、旧登録/Lへ非遡及、既発行POSITION・市場reserveは非巻戻し。既存責任bond回収は別原資、v2期限後処分は残存額のみ。公開T12接続・配備・発効の承認は含まない。上記『没収leg未採択』の記述はこの追加回答以前の状態を記録したもので、本項が現在の承認範囲である。


### Remote統合検証 2026-12-07: GC2 header/runtime と成熟 sweep

- 元HEAD `88501446af6a73820979581c89bbf532aecb8577`、同一worktree。GC2独立profile/入口/通信pin、v3 headerの旧codec維持、DB v10旧row移行、G05の循環cursor・継続探索・原子UTXO差分、通常EXEC候補の完全group選択、常駐worker差分を統合中。公開接続・配備・fence・REVIEW_HOLD解除は実施していない。
- 一括check r1は Params の exhaustive pattern 3件を検出。isolated_gc2を明示的に旧identity計算から除外し、独立profile handshakeへ分離。r2はNode/CLI/consensus/P2Pまで型検査を進めた後、core lib testのUtxoView所有権エラー1件でexit101。テストを `(&base).compose` に修正した。r2全体を合格扱いしない。
- `t12-remote-integrated-gc2-maturity-unit-build-20261207T142913Z` はexit0、857.5秒、sourceDigest `c5000407579fe18fb03da97d10e25312f351be24a199e7dcf9af3589564835f5`、実行中ソース変更なし。共通cache・debug=0・locked/offline、core+mining lib、private-integration-config。resource logの12GiB guard停止なし。
- 同ビルドの回帰は117 PASS / 0 FAIL / 0 ignored。GC2 codec6・header hash6・GC2 core39（全512-bit入力/semantic/prompt/新署名3件含む）・GC2 state8・MOE3 award27・旧3 identity不変3・EXEC packet5・QF1 Court18・Original header reader3・mining pool2。証跡 `../t12-candidate-88501446/logs/t12-remote-gc2-maturity-regressions-20261207T144546Z.json`。実通常4ノードの検証を代替しない。
- この117件の後に full protocol profileのimmutable native row（dealer scopeとは別）10 files、および起動/IBD staged UTXOとPALW同一点照合3 filesを適用した。両変更はこの117件の検証対象外であり、次の統合検査が必要。各preimage/SHA/patchは `gc2-v3-20261207/protocol-profile-stage` と `root-maturity-restore-stage` に保存。
- ユーザーは `T12_REWARD_FORFEITURE_PROPOSAL.md` を明示採用。新規署名GC2、未成熟・未執行のworker購入予算Dだけの処分権を実装中。v5 LPの期限処分には元の成熟条件も必要で、反証＋期限経過だけによる新LP burn権は追加しない。P/F/fee/LPは元用途custodyで保全し、反証後の独立役務支払は別の未検証条件として残す。
- 既存4 processをread-only再照合し、同tip blue3605/DAA1802、元genesis/params/schedule、接続3/1/1/1を確認。`getInfo.isSynced` は4台ともfalseで、verify_fleet.pyのstrict確認は未合格。専用時計はcore::test_clockのwall offset方式でプロセス実時間も進むため、時計permitを止めた長時間の保持でrecent-sink条件を外れる。候補再起動時に同期・state・clock ACKを再照合する。観測証跡 `../mac-devnet-short-court-rolling-three/evidence/remote-fleet-sync-check-20261207.json`。時計・元期限・署名journalは変更していない。
- Cargo容量確保では今回生成したcheck用incremental 469 directoriesと、無使用lock確認済み旧check専用metadata 1 directoryのみを整理した。Node DB、鍵、モデル、署名journal、codegen cache、既存バイナリには触れていない。`check-cache-reclamation-20261207.json` / `inactive-check-cache-reclamation-20261207.json` に範囲と空き容量を記録。
- G09の24339〜24618越え履歴とG10のnative Linux x86_64はユーザー回答どおり未入手。G05通常template、GC2実SecurityParent/fork選択・gossip・worker/Original/G14、D実処分、同候補4DB再起動/障害/負荷は継続中。ゲート完了とは判定しない。


### Remote統合継続 2026-12-07: 承認済み D 失権と通常候補の接続

- 新GC2 Originalの不変source行・native G14認証入口19 files、checked custody RPC 3 files、D-only forfeitureと実残額view 10 files、観測済みGC2証明の到着時刻から独立した検証3 filesを、各preimage/patch SHA照合後に統合した。D処分は新署名登録が元profile/cutを明示採用し、未成熟・未執行で、認証済み初回Court反証がある場合だけ。元LP/P/F/feeを残し、既存bondの回収と区別する。RPCは実receiptと残額を返し、時刻経過から支払済みを推測しない。
- 履歴から観測したGC2証明は保存assignment・元window・役割・予約・quorum署名を検証する。受信時DAAを署名時刻として扱わない。新規署名と選択枝への経済適用は実DAAで元windowを検査し続ける。過去署名時刻の暗号学的証明を得たとは主張しない。
- `t12-remote-integrated-forfeiture-core-check-20261207T151126Z` は85.5秒・exit101、sourceDigest `6b1a3ce2136eb6cb4ac02814395f2d00db0060c36f1fdaa09914cee5202f900c`、ソース変更・12GiB guard停止なし。NativeHeapPalwTransitionExtrasV1への新gc2_protocol_profile追加に対し、生成済みexhaustive visitorが未追随だった3件を検出。合格扱いしない。
- canonical native generatorの手書きKernelRoute codec guardを実コードと照合し、ownerが既に実装しているNativeHeap/wireの登録と公開ServiceVector再exportを生成元へ追加した。GC2のprocess-local検証capabilityに輸送codecを生成せず、BMR1 duty-pointerの既存scan分岐を維持。再生成はexit0・unresolved 0、証跡 `../t12-candidate-88501446/root-native-refresh-20261207`。型検査は再実行が必要。
- 通常Originalの登録root/countだけから実入力を復元できないため、新隔離profile向けMSKGC2O2 annexに有界な実token列を含め、元root/count・署名・full 512-bit派生入力をnodeで独立検証する差分を作業中。旧O1は読取互換のみ、新profileの最初の受付の代用にしない。4取引構成を保ち、実wire bytesとstockを費用へ反映する。
- full template projection、GC2 sidecar/ledger tipと通常worker、署名段階journalの復旧を担当別に作成中。rootが同一worktreeへ統合し、ソース固定後に同一候補で再ビルド・検証する。以前の117件PASSはc5000407候補に限定し、本項の追加差分へ流用しない。既存4 DB・鍵・journal・元時計/期限を保持し、公開T12接続・配備・fence発効を行っていない。


### Remote統合継続: O2・候補再計算・署名段階journal（2026-12-07 UTC）

- `forfeiture-native-owner-check-r2-20261207T154428Z` はexit101、85.52秒、sourceDigest `ee9f6d8c2144cc804ea5c6bd57e9daefa3547d49f360d423b5ce6e91eb4d1d28`。ソース変更・disk guard停止なし。既存owner実装と生成コードがGateCRound/ReservedStage NativeHeap、PeriodicCourtStages wireの3型で重複した。実ownerを読んだ上で生成元の明示登録を修正し、再生成はexit0・unresolved 0。型検査の成功とは区別する。
- full template projection 15filesを既存のroot RPC/復元修正と局所mergeし、Block importを保持（SHA `0de713fe1ab2e3a234cce670ecd5e36de31a14c74f259709c160c1344a25f0a7`）。GC2のみ有効な候補もfull fold対象とするguard4files（08abcfc9…）を適用。実候補の署名・PALW/Court/成熟・UTXO/MuHash・EVMをdisposable contextで再計算し、DBへ公開しない。独立reviewで、root再計算後の抽選負けが投影済template/budgetを失い旧bucket0を反復する不具合を発見。未署名候補と残予算を次pollに保持する修正は担当が作成中、現時点で採掘継続合格とはしない。
- GC2 sidecar foundation 8filesを適用（root merge SHA `20fd5ffa18f640e6a48813241d051009b418afbf6f1b6d3ff2436b6d8de3aafd`）。旧VirtualStateのwireを維持し、別prefixへ厳密な実行親と実acceptance linkを保持、DB commit後だけLKGを公開する基盤。通常fork選択/caller接続、旧Rule-E包絡rootの照合、追加allocation予約とLKG障害回帰は後続差分であり、基盤だけでG13完了としない。
- O2/runtime/producer proposal/Massの10files（b54bb18e…）、EXECの元登録runtime照合1file（31520877…）、sourceのO2必須2files（38f316cd…）を適用。元登録のtoken root/countから実token列を検査し、新profileの最初の受付はO2必須。public ProposedInputは認証済み入力へ変換できず、Node通常受付が独立再計算する。worker/RPC/native入力owner接続は担当が作成中。
- G06署名stage journal 6filesを適用（main50c123d4…/shared8ef2c891…）。完成済結果のみ再使用、intentだけの不明状態は再署名せず保護停止。元親/clock/profile/fee/signer/draftを固定し、exec-readyから最終packetへ同bytesをnoclobber保存。旧完成packetは既存検証で再送、旧attempt-onlyや不完全provider bindingをfresh署名へ昇格させない。14件のfault回帰は追加済み、まだ実行していない。
- `gc2-o2-projection-journal-integrated-check-20261207T155012Z` でNode/CLI/core/mining testsの一括型検査を開始。sourceDigest `c9e5b7bbc1f29810bcf3e91b1b72cfe7a2d870ebcefbd54222e3f6d097dc8ed3`、locked/offline・通常EVMと隔離clock・paid-devnet、同Cargo cache。結果は後続記録へ追記する。


### Remote T12 integration checkpoint — 2026-12-08 JST / 2026-12-07 16:32 UTC

The user's D-only forfeiture approval is implemented in the candidate; public connection/deployment/fence remain separately held. The existing four-node databases and processes have not been restarted or reset.

The full check at source 414f9a441b3ee2ea81df9fae685176872617b0778a179a6bb89942196947d4fd failed (exit 101, 96 s): missing qualified Block in producer projection and a Vec/slice argument. Both were corrected with a 2-line patch (dcec1702). The following integration included the bounded Original context warmup, semantic SecurityParent readers/strict restore gates, retained Original profile, arrival-independent observed credit owner, and corrected producer projection retry state.

Check r3 at source cd3f02a22f3c4ee9e2254718fab0945391bbb98d30a3acee8ad2e4867ef4783a failed (exit 101, 120.57 s) on G06 journal plan params/schedule types: these are the existing 32-byte Hash, not Hash64. Source stayed unchanged and disk guard did not fire (14,798,352,384 bytes free). Node/core checks progressed through compilation; this does not constitute test or live execution evidence. Journal hash types were fixed (3cd694f8), preserving profile/genesis/chain Hash64 identities.

Applied normal worker GC2 registration/full64 execution/O2 signing (b8025574) and native read-only signed Original4 preflight (2cc16da4). ProposedInput remains producer-only; actual input authority is independently reconstructed by the native owner. Legacy signed registrations retain their original semantics. Latest check r4 is running; no new regression result is claimed.

Root carrier-independent certificate archive/anti-entropy relay is a candidate only under ../t12-candidate-88501446/root-gc2-certificate-gossip. It requires the actual historical assignment resolver and virtual reselect writer. The reviewer found request/server pacing could permanently lose certificate requests at a fixed network phase; the candidate now paces from received responses as well. No raw archive row is credit authority.

Still open: normal GC2 ledger writer/bootstrap audit, native frozen assignment reconstruction, full64 Final/settled uniqueness, Court split filing typed replay, all new test execution, same-candidate binaries/Studio/four-DB restart/live load/reorg/pruned verification. G09 history beyond DAA 24338 and G10 native Linux x86_64 remain externally unavailable. Earlier 117 PASS belongs only to source c5000407, not the current candidate.


## T12 remote integration checkpoint — 2026-12-07 17:05 UTC

- Same Node worktree HEAD 88501446 and same four existing DBs are preserved. No public connection, deployment, fence activation, REVIEW_HOLD release, node restart or private clock advance in this checkpoint.
- Applied root Final/consumed full-width owner, normal accepted-link writer, bounded GC2 certificate archive/P2P wire, checked public semantic readers, Court replay/native Resource propagation, remote replay ownership, Studio profile/display forwarding, private MOE2 full-width consumption. These are implementation changes, not live-gate passes.
- Court/worker/Node Studio receipt batch: 99c349abd568a8e7b7686df9137545dae907ce312e0e108cbc58ef61ba6538c9 (18 files). Studio source batch: c865452e6e8042db4325aff595cc52d59fce12dbc54d1136af70f3b95b974eb2 (4 existing dirty files preserved). Canonical native wire generator completed with 1506 explicit types, 0 opaque/unresolved; 59 outputs normalized.
- GC2 confirmation frontier/dealer scope: 7bcae7f3b67c9bde84bcba0d04cdaa8071f2db1a5d5d5758aad93fee837e87c6 / 3f9bd2f7d6b436cbc4f0574497e93956a5524ae51ed4fe58ff917ea9384f8a2d. Positive anchors and later work both required; zero-credit blocks add neither depth nor work. Publication writer/startup bootstrap remain under implementation.
- r4/r5/r6/r7 locked/offline checks returned 101 on concrete integration type errors; none changed source mid-run or hit the 12 GiB guard. r6 source 2b4a8a9211e20635e0c1035e167e3ec5c017d16b90d131f0b0c8e4f2562a9db9 failed on seven borrowed-array call sites; fixed in 05539868c3ebea2b238614e47802c3d267e07ec788c74b22828f136449dcae68. r7 source 51001fc6a949ef13a2c3f8e048b4523ae9a8f4b4fd7f98d71cdb098545794a60 failed on HistoryInputTokens growth and static error-string lifetimes; fixed in fb04afb36cc43099a741a19283ad435e2f9a2d20a4ea7da4fb5e9ea559fc0a3c with an allocation-owning numerical-prefix method.
- Private MOE2 consumption/restore batch b5feced16c63d78784439c5c270e2172bfa0bc39d6db8ab36e9ff9cfa6947fad (6 files) keeps old codecs/maps, writes full64 consumption in the same native journal, rejects orphan/dual/foreign ownership on restore. Partial legacy direct mutation APIs refuse GC2.
- r8 check started from source 4e0832db02fc10ca764f6aa6bb7d229933602d7c10f965b0a12cc9cfdb2f48a8; log t12-remote-gc2-court-worker-consumption-check-r8-20261207T170500Z. Result pending at this entry. The prior 117 executed regression passes remain evidence only for old source c5000407; current tests have not been executed.
- Found and are fixing a first-GateC finality cycle: requiring a credited confirmed frontier before releasing the first credit seed cannot start. Within the user's approval to concretize GC2 authentication, new prospective full-profile funding consent explicitly authorizes a dedicated 3-of-4 FreezeConsent with one-shot durable signing per (profile,round). It fixes one assignment and does not certify branch finality or economic maturity. No old short-freeze authority or raw-blue finality fallback. Exact new native receipts and ordinary VSS/Ready/qualification/release worker connections are still pending; current exchange-only worker is insufficient.
- Additional open work: typed inner TIR inventory failures, real reserved service-fee consumption/terminal accounting, archive strict resolver/reselect, atomic virtual writer and startup audit, pruned IBD transport, unified release build/Studio build and same-four-DB real normal runs. G09 missing post-24338 canonical history and G10 missing native Linux x86_64 remain final blockers supplied by the user. Public operations continue to require separate approval.

### T12 remote integration checkpoint — 2026-12-07 17:32 UTC
- Root remains the only writer to the shared Node/Studio worktrees. Existing four DBs, processes, journals, private keys, model assets, and public fence remain untouched.
- r8 source 4e0832db02fc10ca764f6aa6bb7d229933602d7c10f965b0a12cc9cfdb2f48a8 failed on two CLI SourceBody moves; exact borrowed clones fixed by 4d901320b09a6d2720f1182564d397cbf845eef095e4f24db9cc9719fcd8abb7.
- r9 source cb47ef85843c771c33406c342062fcf4b9988a14c1b3c2b8246e0e33cfc86285 failed on four P2P test fixture array/slice mismatches; fixed by e6d86930d74990d0cd4d103f6f824a4a8eff985e64599252d431b90e19f97e70.
- Applied Native accepted-history VSS reader 624ad321f3faedf2b6ae3ab340dd9a3ec63ca608d5190cd2f112ba9542cdce38; prospective FreezeConsent and GC2DEAL2 authorization 5d51a5721bdc5c319b81d92b26072da218994b4ec13755c7f53e046e024d2f03; full profile getter a5b8759d0848412cb8dcd41514df64b55b2f3ef964430c850e081f6f797ca125.
- Applied typed inner Court inventory failures (8-file merged 8ea4a5026bd6f66a66c1b0599282a78417f2d23ac6be06c044e2ad6dc23d3336) and normal worker consumer 063d987f4f9a6558602473532608fea7f158e2d8be434bd1173da242f6bccaea. Local capacity remains Resource/WouldBlock; it cannot create a refutation.
- Applied full-profile private custody/cross-check routes 44f4f53427d3745ba6295d1abc1255a5f3e1bcd25dbf530d986f8d6c18248313; old custody binding is not reset/reseeded.
- Canonical Native generator after owner registry update: 1506 explicit types, 0 opaque/unresolved; 1449 public/31 private/79 tail adapters; rustfmt 1.93.0, 59 normalized files. Owner update/retained funding decode f2d82f03f67f10ca69187e566def5f8238df3705367e1df8e6ffc3ef0550a822.
- r10 source 96801349515d06a9230120f80b8a1eda906e2506df9ef91f6d82536c0d2a2739 failed after 60.46 s on one funding preflight Vec/read mismatch. Fixed by 5eaace887e350b218fbf112b7b8e8cb0501e9b4290e03480d244f085a842b970; malformed preflight keeps its original InvalidData classification. No source mutation/disk guard stop during r8/r9/r10.
- Root NativeRetained contract/slot context and two signing-provider interface declarations applied as 992a9530e81974a1a038ecad5a693031ea6003ab93e9208b9108a9c8dd5945b1. The interface defaults remain Unsupported until native actual-body verification is connected; no interim binary is run.
- Confirmed actual-lane distinction: funding records retain their accepting block and use that block's acceptance data to locate the source transaction. New PREP/CLOSE/CONSENT/CERT use the existing own-candidate Native lane, with ordinary UTXO validation/paid inputs and marker exclusivity. Receipt poststate point equals the actual certificate block. They must not treat accepting-block body as funding source.
- Remaining integration: new PLAN2 sponsor authority and original fee consumption/conditional future capacity, native public phase/close/consent/release writer, explicit Panel enrollment and reserved selection, global observed-certificate resolver/reselection and atomic confirmed-head sidecar, normal polling, end-to-end build/tests, existing DB restoration/2→3 participation/load/pruned and reorg verification.
- Current source has not passed the broad typecheck or executed the newly added tests. The earlier 117 passing tests belong only to c5000407 source; they are not current-candidate proof. G09 canonical DAA24339→24618+ history and G10 native Linux x86_64 remain external final-gate inputs.

### r11対象回帰の確定と修正後候補 — 2026-12-08 JST

- 再開時HEADは `88501446af6a73820979581c89bbf532aecb8577`、既存dirty差分を維持。r11のcheck/build結果はexit0、同じ入力目録digest `51fc8bd330232a716f1a4d1eca4a6b32c76b6e14e4469c5442f129880919f020`。目録対象6,229ファイル（.rs/.toml/.lock/.py/.sh）が現ソースと一致した。r11 runnerには生成時binary SHA記録が無いため、生成パス・mtime・Cargo fingerprintと再開時SHAを照合した範囲を記録し、歴史的SHA一致は主張しない。
- 既存core binary `kaspa_consensus_core-0579e2dc6c70965c` の再開時SHAは `51a5411fb2660bd9d87be44e31c7546c45139a2fb2370e41c8479031969e0585`、featuresはdefault/pq-only。remote binary `misaka_palw_remote-20d1e4c40b1ac3e1` は `89d9fb11e4b6d1a783ff79da089dafe9919111155d2c5cd0ac91553a62dc93b7`、featuresは空。いずれもMac arm64。
- 同じr11入力に対し22 group・203対象回帰を実行し、**201 PASS / 2 FAIL / 0 ignored**。14.52秒、ソース・binary変更なし、test実行中の容量guard停止なし。結果は `../t12-candidate-88501446/logs/t12-r11-verified-regressions-20261207T194323Z.json`。旧117 PASSを今回の証跡へ流用しない。private-integration-config、mining、Node/CLI/Studio、4台実動はこの対象回帰に含まれない。
- 失敗1 `maturity_original_contract_cap_covers_maximum_canonical_custody` は実5921 B/宣言5905 B。固定部1097 Bと67役務行×72 Bの算定に対しproduction capが16 B不足していた。低depthで過小profileを受理し後のcursorがL読取で停止し得るため、共通定数を5921へ訂正し、MaturityRules検査から同じ定数を参照した。最大Borsh長と5921合格/5920拒否、および5905〜5920の不足範囲を境界試験へ反映。既存wireを変更せず、RFC-0016と0020を同じ算定へ同期した。
- 失敗2 `worker_forfeiture_consumes_authenticated_source_once_after_current_court_and_replays` は初期fixtureの `locked.check` で停止。SourceTermsの第4要素はsubsidy額なのにsource DAA=40を入れ、coinbase100が上限40を超えていた。元のcoinbase100/subsidy100予約bytes/digestを保持し、source_daa40を別に更新するよう修正。予約・署名・保存則・元期限の検査は緩和していない。
- 今回の修正は `consensus/core/src/palw_state_v2/moe3_award.rs`、`palw_gc2/profile.rs`、`palw_state_v2/moe3_award/worker_forfeiture.rs`、RFC-0016/0020。3 Rustのrustfmt構文読取と対象diff --checkはexit0。前後像・patchは `../t12-candidate-88501446/r11-regression-fixes-20261207T195106Z`、patch SHA `a565d5fa28ba648462bebfbc92a420440d1e7e7795241c2850cf846f869d7f54`。既にpin/署名したmanifestのbytes・IDは変更していない。
- 修正後入力digestは `f2314cad6d534f41ec9fe2da6417ff6c7e6b9d2275d8d4af614234b3d48cd373`。既存utils build scriptが同じfull HEADを返すことを実worktreeで確認。対象core/remote test --no-runを同じlocked/offline/-j4、DEV/TEST_DEBUG=0で直列実行。最初のr12は25.41秒で12 GiB guardがSIGTERMを送りexit -15、changedSources空。結果は `logs/t12-remote-r11-regression-fixes-unit-build-r12-20261207T195421Z.result.json`。コードのコンパイルエラーとは区別する。19:57:40 UTCから同じ入力でr12bを再試行中で、最終結果は追記する。
- 容量整理は既承認の不要生成物の範囲。12/6の旧core hash bd71227217403a98/5a1599a3aabcb44b の512個の単独.rcgu.oだけを、保持rlib内の同じbytes/SHA、inode/size/nlink、lsof、compiler不在を主担当が再照合して除去。完成rlib、rmeta、fingerprint、incremental、現行binary、DB、鍵、モデル、journalは保持。実空き12,990,832,640→15,934,345,216 B。目録と結果は `logs/r11-rebuild-cleanup-inventory-20261208.json`、`logs/r11-rebuild-cleanup-20261207T195301Z.json`。

#### 通常経路レビューと4台の観測

| 範囲 | 現ソースの判定 | 次の受入 |
| --- | --- | --- |
| G05既存v5 | maturity.rsの有界cursor、通常processor/template、成熟後UTXO commitment、cold start/pruned照合へ接続済み | 通常候補・再生・部分残額・4台一致の実測 |
| 新GC2成熟 | Gate C/認証仕事量・深度/SecurityParent/合意FaultReceiptが成熟入口へ未接続 | 旧G14条件を満たしてもGC2認証不足では支払い/POSITIONを進めない |
| GC2認証・履歴 | certificate 4 API、publication 3 APIは既定Unsupported。selected certificationはNone。index/head選択/virtual sidecar writerの通常consumer不足 | 正規native resolver→P2P/archive→選択→同batch保存→経済receipt |
| Studio/PANEL | 常駐close followerはソース接続済みだが既存driverがclose-authorityを渡さず別watcherで工程を実行 | 有限fee認可を常駐providerへ、watcherは読取のみ。GC2成熟状態のUI反映 |

- 04:39:36 JSTの読取では既存4台のblue3605/DAA1802、tip、PALW/UTXO/parent root、genesis/params/scheduleがbaseline一致。ただしisSyncedは全台falseでstrict fleet checkは未合格。時計実装は固定offsetから実時間も進むため、停止したclock fileだけでsink新鮮さは保持されない。通常の同期条件は緩和しない。
- **4台は04:47:25.006〜.010 JSTにSIGTERMを受け、通常shutdownへ入った。05:00:10 JSTでも全旧PID不在、loopback 38120〜38123接続拒否。** SIGTERM送信者・理由と終了codeは未収集。今回主担当/レビュー担当からnode停止・再起動・時計更新・DB変更は行っていない。容量整理04:53頃、r12開始04:54:21より前の停止であり、r12 guardとは別事象として記録する。
- 観測要約・取得元・実shutdown末尾tool出力・停止再確認を、候補logsの `studio_four_node_observation_20261207T193936Z{,.provenance}.json`、`studio_four_node_shutdown_tail_tool_results.json`、`studio_four_node_stopped_confirmation_tool_result.json` へ保存。過去観測は現在稼働や同期合格の証明ではない。
- 既存local-nodes.jsonの4台argvに `--gc2-isolated-profile FILE SHA256` は無い。過去に別argvで適用した実プロセス証拠は未取得。元4 DBと契約を保全し、GC2通常経路と起動監査を揃えてから独立manifestを明示pinする。過小capの既署名profileを同一IDのまま自動更新しない。
- G09のDAA24339〜24618越え正規履歴、G10のnative Linux x86_64は引き続き不足。上記は隔離実装を止める理由とはせず、最終合格条件として保持する。公開接続・配備・送信・資金支出・fence発効・REVIEW_HOLD解除、commit/pushは行っていない。

#### r12b の容量停止 — 2026-12-08 05:09 JST

- 修正後候補 `f2314cad6d534f41ec9fe2da6417ff6c7e6b9d2275d8d4af614234b3d48cd373` のr12bは、662.4秒で実空き12 GiBのguardが自己のCargo process groupへSIGTERMを送り終了 -15。`diskGuardStopped=true`、`changedSources=[]`、終了時空き12,385,579,008 B。結果は `../t12-candidate-88501446/logs/t12-remote-r11-regression-fixes-unit-build-r12b-20261207T195740Z.result.json`。停止までのログにコンパイルエラーは観測していないが、対象test binaryは未完成であり、修正後2件および203件の合格は未確認。
- 05:09:34 JST時点でCargo/rustc/clang/linker不在、実空き12,376,948,736 B。完成通常coreの `libkaspa_consensus_core-14b95bd6012ec0a5.rlib` は337,172,288 Bで、同hashの単独.rcgu.oは0件。再開前に今回中断の未完成一時生成物と元r11 profileの再利用可能性を読取確認する。容量下限を緩和したり、十分な空きの根拠なしに同じビルドを反復しない。

#### 容量回復と非incrementalでの再検証 — 2026-12-08 05:21 JST

- r11の通常core rlib `a2b3f66e986e83cb` は16個の非incremental CGU、r12の `14b95bd6012ec0a5` は256個のincremental CGU。r12のcore用incremental 2 directoryが合計5,407,275,338 Bを占有していた。r11 manifestにはenvが無いため起動時envそのものは確定しないが、生成物で設定差を確認。r11 core testの通常依存50件、remote testの25件は一致fingerprintとリンク可能artifactが全て残存した。過去PLANSの既存cache再利用記録とも整合するため、今回の次試行は `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` を明示し、同target/argv/featuresを維持する。
- r12b中断の `target/debug/incremental/kaspa_consensus_core-0wc79zyr86uyd/s-hov8k5fig1-0pp31vs-working` 259 fileと同じ未完testの1 object、旧consensus hash `8c219722ce35048e`/`af5e936069ad236d` の単独512 objectを主担当が再照合して除去。前者は完成work-products/bin/fingerprint不在、後者は保持rlib内同一bytes/SHAを確認。全772 fileのSHA/inode/size/nlink、lsof非使用、Cargo等不在を確認した。完成済みrlib/rmeta/fingerprint/incremental、binary、DB/鍵/モデル/journalは保持。実空き12,032,770,048→16,363,134,976 B、回復4,330,364,928 B（約4.03 GiB）。結果 `../t12-candidate-88501446/logs/r12b-verified-capacity-recovery-20261207T202111Z.json` と同logsの3目録を保存。
- r12cを20:21:36 UTCに上記3envで開始。記録 `../t12-candidate-88501446/logs/t12-remote-r11-regression-fixes-unit-build-r12c-20261207T202136Z.json`、sourceDigestは同じ `f2314cad6d534f41ec9fe2da6417ff6c7e6b9d2275d8d4af614234b3d48cd373`。新しい `run_remote_validation_recorded_env.py` はenv・runner SHAを記録し、開始時14 GiB、実行中12 GiBのguardを維持する。ソース接続や試験合格はビルド結果と実行後に判定する。

#### r12c 対象回帰と再生fixtureの追加修正 — 2026-12-08 05:53 JST

- r12cの非incrementalビルドは終了0、1192.95秒、`diskGuardStopped=false`、`changedSources=[]`。結果 `../t12-candidate-88501446/logs/t12-remote-r11-regression-fixes-unit-build-r12c-20261207T202136Z.result.json`。core testのprofileはr11と同じ9358961556403125198、remoteは55471972352303581。入力f231に対する203件は **202 PASS / 1 FAIL / 0 ignored**、source/binary不変。結果 `logs/t12-r12c-verified-regressions-20261207T204202Z.json`。最大custody5921 Bと不足profile拒否は合格した。
- r12c core SHAは `bf0ae892ad8b5156938ab99eb026629249ecdc15f761f472413f791e7fc3728a`、remote SHAは `196bc5d6b592629e653d044de10f1daed66b606ddefa90b8c064091c656c701a`。いずれもMac arm64、featuresはcore default/pq-onlyとremote空。後続ビルドで同名が更新されるため、名前だけで版を同定しない。
- 残件は同じworker forfeiture試験の全状態replay比較（当時445行）。元のsubsidy fixture誤りは解消し、原資消費・D=50失権・57残額・UTXO/MuHash整合・RPC・破損拒否まで到達した。Mac内比較のmetadataでは全201 state fieldsのうちexecution_cohort_census_v15だけに差分があり、その内部はcompact_complete/legacy_base_present/readyの3項目のみ。aux/会計/last_point等は一致。手作りの履歴parentへgenesis専用censusを残したfixtureが原因で、通常fold/replayのinactive_censusと不整合だった。
- 対象test内でparentをmutにし、params構築後・builder生成前に正規cold restoreと同じ所有者 `palw_claim_local_execution_cohort_census_v15::rebuild_v15` を呼ぶよう修正した。全状態のapply/revert比較、以後の復元・期限後重複消費拒否を維持。本番会計・replayやPartialEqは変更していない。変更前後とpatchは `../t12-candidate-88501446/r12c-replay-fixture-fix-20261207T205228Z`。patch SHA `acdbc6d515aa006ed8f7e738b5ac7790917124c594b337f4140bdb58b3c2e99e`、新入力digest `eea6c0db0361d8a031ef5c08f6d1cb8c5e85f90dc957128d44f4627b88b26b3f`。rustfmt構文読取・preimageへのpatch空白検査は終了0。445行以後の実行合格は次の実行で確認する。
- 空き容量が15.77 GBへ回復し、開始14 GiB条件を満たしたため、完成cacheの圧縮・削除は追加しなかった。r12dを20:53:24 UTC、同じ3env・argv・targetで開始。記録 `logs/t12-remote-r11-regression-fixes-unit-build-r12d-20261207T205324Z.json`。通常worker/4台/G01全体は引き続き未合格。実sourceの.rs/.toml 5,577 file検索では、意図した境界試験以外の旧過小cap参照は無かった（golden fixtureの0x5905は容量と無関係）。

#### r12d 容量停止と最終引継ぎ状態 — 2026-12-08 06:13 JST

- r12dは913.37秒で実空き12 GiBのguardがSIGTERMを送り終了-15。`diskGuardStopped=true`、`changedSources=[]`、停止時実空き11,176,374,272 B。コンパイルエラー行は0。成功buildを前提とする待機runnerは回帰を開始しなかった。結果は `../t12-candidate-88501446/logs/t12-remote-r11-regression-fixes-unit-build-r12d-20261207T205324Z.result.json`。**最終実測はr12cの202 PASS / 1 FAIL / 0 ignored。追加したcensus fixture修正は静的確認のみで、再生・巻戻し以降の合格は未確認。**
- 06:13:23 JST、最新source目録6,229項目を再計算し、r12d入力と全一致・digest `eea6c0db0361d8a031ef5c08f6d1cb8c5e85f90dc957128d44f4627b88b26b3f` を確認した。現存core/remote testのSHAはr12cと完全一致。coreは `bf0ae892ad8b5156938ab99eb026629249ecdc15f761f472413f791e7fc3728a`、remoteは `196bc5d6b592629e653d044de10f1daed66b606ddefa90b8c064091c656c701a`。追加fixture修正後のcore testではない。snapshotは `logs/t12-r12d-stop-state-20261207T211323Z.json`。
- 同snapshotで実空き10,288,365,568 B（約9.58 GiB）、node/Cargo/compiler process不在、loopback38120〜38123は全接続拒否(code61)。4 DB・鍵・署名journal・曝露記録・モデルに対する停止/起動/時計変更/直接書換えは今回行っていない。04:47のnode SIGTERM原因と、今回の実空き急減の原因はいずれも未特定で、同じ原因と断定しない。
- 06:11の対象検査で未完working/tmpは0件。r12d時刻内のcore test未完objectは1件、1,416 B/割当4 KiBのみで、容量解消にならないため削除していない。完成済みcacheの圧縮・追加削除も行っていない。容量下限を緩めず、同条件の追加buildを停止した。次回は継続的な使用量変動と容量急減の原因を確認し、開始14 GiBおよび実測ピーク分の余裕を確保してから、新labelのbuildとその成功manifestへ対応付けた同203回帰を行う。
- 対象testの追加差分はparent可変化と正規restore所有者でのcensus初期化だけ。対象関数外と、extras以降の全遷移・末尾までのbytesは不変、assert32件を保持したことを独立レビューで再確認済み。本番会計/replay/PartialEqの変更はない。静的整合を実行合格として扱わない。
- `T12_CODEX_HANDOFF.md` をこの停止結果まで更新する。G05の既存v5接続とGC2未接続、通常P2P/worker/sidecar/成熟の依存順、Studioの独立ユーザーと常駐provider、G01〜G13の正本、G09正規履歴・G10配布ABIとnative Linux実行、公開操作の別承認を保持。公開接続/配備/送信/資金支出/fence/REVIEW_HOLD解除、commit/pushは行っていない。

#### r12d 容量整理・再ビルド・203回帰完了 — 2026-12-08 JST

- 初回r12dで空き低下は終盤に集中し、906.83→911.84秒の5秒で約2.12 GB減。初回はファイル別・swap時系列が無く、直接原因は未確定。別途、非incrementalビルドに不要な旧core incremental 2ディレクトリが10,570,856 KiBを占有していた。Cargo/rustc不在・対象未使用を確認してこの2件のみ削除し、実空き14,596,776→25,003,220 KiB（約9.92 GiB回復）。削除前後で現行ノード・CLI・Studio SHA-256一致。DB、鍵、署名journal、証跡に変更なし（r12d-capacity-recovery-20261207T232037Z.txt）。
- r12dと同一6,229入力・同一非incremental設定でビルド再試行、932.00秒、終了0、容量ガードなし、ソース変更なし。再試行の容量サンプルは最小25,377,595,392 B、別のファイル・swapサンプルではswap利用0、前回の急減は再現しなかった（r12d-retry-filesystem-20261207T232100Z.jsonl）。
- 成功manifestと対応するcore/remoteで対象22群203件を実行し、203 PASS / 0 FAIL / 0 ignored。前回失敗したworker_forfeiture_consumes_authenticated_source_once_after_current_court_and_replaysも合格。ソース・バイナリ不変、実行後の空き25,597,603,840 B。証跡 t12-r12d-verified-regressions-20261207T233632Z.json。G01全体・4台実動・公開更新はこの試験範囲外。

第2世代のStudio統合driverで、常駐PANEL archive providerに同じgenesis・選択assignment・既存の1費用入力・PANELの元期限内の監視上限を含む close-authority を渡すよう接続した。この世代では別の提出watcherを起動せず、driverはproviderが封印済みpacketを保存し、4台のmempoolで一致するまで読取観測だけを行う。旧世代driverの入口は保全。Python構文確認済み。候補CLIでの4台実行は未検証。

常駐providerのpacketを読む試験driverで、CLIが保存したsealのbytes・BLAKE2b-512、genesis、署名済み単一取引の入力outpointと許可済み費用入力の一致を確認してから4台の受付を観測するようにした。seal存在のみで進めない。Python構文確認済み。候補での実行は未検証。

Studio統合driverはPANEL closeを含む選択枝の後継headerを使い、4台すべてで親状態rootに束縛された正規PANEL close receiptを照合する。close block・選択親・元EXEC closeが一致した場合だけ後続のG14・受賞へ進み、通常運転ではreceipt digestを保存する。PANEL後再開でも同じ照合を行う。Python構文検査済み、候補での実動は未検証。

常駐PANEL providerの検証driverで、元EXEC closeが署名済みpacketと取引本文に一致し、packetのsource parentも選択状態と一致することを追加確認する。保存済み初回PANELの署名済みpacketを使い、genesis・pinned block・source parent・元EXEC close・本文・費用入力が実際の保存形式に一致することを確認した。第2世代の候補での送信と包含は未検証。

Studio 3件の責任重複照合について、各4台の受賞RPC結果が同じ選択tipを指すこと、Studioに表示された額が正規の拘束原資額と一致することを追加検査する。照合の末尾でも4台のtipを再読する。このフィールドの意味と正規実額の一致は保存済み第3世代owner6受賞で確認した。新候補での3件同時実行は未検証。

Studio検証のOriginal日程で、利用者全員が自然当選し得るため1人につき1候補と、最後の受付を認証する後続headerを確保する。第2世代3人なら証明書の後続headerを観測してからPANEL closeまで4位置以上を要求し、最後のOriginalはclose-2まで、受付認証headerはclose-1までに置く。署名済み境界は変更しない。Python構文と境界計算を検査した。候補での実動は未検証。

第2世代Studio検証のOriginal包含判定で、通常templateと実際の4台の選択本文に同じ署名済み4取引だけがあることを照合する。該当4タグへ別利用者の補助を混載した候補を拒否し、先に通常包含されたpacketの再開経路にも同じ検査を使う。合意のPANEL受付照合は別途維持する。構文確認済み。新候補での包含は未検証。

新しいOriginal混載検査を保存済み利用者7・0の署名済みpacketでオフライン実行。利用者7の4取引は通過し、blue 2972と同じ別利用者の補助3件を追加した構成は拒否した。

停止済みの既存4 DBを、保存済みSHAと一致する既存ノードで合同PREPAREDへ再起動。blue 3605 / DAA 1802の選択tip・PALW/UTXO commitment・genesis/parameter/schedule・virtual DAA・時計・heartbeat permitが再起動前と一致し、4台のP2P接続を確認した。RPC isSyncedは [True, True, True, True]。時計を進めず、候補CLI/Nodeへの切替は未実施（four-node-generation-2-prepared-restored.json）。

停止から復元した合同PREPARED blue 3605で、Studio用54費用入力の実UTXO、Court予約非競合、3件分のマーカー事前検査結果が、4台すべてで切替基準と一致した（evidence/generation2-restored-funding-court-recheck.json）。実登録・予約受付は未実施。

旧Studio用CLIをローカルhelpで実検査し、常駐PANEL providerの --close-authority が未搭載と確認した。第2世代driverは候補CLIの機能を起動前に検査し、未搭載なら認可作成・Studio起動・時計進行より先に停止する。旧バイナリでその拒否を実行確認。新候補での4台実動には統合CLIが必要。

復元済み4台で、通常CLIに渡す第2世代EXECスポンサーと常駐PANEL providerの別々の50 LMC費用出力を再照合。blue 3605の同一選択tipで両方とも未使用・Court予約外、元計画との額・script一致、全台同期済みを確認した（evidence/generation2-restored-provider-funding.json）。署名・送金・時計変更なし。

## r12d合格後の11担当・通常経路対応（2026-12-08 08:47 JST再開）

最新版の T12_CODEX_HANDOFF.md を起点とする。HEAD は `88501446af6a73820979581c89bbf532aecb8577`。08:47 JSTに現在の対象6,229ファイルを成功したr12d retry manifestの各SHA256と照合し、追加・削除・変更0件、source digest `eea6c0db0361d8a031ef5c08f6d1cb8c5e85f90dc957128d44f4627b88b26b3f` と一致した。core binary `939fb2450b9c284a28f0d554389d10b0407b7e799ae358ca3fb4bbc50afdb7eb`、remote binary `196bc5d6b592629e653d044de10f1daed66b606ddefa90b8c064091c656c701a`、build manifest/logのSHA256も一致。22グループ203 PASS / 0 FAIL / 0 ignoredの証跡をこの入力・Mac arm64・記録済みfeaturesの範囲で再利用する。新しいRust差分、通常Node/CLI/Studio候補、4台の実動、G09/G10の証明には拡張しない。

照合記録: `../t12-candidate-88501446/logs/r12d-handoff-baseline-verification-20261207T234735Z.json`。回帰記録: `../t12-candidate-88501446/logs/t12-r12d-verified-regressions-20261207T233632Z.json`（SHA256 `efa80f7b95b2ae068e01f779810ce9b8850ed5c409d390e33a4a0a4d6a3870dd`）。開始時の実空き25,635,213,312 bytes。Cargo/rustcの稼働なし。初回のprocess名検査は隔離Nodeの固有名を含めず、Node停止の判定には使えない。08:50 JSTに misaka-rfc12-private-node の4プロセス（PID 89314/89315/89316/89338、08:45 JST頃起動）を確認した。直前の復元記録は既存binaryによるblue 3605/DAA 1802の4 DB一致・全台isSynced trueであり、新候補への切替・4 DB復元の合格とは区別する。今回の主担当はNode・時計・台帳を操作していない。

| 担当項目／実担当 | ゲート | 通常入口→保存・復元／依存関係 | 開始時の実装・証跡と次の合格観測 |
|---|---|---|---|
| A1 採掘受付／Studio担当＋主担当 | G01・G02・G03 | MAD2・モデル配分→通常CLI/RPC/worker→PREPARED、有償登録、EXEC証明書、実推論・自然抽選、Original一体受付。元認可・期限・予約・署名journalを復元。 | Originalの通常入力検証は既存。登録/closeでの成立性、Mass・重複/他予約・サービス競合と4台の正規PANEL受付を候補で検証。 |
| A2 PANEL〜受賞／Studio担当＋主担当 | G02・G03 | 常駐archive provider→G14一席→Final→原資依頼→通常producer→Ticket一回消費。A1と元の有限fee・close認可に依存。 | generation2 driverのclose-authority、seal署名内容、4台canonical PANEL receipt照合は実装済み。新候補の実動、連続2受賞、3件以上の責任重複・容量拒否/解放は未実施。 |
| A3 Studio／Studio担当 | G11 | 共通認証/RPC→Node不要の実推論・署名・Claim→報酬表示/永続状態。接続変更・restart・reorgで正規receiptを再照合。 | 現行UIと利用可能な認証済みRPC項目を確認中。6状態を推測で生成しない。独立2利用者、元受取先・残高・鍵非送信・異常復旧を実証する。 |
| B1 Court／Court・経済担当＋主担当 | G03・G04・G12 | 元Originalの入力→資料/直接反証/分割→正規裁定→責任Bondの実回収・配分→解放/GC。GC2はC1/C2の元契約に依存。 | 既存元契約経路と未接続箇所を照合中。同一Claimの後参加Court・実回収、他の正当Claimの並行進行、二重回収拒否を4台で確認する。 |
| B2 経済・市場／Court・経済担当＋主担当 | G05・G12 | 接続済みv5 maturity→GC2 selected certification/確認仕事量・深度/SecurityParent/Fault→UTXO/PALW/MuHashの原子確定。C3の選択枝receiptに依存。 | v5成熟・cold start/pruned importは接続済み。GC2追加条件は未接続。元v1/v2契約・D-only・役務/残額・POSITIONと同batch Court先行を検証する。 |
| B3 モデル・旧契約／Court・経済担当＋主担当 | G02・G03・G05・G09 | MAD2採用/停止/解除/廃止、配分epoch、TB1 ROLE、旧義務、G14 anchor→正規台帳と再生。 | 最新候補の入口/保存経路を確認中。元Bond・資料・予約、未受賞Ticketの失効・再受付、旧世代継続を確認。G09の欠損履歴は独立した保留。 |
| C1 GC2公開・支払い／GC2担当＋主担当 | G12・G13 | acceptance indexの元funding→PLAN2権限/fee→公開VSS/READY/資格→PREP/CLOSE/CONSENT/CERT→明示Panel登録・予約。 | native resolver、PLAN2、common Panel、公開workerが先行依存。同じ採用取引/署名をrestart時に再認証し、相反freeze・二重予約/支出・旧権限流用を拒否する。 |
| C2 GC2認証・伝播／GC2担当＋主担当 | G12・G13 | C1の厳格resolver→版付きOriginal/G14/WorkContext/seed/資格→P2P/再送/archive→選択枝receipt。 | default Unsupportedの通常APIと履歴再取得を接続する。carrier/署名subset/到着順によらない一回計数、不正認証拒否と未知履歴再試行が合格条件。 |
| C3 GC2履歴・復元／GC2担当＋主担当 | G07・G13 | C2認証仕事index→版付きheader/実効順序/SecurityParent/head→同batch UTXO/PALW/EVM/sidecar→commit後LKG。 | accepted-link保存とconfirmed-head保存を区別。通常consumer・起動監査・reorg/IBD・commit失敗時LKG維持、GC01〜GC26/該当CTの実証が残る。 |
| D 検証・運用／主担当 | G01・G06・G07・G08 | 型付き停止理由/正規再送/非巻戻しjournal→既存4 DB復元、時計/障害driver、native/EVM/保存stock計測。全担当の候補を統合後に直列実行。 | r12d対象203件のみ合格再利用。現候補の4 DB復元・通常時計・複数GC/IBD・長期容量・LMC/EVM台帳照合は別途実施。実空き12 GiB停止基準と使用中資材保全を維持する。 |
| E 移行・リリース／主担当 | G09・G10 | 保存済みT12正規履歴→隔離再生/資産・旧契約比較→通常featureのnative Linux x86_64候補→隔離更新/復旧。 | DAA24339以降〜24618超の正規履歴とnative x86_64実行環境は未確認。既存停止DB点検やARM/エミュレーションを代替合格としない。独立実装は継続する。 |

共有ファイル `api/mod.rs`、`consensus/mod.rs`、`processor.rs`、`palw_accept.rs`、`palw_candidate_v3.rs`、`template.rs`、`utxo_validation.rs` とPLANSは主担当に集約する。各担当は編集所有を宣言し、通常呼出元・保存行・復元入口・試験範囲を納品する。重いCargoは統合後に同じtargetで直列実行し、既許可のビルドを再承認要求しない。公開配備・fence発効はG01〜G13の全証跡と別途明示承認を要する。

GC2公開workerの保存差分 `remote-handoff-mining-preflight/gc2-worker-publication/gc2-worker-publication.patch` をr12d現行treeに適用前照合し、6ファイルの git apply --check は成功。現treeには元資金に束縛する `gc2_publication_context` とcarrier/contextがある一方、通常workerが必要とするサービス費用のopening・pending payment・stage receipt/paymentと、認証済みown-candidateからの所有者処理は未接続。依存が揃うまではworker差分だけを適用して公開完了に数えない。担当C1への引き継ぎは、原取引の採用確認→支払予約→通常受理時の実入力・お釣り確定→workerの順とする。

候補切替用の4ノード復元検査に、4台isSynced、読み取り中の同一選択tip、保存済みcheckpoint・virtual DAA・時計との厳格一致を追加した。既存バイナリの4台でblue 3605基準の成功を記録し、blue 3263の古い基準は拒否して成功証跡を生成しないことも実行確認した（four-node-generation-2-synced-baseline.json）。新候補で同じ比較を行う。

候補切替前の保全基準として、blue 3605に固定した4台の既存journalを2回読み、ファイル名・容量・SHA-256が一致したことを確認。比較用目録を隔離領域に0600で作成した（evidence/generation2-prepared-journal-baseline.json）。記録内容や鍵は複製せず、切替後は既存の非巻戻し記録の欠落・上書きをこの目録で確認する。

候補切替後の4台検査へ、元journal 1,148件すべての存在・サイズ・SHA-256検査を接続。既存バイナリの同期済み4台で同一checkpoint・時計と合わせて成功し、目録のdigestを1件変えた対照は拒否して成功証跡を作らなかった。元journal側は読取りのみ（four-node-generation-2-preserved-journals-verified.json）。

候補切替時の照合ではjournal読取り後に4台の選択tip・virtual DAAと仮想時計を再照会し、照合中に進んだ場合は証跡を発行せず停止する。既存4台のblue 3605 / DAA 1802で、同期と署名・share記録1,148件を含む厳格照合に成功した（four-node-generation-2-stable-restore-baseline.json）。新候補への切替は未実施。

新候補切替の4台ランチャーに、任意の `MISAKA_ISOLATED_RESTART_EVIDENCE` を追加した。指定時は既存の `MISAKA_ISOLATED_RESTART_CHECKPOINT` と署名・share目録の存在を起動前に確認し、4台のP2P接続後に選択状態・時計・同期・journalの照合を必須にする。検査失敗時はランチャーが起動したノードを終了する。起動処理と同じ検査コマンドを既存稼働4台で実行し、成功証跡 `four-node-generation-2-launcher-verification.json` を生成した。領域外の出力指定の拒否も確認済み。新バイナリでの起動と異常時の終了処理は未実走。

G09の履歴受入基準を `g09-canonical-history-intake.json` に固定した。保存2サイトが同じDAA 24338の選択blockを持つこと、両DBに旧DAA 24339の観測blockと旧発効DAA 24618の観測blockのheaderがないこと、旧profile評価5件の保存digestが一致することを元レポートから再照合した。受入には両観測点を正規の祖先関係で通過し、旧境界を越えて再生できる履歴を求める。候補発効DAAは未確定。今回の作業は保存証跡の照合であり、履歴再生と資産移行は未実施。

現作業ツリーで `python3 -B -m unittest discover -s scripts/drills/tests -p 'test_*.py'` を実行し、Pythonのdrill回帰591件が10.423秒で完走、終了コード0（`t12-current-python-offline-drills.log`）。通常producer起動構成、復元、受賞証跡、容量、GC2隔離genesisなどのfixtureを含む。Rust・Studioの統合ビルド、4台での実受賞・移行の合格には計上しない。

G11 Studio UIの現行差分で型検査が4件失敗。報酬ボタンが削除済みの手動関数を呼んでいたため、既存の認証付き報酬取得effectの再実行へ接続し、照会中と失敗を表示した。Studioの `npm run typecheck` と `npm test` は終了0、202件合格（`t12-studio-reward-refresh-ui.log`）。報酬の実残高・reorg反映・複数利用者の4ノード実動は新候補で未検証。

G11のStudio UIを現行差分で `npm run build` し、型検査とVite production bundle生成が終了0。一時出力のindex.html・JS assetsを確認し、検証用の一時生成物は終了時に回収した。ログ `t12-studio-reward-ui-build.log` にViteのbundleサイズ警告あり。Studio runtime・CLI・4ノードを組み合わせた実動は未検証。

Studio Runtimeの `cargo check --locked --offline -p misaka-studio-runtime --tests` が終了0。続けて `cargo test --locked --offline -p misaka-studio-runtime --lib remote_miner::tests` が14件合格。受取額の精度、未確定receipt、選択枝checkpoint、GC2識別子、隔離profile照合を含む。同じ既存targetを直列使用し、容量ガードは作動せず。ログは `t12-studio-runtime-check.log` と `t12-studio-runtime-remote-miner-tests.log`。4ノードを含むG11の受賞・復旧実動は未検証。

現行Studio UIを組み込んだ `misaka-studiod` のdebugビルドが成功。既存targetを使用し、従来runtimeはハードリンク、従来UIは別ディレクトリ名で保全した。新runtimeを一時データ領域・loopbackのみで起動し、埋込みHTMLとremote-miner状態APIが応答することを確認後に停止。バイナリdigestとHTML digestは `t12-studio-integrated-local-smoke.json`。隔離4ノードへの接続・受賞は別途検証する。

G11の現行Studio Runtimeを、既存の隔離4台に読み取り専用で接続した。独立した一時データ領域2件を使用し、各Runtimeの初回起動と別ノードへ切り替えた再起動で各1回、計4回の認証済み報酬照会が成功。全応答のgenesis・選択tip・PALW rootがblue 3605 / DAA 1802の保存点と一致した（`t12-studio-3605-reward-smoke.json`）。空outboxでの試験のため、実Claimの受賞・報酬額・reorg復旧は未検証。

現行worktreeの隔離node＋通常CLI一括型検査が終了0（2分12秒、`t12-r12d-followup-node-cli-check.log`）。`kaspad/private-integration-clock,kaspad/evm,misaka-cli/paid-devnet` を有効にし、既存targetを直列再利用。未使用import等の警告あり。型検査の結果であり、配布用バイナリの生成や4ノードでの切替後実走は未実施。


## G09・G10 外部入力のユーザー確認（2026-12-08 JST）

ユーザー回答により、host95・IBMの保存DBはいずれもDAA 24338まで確認済みで、DAA 24339の観測点と旧発効DAA 24618のblock headerが両DBに無いことを再確認した。DAA 24619以降まで再生可能な正規DB/DAGの取得元は現時点で未確認。G09は未合格を維持し、保存点の一致を正規履歴再生の代替にしない。

利用可能と確認済みのnative Linux x86_64端末・CIは無い。Mac Studioと既存Linux VMはいずれもARM64。x86_64端末/CIの確保と実行証跡が揃うまで、G10のnative実行検証は未合格を維持する。ARM64・変換実行・cross-buildを代替合格にしない。

ユーザーはこの2項目に依存しない作業の継続を明示した。公開配備・fence発効の承認には進まず、主担当のソース固定・同target直列検証とC1/C2/C3/B2の残接続を続ける。同じ外部入力の再照会は行わず、新しい取得元/実行環境が提示された時に更新する。

## PLAN2・履歴 owner 統合候補の回帰（2026-12-08 10:25 JST）

対象HEADは `88501446af6a73820979581c89bbf532aecb8577`、6,238入力ファイル（.rs/.toml/.lock/.py/.sh）のsource digestは `b403bb96839a6da060a65cee777eaf32f244e07b2383181ab5dd7d50caf121b8`。既存dirty差分を保全した開発候補であり、配布commitではない。

- Node型検査は終了0、111.704秒。core/remoteテスト用ビルドも終了0、1179.313秒。直列実行記録は `../t12-candidate-88501446/logs/plan2-history-validation-batch-20261208T010320Z.json`。
- 対象回帰は **221 PASS / 0 FAIL / 0 ignored**。r12d基準203件、元funding再認証6件、GC2成熟保留5件、PLAN2 7件を実行した。初回214件で失敗した成熟fixtureのcanonical owner不足も解消し、本番検査と全状態比較を維持した。実行中のsource/binaryは不変。
- 実行記録は `../t12-candidate-88501446/logs/funding-maturity-verified-regressions-20261208T012453Z.json`。core binary SHA256は `aafde580f42b435b8933dcf4eff2e103f3c4244b992006e3d219183e10937bcb`、remoteは `258293ba593655ffa5c50e99322c89855e9549f5ca725e0150e9270faf107593`。両方Mac ARM64。ビルドログ・mtime・Cargo fingerprint・features・全テスト列挙を記録と照合した。
- 続く `kaspa-consensus --lib --features evm,private-integration-config --no-run` は同じsource/targetで進行中。保存codec・commit失敗・cold reopen・checked historyの実行結果はまだ成功扱いしない。開始manifestは `../t12-candidate-88501446/logs/t12-remote-plan2-history-native-test-build-20261208T012513Z.json`。
- 通常workerの公開VSS/支払い、共通Panel登録/予約、完全な認証resolver、head再選択、通常virtual commit、完全GC2成熟、4 DB新候補復元・連続受賞は未合格。追加のpending PLAN2 stock、Court FaultReceipt、BMR1厳格読出し、CLI generator等はcheckout外の未統合draftであり、221件の合格範囲に含めない。

GC2通常経路の統合を再開。worker再起動時の候補探索を、未発効・失効済みのPLAN累計ではなく、合意の試行上限を持つ選択枝の使用済みactivation indexへ変更した。activation済みで元PLAN indexを失った行は不正として扱い、旧形式でfull-profile consentを持たない行の公開不可は維持した。構文解析成功。P2 draftは未採択の契約変更、Court FaultReceipt draftは元の保持stock予約と恒久ownerが未接続であり、この差分では適用していない。公開worker・支出・裁定・履歴選択・成熟を統合するまで一括ビルドには進んでいない。

GC2の元手数料・容量を再照合する通常calendar入口で、無制限のpending-plan decodeを既存の上限付きreaderへ統一した。元支払入力のUTXO照合とcalendar見積りが終わるまで確保済みメモリを保持し、見積り側はplanを借用する。対象2ファイルの構文・差分確認成功。段階別の実支出とお釣り保存は未接続。


## RDC：GC2の通常受付・精算と観測（2026-12-08 JST）

単一のMac開発worktreeで実装。Node HEAD は `88501446af6a73820979581c89bbf532aecb8577`。最新のNode/Studio別HEAD、入力digest、変更ファイル別SHA-256、構文検査と差分の診断は [integration.json](../t12-candidate-88501446/rdc-t12-award-20261208T0304Z/integration.json)。既存のDB・鍵・署名履歴・バイナリは保全した。

- G02/G05/G11/G12：GC2では64バイトの元Attemptに結合した(Claim, work)消費記録を使う。CLIの受賞・連続受賞・Studio照会、D分失権の候補と復元、終端受賞によるarchive解放、成熟候補の所有検査を同じ元仕事・元予約に結合。旧契約は32バイトのClaim所有行を照合する。裁定受理、Dが実際に没収されたこと、報酬の支出可能性を区別。GC2の完全成熟保留は維持。
- G03/G04/G07/G12：通常PANELの受付／再送とarchive提供者は元EXECの版と候補DAAに基づく。再起動時は署名済み親の直後の受付を照合し、共有Bondの既存責任lotとpointerの競合を台帳変更前に拒否。5,000 blue経過後の復旧、並行拘束・衝突・undo/redoのRust回帰は未実行。[変更前後と検査](../t12-candidate-88501446/panel-cli-recovery-20261208T030243Z/verified.json)。
- G05/G12：D分失権の親・候補それぞれで128バイトの所有記録を課金する。12行のうち合計行はu128の16バイトなので、残り11行の上限をCとすると `11*C+16+128 <= 12*C`（最小C=5,921）。従来の合意上限は不変。正規fixtureに旧ラベルが無いこと、金額・残額・二重適用、破損復元の検査を追加／更新した。Rust回帰は実行待ち。
- G07/G12/G13：保留PLANの元支払入力全件のロックを復元時に再認証。workerは同一tip/epochの未資金枠と処理可能枠を分ける。PLAN2/DEAL2の入場料は実UTXO入出力で検査し、他サービスの予約入力流用を拒否。CLIに署名済み役務の単価×単位、元窓、予約合計を表示。TB1の有償state読取りをsemantic ledger tip、永続世代、UTXO/PALW commitmentと結び、過去headerのhash・DAAを版判定前に検査。同一端点でもGC2 accepted linkを要求。
- G01/G08：この候補のRust型検査・ビルド・回帰は未実施。Studioは型検査と報酬表示の新規2件が終了0。[UIの入力SHA・コマンドと出力](../t12-candidate-88501446/rdc-t12-award-20261208T0304Z/studio-validation.json)。以前の221合格＋native 14合格は入力digest `b403bb96839a6da060a65cee777eaf32f244e07b2383181ab5dd7d50caf121b8` に限定する。公開用source preflightはdirty checkoutを拒否（exit 2、配布物なし）。
- G06：LMC・EVMについて新しい合格証跡はない。G09：保存履歴は24338まで。24339と24618→24619以降を含む正規履歴が必要。G10：native Linux x86_64での公開候補build/runは未実施。
- 旧バイナリ4台はblue 3605 / DAA 1802、tip、PALW/UTXO commitment、親状態root、profileが従来基準と一致。ただし全台 `isSynced=false`。38120～38123のpeer数は3/1/1/1。[4台RPC](../t12-candidate-88501446/logs/rdc-fleet-checked-20261208T030359Z.json)。この観測を新候補の4 DB合格に数えない。

**再開手順**：段階別署名取引と元予算の実入力・同一スポンサーのお釣り・receiptを原子的に保存（VSS各段階、stage 4のPREP/CLOSE/CONSENT、stage 6のCERT）→共通Panelの抽選・予約解放→実accepted historyから認証とSecurityParent再選択、confirmed headとUTXO/PALW/EVMの同一commit→同一候補でCourt FaultReceipt・確認仕事量・深度・成熟を照合。これらの通常経路を統合した時点で、単一target・実空き12 GiB下限で一括ビルド、対象回帰、既存4 DBでの復元・自律連続受賞、Studio独立2利用者、移行/復旧へ進む。G01〜G13の新規合格はない。

受賞監査の追記：GC2の連続受賞では、Original前後の状態root、子headerのSecurityParent、元の署名済みproducer/supplier、Court期限と実責任lotを読み取り専用で照合する。受賞の識別・比較には元の512ビット `canonicalAttempt` を使い、32バイト `containerAttempt` は互換用と区別。RPCのGHOSTDAG親とSecurityParentが相違する辺では監査を停止し、G13の合格にしない。[変更差分と検査](../t12-candidate-88501446/continuous-awards-audit-20261208T031610Z/verified.json)。

固定した今回の差分は **36ソースファイル、Rust構文成功32/32、全36ファイルの空白検査に診断なし**。Node入力6,241件のdigestは `03774761912e4388051c0981dc5ed8c13149fa7b4f639059aa4d4a301dcc6b9a`、Studio入力220件は `b771aff09915882805bb3ae0e595d733de3ab67aa9de74e9e33312747472649a`。対象suffixと全入力の目録はintegration.jsonと同じディレクトリに保存した。

既存4台の同期判定を追加観測。各プロセスの隔離時計 `getMetrics.serverTime` と同一の選択先端時刻の差は3時間37分43秒～3時間38分16秒。このT12由来の隔離profileの鮮度上限は2時間12分であり、全台でこの条件だけで `isSynced=false` を説明できる。他の内部条件の成否は推定していない。[観測値・判定式・元の署名済み窓](../t12-candidate-88501446/logs/rdc-fleet-sync-freshness-20261208T032347Z.json)。

## Mac Studio隔離Devnet・既存4ノードの有償Claim再開（2026-12-08 JST）

- 単一の既存4 DBを合同Ready blue 3,605／DAA 1,802で復元。4台の同期、選択状態とcommitment、保存journalを照合。隔離manifest SHA256 `2d9c9c6f74b421c46b745143e1bb4c3d465bc789edd4cc7c210bebea48d06521`。使用Node SHA256 `e923e3c0feb344ae45b975bea084dc8f10da70db6fcb5b33ea775ca909d8f2d6`、CLI SHA256 `c390e74793233134f52591b8f60f7c3fe297a61c8d0e403fdad34ece0834a70e`。今回Rustの変更・ビルドなし。
- 既存の仮想時計とMetal nonce scannerで正規ブロック36個を4台で選択。blue 3,641／DAA 1,820で停止し、EXEC締切blue 3,642を保全。実測 35.85 秒（1.004 block/s、0.502 DAA/s）。時計倍率設定100。比較用の等条件通常速度とFinal/受賞時間は未測定。[チェックポイント](../mac-devnet-short-court-rolling-three/variable-clock/checkpoint-3641.json)
- Studio利用者6・7・0の既存資金とjob認可を固定。共有EXEC組立はCLIが要求する `isolated-gc2-profile-v1` が稼働Nodeで未対応のため終了。利用者の認可結果を保全し、同一tipで待機。新規EXECの台帳受付・Final・受賞・POSITION配分は未達。[組立ログ](../mac-devnet-short-court-rolling-three/evidence/mac-devnet-short-court-rolling-three-generation2-shared-exec-assembly.log)

同日追記。既存debugノード（埋め込み `88501446af6a73820979581c89bbf532aecb8577`、SHA256 `91c88ecbc719f7ceb3c95ab2cb062b6e707645cbc0b190157e845a31198f91ed`）に切替。同一profile、保存DB4台、blue 3,641の選択状態、先行journalとCLIのGC2 profile照会を確認。切替時の比較入力を4台のvirtual DAA配列に揃え、元journalの全ファイルを検査してblue 3,641の基準へ結合した。利用者6・7・0の署名済み認可を使い、共有EXEC登録の5取引をblue 3,642で4台の選択枝に確認。EXEC証明書参照はblue 3,650。DevnetのPython launcherだけを変更し、停止後に検証基準を指定できるようにした。Studio再起動時の証跡は元ファイルを保持し、同一checkpointの再試行に別ファイルを作る。[4台復元](../mac-devnet-short-court-rolling-three/goal-candidate-restored-3641.json)・[EXEC登録](../mac-devnet-short-court-rolling-three/evidence/mac-devnet-short-court-rolling-three-generation2-studio-registration.json)

実SmolLM2による第2世代の有償試行で、利用者7が自然当選し、利用者6・0は自然落選。Claim `dfdb29516a5cd7f8f70908ec2cb9f11ea5a8abddbe05b3b205d3dfee66cf7e0ba1549121087d12efae337f447965add2a75094c033a15f98cb46b2936256a971` のOriginalに必要な4取引をblue 3,652／DAA 1,825の選択ブロックで4台照合。後続ブロックで供給資料の受理を確認した。PANEL・Final・受賞は同じClaimで継続。[Originalの台帳受付](../mac-devnet-short-court-rolling-three/evidence/mac-devnet-short-court-rolling-three-generation2-studio-original-7.json)

同じClaim `dfdb2951…6256a971` のPANEL証明書をblue 3,702／DAA 1,850で選択。G14承認をblue 3,704／DAA 1,851、Finalをblue 3,706／DAA 1,852で4台照合。Final blockは `3ff878284a3a51d27d9d83b14c2fc1b945019df64c6511dbcbae62d757e01d173afd143fef5a58b7721e8a422d54aec3217a58a405b66732e7c2b4c33c98e4fc`。Original受理からFinalまで27 DAA。通常producerで受賞処理を継続。[G14](../mac-devnet-short-court-rolling-three/evidence/mac-devnet-short-court-rolling-three-generation2-studio-g14-7.json)・[Final](../mac-devnet-short-court-rolling-three/evidence/mac-devnet-short-court-rolling-three-generation2-studio-final-7.json)

受賞原資の通常producerはblue 3,707で資料保持の空き容量条件により保留。実空き 23,311,806,464 B、producerの保持下限 24,719,239,750 B。元Finalと同じClaimの原資要求を保存済み。別の既存Cargo処理を確認したため、その使用中のtargetには触れていない。[空き容量の観測](../mac-devnet-short-court-rolling-three/evidence/goal-award-retention-hold-3707.json)

保持下限を維持して容量不足を解消した。12月6日以前の単独リンク中間objectのみ、保存済みアーカイブの同一バイト列または保存済みの旧テスト実行ファイルを確認し、コンパイラの対象hashと開いているファイルを照合して個別整理。実空き23,270,236,160 → 25,329,573,888 B。稼働producerは再起動なしで正規抽選を再開した。[整理結果](../mac-devnet-short-court-rolling-three/evidence/goal-award-cleanup-result.json)・[対象目録](../mac-devnet-short-court-rolling-three/evidence/goal-award-cleanup-inventory.json)

旧診断の未使用複製9件は、同じSHA256の完了済み実行ファイルからAPFS cloneへ置換し、パス・内容・mode・owner・mtime・ACL・拡張属性を維持。直後の実空き 23,569,891,328 → 23,949,938,688 B。その後の実空き 23,782,256,640 B。producerは一度通常抽選を再開したが、ビルド領域の増加後に保持下限を再び下回った。[複製の照合記録](../mac-devnet-short-court-rolling-three/evidence/goal-award-clone-dedup.json)

Mac Studio容量整理。RocksDBの完成アーカイブとバイト一致し、開かれていない単独オブジェクト2,632件のみ整理。実空き 25,319,059,456 → 27,502,301,184 B。目録 /Users/wata/Downloads/palw-testnet-work/mac-devnet-2b67d21d6/target/cargo-timings/disk-reclaim-1796737547684100000.json。


## 12月9日　隔離4ノードでの既存受賞の決済照合（G05）

旧P1（Studio表示 `original-contract`）のClaim `dfdb2951…6256a971` を4つの固有peerで再照合。Original blue 3,652、G14 3,704、Final 3,706、原資3,708、受賞3,709、受賞を受理した子3,710を固定した。子のheader DAAは1,854、照会時のvirtual DAAは1,855。通常CLIで元OriginalとFinal receiptを認証し、受賞coinbaseと3件の受賞取引を子のaccepted transaction IDsと照合した。拘束出力 `0b695d01…2158ca4:0` の全額320,084,650,080 sompiが4台の実UTXOに残っていた。元のgenesis・Claim・EXEC予約で再計算した `MOE3LOCK` スクリプトと一致。[4台の決済照合](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-four-node-settlement.json)

- Ticket `48f44f4291b7c7d77cb75f920385607eea0d8c01e31d016d128bf9016855e86b`。受賞前に未登録だったattempt・work・予約slotの消費行が、受賞後に同じClaimを指した。元の原資要求を4台の `getBlockTemplate` で再照会すると、全台が `AlreadyConsumed`、再試行指定 `Never` を返した。候補ブロック自体の受理時における重複拒否は未試験。[Ticket消費の遷移](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-ticket-transition.json) ／ [再要求照会](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-repeat-source-preview.json)
- 元MinerとG14 Panelの責任lotの残額は受賞後も各1,778,248,056,000 sompi、supplierは20,165,333,013 sompi。元の受付条件に基づく責任期限はDAA 170,725を含む。Original、G14、Final、受賞の各直後に4台の状態証明を照合した。[責任lotの履歴](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-responsibility-lots.json)
- 受賞時の拘束内訳は、Miner購入160,042,325,040、LP購入64,016,930,016、LP現金64,016,930,016、Panel・BFT各16,004,232,504 sompi。市場支出と役務支出は各0。blue 3,708と3,709の状態をそれぞれ直後の子ヘッダーに結び付け、受賞者のPOSITIONは0→0 atoms、市場の実reserveは0→0 sompiと確認した。仮想reserveは1,000,000,000,000,000 sompi、在庫は50,000,000,000,000 atomsで両時点とも同じ。[市場の前後照合](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-market-edges.json)
- 元契約の適格後続アンカーは0/30、Court条件とsafe frontierの受賞位置到達は未成立。成熟receipt、市場終端、支出可能残高、成熟後の役務支払UTXOは未確認。4台とも `isolated-gc2-profile-v1` の `profileId`、`activationDaa`、`maturityRulesId`、`maturityFromDaa` はnull。P2の切替は採択原本を確認してから検証する。[公開までの残作業](PUBLIC_RELEASE_REMAINING.ja.md)


## 12月9日　隔離P2をblue 3,710の保存点から採択

ユーザーの委任に基づき、隔離 `devnet-1` のP2 manifest（version 2、header v3、980 B）を新規採択した。発効DAA **1,856**、確認仕事量 **6**、確認深度 **2**。ファイルSHA-256は `3b3ded5ee085809bd2a4c78d6748ee70f84440de6526458e154ec3c9b820edf5`、契約のprofile IDは `1b431279b72b7150805f844f5a6e588d010757e18e3c464cb75851a5862d94a563d2ea36b5de866ea31e1999038c640cee7eba14a726ec1be1b0a1c053070f51`。[採択記録・全入力値](../t12-candidate-88501446/rdc-p2-intake-blue3710/P2_ADOPTION.ja.md) ／ [機械可読の採択記録](../t12-candidate-88501446/rdc-p2-intake-blue3710/adoption.json)

- 元のheader DAAは1,854、4台のvirtual DAAは1,855。署名対象の旧登録で実測した閾値2^255を新規P2仕事に用いると、認証1件の重みは2。対象より後の同じSecurityParent履歴で仕事量と異なる正のアンカー数を照合する。同一アンカーに6を積んでも深度は1。旧ClaimのP2加点は0、元受賞の経済成熟条件は引き続き元の30アンカーとCourt等に従う。[実測と確認判定](../t12-candidate-88501446/rdc-p2-intake-blue3710/pilot-parameter-evidence.json)
- 既存のMac ARM64候補 `cb4db670f5047f0ce2603c61a423f842c1bfdca76fff0b0a072fd8b5ac9fc46d` を使用。7ルートと旧ジャーナル1,234件を元4 DB・保存4 DBで別々に照合し、両方で4/4・失敗0件。通常ランチャーの4台の起動前照合とmanifestの独立復号も成功。既存ネイティブ回帰6/6。dealerはPLAN3のfreezeを3単位とする容量原本を固定した。[元DB監査](../t12-candidate-88501446/rdc-p2-intake-blue3710/p2-native-verify-live.json) ／ [保存DB監査](../t12-candidate-88501446/rdc-p2-intake-blue3710/p2-native-verify-frozen.json) ／ [起動前照合](../t12-candidate-88501446/rdc-p2-intake-blue3710/launcher-and-byte-verification.json)
- 現用4台は採択後もblue 3,710、virtual DAA 1,855、P2 `profileId=null`、`isSynced=false`。後日の切替には、ベースラインに含まれる4台の元ジャーナルを同じ構成・内容で参照できることが必要。次工程は同じ保存点から4台の同一P2での復元と境界前後の実証。公開testnet-12の発効値・G09/G10・配備は別工程として残る。[4台の最終照会](../t12-candidate-88501446/rdc-p2-intake-blue3710/four-live-nodes-after-intake.json) ／ [元ジャーナルの再照合条件](../t12-candidate-88501446/rdc-p2-intake-blue3710/journal-retention.ja.md)


## 12月9日　隔離R13の新規TB1と第3世代の受付検証

第3世代の署名済みEXEC closeはblue 4,322。保持点から取り得るDAA 1,975〜2,162の188値を、4台の認証済み予約と元のCourt hard windowで確認した。最短の通常受付も一時Massの上限500,000を少なくとも18,396超える。[範囲と算定根拠](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-preparation/normal-window-audit-20261209/receipt.json)

ユーザーの指定に従い、隔離R13の第4世代以降に新規選出される4席のowner・workerが同一の細分日程に署名できるようにした。元外枠、Court反証とBond、通常処理100,000、一時Mass上限500,000は元の条件に従う。Mac ARM64の固定済みノードとCLIをビルドした。R13ネイティブコードで第3世代の4台分の保存状態を開き、同意0席・全台同一の通常受付拒否を再確認した。[ビルド証跡](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-final/build.json) · [4台分の旧契約の再検証](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-preparation/read-only-quote/baseline1975.json) · [隔離契約の規範](docs/rfc/0006-tb1-randomness-and-release.md)

### 第4世代TB1の採択結果と有償Claimの残件

隔離R13はblue 3,953／DAA 1,976で発効した。通常回帰312件、別実行した容量計測3件が通過。第3世代の実EXEC close（blue 4,322／DAA 2,160）は4台とも旧契約の日程で拒否された。第4世代は4件のKEY03を選択履歴に含み、先代の認可後のblue 4,622／DAA 2,310で成立。次の選択ヘッダーで4席のowner・worker署名、契約・予約・元取引が4台一致した。元のCourtに219,472、通常処理に100,000を取った条件付き照会は4台とも通過。blue 5,002／DAA 2,500は照会入力。新規Claimの受理はこれからの判定となる。[実EXECの旧契約](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen3-actual-close-quote.json) · [第4世代の署名](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-four-signed-contract.json) · [Courtの容量照会](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-signed-projection-blue5002-daa2500.json)

独立GC2では四つの候補日程が4台とも共有マーカー上限1で拒否された。ROLEの後まで待つ順序も最低2,010 DAAを要し、次HCRとCHOの期限を守れない。前置の4台での実照会と後置の必要条件証明を別々に保存した。台帳の8本は全てGenesis Bondで登録所有者と実出力のロック先が一致するものは0本。新規通常BondでDEAL2の4席を賄うには最低14,225,984,448,000 sompiの新規担保が必要。GC2向けの新規署名・送金・拘束は行っていない。Gate C成立が6時間の実測開始条件。最終候補のIBM試験・公開Fence・配備はこの隔離採択の対象外。[日程別の証跡](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-marker-actual/ordering-feasibility.json) · [4台の担保照合](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-gatec-bond-audit/summary.json)

保存点は第4世代のblue 4,967／DAA 2,483。前代の釣銭を使う通常4分割2件（各500,000 sompi）で新役務の手数料61件を準備し、先代の未使用6件は保全した。4台の再起動では、過去の同一ブロックを上限付き履歴照会で最後まで検証し、起動ごとに更新されるP2P識別子を各DB・RPCポート・署名鍵・ルートに対応付けた。PANEL（4,789）・EXEC（4,941）はそれぞれ全16件のREADYを選択履歴で確認。共同PREPARED取引はblue 4,966／DAA 2,482。直後の選択子がその192バイトの確定行を認証し、前後各4候補×4台の計32照会が同じネイティブ受付拒否となった。現在は4台同期、旧受賞320,084,650,080 sompi拘束、POSITION 0、新役務の未使用28件。正規EXEC closeは5,002で、受付・決済・6時間実測は未着手。[4台の保存点](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-parked-intake-checkpoint.json) · [PREPARED後の受付判定](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-marker-prepared/prepared-quote-summary.json) · [資金の選択履歴](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-service/funded-ordinary-four-peer-verification.json)

## 12月9日　隔離GC2PLAN6・TB1KEY05の条件付き役務

R13の次の未署名世代について、所有者・運用鍵4席のTB1KEY05と前任3/4席の後継計画署名により、新規受付の時間・容量条件を選ぶ。GC2PLAN6は七段階の上限48/16/16/16/3/1/1とOriginal・G14各1件に署名する。条件付きの搬送は実際の先行受理を必要とし、元期限内の具体的な候補の空きを都度検査する。保持stock、通常処理、既存ROLE・Court・固定予約を差し引く。後のDEALで同じ元契約を照合する。

固定101辺方式は最初+5、最後+205、受理+206以降となり、1親でも到達域に40連続のDAAを含めば10 DAA幅の4相すべてに交差する。全40の開始剰余と4つの保護相の160通りを算術で照合した。未署名の固定版試案は有効化していない。新方式で各候補の実際の残量を照合する単体回帰を追加した。今回のソースに対する型検査、実残量を伴う4台での消費と復元、Linux候補の検証、公開配備は別途実行証跡を要する。

GC2PLAN6は実Closeを根拠に独立再実行の開始DAAを凍結する。元の終了DAAとP2最大幅640 DAAを併用し、実証明書が選択枝で受理されるまでは署名を認めない。元幅640 DAAの場合は元開始を維持する。隔離4台の起動設定は共通の有償I16登録を採用し、独立SCHEDULE用の `palw_exec_schedule` は未設定である。

第5世代の署名済みstrideからの機械的な投影には追加の制約がある。EXEC cutはblue 5,682（上限DAA 2,864）、PANEL cutは5,730（上限DAA 2,893）。PANEL short-freezeの最速5,734の次は、既存ROLEのVSSとfreezeの予約が5,735から5,892まで連続してマーカーを持つ。予約を保護するとPANEL releaseは早くても5,893、certificateは5,894以降となる。保存点blue 4,622／DAA 2,310の後も観測済みの+0/+1交互進行が続く仮定では、5,893のDAAは約2,945～2,946となるため元上限に間に合わない。条件付きの契約では、実DAA・実先行受理・空き・元期限で成否を決める。この仮定値は新世代の実測ではない。[元の第5世代投影](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-marker-actual/ordering-feasibility.json)

## 12月9日　通常経路の統合と候補照合

納品元と指定作業ツリーは同一のGit親 `88501446af6a73820979581c89bbf532aecb8577` にあった。納品時点の相違は50パス。Rust 38パスについて、指定作業ツリー側の内容または不在を、実際のR13配布版の全入力記録に照合した。その上でGC2PLAN4納品分と今回の実装を指定ツリーに統合した。異なる時点の運用記録は履歴を残して統合した。

| 対象 | 通常経路と確認条件 |
| --- | --- |
| GC2PLAN6 | `palw gc2-plan quote --calendar-version 6` が元の選択親、役務上限、期限、担当、採択状況と署名対象を返す。受付時・資金拘束時に対象枝で再照合する。未成功終端、各段階の搬送元・支払、割当と消費を元の選択履歴に結ぶ。状態照会は `palw gc2-plan status`。 |
| TB1KEY05 / TB1KPF05 | 新しい隔離世代の4席と前任3席の承認を要する。EXEC・PANELのfreeze、short-freeze、releaseとcertificateは元の締切と実受理の順を検査する。候補の空きが足りなければ後の適格ブロックを待つ。 |
| 署名・担保 | PLANの支払と役務予算を拘束し、DEALでは4人のディーラーと4件のBond所有者の同意、選択枝の原本・残高・未拘束額を同じ遷移で検査する。未署名の見積りは支出権限を付与しない。 |
| 同じslotの有償Claim | 登録済みFOW1試行のOriginalを実容量で受け、選出された別席の再実行を経てG14を後続ブロックで受ける。Final・元Ticket・暫定受賞・独立Gate C・経済成熟・MOE3・POSITIONの状態を選択枝から照合する。 |
| 大型資料 | 元の認証成立点と4つのRoot、第三者による取得、未決Courtと共有資料の保全を接続した。6時間相当のDAA幅・発効点の採択表は空。実測と採択がそろうまで時間に基づくGCは閉じる。 |
| I16/I17 | 隔離profileの入力には `palw_common_duty` があり、`palw_exec_schedule` は `None`。I17の独立SCHEDULE・RateClock・ExecCreditはこの候補で発効しない。 |

4台の署名前照会と、受理済み予約の状態・実際のOriginal/G14受理ブロックを照合するドリルを追加した。MacのPython回帰は7件、StudioのNodeテストは205件が通過した。署名済み隔離ポリシー784 bytesの単独搬送を独立に再計算し、7段階すべてで通常予約を引いた各軸に1回分が入ることを確認した。特定枝の将来の空き、101回の実消費、Original/G14の実成立は4台で記録する。

候補の固定時点ではRustの型検査、新候補の実台帳・restart・reorg・IBD、Linux G09/G10、公開有効化と公開後のFinal・決済は未確認。対象commit、対象・features、ソース照合表と実行ログを同じ記録ディレクトリに保存する。 [候補の記録](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/conditional-plan6-source/verification.json) ／ [統合ファイルとSHA256](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/conditional-plan6-source/integrated-files.sha256) ／ [7段階の容量計算](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/conditional-plan6-source/policy-arithmetic.json)

保存済み公開testnet-12の連続565ヘッダー（12時間35分）では、末尾まで6時間以上を観測できた292窓のDAA増分は133〜137、中央値134だった。隔離4台の短い加速記録と異なる条件で採った同じ時期の重複窓であり、隔離契約の保持幅・発効境界は未採択。 [6時間の観測記録](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/conditional-plan6-source/trace-clock/observations.json)


## 12月9日　GC2PLAN6候補の検証と新規後継日程の認可

今回のユーザー指示は残作業の完了まで進めること。隔離4台のblue 4,967／DAA 2,483を再照会し、共同PREPARED、PALWとUTXO commitment、496,213 Bの状態原本、鍵と署名journalの一致を確認した。登録Bond 8本の実出力先を各登録所有者と照合した結果、GC2 DEAL2の既存適格Bondは0本であった。

ユーザーは成立する新規隔離日程と資金条件を前提に、通常Bond 4本の元本を合計14,225,984,448,000 sompiまで登録し、正規所有者・担当者による署名と責任拘束まで進めることを承認した。各席の元本は3,556,496,112,000 sompi。役務費と取引手数料は元契約の上限を用いる。実行の採証先は ../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-execution/ 。

型検査で見つかった共通後継計画commitmentの可視性をcrate内へ修正し、同じ検証計算を再利用した。その後に並行納品が更新されたため、途中の検査を現候補の証跡から外し、公開されたローカルcommit 98db3b7378b9a17bd9e877bc87dc3c6a38ee2295 の全11,576ファイルを照合した。固定候補のNode・CLI型検査は終了0、140.99秒、入力変化0件。Python回帰は595件中593件合格、2件skip。Macの実バイナリとLinuxの通常featureビルド・正規履歴再生を実行中である。

新規第5世代の通常投影ではPANEL cutがblue 5,730、short-freezeが最速5,734、ROLEの正Mass予約が5,735〜5,892となる。通常の観測済み+0/+1 DAA進行が続く場合、releaseの最速5,893はDAA約2,946となり、元期限2,893を超える。ROLE予約の算定は全署名区間を保持し、未使用期間もその区間として計上する。既存のrolling openingは680 blue／340 DAAのstrideで次世代を拘束している。

ユーザーは新規の未署名後継契約について、前任3/4席と新任4席の同意で衝突しない日程を選べる版の設計・実装・隔離採択・4台実動を承認した。既存第4世代の原本・期限・責任を引き継ぐ。正規の同意、同じ日程への3署名、選択枝と状態保存、通常CLI・Node、restart・reorg・IBDまでを一つの版付き入口へ接続する。現行候補の保存点復元とLinux再生はこの変更の基準証跡として扱い、最終候補を固定した後に影響範囲を再検証する。


## 12月9日　既定日程の通常経路統合・完了作業

ユーザーの「リモートデスクトップを使用して完了まで進めて」に従い、既定日程の統合、隔離4台の通常履行、最終Linux候補の更新・復旧を継続する。公開見送りは維持する。開始時のaab903c3cは日程ファイルを受け取って検査する版であり、RFC-0006/0014の既定規則・導出元結合は未接続だった。source-aab903c3c457の型検査は終了0。テスト用ビルドはSIGTERM終了(-15)、入力変化0、容量ガード発動falseで、回帰合格には数えない。98db3b7378b9のLinuxビルドと隔離再生controllerを比較基準として保全する。

| 統合単位 | 通常入口・責務 | 保存・復元と受入観測 |
| --- | --- | --- |
| 既定規則 | split_contract/default_schedule の有界候補生成・順位・通常容量検査。入力は認証済み選択親、元ROLE結果、profileと予約。 | 同じ親で4台のproposalとdigestが一致。候補枯渇は理由付き拒否。将来DAA進行や条件付き搬送を確約しない。 |
| 署名・受付 | Node/RPC/CLIが導出したproposalを新任4席と前任3席の同意へ結合。導出元が過去なら通常の認証履歴と祖先関係を検証。 | 400B openingにsource parent64B・rule8Bを加えた472Bの新規KEY06 proposalを保持し、保持枠へ課金。原本不一致・別枝・別規則・競合予約を拒否。 |
| 台帳・引継ぎ | 既存の共通鍵登録fold、可逆delta、HCR/CHO、通常workerを使用。 | 親・規則・openingの同一性、四同意・前任署名・予約を復元時にも照合。署名・曝露journalは巻き戻さない。旧契約の期限・責任は不変。 |
| 実動 | 既存第4世代の署名済みROLEを通常処理し、選ばれた後継で日程確認後に元許可内の署名・資金・担保を使う。 | 同一ClaimのOriginal/G14/GC2/Final/受賞/成熟/MOE3/POSITION、restart/reorg/IBDと保持期限。各工程の実ID・状態・digestを採証。 |
| 最終検証 | 全差分を統合・固定後、同一targetの型検査・対象回帰・Mac候補とnative Linux候補を直列管理。 | 同一最終commitの埋込み情報・SHA256、正規T12履歴・資産・未決責任、更新・cold restart・rollback。公開前判定と分離。 |

実装分担はscheduler/core、通常CLI/RPC/native履歴、KEY06符号化/保存、後続PLAN6運転準備。重いビルド・鍵/資金・4台時計・台帳は主担当のみ。新たな既定規則の数値は隔離候補の探索規則であり、実測済み・公開採択済みと扱わない。開始時の4台はblue4967/DAA2483、state496213Bで一致。既存第4世代の正規EXEC closeをblue5002/DAA2500で観測し、4台とも有償EXEC0件。署名済みROLEへ続行する。実行証跡は `../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/` と `plan6-held-fleet/completion-default-*.log` に保存する。


## 12月9日　default-schedule実運転と独立Linux検証の担当確定

ユーザーは「進行中のdefault-schedule側に実運転を一本化し、このセッションはLinux検証と照合を続ける」と決定した。実運転担当が日程採択、署名、資金、4台の時計と配備を管理し、独立検証担当は確定した候補のLinux G09/G10と選択履歴・実装の照合を進める。

比較用400B日程版17b3c66a41a65e6a59d7152138b286e657b046c9は、通常コードとテストコードの型検査が終了0、Python回帰595件が全件合格した。型検査後の8対象のRust実行テストは、実運転担当へMacのビルド資源を渡すためコンパイル中に停止した。実行済みRustテストは0件。source変更0件、終了-15、ログとキャッシュを保存した。[型検査・回帰の記録](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-native-validation/)

472BのDefaultScheduleProposalを独立照合したところ、TB1SCH06の保存側に対しnative scannerが400Bを読む不一致を確認した。静的な根拠、該当ファイルのSHA256、修正対象と保存・巻戻しの3回帰を記録した。新Bond準備driverについても現在親での受付再照会が必要な箇所を記録した。修正後の確定ソースと実行結果で解消を判定する。[独立照合](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-held-fleet/external-default-independent-review.md)

第4世代のEXEC close、ROLE freeze、short freeze、release、assignment certificateの実source bodyを全4台で照合し、ROLE各段階の受理が元の期限内にあることを確認した。blue5259／DAA2629で、旧Original・G14・GC2の10種類の台帳prefix、受賞拘束、市場、POSITIONと保全UTXOが比較基準に一致した。[選択履歴と既存責任の照合](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-held-fleet/gen4-selected-readonly-5259-bebf5a9c10a7.json)

Linuxは前身98db3b7378b9a17bd9e877bc87dc3c6a38ee2295の通常releaseと正規T12履歴を比較基準として検証中。G09/G10の最終判定には、default-schedule担当が固定した最終ソースの配布用Linuxバイナリを用い、578本体、564受理群、7資産状態、cold restartと旧版バックアップからの復旧を再照合する。

### 既定日程候補の固定前確認（隔離・未署名第5世代）

- 98db3b737 基準の隔離4台で既存第4世代を通常経路で継続。EXEC close は blue 5002/DAA 2500、ROLE freeze は blue 5212/DAA 2605、ROLE release/certificate を元期限内に受理し、第5世代割当 1733a011…719747 を選択した。
- blue 5259/DAA 2629 で時計を保持。4台の選択ブロック、PALW/UTXO commitment、全499527 Bの状態が一致（状態SHA256 9e21a1b38824460df2bb6c50092565d70dc2e86ab4103c49dfa5530cf1e81a0f）。4台の鍵・署名journalの別々のinventoryを取得。証跡は release-followup-20261209/default-schedule-execution/gen5-before.json。
- 同割当の鍵4行・鍵状態点4行・同意4行・日程・共同権限・容量予約の計15行が全4台で未登録。adoption-intake-exact-keys.jsonを根拠に、隔離採択の最初の割当とDAA2630を規則IDへ結合。署名済み旧契約へ遡及しない。
- 472 B proposal（導出親64 B、規則版8 B、opening400 B）をNative導出・CLIレビュー・署名・受付・保存・復元へ統合。Native wireのTB1SCH06 scannerも472 Bへ揃え、完全消費・短い入力拒否の回帰を追加。
- 通常Bond登録の既存署名/受付処理を隔離profileで利用できるよう接続し、チェーン同一性・入場入力・loopback endpointの検査を追加。新規Bond登録はまだ実行していない。
- 新KEY06の手数料は旧652062 sompi上限を超える見込み。実パラメータ/入力/出力を使う署名前見積りを追加し、全4入力を確認してからproof/journalへ進む。上限の変更・第5世代の署名・送金は未実行。
- 17b3c66a41a6旧手動日程snapshotの型検査は合格したが、test buildはSIGTERM終了(-15)。未実行回帰を合格扱いしない。以下の統合候補について型検査・Rust回帰・バイナリ作成をこれから実施する。
- 公開testnet-12への配備・Fence発効は保留を継続。


## 12月9日　既定日程589の検証状況と公開入口の照合

12月09日 17時01分 JST時点。固定候補は `589e9b456b707654ef71ad34deac70f3c2425479`、treeは `89847a623733ddf5a1cd597b1ee33b64c96f6f00`。全11,579入力の一致を確認した。通常コードとテストコードの型検査は終了0、306.3秒、入力変化0件。ML-DSA対応OpenSSLを使うPython回帰は595件全件合格、skip 0件。Rustの実行回帰はテスト実行ファイルを生成中で、実行合格の判定は未取得。候補589の通常Linux releaseもビルド中で、同候補によるG09/G10は未実施。 [型検査](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-native-validation/cargo-default-589e9b456b70-typecheck-20261209T072603Z.result.json) ／ [Python回帰](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-native-validation/independent-default-589e9b456b70-python-regressions.json)

比較基準 `98db3b7378b9a17bd9e877bc87dc3c6a38ee2295` はnative Linux x86_64 muslの通常releaseを完成し、正規T12のDAA24,338から24,620までを照合した。保存点の1本体と通常投入577本体、564受理群、6carriage、7時点の全型付き資産インベントリが一致。cold restart後も578本体と564受理群が一致し、953ファイル・6,548,965,088 Bの旧バックアップからの復旧で元のPALW・UTXO・EVM commitmentを再現した。旧版更新前、候補更新後、候補cold復旧、旧版backup復旧の4起動はすべて正常終了。最終状態の26 Bond、83 Claim、84段階別Court、194 Panel責任、既存POSITION等を比較した。開いたCourt sessionは0件。 [G09/G10総括](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-linux-preflight.LVNfgU/published/native-records/g09-g10-summary.json) ／ [全gate結果](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-linux-preflight.LVNfgU/published/native-records/historical-gates.json)

公開入口のsource照合では、589のKEY06既定日程とGC2PLAN6は、隔離Devnet-1の固定profile・履歴anchor・第5世代assignmentに結び付くことを確認した。通常Linuxの公開T12履歴検証が覆う範囲は既存台帳の保全と更新・復旧である。次期機能の公開採択には、公開network/genesis/profile、最初の未署名後継cohort、発効条件を通常Node/CLI・署名・受付・復元へ接続した候補を固定し、その候補の実行結果と配布digestを照合する必要がある。DAA2630は隔離採択の値。公開Fenceの判定は保留を継続する。 [公開入口と検証範囲](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-held-fleet/candidate-589-public-entry-scope.md)


Linux候補589の実行状態は [継続更新する現在状態](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-linux-preflight.LVNfgU/default-589e9b456b70/canonical-current-status.json) に保存する。16時41分JSTのビルド開始、実Cargoプロセス、source照合、資源推移、再生・復旧の実行段階と各receiptへの参照を含む。転送完了時の記録には、その時点の実施状況と観測時刻を保持している。


### 既定日程589のRust実行回帰とテスト前提の修正

12月9日、589e9b456b707654ef71ad34deac70f3c2425479 の9対象のRust実行回帰を完了。選択1,248件中1,231件合格、8件失敗、9件は既存のignore指定。テスト用コンパイルは終了0、2,275.52秒、入力変化0件。証跡は plan6-native-validation/regression-summary-20261209T080907Z.json。失敗を含むため、この候補の実動用Macバイナリ作成・4台切替には進めていない。

失敗8件の原因を照合し、テストの前提だけを修正した。日程保存・復元3件は、永続化されないcohort censusのgenesis時cacheとcold復元時cacheを同一視していたため、fixtureを通常carriageの復元済み状態から開始し、完全state一致に加えてcarriage全bytesの一致を確認する。GC2 cursorの合成fixture1件は、意図して持たないOriginal・progress行まで完全route復元に要求していたため、不完全routeの拒否を明示し、対象Cursorの復元・apply・undo・replayを確認する。既存のsource走査2件はtests moduleの正確な境界へ、所有stateの走査1件は実際のfold・walkへの委譲先へ追従させた。Court容量1件は、既存責任と入場料を十分に賄うテスト元本を用意し、未拘束元本の前提も検査する。通常の受付・資金・期限・復元規則は緩和していない。

修正したテストを含む次候補を固定し、型検査・Rust実行回帰・配布用binaryの同一性を再確認する。589のLinux検証は比較証跡として継続し、最終候補の代用とはしない。隔離4台はblue5259/DAA2629のまま、新しいKEY06署名とBond登録は未実行。KEY06手数料についてはユーザーが各657962 sompi・4件合計2631848 sompiまでの増額を明示承認済みで、署名前の通常見積りを必須とする。公開配備は保留を継続する。

## 2026-12-09　添付版からのT13向けRFC改訂

本記録はZIPコメント8d90d1434e25561c10eee22490fe66d9e0c30bec、ZIP SHA256 5b4d581e23ea0b6da652ed2038c3b130b1a9988a2af54708cc2cee67d6eade51の添付コピーに対する文書作業。稼働Mac/Linux、進行中のT12運転、GitHub最新状態の照合・変更をしていない。

RFC-0001を全EVM PQ認可・共通suite/owner台帳・専用BFT暗号更新・独立復旧・費用とblock包含・移行/IBD・受入17項目へ改訂した。RFC-0020を削除33項目・共用/歴史区分・監査索引・T12安定/T13移行・受入11項目と最終8ゲートへ改訂した。対応原則・関連RFC/ADR・索引を同期する。規範詳細はT13実装仕様案であり、公開発効値の採択を行っていない。

静的所見は共通PQ部品とEVM受付が既存、公開EVM PQとUTXO V2は未発効、T13 preset未導入、MAD2通常票の両署名/汎用suite切替不足、ML停止後の有償復旧carrierの接続不整合、PQ smart account内の旧EC session残存。対話roundのdispatchは残っており、未使用との一括断定はしない。

今回の変更は文書のみ。Rust/Solidity実装変更・物理削除、コンパイル、実台帳・4台実動、暗号投票、鍵操作、公開配備は未実施。文書構造・参照検査と添付前後の比較結果を納品のvalidation.jsonへ記録する。元資料に存在する欠落リンクを成功で覆い隠さない。

- 認証済み4 Bond後の同じtreasury changeから、Original用5件×5,000,000,000=25,000,000,000 sompiを通常walletで配置。署名前にnative unsigned quoteとwallet selectionを検査し、各実手数料250,000（計1,250,000）。owner/worker各12出力への通常分割2件も完了（各500,000）。供給者2口・provider1口を含む既存目的と上限を維持。
- 続く同一treasury change chainからGC2のserviceBudget/planFee/dealFee/ordinaryC1へ各5,000,000,000（計20,000,000,000）を独立配置。4件の通常手数料合計1,000,000。全9配置と2分割の選択を4台で確認。GC2 serviceの実支払いはこの時点0、101 unit×5,000,000の505,000,000は予約予定容量で、支払い完了数ではない。
- 最終資金head: blue5329/DAA2664、block `3f1c7989174cbc3e89673834f8dbfe6ade1103a6b6d9777a43960db8de7fa64c49075fa2c82bcdfd5cb6310ee7175e44c3c264d364487f60b3434ed56f4362a5`。`ordinary-gc2/run/dedicated-funds.json` SHA256 `b4d752a3a94c9aaf2531fd30f4aca68011dfd0363d2df183b9ed172f9a57cf3e`。`generation5-studio-staged.json` SHA256 `a17ee350ffd02341aacbcd5f726bed3e6e087727fb62156e0dcd3dbb907dc9dc`。
- worker stagingのpublic-key導出はOS既定LibreSSLがML-DSA-87非対応で一度停止。既存OpenSSL3をPATH先頭に指定して、保持済み設定との一致を確認し再開・完了。鍵や署名の置換は行っていない。以後の通常Python操作も同じOpenSSL3を使用。
- Gen5 VSS reviewでEXEC/PANEL/ROLE全4holder各16custody、61 fee entriesと実node起動後読込み、native日程を確認。最初の実PREPAREDで停止する通常 ready-prepared を開始。EXEC close5584を越えない。
- native source照合により運転順序を明確化: 通常5workerは並行動作し、PostFinalのFinalはG14後、deferred awardは実Final後に作成可能で、GC2 7段完了待ちは不要。観測順は **G14→Final→award→GC2→settlement** とする。owner openingの実DAA DからlastFinal=D+64、awardはmin(D+320,実Final+256)であり、Original保管期限/quote期限と混同しない。既存expiry/quoteを延長せず、Final/awardは短い有限edge予算と実candidate DAAで確認する。
- この時点でowner opening/Claim/Final/award/settlementは未成立。公開配備/Fenceは保留。


## 2026-12-09 20:27 JST — T12 残実装（公開 KEY06/PLAN6・有限後続Work・I17）

最新の依頼は T12 の3件の残実装であり、T13 と未採択の600秒/6時間・Autonomous Mining Network提案は対象外。公開配備・有効化は保留。隔離4台の時計・署名・資金・ノード制御は、ユーザー指定により切替を開始した既存担当へ統一し、本セッションはソース実装・独立検証を行う。

編集前の11579入力は `default-schedule-execution/t12-remaining-implementation/baseline-inputs.json`（SHA256 a11cbc603bbd31732c81a63f5507bae2339bf308f0e04a8a84cf17af9d0c0d3c）に保全。元のHEAD/indexを変更せず、既存差分を保全する。`source-bc45dc21e16b` の作業コピーにfreeze後の変更を検出したため、比較の根拠は保存済み入力manifestと各ファイルの編集前bytesとする。既存bc45成果物の試験結果を今回の未ビルド差分の成功証拠にしない。

| 受入対象 | 通常入口・保存/復元 | 担当・試験準備 |
| --- | --- | --- |
| 公開 KEY06/PLAN6 | 明示的なPublicActivationV1、通常override parser、正確なpredecessor、通常Node内4-source bootstrap audit、認証されたpublic-rules row、GC2 profile RPC/CLI照合 | linux_readinessがcore/復元/startup、rootがParams/identity/validation/RPC/CLI。基点で実在する共通ROLEの未署名後継を要求し、初回共通ROLEと公開KEY06発効を段階化する。数値既定値は追加しない。 |
| 有限後続確認Work | 既存mine-paid-series、有限manifestと先行jobのassignment、対象Original/Claimのnative受賞・成熟、署名前gate、署名済み義務のresume、通常のP2/PLAN6/DEAL2 funding quote | isolated_readiness。未許可の鍵・支払元・fee・参加者を作らず、容量不足はnative診断で停止。 |
| I17 | 既存SCHEDULE/RateClock/rank-pairを維持、GC2の初回native成熟から一度だけExecCreditを発行、元receipt/ownerのrestore検証、delta undo | schedule_review。既定None、期限・報酬・Court条件は変更せず、既成熟workへのbackfillなし。 |
| 通常資金照会 | wallet quote-send（公開入力だけ）、wallet send --quote（選択枝・入力・capの再照合）、native massと共通選択器、pagerの進行/重複検査 | root、schedule_reviewが独立レビュー。native署名済みbuilderとの一致・overflow・stale/capの試験を追加。 |

現行P2のtargetはweight2、必要work6/depth2なので、3本以上の相異なる後続認証Workと2つ以上の後続EXECアンカーが必要。新規逐次openingの対象と後続3poolの最小保持量722311588 bytesは固定671088640 bytesを超える。これは実装で上限を迂回する根拠にならない。旧契約・資産・責任・署名journalと元期限を保全し、profile容量/資本/公開日程は別の明示決定を要する。根拠は独立material addendumとpeer-review。

現在はソース実装・静的レビュー・試験準備。全差分を統合して具体的な対象を提示するまで、今回のCargo/check/test/rustc/候補buildは開始しない。AGENTSの本Goalの明示ビルド許可規則に従う。公開・隔離の実運転権限は追加しない。


## 2026-12-09 — T12残実装の統合・静的確認完了

[今回の実装記録](T12_REMAINING_IMPLEMENTATION.ja.md) に、通常公開設定のprepare／inspect、Node内4-source監査、有限後続Workと資金quote、I17、保存・復旧、ビルド後の試験入口をまとめた。T13と未採択の600秒Final・6時間Court・7日無人運転は含めない。公開配備・Fence有効化は保留し、実運転の主担当は利用者が指定した既存側のままである。

- 公開経路は通常featureから到達するPublicActivationV1、正確な前任Params、同一プロセスのnative bootstrap監査、KEY06／PLAN6、可逆public row、retained Originalのscopeを接続した。設定の型・構成・親・rule・費用の変更を検査し、発効前のidentityを保つ。オフラインCLIのbounded読込と完全override保存、起動前のdrill/keyring混在拒否も統合した。
- 後続Workは実際のtarget Original／Claim／Awardと実assignmentを固定し、native first maturity・実決済・POSITION保存則を確認する。saved registrationを先に復旧し、Waitでも元期限を確認する。型付きcustodyで終端を判定し、元Awardのgross・LP・Miner配分と実reserve debitを報告する。
- 全jobの元fee・supplier inputと、後から準備されるPLAN／DEAL／C1／service入力を公開情報だけで照合し、跨る重複を新規署名前に拒否する。欠けた将来の公開ファイルは前提条件として返し、署名済み義務のresumeを遮らない。
- I17のGC2 first maturityからの一回発行、restore・rollback、public rowの実読取り費用を統合した。既定Noneと旧read boundは維持し、backfill・expiry更新を行わない。
- normal walletのunsigned quoteと再照合は、既存のnative ML-DSA-87脚本長・fee/mass・UTXO選択・拘束を使う。署名前のcap、overflow、繰返しpagerと重複outpointも検査する。

### 検証状態と保存証跡

統合Rust差分 **73ファイルのRustfmt parse-onlyが全件成功、処理前後のbytes一致**。記録は `t12-remaining-implementation/consolidated-parse-only.json`、SHA256 `9ec9d3df15e268df71905e1056b51986f877dd6668e4c361c6c01b0f314c9d89`。これは型検査でもRust回帰の実行でもない。

独立した静的レビューは、公開API／normal startup／通常CLI、mutable predecessorの推測拒否、24個のfallible override呼出し、retained Original5箇所、held-history9箇所、Params／Args／cfgを照合した。全入力の整合と具体的な型・引数・featureの未接続は見つからなかったが、コンパイラによる検証は未実施である。

- 公開37-file handoff: `linux-public/handoff-20261209T115815Z/handoff.json`、SHA256 `37f519c0e363988ea072080b891258aacbb38f1e0bd3996e72e75a63aafc3d40`。
- 後続Workの最終peer review: `follow-on-cross-review-20261209T115748Z/review.json`、SHA256 `686acd1466b7813ca2903e19cd2b569fa77ddbef403c42c7b5bef635c7f09bff`。
- 外部からのpaid_registration PostFinal boundsとCourt testは独立に保存・レビューして保持。open2781の全58 expiry、funded171745の厳密一致、raw Court予約を保つ。legacy market-floor経路の維持もソースで確認し、外部変更を自担当作成や実行済み試験として数えない。
- 基準は保存した11579-input manifestとimmutable `git show bc45dc21e16b:PATH`。基準時点で既に異なるPLANSは元HEAD＋保存済みbaseline patchから復元する。元HEADに未登録のPUBLIC_RELEASE_REMAININGは今回の追加節だけを除いたbytesが基準SHAと一致することを確認して別保存した。全before SHAを照合する。freeze後に変更されたreference作業コピーをbeforeimageにしない。
- レビュー用の全入力manifest・今回patch・before／after copies・diff whitespace checkは [review-candidate/review.json](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/t12-remaining-implementation/review-candidate/review.json) に集約する。ソース固定commitと配布用成果物は未作成。

今回のCargo/check/test/rustc/候補build、新差分でのLinux replayと4台実動は **未実施**。bc45の過去の回帰とLinux G09/G10成功は比較基準として保全し、今回の合格値に読み替えない。公開profile／DAAの採択、実際の4 DB監査、現行640 MiBでの新規順次target＋3確認pool不足の解決、実決済・restart・reorg・IBDはそれぞれ残る判定である。

全実装と試験準備を上記の具体的な差分へ統合した。次はAGENTSの明示許可条件に従い、当該ソースを固定して、通常featureの型検査、対象回帰、隔離互換、必要なMac／native Linux Node・CLI候補と正規T12履歴の更新・復旧を主担当管理で一括検証する。公開・隔離の署名、送金、時計、運転担当の権限はこの検証許可へ含めない。


## 2026-12-09 21:12 JST — 隔離Gen5の承認済み2ファイル候補 4a8c8821b579 とMac検証開始

利用者の明示回答「この2ファイル差分を次の固定候補として、Macでの型検査・対象Rust回帰・node／CLIビルドを開始してよい」を受領。対象はPostFinal quote preflightの承認済みv3差分だけであり、並行して進む公開T12残実装・FastFinal600の差分はこの候補に含めない。公開testnet-12配備とFence発効の保留は継続。

- 固定commit `4a8c8821b579f6b3d5dd4318402ccc41d832e693`、単一親 `bc45dc21e16bc110792a96fb3c28e9d124d7dcfa`、tree `a795232dd7b696ab91a1ac11abb80e5a5d7e6199`。差分は `misaka/apps/cli/src/paid_registration.rs` と `consensus/core/src/palw_gc2/court_schedule.rs`（追加試験のみ）の2件。承認patch SHA256 `bb110036950b4ba2946cc8f510a484aee26a2ef73b4777742a1243609756fa2c`。
- 既存のcleanな旧02aed worktreeをGit tree archiveと元manifest照合で保全して再利用。worktree総数103を維持し、main HEAD/indexと作業中FastFinal sourceは不変。固定source `plan6-native-validation/source-postfinal-4a8c8821b579` はロック済み。全11,579入力が `postfinal-preflight-build-20261209/candidate-inputs.json`（SHA256 `42c30e73470a34edfda8a54d6c83a48718907298d3ed27200a477ef5ab9f9d5b`）と完全一致。
- Git commit metadataは既存build scriptで通常branch／detached／linked／packed refs／更新／期待値不一致を検証し、実checkoutが40桁commitを正しく出すことを確認。`postfinal-preflight-build-20261209/build-commit-preflight.json`。
- 2026-12-07の容量整理許可に従い、用途終了した旧Mac release core中間物8件を各path・inode・size・mtime・SHA・lsof・compiler idle・現行node/native helper依存と照合して整理。現行成果物・debug cache・DB・鍵・journal・モデル・証跡を保全。実空き26,626,011,136→29,861,666,816 B。`capacity-eight-core-deletion.json`。運転保存下限24,719,239,750 Bを検査中も維持。
- 型検査を2026-12-09 12:11:48 UTC（21:11:48 JST）開始。`cargo-4a8c8821b579-typecheck-20261209T121148Z.json`、同`.log`／`.resources.jsonl`。同じtarget cache、既存features、debug profile、flags、`-j2`を維持。完了結果は未確認。以後は旧完全名1,248件＋追加9件を別集計し、node／CLIを同じ固定sourceから作成・commit／SHA照合する。
- 4台はblue5564／DAA2781で同一head、synced、mempool0。旧bc45実行中、owner opening／Claim署名はまだ無い。新候補切替前に歴史的KEY06・担保・資金・PREPAREDと4台全状態／journalを照合する。歴史receiptを新binaryの値へ書換えず、明示的な移行receiptで接続する。

固定source・回帰・ビルドの証跡ルート: `../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-native-validation/postfinal-preflight-build-20261209/`。型検査・回帰・ビルド・稼働切替・Gen5 Final／受賞／決済は個別に判定し、未完了段階を成功扱いしない。

### 4a8c8821b579 続報 — 型検査合格・同一対象のRust試験バイナリ作成中

Mac型検査はexit0、318.1秒、固定HEADと全source input不変。結果 `postfinal-preflight-build-20261209/cargo-4a8c8821b579-typecheck-20261209T121148Z.result.json`、log SHA256 `d586b7f13274e638ce7c9f8e45789724533e25d7946bd0273741850556cf652a`。12:17:09 UTCに旧候補と同じ9target/featuresの `cargo test --locked --offline --no-run -j2` を開始。旧完全名1248件（pass1239/ignored9の選択集合）を維持し、新9件を別実行・集計する。回帰実行とnode/CLI完成はまだ未確認。

運用側の署名済みFinal/award期限ガードを、native sourceと分離した既存3 Python fileへ適用。元のreaderを共用し、全edgeで元lastFinal+1／実Final後min(lastAward,F+notice)+1を既存上限とのminで検査。独立native10file照合・純粋36件境界試験・旧slot計算5値の一致を確認。適用記録 `postfinal-preflight-build-20261209/operations-deadline-application/applied.json` SHA256 `22edeea70694ba02453c28c300aa000a8b1117aba76c7c26308fb6cb7c054308`。native候補の2fileと署名済み契約・期限・clock・nodeは不変。旧KEY06から新候補へのtransition v4は別途独立レビュー済み、実artifact/4台reopen receipt待ちで未適用。


### 2026-12-09 22:01 JST — 4a8c8821b579 全9対象のRust回帰合格、Mac node／CLI作成中

固定2ファイル候補の全対象Rust回帰を完了した。旧完全名1,248件は **1,239 passed / 0 failed / 9 ignored**、今回追加9件（CLI8＋consensus-core1）は **9 passed / 0 failed / 0 ignored**。重複を除く選択総数1,257件、合計 **1,248 passed / 0 failed / 9 ignored**。全9targetの実Cargo test artifact・登録test名・実行log・binary SHAを接続し、source／全11,579入力／HEAD／試験binaryの前後不変を確認。集計 `postfinal-preflight-build-20261209/regression/summary.json` SHA256 `765e8a02daac6c82213b17c13baddcf74b40db960303a1897264daf7a3b3c76b`。

試験コンパイルはexit0、2,359.4秒（controller計測）、log SHA256 `cfd6e3c9b6514c5445ad18c894b78e904c23c2c52d458e57b51ed1ad2623cd4c`。続いて12:59:47 UTC（21:59:47 JST）、同じ固定sourceからMac node `misaka-rfc12-private-node` とCLI `misaka` のbuildを開始。`cargo-4a8c8821b579-binaries-20261209T125948Z.json` とlog/resources/time、既存features・debug cache・-j2・容量下限24,719,239,750 Bを保持。ビルド完了・固定artifactのfull commit照合・4台切替・新規Claimの成立はこの時点では未確認。

切替driverは独立レビュー／pure9件合格に加えてMac上の限定read-only host probe（旧launcher＋4listenerのPID/argv/cwd/public環境、clock bytes、stale permit、directory fsync）を実施し適合。`switch-driver-readonly-host-probe.json` SHA256 `28c235b89ef0b56b56e43f12bf3b3cc83b6c5c1d81cb1e52549dd70f6b7b81c1`。このprobeによるnative/RPC/停止起動/clock/署名/送金はない。公開testnet-12/Fenceの保留を継続。


## 2026-12-09 JST — POSITION初回決済の容量経路を実装

利用者の「Remote Desktopを使用してPOSITION配分まで成立させるための容量問題の解決の実装完了まで」に対応した。基点は `88501446af6a73820979581c89bbf532aecb8577` と作業開始時の統合ソース。今回の実装は [T12_POSITION_CAPACITY_IMPLEMENTATION.ja.md](T12_POSITION_CAPACITY_IMPLEMENTATION.ja.md) に整理した。

| 仕様 | 実装入口 | 保存・復元と試験準備 |
| --- | --- | --- |
| RFC-0014・0020の明示capacity | capacity_v1、Params/identity、CLI prepare/inspect、private node | 既定None、元identity保持、exact unsigned親、capacity行codec、undo/reapply |
| RFC-0014の旧新共有予約 | winner_clock、exec_registration、shared_phase/calendar、winner service fold、shared_supply | 旧period/phase・期限・需要を固定、gcd/lcm、8/16相、dealer対向2枠、全資源合算 |
| RFC-0011・0014のP2需要 | gc2_panel_v2 booking、paid_registration | 実foldと同じpopulation計算、fault二重加算防止、未確定typed pending |
| RFC-0014の有限後続確認 | follow_on_capacity、follow_on、miner_series | 同一親合算、future下限と確定需要分離、署名前guard、既存signed resume優先 |
| RFC-0014・0020の元cohort scope | split_contract/default_schedule、gc2_plan/deal、selected_history/lifecycle | KEY06規則版2、原source DAAと実世代、旧policy継続、node/local fingerprint、旧履歴互換 |

作業開始baselineは11,590入力、SHA256 `aefab338f8b6b9f1fab5b97d5fc3889571e32f33d1ee4e9c1f551d281b6664c4`。今回の37 RustファイルはRustfmt parse-onlyを全件通過し、解析前後bytes一致。これは型検査・回帰実行の結果ではない。対象差分の `git diff --check` も確認した。全証跡は `../t12-capacity-implementation-20261209/` の `consolidated-parse-only.json`、`candidate-arithmetic.json`、`review-candidate.json`、`implementation.patch` とbefore/afterへ保存する。

保存済みnative観測に基づく4pool＋旧保持量は743,682,296 B。1 GiBの例はstockに余地があるが、全4pool新clockの8相/10,240 DAA案を、先に旧R11で成立したtargetへ流用するとverification・markerが不足する。旧targetを保全する16相/32,768 DAAの例と、旧4相2件の全6組合せ＋新16相3pool＋dealer2枠の回帰ソースも準備した。算術はTB1/dealer等の全需要と実搬送機会のnative判定に代えない。

capacity値・adoption親・発効DAAは未採択、既定None。現在の4台、キー、送金、署名journal、時計、旧予約は操作していない。公開T12の配備・Fence、最小検証GC2・600秒・6時間Court・7日運転の別作業はこの差分の実証と混同しない。他担当による文書更新・既存2ファイル候補の検証は保持した。

次は今回の具体的な固定入力を対象に、通常featureと隔離featureの型検査・関連Rust回帰・必要なMac Node/CLIの一括ビルド許可を得る。AGENTSがcargo check/testを含めて明示許可を要求し、4a8c8821b579の2ファイル許可は今回の37ファイル差分を含まない。実native quote、同一Claimの成熟・MOE3・POSITION、4台restart/reorg/IBDはその後の結果として記録する。

## 2026-12-09 RDC納品のソース統合

公開preの8003df0f8、固定Gen5受付修正4a8c8821b、公開T12残実装、POSITION容量実装、最小検証GC2／CCU／無人運転の開発ソースを、codex/rdc-integration-20261209へ統合した。公開T12とPOSITION容量はレビュー済みのbefore/after原本とファイルSHAを照合して取り込んだ。開発ツリーの原資料はcodex/rdc-minimal-ccu-snapshot-20261209に保存した。規範本文は公開preの自然当選・平均600秒・モデル別target・CCU虚偽申告拒否を基準とする。

重なるParams・fork表示は公開GC2と隔離の各capabilityを保持した。有限後続Workの元の署名前検査を維持し、無人運転側の署名journalと期限切れ記録を接続した。既存の4台、DB、鍵、署名journal、承認済みビルド入力は変更していない。

統合版の型検査・Rust回帰・バイナリ作成は未実施。旧候補の試験結果を統合版へ引き継がない。容量値の採択、native quote、実決済とPOSITION配分、公開配備・発効は個別判定を維持する。


## 2026-12-10 JST — 最小検証GC2・CCU・通常無人経路のソース統合

対象は `codex/rdc-integration-20261209`、基点HEAD `c9dfe91db1a66615bd4e34980598cab93c96586d` の未コミット差分。利用者は `PALW_MINIMAL_GC2_COMPLETION_DECISIONS.ja.md` の5項目と `PALW_MINIMAL_GC2_FEE_SETTLEMENT_DECISION.ja.md` の実費・Panel 5%精算を明示採択した。既存T12/P2の容量工程と、新規Jobの版付き最小検証を分離して実装する。

仕様節→通常入口→保存／復元→試験準備の対応は [PALW_MINIMAL_GC2_IMPLEMENTATION.ja.md](PALW_MINIMAL_GC2_IMPLEMENTATION.ja.md)、常駐workerの設定と署名権限は [PALW_MINIMAL_GC2_WORKERS_IMPLEMENTATION.ja.md](PALW_MINIMAL_GC2_WORKERS_IMPLEMENTATION.ja.md) を正本とする。RFC-0007/0008/0009/0011/0013/0014/0015/0016とADR-0014/0015に採択内容を具体化した。新しい公開preset・発効値は設定していない。

今回の主要接続は、元BFT開示のCanonical CCU・model target、本人署名operator/control snapshot、元Jobの料金・責任・実UTXO、FFEXE002とFastExecBound、独立二役の実VSSと再実行、実供給からの6時間、局所虚偽CCU反証から本人lot回収、Court確認済みWork、実Final起点の発行前成熟、MNRISS02のC−U実出力とpayer一回精算、元authorityに拘束した無人workerである。新sourceのsubsidyに旧carveを重ねず、通常feeと旧sourceは元規則を保つ。I17、新EXECの実一回消費、0額報酬と元expiry、旧G14 anchorを作らない新Finalの復元も接続した。

静的確認はrustfmtの `--emit stdout --config skip_children=true` によるparse-onlyと、前後SHA256、git差分形式、参照先の存在確認。**型検査・Rust回帰実行・候補build・ノード起動・実鍵署名・実UTXO操作・4台実証・commit/pushは未実施**。過去の682件等の成功を今回の差分へ流用しない。

package・feature・toolchain・target・既存cache・対象回帰と候補binaryを [PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md](PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md) に準備した。AGENTSの明示build許可はこの固定差分についてまだ受けていない。主担当の最終source manifest・全変更Rust parse・リンク確認結果は、同文書の固定記録とcheckout外の `rdc-implementation-completion-20261209T142505Z` へ記録する。

### 上記固定版の主担当確認

2026-12-10 02:08 JSTのcode固定。差分192ファイル、Rust173ファイルを重複なしでparse-only確認し173/173成功・前後SHA256不変。`git diff --check` 終了0。非MarkdownのGit可視10,979入力を収めた `source_manifest.json` のSHA256は `3e8cf21dc7e58943083a7c90f1cd25a447bf5b4b357c51dc33a1670c92a5bad9`。codeの検査後は実装記録・検証範囲の文書だけを更新した。型検査／試験実行／candidate buildは未実施のまま。詳細と全ファイル一覧は `PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md` の固定記録へリンクした。


## 2026-12-10 — 同一Claim実決済までの実行依頼

利用者の今回の指示「remotedesctopを使用して同一Claimで実決済まで完了して」により、既存P2の所有者不一致修正の統合、必要な固定候補の型検査・回帰・Mac node/CLIビルド、既存隔離4台の後続世代・適格Panel・共有容量の照合から同一ClaimのFinal・受賞・経済成熟・MOE3・POSITION配分までを実施対象とする。旧契約の署名済み期限・責任・既存DB・鍵・journalを保全する。公開配備・Fence発効は別工程とする。

合格条件は、同じ実ClaimのID・元Original・Ticket・Award・GC2認証・成熟根拠・実決済・POSITION増分を4ノードの同一選択点と実UTXOへ結び付け、二重発行・二重支払いがないことを通常経路で確認すること。未採択の容量候補は全共有需要の実native quoteを通してから隔離用に固定する。

Start integration HEAD: 50862a107bfd5fa7a923e1f4d6dfffb1dc58f3c0 (clean). Applied the reviewed owner-rejection patch and native fixture tests sequentially. Six source files affected. Original main checkout, fixed 4a artifacts, and four running nodes preserved. Evidence: ../rdc-same-claim-settlement-20261210/. New minimal GC2 profile remains disabled for this existing-P2 run.

Build scope: integrate owner rejection (six source files) and allow the existing Bond Capability handler through the paid-devnet command gate (main.rs only). Preserve devnet/network/loopback/pinned profile validation. Validate full integrated source; use existing Rust 1.93.0, debug cache, EVM, private-integration-clock, paid-devnet, -j2, debug=0, incremental=0, RUST_MIN_STACK=67108864. Main controls all compilation and isolated operations. Source/build evidence and results distinguish P2 from disabled minimal-GC2 profiles.

Candidate 9330efebd typecheck failed with 53 diagnostics in core (77.23s, unchanged source, disk guard not triggered). Resolved shared integration compile causes: duplicate canonical Policy resource traits, missing exhaustive native resource traits, state visibility/imports, config parameter and borrows, exact outpoint tuple map keys, non-Copy error reuse and descriptive quote error conversion. No acceptance thresholds, signed terms, or live state changed. Full failed log and per-review patches retained in evidence.


<!-- c462db653 historical work log follows. Current adopted behavior is described by the later integration entry, not by superseded intermediate proposals. -->

## 2026-12-09 FastFinal600Court6hV1・無人循環の実装

基準は `bc45dc21e16bc110792a96fb3c28e9d124d7dcfa`、開始時clean。branchは `codex/autonomous-fastfinal600-court6h-20261209`。既存単一worktreeで、主担当が設定・状態統合・RPC・文書、profile担当が登録/時計/反復乱数/搬送、autonomy担当が常駐処理/資金/再開、Court担当が終端/GC2 consumer/物理回収を編集する。元RFCパッケージ、過去証跡、鍵、DBを保全する。

| 規範 | 通常の入口と変更 | 保存・復元 | 試験 |
|---|---|---|---|
| RFC-0004/0006/0014 | fast外側登録、cycle/round、native close/Original/Final、Params | 元署名、profile identity、予約とslot | F01〜F05 |
| RFC-0009/0011/0015 | Court sweep、GC2認証/確認/EXEC credit/市場retry | compact終端、原資custody、apply/undo/replay | F06/F09 |
| RFC-0018 | archive-release v2とmanaged heavy copy GC | selected/finalized証拠、tombstone、旧参照 | F07 |
| RFC-0019 | holder排他lease、unsigned quote、Intent/Signed outbox、有限再送 | 元outpoint、累積予算、非巻戻しjournal | F08/F10 |
| RFC-0020 | 同じ候補の統合、対象回帰、4台、長期試験 | manifest/digest、選択状態、実支出、実占有 | 24h/72h/7d |

### 新契約に必要な接続と発見事項

- 事前の登録集合/資金intentを、それを含む外側登録IDや後から導く予約IDに自己参照させない。元offer/lease/intentと、受理済みclose/source/reservationを明示的に結合する。
- carrierのelapsed msと絶対cycle時計を混同しない。同じoriginと採択されたmonotonic V2時計、checked conversionが必要。
- 既存CommonVssEpochの3用途だけではROLE内の反復cycleにならない。v2の同意/計画codecだけでも不十分で、資金・容量予約、VSS/Ready、秘密channel、全reader、常駐workerまで接続する。
- 決定的permitにはprior authority、実費用、一回性、header/body、fork-choiceの接続が必要。現ROUND/heartbeatのPoW検査だけを外さない。
- 未解決Courtの時間切れでburn/slashしない。既発行資金、既成立役務権、第三者のcommit済み確認を保全し、新規成功効果を止める。compact拘束資金をspendable cashと数えない。
- source policyのDAA窓が新しい4時間の申立権を切り詰めないこと、releaseと復元境界が資料回収前に成立することを確認する。

### ビルド許可と進捗

ソース、仕様、試験準備を進めている。既存AGENTS.mdには途中のcargo check/testを含む明示ビルド規約があるため、この大きな変更の型検査を段階的に行えるよう、ユーザーへ本作業限定の許可を質問した。回答前にコンパイルを実行しない。対象はkaspa-consensus-core、kaspa-consensus、kaspad、kaspa-pq-validator-core、misaka-cli。公開配備・実資金操作を含めない。

コンパイル、実ノード、実支出、6時間実回収、連続7日は未実施。新profileのnative readinessは未接続条件を理由付きで拒否する。後で各判定を実証した範囲だけ更新する。Mac Studioの空き容量はこの段階の観測で約25 GiB。重い検証前に既存キャッシュと必要空き容量を照合する。

### 2026-12-09: intermediate compilation explicitly authorized

The user explicitly authorized the necessary intermediate type checks, targeted regression tests, and candidate builds on Mac Studio for kaspa-consensus-core, kaspa-consensus, kaspad, kaspa-pq-validator-core, and misaka-cli. This task-specific authorization overrides the full-implementation-before-build ordering for these checks. Public deployment and real fund operations are excluded. Root serializes Cargo against the existing target cache; each pass freezes and records the dirty development overlay and expected full HEAD. Compilation is not evidence of operational acceptance.

### FastFinal600 development verification pass 01

- Mac Studio authorized intermediate check, baseline HEAD `bc45dc21e16bc110792a96fb3c28e9d124d7dcfa`, overlay source digest `85c0e182b92ea6e84db4717cfe43590d4bdc329ff9dd63d80c55584a1d974b5c`; metadata preflight and existing build-script Git fixtures exited 0.
- Exact Cargo command/flags/environment and all-input manifest: parent directory `cargo-fastfinal600-check01-20261209T110741Z.json`, `snapshot-fastfinal600-01.json`. Existing cache reused, locked/offline, jobs 2, EVM and existing private/paid test features preserved.
- `cargo check` for the five authorized packages exited 101 after 72.19 s: wrong exported wire macro path in new CycleTerms and one missing borrowed hash in Court. No source changed during the check; disk guard did not trigger. These are compile failures, not regression or operational results.
- Next overlay fixes those errors, binds the explicit Court policy, adds native lease admission and real BMR1 holds, exact saved hold pointers, authenticated clock sweeping, replay/restore validators, global carrier slot uniqueness, runtime retirement tombstones, journaled existing fee adapters, and a typed native service-income reader.
- Unfinished integrations remain repeated native VSS/Ready/EXEC/PANEL, deterministic native header admission, funded ms Court supplier consent, automatic fee selection from proved income, and ordinary timed all-copy GC orchestration. The activation gate remains closed. Neither a seven-day run nor any public deployment has been started.

### FastFinal600 development verification passes 02–05 and funded job integration

All five authorized packages were checked together, including libraries, binaries and test source, with the same locked/offline feature set and existing target cache. Each pass used an exact manifest and full-HEAD build-script preflight. These were type checks; no Rust test was executed in these passes.

| Pass | Source digest | Elapsed | Exit | Finding and correction |
|---|---|---:|---:|---|
| 02 | e9c5bd2c35aebde708bfd95323cf647b17488b0907e4924a95ed0ab5ddafb2de | 67.17 s | 101 | Private SchedulePlan import and missing borrow of sealed lease admission corrected. |
| 03 | f87bc2056bb45a96aa64d40d02e075d5510343c919f59e42de7786a094136ba6 | 102.13 s | 101 | ML-DSA verification-key construction corrected to the actual fixed-array constructor. |
| 04 | c6081b5af0c5d55e29e08aced2bccb1b5bc76a4e6b9e963bcbdc82a75b68d0a1 | 107.34 s | 101 | Four ReadyFees tests used the old signature; updated to native locked-principal-aware fixtures and added the locked-input refusal case. |
| 05 | 6e3d00c570f8427e8201a7b5193d5f592541d5c72504218c2bcaffa7d6fea790 | 172.39 s | 101 | One lease fixture omitted exposure and another unrelated fixture contained it; both corrected. Main package artifacts progressed, but overall check failed. |

Source changes during these checks: zero. Disk guard: not triggered. Evidence is outside this checkout under the parent directory, in snapshot-fastfinal600-02.json through snapshot-fastfinal600-05.json and the corresponding cargo-fastfinal600-check02 through check05 JSON/log/result files. This dirty development overlay is not a distribution release and does not change the embedded base commit.

The next integrated source adds a signed, finite JobOffer before randomness: separate input-owner, reward-owner and fee-payer ML-DSA consents; actual native reward reservation; an exact locked Original fee UTXO; bounded job/cycle and Court service capacity; and explicit selected-anchor and resource commitments. Real EXEC adopts the already held reward reservation atomically, preserving its original allocation epoch, acceptance DAA, liability and day/burst clocks. It does not release and re-reserve. Tests cover unchanged principal/clocks, exact apply/undo, duplicate handoff, and changed quote refusal.

Original source publication and ordinary UTXO payment are distinct. A source must carry a sealed exact funded proposal. The ordinary mergeset path permits only that exact signed transaction/input through the PALW fee lock, retains independent DNS/escrow restrictions, and forces full script validation. Only actual accepted native spending creates the paid receipt; Final and new success effects require that receipt for the same offer/claim. Late unused proposals expire without pretending to have paid.

Recurring v2 BGW preparation now has native queue-derived independent EXEC/PANEL round references, actual selected-clock phase cuts, bounded tagged public and Ready records, undo/restore verification, and exact serialized stock charging. Root connected its ordinary QF1 update, before-cursor advancement, delta replay and snapshot restoration. Fresh tagged EXEC close/certificate and the normal resident secret exchange/producer are subsequent integration work. Deterministic authenticated header transport remains a separate unfinished requirement. Activation stays closed.

New Court booking and owner consent preserve old signed DAA liabilities while adding separately typed absolute-ms duties. Exact proposal/paid receipts, compact rights and heavy-payload release remain separate. The shared managed-archive engine is connected to the resident holder, but complete copy inventory and actual six-hour physical reclamation are not yet demonstrated. Signed protocol packets now persist intent before the first randomized signature and the exact complete funded packet before publication, including crash refusal on a bare intent.

Public deployment, real-fund transactions, a new multi-node operational run, and the continuous 1,120-cycle acceptance run have not been performed.


### 2026-12-09 最小検証GC2への方針修正とFinal間隔600秒の維持

ユーザーが採択したG14 1席＋独立Gate C 1席、600秒開始周期、6時間公開反証へ変更する。追加指示「Final間隔600秒保証は維持する」に従い、正規Native Finalの初回・隣接・末尾空白を含む最大600秒を受入条件に維持する。指定元RFCが作業中に更新されたため確認し、ユーザーから「最新版の周期ごとに1件選出・target比較なしを基準に実装する」の明示回答を取得した。途中の自然当選・難易度調整案は新版に採用しない。

指定元の採択節を候補の既存RFCへ反映し、関連ADR・PRINCIPLES・GOALSを同期した。20 RFC／20 ADRを維持。元checkoutのHEADと14文書のSHA256、今回の文書遷移差分はcheckout外 minimal-gc2-revision-20261209/source-manifest.json と adopted-policy-transition.patch に記録した。旧署名済み契約と過去の試験結果は変更しない。

- 新規登録と選出: 固定した適格集合から1件。新版はtarget比較をせず、元Claim・登録・集合・独立乱数・選出の証拠を結ぶ。検証失敗時の同周期繰上げは行わない。
- 再実行: G14と独立Gate Cの別運営者が各1回完全再実行する。両承認の暫定receiptと既存SuccessFinalの経済効果を分離し、未採択consumerのcredit・確認量を発生させない。
- 公開反証: 両承認と認証済み供給条件を満たしてから6時間。適時に受理された未決事件、供給義務、証拠不足、回収を保全する。旧草稿の5時間30分強制終端・6時間強制削除を新版で用いない。
- 回収: 新ArchiveReleaseはversion 3。実native解放証拠と選択／確定枝の一致、復元境界を確認する。RPCはpublicRefutationWindowとpayloadPinsを返し、絶対6時間TTLのretentionDeadlineMissを除去する。容量超過では新規受付を抑え、解放可能な旧資料のGCは続ける。
- 検証: 24時間144周期、72時間432周期、7日1,008周期。Final600秒超過・空集合・役務不足・搬送遅延を失敗母数から除外しない。実支出可能な受取資金の次仕事への再支出を別に確認する。

未完成の決定的header-grant草稿2ファイルはSHA256を保ってcheckout外 fastfinal-superseded-drafts-20261209へ移し、新profileの必須fieldと未接続module exportから外した。既存のPoW検査・既定presetは変更していない。Final600秒の受入条件を外す変更ではない。実搬送を含む最大間隔の証明・実測は未完了である。

check05は終了101で、修正対象のtest fixtureの型不整合を検出した。check06のsource固定preflightは成功したが、別Goalの同一targetでCargoが動作していたためrunnerが開始前に拒否した。別Goalのプロセスは停止しない。現在の方針修正を統合した後に新しいsource manifestを作り、すでに許可された対象型検査・回帰・候補ビルドを直列で実施する。現段階の新版は実ノード・7日無人運転・資金循環の合格を報告するものではない。

### 方針修正チェックポイント07の実装範囲

追加した palw_minimal_selection_v1 はtargetを持たないOriginal署名形式、有限・正規化候補集合、集合固定後の独立乱数、空集合又は一件選出、同周期の結果改変拒否を扱う。順位は事前固定の集合・round・seed・Claimから導き、公開後に変えられるcertificate／carrier IDを順位入力にしない。palw_minimal_review_v1 はG14とGate Cの別domain署名、元選出・Original・WorkKey・4 roots・結果、固定候補順、別operator/control group、元期限を照合する。これらは構造・署名・純粋計算の実装であり、native受付の完成ではない。

新しいOriginalのnative受付、CLAIM・G14・Gate Cの独立した証明書、資金付き役務lot、運営者支配の認証issuerは未接続である。minimal_selection／minimal_reviewのnative境界は、実証拠がなければNone、偽の新namespace行やdelta・snapshotは拒否する。公開供給開始も保持署名から発行しない。新profileのactivationと通常workerはこれらの不足を明示して署名・処理開始前に待機する。読み取りAPIや暫定receiptだけで新Native Final・credit・経済効果を作らない。

Courtは公開窓の半開境界と未決pins、旧契約互換、実native解放を前提とするArchiveRelease v3へ修正した。現段階のPublicWindow receiptだけの保存行は、未接続の供給issuerを補えないためlive・delta・restoreで拒否する。managed GCはcapacity超過でも解放済みの別Claimの回収を継続する。ここでのadmission flagはhot inventoryの有限上限であり、物理空き全量・次job予測・全backup copyの容量証明ではない。

Final600 monitorは独立観測evidenceと実native First Finalを分け、初回・隣接・末尾空白、重複、時計逆行、停止、reorgを有界に記録する。旧経路のlive tipで初めて受理されたFinalだけを認証し、古いFinalの歴史照会で現在のgapを埋めない。新版のactual Final readerと独立observer artifact接続は未完了であり、通常progressはnot_observedと原因を表示する。

新規回帰は選出5件、2席承認／順位3件、偽native承認1件、Final monitor7件と通常待機1件、Court境界・pin・偽window・復元・GC等を準備した。実行結果は未取得。担当3名が編集を止め、主担当が型検査用のsource07を固定する。Rust静的parseとgit diff --checkは成功、今回の規範節から35個の文書リンク先ファイルを確認した。公開運転、7日受入、実資金再投入の合格は未取得である。


### 2026-12-09: CCU・モデル別自然targetへの追加採択

ユーザーは最新版RFC-0013 §10の実装を指示し、確認への回答で「今回の最新版RFCを優先し、自然当選・平均600秒に変更する。Final間隔600秒の上限保証は撤回する」と明示した。前節のtarget-free周期一件選出とFinal600最大間隔はこの新規版では撤回する。旧試験・過去の判断記録は書き換えない。16正本文書のSHA256と20文書の同期差分は checkout外 minimal-ccu-revision-20261209/ に保存した。

さらにユーザーは次の更新規則を採択した。認証済み完了窓の時間L msと一意当選数Nについて、N>0は floor(現在target * L / (600000 * N))、N=0は事前指定の一回増加上限へ進め、共通上下限と一回の変動比で制限する。時計・履歴不足では更新せず理由を残す。空振り・供給不足の時間を除外せず、将来の新規登録だけに適用する。観測窓・初期値・上下限等の公開具体値と発効は別途決定する。

型検査08〜11はいずれも終了101、Rust実行テストは未実施。全実行でsource変化0、容量guard未発動。08は21.03秒（digest965a65e8…f135）、09は72.23秒（8c3117c8…db2）、10は67.29秒（cdf3c200…e33e）、11は126.67秒（558eee04…355c）。NativeHeapへの新署名・資金proof列挙、参照/値と型導出、不要な未接続旧草稿の除去を行った。11の残りはnative fee pathのimport2件とprivate field読出し1件で、importと読み取り専用getterへ修正済み。再検査はCCU統合とsource固定後に実施する。ログ/result/snapshot-fastfinal600-08〜11は親ディレクトリに保存。

現在の実装分担は、共通checked meterとMAD2登録をprofile担当、両席CCU署名と局所Court帰責をCourt担当、通常workerと有限複数slot/再開をautonomy担当、広幅target/報酬式・native snapshot・共有fold/restoreと文書を主担当とする。基準HEADと単一worktreeは維持。新profileの公開preset、実資金操作、公開配備、7日受入試験は開始していない。

### 新規Native接続を完成させるための具体的判断案（未採択）

RFC-0011/0009/0015が残している運営者境界、公開供給の開始根拠、暫定Workのconsumer条件には、native issuerの入力となる規則が必要である。AGENTS.mdの「未規定のプロトコル・合意経路・経済制度の追加禁止」に従い、未採択のまま役務や報酬のauthorityを発行しない。以下は実装候補であり、ユーザーの採択前に有効規則と扱わない。

1. 運営者境界案: operator鍵と実Bond所有鍵が同じcontrol-group宣言へ同意し、選出前に固定する。同一operator、同一Bond所有者、同じ登録済control-groupの兼任を拒否する。別鍵による隠れた同一支配を暗号学的に否定できたとは主張せず、虚偽申告は具体的署名・所有権証拠による事後Courtの対象とする。モデルBFTへ新しい運営者選出権限を与えない。
2. 公開供給開始案: 元Claim/四Root/モデル・入力・仕様/必要資料範囲を固定した公開Manifest、元本付き供給同意、有限の公開要求・反証保護枠、事前固定した取得検査の正規native成功を揃えてから6時間を開始する。資料そのものは通常P2Pで共有する。限定検査の成功を全byteの常時取得証明とは呼ばず、適時の未履行供給事件は報酬・lot・資料を保全する。検査の選択法・数・応答機会・bytes等は明示profile設定とする。
3. consumer案: 新版の暫定承認Workは、公開6時間終了かつ適時の未決Court/供給義務の全解決までは後続確認・ExecCredit・合意weightへ0として扱う。その後も元の認証・成熟・一回性が成立した用途だけへ一度付与する。旧契約、既成立第三者権利、独立して成立した正規役務の支払権は保全する。運転資金はこの待機期間と未決分を別途賄う。


### 2026-12-09: Native境界3案のユーザー採択

前節の3案をユーザーがすべて明示採択した。運営者は選出前のoperator鍵・実Bond所有鍵の支配グループ共署名で判定する。公開6時間の起算には両席一致承認、固定した資料Manifest、資金付き供給同意、有限の公開要求／反証枠、事前固定した取得検査のnative成功を要求する。暫定Workは6時間と適時未決事件の全解決まで後続確認・ExecCredit・合意weightへ0とし、解放後も元の用途別条件・一回性を確認する。旧契約と独立した役務支払権を保全する。検査数・時計／期限等の公開具体値と発効は引き続き未設定である。

難易度native履歴の並行レビューでは、最大Job CCUの申告値依存、欠落／重複観測、時計の自己整合のみの検査、容量不足が通常foldを失敗させる経路を修正した。最大CCUは承認済みmeterと当該Jobの実登録geometryから再算定する。実Originalのimmutable CCU/clock receiptと窓を双方向照合し、同一Claim・受理点の重複を拒否する。新snapshotは同deltaの実cursorと受理点へ結合する。保持容量不足は固定長の保留状態とし、closed ownerへの新snapshot配置を拒否する。旧観測がある時刻と同じ時刻で保留窓を閉じない。これらの型検査・回帰の実行結果は次の検証記録で確定する。

既存PostFinalPolicyは正の最大報酬予約を要求するため、その条件をquote段階でも明示拒否理由とした。実Jobのfloor結果が0になる算術は維持し、実決済時の0原資は旧positive Awardを捏造せず新版の一回終端として接続する。予算枠の解放と、実UTXOの返還・支出可能性を区別する。

### 2026-12-09: 5パッケージの型検査15 成功（native接続の実装継続）

- `cargo check --keep-going --locked --offline -j2`、対象 `kaspa-consensus-core / kaspa-consensus / kaspad / kaspa-pq-validator-core / misaka-cli` の `--lib --bins --tests` は exit 0。機能 `kaspad/private-integration-clock,kaspad/evm,misaka-cli/paid-devnet`。
- 記録: `../cargo-fastfinal600-check15-20261209T151108Z.result.json`。102.29秒、終了時空き 28,500,713,472 bytes、検査中 source 変更なし。事前 source manifest digest `163fc23753105aadc4fa67eea468f28c1a6f2d3bd76caeea8d9c76787feb418a`。
- 12〜14の型エラーは各記録に保持。Hash64型、強い履歴参照、非標準Errorの変換、テストfixtureの新しい任意項目を修正した。テスト実行、native有効化、公開配備、無人運転合格を意味しない。
- 凍結を解除し、採択済みの運営者宣言、3用途VSS/EXEC、独立2席、資金付き公開資料検査、6時間終了と未決事件保全、CCU決済のnative経路を接続する。

### 2026-12-10: ユーザー指示による実装途中のローカルcommit

ユーザーの「ここでcommitして」に従い、現在の差分をWIPチェックポイントとして固定する。今回のcommitは実装完了、全差分のコンパイル成功、Rustテスト合格、native有効化、資金循環・7日無人運転の合格を示さない。

- 採択済みの基準は自然当選・平均600秒、モデル間は事前固定したモデル別target、同一モデル内のJob差は共通meterによるCCUと報酬原資で調整する。最大Final間隔600秒とtargetなし周期一件選出は撤回済み。
- 型検査15はその時点のsource digest `163fc23753105aadc4fa67eea468f28c1a6f2d3bd76caeea8d9c76787feb418a` で対象5パッケージのlib/bins/testsを確認しexit 0。その後の差分は今回まだ型検査していない。Rustテスト実行・新候補ビルド・新しい実ノード試験は未実施。
- その後、採択済みの運営者宣言、EXEC/G14/Gate Cの3用途publication、Originalの保持資源境界、署名済みreview期限、公開資料policy、正確なCCU報酬と未使用予約額解放、0原資の一回決済記録と既存MOE3決済への接続を追加した。通常入口・native issuer・復元・consumer・worker間の統合は途中であり、未接続のAPIと有効化拒否を含む。
- 次の作業は、actual EXEC close/registration履歴、複数自然当選を含む検証集合、独立2席のnative承認、資金付きManifestと取得検査、公開反証終了・未決保全、実Finalと経済consumer・通常resident処理の接続を完了し、同じ固定候補で型検査・対象回帰を実行すること。
- 既存の検証ログ、source manifest、旧草稿の保存分はcheckout外の親ディレクトリに保持する。秘密鍵・DB・署名journal・モデル資料・ビルド成果物はこのcommitの対象に含めない。
- 今回の操作範囲はローカルcommit。push・公開配備・実資金移動・ノード運転は行わない。

保存直前の静的確認では、`consensus/core/src/palw_state_v2/minimal_review.rs` が宣言する `admission`・`finality`・`rows`・`funding` の対応モジュール4件が未作成であることを確認した。このチェックポイントは現時点でコンパイル可能ではない。型検査15の成功を今回のcommit全体へ適用しない。ユーザー指定の時点を保存し、未作成部分の実装は後続作業として残す。

## 2026-12-10 JST — c462db653の統合と後継世代の通常無人経路

利用者の「remotedesctopを使用して完成まで続けて」に基づき、`ce47982d7fff2f604847af5e3d3f02a024a16575` を統合先として、`c462db6536933345487c9575643fed273b23ea16` の未完了マージをこのworktreeで継続する。元90競合のbefore-imageは `../rdc-c462-completion-evidence-20261210/initial-unmerged.tar.gz` とGitの元commitに保全した。先の5package中間検査許可と同一Claim完了依頼、および今回の継続指示に基づき、必要な統合版の型検査・関連回帰・候補build・既存隔離4台実証を主担当が直列管理する。公開網の配備・Fence発効は別工程のまま。

`c462db653` のminimal_review v1草稿は、統合先にある元Job v2／最小GC2 v4の完了実装と同じschemaではない。未作成4moduleを重複して作らず、元候補snapshot、独立役務、既存Final所有権、固定料金、実供給起点6時間、確認Work、C−U発行とI17一回性を保つ。過去節のtargetなし一件選出、Final最大600秒、旧未接続草稿、旧検査結果は歴史記録であり、今回の採択規則・合格証拠として用いない。

| 判定 | 統合で扱う通常経路 | 現在の証拠と残作業 |
| --- | --- | --- |
| 元契約とminimal_review | native Original、snapshot、役務割当、実lot、Final所有権、料金・保存復元 | source統合中。統合候補のコンパイル・実受理は未確認 |
| 複数当選 | 同一周期のClaim×役割allocation・current・replay、bounded enumeration | 回帰source追加。実行前 |
| 0額 | 元dueで未発行予約の解放とexpired dispositionを同一deltaへ記録 | 通常expire_deferred_awardsのreplay/revert・二重解放拒否回帰source追加。実行前 |
| 世代移行 | 認証済みROLE後継と鍵、元8署名CycleLease、EXEC/PANEL準備、次Job | 有限policyの通常worker生成・署名交換・再送とsource/currentの照合を接続中 |
| 同一Claim | 承認、資料実供給、6時間反証、Final、決済、後続確認Work | 同一隔離4台での自動受理をこれから観測。旧候補の成功は転用しない |

600000msは開始周期であり、自然当選件数やFinal成立の毎周期保証ではない。完了は同じ隔離4台が世代をまたぎ、手動Job投入なしで後続の採掘と確認Workを実受理した証拠で判定する。署名済み期限・責任・既存DB・実鍵・署名journal・Court資料を保持する。新規公開profileや未認証authorityの値を推測して埋めない。

### 統合検査05後の通常起動・モデル提案の接続（2026-12-10 JST）

統合dirty overlayのcheck01/03/04/05はすべてexit 101であり、合格扱いしない。check02は共有cache lockでCargo開始前に止まり、検査結果を持たない。check05は8packageのtestsを対象に287.98秒実行し、source変更0、HEAD不変、容量guard停止なし。log SHA256は `649436de805c82554fbd1964a3ffd5b1d6a8f4f9452244f4bb91f484d3c03265`。既存sealed admissionを外から変更せず、test leaseの元容量をseal前に設定するfixtureへ修正した。workerの有限範囲・Outpoint比較・ML-DSA公開鍵の固定長・test初期値を実際の型へ合わせた。署名対象の列順や残高・期限の条件は緩めていない。

今回の起動接続はprivate archival nodeだけを対象とする。既存DBの全marker factory出力を検証済み旧Paramsと照合し、cold validation後の実accepted native point/root/採用履歴を同じopaque witnessで確認してから、旧marker全bytesをimmutable intentに残して新markerへatomic replaceする。再開時もdirectory fsyncを完了し、旧設定への巻戻し・別descriptor・wrong adoption anchorを拒否する。新markerが実台帳採用の証明になるわけではなく、actual first active childの受理を別に確認する。pruned activation importの対応を主張しない。

同じstartup witnessからaccepted headerとselected clock cursorを照合し、元のprivate clock bounds内でprocess clockを復元する。clock command fileは書き換えず、通常worker開始前に復元を完了する。processor未開始をtransitionalとする通常worker用readiness predicateは、このcold startup専用境界では使用しない。durable import stable/flags/epoch、既存anticone完了API、cold native historyの検査は維持する。

新CCUモデルは、実登録TIR/decoderと採択meterからwork/graph/ruleを導出し、通常のMAD2 proposal・HEX64・MWACCU01の3carrierを個別funding・事前Mass見積り・実native opening markerへ結ぶ。旧BFT YESを新モデルのauthorityへ読み替えない。既存 `prepare-mad2-model-proposal --output-packet` と `MISAKA_HEARTBEAT_MAD2_PACKET` のatomic local publicationを使い、個別RPC送信は3carrierの同block受理を保証しないため拒否する。heartbeatのreviewed parentはGC2 SecurityParentを返す既存semantic APIで照合する。

13fileのpending patchと8fileの型修正を統合し、21fileのparse-onlyとgit diff --checkは成功した。証跡はcheckout外 `../rdc-c462-completion-evidence-20261210/` の `pending-application01.json`、`root-check05-fixes.json`、`ccu-followup-application.json`、`root-integrated-startup-ccu-parse.json`。新snapshotで統合型検査を続ける。Rust回帰、固定candidate build、同じ4台のnative adoption/restart/世代越え/6時間Final/後続確認Workは未実施で、未設定の数値profileを推測して有効化しない。実DB・実鍵・署名journal・clock/permit・fleet processはこの実装作業では変更していない。

## 2026-12-10 JST — upstream integrationの履歴の取り込み

以下は別integrationブランチの ce47982d7..a614342e3 の保存済み作業記録である。そこに記された旧候補の検査・回帰・実機結果を、このc462統合候補の合格証拠へ転用しない。既存のc462統合記録、失敗ログ、未実施の実機gateは上記のまま保持する。

Further integrated typechecks advanced through core, validator and remote crates; repaired one public ML-DSA library call and explicit path-module resolution, then 13 consensus diagnostics involving configuration references, complete outpoint keys, Hash64 iterator values, source-context accessor, sibling reader visibility and template carrier borrowing. No protocol/authority/threshold changes. Obsolete prior-day local consensus/core .rlib/.rmeta objects (53 files) were verified idle/unopened and removed under the existing 2026-12-07 cleanup authorization; all executable artifacts/native dependencies/DB/keys/journals preserved. Free bytes 27,927,638,016 to 35,323,564,032, receipt ../rdc-same-claim-settlement-20261210/obsolete-intermediate-cleanup.json.


## 2026-12-10 JST: fixed P2 settlement candidate compilation and capacity admission

The current user requested isolated same-Claim actual settlement through POSITION. The held four DBs remain at blue5565/DAA2782 while preparing a single reviewable candidate; no public deployment or Fence is in scope.

Resolved integration build errors in RPC session ownership, CLI retained owner arrays, explicit Hash64 imports, wallet quoted-send compatibility and canonical outpoint ordering, CLI argument Debug derivations and error diagnostics, holder payer identity, holder helper visibility and task-join error propagation. The last preliminary --tests check reached all production targets and stopped only at a test mock using an outdated pruning-import result type; that mock now uses the canonical alias without changing assertions. Earlier failed checks and immutable source manifests are retained in ../rdc-same-claim-settlement-20261210.

Normal GC2 PLAN/DEAL funding admission now recognizes the exact active capacity descriptor policy ID and SharedSupply, requiring the original service quote. Existing legacy policies, enrollment cutoff, cohort/source/consent checks are preserved. Five pinned-native-fixture regressions cover absent/early capacity, modified canonical fields, stock mismatch, legacy/cutoff compatibility and cohort separation. This is an implementation connection, not capacity adoption.

Next gate: clean fixed-head --tests check, frozen historical1257 selection plus explicit supplemental tests, native owner tests with the held5565 fixture, and Node/CLI build. Runtime switch and collateral/authority actions remain gated on actual successful receipts. Prospective16phase/2GiB ten-attempt funding/capacity evidence is outside the source; exact native parent/ROLE and combined quotes are still required before adoption.

The clean414ae check reached the later CLI library test target and exposed an exactly duplicated post_final_quote_bounds_tests module. Compared both complete module bodies before removing only the second copy; all8 unique names and assertions remain. The failed immutable check is retained. The separate rdc-wip-c462-merge worktree is compiling on the Mac; this task will wait for compiler/cache availability without stopping that unrelated build.

The full working-revision --tests check passed: cargo-p2-test-fixture-fixed-check-20261209T203423Z, exit0,102.33s, no source changes or disk-floor stop. Fixed2 public-key array copies in minimal operator signature fixtures and explicitly initialized the3 absent inactive fast-job/review transfer fields in2 EVM fixtures; every assertion remains unchanged. The changed operator/EVM fixture modules are added to explicit supplemental native selection. The build controller records and rechecks the exact held5565 native fixture environment/manifest for owner execution, preventing a fixture-less pass from satisfying runtime gates.


## 2026-12-10 Same-Claim settlement: ordinary retirement and exact capacity review

The user authorized completing settlement of one immutable Claim on the existing isolated P2 fleet. The fleet remains held at blue5565 / DAA2782; no Claim settlement, key generation, retirement, replacement collateral or capacity activation has occurred in this step.

- Added the ordinary Bond Retire command to the existing paid-devnet CLI allowlist. Network, loopback, owner, native retirement, fee and retained-liability checks stay in the ordinary implementation; withdrawal is not enabled by this change.
- Added bounded read-only `getPalwFenceSchedule` view `gc2-capacity-adoption-review-v1`. It reads the actual native selected-parent poststate for the next candidate, binds its inner state root, native virtual clock and current unsigned successor, and optionally invokes the unchanged native capacity adoption predicate. The existing selected-parent carriage view is one block older and cannot be relabelled as the current anchor. No synthetic child, manual state override or activation is produced by the reviewer.
- Added five native regressions for actual source point and root, no mutation, all unsigned-component barriers, actual candidate clock/window and detached ROLE selection.
- Corrected the follow-on job-limit regression fixture: it omitted the follow-on goal and therefore selected the legacy 4096-job limit while expecting the 64-job follow-on limit. The corrected fixture supplies valid public role inputs and checks acceptance/rejection at 64/65 and 4096/4097. Production job limits and confirmation-work rules are unchanged.

Validation before these changes: clean bf0778e9f7f6c5309838ed2c16afdb7858eb9c82 check and nine-target test compilation passed; historical native selection passed 1239 baseline cases plus9 postfinal cases with9 pre-existing ignored tests. Supplemental tests retain five failures in the new public activation path because public T12 has native width180 while that path's shared calendar requires width10. Removing the native guard or changing the public fixture would conceal the incompatibility. The isolated P2 width10 path is the task scope; public activation remains absent and public release is blocked. The whole supplemental suite is not reported as passing. A separate CLI supplemental failure exposed the fixture issue fixed above.

The source and test preparation below are not evidence of settlement. Next: fixed-source check, affected native regressions including the retained baseline, actual owner-rejection fixture and CLI preflight, candidate node/CLI build, same-profile four-node recovery, ordinary participant replacement and later capacity admission. Keep original signatures, Court material/obligations and custody intact. Evidence lives in `../rdc-same-claim-settlement-20261210/`, including `public-width-blocker-isolated-scope-assessment.json` and `capacity-adoption-review-draft-v1/manifest.json`.


## 2026-12-10 JST — 後継鍵とROLE公開の自動継続を追加確認

利用者の今回の完了条件は、同じ隔離4台でROLE後継選出・鍵認証、次EXEC/PANEL、次Job、実Original、後続確認Workの実受理を通常workerだけで連続させること。開始時点でHEADは `b4a0fadfb15e2578f07eafc280f101228a21f454`、元90競合は0件であり、a614342e3e1fの既存統合差分と未コミットのCCU見積り変更を保持した。

読み取りレビューで、通常workerから新任TB1KEY06を作る入口、および未知の後継assignmentへ有限の権限でROLE公開carrierを送る入口が不足していることを確認した。既存CycleLeaseやJobの署名を鍵登録権へ流用せず、元Bond所有者と運用鍵が同意する用途別・有限のlocal authorityを追加する。既存ML-DSA-87 keyset、nativeのROLE結果・既定日程・元担保検査と通常payer経路を再利用する。新規鍵や合意ルール、無期限の署名・支出権は生成しない。

`integrated-check07` は別Goalの候補ビルド待ちでCargo未起動・子プロセスなしを確認し、主担当が当該待機PIDだけ停止した。理由は上記通常経路の修正を一括統合してから検証するため。既存候補ビルド、DB、鍵、journal、公開網は操作していない。証跡は `../rdc-c462-completion-evidence-20261210/check07-queue-cancellation-successor-fix.json`。

| 完了条件 | 実装入口と保持 | 必要な検証 |
| --- | --- | --- |
| ROLE後継鍵 | `successor_exchange`の有限owner/worker mandate、元native lineage、同一assignment/seatのdurable署名 | 別owner/worker・用途・lineage・日程・期限・上限を拒否、同一bytes再送、再起動/reorg後の署名lock維持 |
| 後継ROLE公開 | 既存funding/outboxに有限purpose tokenを接続 | 未署名/権限外assignment・費用超過拒否、旧fixed fee rowsを維持 |
| 4台のnative進捗 | `minimal-resident-state-v1` / `cycle-v1` / `claim-v1`。実選択tip・import epoch・native rootの固定読取 | moving snapshotをretry、行数超過を拒否、未認証rowから確認権を作らない |
| 後続確認Work | retained source confirmationを既存native所有権・一回消費で再認証して表示 | 後継の新Job/Original/独立両席/6時間後Workと元Claimの実確認集合を4台で照合 |

native観測5ファイルをreviewしたexact bytesで統合した。元候補manifest作成後に更新された2ファイルは、旧hashを残して適用receiptへ現hashを記録した。source構文・型・回帰・実動は区別し、この段階は実動合格ではない。CLIの新authority準備・署名・検査候補は `pending-duty-key-cli`、workerは `pending-successor-duty-keys-review`、読み取りobserverは `pending-autonomous-acceptance` で準備する。隔離4台の新worker設定・native有効化・実受理は未実施。


### 同時進行する統合差分の照合（2026-12-10 JST）

後継鍵・ROLE公開候補と、0円の元due終端・完全capacity preflight・native観測の候補を同じソースへ揃える。共有の最新調整メモは `../rdc-c462-completion-evidence-20261210/COORDINATION-c462-source-validation.ja.md`。`pending-minimal-expiry` は実foldへの未接続を修正中であり、旧P2全体へのbroad sweepや資金解放のbatch遅延は採用しない。`pending-ccu/full-capacity-preflight` の3file候補は既存unsigned検査とactual reserveの判定を共通化し、独立review待ち。観測getterは論理certificate IDとactual accepting blockの最終照合が残る。これらが揃う前の構文解析・旧check結果を統合完了と表示しない。

check07はCargo未起動で停止済み、source driftの観測receiptと既存の安全停止receiptを両方保持する。最終の回帰runnerは従来1257件と9ignoredを維持し、actual9target listsから追加選択を検証して同一lock下で実行する版へ更新した。最終HEADと全追加sourceへの明示的なselection plan更新が必要で、旧planのpinsを黙って差し替えない。実行は単一の固定候補・単一の共有cache担当に揃える。


## 2026-12-10 JST — c462通常無人経路の検査候補固定

統合rootがa614342e3e1f9f6b894407ab6ae8c76de5f4040aの通常マージ競合を解消し、後継ROLE鍵認証、有限ROLE公開、署名前の実容量検査、既存義務を継続するfunding分岐、native受理点の観測を同じ候補へ統合した。公開配備・Fence発効・実fleet切替はこの固定では行っていない。

| 受入条件 | 通常入口・保持する状態 | 固定時の確認と実行gate |
| --- | --- | --- |
| 元P2と新Minimalの共存 | 明示Minimal activation、元Job v2 / Original v4、旧deferred due namespace | 旧90競合とa614差分を保全。統合型検査・既存native fixture回帰・同一4DB復元はこれから実行 |
| C=0と未決責任 | ordered_prefixとrehearsalが同じnew-due owner検査を呼び、generic budget clockにもexact pin集合を渡す | 元dueを変更しない。非ゼロliability、atomic expiry/undo/redo、旧経路保持の13新component testsは未実行。全fold/cold restore成功とは数えない |
| 後継ROLEから次Job | 既存owner/worker/channel鍵、有限DutyKeys authority、durable intent/packet、native successor edge、既存CycleLeaseとpayer authority | 同じ鍵・journalで再開し、署名・原資・世代数の上限を維持。実ROLE/鍵/EXEC/PANEL/Job/Work受理は4台で追う |
| 容量不足でも既存義務継続 | native Job preflightとactual installed capacity読取、Job error後の独立common/P2 funding | 新Jobを署名/送信せず既存義務を継続。actualResourceUsageは単一selected sourceのnative数量で、全期間受付保証ではない |
| 同一Claimと再開の証跡 | native actual accepted block/DAA、innerRootとcommittedRoot、offer.messageのnative長/SHA、同一4台の共通event後poststate | 大きい観測器は外部evidenceに保持。明示restart receiptと実current journal provenanceを照合し、fixtureを実運転の成功へ流用しない |

適用receiptは `../rdc-c462-completion-evidence-20261210/` の `root-minimal-expiry-with-pins-application.json`、`root-native-capacity-diagnostics-application.json`、`root-native-job-signing-message-application.json`、`root-full-capacity-preflight-application.json`、`root-job-funding-continuation-application.json`、`successor-duty-keys-applied-20261210.json`。変更前backup・base/proposed SHA・差分を保持している。

型検査は同一固定sourceの8package（consensus-core / consensus / kaspad / misaka-cli / palw-remote / palw-sdk / rpc-service / pq-validator-core）を、既存EVM・paid-devnet・private-integration-clock付きで直列実行する。回帰は1257歴史選択・108supplemental・旧追加140・ignored9を維持し、後発source testsをactual native --listから一意に解決する。public width180/10の既知5失敗は除外・xfail化しない。隔離Minimalの採択width10の適合性とは別に報告する。旧snapshotの合格を新候補へ流用しない。

固定full commit、全input manifest、build.rsの実40桁commit照合、Cargoログ・resource/disk監視、native実行結果と最終node/CLI digestはcheckout外evidenceへ記録する。検査中のsource変更は停止理由とし、原因修正をまとめてから再固定する。具体的な隔離profile/有限運転値は新候補のunsigned meterと実native容量を照合して決める。元期限、自然target、実独立性、旧DB/鍵/journalを推測値や強制成功で置き換えない。


## 2026-12-10 JST — check08のコンパイラ診断を修正

固定a7107e629の8package check08は277.74秒・exit101で終了し、source/HEAD/native fixture不変とdisk guard未発動を記録した。実診断はRPCからcore-private Original取得関数を呼ぶE0624とCLIの大きなjson!によるマクロ再帰上限の2種類。旧結果を成功へ読み替えず、元ログとresultを保持する。

既存checked Original locator/sourceから6 scalarだけを返すprivate-fieldの読取projectionを追加し、RPCをそのgetterへ接続した。元source/issuerの可視性、認証、EXEC slot/reservation照合、pending状態、JSON schemaは保持する。CLIは各値の小さいjson!とMapへ分け、既存出力・値の式・評価順・エラー伝播を保持し、crate-wide recursion limitや新しいunwrapを加えない。変更は3source fileとこの記録のみ。

証跡はcheckout外root-check08-compile-fixes-application.json、patch/base/proposed SHA、before backup、cargo-integrated-check08-20261209T235324Z.*。新しいclean commitと全input freezeでcheck09を再実行する。型検査・native回帰・固定node/CLI・同じ4台の実世代越え/6時間Final/後続確認Workは、この修正の時点では未合格。


## 2026-12-10 JST — check09の後続型診断を修正

2ec51b2d1の8package check09は313.07秒・exit101。前batchのRPC visibility/JSON recursionは通過し、SignedStage.model_admissionの初期化漏れ3件とROLE reference keyのu64/u8不整合2件を検出した。source/HEAD/native fixture不変、disk guard未発動を記録した。

GC2 PLAN/DEAL、P2 PanelEnrollmentV2、および既存EXEC public-input test fixtureはcanonical model admissionの3carrier groupではないため、当該3initializerだけにmodel_admission: Noneを明示した。既存serde default/None省略とsubmit_stageのcanonical/metadata一致検査を保持する。ROLEは既存RecoveryPurposeの0/1/2を一度だけchecked u8変換し、同じreference_keyをlookup/entryへ渡す。panic unwrap、wire/authority/768上限の変更はない。

外部root-check09-compile-fixes-application.jsonにpatch/base/proposedとbefore backupを保存。新しいclean sourceをcheck10として固定し、8packageの再型検査、同一freezeの9target native試験、固定node/CLI、同4台の通常世代越えを続ける。これらのコンパイル修正自体を実運転合格には数えない。


## 2026-12-10 JST — RDC残作業の継続、回帰fixture修正と4台所有者拒否照合

利用者の「残作業完了まで進めて」を受け、ローカル統合ブランチ `codex/rdc-resident-setup-integration` の既存checkoutを再利用する。既存P2の稼働候補 `a614342e3e1f9f6b894407ab6ae8c76de5f4040a` と新Minimalを含む統合ソースを区別し、公開配備・pre pushは実施しない。必要な対象回帰の修正・再検証を本依頼の残作業として継続する。

固定5b1a53df4の9対象回帰は1,571件中1,543 passed /19 failed /9 ignored。既知の公開180幅と共通10幅の不整合5件を除く14件について、試験fixtureだけを修正した。CCUの正規primitive ID、通常UTXOのstorage mass、複数inputへの実entry、V2予算期間、割当epochとモデル昇格、Courtのcovered-material行、履歴seed後のcensus導出、未採択fast workerの通常open条件を正規入口に合わせる。受理条件、経済値、署名検査、公開設定および元の安全assertは緩和しない。CCU不正graphと不一致policyはそれぞれnative decoderとmeterで拒否する。

同じ過去1257件・追加候補を保持し、既知公開5失敗も通常実行に残す。新たな型検査相当のtest compilationと回帰を一括実行し、未実施を合格としない。checkout外の `../rdc-c462-completion-evidence-20261210/continuation-regression-20261210/` にmanifest、full commit、同じcache/toolchain/flags、native fixture、test artifactと結果を保存する。Python reader・GC2 controllerの独立作業は別のevidence stagingで行い、検証中checkoutを変更しない。

実4台では元owner recoveryが3 childrenを生成後、観測中の `GC2 virtual chain changed during the read` により証跡処理だけ失敗した。元failureを保持し、同じread-only oracleを再実行した結果、blue5568/DAA2783、同一block344ec26f…で全4台PASS。3件のordinary carrier受付、P2状態・新規責任lotが0、既存責任UTXOとsource/liability行の不変を確認。証跡 `../rdc-same-claim-settlement-20261210/continuation-rejected-carrier-readonly-01/result.json` SHA256 d13ed5ce44c320beadcfc0bddbc7150116cb9e1dc05f37bd5e5fe0169d663522。これを元operationの成功へ書換えていない。新しいClaimのFinal/受賞/成熟/MOE3/POSITIONはまだ未確認。


## 2026-12-10 JST — 固定a243のnative検証・候補資格を完了

固定 `a243b386b100a4d3d029e5e0b0182f351bcaacff` の9対象no-run02、8package check11、Node/CLI buildがexit0。実回帰1,571件は1,557 passed /5 failed /9 ignoredで、fixture修正対象14件が通り、新規失敗なし。既知公開5失敗と元runnerの失敗フラグを保持した。元511資料のSHA一致、39Rustパッチの吸収/後続実装への置換を照合した。詳細・全失敗名・証跡hashは [RDC native検証結果](docs/devnet/RDC_NATIVE_QUALIFICATION_20261210.ja.md)。

固定Node SHA256 `d149f44137d8092aa5bca05a377b6617183c5fe7e0e40c8bd83c32f54a332a74`、CLI `accb5a0b52c38921685967c9da66359cfe897ab57fc1591393c714a1e2c89e60`。実埋め込みfull commit、旧P2のidentity、独立inodeの固定copyを確認し、実CLIの所有者拒否12ケースを実行した。秘密/資金input指定0、署名成果物0、submitなし、4台状態不変でPASS。最終candidate.json SHA256 `1a8381e01d3024276825f116818e8f47dde4c79f594ec9e2748ba43c33314cbe`。公開資格・runtime activation・同じ4台の無人循環は未合格。以後のPython/文書変更にnativeバイナリのcommitを付け替えない。

既存P2 a614では元3childrenを再実行せずread-only recoveryを完了し、新operation SHA256 `93a742b1f005a812400bb8fd3dde26815bd492823e550cc7fedff35807568985` を通常runtime readerへ接続した。actual Gen5、blue5568/selectedDAA2783/virtualDAA2784、ROLE準備blue5750/releaseDAA2957、既存61fee routes完備を4台照合。replacement config SHA256 `45bcc19049f455d5f57f6dbef0b2173c16370ff54a04ebd893281158b2cca328` を作成した。

最初の退役手数料float100,000,000 sompi（native fee250,000）は正規walletで1回だけ送信し、4台pendingを保存した。submitted SHA256 `613dae691af57fc49091ea8d817d5c708d2e626d5f8a2921d230bea56d5720d8`。pacerのreviewがRPCのsnake_case `is_orphan`をcamelCase `isOrphan`で参照して停止したため、まだselected childは進めていない。元v6 helper・failure・送信済みtxを保持し、実4台応答 `continuation-float1-mempool-shape-01/readback.json` SHA256 `07275da928345d49d0cc8d81ed9b51cdc9b8ead78f70ec341cc890c0b91e1ef1` に基づく新versionの確認処理で再開する。再署名/再送は行わない。後続Work・Final・受賞・GC2・MOE3・POSITIONは引き続き実受理待ち。


### setup readerの実import経路を統合（2026-12-10 JST）

5つの通常reader API、native RPCのrate clock key、controllerの正規reader pathを接続した。実controller先行importで再現したmodule owner衝突を修正し、61既存境界と8実import順序/owner境界の計69件が独立検証を含めてPASS。process/networkを禁止した検証であり、lease/setupの実受理ではない。setup02のexact5ファイルを統合し、実checkoutのcontroller.readerからのimport smokeとSHA/diffを確認。staging manifest SHA256 `2a55fd1881e6f8020d94822b33ac7a831194200eac368c61423b90fb3bc6bdca`、repository integration receipt `41420b08e827359bb2a82106c538676a345f78156b3d946a833d22806ba133fd`。元setup01と固定native候補は保存し、追加nativeビルド・fleet切替は行っていない。

### 2026-12-10 600秒先行作業の実行証跡

証跡: /Users/wata/Downloads/palw-testnet-work/rdc-600s-parallel-execution-20261210T021647Z。[実行結果](../rdc-600s-parallel-execution-20261210T021647Z/RDC_600s_parallel_execution_20261210.ja.md)、RDC_600s_parallel_execution_20261210.json、source-integration/result.json。

| 対象 | 通常入口・保持 | 確認 |
|---|---|---|
| 既存P2/Claim | native StateProof、CourtState、moe3-award、元Original | 4台一致、16proof確定位置、元期限/locked報酬/資料/署名journal保全。cold-open未実施 |
| 5 reader | preparation.reader/load_input→setup/minimal_worker_setup_v1.py→native inspect | DutyKeysとACK依存を修正、外部strong owner/cache検査保持、23/61/8成功。source実配置確認 |
| 候補 | 固定Rust a243b386bと既存build/regression receipts | 1557成功/5公開失敗/9除外、14修正、新規0。今回追加Cargoなし |
| 計測/再開 | event-schema→timing_analysis_v2.py | 22成功、独立反例5件。実時計・合意時計分離、reorg alias/世代混在/境界欠落を修正 |
| 役務・枠 | public controller記録、Bond/fee/UTXO/capacity views | 4ノード/Miner/Panel1管理者。169UTXO一致、自由資金扱いなし。採取時ROLE freeze/新resident予約欠如 |

最終読取り12:01:11 JSTは4台同じblue5574/header DAA2786/virtual DAA2787、元PID/引数一致。詳細保全snapshotはblue5568時点なので、実切替前に再固定・再照合する。旧P2進行を600秒候補の実証に流用しない。元Ticket抽出は新しい署名/当選検証と区別する。serialization.rs非存在に関する互換性レビュー訂正別紙を優先する。

正常lease/setup・実推論・G14/Gate C・Final・実世代引継ぎの測定は未実施。N/Tはnull、Final最大600秒保証は撤回済み。実署名/資金使用/公開配備を行っていない。source変更はPython reader1ファイルとこの進捗追記で、固定Rust/binaryを再生成していない。


<a id="rfc-capacity-optimization-20261210-plans"></a>

## 2026-12-10 — Court・共有搬送・保持容量の機能同値RFC追記

利用者指示: Courtの並行反証搬送、TB1/GC2/Courtの共有枠、反証資料保持の3課題を、機能を維持したモジュール分離・オフチェーン分離等で最適化する規範を追記する。

対象は既存RFC/ADR-0009・0010・0014・0018・0020と仕様監査表、GOALS/PLANSのみ。資料取得/証拠組立/搬送/裁定の責務、正規bytesを保つ直接配送とchunk再開、共通資源ベクトルと元期限への配置、ホスト別CAS/圧縮/一時領域/pin/GC、OPT01〜OPT14の同値・最大負荷・復旧条件を追記する。6時間は供給開始からの公開反証窓、600秒は開始周期と平均自然当選目標として維持する。

読取り開始HEADはe18882bac1e87caf9a33a008bb740b8afa983bc9。併行作業によりHEADが進んだため、反映直前のHEADと全対象文書のSHA-256を再確認して追記する。原本文字列は保存し、他作業のGOALS/PLANSは現行内容へ追記する。署名済みP2/Minimalの予約・資料・責任、PLAN6の条件付き性、普通枠、元期限を保全し、旧640 MiBを新Minimalの採択値へ流用しない。

静的確認: 既存本文を変更せず追記、相対リンク/明示anchor、OPT01〜OPT14の一意性、本文とADR・監査表の対応、空白差分、反映後SHA-256を照合する。詳細結果と反映時HEADは作業別の文書差分receiptへ記録する。Rust/バイナリ・profile・DB・起動中fleet・実鍵・契約・資金は変更しない。Cargo/実動/帯域測定/公開配備は本追記では未実施であり、容量問題解消済みとは判定しない。

実装側の次の判定は、採択済みprofileの最大仕事・同時反証で、最適化後の自己完結証拠と全義務が元枠・元期限・物理供給へ収まること。独立operator・公開反証・実6時間・24時間/7日間無人運転はTestnetで別に判定し、計測と自動判定機能は開発段階で完成させる。

### 解決判断のADR追記（2026-12-10、利用者追加指示）

「何を満たせば解決と判断できるか」はADRへ記載する、という追加指示を反映した。ADR-0009に複数Claimの全搬送工程・残工程・適法な枠再利用・全許容開始位置、ADR-0014に候補内の一回計数・保護/条件付きの区分・全入口と復元、ADR-0018に旧640 MiBを維持した論理予約とホスト別物理予算・cold取得を、解決判断の根拠として追記した。ADR-0020に3課題の統合判断と、文書整理・設計上の容量成立・実装適合・対象構成での実証の区別を置いた。

RFC-0009には既存carrier群への展開と未完了工程の追跡、RFC-0014には候補内の暫定消費の共有と非連続な適格位置、RFC-0018には保持集合の導出とローカル容量を新しい合意有効性条件にしない処理境界を補足した。RFC-0020と監査表から各ADRの判断条件を参照する。GOALSにも利用者指定の配置を記録した。今回追加した差分は11文書に限定し、既存の13文書の未commit差分を保持した。

追記後の全文を読取り前の本文と予定差分に照合し、対象11文書の一致を確認した。共有ソースのHEADは別作業により進んでおり、静的検査時の観測値は568733c925a281b17ddaa347bb3275c2a4d4cc9aである。この文書編集によるcommit又はソース凍結を意味しない。

静的検査ではgit diff --checkが成功、RFC/ADR各20本と現行参照エラー0件を確認した。check_design_docs.pyは既存のrfc配下ディレクトリ検出1件で変更前後とも失敗。check_docs.pyも既存の欠落参照875件（既知763件、既存baseline未収録112件）で変更前後とも失敗し、今回の増加は0件、正常参照は5400件から5414件へ増えた。全体検査を合格とは報告しない。既存の失敗や過去証跡を修正・削除して帳尻を合わせていない。

文書の整合確認と分担レビューを完了した。最大負荷の数値確定、最適化の実装・型検査・帯域/保持の実測・OPT試験・実6時間/長期実証・公開発効は今回実行しておらず、3課題の実容量が解決済みとは判定していない。

## 2026-12-10　RDC統合後の公開GC2 calendar V2とMac検証

公開P2の幅180 DAA・4相の仕様を採択し、実装を `4df70f295`、復元時の同時予約上限の検査を `715006206` に統合した。新しいdescriptor、旧幅の予約、実親・容量、Court受付、条件付きPLAN6、undo/redo、CLIを対象とする。既存の公開回帰5件は同じ試験に残した。このソースのRust型検査・回帰はNOT_RUN。前任568733c92の既知5件の失敗は前任の記録として保持する。公開Minimalの導入・移行は別提案に記録した。

Macでの回帰入口は `scripts/drills/mac_candidate_validation.py regress`、元資金修復の固定資料131件は `scripts/drills/isolated-resident-controller/verify_registration_repair.py` で再実行できる。Testnetで実測する5項目の採録・判定手順は [TestnetでのRFC実証](scripts/drills/testnet_rfc_qualification.md)、条項・試験の対応は[仕様照合表](docs/devnet/palw-testnet-spec-audit.md)に記した。

隔離Macの同一管理者の4台を通常ランチャーで再起動し、blue 5698 / DAA 2848の元選択点、PALW・UTXO commitment、退役bond、元入金を照合した。退役producerを無効にした起動証跡のSHA-256は `378322162d298b7e4fc57a100ea3f57947dcc8e09afa48d4c74e87a26508a9cd`。owner0への通常補充100,000,000 sompi、手数料250,000 sompiの単一送信について、伝播後に同じtxidと署名済み取引を4台で照合した。pending記録のSHA-256は `6d507222f34273af3695dff63b49f044327ac40011f965a540e5c53a2cfbe2cb`。選択枝の受理、後続Work、元Claimの経済成熟・決済は各native証跡で別に判定する。

### 公開Minimalの限定移行と有償登録の再開条件

公開P2 V2に限り、指定親で既設のcycleとI17が一致する場合の限定移行を採択した。通常CLIのencode-minimal・prepare-minimal・inspectから、実親の照合、署名済みJobの受付と元契約の読戻し、RPC観測を接続した。現行の公開presetには必要な既設cycleがない。対象実網の値・発効日は未設定。PM01–PM06の候補回帰と両IBD・4台実証は実行証拠ごとに判定する。

隔離の元owner0では補充をblue 5701 / DAA 2850、2入力による資金統合をblue 5704 / DAA 2851で各4台の選択枝に確認した。資金修復証跡SHA-256は `b01758d1d0351cd370a0a5ea36e42c4166cd36684d5dcfd227d569c4d79ad19f`。登録見積もりのSHA-256は `a052e5fbc5e0943676951fe1bf42c8bc9f155f6207e4949a510eabce60697d5e`。その後、旧CLIが自己資金の支払署名に同じstdinを再読し、所有者署名後に終了コード8で停止した。送信・署名済みファイルなし、4台のmempoolは空。CLIを単回読取りに修正し、同じ内容での1回限りの再署名と新規9操作は別の実行記録で確認する。

### 2026-12-10 Mac固定版のRust回帰と復元fixture修正

固定版 `0f3f2d652c23cd39593417f8dc18c8dd348ed350` で8パッケージの型検査と9ターゲットの試験ビルドが成功。実行対象1,594件のうち1,583成功、2失敗、9件ignored。前回失敗した公開GC2の5件と、自己資金登録のstdinを一度だけ読むCLI回帰は成功。Macの証跡は `mac-candidate-verification-bBMwdB1P/native-0f3f2d652-otkryyuw/verified-regression.json`。未実行の9件は合格数に含めない。

失敗した2件の試験入力を修正する。Courtの旧・新予約それぞれに資料保全量を記録し、不足時の復元拒否も検査する。Job試験では同じ公開P2のOriginalを移行前に作り、公開Minimalの境界前後のJobとOriginalを復元後に照合する。修正後の固定コミットで対象回帰と全選択を再実行するまでこの2件は未合格。公開有効化と同一Claimの実決済も未実証。

固定版 `4563a805d114a9ad46ee56c569c3416f9e84951c` のRust選択回帰は1,585成功・0失敗・9 ignored。旧公開GC2の5件、復元2件、owner0のstdinを含む。8パッケージ型検査とMac回帰455件、隔離CLI試験13件が成功。クリーンな同版から隔離ノードとCLIを生成した。証跡は `mac-candidate-verification-bBMwdB1P/native-4563a805d-vvouly5e/` の verified-regression.json、private-artifacts.json、pm-cli-results-02/report.json。通常ノードのEVM構成はrpc/serviceの観測処理が隔離機能内の再exportを参照しE0433。観測処理を同一SHA256関数の共通モジュールへ直接つなぐ。公開構成の受入コマンドは `cargo build --locked --offline -p kaspad --bin kaspad --features kaspad/evm`。修正コミットでの再検証と成果物照合が必要。

### 2026-12-10 固定Mac候補の実P2Pヘッダー同期

`08b3550d49d782afdf9c40b5475208793d7beb95` の通常kaspad（EVM）、隔離ノード、CLIのMac検証用成果物を作成し、埋込full commitとSHA256を照合。8パッケージ型検査、Mac回帰455件、CLIの隔離13件が成功。結果ディレクトリは `mac-candidate-verification-bBMwdB1P/native-08b3550d4-kc8Uucok`。

旧a614送信側から08b受信側への実IBDはヘッダー間のGC2履歴が次の区間へ続くところで切断。さらにBlue 5565/DAA 2782の停止済みArchival台帳の独立複製を08bで開き、元のCourt 309行、PALW/UTXO、4台上の祖先を照合した。08b送信側と08bの空Pruned・Archival受信側でも同じ箇所で拒否した。受信後のオフライン再起動は未到達。両受信側のログとsnapshot/clock保全記録は `restore-readback-08b3550d4-Rfar0x/stopped-5565-summary.json`。同じ台帳の公開Minimal移行と最終公開認定は別項目。

通常RequestHeadersの祖先照合では検証済み履歴の型付き継続だけを同じimport世代とpruning pointで再開する。1区間ずつ同期ロックを解放し、切断・既存応答期限・進捗停止・履歴欠落なら終了する。完了時は元の真偽を用いる。wireと署名済み契約は維持する。対象回帰はconsensusの型照合1件とp2p-flowsの範囲照合2件。修正後の固定版で型検査・全選択回帰と、同版donorから空Pruned/Archivalへの実IBD・オフライン再起動を再検証する。


## 2026-12-10 MOE3のMEV抑止とPALW障害回復の受入追加

[RFC-0020](docs/rfc/0020-devnet-release-and-migration.md#mev-and-palw-recovery-acceptance)へG14・G15を追加した。G14は実整数会計で対象範囲のMEV上限と必要Burn率を求め、G15は障害ごとの通常送金・PALW仕事の継続、保全停止時の正規再開と4台の収束を確認する。事後責任の抑止評価と合意安全性は別に判定する。GOALS、仕様監査表、更新手順の合格条件を同期した。必要率の実測・採択と隔離4台の試験は未実施。

### G15 の通常送金・復旧観測

`scripts/drills/g15_recovery_readback.py` は固定SHA-256付きのpacer前後記録と既受理の送金記録を照合する。`--check` は指定した個別観測について終了コードを返す。MacのBlue 5700から5701への移行で、同一profileの4台の選択枝・PALW/UTXO commitment、通常送金の2出力、Courtの309行の件数・digest、親子関係を確認した。結果は `mac-candidate-verification-bBMwdB1P/g15-transfer-control-5701.json`。指定した障害と元契約を含む前後記録は未取得で、G15の7種の障害は未実証。欠落・異なるtip・UTXOの相違を含む8件をMacのrestart-recovery回帰に追加した。

### G14 の通常売買対照

MOE3 の `MarketAmounts::buy_atoms` と `sell_atoms` を通す通常売買の整数会計対照を `consensus/core/tests/moe3_ordinary_trade_accounting.rs` に用意した。genesis・登録モデルで購入額19/20/21、99/100/101、10001 sompiを照合し、Burn・登録者分のfloorと還流先別の手取り、実準備金・POSITION残高を検査する。引出可能額0と1 sompiの売却境界も対象。実行入口は `cargo test --locked -p kaspa-consensus-core --test moe3_ordinary_trade_accounting`。固定版別の許可・実行を要する。対象市場入力の上限、同一取引の実支払とBurn累計の4台照合、G14の利益上限は未実証。通常売買のBurn率は現行5%。

### 2026-12-11　Mac一括検証・停止台帳の実同期

| 固定ソース | 型検査 | Rust選択回帰 | 実行ファイル |
| --- | --- | --- | --- |
| `08b3550d49d782afdf9c40b5475208793d7beb95` | 8パッケージ成功 | 1,585成功、0失敗、9 ignored | 通常・隔離ノード、CLI |
| `ebe59c156cdd7f5175148e27c4fd34ee22d24eda` | 9パッケージ成功 | 1,588成功、0失敗、9 ignored | 通常・隔離ノード、CLI |

両版で旧公開GC2回帰5件が成功し、修正版で追加の認証済み履歴・ヘッダー同期3件も成功した。Mac検証用ビルドの埋込full commitとSHA-256は各 `artifacts.json` に記録した。選択回帰は `mac-candidate-verification-bBMwdB1P/native-08b3550d4-kc8Uucok/verified-regression.json` と `native-ebe59c156-5AKPp8kw/verified-regression.json`。ignoredのモデル実行・長周期・計測等9件は合格数に含めていない。修正版のMac回帰455件、公開Minimal合成CLI13件、RFC/ADR各20本の構造・参照検査も成功した。

修正版では元台帳の空Pruned・Archivalへの同期とオフライン再起動に成功。実測値は[Macでの停止台帳からの初回同期と復旧](docs/devnet/palw-release-readiness.md)に記録した。G15観測追加後の `9eb73e253` でMac回帰は463件成功。

元の4台では、許可済みのowner0登録を同一内容で1回だけ再署名・送信した。2026-12-10 23時52分の再観測でBlue 5704 / DAA 2851、各mempoolに同じ署名済み取引が1件あり、全台の選択先端に変化はなく `isSynced=false`。手順は24,719,239,750 bytesの実空きと同期した選択先端を要する。送信証跡は `rdc-same-claim-settlement-20261210/mac-candidate-retired-owner0-register-send-02/submitted.json`、4台の再観測は `native-ebe59c156-5AKPp8kw/owner0-live-observation.json`。登録の選択枝受理、後続役務、元Claimの成熟・決済は未実証。

固定版 `596a6db65a4d902f23448de097fa4fec5cf5b1e1` の上記G14通常売買対照は2件成功、0失敗、0 ignored。証跡は `mac-candidate-verification-bBMwdB1P/g14-596a6db65-9hmIApiO/result.json` と同じディレクトリの `g14.log`。元帳全体の利益上限および実受取人への還流とBurn累計の4台照合は未実証。

### 2026-12-11　Testnet計測の判定とG15通常送金の選択枝照合

Testnetの公開反証では元Claimの3当事者を特定し、承認と元Work・公開窓を照合する。7日・24時間の固定窓は各peerで選択先端・blue・DAA・native時計の進展を確認し、自然当選の発生時刻と集計範囲を照合する。経済循環の判定では同一のFinal・Work・元消費・発行元を要求する。停止状態、別の割当、別Claimの決済、当選の除外、境界時刻を含む判定器の回帰は10件成功。公開網での独立性・反証・連続運転・長期経済・最終認定は未実証。

G15用の通常送金対照では4台のselected-chain履歴を追加照合し、同一の入金が一箇所で受理され、証跡のinclusion/acceptance/childに対応することをBlue 5701で確認した。操作別結果は `mac-candidate-verification-bBMwdB1P/g15-selected-acceptance-5701.json`。この送金はowner0の先行補充。登録取引の選択枝受理は未確認。

固定版ebe59c156の通常回帰でignoredだった `measure_claim_growth_cost` を同一テスト実行ファイルで別途実行し、成功した。Mac debugの合成終端Claim 1万/10万/100万件のcarriageは6,521,167 / 65,201,167 / 652,001,167 bytes。100万件のstate rootは857.4 ms、serializationは302.0 ms。証跡は `native-ebe59c156-5AKPp8kw/manual-claim-growth/result.json`。実台帳の保存量・release性能はこの測定の対象外。

通常のgenesis MOE3売買の保存記録は `scripts/drills/moe3_ordinary_trade_readback.py` で再検証できる。入力はprofile・ledger・model・owner・move indexと11証跡を指定するmanifest、別途照合したSHA-256、証跡ディレクトリ。旧隔離G05のBlue 5750–5756で2,092,000 sompiの投入について、売却受取1,888,011、最終reserve 20、取引Burn再構成203,969 sompiの保存則と、同一売却の支払queue key・受取outpoint・queue消費を照合した。支払記録は旧台帳の4peer集計を含む。通常取引Burn累計のnative読取、他の実支配先への還流、今回の元Claimの再投入は未観測。manifestと再検証結果は `g14-596a6db65-9hmIApiO/ordinary-market-readback/` に保存した。

G15の先行補充について、元の4台に対するBlue 5704の決済読取はDAA 2850、全台available=true、settled=false、safe frontier DAA=0で一致した。結果は `g15-topup-settlement-read-5704.json`。3bb4e12bdではMac統合回帰466件成功。別のドリル41モジュールの371件も成功し、結果は `offline-native-drills-3bb4e12bd/result.json` に記録した。両方に含まれる試験は重複計数しない。

### 2026-12-11 00:48 JST　元4台の復旧前読取

元の4台はBlue 5704の選択枝と署名済みowner0登録を保持。全台のmempoolと次ブロック候補（Blue 5705 / DAA 2852）に同一登録が各1件あった。保存済みwire、受付時mass、手数料419,937 sompi、4DB、process、元時計、署名journal、peer graphを照合した。getInfo/getSyncStatusは4台ともfalse。先端経過時間の下限11,487,914 msは当該構成の閾値7,920,000 msを超えている。4台のgetBlockTemplateはisSynced=true。Node 1の既存heartbeatは親用permit待ちに達した。最終slot・送信・選択枝受理は未観測。実空き17,708,048,384 bytes、元運転下限24,719,239,750 bytes。復旧実行・permit発行・時計変更・再署名・再送は行っていない。

証跡 `rdc-same-claim-settlement-20261210/mac-stale5704-readonly-AUbtpPPg/result.json` （SHA-256 `65ee4174abd68fa2fa31b4cd2407521db08c22655261a03bffd26de38cd227f9`）および同所の `freshness-reason.json`。次ブロック候補への掲載は受理を意味しない。容量回復後は元の選択点・pendingと通常のheartbeat条件を再照合して判定する。

固定版567e4fc99のMac回帰は469件すべて成功。正本文書検査はRFC/ADR各20本、現行参照エラー0件。証跡は `mac-candidate-verification-bBMwdB1P/mac-fixed-567e4fc99/result.json` と `design-docs-567e4fc99.json`。

### 無人運転の周期境界とG15の自然落選

固定版 `2c186c6c0` のMac回帰は471件成功（`mac-candidate-verification-bBMwdB1P/mac-fixed-2c186c6c0/result.json`）。無人運転の判定器はstream交代をまたぐ実開始の間隔を調べる。24時間144周期・7日1,008周期への算入では窓の終端を除外し、観測時刻に幅がある場合は600秒を超え得る間隔を未実証とする。Macでの回帰は計測器の機能試験。公開Testnetでの24時間・7日間の実証は未実施。

旧隔離genesis `c80022…` のG15自然落選を2件の署名済み登録、Ticket、予約journal、PANEL証明書から再計算した。元の閾値に両slotとも届かず、Blue 3706 / DAA 1851でOriginalは0件。後続の通常送金5,000,000,000 sompiをDAA 1975の4台で照合し、次世代の登録・Original・G14の後にDAA 2194で1人が受賞した。同時送金、両frontier、未決Bondと全credit、現候補での再現は未実証。原本digestと再計算器は `mac-candidate-verification-bBMwdB1P/g15-natural-miss-readback-01/`。再計算結果は保存JSONとバイト一致した。

元のBlue 5704台帳は再観測でも全4台が同じ選択点・同じ署名済みowner0登録を保持した。2026-12-11 01:01 JSTの実空きは17,710,120,960 bytes、運転下限24,719,239,750 bytes。観測原本は `rdc-same-claim-settlement-20261210/mac-stale5704-readonly-11CYUYSC/result.json`。同ディレクトリの親にある `stale_heartbeat_5704_v1.py`（SHA-256 `db3abe09cfbc3b67bac2dc948449a64927426ad234920318063c75e48ef518c0`）と `stale_heartbeat_5704_tail_v1.py`（`cd05971f69819890bcb7374c8f4628709b7f6be4d504e1b6bed03d0d2ec00530`）の隔離回帰は合計17件成功。後者は先頭の復旧子を元の600秒・16子予算に含め、元署名・契約のまま既存のowner0受理判定へ接続する。実台帳での復旧子・登録受理・残9件は未実行。

`2c186c6c0` のNative移行試験は6件成功・新規PM06 1件失敗。親のcarriage復元が `trailing aux212 value bytes` で終了した。通常writerはI17のV2カーソルを82 bytesで保存し、table 212の事前検査は旧8-byte slotだけを読んでいた。`25d4323c4` で旧8-byte形式とV2の読み取りを既存の状態デコーダに揃え、版・slot・bool・端数長の回帰を追加した。修正前の失敗原本は `pm06-2c186c6c0-azMlohJz/pm06.log`。

修正版 `25d4323c4` の9パッケージ型検査は成功。Rustの選択回帰1,599件は1,590成功、0失敗、9 ignored。失敗していた資金付き旧契約の親・発効子・後続子のimport/undo/redoと、旧8-byte/V2 82-byteの読取回帰の両方が成功。Mac回帰は471件成功。証跡は `native-cursor-7kbE88CH/regression-status.json` と `mac-fixed-25d4323c4/result.json`。通常ノード・隔離ノード・CLIのMacビルドは埋込full commitとSHA-256を `native-cursor-7kbE88CH/artifacts.json` に記録した。

同版で保存済みBlue 5565の複製から空のPruned/Archival DBへのnative P2P同期が42.8秒/43.8秒で成立した。peerを外した再起動でも選択点、PALW/UTXO commitment、Court 309行と元の9 UTXOが一致した。原本の保存照合、署名0件、採掘0件を含む `restore-cursor-25d4323c4/run-01/completed.json`。実網の公開P2 V2→Minimalの同期は未実証。

元台帳に対する2026-12-11 02:52 JSTの復旧操作は、実空き31,161,008,128 bytes（運転下限24,719,239,750 bytes）と4台の保存済み登録を照合して開始。元のparentと取引IDに固定したheartbeatでBlue 5705の直子 `29e62497…` が生成された。4台目は時刻検査で一時切断し、時計や許容幅を変更せずnativeの再接続後に追いついた。全台が同じheader・選択先端・署名済み登録wireを持ち、同期済み、mempool 0件。Blue 5705時点で両出力は存在し、実selected履歴での受理0件。4台とも直近600ブロックにPALW仕事がない旨の警報を報告した。再署名・再送なし。照合原本は `rdc-same-claim-settlement-20261210/mac-owner0-stale-5704-reconcile-01/four-peer-inclusion.json` と `registration-observation.json`。通常MOE3の整数会計と準備金境界の2件も25d4323c4で成功。

### Blue 5706でのowner0の受理

元の登録取引 `51d4da56…` は選択ブロック `b33f40d5…`（Blue 5706）で4台の履歴に各1回だけ受理された。両出力の金額が一致し、全台のBond詳細はactive、登録DAA 2852、担保58,682,185,848,000 sompi、slash 0。元公開鍵から導くCLI validator IDとPALW operator IDは異なる。既存の受付ドリルはvalidator IDをoperator ID欄へ入れており、この比較をそのまま合格にできない。元の署名済み登録の変更は不要。Blue 5706のheaderに対応するbonds集合には登録の収録を確認できていない。後続ブロックの状態rootによる照合と、残り9件は未実施。

この2番目のedgeではpacer終了時にDarwinがprocess groupへのsignalへEPERMを返し、後片付けが中断した。排他ロック、元親、提出済み子、保存済みpermitと同一inodeであることを確認し、当該permitを撤収した。guardian修正版を含めた隔離回帰38件は成功。旧操作は1回限りで、元600秒の期限は03:02 JSTで終了。4台の原本は `rdc-same-claim-settlement-20261210/mac-owner0-stale-5706-native-readback-01/four-native-observations.json`、部分判定は同所の `reconciled-operation.json`。

次版の受付ドリルは元の公開鍵からCLI validator IDとPALW operator IDを個別に導出する。署名済みwireでowner/operatorの両公開鍵が元owner0と一致し、全4台のBond詳細にあるoperator ID `9e60375b…` はPALWのドメイン付き導出値、CLIのvalidator IDは `3d44c609…` と照合した。別鍵への変更・再登録は不要。既存の署名・旧版installerの原本digestを保った版付き入口、元の受理済み登録の比較、重複operator拒否は `mac-candidate-verification-bBMwdB1P/owner-operator-domain-01/` に記録した。

### Mac 通常workerの一括検証（2026-12-11）

実装版 `e5eb3a172`。通常producerの数値workerとdecoderは同じattemptで開始・終了を記録する。Mac一括検証の `run` は、同一ノード・session・attemptでjobと推論の両方に成功した計測があり、計測器の欠落診断がない場合に限り、このローカル計測項目を合格とする。部分ログも `measure` で診断できる。固定版のMacオフライン回帰484件成功、skip 0。証跡は `mac-candidate-verification-bBMwdB1P/mac-fixed-e5eb3a172/result.json`。通常ROLEでの実ジョブ、600秒間隔、台帳受付は別途実測が必要。

### 元有償Claimの復元資料と実モデル再実行（2026-12-11）

- Blue 5706の停止台帳にも残るClaim `dfdb2951…` について、Blue 3710で保全した元契約のjournalと343,216,384 Bのtilesを全件読み戻した。連続する98位置のoffset・2,038,400枚のtile・各position root・終端を含むTrace rootを再構築。登録descriptor・固定attemptからTicket `48f44f42…` を再構成し、選択枝の元Originalと一致。読取スクリプトと出力は `mac-candidate-verification-bBMwdB1P/original-tile-readback-VTX4YgOU/`。
- 同じClaimの元契約4台の過去記録 `mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-four-node-settlement.json` にG14選出者のFinal receipt（DAA 1852）、受賞（Blue 3709 / DAA 1854）および320,084,650,080 sompiの未解放custody UTXOがある。元ClaimのFinalを未確認とする進捗報告を訂正。Courtはpending。経済的満期、役務別UTXOへの解放・資金循環、公開Testnet12のFinalは別の合格項目。
- 独立した既存のMac CLIテスト実行ファイルで登録SmolLM2を再実行し、基準入力に対する出力・件数・4 root・Ticketを照合。inventoryと資料保存を含む132.926秒。これは固定参照入力での数値回帰で、通常ROLEの実ジョブ間隔に計上しない。証跡は `mac-candidate-verification-bBMwdB1P/registered-smol-replay-y4mlk_c4/`。

### Blue 5706 の元有償Claimの成熟条件と役務出力の決済判定

元4台の停止DBを別々に複製し、外部peerのない候補ノードで同じ選択先端の `moe3-award`、受賞DAAのsettlement、原資outpointを読んだ。4台とも元Claim `dfdb2951…` の元coinbase（320,084,650,080 sompi、DAA 1854）の額・script・outpointが受賞時の記録と一致。Courtの経済条件は成立し、適格後続アンカー0/30、safe frontier Blue/DAA 0/0。役務・市場の引落しはともに0、全額拘束中。原資の内訳6項目の整数和と未使用UTXOも一致した。4台の元DBのファイルdigestを終了後に再照合。証跡 `mac-candidate-verification-bBMwdB1P/four-original-custody-5706-2tovlepk/custody-comparison.json`（SHA256 7186b55448610f51dd14838ec0e1403fefa8aaf111fd0a71fc31959cf5062cc0）。

Macの役務支払検査では、PALWのDAA単位のsettled応答を、実際に支払coinbaseを受理した選択ブロックのBlue位置にも照合する。同一DAAの一つ前でfrontierが止まる場合は観測を継続する。固定版 `4f2013f3f` のMac回帰485件成功、skip 0。証跡 `mac-candidate-verification-bBMwdB1P/mac-fixed-4f2013f3f/result.json`。

### G15/TB1 初回復旧の全選択履歴と世代交代後の状態

旧隔離genesis `c80022f4…` の停止Archival DBのコピーで、genesisからBlue 5756までの選択ブロック5,755件（genesisを除く）とmerge-set内の別枝1件を照会。genesisを含む5,757本体から全6,192受理取引を引き、元3席の署名に対応する `TB1RCV03` がBlue 82に入り、その直子で一度だけ受理されたことを確認した。復旧前後、世代2〜5の交代と再起動、最終点の計10ヘッダーから親状態のkernel-aux rootを再構成し、初回復旧行は挿入後すべて同一だった。全世代で元DBのデータを保全。世代3〜5では交代後に複数の選択ブロックを経てから再起動記録に達しており、直子と再起動時の両方を検査した。

`scripts/drills/g15_tb1_recovery_readback.py` の `--archive-port`、`--history-tip`、`--max-history-blocks` で全選択履歴の検査を再実行できる。固定版 `33a390296` の通常入口でアーカイブを再検査し、Mac回帰486件成功、skip 0。証跡 `mac-candidate-verification-bBMwdB1P/g15-archive-command-CjG9BCaz/result.json` および `g15-recovery-commitments-HztnIDBM/commitments.json`。この系列の一回性を確認した。復旧ブロック自体のreorg時の動作、元roundの失敗終端・freeze/consume・署名履歴は別の未検証項目。

### 新規Claimの連続自動運転（2026-12-11）

固定版 `6863c10c1` で通常Minerの後継照会に台帳のauthority IDを使用し、Panelへの資料送信を元の期限内で再試行する。受領済み送信の再開と、Node側の一括送信で一部の取引だけが再試行回数を消費する問題を修正した。Mac回帰486件成功。隔離実走の基準は新規EXEC、Original、G14 Final、受賞・報酬拘束の4台照合を連続2件と、Job開始間隔の実測。過去の復元記録はこの合格条件に算入しない。

#### 新規genesisからの短時間観測

`fresh-normal-loop-O5aPzw48/short-wall-checkpoint.json` に実時計63.992秒の隔離実走を保存した。genesis `7273935491fb…` で4台のpeer ID、各3接続、17初期UTXO、採用モデルのinventory rootを照合。最初の通常heartbeatはBlue 1・DAA 0。新規Minerへの50 BILIは4台のmempoolに伝播し、ブロック収載前に停止した。資料保存用volumeがノードの空き下限を割り、4台を安全停止した。起動済みノードはソース版 `25d4323c4`。この短時間観測は候補の実動試験を代替しない。

| 今回の合否判定対象 | 新しい4台の実走結果 |
| --- | --- |
| 採用モデルの取得と照合 | 台帳上のclassとinventory rootが一致。未配置のMinerによる取得と数値実行は未観測。 |
| 新規Job・推論・四Root・TRACE・Ticket・Claim伝播 | EXEC窓に未到達。新規Claim 0件。 |
| G14選出・完全再実行・承認・Final伝播 | 未到達。新規Final 0件。 |
| PALW受賞・報酬拘束・次Jobへの移行 | 新規受賞0件。開始間隔の実測値なし。 |
| 障害時の再試行・期限切れ・予約枠不足・資料取得失敗・Panel遅延・再起動 | 今回の新規Claimからは未確認。通常経路の修正と短時間回帰の結果を各障害の4台実証と区別する。 |

個別の新規モデルbindingはDAA 12、初回ROLE回復はDAA 40、初回EXEC公開はDAA 1483、PANEL公開はDAA 1509。実装のheartbeatだけで最初のFinalまで進める場合の約50時間は元時間表に基づく見積もり。局所実走で周期・当選率・Finalの成立は認定しない。

通常CLI、常駐Minimal producer、ownerおよびPanelの再実行を固定ソース `75d4486c3` の登録モデル取得に接続した。Mac回帰486件成功、skip 0。新規受賞検査14件と推論間隔照合3件も成功。新しい2件の実受賞や実行間隔は依然として未観測。

停止後の容量監査では空き22,660,763,648 B、資料保存基準24,719,239,750 B。不足2,058,476,102 Bに対し、使用中のビルド領域外で確認した中間物は合計230,891,520 Bだった。削除・4台再起動は行っていない。RFC-0020 §4に基づく別genesis `0f42deac…` では、最初から隔離時計を固定し、起動前のnative IDと構成を照合した。実起動は保存基準で停止。再現手順は `mac-candidate-verification-bBMwdB1P/fresh-functional-clock-t5x76jjE/短窓試験の再現.md`。実時間の周期判定には通常時計を使用する。

保存済みの隔離fleet 7組も照合した。期間内の新しい2件に使える認可と手数料が同時に揃ったものは確認できなかった。旧multi-claimの次世代には元CourtのDAA 2170の予約、short-courtにはDAA 2160の予約がある。rolling v7の保存点はBlue 5756・DAA 2875で、次世代の最早開始はDAA 2990。その後に正規のVSS・EXEC・PANELと新規資金認可が必要になる。

固定版 `75d4486c3` の通常ノード・隔離ノード・CLIのビルドと埋め込みcommitの照合が成功した。通常CLIの有償処理70件、資料転送の再開1件、登録モデルの検査3件、実providerからのcold取得・異なるnetworkの拒否・取得後の再利用1件、推論時刻の帰属1件、Nodeの送信journal 6件、対象Rust回帰は計82件成功した。cold取得は試験用モデルによる実バイナリ・実providerの試験。最初のprovider filterで対象0件だった実行は計上せず、Rustが列挙した正しいモジュール名で実行した。証跡は `mac-candidate-verification-bBMwdB1P/resident-model-loop-iTYSp5aI/`。

#### 固定版4台での新規機能試験

旧テスト生成物19本の完了記録・digest・非使用を照合し、物理空きが約4.16 GB増加した。旧ビルド中間ライブラリ30本の透過圧縮では、論理内容のSHA-256・アクセス権・mtimeを照合して元のパスに保存した。圧縮後の実空き25,996,537,856 Bで、`75d4486c3` の4台を別の新規genesis `0f42deac…` 上で起動した。

原資 :40・:41・:42 の4台一致、50 BILIの通常送金のUTXO収載、同一DB再起動後の共通tip・状態rootを確認。SmolLM2のコンテナ登録はDAA 16で全4台のcontainer rootが一致。同genesisの4台の観測値は authorized=false、miningAuthorized=false、effectiveAdmissionBlock=null、marketExists=false、selectedEpochAllocation=null。モデル採択・採掘許可は未成立。初回ROLE復旧は定められた3席の署名・通常の資金入力を使い、DAA 42で取引 `e2278460389e…` が収載され4台で照合された。署名前の古い見積は拒否され、新しい見積で進んだ。先行Blue・後継Greenの異なる入力と、各20,089,560 Bの資料予約見積を準備。証跡は `fresh-functional-clock-t5x76jjE/native-four-container-bound.json`、`four-node-funded-recovery.json`、`two-fresh-job-inputs.json`。

隔離genesis `0f42deac…` の初回資金配賦は、Miner・Panel用40出力とholder用65出力の計105出力を4台で照合した。分割手数料実績は0.2625 BILI。停止直前の4台共通観測はvirtual DAA 205、最後の収載記録はDAA 206・Blue 413。保存した264個のDBファイルから引き継ぐ。証跡は `fresh-functional-clock-t5x76jjE/{worker-fee-outputs-confirmed,holder-fee-outputs-confirmed,stopped-75d-handoff}.json`。

後継世代用には同じgenesisの既存bond 0〜3に限り、各26出力・計104出力、各0.1 BILIを追加承認。分割手数料は1件0.005 BILI・通算0.52 BILI以下、役務手数料は配賦額の内側で通算0.728 BILI以下。各世代の原契約・役割・期限を照合してから使用する。承認記録は `fresh-functional-clock-t5x76jjE/successor-104-authorized-scope.json`。この承認の時点で新規Job・Claim・G14 Final・受賞はいずれも0件、実時間の推論開始間隔は未観測。

後継104出力の配賦が完了した。DAA 260・Blue 521の同一選択ブロック `e0b314f7…e8ee76b` で、4台それぞれのUTXOから各席26出力と初回105出力を照合した。合計209出力は非重複・未使用。後継配賦10.4 BILI、分割実費0.26 BILI、役務費支出0。中断後は署名済みの同一取引を再送した。全台正常停止。証跡は `fresh-functional-clock-t5x76jjE/successor-holder-fee-outputs-confirmed.json`。

4台の全4モデル（BASE、Qwen 8K、Qwen 2M、SmolLM2）を同一tipで照合した。いずれも採掘許可・市場・選択epoch配分・委員登録が未成立。SmolLM2には実コンテナがある。既存契約で新規Jobに使える採択済みモデルはこの台帳で0件。証跡は `fresh-functional-clock-t5x76jjE/four-node-selected-class-inventory-1796947397729934000.json`。source要求はcoinbaseに記録し、source専用のlifecycle費用は0。

通常経路の障害処理は、CLIが通信切断時に同一profileへ再接続し、署名済みjournalから同一packetを再送する。予約不足はselected parentで再見積りし、EXEC期限切れは記録後に次のJobへ進む。資料取得は認証済みoffsetで再開し、Panel遅延は元の期限まで待機する。未承認・未解決Court・原本不一致時は成功として進めない。今回の4台実走で確認した復元・再送は初期役務と資金配賦の段階まで。新規Claimの実行中に各障害を起こして次のJobまで進む検証は未完了。

2026-12-11、追加の署名を行う前に `b7090dcf8` の隔離ノード・CLIでMAD2委員の元条件を実照合した。停止済み台帳を4台分複製し、各ノードが他の3台と接続し、全台同期・同じ選択tip・virtual DAA 261を確認。通常CLIの委員レビューで、直接指定とRPC接続後に渡す照合済みtipの出力が一致し、異なるtipは署名前に拒否された。slot 0〜3のbondは4〜7、各201.65333013 BILI、役務期限DAA 4136（排他）、証拠窓64 DAA。台帳への登録・投票は行っていない。4台を正常終了後、元DB292ファイルのSHA-256を照合した。証跡は `mac-candidate-verification-bBMwdB1P/four-peer-mad2-review-og2TVGRK/{mesh,public-review,observation}.json`。

#### 通常workerの実モデル取得と登録入口

固定版 `8a6e3f320` の隔離profileで使うSmolLM2（1,866,691,136 B）を、製品版の `palw-evidence` がloopback HTTPで配信した。通常workerと共通の登録モデル取得関数を空のキャッシュで起動し、HTTP 206、network・class・inventory、取得後のファイル全体のSHA-256、2回目のキャッシュヒットを照合。配信準備6.97秒、workerの初回取得とキャッシュ照合を合わせて38.69秒。証跡は `mac-candidate-verification-bBMwdB1P/ordinary-smol-cold-UVxlElOZ/result.json`。同版のholder回帰64件はすべて合格し、前回の試験readerに起因する3件を含む。ログは `v7-native-full-model-ol7f85vn/all-holder.log`。

`bd905c37d` で通常Minerの登録要求からローカルモデルパスを省略できるようにした。採択、登録class、inventoryとgenesis由来のnetworkを照合して事前取得し、選択先端とEXEC窓を再確認して署名に進む。モデル取得時の登録と推論を計測で識別できる。`fe8500fe5` で配信用helperも完全なsource commitを表示する。両版のMacオフライン回帰は各490件成功、skip 0。空キャッシュからの実モデル試験は、取引・新規Claim・Final・受賞を生成しない。実台帳における新規2件の連続処理、選出Panelの再実行、4台Final、原契約の報酬拘束、600秒周期は未実証。

#### 隔離devnetの委員登録と原資（2026-12-11）

`03c6a519d` で通常ノード、隔離ノード、CLI、資料供給helperの4成果物を固定し、SHA-256を記録した。通常登録のモデル指定を省略する回帰と取得段階の識別、holder 64件、通常Miner 71件が成功した。同じ固定版のモデル1,866,691,136 Bを空のキャッシュへHTTP取得し、元ファイルのSHA-256と再利用を照合した（37.70秒）。証跡は `mac-candidate-verification-bBMwdB1P/registration-checked-XoDeOut2/` と `checked-registration-model/result.json`。

同版でgenesis `0f42deac…` の元4台を再開し、承認された委員登録・資本・Panel用の8出力（各4.16625 BILI）を収載。分割料合計0.02 BILI、通常ROLEの初代4件のKEY登録を4台で確認した。MAD2委員4席の同意を署名・保存し、同意取引を作成した。続くモデル登録は、配賦先worker0の鍵がgenesisの指定registrantと異なり、署名前の照合で停止した。停止時DAA 276、Blue 553。同意取引は未送信で、委員登録・BFT投票・モデル資本配賦・現台帳の新規Finalは未成立。保存先は `fresh-functional-clock-t5x76jjE/{stopped-after-model-operations.json,model-bootstrap-preparation/execution}`。承認済みの元8本と原署名を保存し、登録料1本を指定registrantに移す訂正取引を別に扱う。

### 全工程のPreflightと無人運転の判定（2026-12-11）

以後の進捗は[統合試験計画・残件・段階別合格条件](docs/devnet/testnet12-integration-readiness.md)および[全体状態遷移・依存関係](docs/devnet/testnet12-lifecycle-contracts.md)で管理する。隔離台帳ではSmolLM2のBFT YES、採掘許可、市場生成、資本配賦のpendingまでを4台で確認した。元の選択枝での実効化はDAA 1452が必要。経済的成熟、次回Jobの成立、無人連続合格は各々の証跡で判定する。

### 2026-12-11 通常Minerの容量検査と無人起動判定

隔離v7の固定ソースは `1cda7eff514d55eec72b1e1e2cd63c6c384661bf`。通常CLIの2 Job見積もり、事前資金検査、選択親と元契約の確認を[統合試験計画](docs/devnet/testnet12-integration-readiness.md)に従って検査する。実行記録のディレクトリは `native-lifecycle-preflight-v5mhs3gh`。

|段階|確認済みの証跡|判定|
|---|---|---|
|ビルド元の固定|commit-fixture 終了0、生成した40桁commitが固定値と一致|合格|
|Pythonドリル回帰|固定checkoutの scripts/drills/tests を全件実行、639件、11.008秒、終了0。python-drill-regression.log|合格|
|Rust候補と通常CLI→Pythonの接続|固定checkoutで一括ビルド開始。実出力の接続試験を同じ候補に含めた|結果待ち|
|2件の新規Claimから自然受賞まで|資本発効、起動前検査、同一ランでの4台Final・報酬拘束を照合する|未実証|

`1cda7eff5` の隔離ビルドは終了101。既存P2の登録見積もりの呼び出しが、変更後の引数型に未対応だった（isolated.log E0308）。候補を `06b1345c8` に更新し、P2の元署名資料を明示的に渡す変更1行で一括ビルドを再開した。記録先は `native-lifecycle-retry-aCDxVqvA`。旧版のPython回帰639件と修正版のRust結果は別の結果として扱う。

修正版 `06b1345c8` の固定checkoutでもPythonドリル全639件を再実行し、終了0。証跡は新記録先の `python-drill-regression.log`。Rustと実台帳の判定は別に記録する。

修正版の隔離ノード、CLI、証跡helperのビルドは終了0。遷移profile出力は埋め込みbuild情報を除き基準と一致した。成果物SHAは修正版記録先の `artifacts.json`。そのCLIで現時点の入力を先行検査した結果は7検査成功・エラー0・保留7。保留は選択枝に依存する登録・Miner・資料提供・seriesと後続役務の運転入力。証跡は `schema-preflight/fixed-06b-native-input-review/report.json`。Rust回帰、通常ノードのビルド、実台帳Preflightは未判定。

公開条件をユーザー改訂に従って更新。固定版の一括検証、4台の起動条件照合、新規2件以上の無人Final・自然受賞・報酬拘束と次Jobの実証を公開前に完了する。障害復旧と経済処理の統合実証は公開Testnetで実施する。[段階別の合格条件](docs/devnet/testnet12-integration-readiness.md#合格の単位)

隔離v7で元の発効DAA 1452を経過し、DAA 1453の同一選択枝を4台で照合した。登録bondはactive、モデル実効資本は20,165,333,013 sompi、pendingなし。証跡は `model-bootstrap-preparation/execution/four-node-effective-model-capital.json`。初回Job開始前に閉じたDBの証跡は `stopped-after-model-operations.json`。これはPreflightの資本条件の証跡であり、再開後の全資源・署名・原期限の照合と2件連続の実績は別途判定する。

固定版 `06b1345c8` の一括検証runnerは終了0。通常ノードを含む4成果物のcommit/SHAを `native-lifecycle-retry-aCDxVqvA/completed.json` に記録。Rust回帰26グループが成功し、通常Minerの76件にRustの2 Job見積出力をPython Preflightへ直接渡す接続試験を含む。公開前条件1の証跡とする。4ノードの起動前検査と無人実走はこれに含めない。

4台再起動の初回はnode 4がTB1 holderのbindでEADDRINUSEとなり、Job起動前に停止した。既存のRPC/P2Pに加え、実operator設定からVSSのroster別listenとsuccessorのlistenを列挙し、全ポートの重複と占有を起動前に検出する。今回の起動を無人運転の合格に含めない。

競合元は同じ隔離runのモデルHTTPとnode 4のsuccessor（両者127.0.0.1:32253）。holderを維持し、モデルHTTPとそのクライアント設定を32280に変更した。旧台帳一覧388件と失敗起動後の一覧400件は `preflight-port-recovery/` に保全し、元の署名journalとJob未開始を確認。全待受の事前bindを通過したため、同じ06b固定候補で再起動後の元資本と40用途の現物を再検査する。

再起動後のライフサイクルPreflightは `claim-worker-launch/preflight-1796968052681156000/lifecycle.json` で開始不可。元EXEC締切1482を経過し、4台照合中に選択点も移動したため、別の選択点で取得したMinerの見積や資金を合算しなかった。空き26,898,849,792 B、追加見積2,188,124,096 B、確保下限24,719,239,750 Bで8,514,054 B不足。署名・開始許可を発行せず、新規Jobの実績0。次回は正規の後続窓と資金権限、稼働前に残せる空き容量、同一選択点での再照合を確認する。

旧候補 `v7-native-full-model-ol7f85vn` と `v7-reviewed-mad2-z6scc9_8` の使用中でない成果物6本を透過圧縮し、SHA・コード署名・属性を再照合した。実空き27,787,624,448 B、前回必要量との差880,260,602 B。証跡は `verified-retired-preflight-compression-BmRrGiYT/audit.json`。固定06bの実行ファイル、DB、鍵・署名journalは変更対象外。次回は実際の使用量を改めて判定する。

ユーザーは隔離devnet `0f42deac…` の正規後続2枠（EXEC締切の候補DAA 1822・2162）について、既存の未使用資金を同じ用途で再利用し、実選出後の割当と元期限に担保責任を再設定することを承認した。担保合計上限71,533.22890026 BILI。次々世代holder向けは最大104出力・各0.1 BILI、配賦合計10.4 BILI、分割手数料各0.005 BILI・総計0.52 BILI以下、役務手数料は配賦額内で最大0.728 BILI。該当する実選出とPreflightの確認後に署名・送信する。元の失効枠を復活させず、新しい原資・宛先・用途への範囲拡張なし。

### 後継2世代の通常holder接続

`06b1345c8` は候補選出後のactivationを1回だけロードし、全体で単一の `duty_keys`、`Fees`、署名bundleを使用する。最初のactivation後に `deferred_duty` が空になるため、次々世代の承認追加を既存ファイルの上書きでは扱えない。元の世代の署名・資金・再送を復元できることを前提に、追加承認は実選択親と承認digestで区別し、世代ごとの独立journal・原資・one-time intentを保持する。後段の選出まで次々世代の署名を作らず、先行世代の未決役務は並行して処理する。

受入確認は、元の単一世代設定と既署名journalを新実装で復元できること、後続承認を別の親・役務・資金へ転用できないこと、2世代の資金根が重複しないこと、両世代に未決状態があり再起動した場合も元の署名を再送できることを含む。固定候補の通常workerと台帳の実選出で検証してから運転に使う。

世代番号は承認の実親に対する相対値として扱う。通常holderの `permitted_generation` は `initial_assignment` と `initial_authority` を起点に正規の子をたどるため、実ネットの第2世代も、実第1世代を親にした独立承認では相対世代1となる。したがって `maximum_successor_generations=1` と相対世代1の費用行制約を維持する。Minerは実第1世代をExact指定し、第2世代にはその実authorityの `successor_of` を利用できる。実行記録の名前空間を新しいシリーズにし、旧source-only契約の有効期間は延長しない。

隔離v7の第1後継ROLE候補はDAA 1601で自然選出。元の席順はbond 0・7・3・4。現holder授権はbond 0〜3のため、選出された中で既存授権に該当するのは0と3。2席のローカルscope署名は台帳のKEY登録ではなく、原deadlineExclusive 1629経過後のDAA 1631でKEY 0/4・HCR 0。証跡 `next-window-recovery-review/selected-generations/{first-role-seats,end-1631}.json`。4台正常終了、新規Job・追加配賦0。DAA 1822/2162枠の起点である引き継ぎは不成立と記録し、現台帳の正規回復可否を確認する。

次回隔離運転の準備条件に、正規ROLE候補全員の鍵・役務原資・通常workerが起動可能なことを追加する。元genesisのDAA1631の台帳・資産・履歴・署名は保全する。期限外の補充や再投票は採択済み経路として扱わない。次回案の費用は初回4席65本6.5 BILI、候補8人の後継役務208本20.8 BILI、Job40本349.985 BILI、モデル・資本・資料提供準備8本33.33 BILI。暫定上限321出力410.615 BILI、分割料1.605 BILI。配置と初期送付の要否を確定するまでは支払計画として使用しない。Preflightは4台の読み取りを並行化し、実選択点が動いた観測は全体を再取得する。同一接続上で同時問い合わせをせず、異なる選択点を合算しない。

8候補構成の初回資源見積は8ノードのフルメッシュ28接続、各7ピア、ノード40待受＋holder 8＋provider 2。初代役務を持たない席には初代の原資を付けず、選出限定の専用承認を使う。旧手順でowner6に渡していた50 BILIは今回の40用途の原資ではなく、treasuryの既定入力を第1回のnative見積から使用できるため暫定配賦には含めない。既存4台のDB物理消費は231,871,168 Bで、8台分は試算段階。実起動時に8台の同一genesis・選択点・接続、物理空き、DB増加、RSS・メモリ圧力、候補全席の通常holder経路を確認する。同一Macの結果を独立operatorの実証に含めない。

同一選択点の取得改善 `12cc0fb53` では、各ピアの接続は直列、独立4接続は並行で観測し、選択点不一致時は元のEXEC窓内で最大3回まで全体を再取得する。Pythonドリル全641件が終了0（10.874秒）、証跡 `native-successive-roles-0s2PYtix/python-regression-12cc0fb53.log`。同じディレクトリのRustビルド対象は別途固定した `a0a896583`。新8候補・後継専用holderの運転実績へ流用しない。

新隔離devnetの署名なし準備試験を固定版 `06b1345c8` で実施した。8台すべて同一genesis・DAA 0、各7ピア、計28接続、全mempool空、全台終了0。79.54秒で最大合計RSS 1,327,087,616 B、メモリ圧力観測の空き指標は最小77%、停止後DBの物理量は計2,490,368 B。8候補の公開routingを4席の全70組で照合し、照合対象の用途・運用鍵に重複なし。署名・送金・採掘・Jobは0。連続2 Job用の見積もり26,907,363,846 Bに対し実空き最小26,352,431,104 Bで554,932,742 B不足。候補版の通常holder接続、資金配賦、連続運転は未判定。証跡 `fresh-eight-preparation-0KpJ9ybS/probe-1796969901095504000`。

8ノードの停止後に新台帳176ファイルのSHA-256を封印し、旧台帳451ファイルを再照合して一致を確認した。証跡 `fresh-eight-preparation-0KpJ9ybS/passive-eight-closed.json`。旧試験の生成済み実行ファイル5点は、既存マニフェストのSHA-256・署名・属性を照合して同じパスでAPFS圧縮した。作業終了時に実空き28,215,992,320 Bを観測。証跡 `verified-retired-eight-node-reclaim-VxsDwv3W/audit.json`。次回実走直前に実空きを再計測する。


### 2026-12-11 — Remote Desktopで公開前の残作業を再開

対象は `docs/devnet/testnet12-release-remaining.md` の3条件。新genesis `07f13d25…` の既承認321出力・2 Jobの範囲を維持する。公開有効化・VPS配備・QF1解除と公開後の長期・独立実証は別判定。無人連続運転の合格件数は引き続き0件。

8候補の静的・実動Preflightを拡張し、全候補のprofile、起動PID、完全接続、有限holder scope、channel routing、独立DB・custody・Court保存先・実空きを検査する。通常起動補助は4/8台を起動し、`observation_nodes`で固定した4台を同じ順序で選択状態・受賞照合に渡す。旧4台の構成を保全し、新8台は各7ピアと各1組のprimary/backupを要求する。

全Python回帰はML-DSA-87対応OpenSSL 3.6.3を明示して650件成功、スキップ0、終了0（12.271秒）。証跡は `mac-candidate-verification-bBMwdB1P/eight-node-python-final-1796971661129076000/{result.json,regression.log,python-changes.diff}`。入力欠落、8番目の鍵・接続不足、4台保存組の部分欠落、外部IP、容量1 byte不足、非既定4観測台の照合拒否を含む。これは実台帳Preflightの合格ではない。

通常holderの監査で、初代費用を持たない後継専用候補が `HolderService → has_funding → publish_funded → funded → Pending.activate` の入口に到達しない欠落を発見した。serviceとfundedのdispatch述語を共通化し、未署名のdeferred/additional scopeも既存の選出確認へ到達させる。実選出・元期限・原資・archive admission・非巻戻しjournalの検査は維持する。未選出、archive保留、古いcut、scopeなしを対象とする3件のRust回帰を追加。根拠はRFC-0006の候補資格・選出後義務、RFC-0019の認証済み後継待機、RFC-0020の通常経路による連続受賞。

この修正前の `b846d4be8` 一括buildと追加core回帰は、どちらも子プロセス・compile未開始の待機状態で停止した。証跡は `native-eight-candidate-U6QrQO47/superseded-before-build.json`。先行 `a0a896583` は通常nodeまで終了0、4成果物を `native-successive-roles-0s2PYtix/completed.json` に保持。旧候補の成功を後継専用8候補の合格へ流用しない。次の固定候補で通常node・隔離node・CLI・helper、通常Miner/Preflight接続、holder、既知公開GC2と旧契約を一括検証する。Mac検証用dev profileと最終配布releaseは別に記録する。

新runの初回setupでは、通常の初代復旧generatorに従いgenesis bond0〜3を新operatorのcanonical順 `[3,1,2,0]` に固定する。初回recovery previewは候補を抽選するのではなく、前任3/4が承認する4席の資格・計画・容量を検査する。承認plan原本を変更せず、この解釈と新authorityを `initial-setup/initial-cohort-interpretation.json` に記録した。後継は全8候補からの正規ROLE選出を維持する。新genesisの321用途・5本の元原資chain・元窓を無署名で具体化したが、固定候補と同一選択枝の実UTXO確認を終えるまで送金・署名・Job開始を許可しない。

### 2026-12-11: isolated eight-candidate initial carrier durability

- Before starting the approved new-genesis setup, added the existing durable signing journal to ordinary `palw submit-object`. A single exact-input lifecycle carrier now retains its intent and completed native bytes, supports a late reviewed-tip input, refuses incomplete-intent re-signing, and restores only the original packet for transport. Fee estimation no longer invokes the signer. Eight targeted Rust regressions were added; compilation and execution are still pending in the fixed batch.
- The read-only lifecycle capacity review now includes the separate Panel-provider received-material directory and supports the approved fixed local model artifact. The complete Python suite passed again with explicit ML-DSA-capable OpenSSL: 650 tests, zero failures or skips. Evidence: `/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/eight-provider-python-1796972937358882000/result.json`.
- The next fixed batch includes the successor-only holder dispatch correction, eight-candidate/four-observer checks, ordinary/private node, CLI and helper, normal holder/miner/material regression, the carrier journal regressions, and all 34 selected public-GC2/old-contract core cases. Existing prior runs, original windows, keys, ledgers and financial approval are retained. No new-genesis signature or submission has been performed yet; unattended successful fresh-Claim runs remain **0**.

### 2026-12-11 21:24 JST — 引き継いだE9の停止判定とLinux通常版ビルド完了

利用者の「ここから引き継いで」に基づき既存runner11930と既存Linuxビルドを追跡した。稼働中のE9のコード・設定・入力は変更せず、二重起動・二重ビルドを行っていない。固定候補はe8e76898e4161511c4fa43d4c128ee62d721629c、tree816ff02803b64e87700710b02ebf1f14ab0e2526。RのHEAD5262e95ee17374b18310115d6e678c88ef8b32a8との差分にRust/Cargo変更はない。

- 固定Macバッチは通常/private node・CLI・helper、Rust28群、公開core34件、Python650件・skip0が完了済み。`native-eight-dispatch-ccuiaoiw/all-fixed-verification.json`（SHA256 4f160f01023bd2ee4c1397a64b73c7c21f29d52118090839a1b7386bc3ae2c68）を再利用する。
- E9 `fresh-eight-preparation-0KpJ9ybS/runtime-eight-1796988475607379000` は通常holder8台で継続し、保存済み進捗21:22:37 JSTにDAA1452/blue2911を観測。初代EXEC1482までに通常worker準備と正式Preflightが完了せず、`lifecycle-preflight-1.json` はoriginal EXEC window elapsedで拒否した。8 passed/9 blocked/8 deferred、startAuthorized=false/signing=false/submission=false。Preflight SHA256 4f68a33787c2da0e311acc04133ad36ad617b9e70053786a518a217d2dace33b。
- 21:24:44に停止、21:24:46 closureはerrors[]/remainingNativePids[]。停止時4台共通cut1498/blue3003、Claim候補0、ordinary-workers未開始。`stop-obligations.json`（SHA256 5374fbc526396399467504b38df30dc3b398c2efbb1278e0719a7cf2ec2bc2f2）はcollectionComplete/obligationInventoryComplete/allObligationsSettled=false、drain2034未到達、資料削除不許可。元DB・321配賦・4KEY・MAD2・資本収載・署名/曝露journal・資材を保持。collector自身の署名0/送信0を全履歴へ一般化しない。独立読み取り監査 `private-acceptance-readonly-1796992142293-e9-stop/audit.json` SHA256 eb49f4fc24bc3eb39702f3fa15b86a5466b0a9bdbc4e0741d5b0312e5d3310ea。
- 利用者が承認済みの累積setup1800秒、全体停止2026-12-11 21:48:34.753913 JSTを維持。元のDAA/blue期限、100倍時計、資金/手数料、新規Job最大2件を変更していない。元計画の初代EXEC1482は停止cut1498より前であり、同じ2Job計画の再実行や壁時計延長だけでは合格にできない。次の実行契約は未承認・未実行。無人成功0件。
- 通常Linux x86_64-musl node/CLIのL3は21:20:22にPASS、6723.828秒、private featureなし、release profile不変、offline/locked、一重Cargo。node206430488B/SHA256 841c2dfdf9a719f6f8d4cb042a78089b088e89b22a8a707d6ec68635bebd64ee、CLI132409496B/e263f9508251be27520c89cfdb2a50c2695d872c7cc79c983c3f426760627e4a。静的ELF64/x86_64、interpreter/NEEDEDなし、埋込みfull e8を実物で照合。`linux-musl-e8-build-resume-1796984817478940000/completed.json` SHA256 d6809f14a7a7f3100f8cc275014d7b3cbecf2ec0b56cdd79fa874e54c30551eb。
- 完成物を既存の凍結V2検証一式と `public-linux-e8-execution-qitkacqm` に結び付け、全44ファイル339182473Bを独立照合。seal SHA256 2a22ae9a19ee44f3206d0372a1a7acfbcb7996b7bb81411a983a77977a6103f0。Macの既存容量下限+margin25256110662Bを維持し、実コピー時26観測の最小空き29042962432B。独立実物監査 `linux-namespace-controller-e8-vxmizymd/independent-actual-linux-binding-review-1796992055472.json` SHA256 2aa1f24c0d043cc652724d694c770e8ee1a6360ad48eb1a504b4dc3d8a277c39。
- Seat5 root@5.104.81.23の新規/root/misaka-e8-public-smoke-1796991971173796000へ44ファイルを送る静的転送計画（SHA256 8d1ddc2cabb5503b2ce63bfaec6bfcc7332f7502a9c85e826c23c6eab3f01096）は、自動承認審査に具体的payload/宛先への利用者承認不足として拒否された。転送未実行、具体的転送と90秒上限の隔離起動確認を利用者へ承認依頼中。秘密鍵/DB/journalを送信対象にしない。公開配備・サービス再起動はこの承認依頼の対象外。
- 凍結Linux smokeのRUST_MIN_STACK=67108864と実機RLIMIT_STACK/CORE・メモリを記録する最小入口を準備し静的レビューした。入口はHOME/env/limitsを変更せず既存controllerへexecする。Mac8台の16777216と区別し、未実行のLinux smokeを合格に数えない。公開候補の設定照合・実Linux実行・3段階合格・公開切替の適用承認は残る。

証跡の共通親は `/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P`。最新の残件と操作境界は[公開までの残作業](docs/devnet/testnet12-release-remaining.md)・[次のCodexへの引き継ぎ](docs/devnet/testnet12-next-codex-handoff.md)へ反映した。公開4ノードの変更、tag/push/Releaseは行っていない。

### 2026-12-11 21:55 JST — Linux実機起動PASS、資本の部分合格、Preflight重複除去

利用者の明示承認 `call_59f882e0df654ecda41d82ddd337b744` を受け、指定44ファイルを既存Seat5の新規隔離ディレクトリへ転送した。自動承認審査による初回拒否は未実行として保持し、同じ固定計画への承認後に実行した。転送41.122秒、SSH exit0・強制終了なし。転送先/root/misaka-e8-public-smoke-1796991971173796000、READY manifest SHA53bf9ffeac713d081efdd990b298af81e2b2f2374e0e89b5fbfbffb8450d9365。

固定controllerとOS入口でLinux隔離試験を実施し、59.830秒でSSH正常終了。controller/inner/outerはすべてPASS。nodeとCLI5用途の全6closureはexit0・PID消滅・fallbackなし、nodeの停止はSIGINTのみ。4使用ポート解放、元HOME/config/registry/mount namespaceを保持した。実OSはstack soft8388608/hard無制限、core soft0/hard無制限、native RUST_MIN_STACK67108864。Linux専用容量基準S=17740709888、A=339308544、runtime枠536870912を維持し、最終runtime688128/log368640B。最終Mac空き29100126208Bとstdout1510/stderr248Bも再確認した。

実observationは公開genesis/params/schedule/fencesと一致し、CLIのfullVersionはmisaka1.1.0/full e8、必要34flagsと3 ALWAYS-ON DUTY表示を確認。署名/送信/公開接続/追加blockは0。終了後のSeat5公開サービスは元PID520675/startTicks446920014、元2b67実行パス/SHA145099f419dcf57e74d34d84bc2fb0c23a0a0e4899b79007f63b1def8572d05a、active/runningを維持。公開サービス変更・再起動・配備は行っていない。

証跡は `linux-namespace-controller-e8-vxmizymd/actual-linux-smoke-audit-1796993531566888000`。主監査SHA6ef76551221ea3f470f36153d3dc86b1237e19c7b4c89aa589ecabe7aeb19daf、inner f4232634c962018ed07c421f7afeebb09a7043c596785ef66ced124d064cbfad、outer9091b0c398bb0b396432a9de56cf3bc4fc62dfe9b8bdeba6d2d9b9ec00fae31e、実observation643eef4c1abf52dcdf6403552158efdbdb4a036b569f0e9229d2d59a1a4828cb、実観測照合d76d16b4880eb305288a026636eac53fcb87f752d949a4acb294a19834b930bc。独立reviewは同controller親の `independent-actual-linux-smoke-review-1796993998774662000.json`、SHA8122be585d62a227d096bb02e2452ea7fa2bc2d4f88ba84bf55ac776aabf5222。合格は通常Linuxの当該profile・当該stack設定・新規DBでの隔離起動に限定し、現行公開DB履歴、公開配備、新規Claim、経済成熟、長期無人運転を含めない。

E9の追加確認では、`model-bootstrap-preparation/execution/four-node-effective-model-capital.json` SHA015496c64d4df13f747a22b3345cab7632932e510b8430ec67c095a4fe8fb8e4が21:22:35.949737、DAA1452/blue2911、同一4台cut・モデルeffective20165333013sompi・marketOpened=trueを記録していた。資本実効化の部分合格は成立している。正式Preflight・無人2Claimの未合格とは区別する。

E9の資本確認からPreflight拒否まで128.799秒。通常権限検査はseal11+attach11+audit11+audit重複10でlive quote前43回だった。既存 `prepare` 内の検査結果を同じ呼出しの出力専用listへ返し、auditの重複10回だけ除く修正をRの2Pythonファイルと2試験に適用した。元の6要素API、全ledger/cut/UTXO/資本/容量/期限・retry条件は不変。33fixtureがPASS、subprocess/socket実行禁止イベント0。live quote前はなお33回であり、失効した1482窓が修復されたとは扱わない。V/F/Rust/既存候補配布物は変更していない。適用証跡 `late-preflight-repair-applied-1796993313332887000/applied.json` SHAcd3972828fff9ef3692da4f406c7d694f015f7b5c0b3d90f56ec910c6312266a。

新しい07f13正規第1・第2後継案はまだ未承認・無署名で、元Job0を復活させない。未署名案 `unsigned-next-contract-e8-1796993526667/proposal.json` SHAe3cdd6ca891cd1b7d2833725fc35b7754c65c02a62cee134f70e3315e2b6ff4bと資金補足 `unsigned-next-contract-funding-e8-1796994376067/supplement.json` SHA2cc85f8bab05a55d3f69864560f8ed63530618d62a15e18794ca920f6ad0b075を用意した。208宛先・用途を元8候補から導出し、追加配賦20.8BILI+分割fee上限1.04BILI、元4roleFloat chainの記録上終端change372.0175BILI内に収まる。40Job根349.985BILIも同じ用途に対応付けたが、現在の未使用状態・journalはlive4cut確認待ち。2Claim責任71533.22890026BILIとROLE責任は別カテゴリであり、新gen2のROLE追加4BILIによる累計8→12BILIには別の明示承認を要する。次の起動・配賦・署名は行っていない。

### 2026-12-11 22:29 JST 07f13 正規後継2 Jobの承認と排他管理

新規の1〜5をユーザーが承認した。RDC側の実行担当は /Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5 の series.py に一元化する。別の準備担当は実行前に競合の有無と、唯一の開始票 /Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/new-series-01.started.json、/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-preparation-0KpJ9ybS/preparation.lock と選択状態を確認する。同じ対象を別の会期として二重起動しない。承認記録 /Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5/approval.json SHA256 8488423300aef40cdf92b9d324f66ad3d8acb86a71d77d956c12bf5339857a52。署名・送信は各段階で照合後の既存native処理に限る。
固定 e8e76898e、隔離07f13、旧321配賦・署名journal・時計・8 DB・元期限を保全。旧1482は失効。新規208本20.8 BILIと分割上限1.04、役務料は内数、追加ROLE責任4と2 Claim責任71533.22890026は別枠。旧4釣銭、40 Job、2 providerを元用途に限定。新launchから最長7200秒、setup残748秒、旧HCR<1629・追加scope起動blue<3330・EXEC1822・次HCR<1969・EXEC2162・drain2374を維持。
[状態遷移](docs/devnet/testnet12-lifecycle-contracts.md) と [引継ぎ](docs/devnet/testnet12-next-codex-handoff.md) のRFC-0004/0006/0008/0011/0012/0015/0020対応を継承。資金は funding、正規継承は succession / second、同一cutは live_review、通常実行は workers、終了観測は series_obligations が担当。標準の署名・Native受付・責任・Mass・容量・再開条件を保ち、登録時の未来の値は実台帳で再検査する。準備時点で新しい合格数は0。


## 2026-12-11 22:29 JST — 新契約の実行準備と公開設定への証跡接続

- E9は元EXEC1482超過により停止したまま。新規2 Claimの同一無人ランの成功は0件。公開サービスの配備・切替は未実施。
- 新案の追加208出力は8候補20.8 BILI、分割fee最大1.04 BILI、元ROLE釣銭4本からの合計送出上限21.84 BILI。2 Claim責任71,533.22890026 BILIとROLE責任は別枠で、ROLE累積上限8→12 BILIの追加4を承認対象として明記した。補足SHAは `2cc85f8bab05a55d3f69864560f8ed63530618d62a15e18794ca920f6ad0b075`。新契約の承認回答待ち。
- `next-generation-execution-e8-b5mpaqwg` に未起動のdriver・配賦・worker/Preflightを準備中。旧consumed09や失効Job0を再利用しない。新setupは既消費1052＋残748秒を共有し、待機を含む壁時計経過で計上する。1原点7200秒、paid前1回の設定引継ぎ、blue3014／3330、HCR1629／1969、EXEC1822／2162、drain2374を維持する。
- 実Job1 Exactは第1後継のduty assignment、Job2 successor_ofは同じ後継のauthorityを別々に束縛する。元Job40根とproviderCloseBlue／Greenの2根は同用途・元fee capの継続候補で、4台同一cutのUTXO、mempool、journal、alias確認を必須にする。元案のauthority表記は実装時にこの意味を明示し、世代・金額・期限は変更しない。
- `public-update-linux-qualification-e8-1796995741460503000` で、固定済み4台向け差分案へ実Linux smokeと独立監査を接続した。元提案SHA `8e0b4ceace41ccb28a1c97fe90493d4ef57725f5d9d32870282ccb54ede53fc1` と各unit実bytesを照合し、同一e8・RUST_MIN_STACK=67108864条件の試験合格を記録。新しいnative/SSH/公開変更は0。正式4台Preflight・無人2 Claim・新e8公開切替承認は未完了。過去QF1／発効承認は維持する。

## 2026-12-11 22:43 JST　07f13 新2 Jobの承認と、追加配賦前の停止

ユーザーは隔離の1〜5を承認済み。以前の「未承認」は提案作成時の状態。承認は [next-series-07f13-1to5/approval.json](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5/approval.json) に保存した。新規208本の配賦と分割上限は合計21.84 BILI、追加ROLE責任4と2 Claim合計責任71,533.22890026は別枠。公開更新は対象外。

- 開始票は [new-series-01.started.json](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/new-series-01.started.json) の1件。12月11日22時34分12.733590秒に起点を固定し、絶対終了は12月12日0時34分12.733590秒。旧1052秒を含む累積setup上限1800秒は起点後748秒、12月11日22時46分40.733590秒まで。承認待ちも経過に含む。別の開始票を生成しない。
- 旧321件の配賦journal、署名前拒否15件、Job40本とprovider2本の未開始記録、4原資、追加宛先208本、追加8枠を照合した。最初の起動はメインスレッドのOSスタック不足で8台とも異常終了。旧ランのソフト上限65,520 KiBを親シェルで復元し、Rustワーカー16 MiBで復旧した。全8台の新しい時計応答・完全接続・4観測台の同一ブロックを確認した。
- 資金処理が開始票の元プロセスIDを要求し、復旧プロセスを拒否。新規の資金署名・送信前に停止。選択点はDAA 1498／Blue 3003、元の選択親・状態root・UTXO commitmentと一致。時計の指示値も不変。8台ともexit 0、残存0。新配賦0、Claim 0。全債務清算や資料解放は判定していない。
- [停止照合結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5/closed-01.json)、[4台の停止点](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/last-cut.json)、[全8台の接続](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/evidence/stack-recovery/live-ready.json)、[試験31件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-1to5/tests-closed-01.log)。復旧時に開始票・直前の終了記録・所有PID・排他ロックとコードのハッシュを連結する変更を準備。オフライン検査は合格、実運転の復旧確認は未了。
- 次は累積setup枠の判断。延長は適用していない。元の時計・開始記録・期限を保全し、残時間が不足するときは送信を始めない。再開できた場合も4原資＋40 Job＋2 providerの未使用・競合を4台の同じ選択点で照合し、各段階の正規認可後にのみ進める。旧1482、E9、別の準備中の実行コードからの重複起動は禁止。実親のHCR・新権限、正式Preflight、2件の完全再実行・Final・自然受賞・報酬拘束と実間隔は未確認。

## 2026-12-12 02:26 JST　隔離07f13で追加配賦を開始

累積setup 3,000秒と新しい実行枠1回をユーザーが承認した。[時刻の変更記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-series-07f13-window-02/setup-authorization.json) と [開始票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/execution-02.started.json) を固定。前回は停止まで240秒、既消費合計1,292秒、今回のsetup残りは開始時点で1,708秒。開始は2026-12-12 02:25:04.911266000 JST、setup期限は2026-12-12 02:53:32.911266000 JST、絶対停止は2026-12-12 04:25:04.911266000 JST。旧開始票と署名履歴を保存し、元のDAA・Blue・資金上限を維持する。対象は同じ新規2 Jobまで。追加起動・再配賦は禁止。

固定e8、8 DB、8候補、2入力、既存署名と未使用journalを照合し、オフライン31試験が成功。8台の新しい時計応答と完全接続、元の4台のDAA 1498／Blue 3003を照合。[原資4本・Job40本・provider2本の同一選択点](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/funding/initial-46.json) で競合なし。2時26分に追加配賦を開始した。[実行履歴](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/owned-events.ndjson) と [署名済み配賦の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/next-generation-runtime-prep-1796994288716300000/authorized-runtime/funding) を確認してから次の判断を行う。

## 2026-12-12 02:55 JST　旧HCR期限到達と登録競合の修正

旧07f13の8台は停止。DAA 1629、3席のKEY未登録、追加208出力確認済み、新規Claim 0件。通常テンプレートの競合防止を修正した。新しい隔離eb73ca4eの作成は承認された1回を消費済み。再作成と旧台帳の再使用を禁止する。候補 2d2dd1379124 の検証と初期設定を進める。[経緯と証跡](docs/devnet/testnet12-next-codex-handoff.md)

## 2026-12-12 03:31 JST　隔離eb73ca4eの初期KEY署名後に停止

初期復旧とモデルコンテナ結合が成立。初期配賦は14件送信、12件出力確認。DAA 75で全8台停止。席0のKEYは署名後、送信・保存前に先端が変化した。支払いを重複させずに同一署名を復元できるかの判断が必要。CLI保存順序の修正は作業ツリー内で型検査と試験12件に合格した。公開判定、無人運転、推論間隔は未達。[停止状態と証跡](docs/devnet/testnet12-next-codex-handoff.md)

## 2026-12-12 03:53 JST　隔離eb73ca4eの初期設定完了

同一内容での署名再生成は席0だけに実施し、4席の登録、321件の配賦、モデル採択、資本の収録を確認した。後継208入力と初期未使用61入力を照合済み。実効化と無人運転の結果は[引き継ぎ](docs/devnet/testnet12-next-codex-handoff.md)の最新記録を参照する。

## 2026-12-12 04:47 JST　初回EXECが原期限を通過、全台停止・再起動不可

初期KEY4席と321件の配賦後、隔離genesis eb73ca4e… はDAA 1452で資本実効化を4台で確認した。[起動審査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/lifecycle-preflight-1.json) は起動許可あり、合格16、条件付き1、実動確認待ち8。setupは2,903.037秒、実効化待ち3,219.337秒を除外。04:47:05に有償運転枠を使用した。初回EXECの唯一の受付ブロックBlue 2962（DAA 1475）を通過。04:47:33にDAA 1478、Blue 2968で4台一致、8プロセス終了。新規Job登録・Claim・推論開始は各0件、600秒間隔は未測定。

[ワーカー0のエラー](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/ordinary-workers/worker-0.stderr)はPANELの支払先承認のgenesisまたは先端不一致。設定と権限上のgenesisは一致し、先端移動が有力。要求した親の記録がなく厳密な失効箇所は未特定。Miner登録のowner、funder、2つの資金入力の署名処理を通過したがパケット未保存。拒否を記録したPANEL子は署名前、並行する他2子は不明。初期KEYの限定許可を適用せず、署名再生成も期限延長もしない。4台の選択枝で運転前から停止まで23ブロックにJob用40入力の使用なし。[停止時の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/stop-obligations.json)ではCourt・資料保持義務の全件解除は未確認。DB・署名記録・証拠を保全する。

元の契約は第3世代への代替を許さない。残りのJob単独起動、既存枠の再使用、旧台帳の巻戻しは禁止。通常経路の修正と試験を進め、新しい隔離genesisの追加承認を得た場合だけ次の運転へ移る。既存2世代の日程・費目上限を守る。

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

## 2026-12-12 05:45 JST　EXEC修正版のMac隔離ビルド合格、追加実走は承認待ち

**保存済みgenesis eb73ca4e… は終了。再起動不可。** 初期KEYは席0の同一本文の再生成を含め4席とも収録。DAA 1452で資本実効化を4台で確認し、初回起動審査は通過した。setupは2,903.037秒、全体は6,150.605秒で停止。初回EXECはBlue 2962、DAA 1475で収録なし。4台の最終点はBlue 2968、DAA 1478。署名後にPANELが拒否した登録の再署名・再送、次の世代への代替、旧入力の再使用を行わない。初期KEYの承認は別の署名に適用しない。登録・新規Claim・実推論開始は各0件。完全再実行、G14 Final、自然受賞、報酬拘束、次Jobと開始間隔600秒の実証は未達。[元ランの証跡](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/same-genesis-exec-stop-and-validation.json)と[4台の台帳](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/exec-stop-four-wal.json)を保全した。

最終候補は独立した検証用checkoutの ead948754250f05a70be3263909ca36e5263e1a1。[ビルド結果とハッシュ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/offline-verification.json)、[運転状態](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/final-state.json)。元の作業ブランチは 5262e95ee17374b18310115d6e678c88ef8b32a8 のまま。候補の12ファイルが作業ツリーに一致した。元台帳を動かさず既存profile・genesisと8件の保管権限を再検査した。候補での初期設定、実動、署名・送信、公開操作、Linux配布版の検証は未実施。

### 変更の範囲と試験

- 前の実走版 2d2dd1379124f7cb4ed71a446b173f2bbb27c83a からの差分は [10ファイルの一覧](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/snapshot.json) を参照。通常CLIの初期KEYとMiner署名保存、モデルの事前検証、PANEL子の事前接続と証跡保全、EXECの支払先全件確認と各送信前の親照合、空候補の通常再選択を実装した。第一候補 50abef80fa6a のレビューで、MetalがCPU探索中に返した解を切替時に回収し損ねる可能性が判明した。最終候補で更新直前に同じ親と元ヘッダーを再確認し、有効な補助解を優先する。既存のPoW、取引選択、日程、費用、元の権限、確定条件を維持。5件の個別送信に部分受理の可能性が残る。署名または送信の結果が曖昧な場合は再作成せず照合を先に行う。
- macOS devビルドは15分16秒。前候補の中間バイナリは圧縮し復元後のSHA-256を検証した。停止済み実走版と最終候補の実行ファイルは元の形式で保全。[運転スクリプト653件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/openssl36-drills.log) と [更新監視3件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/watch-regression.log) が合格。同一CLIソースで本体408件、ライブラリ25件と実SmolLM2の参照モデル試験に合格。実動の開始間隔は未測定。試験用Qwenモデルを必要とする1件は未実施。変更のない合意コア34件は既存証跡の照合。RFC-0004、0007、0014、0015の判定を変更していない。
- 最終候補のSHA-256はNode 031c691245ca1673dd62b9fcb8995dfcc78dd95e8b0d5701e9e35312b9244010、CLI 86f221e786a30985c4f0b7bf594f579baf5d4994c1c7451909ca6c6196658d14、palw-evidence ce7722a25632a64f5eec9382dab9201fb8726dae0574d1d5e68dc269ac08068f。最終候補のディレクトリは /Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02。過去の開始票・鍵・承認済みの署名を流用しない。

### 次の実動条件

追加の隔離genesis 1回と2 Jobの署名・送信はユーザーへ照会済みで回答待ち。元の1回分は使用済み。追加承認後も、既存のDB、証跡と保持義務はそのまま保全する。新規の独立した鍵・DB・テスト資金、元の2世代の日程と費目別上限で再検査する。確認時の空きは25,260,908,544バイト、既定下限24,719,239,750バイトとの差は541,668,794バイト。実行前に物理空き容量と増加見込みを確認し、既定下限は変更しない。署名上限と同一台帳の4台照合が成立してから通常運転に入る。2件の実推論開始イベントが揃うまで600秒目標の判定を保留する。

固定候補の検証中に、ROLE V2実装を依存に持たず現候補では再利用できない旧ビルド中間物16件の利用状況を確認して整理した。実空きは26,612,920,320 Bから28,451,127,296 Bに増えた。[対象と空き容量の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/retired-pre-role-v2-result.json)

旧ROLE V2以前のcore fingerprintへの依存が確定し、現在のコンパイラに未使用の大きな旧中間物74件を整理。実空き27,446,697,984 Bから28,495,032,320 Bへ増加。[消去対象と実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/obsolete-dependents-result.json)

ROLE V2以前の依存関係を持つ再生成可能な中間物を追加整理した。Mac用652件の整理前後は28,370,690,048 Bから31,665,938,432 B、Linux musl用55件は30,420,353,024 Bから31,686,918,144 B。いずれも整理時点での実空きであり、正式会期の開始条件はビルド終了後に再計測する。[Macの記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/obsolete-transitive-result.json)・[Linuxの記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/obsolete-musl-result.json)

### 2026-12-17 09:41 JST　公開前のPQ設定経路

c066044e7を基準に[実装と回帰の対応](docs/maintenance/testnet12-pq-execution-1217.md)を固定。既存の隔離会期とWASM検証の終了を確認してMacの再利用targetで一括検査。Linuxは先行版の排他と資源下限を守る。両系統の既存成果物、旧台帳、試験ログを保全する。公開用の専用値、復旧名簿・緊急計画、全資産の目録は未確定。

09:45 JST　fe8ab0da6にHub登録時の再照合を統合。P2Pは既存のfork再評価、登録直後の模擬拒否、重複時の生存接続維持を回帰に含める。Linux 72c77186eは09:44:26に型検査のメモリ待ち10秒平均13.75%を確認。検査unitのhigh/maxを8,128/8,320 MiBに変更。ホストRAM・swap各8 GiBと実空き64 GiBの下限を維持。

### 2026-12-17 10:48 JST　旧市場監査用の履歴探索

RFC-0020 §12.7、旧版2b67d21d6の4台、DAA 31,195の選択親と子を基準にする。testnet12_pq_archive_probeで選択ブロックの取引ID・保持状態を比較し、過去の記録のあるgenesis直後・DAA 6,089、6,349、7,391の本文行を停止済みのT12保存世代と照合する。DBを複製せず、停止済みDBだけを読み取り専用マウントで開き、既存のRocksDBと同じ10.4.2で固定キーの有無とSHA256を調べる。別genesis、混在世代、取込途中、ヘッダーのみは採用しない。完全判定にはt12-market-closeの同一親全履歴、受理・実行・差分・支払いの照合が必要。

### 12月17日 12:31 JST　MAD2の4台分の事前検査

通常更新後・MAD2発効前に限る。通常版の4サービスの観測 → 同一先端の4台分の履歴と処理後root → 各unitの後継起動設定の読取検査 → 通常版4サービスの再観測を照合する。入力は独立に固定した同一のnode・seeder・元設定・後継設定・ネイティブ検査結果・先端観測と各unitの記録。旧版・unit重複・peer取り違え・起動世代交代・選択点の不一致を模擬試験で拒否する。許可の発行、署名、設定の生成や設置は含まない。実機の合否は別途記録する。

### 12月17日 13:56 JST　報酬要求の消費前に確認する条件

plan34はslot 1で通常のOriginal、選出G14承認、公開Finalに到達。原資の3要求はnode 0のG14 BASE提出から120秒の待機内に生成された。対象親に対する読込のログはない。これを抽選の落選と判定しない。RFC-0015の報酬経路、RFC-0016のMOE3と原期限を維持する。

次の隔離候補は初期準備でAwardだけを実際の原資producerのRPCへ結び、同じ時点のpeer IDを設定に保存する。ReplayとFinalの割当や署名者は不変。通常CLIのfollow-paid-claimで原資要求が必要な時に限り、該当peer・profile・待機状態と選択親をネイティブテンプレートの検査前後で確認する。交代や待機中に要求枠を消費しない。永続化済みの親は再利用しない。同一親が他Jobのものであれば競合を識別する。旧入力、同一要求の再開、別Job競合、3枠上限、待機中、peer交代、誤配線を回帰する。抽選の成否、選択、報酬の拘束と決済は実動でのみ判定。plan34と実行中のLinux基準版の入力・上限は変更しない。

独立レビュー後に、署名前・保存済みパケット・再接続・各送信直前もpeerとprofileを再照合し、最後に選択先端を読むよう変更。原資確保済みならBASE待機を要求しない。旧パケットは従来の読取を維持する。peer指定はローカルの運用制約で、合意上の署名内容は不変。各予約の枠に加え、同じgenesis・ディレクトリ内の2 Jobで合計3要求の永続枠を共有。照合からファイル設置までの親変更は完全に排除できない。実読込と受賞は次の承認済み会期で別に観測する。

Macのtest_testnet12_runtime_importsとtest_paid_autonomous_fourは計73件、終了0（ログSHA256 b30485037b7917d3011248754ab864bfc06bb21959f2496dcb5465be3e167a6a）。現行2テンプレートの変換・構文検査とRust 5ファイルの構文検査成功。Macの固定版でplan34の停止確認後にmisaka-cli / misaka、paid-devnet、source_grant_testsを含む回帰を実施する。初回公開に先立ち、統合候補との差分を確定する。

### 12月17日 14:51 JST　Linuxの回帰対象を分割、Macの受賞テスト用入力を修正

gate218の終了1。14:42:57に空きRAM 8,555,257,856 Bで保護停止（8 GiB未満）。OOM kill 0。resume219とdb221は両方終了42、DB未開封。846fca09eの104件すべての関数をGitの原本に対応付けた。gate224でcore以外の50件だけを別に実行する。EVM、private-integration-config、3件のP2P統合試験を維持し、異なる50件すべてと65頁の記録を必須にする。core 54件は保留し、104件の合格・配布許可・DB開封条件に代用しない。既存4台を読取確認したが余力の大きな代替機はない。公開サービスには変更なし。

5e85d1a7d のgate223でMac型検査成功、対象テストのコンパイルで新規fixtureにE0502。テスト用の不一致profileを別の値に分離し、同じMac試験を再実行する。実装・起動ポリシーは変更しない。

### T12-PRUNE-268　次候補・未配備

01:43 JST。中継の履歴整理で、短い経路の旧保存点がメモリ予約を取得できない。旧版の既知観測と同じ7,491,124,906 B。通常の削除前検査から、先端の独立した容量検査、同じroot照合、逆差分の復元、永続化、再読に接続する。破損・欠落・世代変更・両経路の資源不足では削除を許可しない。既存の短い経路・欠落・破損・中断と新しい分岐をMacで回帰し、長い実履歴の所要時間・予約・最終再読を別に実測する。Linuxは次の統合時。公開版は変更しない。

### 12月20日　隔離専用日程入力

公開初回署名の保留を維持。従来の公開MAD2初回発効条件を隔離網へ転用できないため、`private-integration-config` のpaid devnet-1だけに、manifest組立後の独立した `--tb1-generation-rules FILE SHA256` を追加する。専用ノードとpaid-devnet CLIで同じ読込を使う。普通の段階容量表、独自genesisと直前のparams・schedule、発効点、旧契約の識別子、再読込を照合する。既設の公開条件、GC2、公開資金と一回限りの復旧権には触れない。4台の実運転とDB復元はこの読込試験と別に記録する。

### TB1 隔離Blue 901からの再開

[競合の証跡](docs/maintenance/tb1-generation-1220.md#blue-901でのrole-freeze支払い競合)。隔離4台の閉鎖DB・費用journalと元のtermsを維持。Holderの支払担当と通常テンプレートの初回選別・補充を修正。隔離ノードのみ一括ビルドし、同じDBから4台再開、Blue 902で元の署名と支払入力1件、選択枝でのfreeze、釣銭・残高、後続での重複除外を確認する。署名の再作成、期限変更、公開発効は行わない。4世代連続合格には新しい無人実走を要する。

### TB1 隔離Blue 908からの再開

[短期freeze・release競合](docs/maintenance/tb1-generation-1220.md#blue-908の短期freezeとrelease競合)。4台の同一閉鎖DB、選択親、既存の全支払予約を維持。修正済みノードを一括ビルド後、同じ初代の元の3席以上の署名、支払い1件、coinbase marker、後続での重複除外を確認。TB1CRA01が元のcutと実際に支払われたbatchを参照し、元期限DAA 485未満で後継4席を確定することを確認する。別枝では受理記録を再照合。マーカー欠落、先端交代、担当不可、履歴走査の負荷は未実証。

### 隔離v6の起動前の資源検査

基準 `dd462ebb0c`。隔離用の市場設定とMinimalGC2の第2・3版をそれぞれ絶対パスとSHA256で固定。起動前に `Profile::valid / budget / fits`、正規release読込、provisionalと発効DAAを検査し、注文数上限での各資源の必要量と不足を出す。適合すれば元のreleaseとmarketをそのまま包んだv6の入力候補を標準出力で得る。既存ファイルや上限の自動変更なし。ノードの設定読込、選択枝と前身ID、資産と署名者、4台の合意は別途確認。回帰は64注文、循環MDCの有無、各上限の直前と境界、旧版・発効不一致、過剰注文、入力差替えを対象とする。

### 隔離時計付き候補の口座発効試験

基準 `6ea814c823`、前回の `cad21c2d1f` は壁時計でDAA 0まで。後続試験はMacの隔離ビルドで `kaspad/private-integration-clock` を有効にする。公開設定と検証条件は不変。隔離用Genesisと新規鍵・DB、loopbackの4台、2 Archivalと2 Pruned、全員同一の時計指令を使用。時計は既存の100倍上限以内で単調に進め、通常HeartbeatのPoW・受理・同じ選択枝を毎回確認。必要なTB1・役務・署名などが成立しない場合はその条件を記録する。未発効、口座登録、Falcon登録・支出の各境界で親のcommitment、口座権限、残高とnonce、独立の手数料入力を照合する。署名済み取引の再開では保存済みファイルを再利用する。再起動・再編後は同じ取引IDと支払結果を検査する。台帳・時刻の直接変更、Heartbeatによる報酬成熟は行わない。ログは専用checkout外の `../checks/` に保存。

### 次回通常Fenceの統合確認（12月20日）

統合 `debbb5ea0d`。両親 `ed4862d6d4` と `e01efdd7d7` の祖先確認、未解決項目0、差分・設計文書構造検査合格。新しいHolderの再接続処理を含め、`python -m unittest discover -s scripts/ops -p 'test_testnet12_tb1*.py'` 197件、`python -m unittest discover -s scripts/drills/tests -p 'test_auction*.py'` 51件、再接続抜粋3件合格。[Blue 908で再開](docs/maintenance/tb1-generation-1220.md#blue-908の再接続と市場実装の統合)し、統合済み隔離ノードとCLIで既存DB、原署名、支払い1回、ROLE releaseと後継選出を検査する。公開パラメータの採択前であり配布候補の固定ではない。

### 12月20日 公開4台の再照合と次回通常Fence

公開4台の正規選択先はDAA 32,942、Blue 132,681で一致。採掘認可3/7。SmolLM2の配賦は第21期の33,520まで残り578。公開初回復旧は未使用。有償Job・Claim・G14 Finalは未達。[観測ブロックと隔離試験](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-split-1220.json)を参照。通常Fenceは未設定。32,942＋100＝33,042は計算例に限る。設定直前の4台一致値で取り直し、配賦の発効期とは独立に定める。

### 12月20日　配賦枠と後継候補の再検査

- `ac42263dd6` [SmolLM2の公開4台](docs/evidence/palw/testnet12-fence-30835-rc1/lead-room-32945.json)。DAA 32,945はモデル枠0、Qwen2.5 A16 8Kも処理中5/5。第21期は33,520の実選択後に重み・予約・担保・報酬を再照会する。34,026は他モデルの重み不変の例で、固定した待機先ではない。通常Fenceの設定時期と分ける。
- [隔離台帳](docs/maintenance/tb1-generation-1220.md)で初代4席から後継に継続できたのは2席。候補8件を保全し、Bond 4〜7の非初代向け委任・手数料出力・保管・通信・待機中の自動起動と、選出時のみ引き継ぐ経路を検査する。現台帳の手動補完を無人実証に数えない。公開24候補の対応状況も別に確認する。

## Mainnet P0 独立処理の測定計画（2026-12-20）

基準 d8958f7423206d943c6be9db3f6638ce3a269cbd、専用 codex/mainnet-parallelism。RFC-0001、ADR-0001、RFC-0020 parallel-acceptance。公開環境から分離。各行は実動待ち。

|対象・通常入口|阻害条件・保護対象|原期限、再開と対照測定|
|---|---|---|
|TB1 HolderService::start|資料送信待ち、同一dutyの署名記録|選択親とimport世代を再確認、Blue/DAA内VSS開始・完了|
|G14 minimal_review_vote|重い再実行、選出席と実行容量|原Claimの検証窓で別Claim完了、再起動後に再照合|
|PANEL gc2_panel_gateway|遅い先頭、返信喪失、送信許可|原資料期限内の健全先保存、未達だけ再試行|
|P2P Hub::broadcast_many|満杯peer、個別outgoing_route|接続世代別try_sendと健全先受信、再接続|
|採掘 minimal_miner_vote|モデル飽和、Ticketと支払元|元Job窓、他モデル受付と親交代時の破棄|
|Court publish_material|資料欠落、対の入力と保管|原反証期限、別案件の受理と復帰|
|決済 native_settlement|未成熟債務、UTXOと発行予算|元成熟条件、別支払と再編後残高|
|BFT local_mad2|未成立票、投票記録|案件別原期限、別決議と再読込|
|市場 palw_validate/model_market|集中注文、資本と順位|元注文期限、別市場約定と再編後の正規順|
|署名検証 tx_validation|大量入力、同一消費|受付時契約、逐次結果と棄却位置|
|DB・同期 pruning_import_status|遅延、同期世代とjournal|再起動・reorg・Pruned IBD後に同一選択点の4台root、予約、義務、決済を照合|

arm64 10 CPU 32 GiB、既存上限。事前固定した局所比較は逐次と候補で先頭遅延0/100ms、各5回、独立業務開始と全完了時間を測る。
統合比較は各行同じ4台・同じ入力列と障害時刻で通常1組/秒、混雑4組/秒を60秒、開始10秒で先頭に100ms遅延、順序反転と切断を別試行。逐次・上限で各5回、残件ゼロまで測定。中央値でCPU時間、ピークCPU、ピークRSSの許容差各2%、送受信量、DB読書き、接続数・待機列上限、拒否・期限逸失の追加は0。総量と完了当たり、投入/拒否/完了/残件、最長待機、p95/p99、PALW処理量を記録。既定の誤差幅を超えて基準が揺れる場合は判定保留。局所比較だけで合格にしない。

### 統合候補 055c00289b の検証結果

[実測・テスト名と残件](docs/maintenance/parallel-1220.md)。隔離8台でBlue 1019、DAA 509に第2世代開始。複製からの復元2台と空DB同期2台で後継割当と172出力を確認。途中介入あり。4世代無人運転、変更前後の負荷、公開発効は未達。試験準備は[比較器](scripts/ops/mainnet_parallel_compare.md)、[台帳処理](docs/maintenance/parallel-ledger.md)、[接続・同期](docs/maintenance/parallel-p2p.md)を参照。

### TB1無人6世代・第7世代準備 86432780fb

[進捗と隔離版](docs/maintenance/parallel-1220.md)。入力は全候補の正規委任、固定Genesis、選択親、独立した支払入力。Holderで選出、鍵登録、署名前予約、VSS・Ready、認証、開始を追い、選択枝のEXEC・PANEL実受理を照合する。各席の署名原本、支払予約、釣銭、役務資料と原期限を再起動・再編・IBD後も再照合。初回から6世代と第7準備、未解決上限、解放可能残存ゼロ、二重起動・二重支出ゼロを同じ会期で検査。既存8台の手動診断は別の証跡。公開署名は保留。

### 2026-12-20 公開Testnet12のSmolLM2有償Finalまで

[6セッションの実施順・中断時の復元条件・合格証跡](docs/maintenance/testnet12-final-sessions.md) と [観測記録](docs/maintenance/testnet12-final-checkpoint.json)。S1は `8e6580f3fc` の隔離用MacノードとCLIで回帰・版照合済み。S2の8候補の役務鍵委任は隔離環境内で検証。費用・継続委任、6世代無人と第7準備、復元、実受理は未合格。20:03 JSTに公開4台の選択DAA 33,037、Blue 132,873、配賦境界33,520、初回復旧未使用を確認。新しいFenceの基準はS3で再取得する。

S2の事前照合は `942bf1834b` のPython版。実CLIで8候補のv4署名・ROLE・保管・通信設定を確認。実装差分はPythonのみで、隔離実行物は `8e6580f3fc` を再利用。20:13の公開4台はDAA 33,041、Blue 132,881。保存領域の警告を受け、12月16日の未使用テスト実行物4本（misaka_cli、misaka、kaspa_rpc_service、kaspa_wallet_core）を生成記録・使用状況照合後に整理。論理550,839,328 B、直前の実空き24,405,336,064 B、直後24,525,668,352 B。12 GiBの停止基準を維持。

S2の隔離DAA 142でTB1初回復旧、DAA 143〜146で4席の鍵登録を選択受理。同じ4台でBlue 301の役務原資128本と残高を照合。別の旧候補復旧回帰は9件合格・1件失敗。EVM試験の待機単位の修正は試験コードのみ。次の統合試験ビルドで `kaspa-consensus` のEVM有効版に含め、初回の正の発行、根拠喪失時の撤回、再起動と実pruned同期を実測する。旧候補の未実行分を合格に含めない。

20:37 JSTの公開4台は選択DAA 33,051・Blue 132,901、初回復旧は未使用。20:40 JSTまでに隔離台帳の24通の委任と起動前の8台同期を照合。S2の現地記録は隔離会期 `tb1-trial-1220-QCNRCgxt/replay/stager/parallel/session2`。再開時は `drive.log`、`fleet/lock` とノードPID、`fleet/<実行番号>/begin.json` および `last.json`、各 `seat-setup/holder-*/` の原本と現在の選択枝を照合する。実行中の試験を重複起動しない。新規DB4台を含む起動前の同期と、運転中の再編・IBDは分けて判定する。

S2の8台運転は実行番号 `1797766923776536000`。初期4席の3用途のVSS交換、Blue 466のPANEL Ready 16件を8台で照合。Blue 480で第1世代の途中。日程導出、未採用・取消・再編後の解放、6世代の連続性をこの部分結果で合格にしない。公開20:51 JSTは4台一致、選択DAA 33,056、Blue 132,911。新しいFenceと公開復旧は未実施。

S2の同一会期で共同ReadyをBlue 627に収録、628で受理。8台の選択履歴と費用の[照合結果](docs/maintenance/testnet12-final-sessions.md)を記録。公開21:02 JSTはDAA 33,061、Blue 132,921で4台一致。配賦33,520まで459。公開更新・初回復旧なし。次の一括ビルドでは `2ae5f6e78c` の署名直前検査を含める。kaspadのaction_journal、split_role、continuation、常駐費用の回帰とkaspa-consensusのEVM再編復元試験を優先する。新候補の実走では今回と別の初回台帳を使い、会期間の成績は合算しない。

## MainnetのPALW自律運転（2026-12-20）

専用ブランチ `codex/mainnet-palw-liveness`。設計 `8381efd577` と先行並列化・TB1 `bfcde64025` を `e4d1d150b6` に統合。[原則](docs/PRINCIPLES.md#palw-independence)、[指示書](docs/maintenance/mainnet-palw-liveness-codex.md)、[受入条件](docs/rfc/0020-devnet-release-and-migration.md#palw-liveness) を使う。単独実装。公開Testnetの署名・VPS・資産・稼働DBを使わず、旧契約を元のprofileで検証する。

| 対象 | 実装入口と権限・入力 | 共有状態・原期限・停止と復元 | 判定と必要な試験 |
|---|---|---|---|
| BFT境界 | mad2_profile、common_admission、mad2_rotation、utxo_validation、private_tb1_close。Genesisの版、署名、定足数 | 追加・停止以外は新規決議を拒否。旧認可、停止、対立証拠、MOE3の既存権利と未設定5%を選択履歴で管理 | 調査中。無委員、全席停止、plan失効、権限外票、既存停止 |
| 7 初回枠 | first_lead、budget fold、preflight、producer。会計期・市場順・全モデル履歴 | 両予算を同時に拘束。失効・既消費は再取得不可。欠落時は導入保留、undoで復元 | 未達。実設定の境界・同時配賦・期替わり・旧予約 |
| 5 期限 | EXEC受付、実行profile、検証と搬送の上界 | 依存区間と競合を積算、BlueとDAAを分離。期限不足は新規分だけ拒否 | 未達。最遅点前後、最大入力、予備、遅延 |
| 3 資源 | palw_state_v2、未決着索引、Claim別予約 | 検証・保管・搬送・担保を終端別に解放。未決件数とCourt責任を保持、再編で再予約 | 未達。上限下の既存終端、重複解放、復元 |
| 1 TB1 | successor_exchange、前任署名・唯一の割当と復旧枠 | 失効・相反・定足数不足は停止。原署名と開始記録の再照合 | 未達。初回後の担当断、6世代と第7準備 |
| 6 通信 | TB1、PANEL、G14の既存gatewayと送信記録 | 独立先の待機を分離し、総予算とキュー上限を維持。再送は保存済み原本 | 未達。低速先を含む同一入力でCPU・RSS・通信・DB・p95/p99・期限・残件を比較 |
| 2 G14 | 抽選、原契約、正規席と予備順位、資料・責任lot | 無応答の確定時だけ交代。棄権・検閲評価。不一致・欠落は別終端、受理は一度 | 未達。区間境界、遅着、全席停止、再編。人数と期間は未確定 |
| 4 Final | selected_replay::follow_final、permits_early_paid_final、通常worker | 同一原本を許可済み経路で搬送。通知・反証・事後Court・支払いを原契約で照合 | 未達。署名前後の停止・同時反証・枝変更・二重提出 |

各試験を固定版で集約する。隔離4台以上で委員状況3通りの各履歴につき、Jobから完全再実行、Final、自然受賞、成熟、支払い、後続Job、再起動・再編・Pruned IBDのrootと資産を照合する。未確定値、未測定、旧環境の成功を新規則の合格に数えない。

### Mainnet専用候補の権限境界

`8381efd577` を含む `e4d1d150b6` を基準にした候補。Genesis末尾の `MAD2MP02` は未発効。追加・停止以外の権限やburn額を持つカードを拒否し、登録前でも発効境界を初めて跨ぐfoldでGenesisクラスとartifactを照合して市場を設置する。委員登録での重複発行を防ぐ。旧カードは元の読解・再生経路を維持。通常の候補生成・受付でローテーションを除外し、停止解除と権限外の制御をfoldでも検査する。新方式の原資で元委員とplanがともにない場合に限ってBFT受取人を空値で記録し、5%を既存の残額に留保する。既存の支払planと権限の不一致は拒否する。

構文確認は変更Rustファイルのrustfmt 2024、文書は `python3 -B docs/maintenance/check_design_docs.py`、差分は `git diff --check` で合格。追加したカード・選択枝巻戻し・snapshot・役務原資の試験は一括検証待ち。新規カードの数値採択、TB1資格、実支払い、全席停止運転、公開設定は未確認。別のTestnet会期を合算しない。

### 初回専用枠の隔離候補

`FIRSTL01` は新規Genesis限定の候補で、既存の公開設定への追記は行わない。会計期・既存の予算policy digest・期の報酬上限・初回両軸上限・1 Leadの価格・DAA有効期間を結合する。既存の発行・責任・成熟処理を維持し、選択枝の市場開設順位と初回履歴を読む。配賦foldと予測は同じ導出処理を使用し、producerと予約移転は確定済みの行を照合する。履歴の分からない旧市場への途中発効と本番パラメータは未対応。試験用の額・期限には公開効力がない。

第1統合検査はMacの専用checkoutからcoreとconsensusのlibを対象に実行する。コミットと使用条件は checkout 外の mainnet-palw-liveness-G4OEJ6q5 内に保存し、終了後はエラー行または対象試験の結果を確認する。公開候補・配布物のビルドは行わない。

### 2026-12-20 22:06 JST 第1統合検査

- Mac arm64、rustc 1.93.0、Cargo.lock SHA256 `ed86c5718fc0a8a8472cc4bdd482866822cfc79f884b55d4de8ff331cf626ab1`。新しい観測対象は `512a39acec` と `6f11a3f1a4`。初回は共有モデル一覧のNativeHeapフィールド不足でコンパイル停止。生成器の対象行とArcの容量計測を修正した `73535b029af71163fefcc476ad4cce42a0fb25aa` で再実行。checkout事前検査合格。test profile、EVM、private-integration-config、2並列、39分37秒、最大RSS 11,873,828,864 B、終了0。配布版ではない。
- checkout外の `~/Downloads/mainnet-palw-liveness-G4OEJ6q5/run2/input.json` に完全なコマンドと環境、同階層job.logのSHA256は `825101929b683ef1a21d699ee2489fb445b74ef11f2863bb5c2a0bfc773eecdf`。初回のcore 28件は次の344件にすべて含まれる。フィルタに一致しなかったconsensusは追加実行した。
- core lib試験実行物のSHA256は `61d046c2701fa0c41a161d6f071e617f76bd64b0c39de393f42fdae0cc1793f0`。full commit文字列の埋め込みを確認できず、checkoutとビルド記録のみで対応。フィルタ `tb1 moe3 mad2 common_admission first_lead preflight autonomous_` は344件合格、7件除外。runtime/core.log SHA256 `12ceb268998522eb897590675e7c1a8035a042b0734b5b30f3f706aef4bec725`。除外は既存市場carriage、別途固定する隔離世代、容量・市場測定の5件。
- consensus lib試験実行物のSHA256は `d5cbcc877fe372ca72937cbc2cdd1cd4916404ed2fc1a1883db166db96857d06`。full commit文字列あり。フィルタ `history_read_tests tb1_template_cuts moe3_tip_and_reservation paid_final_and_moe3_award mad2_ballot` は7件合格。runtime/cons.log SHA256 `258ee5c6f670785ba43761966246e12214c281994e01d61287e268ce40c37cc2`。
- 委員未登録の市場生成とundo/redo・snapshot、委員欠席時の役務plan整合、旧権限分岐、予約両軸・同時発効・期限・既存履歴を部分確認。カードは未発効で実予算と1件の価格の較正、旧初回履歴移行、委員停止下の4台実運転と負荷比較は未達。7項目の最終合格に含めない。

### 2026-12-20 22:53 JST　初回枠移行の引き継ぎ・再観測

- codex/mainnet-parallelism、8b063edc1c。引き継ぎ21件のSHA256一致を変更前に確認。status1551/1797774783410816000.compare.json（SHA256 9f4aa096305fb0b77e1a474d691976cfe23230e5347f19d9e3dbf3fc37d27ac6）で公開4台の選択先 a95c1ee0d7003168…、DAA 33,102、Blue 133,003、PALW・UTXO commitment が一致。認可3/7、初回復旧 absent。SmolLM2の配賦予定33,520、現在の報酬・ブロック余力とも0。Qwenは5/5。配備版の再照合は別途必要。
- 4台一致でも開設世代の型違い、タグ文字列、選択順と矛盾するDAA、同一ブロックのDAA違い、同一pending内のモデル重複を拒否。test_testnet12_first_lead と test_testnet12_mad2_producer 計15件終了0。保存したfirst-readsから試験profileの初回枠欄が一致。33,199は試験専用。公開Fence未設定。
- Rust候補は未検証。旧profileと新profile、epoch 20→21のfold・予測・Job予約・振替と通常枠、再編と再読を照合する。公開Final未確認。

### 12月20日 23:17 JST　初回枠のMac検査

430abfc6423e92661b7086f9c9acee00f0a1a968、session2/first-core-01。ビルド前のcheckout照合成功。core lib SHA256 1fe8fe9886322791767c4c73570e3dcbaabab7f008881c67851198c23b9ec16d、実行物内のfull commit未確認、配布不可。対象134合格・3除外、終了0。保存profileのroundtripを同じ実行物で追加し1合格、終了0。残る除外はQwen市場の旧carriageと隔離世代。追加のconfig・fold・MOE3は256合格・3失敗、終了101。73535b029aの旧実行物でもretentionの同じ3件が失敗。旧IDを維持して18,640のみ追加した直前版を再構成し、実発効22,649と比較する。初回枠の新旧peer間でも発効前の接続と発効後の拒否を検査する。

公開再読 status1551/1797776180142305000.compare.json、4台DAA 33,111・Blue 133,021、認可3/7、配賦33,520、初回復旧absent。公開操作なし。

### 12月21日 04:32 JST　初回枠・公開4台の再照合

- Mac固定候補 8af910c0fcfae29ef94b5f0408510246a7003516、session2/first-core-02、core lib SHA256 e99a57b24da9d089d39b795c3eeea55b1687476f156af20f480d4e75a9d4b618、job.log c822b2b61a4009af527c76504f6d5b9ec19ae3ac665a6837d6000a13aa754090。checkout検査・対象134件（3除外）終了0。config・fold・MOE3追加259件終了0、旧retentionの3失敗解消。旧profileとの境界試験は保存入力と再観測入力で各1件終了0。テスト実行物内の完全commitは確認できず配布不可。隔離世代と市場carriageの除外2件は別途。
- 公開4台33,228・Blue 133,259で認可3/7、初回復旧absent。新しいobserve_fleetで33,229の全7モデル・市場開設・第20期配賦を再取得。1797795006587429000.census.json SHA256 a8809e717dda44f18455b5317c814d96e4785a2b1b2225f78f2c325af42ca7f8。通常producerの両軸検査を全モデルに適用して再生一致。Python17件終了0。33,329は診断用。公開設定前に取り直す。33,420以降は+100では間に合わない。
- 要修正。第20期のaccruedSompiは274,952,714,418,720で720×320,084,650,080=230,460,948,057,600を超える。tick_bond_budget_v1は実ブロックのcarveを加算する。DAA幅で実報酬累積の上限を代用するとordinaryのminで通常枠を余分に切る。第21期の実額は未確定。総予算と初回枠の分離、通常累積、逆算とRPCを同時に検査するまで未配備。

### 12月21日　Testnet12初回枠候補v2

第20期の実測から720件分で通常累積を打ち切る処理を修正。固定Genesisのsplitを維持し、Testnet12は版別のsplit行で実累積から初回専用額を控除。原資到達前の予約と使用可否を区別する。通常producer・RPC・fold・preflight・逆算を照合。Python17件終了0。Mac session2/first-core-03で境界、実測、再編、設定と既存回帰を検査する。公開版は未変更。

### 12月21日 04:56 JST　候補v2の検査結果

- 9116452f16343fec9c6603290ec807ed9092913d、Mac session2/first-core-03、checkout照合成功。core lib SHA256 3ae99d76206119c14609ed13062d80c1c8b9b802b0dfc3e2ca2491fd5114f660、job.log 8a9eff0bd3bedf4f64314cd09d7184e7e0328b3cfd8c0207447de4f717f91d75。対象134件（3除外）、追加269件、33,229観測profileの境界1件が各終了0。初回配賦の競合・原資・逆算・undo/redoを含む。旧市場carriageと隔離世代の2件は対象外。テスト実行物のfull commit文字列未確認、配布用に使わない。
- running.jsonで4サービスactive、前後PID固定、実行中SHA256 9404b82b9a66935441be6f0829adb6f0311486d1808d5bde588654c0050031b9 で一致。読み取り途中の選択先変更を拒否し、再取得したsession2/first-core-02/1797796574539086000.census.jsonで4台の親・先端47e6f3c3e37fc6ea…、DAA 33,239・Blue 133,280、認可3/7、配賦33,520一致。33,339は診断値。候補の公開適用なし。
- 残件は公開履歴からの移行・実Job振替と後続枠・DB再読・IBD、TB1後継の期限、G14とFinal、Linux統合配布と公開境界の再計測。既存配備版の一致を候補版の合格に数えない。

### 12月21日　TB1後継の遅延と起点の照合

b292c5fadbに対するPython変更。session2/role-replay-04/mixed-public.json（SHA256 34a626f962b3a8086a4d4b9be50f37ee74c28d8c22d14160ed1cef41ce259e3d）と[再現手順・結果](docs/maintenance/testnet12-final-sessions.md)。旧4世代結果の照合と世代別遅延検査は終了0。TB1 Python236件合格。初代と後継の複合日程でも履歴別に成立起点が変わる。未採択の日程で鍵・原資・復旧権は使用しない。Job入口はplan_attempt_budget_v1からモデル両軸と個別bond検査を経てfirst.transferへ移る。通常の2件目と保存・復元を含む公開履歴での移行は未検証。

### 12月21日 05:08 JST　公開親の予算移行検査

公開4台のDAA 33,241で親33,240の状態root一致。session2/selected-roll-05にcheckpoint.json、parent.bin（884,938 B、SHA256 6a3319de242aa7ff7722cd6a7d21e32e9f913235d6a572bebcf8c726d5632148）と試験専用候補を保存。通常設定をT12_PRIOR_PROFILE、候補をT12_FIRST_PROFILE、親をT12_FIRST_PARENTとしてcore libの --ignored first_lead_t12_selected_parent_budget_fold を実行する。承認済みの初回配賦の抽出、親の新旧復元と同一バイト、予算tick、delta往復、予約振替・二重使用拒否・2件目の通常枠を検査する。試験のDAA 33,341は公開Fenceとしない。実際のJobとClaim・公開での経過・IBDは別途。Mac検査先 first-core-04。

### 12月21日　first-core-04 診断

9cd5c274511b0fcbbaaf87f41450ffc0e5718db4。Mac checkout照合・134件終了0、4除外。テスト実行物 SHA256 0ccc768bd13d1a550d0bbb85b2b3a4b6d9cde9e6f703a4affedcc36fd1756705（full commit未確認）。追加2件中profile合格、公開親検査は2件目の期待型で失敗、終了101。受付時のbudget_refusedはBondBudgetExhaustedで、commit時のBondBudgetRefusedとは異なる。first-core-05ではbond・理由と通常累積による再受付、モデルRPCの予約前後を追加し同じ保存入力で再検査する。

### 12月21日　first-core-05 と候補v3

1b7a02a9268beda631cd7699869db45d98f983ce、テスト実行物c67bc25da30b119e8b13c4e57eaed3674707116ed24e5767c4c70ca42326b06b、checkout照合成功、full commit未確認。134件終了0、4除外。追加2件のうち新旧profile合格。親検査はRPC・予約振替と2件目の通常枠不足による拒否を確認し、全720 DAAで通常枠不足。期内に必ず1件との試験仮定が誤りで終了101。第20期の他モデル重みを固定した34,026の試算は第21期に使えない。

first-core-06では同じ親を使い、資本入力固定、移動平均の更新、毎DAAに1件分の原資を加算する条件で8期まで検査。初回のモデル帰属、通常枠の独立、次期の再取得防止を含む。公開時の予測・認可や停止解除として扱わない。

### 12月21日 06:15 JST　公開親の移行・通常枠の再受付

d0fa82bec0266406683de81899108f5b1370a4de、Mac session2/first-core-06。checkout照合成功、core lib SHA256 94e02f1b11727e5eeae0e3c950d754991ecb93bba3e2d6f90956b726e072e77d、job.log 9657e7e1ca5ba50ecc80aeea5930d20395930b5e23c34bdc6959658982a43d23。テスト実行物内のfull commitは未確認、配布に使わない。対象134件（4除外）、追加の新旧設定・公開親2件、config/producer/fold/MOE3 269件終了0。旧Qwen市場carriage・隔離世代は別途。

- [親検査](consensus/core/src/palw_state_v2/tests/first_lead_capture.rs)はDAA 33,240の公開親を新旧設定で復元、rootと再符号化一致。予算tickを33,520に進めて初回対象を抽出。再読とdeltaのundo/redo、通常予約を増やさない初回振替、縮小時の通常枠保全、モデル帰属と再取得拒否、RPCのreserved→assigned、次の通常要求の拒否理由を照合。実Claim全体やIBD、実運転された33,520ではない。
- 資本入力固定・1 DAAに1件分の原資を足す条件で第21期のSmolLM2重み154618351126956、総和181245787059579367。1,000,000単位に対し34,026で431,914、34,239で613,369。移動平均を再計算すると第22期34,949で通常受付可能。旧試算の506 DAAを実測短縮量と扱わない。
- 公開4台再照合 first-core-02/1797801296357174000.census.json。DAA 33,268、Blue 133,339、認可3/7、33,520予定維持。33,368は計算例。公開切替前に再測定し、33,420以降は旧境界に遡及しない。Linux配布・TB1・有償JobからFinalの実証は未了。

### Testnet12 初回枠と後続 TB1 の設定回帰
公開4台の観測 1797801503807035000.census.json は selected DAA 33269。＋100 は試算のみ。初回枠を含む設定全体を読み、最新の Fence から直前の params・schedule を検証する。同時発効では共通の直前設定、段階発効では初回枠適用版を TB1 が参照する。G1 公開復旧は保留。Mac first-core-07/input.json に対象 HEAD・環境、job.log／monitor.log／exit に試験と容量を記録し、終了後に selected-roll-05 の親・設定で明示試験と拡張回帰を行う。配布物には使わない。

### Testnet12 並列担当台帳（基点 d153a6f22a）
①設計照合 ②実装 ③通常経路 ④回帰・互換 ⑤候補統合 ⑥公開発効 ⑦公開実証。下記は記載部分だけの到達点。公開合格なし。

|担当|対象とcommit|検査・依存・残件|
|---|---|---|
|親|初回枠と段階発効 d153a6f22a|Mac first-core-07 134合格4除外、うち2件を明示実行し合格、拡張269合格。公開親からの局所再生。Linux候補 gate407-d153a6f22、t12-regression407、job.log、output/SHA256SUMS。4台観測1797802889354935000.census.json DAA33278。Fence未固定|
|1|TB1 210939fad2 c55ad0999b|事前検査Python238合格。公開3系列成立起点なし、G1未採択、無人継続未証明|
|2|Job c069602484 a2557303b4 f54ba1f87e|③競合回避・記録上限・巡回。resident_miningとfast_cycle回帰、原資・二重決済確認待ち|
|3|G14 1f430da86f|③再照合・資料取得。short_close_testsとpaid_hex64回帰待ち。予備席条件、Court残|
|4|並列化 b96e288147|③軽量事前検査。validate_body_in_isolation_test、負荷・root一致未測定|
|5|BFT非依存|移行前版と将来境界を調査。旧契約維持|
|6|MDC-24・Slash|発行枠・旧49/51互換を調査|
|7|市場|オークション・CLOB・資産予約の接続を調査|
|8|Falcon|次の空き枠。UTXOはML-DSA-87を維持|

### 次回候補 fdbe210ed4 の統合記録
親の第1候補 d153a6f22a とは別checkout。下記の到達点は部分実装の範囲。全行で⑤作業ブランチ取込済み、④Rust回帰と⑥⑦未達。git diff --check 合格。公開適用は試験後に判断する。

|担当|取り込んだ末尾|接続と残件・試験|
|---|---|---|
|1|c55ad0999b|事前検査のみ。公開時計・期限切れ復旧・6世代実動待ち|
|2|42c5b45415|v1/v2再検査、巡回64件。署名直前障害、独立原資の未決着継続を確認|
|3|1f430da86f|G14/Final同一tip再照合、資料2件取得。予備条件・中継授権を要確認|
|4|b96e288147|事前検査128件窓。直列とエラー順・root・会計の照合待ち|
|5|ad2dfa6b35|旧契約を維持する将来境界。autonomous_t12、mad2、moe3、common_admission、history_read_tests。初回登録・既債務・役務と前版pinが必要|
|6|823663cb03|②移行会計とFinder40。mdc24、court_recovery_binds_individual_lots_and_rounds_across_sources。認証済30日履歴・契約別選択・発行全経路未接続|
|7|ea8f41ce47|③隔離v6板復元。moe3_order::batch::venue、auction、resources。開設点・乱数源・性能測定が必要|
|8|9b8e58537b|③WASM/RPC/署名前検査。falcon_reader_rejects_an_unapproved_testnet_override、registered_call_cutover_and_external_verification、wasm/tests/t12-falcon.cjs。移行台帳・承認descriptor・追加単価未確定|

追加統合 9da0d5e121。Agent 1 の 22839bcbb3 と 3493afa382 は期限切れ時に原本を保持して再署名を保留。Python 239件合格、duty_keys::tests 待ち。登録後の公開履歴は初回搬送に最低375 Blue、隔離両位相は上限374で共通候補なし。Agent 2 の a6c603795c は予約後の障害で一致する intent だけを復元。fast_cycle::authority::tests と fast_cycle::jobs::tests 待ち。第1候補はLinux型検査終了、同一ジョブの regression322 実行中。公開切替なし。

### 追加統合 27f09806a3
- TB1 b0fc621add・c52a8098f5。旧368 DAA試案の必要差160と上限157の矛盾を確認。未署名316 DAAの共通窓・分離窓を[保存時計で再生](docs/maintenance/tb1-clock-limits.md)。Python TB1 245件、親で統合後 test_testnet12_tb1_common_search と test_testnet12_first_lead 8件合格。a5508f2e39 の unsigned_316_schedule_fits_native_vss_and_six_successor_plans は未実行。実推論・原本搬送・権限・役務・保管・6世代実動は未確認。既存期限・公開設定変更なし。
- Job 02a6279849・47b715a605 の資源別保留と走査枠、Final 7ec897a41f の再編再照合。unsigned_capacity、independent_stock_shortfalls、capacity_wait_defers、short_close_tests と実動回帰待ち。
- BFT ecb9e1de84 まで。専用packet、5%残余と旧保留を区別。autonomous_archive_only_accepts_a_filled_remainder_with_no_original_plan、local_mad2、resident_mining と不在時実動待ち。
- QF1 39b133a007 の受付時版と回収差分。timely_post_final_filing_collects_both_retained_lots_once、資源・IBD待ち。発効設定・合意ID未統合。全項目⑥⑦未達。

### Linux第1候補と次回候補の適用範囲
d153a6f22a の gate407-d153a6f22。回帰103、初回枠関連120、wallet72、combined node31 / CLI65 / core7 / consensus19 合格（フィルタ間の重複あり）。first407 の除外3件中、replay33240.log で同一Linuxテスト実行物に公開親と設定を渡し2件合格。Mac first-core-07/isolated.log で残る隔離generation試験1件合格。配布版・公開適用の証拠には使用しない。ビルド中3台 DAA33321 一致、4台再測定が必要。
727f85a602 では b00798a087 の時間予算検査を含め親がPython TB1 247件合格。保存実測によるOriginal残余10.787秒。署名・通信実測なしの運転判定不可。eccf39b14a の市場板再構成・滞留計測と 63169a7e8c のP2P読込共有・再開保護を統合。full_book_bulk_restore_matches_incremental_fifo_and_releases、burst_tracks_uncommitted_actions_across_rounds、palw_gossip、palw_snapshot_chunks は一括回帰待ち。

### 統合 89a72a850f
Linux gate407-d153a6f22 の combined-remote322 は28＋4件合格、release.probe.log の full commit は d153a6f22adee7d0bedff89ceef5f5754e583bef。release322 の終了・埋込・SHA256・復帰は別判定。
次回作業枝は 902271a47f の旧配賦診断（6件合格）、1e11f4355e の資料要求再走査、c35bbf7d70 の受付可能Job巡回、604836ee9c の未署名316 DAA入力を統合。TB1 Python248件合格。selected_job_window、blocked_cycle_yields、completing_a_pending_job、unmatched_change_advances_only_the_original_cursor_and_revisits のRust回帰未実行。異なる原資Bondでの並行運転には認可済みの別holder設定が必要。後継費用・権限・保管・実動の合格は未確認。

### 12月21日 11:00 JST　担当2〜6の統合と製品経路監査

統合先 codex/t12-next。基点 6ba4408616 から担当2の 3b5f5b268b、3の 45f6008d08、4の 3395433828、5の a3ca623c3d、6の fd4d974b21 を cc50b70c2f に統合。追加提出の 7cf23e48c5（5% burnのみ、旧契約を維持）と d581b04972 を取り込み、e0611de13e で5枝の先端を git merge-base --is-ancestor により照合。管理checkoutと配布候補 d153a6f22a は変更していない。

- [権限](docs/maintenance/audit-authority-1221.md) 7746a89fa2、[旧経路](docs/maintenance/audit-legacy-1221.md) 3c4b2f2451、[CLI・依存](docs/maintenance/audit-tooling-1221.md) d176d791cf を統合。4afbd5b769 は同じ担保用途でも受付時の規則を参照する表が異なる組合せを拒否。Producer＋Escrow は維持。単独の旧49%試験用入口を製品から除外。新40%の本番発効とは別。
- 13de80c764 の通常Linux 3パッケージの依存グラフ検査は合格、private-integration-clock、paid-devnet、devnet-prealloc、rfc12-import-failpoints を別々に追加した4条件は拒否。これはビルド成果物の確認を代替しない。
- 4aa456c574 で Homebrew Python 3.14 の TB1、初回枠、並列、台帳・市場試験367件合格（combined.log SHA256 230e2f43ab38f8e45b94510772d78ce8452053cf54588bdc40c9b767f40c2004）。e0611de13e の追加差分はAGENTS.mdのみ。Mac標準Pythonではpairwise等が不足。統合前後の重複試験を加算しない。Rust変更130ファイルはrustfmt構文読取、git diff --check成功。
- Mac実行記録はDownloads/t12-audit-1221-cc50b70c2f。cc50b70c2f/run.log と exit は初回統合専用、共有native-target、Cargo PID 90146。追加変更は未検証。終了後にコンパイル診断を解消し、同一targetで直列に再確認。カバレッジに court_recovery_never_defaults_mixed_contracts_to_legacy、panel_gain_fixture、restricted_model_authority、active_claim、moe3、scheduled_palw_fence と各担当の対象を含める。Linuxは既存seat5 t12-regression407.serviceだけ。復帰と再同期、4台の再観測、埋込commitとSHA256照合が必要。直前4台が33,420以上の場合に33,520より前への遡及発効を行わない。
- 未決の公開履歴・MDC切替と合流会計・複数立証者の認証・TB1 G1は推定で有効化しない。QF1 REVIEW_HOLD 維持。公開配備・Final、監査の残件と公開検証は未完了。

### 12月21日 11:24 JST　初回統合の結果と監査後の再検査

- cc50b70c2f の Mac core は終了0。対象386件中378件合格・8件除外。試験実行物 SHA256 98fa5ce0378ded081f6f69e26e3b082c950fb3b9e430acfc03a63c49a40544a7。除外中、固定済み新旧profile・DAA 33,240の保存親・自律移行の前版照合3件と、独立した隔離genesis・規則の読込1件を同じ試験実行物で個別に実行して終了0。残る市場負荷準備と比較、旧Qwen移行、4台の権限移行は未実行。公開発効・採掘・Finalの証拠にはしない。
- 次回統合には旧validator負荷生成除去 d213c78332、板料率拘束 f9bf95b697、役務割当と回収照合 1b2d5e271d、[固定値台帳の調査](docs/maintenance/audit-repin-1221.md) 65e3a8facf、署名前の選択親検査 2065090e89、[PQ移行時の旧規則照合](docs/maintenance/audit-sig-profile-1221.md) f94788aec1、手数料控除前表示 af0263139d を含めた。CLIと通常featureでの確認は別途必要。
- 監査後のMac固定ソース af0263139d62cc9d6b9e9641d333220d06d4510a は audit-1221-court、Cargo PID 97286、共有native-target、Downloads/t12-audit-1221-cc50b70c2f/af0263139d の input.json、probe、run.log、exit を照合する。終了時に試験対象・失敗・除外と成果物を確認し、必要な保存親試験を同一実行物で行う。配布用Linux d153a6f22a の seat5 は別ジョブ。状態と復帰を再測定する。

### 12月21日 統合責任の再集約と保存親の検証
今回の継続担当が公開操作と重いビルドを集約。Linuxはseat5 t12-regression407（d153a6f22a）の既存ジョブを維持。MACの診断値でFenceを発効させない。11:49 JST の他3台はDAA 33,393で一致。4台復帰後に正規観測を更新する。

- 7325e71314 でRC3配布設定を固定し、全7モデル読取後に最初の応答元を含む全4台のpeer・import・選択先・親集合を再確認する。未署名の準備用。CLI検査器側のみで発効を許可しない。2118d97833 までの時間検査は[316 DAA未署名試算](docs/maintenance/tb1-clock-limits.md)参照。85110d375c でPython統合374件合格。旧試験ランナーのsubprocess制限によりCLI試験1件が起動できなかったため、当該CLIのみ追加許可し全件再実行。
- af0263139d は旧EVM試験2か所の初期化漏れで終了101。96187d0c01 は当該2か所で移行前を明示。Mac core 482合格、9除外、終了0。実行物SHA256 7a624b85915267cd277f478ad40fb27e7bc011a2792d8c19bc1c5e07de3fc164。除外から同一実行物で初回枠関連3、BFT前版1、隔離TB1世代規則1、旧Qwen/基盤移行1が合格。Qwen 10,000単位、基盤198単位・未決21件、journal 18件、復元root一致。BFT移行直前4台の選択親実証は未実行。
- 016414be14 のDAA 33,240保存親からの旧版再生では初回配賦は33,520、初回枠なしで1ブロック・満額320,084,650,080 sompiの両方を初めて満たすのは34,948。新規則を事前に入れた別試験では初回枠33,520、2件目の通常枠34,949。資本入力固定、1 DAAにつき参照補助金1件の条件であり実受理時刻を保証しない。
- 除外の市場負荷2件は同一実行物で起動。[上場](docs/evidence/palw/testnet12-integration-1221/listing-96187.json)は全条件合格、締切p99 218,375→87,500 ns。[連続市場](docs/evidence/palw/testnet12-integration-1221/continuous-96187.json)は署名照合、結果、9,600件の永続化、滞留解消は合格。約定p99は41,130→45,206 nsで faster_match 不合格。公開ノード負荷・実LLM並行の実証には含めない。

### 12月21日　初回有償EXECと通常枠を分ける

- 稼働3台の11:55 JSTの観測は33,396で一致。Linux d153a6f22a の seat5 は通常停止して同じビルドを継続。再起動後に4台の稼働実行物と正規選択点を再確認する。4台で33,420未満を確認できなければv3設定は生成しない。33,520の既存配賦は維持する。[初回枠の履歴調査](docs/maintenance/first-lead-history.md) 4537b7192c が第19期の起動中の利用を除外できないため、選択履歴の確認なしに後付けしない。
- [有償EXEC](docs/maintenance/ordinary-paid-path-1221.md) 86e3a49aa8。保存した前版のPostFinal最低責任と報酬上限を満たす見積は444,562,014,000 sompi。通常Attemptの320,084,650,080 sompiと分ける。34,948を有償Finalの見込み日に変換しない。署名済み見積、通常の資金検査、TB1の正式条件と原期限内での実受理が必要。
- scripts/ops/testnet12_authority_capture.py でRC3の4台それぞれから同じ選択子に対応する親を取得し、状態root・全バイトのSHA256・認可モデル・読取終了時の選択枝とimportを照合する。公開設定の変更なし。異なる原本、世代、親root、重複peer、停止モデルを拒否する単体試験を含む3組20件合格。実観測後に同じ4原本を autonomous_t12_selected_preflight に渡す。
- 3f1c39348f、7d42b1eb64 の市場修正を順に統合。Macは t12-scope-combined の 382ddda616795dae1d48e13f21bfa137bdddf78b に固定。共有native-target、PID 7615、Downloads/t12-audit-1221-cc50b70c2f/382ddda616 に probe、input.json、run.log、exit。終了時に同一実行物で保存親、隔離規則、移行、連続・上場両方の負荷を確認する。6a2ee36794 までの追加監査差分はこの固定ソース以後で別検証。

### 12月21日 12:39 JST　公開Finalの統合担当引継ぎ

- `testnet12-handoff-1221-1226-e5uF8JB8` の6ファイルと前回資料をSHA256で検査した。統合枝は `codex/t12-next`、Macビルド中の固定枝は `codex/t12-scope-combined`。12:34:09 JSTに稼働3台のRC3で各peer・import・選択親集合を前後で再照合。選択DAA 33,410、Blue 133,628、認可3/7、SmolLM2のYESと配賦予定33,520が一致した。手元の `linux407/pre-return-1797824049024864000.json` のSHA256は `92f2269869105df947b84e11cfdd04d5df9b0011a4357c8941c5ad7440444158`。4台合格や公開発効とは別の観測。
- Linux `d153a6f22a` は既存の t12-regression407.service だけを継続し、ビルド先は旧実行物で自動復帰する。復帰・同期と実行物の照合後、既存の `post407-read.py` で4台の選択親を新規収集する。33,420以後は初回枠v3を遡及設定しない。33,520通過後の[予算と履歴の確認](docs/maintenance/first-lead-history.md)は `0e0507897c` で停止DBの検査記録と照合する。失われた行だけで予算解放を断定しない。
- 先行Mac版 `382ddda616` の対象Rust 499件、別途固定親5件と隔離1件成功。[板寄せ](docs/evidence/palw/testnet12-integration-1221/listing-382dd.json) と[連続売買](docs/evidence/palw/testnet12-integration-1221/continuous-382dd.json) の比較条件を満たした。前者の締切処理p99は200,042→75,000 ns、後者の64注文ごとの約定処理p99は46,332→30,409 ns。連続売買のRSSは2.75 MiB増えた。実行物・対象範囲は[第6回監査](docs/maintenance/audit-handoff-1221.md)を参照。
- Mac隔離版 `16ca53a05c` は通常の有償devnet-1のみに使用する。別の統合枝に監査 `492a4e5fd9`、未署名316入力、Holder期限、Final再試行、板寄せ照合を `a0c20b1f46` まで取り込んだ。Python統合388件合格。追加で初回4席を新規8候補から組み立てる `f50c12c2f1`、4台の親ファイルと認可一覧を照合する `8fcade9b88`、専用起動 `755b035a91`、[G1未署名審査](docs/maintenance/audit-tb1-g1-review-1221.md) `331c5fed3d` を統合。旧ビルドに含まれないRust差分の型検査と実行試験は次の固定候補で行う。
- 保存された正規RC3のoriginal/profile/releaseで `tb1_common_recovery_request.py --unsigned-g1` を実行。探索用起点の316 DAA案は2位相・64通りを通過した。初回3署名と鍵4件の見積3,162,273 sompi、4署名は3,220,123 sompiで既存上限を超える。診断結果は UNADOPTED_CANDIDATE。実親の予約、正式なsuite・EXEC・ROLE、委任、資金保管と6世代＋第7準備を確認していない。公開署名・配備なし。完了条件は同一の公開有償ClaimのG14・原異議期限・Finalと4台一致。QF1 REVIEW_HOLDを維持する。
- 12:41 JST、`6f2eaedcc2` のPython統合400件が合格、Rust変更32ファイルを構文確認（型検査は別）。手数料・担保RPCの3台照合は途中で選択点が変わり不採用。Mac隔離版 `16ca53a05c` は16分10秒で完成し、両バイナリのSHA256とfull commit確認後、隔離専用の新規genesis、8候補の未署名資料を作成した。公開状態への変更なし。

### 2026-12-22　Testnet12 Linux 7312 と隔離ROLEの提出確認

- 7312f6483b025bd863db1fba0d38a7d869e2c439 の Linux x86-64 release は kaspad 140分37秒（SHA256 fffc5924f6fa9e4040c9f0abb3de0154dc09522efe2a73fa2d44660ec0ab3987）、misaka 55分09秒（44dac822acdafd8d6acae78971d6fd36e6e18f8b7566af002f4fcaaf74722489）。実行形式と埋込commit、手元とビルド先のSHA256、旧版への復帰を確認した。RC3の稼働4台はDAA33692で一致し、観測中に一度差が出た後、33694で2回連続一致。旧版の回帰を流用しない。新版の適用・G1署名・公開Finalは未実施。
- 316 DAA隔離会期03はG1のBlue854のROLE公開取引収録まで。後継鍵4件を同じ親に対して選択する許可の提出記録が書かれた後、30秒以内に子を確認できず終了。8台は正常停止。記録確定とRustの最終再照合の間に試験側が許可を撤去し得ることを模擬試験で再現した。実走停止との因果は未確定。
- private-integration-clock のROLE複数候補に限り同親に提出記録があれば再採掘せず、二度目の記録を拒否する。Pythonは同一許可と提出記録を保ち、再tickせず従来の30秒内に全台で選択を確認する。署名・取引照合と原期限は維持。Python trial回帰154件、Rustの提出記録モジュール単独7件が通過。次は修正版の隔離専用ノードとCLIを同一commitで固定し、独立した会期で再試験する。公開用の数値には転用しない。

### 2026-12-22　公開Finalに向けた第2世代のROLE収録修正

- 対象は `9f9c8b82d6` の devnet-1、316 DAAの独立会期04。初代はBlue 855でTB1REL03、856でTB1CRA01、917で第2世代。第2世代はBlue 1487で公開、1488で受理済み。次の親1488・選択DAA743・仮想DAA744でTB1CRA01が1件保留、候補40回が空。再送は行わず、初期4台、IBD4台、役務8台の終了0を確認。
- 原因はブロック候補の作成時に過去の公開を親より先へ進む新規搬送として検査したこと。実受理を起点とする第2世代以降では1487 > 1488を満たせない。元の公開窓・選択履歴・受理・署名・参照を確認し、証明書の適格性を同じ仮想候補のBlue・DAAで検査する。署名や期限を変更せず、再支払を抑止し、履歴が取得できない場合は保留する。
- Rust対象モジュールの単独回帰7件と実記録・模擬伝播のPython6件が成功。05:20 JSTにRC3公開4台で選択DAA 33,771、Blue 134,358とSmolLM2認可を照合。この値は発効点に使わない。
- 証跡は親作業領域の comparison-05/relaunch7312/next04/run04、review05-driver、next05。次は固定候補のMac隔離版で新規会期05を作成。6交代と第7世代の準備は1会期の正規受理で判定。有償EXEC・PANEL、BFT停止下での復旧、公開G1採択、Linux版と既存資産・履歴の移行、公開Fence、同一有償ClaimのG14と公開4台Finalを別に照合する。診断値の公開署名と未検証の配備は禁止。

### 2026-12-22　PANEL後の受理確認と公開Finalの再見積り

- 基準 40577fb144、codex/t12-tb1-paid-boundaries-1222。RFC-0006 §9.2・RFC-0014・ADR-0006の通常3辺安定確認付き新規選択辺契約に限定。generation/edge_contract.rs の reserve_paid でPANEL最終凍結 P の8辺後からG14承認を予約し、承認枠の排他的終端の1辺後からFinalを予約する。競合・算術超過・間隔不足で有償分を一括拒否し、既存のCourt・ROLEは保持する。受理は後続選択子で照合する。公開旧契約、署名・DAA期限、QF1の保留は変更しない。
- comparison-05/relaunch7312/next06/edge20 で境界試験の修正前3失敗を確認。修正後は非ゼロ起点・複数辺・競合・復元を含む Rust 38件成功（check_core.py、red.log、final-core.log。anchorおよび実台帳APIとの結合を除く単独検査）。Cargo統合検査と候補バイナリでの通し実証は未実施。
- 隔離 run10 は同一会期で3交代まで。第4世代の指定Blue 2747の親で仮想DAA 1373、ROLE公開開始と等しく原期限外。8台停止を確認。隔離 run12 は旧固定版40577fb144、別genesis、ROLEのみ。後継の最終差分323・339・602は隔離診断値。20:48 JSTに開始、4台のDAA 41一致。6交代と第7世代開始、正常停止を同じ会期で確認するまで未達。実走中のソースと試験条件を変更しない。
- 次回の有償隔離実証だけ準備5,400秒、全体7,200秒（停止45秒を含む）、2 Job・合計3要求まで、専用手数料見積5,554,025 sompi。初期化前に旧日程の再発例を検出し単回承認は未消費。edge20-paid/parent の模擬・軽量55件、edge20-verify の記録照合8件が成功。準備時間の延長で合意期限は延びない。
- 公開RC3は20:57 JSTに4台各19応答を保存・再照合。選択DAA 34,108、Blue 135,044で一致。SmolLM2通常枠4,049.09756863 LMC、見積4,445.62014000 LMC。毎時22.09 DAAと配賦・既存義務一定の試算のみ。証跡はedge20/public.log、runway-34108.json、eta.log。公開用規則の採択、実行経路への接続、署名・資源・既存契約・再編復元の検査、Linux配布版の照合、Fence発効、同一有償Claimの完全再実行・承認・Finalの4台一致が残る。公開変更なし。

### 2026-12-22　選択辺の予約復元と公開4台の限定区間

- 基準 6463a00ac1。TB1EBL02 の読取時に起点を500から501へ置き換えても通る例を単独試験で再現。edge_booking::frame から Book::check_recorded_windows を呼び、通常受付と同じ区間計算・費用条件・観測間隔で検査する。ヘッダー未取得の読込時に架空の観測を与えない。旧形式の読取を維持し、実受理の再実行・原本照合・支出権限の確認は別途必要。登録済みの予約全体の複製は読込時の事前検査から除去。
- next06/edge21/frame-red.log、core-final.log、frames-final.log。Rust単独39件と実際のフレーム読取部を使った抽出試験3件成功。Cargo結合・フルノードでの再起動、再編、IBD、新候補の公開発効は未実施。
- 公開退避DBの長区間は0・1がDAA 17,868の本文不足、3は過去差分の論理容量超過、2は4時間上限で失敗。2の退避DBは固定済みmanifestに対し809ファイル、5,563,717,931 Bの一致を別途照合。4台の限定区間はDAA 31,716〜33,830の4,230ブロックで同じ履歴ダイジェスト。edge21/all-four.json、verified2.json、f0.log。対象期間内の初回利用は検出せず、全期間の未使用認定・特別予約の公開許可には使わない。
- 隔離run12は初回復旧と4席登録をDAA 145〜149で受理。8席のoperation-policyと継続委任を照合。DAA 154の8台IBDで独立原資128件を照合。固定した40577fb144を維持。ここまでに有償Jobの実受理なし。
- 有償診断の相対末尾323/339/602では、単一親・既知の占有・追加遅れ0〜9の比較で先行証明書が最短ならPANEL開始差分340以上、最遅なら339以下が必要。固定差分による一般解は得られない。隔離用の母集団を実測成功率に変換しない。edge21-clock/README.md、edge21/minimum.json。公開規則は未採択。edge21-paid の有償候補では資金予約の再検査と実受理の監視を親へ接続、起動前の既知反例による保留を維持。固定候補の回帰55件、資金・時限・日程の合成36件と読込順3通りを照合。実台帳の補助表・他の予約の取得と自律worker署名前の時計判定が残る。単回の準備5,400秒は未消費。

### 2026-12-22 21:24 JST　新規予約の署名済み日程と通常有償EXECの事前判定

基準 f7ed1ef315、隔離運転の固定版は 40577fb144。RFC-0006 §9.2 の選択辺候補と、隔離版の新規通常登録の検査を分離する。今回の変更は稼働中の版に含まれない。

| 対象 | 入力と検査 | 結果と残件 |
|---|---|---|
| 新規の選択辺予約・復元 | edge_contract::anchor::replay が実CHO本文・受理子・状態根の検証で取り出した同じ opening を使用。ROLEの署名済みBlue下限、DAA期限、費用・搬送プロファイルを予約前に照合。EXEC・PANELの片方だけでも不一致なら有償予約を作らずROLEを進める。from_selected は不一致の有償保存行を拒否 | edge22/profile.log 40件、meta/check.log 合意コアのテスト構成をメタデータ型検査。公開プロファイルなし。通常の台帳書込・再編・IBD・受理後の署名は未実証 |
| 新規有償EXEC | paid_submission の sign_admitted 新規分岐、RegisterPaidHex64、RegistrationIntent::sign、InspectOrdinary。隔離通常v4の実候補と実証明窓、Original原資、G14、Final上限を照合。到達不能なら支払原資予約・署名前に拒否。署名済み再送や既存義務の期限、公開設定は維持 | edge22/horizon.log 単独6件。cli.log は既存依存とreceipt差分を使用したCLI型検査。統合版のCargo結合・実走は未実施 |
| 選択子起点の診断 | 隔離G5・G6、各CRA遅れ0〜9、通常CHOの8位相で計160入力。合成負荷の予約と3役務の選択辺をRustとPythonで比較 | edge22/cross.log で一致。trace.json の最速経路でも3位相はFinalの余裕0 DAA。実費・実応答・受理を保証しない。旧日程の反例による有償起動保留を維持 |
| 実測 | run12 は第1世代 CRA 860、HCR 868、CHO 916、第2世代開始。公開4台の選択点と通常報酬枠は別途読取照合 | edge22/one.json はROLE 1交代のみ。public.log はDAA 34,118、Blue 135,064。通常枠の試算は eta.log。公開用TB1規則の採択、公開Fence、同一有償ClaimのG14承認・4台Finalは未達 |

有償隔離1回だけ準備5,400秒、全体7,200秒・停止45秒込み、SmolLM2-1.7B、8台、2 Job・合計最大3要求、専用手数料見積5,554,025 sompi。未消費。G1診断値への公開署名は禁止。QF1 REVIEW_HOLDを維持。

### 2026-12-22 21:37 JST　世代をまたぐ予約起点、旧債務、予備辺

基準 564a207bd3。RFC-0014・ADR-0014 の新規選択辺契約の検証候補。公開の現行契約、G1、署名、原期限は変更しない。

- `edge_contract::anchor::replay` がCHO事後状態から前任の収録点・受理子・予約簿を照合する。初回復旧の直後以外は前任簿と今回の開始前の簿が一致することを要求する。直前の収録点まで実ヘッダの親子を数え、起点と全予約を一緒にずらした場合も保存値をそのまま信用しない。履歴不足やBlue逆行、DAA逆行、別の受理子、加算超過は拒否。選択親の読取は状態ロックの外で行う。
- `edge_booking::finish_delta` は予約置換の差分を順方向・逆方向とも元の順序で検査。復元可能な新規形式で既存の支出入力を差し替えたり前任の予約・容量を欠落させたりすることを拒否する。別途、保管義務や使用された支払原資の正規の終端確認に基づく解放が必要。無条件に持ち越し続ける設計を運転完了としない。
- `next06/edge23` の meta/check.log はテスト構成のRustメタデータ型検査。cursor.log は単独2件、all-frames.log は同じ原典から抽出したフレーム・予約・時計45件（G5/G6の合成160入力を含む）。全体のCargo結合、書込を含む再編・再起動・IBDは未実証。
- 稼働中の40577fb144は従来の隔離ROLE専用。through2.jsonでCRA 860、1492とその子、HCR 868、1500、CHO 916、1547と第3世代開始を確認。path.log では2件のCHO間の631辺を保存済みの親子で照合し、受理子差替えと中間欠落を拒否。実行中のノード自体には新しい検査は未収録。
- intake.log 6件。旧固定日程は前任の早着・遅着の双方に対するPANEL位置に共通解なし。準備時間の変更では解決しない。新規未分割の隔離仮定ではEXECとPANELの公開窓を各2 DAA早め、実受理子からの予約でOriginal・G14・Finalに各1辺の予備を設けた。clock.log 8件、prices.log 2件。reserve.json は最速の担当者応答を仮定し、全8位相で予約末尾のFinalまで1 DAAの余裕。OriginalとG14は物理的な最速より最大2辺後に予約開始する。実費、選出、完全再実行、個別原本の期限、分割契約への適合は未確認。旧契約や公開用日程に流用しない。
- 40577の隔離用v39読取の索引上限128 MiBを反映した別の未起動親をedge23-paidに固定。funds.log 14件、parent.log 55件、related.log 36件。特例準備5,400秒の1会期は未使用。公開用TB1採択、公開配備、Fence、公開4台の同一有償ClaimのG14完全再実行・承認・Final照合は未実施。

### 12月22日 21:48 JST　隔離候補の検査と単独運転への移行

- 単独作業規定は 7485b175b3。作業中だった選択辺の予約検査をこの節と同じ変更に収録。以後は委任せず、検証中の固定版を保全する。
- 未発効の新規契約だけで、前任の役務開始・CHO収録・最初の受理子からOriginal/G14/Finalの3枠を導出し、予定と異なる有償予約を拒否する。ROLEの投影は継続。旧契約は追加設定なし。新規予約のオフライン書込試験では、選択先端、取込世代、UTXOの存在・残高とBond拘束を照合。旧義務の復元には未使用条件を再適用しない。
- next06/edge24 で core のテスト構成を rustc --emit=metadata で型検査（meta/check.log、終了0）。抽出試験 all.log 65件（合成160入力を含む）、wire.log 1件。フルCargo、役務・署名・原資の認可、実際の搬送やFinalの実証は含まない。時計検査は実際の選択先端まで確認できた場合に限り使用し、未確認の証跡から送信を許可しない。
- 隔離run12は旧40577fb144のROLE専用。第3世代運転中。新規則の公開採択・配備、公開4台での同一有償ClaimのFinalは未達。

### 12月22日 21:53 JST　役務日程の確定後に残る有償提出窓

28b2db75aeでは役務の全境界が確定した後に選択先端が進むと、予約が有効でも提出時計が取得できなかった。役務の最終確認点を保持し、有償提出時に限り、そこから先端までの選択親をFinal予約の排他的終端までに制限して再計数。ヘッダーの同一性と親子・Blue・DAA順序を照合する。期限や既存の署名条件は変更しない。
next06/edge25 の results.log 3件、meta/check.log coreテスト構成型検査成功。path.log は40577fb144隔離ROLEの実履歴2区間で632＋633の仮想切断点について期限内の復元と期限切れ拒否を照合。運転中の第4世代は従来版、実有償提出と公開Finalは未実証。

### 12月22日 21:57 JST　ROLE凍結の自己競合

選択状態からの復元で全lifecycleを全用途の占有とした場合、正規のTB1CRF01自体がROLEをOccupiedFreezeにしていた。新規予約のfrom_selectedで、同じroundの保存済み凍結、元の選択親、単独の搬送取引、Ready cutとtermsの本文、直後の選択子での受理とrootを確認し、ROLE自身に限り競合から除く。EXEC・PANELの占有と外部の一般replayは維持。
next06/edge26/meta/check.log はcoreテスト構成型検査成功、all.logは抽出66件成功（用途別の時計、合成160入力を含む）。実際の選択状態を使った新規予約の復元と送信は未検証。公開規則は未変更。現行の台帳書込側には引き続きBlue完全一致があり、新規契約の受付との整合と実証が必要。

### 12月22日 22:00 JST　選択親の次候補と実観測の比較

新契約のClockで候補の親・Blue・DAA・占有を読み取り専用で判定し、実観測でも同じ判定を使用する。Projectionでは親と予約者、確認済み選択辺、台帳世代、ネイティブ候補時計を確認。Holderの署名前観測に追加。候補の空きを仮定した時計判定のみで、署名や発効を許可しない。
next06/edge27 のmeta/check.logはcoreテスト構成の型検査、all.logは抽出試験67件。compare.logは同じ合成G5/G6の160入力で全辺について有償2用途とROLEの予測・観測を比較。Holderの結合ビルドと実走は未実施。旧契約の完全一致を変更していない。新規受付にはprivate_tb1_close、CommonRoleFreeze::from_parent、qf1_terminal_courtの遷移、role_projection、template、CLI、資金予約と署名の同一契約への接続が必要。

### 12月22日 22:11 JST　有償登録のFinal上限と事前見積もりの区別

run12 40577fb144のROLE専用G5でBlue 3075の実際の選択親と収録時計を再生。ここで通常EXECなら開設1537、最終1553。旧日程の最遅開設からの見積1556とは3 DAA差。edge30/actual.jsonの仮想遅延42通り中、旧316日程で時刻条件内6、見積を上限に誤用すると8通りの超過を見逃す。実際の有償JobやFinalは発生していない。
新規契約のcheck_follow_on_clockは同じJobの認証済み登録を呼出元に要求し、PostFinal期限、見積原資、Courtと各提出期限を照合する。独立に登録の真正性を認証しない。通常の非繰延のみ。edge30/all.logで抽出68件成功、meta/check.logでcoreテスト構成型検査成功。通常workerの実送信への接続と新規則の実走は未検証。

### 12月22日 22:14 JST　CLIでのG14・Final送信直前の選択親とDAA再照合

paid_submission.rs でG14応答・異議およびFinalの審査時の選択親と候補DAAを保持。各RPC送信前に同じマーカーから再取得、変化時はPAID_SUBMISSION_UNCONFIRMEDで打ち切る。保存済み原本の選択済み取引照合・再審査を維持する。送信中の競合や複数RPCの原子性を保証しない。
next06/edge31/meta.logは既存edge22依存メタデータとcoreプローブを使うCLI binの型検査。終了0、未使用警告2件。test.logは診断フィールドを単純化した抽出1試験（同一、DAA前後、親変更）。実接続での送信・再編と最終配布版の結合試験は未実施。live.logの公開4台照合はDAA34135、Blue135099。署名・配備なし。隔離run12は旧版の第5世代。

### 12月22日 22:20 JST　初回復旧用ROLEの保持容量と第5交代

新規選択辺の予約簿をオフラインで書込・再読する前に、受理した候補上限・容量規則で、既存の候補一覧、役務、導出行、必要な索引と復旧記録に加え予約簿の実バイト数をキーと長さ込みで検査。旧経路の追加料金は0。実行中の公開網への変更なし。新規の事前割当・繰越解放と実台帳書込は引き続き必要。
edge32/limits.logの抽出960例は2所有者、26枠、繰越なし、支払入力数を6通りに変更。1 MiBに同居させる試算で3,300候補、索引・復旧ありだと5,634 Bが上限。13入力で42 B残り、14入力で26 B超過、128入力で7,778 B超過。128は試験上の入力数で、確保した128原資の全部を予約する要件はない。storage.json、policy.logの境界値とオーバーフロー拒否、meta/check.logのcoreテスト構成型検査成功。実際の公開用定数や候補数は未採択。
edge28/through5.jsonとedge32/through5.logで40577fb144の隔離ROLE専用run12の5回目の無人交代を照合。G5 CRA 3384、HCR 3391、CHO 3444、選択子3445。G6の起点DAA1722を使う未署名試算はedge32/rules.json。新規案18配置で最小Final余裕1、Court・原資12。実有償登録や公開Finalを示さない。

### 12月22日 22:23 JST　選択辺の有償予約とROLE保持容量

4fa310430dの書込時実長検査に加え、replayで予約簿の変更前に所有者・枠・支払入力と役務条件の増分を検査。保持中の義務と使用済みIDも合算する。ROLE自身の不足は拒否、追加の有償分だけが超過する場合はROLEだけを投影し有償は不成立とする。既に保存された有償義務をこの分岐で削除しない。復元は保存簿との一致が必要。
edge33/meta/check.logでcoreテスト構成の型検査、all.logで抽出69件成功。limits.logは160日程×6入力数で候補3300、索引と復旧記録込みの事前判定と実フレーム長を比較。未発効の新規契約の試験で、既存40577fb144運転中の第6世代はこの修正を含まない。公開用定数・前世代予約の解放・実送信とFinalは未確認。

### 12月22日 22:33 JST　run12 ROLE 6交代完了

隔離40577fb144c6b220c8f0b87da1e7eb0d3493245a。edge28/through6.jsonの全6交代で同期8台一致。第7世代はBlue 4076、DAA 2037で開始。edge20/end.logの時計・役務・運転終了コードは全て0、正常閉鎖。edge34/through6.logで誤った子と履歴欠損を拒否。公開4台は22:31のedge34/live.logでDAA 34141・Blue 135111一致。

edge34/replay.pyとgrid.logでG5/G6の実ヘッダ上に仮の提出を置き、EXEC遅延0〜5辺とPANEL遅延0〜6辺を比較。両世代とも署名済み日程6/42、公開開始と締切を各2 DAA前にずらす未署名案42/42。G6で予定登録時のFinal最終DAAは1869（見積1872）、最速は1868から1866へ。時間だけの比較。既存契約へ遡及せず、実際の予約、受理、G14、公開Finalの証跡に含めない。次の有償隔離準備5400秒の特例は未使用。公開G1未採択、Fence未発効。

### run12 全世代の一律前倒しに対する反例

edge35/check.py・results（40577fb144のROLE履歴）。旧freezeを保ったままEXEC/PANEL公開窓を2 DAA早めると、G1〜3はfreezeが新開始と同時、G4は1 DAA遅く不適格。旧窓の時間判定はこの4世代で各42/42。逆にfreezeも4辺早めればG5/G6が各6/42に戻る。一括変更を既存署名に適用しない。

G5/G6専用の新規日程案で別途、各32組の公開遅延と後続予約位置を実ヘッダに照合。Original位置がEXEC遅延より早いかG14位置がPANEL遅延より早い14組は観測子不足で全拒否。残る各18組はFinal余裕最小1 DAA、照合した提出位置にdrive.logのcarriedなし。全搬送枠の空き、資金、実受理の保証には使わない。公開規則の採択・起動には使用不可。

### 有償提出の候補DAAの再照合

新規予約のcheck_follow_on_clockで計算の前後に親・virtual DAA・import epochと読取世代を照合。同じ親でDAAだけ進むケースを含め不一致はWouldBlock。edge36/meta/check.logでcoreテスト構成の型検査成功。edge36/check.rsは実装から照合部分を抽出し、固定、古い／未来の候補、途中の親・DAA・epoch・世代変更、読取不能を模擬した9件成功。通常workerへの接続・送信・公開実証を含まない。

### G14・FinalのCLI送信直前の同一親での進行

paid_submission.rsの各メンバー送信前にworker_sinkが破棄していた同じRPC応答のvirtual_daa_scoreを使用。審査済みDAAとテンプレートDAA、最終DAG応答の親・DAAを照合し、不一致なら署名原本の再照合に戻す。RPC回数は不変。edge37/test.logで抽出1試験（正常とテンプレート前後、DAG前後、親交代）成功、meta.logで既存依存に対するCLIバイナリ構成の型検査成功。照合後の競合は台帳で判定。新規予約の受理証跡を渡すworker統合・実送信は未確認。

### 二重予約防止IDを残した隔離有償枠

edge38/limits.py・sizes.py・results。抽出したRustの事前検査と実フレーム復元をG5/G6の160日程×解放済みID数6条件×入力2〜14件で照合し12,480件一致。現行候補3300で索引・再起動分を引いた5634 Bに対し、26枠、当期2所有者、旧未決なしでは4844 + 73×解放済みID数 + 68×(当期入力数−2) B。IDが0/4/6/10件なら最大入力13/9/7/2件。11件なら最小2入力でも13 B超過。この場合は有償開始不可。旧未決分は別途加算する。仮にG1〜G4で各1件、G5で2件を全て解放した場合もG6には6件残る。実際の台帳の件数は未確認。残高だけで開始可とせず、履歴削除や署名済み容量変更で回避しない。

### 未署名G1候補の容量試算

testnet12_tb1_generation_candidate.py の --peak-booking-bytes に旧義務・使用済みID・フレームを含む予約簿最大バイト数を渡すと、索引と再起動分を別途差し引き、現行3300以下で収まる候補数の上限を報告。採択値・署名・保存形式を変更しない。入力未指定時は従来出力を維持。edge39/full.logで27件成功、edge38の実測78サイズで各上限と次の1件の境界を確認。入力の真正性や採択可否は判定しない。

### 12月22日 22:44 JST　RC3前版と会計期

edge40/verify.py・logでgenesis、params、scheduleをRC3定義と照合し、公開4台の稼働プロセス・選択状態を再確認。DAA 34146、Blue 135122。ここから通常+100なら34246で、次の配賦境界34240を6 DAA過ぎる。保存済み4台の照合済み報酬枠は34118で411790126563 sompi、見積444562014000 sompi。34146時点の残額は未取得。現会計期の未予約枠を発効後の原資として扱えない。first_exec::tickにはexec_v4、発効、会計期一致が必要。edge21の部分履歴を全期間の未使用認定には使わない。発効候補の事前検査は次期の実台帳でやり直す。

### RC3の採択受理記録と延長履歴の接続

edge41/join.pyで保存済みapproval・eligibilityを再生成照合し、延長した4台のbinding31716の共通履歴を全フィールド比較。旧区間末尾と同じ選択ブロック、vestingStateRoot、UTXO、設定IDを確認。edge41/join.jsonでSmolLM2のコンテナ束縛31891より175 DAA前の31716から、採択32506・受理子32507を経て33830まで4230ブロック。対象Attempt・Riderの記録なし、未帰属なし、EXEC予算書込0。先の32080起点の不足189 DAAは解消。束縛の一意性、過去の再登録排除、33830後の追随、全期間の移行資格は別途。署名・発効資料に転用しない。

### RC3後続観測の再生と登録の不変条件

edge42/replay.py・result.jsonで33862〜34118の保存済み11時点、4台計836呼出分を再生。全時点で対象SmolLM2の有効YES・世代1・32506の同じ採択ブロック・reservedSompi=0を確認。33862→34022は160 DAA差。時点間で完結した利用や報酬ゼロのAttemptを排除できないため連続走査に代用しない。

現行objects.rsのTirClassContainerBoundV1は同一rootを再記録せず異なるrootを拒否。common_admission.rsのnext_admission_generationは既存headの保留解消後にchecked_add(1)。aux_rowが読めない場合もNoneなので、現行コードと有効世代1の観測だけでは歴代版の登録・削除や全生涯未使用を認定しない。

### DAA 33830から34147の受理ID連続照合

edge43/verify.py・route.jsonで4台のRC3同一経路634辺、810受理IDと33830の根から34147までの受理根を照合。1台の本文では同じIDが複数ブロックに存在し、厳格な一意収録元検査は不合格（body.log）。別途content.pyで署名ハッシュ・verboseDataを除く全取引フィールド一致を要求し、重複4件は全候補を保持、収録元を未特定として内容のみ検査。20の追加マージヘッダーを含み、662呼出を保存・再生。対象Attempt候補0。read.py・read.rsで受理済み非Coinbase176件を既存Rust型で復号・再符号化。SeatReadinessProvedV2 170件（対象74）、KernelRouteV1 6件（本文内に対象IDの直接記載0）。Kernel内部の間接参照、予算差分とRider、全期間未使用の確定には使わない。初回予約・署名根拠には不十分。

### RC3 33830〜34147 の内部取引・重複候補

edge44/read.py・read.rsで受理非Coinbase176件の外側を再符号化し、KernelRouteV1全6件をKernelRouteObjectV1::decodeとencodeで完全一致確認。内部は2つの試験に各3件のAttestEligibilityExamV1、verdictは全てReproduced。新規有償EXECの直接提出ではない。試験の対象モデルや予算差分はこの結果だけで認定しない。

edge44/copies.py・copies.jsonで曖昧4件は受理子DAA 33835/34053/34057/34144、すべてSeatReadinessProvedV2。各子の選択親ともう一つのBlueの両方に同一署名ハッシュ・同一本文を各1件確認。Redなし。受理集合には各1回のみ。順序だけから受理元を推定せず、厳格な一意性検査の結果を維持。

### 通常EXECの配賦境界と代替経路（edge45/project.py・results）

RC3 4台の11観測でモデル残額を整数再計算。10区間の総加算量中央値640169300160 sompi/DAAを各時点から延長すると、予約の追加なしでは全て選択DAA 34166で444562014000 sompiに到達する試算。ただし＋100の次Fenceより前に34240で失効し、新契約の原資とは見なさない。

次期に同額20165333013 sompiの有効配賦が2期分、他の重みが据置き、通常枠のみ、開始34240、未予約、同じ価格なら最初の充足は34468、他の重みが倍なら34697。中央値で次期内に到達可能な他の重み合計は452983035542547265以下（+1で不足することも検査）。初回専用枠の控除、他の消費、配賦・加算速度の変動、実際の開始遅延を含まない感度分析。次期は実測の開始・残額・選択親と候補の両時計、TB1受付窓で再判定する。Final時刻や実行許可ではない。

### TB1役務の次候補の時刻判定

新規契約のHolder観測でEXEC、PANEL、ROLEの次候補を同一の親・Blue・DAAから算出し、参照後に選択親・DAA・取込世代を照合。未決の用途だけ現在の選択辺位置に拘束。終了した用途は進めず、有償予約なし・予約拒否時もROLEの判定を維持。edge46/all.logで抽出70件成功（140辺で観測と候補判定を比較）、meta/check.logでcoreテスト構成の型検査成功。占有前の時刻判定のみ。Holder全体のビルド、実予約の書込・署名・送信・公開運転は未実証。

### 89936686b8の役務時計モジュール型検査

edge47/meta/mixed.logでキャッシュの異なるchallenge型が混在。edge46で使った依存構成に統一し、rustc 1.93.0でcoreを非テストライブラリとしてmetadata生成成功。edge47/worker.pyで実際のedge_review.rs全体とhandover_votes::currentを取り出し、このcoreとkaspa_coreのfingerprintから解決したlogを使いlib・test両構成で型検査成功。worker.log・deps.jsonに記録。kaspad全体の結合、実行および署名の検証は含まない。

### TB1後継予約と台帳上の前任の一致

再生可能な新規予約（TB1EBL02）の適用後・巻き戻し前に後継の世代決定を参照し、前任IDが旧予約の所有者と一致することを要求。旧予約なしは初回復旧の直接の後継に限定。復元時は役務引継ぎのsource_roundと前任のROLE roundも照合。edge48/all.logの抽出71件（前任欠落、別世代流用、初回・自己への循環、ゼロIDを含む）とmeta/check.logのcoreテスト型検査に成功。実DBでの再編・予約の終端解放・公開運転は未確認。予約の書込は引き続きリハーサル限定。

### 12月22日 23:09 JST　RC3通常EXECの再観測

custody06/allocation-1797948548089924000とedge49/state。公開4台各19呼出を保存・再生、選択DAA 34155、Blue 135140、候補34156、3/7認可。SmolLM2通常報酬枠437247494454、必要444562014000、不足7314519546 sompi。利用可能683555ブロック単位は別会計。12時点での感度再計算も現期34166到達見込みだが＋100なら34255で現期外。公開操作なし。

観測前に未使用の古いedge09・edge11のcore型検査中間物とedge10/mass試験実行物のみ削除。edge49/spaceにSHA256とdf記録。空き13362924→13682672 KiB。現行バイナリ、DB、再生成元・試験記録を維持。

### 隔離用日程の未署名ID照合

testnet12_tb1_isolated_rules.pyの任意 --edge 入力でEXEC/PANEL/ROLEの3つのcommitmentとTB1FPL01（304 B）を取り込み、両端の位相で受理子・上限・幅を検査。旧calendar→edges→follow→restartの順で照合。未指定時の旧IDと共通署名側の入力制限を維持。edge50/full.logで隔離設定、日程、事前検査、HolderのPython試験51件成功。新規入力の読み戻しは模擬。実際のRust出力との比較、役務条件からの再導出、合意受付・署名・運転には未接続。公開採択資料に使わない。

### 隔離日程IDのRust・Python相互照合（edge51）

be27057492 を基に run12/isolated-316-4057 の generation.json を funded-plan.json の入力SHA256・規則・IDと照合。edge48のG5/G6模擬160入力から Rust Service::edge_commitment を再導出すると正規化後は同じ1組。各入力で3役務のみ、続行計画付き、役務順反転の3 IDを両言語で照合し、順反転で別IDになることを確認。旧設定1、160×3、破損4（切断・大文字・タグ・幅ゼロ）、共通固定例1の486行で一致。独立486日程の実証ではない。共通固定例を両言語の回帰に追加。

edge51/compare.py・vectors.py、all.log。既存依存を利用し Rules のID部分、RestartWindows、digest、plan_wire、役務処理を抜粋したRust試験69件、Python isolated_rules 6件成功。試験用のWindow importのみ抜粋側に合わせた。ノード全体のビルド、署名、実際の起動・受付・全資源予約、公開発効は未確認。試験用負荷と続行窓を公開採択値に流用しない。

### 新規予約のROLE原資検査（edge52）

83c823eeee では rehearse_native_booking → check_new_funding が続行計画か有償枠を欠くと全検査を省き、有償枠があってもROLEの入力を検査していなかった。現在の割当IDでROLEと成立した有償分の各予約を再照合し、同じ観測世代・tip・DAAでbond拘束、payout、UTXO欠落・残高ゼロを検査する。旧Court等の既存義務には再度未消費を要求しない。ROLE単独、同時予約、各入力拒否、索引欠損を含む抜粋70試験合格（edge52/tests.log）。coreテスト構成のrustc --emit=metadata成功（edge52/meta/check.log）。
対象は未署名の事前検査。実台帳上の出資者照合・必要額充足・排他的な予約の合意書込、実走、公開Finalを証明しない。既存の公開規則と署名経路は変更なし。

### 12月23日 02:31 JST　公開4台の報酬枠とROLE手数料の照合

edge54/log・state、custody06/allocation-1797960710112723000。旧RC3各19応答の再生・ハッシュ照合成功。selected DAA 34,228、Blue 135,291、採掘認可3/7。SmolLM2は通常枠487,474,193,267 sompiで必要444,562,014,000 sompi以上。予約・Job成立を意味しない。期末境界34,240まで12 DAA。現在からの通常Fence +100では間に合わない。edge54/freshは次期資本量・他モデル重み・増加率の感度試算で、次期観測ではない。現状維持の仮定で34,862〜34,924、対象資本2倍かつ他モデル重み一定の仮定で34,460〜34,482。境界後に再測定する。

19520b52f4から新規の未署名予約リハーサルにHolderBudgetを必須化。単一入力の通常役務取引に限定し、ROLE→有償の順で予約者と支払アドレスを別々に確認。依頼本文・入力・取引形式・釣銭・手数料・個別と合計の上限・coinbase成熟を固定観測点で照合する。候補の役務見積・支払委任の認証と供給、Jobロックの確認、台帳への本書込は別途必要。公開署名・送信なし。
edge53/tests.logの70件にはfeesが未収録。抽出側に明示追加し、tests3.logで対象名を含む71件成功、edge53/meta/check.logでcoreテスト構成rustc --emit=metadata終了0。配布版の検証ではない。

### 12月23日　通常役務の実見積と署名前の再検査

d2d6e6928f から funded_fee_rows の通常手数料を prepare_holder_carrier_with_quote に接続。既存の署名対象と手数料上限を維持し、準備前の本文digestと出力、支払鍵のアドレス、入力・釣銭・成熟を HolderQuote::check_action で追加照合。単一actionの検査であり複数予約の総額認証とは別。GC2の専用予約は普通の資金として扱わない。署名予定を書き込む直前と入力ロック時に選択点、取込世代、対象時計、通常原資の未消費・未拘束・payout不在を再確認。署名予定の永続化後に停止した場合の二重署名禁止は維持し、欠落した署名の再作成はしない。

edge55/verify.py、log2。実際の journal、retain_once、通常見積部分と署名呼び出しを抽出し既存依存で13件成功。模擬の鍵と原資で価格計算から照合を実行。古い観測で署名予定もロックも生成せず、復旧済み署名を変更しない試験を追加。呼出部分の型検査は抜粋、ノード全体の結合・複数workerの実走・予約簿の合意受付は未検証。実鍵、公開送信なし。

### 12月23日　Original・Finalのローカル手数料一括予約

87db0be366の resident group は全体の費用検査後、入力の再確認前に1件ずつ予約を永続化していた。全入力の再確認を保存前にも追加。Original 4件とFinal 3件は同一の支払方針の新規分を1ファイルで排他的に保存。旧単一行は読み取りを維持し、既存分は金額・入力・拘束内容を照合して一度だけ計上。新規分が1件なら従来形式。2〜4件ならTB1FEE01で方針ID、先頭索引、全体の検査値を照合。継続用の単一action権限を一括支出に転用しない。旧実行物は新形式を読めず停止するため、新規記録後に旧版で同じ役務を再開しない。署名記録を巻き戻さず対応する読取版を維持する。公開適用前に復帰用バイナリでも確認すること。

edge56/harness.pyで変更した予約方針・保存処理と署名journalを抽出、既存依存で24件成功（edge56/tests.log）。同じ残高から二つのスレッドが異なるFinalを同時予約し、片方だけが3件とも保存され再読できること、旧1件＋残2件、重複索引拒否、2〜4件の各切断位置と各バイト変異拒否を確認。共通ディレクトリ・同一方針に限定。別ホストの同一UTXO競合、合意への書込、実ノードでの停止復旧、公開Finalとは別。funded_resident_group全体の型検査と実走は未了。

### 12月23日 02:53 JST　9eee31be92の隔離構成の型検査

edge57でrustc 1.93.0 --emit=metadata。40577fb144の既存Cargo依存情報・生成済みprotocol/SDK入力を使い、変更したconsensus/core、consensus、kaspad、misaka/apps/cliは9eee31be92から読み込んだ。既存core単体の流用ではfeesとnext_service_clockが未収録。coreに依存する39ライブラリ（kaspad_lib含む）を依存順に型検査。wRPCのハッシュなしファイル名による旧RPC混入をfingerprintで解消。misaka-rfc12-private-nodeのbin終了0。CLI側の追加依存3件・misaka_cli・misakaも含めて44対象の終了を確認。テスト構成はtest-lattice-windowsを追加した別ツリーで43ライブラリを型検査し、kaspad_lib --test --emit=metadata終了0。実際のfunded_resident_groupと役務試験の呼出を含む。未使用警告あり。テスト実行・リンク・配布ビルド・公開設定での稼働は未確認。

edge57/check.py、retry.log、entry.log先頭bin 0、cli.py、cli.log、verified.sha256、dev/cli.py、dev/run.log、dev/tests.py、dev/result、dev/verified.sha256。中間の失敗ログも保全。edge57/spaceに不要な検査実行物edge55/probe、edge56/probe、旧型情報edge47/metaの削除前後を記録（13,471,160→13,761,812 KiB）。テスト専用43個の一時rmetaも利用終了・参照なし・SHA256確認後に整理（13,295,392→13,524,452 KiB）。通常の隔離構成の型情報は保持。会期開始、署名、公開操作なし。

### 12月23日 03:02 JST　初回復旧の受理と後継予約の再照合

09c7fa6e72上の隔離候補。後継予約の再構成で、初回の搬送ブロックから最初の選択子を導出し、現在のtipの読取り保護下でその子の状態と元のTB1RCV03受理を照合する。搬送ブロックの祖先関係だけで初回受理を認めない。通常の初回検査は引き続きtip時点の条件を適用する。

edge59/resultの抽出試験6件、edge59/meta/check.logのcore試験構成の型検査成功。edge59/history.py 6で40577fb144の隔離run12のG2〜G7間の選択履歴（Blue 916〜4076、5区間、延べ3,165箇所）を再生し、各区間の最初の子、受付・期限切れ、子の不一致と履歴欠落の拒否を確認（edge59/replay）。この再生は時計部分のみ。新規則でのG1実受理、全資源予約、署名、実台帳での有償Finalは未実証。edge58/space記載の使用終了済み検査実行物のみ整理、空き13,521,424→13,647,580 KiB。

公開RC3の読取り専用観測。DAA 34,236では通常枠492,978,489,027 sompi、必要額444,562,014,000 sompi。34,239で4台がepochRollPending。旧期の表示額495,042,599,937 sompiは利用可能と判定せず、次期試算にも加算しない（edge60/log、edge60/roll.py）。未採択の公開G1、Fence、QF1の状態に変更なし。

### 12月23日 03:07 JST　新規3用途の同時上限と公開RC3の期替わり

3694255e19上の選択辺候補。replay_lanesで既存の共有予約簿に投影する前に、stage_capacityのpartitionからCourt用schedule_partitionをchecked減算し、同一の絶対辺でROLE優先、EXECとPANEL一括の順に新しい5区間ずつを照合する。6軸とMass上限、単独markerを検査。別の試算用予約簿は永続化せず、共有台帳に二重加算しない。既存の9軸共有簿の照合は維持。G1時点の旧役務、Courtと既存拘束の全件を選択状態から復元する作業は残る。公開規則では未発効。

edge61/test2.logで抽出回帰69件成功（6軸別不足、ROLE単独可否、計算超過、半開区間の末尾と1辺の重なりを含む）。edge61/meta/check.logでcoreの試験構成をrustc 1.93.0 --emit=metadataで型検査成功。リンク・新版実走は未実施。

edge60/log4、after4、custody06/allocation-1797962718686537000。公開4台の読取り19項目ずつで選択DAA 34,240、Blue 135,315一致。SmolLM2の旧期末表示は持ち越されず、当期通常枠631,434,204 sompi、予約0、必要444,562,014,000。重み437326738311013、総和221688301130188729。旧期内で実測した全体増分の最小・中央値・最大と新しい配賦比率が継続し、追加予約がない場合の初回充足は順に34,613・34,592・34,579。次境界34,960。TB1の採択・受理や有償ClaimのFinalを予測する値ではない。公開操作なし。

### 12月23日 03:11 JST　後継予約時の既存役務・Courtの保護

dafcc759dc上の隔離候補。replay_lanesの引継ぎ搬送ブロックの事後状態から、前任予約と同じ読取りでSelectedRangeReaderにより現存する全stage予約を取得する。SCHEDULE控除後、専用枠を上回ってCourtへ貸し出したcompute/transient Massを既存service_occupancyから算出して控除。登録済みの全予約が収まることも先に確認する。前任までのBlue・DAA別ピーク、係争中の保管、当代のReady・公開・保管を保護し、当代の交換4段階と凍結は新しい5区間の検査で数える。当代の欠落・重複、設定IDや受理点の不一致、上限超過では予約を進めない。既存の引継ぎ契約と公開設定に変更なし。

edge62/probe.py、compile4、result。抽出試験7件合格（簡易入力の既存役務・保管・重複・受理点・Court貸出の2件、split_windowsの5件）。edge62/meta/check.logはrustc 1.93.0のcore試験構成の型検査成功。実台帳のCourt占有読取を含むリンク・実走は未実施。この変更は6軸のstage余力を求める処理。初回予約簿の全9軸・既存原資とmarkerの照合、新版での無人実走、公開G1の採択、公開Fenceと4台同一有償ClaimのFinalは引き続き未確認。公開操作なし。

### 12月23日 03:15 JST　新規ROLE・有償予約の原資競合

355f9c4333上の隔離候補。virtual側のpalw_v2_locked_bond_outpointsはBondと一部の手数料予約を返す。これだけではQF1供給者入力、未決済escrow、外部支払拘束、MOE3原資所有の確認にならない。edge_bookingの書込み直前と、REPLAY_TAG差分を順適用した後・逆適用する前の後継側で、新規ROLEと有償分の入力集合だけを選択台帳で照合する。供給者・Bond・外部支払・MOE3は出力番号込みのキーで照合し、未決済escrow、GC2、fast job、minimal reviewの手数料索引は各一回走査する。以前の世代の既使用入力を新規支払として再検査しない。旧形式と通常の手数料・成熟確認を保持。

edge63/meta/check.logでcore試験構成の型検査成功。edge63/resultの最初の抽出試験はMOE3の所有者索引だけの試験入力が復元時に拒否された。edge63/check.rsとresult2では既存40577fb144依存を使って検査関数を抽出し、復元済みのQF1索引で同じ取引の別出力を区別して一括拒否・解放を確認し、孤立したMOE3索引は復元時に拒否することを別途確認（2件成功）。新規の内部状態直接試験は型検査のみ。正規のMOE3受賞を含む新版の実台帳、競合時の実運転、全9軸と初回予約、公開G1採択・Fence・同一Claimの4台Finalは未実証。公開操作なし。

### 12月23日 03:20 JST　引継ぎ予約の物理上限と有償提出直前の再照合

521422b041上の隔離候補。初回の後継予約を含め、引継ぎ搬送点のGC2共有供給・カレンダーとparamsを照合し、通常枠控除後のmarker、bytes、compute・transient・storage Mass、検証量、IO、搬送量、Court保管済み・割当済みとdealer保管分を控除した保管量を上限にする。新規予約の開始可能辺以降を走査し、既存の期間をまたぐ需要も含めて予約簿との小さい方を使用。過去区間の保存内容は維持。従来の6軸stage検査と併用し、同じ供給を加算しない。ROLE優先、有償分の一部だけを登録しない。

呼出元のなかったcheck_follow_on_clockをcheck_follow_on_candidateに変更。現在の選択親とroot、保存した予約の一致、同じ候補のBlue・DAA、既存のtb1_conditional_packet_roomでCourt・dealerと背景IO・搬送負荷を再確認する。事前の物理上限は将来のmarkerの空きを保証しない。通常worker・テンプレートからの呼出し、実際の受理証跡、見積と実負荷の対応、予約の通常差分書込みは未接続。G1自体の署名条件の採択や公開発効を意味しない。

edge64/test3.logの抽出回帰72件成功（9軸別の不足、過去区間と継続区間の境界、通常枠超過、保管量境界・算術超過を含む）。edge64/meta/check.logでcoreの試験構成の型検査成功。提出直前の追加部分は型検査のみ。新版の実走、公開Fence、同一有償Claimの4台Finalは未実証。公開操作なし。

### 12月23日 03:24 JST　稼働中の初回役務の確認を通常workerへ接続

9cbe72c0ab上の隔離候補。holderのsuccessor_exchange、funding、duty_keysがedge_reviewから呼ぶpalw_tb1_edge_projectionの実装を確認。from_selectedでは従来、後継のDecisionがなく初回割当IDが一致すると直ちに従来日程を返していた。選択辺規則を有効にした候補で、発効以後のG1が現役の間だけ、読取りコールバックを抜けてから最初の選択子を取得し、funded_bindingsでTB1RCV03の原本・受理位置・親子関係・状態root・4席の鍵の受理と担保を照合する。選択枝の逆転、子の欠落、取込世代・virtual世代の変更時は処理を保留。照合後もG1には元の署名済み日程を使う。旧契約、後継成立後の保留義務、役務期限後の復旧に現役時の担保要件を追加しない。

edge65/resultで抽出試験8件成功。対象期間・子の選択・受理証跡・選択辺の試験であり、実際の4席の担保照合と署名は未実走。edge65/meta/check.logはrustc 1.93.0のcore試験構成で型検査成功。公開用G1は未採択。新規予約の通常差分書込み、後継役務の実行、Original・G14・Finalの候補検査とテンプレート・送信経路の接続、実台帳での負荷と通し運転は未完了。公開操作なし。

### 12月23日 03:28 JST　後継予約の起点を台帳から導出

16d94ba1b7上の隔離候補。CommonHandoverの収録時には自身の受理子は未確定なので、そこで将来の子を予約行に書かない。prepare_bookingは最初の直系選択子を読み、既存の実受理・状態root・G1からの序数と署名済みopeningを照合する。新規と復元はselected_prefixを共用。初回の選択辺予約簿の固定容量は元の共有供給から通常分を引いた値で作成し、保管済み資料を控除したその時の余力を別途適用する。前任の選択辺台帳が既にある場合はその記録を使用。既存のCourt、stage、原資の検査は別途維持する。呼出側の復元内容が導出値と異なる場合は拒否し、初回扱いで架空の予約や容量を混入できないようにした。準備時と試験書込み直前に対象の前任が現在の行と一致することを確認する。

edge66/test2.log 抽出回帰73件合格（容量・履歴・受理子・起点・rootの差替え、巻き戻し後の古い書込権を含む）。edge66/meta/check.logでcore試験構成の型検査成功。新規準備入口の実台帳での呼出し、支払入力・署名権限を全ノードで一意に照合する受付経路、通常差分書込み、後継役務の稼働、公開規則採択・Fence・4台Finalは未完了。公開操作なし。

### 12月23日 03:33 JST　通常有償Devnetでの共有供給検査の矛盾を修正

651c695ac2で検出。Rules::isolated_predecessorはGC2 profileなしを要求する一方、tb1_edge_supplyはGC2のshared::selected必須であり、通常の有償隔離構成に対して必ず拒否していた。private-integration-configで、同じ隔離genesisの有効な選択辺規則、発効済み、通常の初回役務policy、GC2契約なしを確認した場合だけ、既存の通常供給値で9軸検査に進む。check_gc2_protocol_profile(None)、設定と台帳の供給・カレンダー一致、保管・通常分控除は維持。GC2の導入や公開用の採択は行わない。

edge67/compare.py、result2。run12のpaid-genesis-v2.borsh、economics.jsonのSHA256を再照合、元のParams・Schedule IDが一致。既存の依存ライブラリと今回の規則関数を組み合わせた抽出検査。実会期の旧規則に診断用3識別子を加えたメモリ内入力でDAA 141/1454/2037、直前、旧規則、genesis変更、公開T12を比較。初回は試験スレッドのstack上限で停止。RUST_MIN_STACK=67108864で同じ検査実行物の77件合格。edge67/meta/check.logでcore試験構成の型検査合格。フルリンクのisolated_generation_roundtripや有償会期は未実施。edge67/spaceで終了済みedge63/probe・edge67/compareだけを整理し13,179,184→13,368,840 KiB。新予約の通常書込・自動提出・公開G1採択・公開Fence・Finalは未達。

### 2026-12-23 03:37 JST — selected-edge の実搬送量（ce16dd4180 差分）
- stage_capacity の PUBLIC_VSS は phase 1–4（Ready 含む）、close は 5。successor_room が 4 を旧暦にも残し 0 を消していたため、初期交換 0 を残し 1–5 を新暦で予約する。旧暦全量の独立検査、他世代、公開と保管は維持。
- Policy::successor_demand が署名付き 1 入出力の native envelope と段階別枠から 9 軸を導出。anchor の新規・復元共通経路で仮の需要を拒否し、有償側のみ不適合なら ROLE は独立。PANEL 共同制御の実取引は EXEC 側に一度計上。
- ../edge68/meta/check.log は core test metadata 終了0。../edge68/result は抽出試験8件成功。TESTNET_PARAMS + 初期 policy で 3用途各4段階1件、見積 12399/12531/12263/12330 B、0・2・u64::MAX を拒否。合意上のサイズ算式であり伝播実測ではない。
- 未検証は実 profile の再生成・承認、予約書込みと実収録、統合リンク・有償実走、公開 Fence と同一 Claim の4台 Final。旧診断の仮需要による合格を流用しない。署名・送信なし。

### 2026-12-23 03:41 JST — 予約の復元条件と公開進行
- fcda0b02e7 差分。TB1EBL02 復元時、初回後継が別の所有者（失効済みを含む）を持ち込めないようにし、ROLE および予約済み EXEC/PANEL の Blue 下限・公開 DAA・期限と各5段階6資源を元の opening・Reservation に照合。旧形式を維持。選択枝での完全再計算は別途必須。
- ../edge69/result 73件、calendar 9件の抽出試験成功、meta/check.log core test 型検査成功。実取引による台帳書込・実収録の実証ではない。署名・送信・配備なし。
- ../edge69/public.log 03:39 JST 公開4台同一ブロック DAA34252 Blue135339。03:05の34240から毎時約21.4 DAA。仮に +100、隔離案1世代316、G6模擬144〜147 DAAを順次要する場合、起算後約26時間。採択・実走・配備時間を含まない参考値。公開用の日程と発効点は未確定。

### 2026-12-23 03:52 JST — 初回予約の入力と再読込
11c6ef06bb 差分。edge70/meta の3エラーは replay の引数変更漏れ。旧予約は保存値を再検証し、新規 prepare_booking は受理済み opening から各用途の絶対日程、容量 policy から9軸需要、署名済み follow plan と実受理子から有償3区間を導出する。edge71/meta/check.log core test 型検査成功、edge71/result 抽出17件成功（PANEL 2世代の日程、短い段階、過大な率、早過ぎる凍結、期限差分不正等）。運用者の入力を合意上の支出権限にはしない。実台帳反映、実送信、公開採択は未達。

### 2026-12-23 03:54 JST — 予約の保存量
e2edbcf579 差分。aux の値は Borsh Vec の中に型付き Vec を格納するため、外側の値長に加え内側の4 Bが必要。見積と書込みの共通計算を導入。26区間2所有者2入力の例は4,848 B、旧ID10個で5,578 B、11個で5,651 Bとなり5,634 Bを超える。edge72/result Borsh 抽出1件、py.log BookingCapacityTests 2件、meta/check.log core test 型検査成功。書式と旧台帳は変更なし。

### 2026-12-23 03:57 JST — 新規予約と復元の分離
f361df74b9 差分。受理子から親まで実選択辺を辿り、予約候補が開始境界を過ぎる場合、公開DAA到達時、過去の費用義務を含む場合は新規受入を拒否。有償側だけの不足はROLEに波及させない。見積開始時の読取世代を台帳外で固定し、復元や任意の履歴再生からは新規書込検査に進めない。edge73/result 21件の抽出試験と meta/check.log 型検査成功。実予約、実送信は未実施。

### 2026-12-23 03:59 JST — 3用途の storage Mass
e42b646b50 差分。汎用見積の storage 0 を継承せず、1入力1出力の段階ごとに compute と transient の大きい方を1回予約。PANEL の共同制御はEXECに含める。実収録時の入力・釣銭による再検査を代替しない。edge74/real 9件、meta/check.log core test 型検査成功。edge74/cross.log、net.log は同じ抽出74件を2条件で実行。edge48/rust-check/inputs のG5/G6 160通りに3用途の各5行を代入し、全枠および仮定した残枠[28834,61016,11776,96468992,917504,6291456]で通過。後続のJob/Finalと付帯義務は仮負荷、前世代・Court実残量は未反映。資産認証・実収録の合格ではない。

### 2026-12-23 04:16 JST — 隔離Final候補、TB1費用入力を他の支出から保護
今回の対象は隔離8台、同じ最新候補の初回復旧・無人6交代、BFT停止時の有償推論とG14、同一Claimの4台以上のFinal、資産・履歴復元、公開用規則案まで。公開操作・公開進行待ちは含めない。
- cda081c89f。新形式の選択予約行を元の署名済み世代日程・予約へ照合し、現存する前世代分を含む各出力を列挙する。通常の支出ロックと、GC2・fast job・review feeの支出例外に渡す保護対象の両方に登録。候補検証とvirtual構築で同じ一覧を使い、外部支払、SDK、CLI市場・並行Jobも除外する。旧診断行から支出ロックは発生しない。
- edge75/result 抽出74件成功。既存・新規費用出力を同じTxIDの別indexで予約、保存復元、一所有者の除去、前状態の再読込を確認。実ブロックの再編ではない。edge75/meta/check.log core試験構成の型検査0。edge76/pin、cli.status 通常構成44対象、entry.status の bin 0。初回試験用ツールはmuhash解決、次にテスト機能不足で停止。dev/cli.status でtest-lattice-windowsを含む43対象とdev/test.status のノード試験構成が型検査0。rustc metadataのみ。リンク・実行は未実施。
- edge76/space、dev/space。再生成可能な旧edge57/meta 44本と終了したedge76/dev/meta 43本に限定し、照合・lsof後に整理。通常版edge76/meta、署名原本、台帳、試験記録は保全。実空き13,324,020 KiB。
- 未接続のため有効化禁止。通常のHolder見積を署名済み原資委任と見なさず、予約本体を全ノードが同じ選択親で再検証できる受付経路、実取引の署名・内容・入力照合による専用支出と差分消費、完了時の解放を一体で実装する。現在のstageはリハーサル専用。隔離の新規有償会期は未開始、準備5400秒の特例は未使用。

### 2026-12-23 04:20 JST — TB1の費用予約への支払者同意
da277a9ce6 差分。新規見積で各UTXOのアドレスを出力と照合し、親・state root・予約行全体・各入力の正規未署名取引・個別手数料と上限・釣銭・全体上限に署名を拘束。初出順に異なる各支払者1署名を要求。edge77/result 抽出75件（試験鍵2種3入力、欠落・順序・重複・別親・別root・別本体・上限差）、meta/check.log core試験の型検査0。現状は通常Holder用の台帳書込リハーサルの検査。支出署名、未生成の後続取引への包括委任、Job原資、実台帳受付を代替しない。

- a6fb8949ea 後の部分復元。適用済み差分に限って予約行の世代連続性・費用入力・保存形式を全体復元と同じ規則で検査。edge78/meta/check.log は core 試験構成の型検査成功。未適用の末尾に不正行を置く回帰を追加、実行は統合試験待ち。
- 現Goalは固定候補で隔離8台・6交代、BFT停止下の有償推論とG14完全再実行、同一ClaimのFinalを4台以上で照合する。旧版の6交代は参考のみ。公開用の採択候補・移行条件と残存リスクを記録し、公開配備・DAA到達・Fence発効・公開Final待ちは別Goalに分ける。

- 9f9324bbcb 後、prepare_booking で新規予約の最初の受理子と搬送履歴を、指定親から交代引渡し元までの同じ選択親列から導出。start_edges + 1 ヘッダ以内、元より前は読まず、以後の本体は64件以内ずつ再照合。edge79/result は cursor 単体5件成功、edge79/meta/check.log は core 試験構成の型検査成功。既存予約の復元は従来のページ読込。新規予約も現在はローカル事前検査であり、固定親の合意用履歴API・台帳への受理と支出の接続は未完了。

- 5d04f00653。新規予約を選択親の状態から再構成する経路を追加。検証用のViewはローカルのproducer世代・import epochを持たず、ライブ署名には流用できない。CloseHistoryでG1当時の親に対する確定点を導出。費用照合は枝ごとのUTXO入力を受け取る。verify_at_parentは履歴読取エラーを保持し、部分採用を拒否、支払者同意を照合する。CheckedBookingの消費は検査済みのblock・DAA・Blueとstageの親・root一致を要求。
- edge82/pin・resultsで固定ソースの依存29クレートをkaspa_consensusまでrustc metadata検査、全件終了0。検査・適用の関数はまだ通常取引から未呼出。次は版付き搬送本体、選択親と受理グループ・原資の照合、candidate/acceptの接続、実支出の限定認証。未接続部分を実台帳書込・実走の合格としない。

- c4f01011d5。隔離用普通世代規則の有効時に限りTB1EBK01を候補本体で認識。ROLE単独または有償併用の署名対象を復元し、選択親・merge後UTXOの一致、候補内支出との排他、支払者同意を検査。検査済みの行をtransition extrasで運び、ordered prefixの親状態からkernel rowの差分を作成する経路を接続。edge83/pin・resultsは29クレートの型検査成功。公開発効なし。
- edge84/resultは既存依存で抽出した76件成功。予約フレームの再符号化、別親、件数、途中切れ、余剰データを検査。フレーム試験の署名はダミー、支払者の実署名試験は別。edge84/metaでは旧fixtureの2件に予約欄が不足、Noneを明示しedge85/meta/check.logでcore試験構成型検査成功。edge82の旧検査用rmetaのみ未使用照合後削除、空き13290921984→13461061632 B、ハッシュはedge82/verified.sha256。
- 未実証。実際のmempool・template選択と署名済み送出、収録後の受理・差分保存と復元、費用UTXOの限定支出、支払済み義務の扱い、競合時の再試行、未生成の後続役務の予約を検証する。現状の費用見積は生成済み単入力取引に限る。実ブロック未実走、変更後の実行物なし。

- e26f3e7d3b。隔離用TB1EBK01を初回選択とrefillで同一の選択親・単独lifecycle枠に限定。候補内の支出競合と見積入力をチェックし、virtual_readを解放してから親履歴と署名を再検査。不適格な行は手数料と対で候補から外す（mempoolからの削除ではない）。Holderの送出世代検査にも追加。
- edge86/result 抽出76件、template.result 抽出16件成功。後者は既存core rlibに新TAG定数のみ現ソースから補い、common_roleとrole_releaseの候補選択を実行。edge86/pin、resultsとresumedで39クレートの型検査成功。37件後に空き容量の下限で停止、一時的に12,072,584 KiBまで低下、14,998,604 KiBに回復後に同一ソース・同一targetの残2件を実施。旧edge83の不要な検査用rmeta29件だけを未使用照合後整理（edge83/verified.sha256、edge86/space）。
- 新規予約の実送出、mempool受理、実費用支出は未実測。現状のHolderではedge_review::observeが選択後に観測だけで戻り、funded_fee_rowsは対象世代を保留する。通常の予約生成・正規支出の接続と世代別のVSS運転が残る。

- 9dadcce169。隔離用TB1EBL03に支払者同意済みの通常単入力取引IDを予約入力の正規順で保存。旧形式を支出許可に読み替えない。新予約は全残存入力分（10 + 64 × 件数 B）を事前計上し、復元時は保存形式通りの実サイズで検査。前世代の入力に結び付く取引IDの差し替え・脱落を差分復元時に拒否する。新しい支出条件は選択親別のmempool・templateとvirtual・ブロックのUTXO検証に接続。追加担保や競合する既存義務は対象から除外。通常の署名検査・成熟・DNS・escrow・支出済み判定は維持する。
- edge87/pin と results はノードまで39クレートのmetadata検査で終了0、meta-tests/check.log はcore試験構成で0。edge87/result2は抽出77件成功。新規試験は署名欄のダミーを使い取引IDの照合、内容・入力・sigopの変更、ソート位置が変わる世代追加、旧版・競合・変更前の復元を検査する。実際の支出署名、受理、台帳reorgを実証したものではない。
- 未完。Holderのfunded_fee_rowsは契約が新しい場合に停止する。旧署名経路を開けず、予約の発行と新世代の役務条件・取引IDに限定した署名前後の照合、支払済み予約の退役・実台帳の復元を接続する必要がある。現方式の対象は予約時点で内容の判明した取引に限る。公開網は操作していない。

### edge88　現世代のROLE費用認可と保存負荷（e29fa8f2c7）
- 通常Holderの釣銭によるstorage massをTB1EBK01で保持。全件ゼロは従来表現のみ。選択入力から再計算し異なる予約を拒否。署名前の空witness照合と署名後の使用照合を分離。
- 明示したduty-keyの費用のみ、現世代のROLE予約、支払方針、未使用UTXO、鍵登録プレビュー、選択状態と時計を再確認。別世代、収入、旧原資、GC2への転用を許可しない。実署名は通常のjournal経由。
- edge88/result 抽出77件成功（旧依存再利用、全体Cargo試験ではない）。edge88/pin、edge88/results でkaspad_libまで39クレートのmetadata型検査成功。実行ファイル未作成。
- 未達は予約の生成・送信、実台帳への反映、後続役務と期限切れ時の再試行、再編・再起動、隔離8台での6交代とBFT停止中の有償実推論から同一Claimの4台Final。旧版run12は代用しない。公開操作なし。

### edge89–90　Holderの予約生成と費用委任（8a2b3baf24、144625c91a、3a84d6f9bc）
- 通常のfunded_fee_rowsで未記録の現世代を検出し、承認されたedge-booking-{計画ID}.packetから実選択親、実効日程、ROLEと任意の有償組、個別UTXOと釣銭を復元。署名前に他の資産拘束、保管受付、Mempool、総費用、各上限を確認。選択親への同意を保存し署名照合後、通常送出する費用取引と役務費用のグループを同一journalに保存する。TB1FEE02はローカル専用。単一支払者、予約取引を含む最大32入力。従来の分割ROLE委任とは独立。親変更・署名欠落では同じactionで再署名しない。
- edge89/results、edge90/results は各39クレートのrustc metadata型検査成功。最終Rustは144625c91a38aeac2799348086fbbd5a010fce13。edge89/interoperability は既存依存で再構成した抽出試験81件成功。うち1件は外部ハーネスのPython→Rust照合であり、同じ試験の再実行は合算していない。scripts/ops/test_testnet12_tb1_edge_booking.py は2件成功。実署名の原本照合は一時試験鍵、費用計画の照合は模擬データ。Cargo全体回帰、実バイナリ、実送出の証跡ではない。
- edge87/88/89の各39件の旧rmetaのみ、本体終了・lsof・ハッシュ保全後に削除。空き15,729,364,992→16,404,930,560 B。edge90/metaと全試験ログを保持。
- 次は分割ROLEとは別の認証済み予約原資を隔離セットアップで割当て、通常の資料生成を接続する。既知の具体的な入力と生成済みpacketに限定しており、将来の未生成義務・有償側の支出、別親での再試行、期限切れ・世代交代・復元は未実証。edge_review::observeから通常VSSと後続処理への接続も残る。6交代・有償Final未達。実会期は未消費、公開操作なし。

### edge91–94　選択枝に基づく資料交換・Ready・費用送出
- 今回の完了判定は固定版の隔離8台での初回復旧・無人6交代、BFT停止下の有償Job・実推論・Claim・G14完全再実行と同一Finalの4台以上での一致、資産保護・復元・DB互換性、公開規則案と適用条件の記録。公開網の進行、配備、受賞待ちは含めない。
- 794726a917、e802f5e932、db37aa8fe4。選択親の予約、現役鍵と日程を照合し、用途・ラウンド別の保管領域で通常Holderの資料交換、訂正、Readyの作成を接続。edge91/results と edge92/results で各39クレートのメタデータ型検査成功。edge92/extract の抽出試験83件成功。ローカルソケットの4席で12件の送信と48件の相互照合を確認。実ノード間試験は未実施。
- 70bd2021353439de206f894581048c7445123490。費用委任経路へ接続。選択状態、役務、署名済み原本、予約と訂正一式、Ready保管資料を送出前に再確認。edge93/results で39クレート成功。ffea585d7cede3f4baeb8a7b0ff1446798d3d47d は用途別の保管障害を切り分け、共通の認証・選択状態の失敗は引き続き全体を拒否。edge94/results は直前の上流27件を再利用しremote以降12件の型検査成功。edge94/exchange.log は既存依存とソース抽出による10件成功。Cargo全体、実際の費用送出・受理の実証は含まない。
- 使用終了したedge90–92のrmetaだけを参照確認・SHA256記録後に整理。空き15,699,537,920 Bから16,374,943,744 B。今回の有償隔離枠は未使用、公開操作なし。
- 次は新日程でのfreeze、投票、releaseと後継受理、事前費用資料の準備を通常経路に接続する。選択先端の進行中に再試行が間に合うか、原期限内の継続、巻戻しと再起動を実走で確認する。旧版のROLE実績を新版の合格に数えない。

### edge95–96　選択枝でのROLE確定と後継経路
- 43646f7173。新日程対象の後継世代で、候補親から引継ぎの実受理子まで上限付きで逆行し、予約、台帳root、5つの実ヘッダーとReadyを再検証。ROLE確定の費用候補、テンプレート、TB1CRF01受理、台帳書込みを接続。旧契約のBlue完全一致は保持。edge95/extract は84件、edge95/resultsは39クレートのrustcメタデータ型検査に成功。
- 7eb7ac7f55db2d90c77c2221ff1b23582fe90c35。ROLEの署名・解放の二重使用防止記録を割当て単位で共用し、秘密資料を実受理子に拘束したラウンド単位で再読込。資格ダイジェストは実VSSラウンドを含む。TB1CRA01側では確定した親、Ready、資格、解放の署名、原期限と受理権限を照合。HolderのROLE投票・中継・費用支払・後継開始経路を接続。edge96/exchange.log は記録欠落と再起動を含む11件、edge96/extract は84件、edge96/results は39クレート成功。いずれも抽出試験とメタデータ検査。Cargo全体・資産移動・無人世代交代の成功を示すものではない。
- 残件。新契約のEXEC・PANEL共同Readyはobserved_jointで資格を観測する段階。旧経路のcommon_joint_ready_for_header、receipt::check_paid、QualifiedExecPanel::from_common_ready、台帳のCommonJointReady、費用と解放処理にはBlue完全一致または旧ラウンド前提がある。新しい受理子と予約を再現した同一の資格をテンプレートと実検証で使い、旧契約の受付と復元を分離する。今回のROLE支払は常駐の独立原資が対象。実会期の設定・費用資料と残存する名前指定原資の整合、再起動・再編後の照合、8台無人6交代と有償G14 Finalは未確認。新しい隔離会期は未開始。公開操作なし。

### 隔離統合候補の共同Readyと役務中継
- 24592c7297。TB1JRD03の署名対象に実受理子、両用途の観測結果、予約を拘束。候補親からの再検査、テンプレート、台帳受理、PREPARED照合、復元時の資格ドメイン分離を接続。edge97/results は39クレートのメタデータ型検査、edge97/extract は抽出回帰88件成功。
- 51216989df。新日程で保存済みの共同Readyを再検証できた場合、ROLEに続いてEXECとPANELの解放中継・費用候補を処理。edge98/results は39クレート、edge98/extract は抽出回帰88件成功。各版で同一の回帰範囲。Holder全体の実行検査は含まない。
- 次の作業は successor_exchange.rs の元割当ての解放署名に残る edge_review::legacy 限定と scheduled_mining_close のBlue完全一致を調査し、実受理子・選択枝・原期限・予約との照合を接続すること。ローカルのrelease-requestのみから新契約の解放を認めない。実台帳の予約・再編・再起動、Cargo対象回帰、8台無人6交代、BFT停止時の有償推論・G14・同一Claimの4台Finalは未実証。公開用条件は未採択。公開操作なし。

### 有償EXEC・PANELの選択辺と元役務の解放
- e8525e37b8。Holderは保存された新契約の共同Readyについて、選択枝を64ブロック単位で逆行しPANEL→EXEC→PREPAREDの実受理記録を照合。元割当ての席・鍵と原資を再検査し、ローカルのrelease-request経由で新契約を代替しない。edge99/scan.log は探索関数の抽出回帰4件、edge99/results はedge98の依存を再利用したkaspad_lib型検査。選択台帳での無人署名は未実証。
- 52e78913ce。EXECの候補親から、実受理子、予約、両Ready、最初の適格辺、原期限を再検査。旧契約は予定Blue完全一致を保持。edge100/extract は89件、edge100/results は39クレートのrustcメタデータ検査成功。
- 90557466ae。PANELのテンプレートと受理で同じ親の履歴から先行EXECの受理・証明書と両Readyを照合。自分のEXECのみ本人の占有として再生。edge101/extract は90件（前版と重複）、edge101/results は39クレート成功。抽出試験で両用途のBlue飛越し、期限、誤った予約・競合・別EXECを検査。台帳書込やCargo全体の成功を示さない。
- 次に事前審査、CLIとRPCを接続。panel_policy::common_panel_window、paid_submission/panel_archive/follow.rs、paid_registration.rs、producer_exec.rs、follow_on.rs、selected_replay.rs、palw_heartbeat_miner/exec_close_wait.rsに予定Blueの一致または超過で終了する判定が残る。判定を緩めず同じ選択親で再計算。署名前と送信前の照合、途中再開、既存署名の照合、期限切れと費用競合、旧契約の互換を検査する。新規会期、8台無人6交代、BFT停止の有償G14・4台Final、DB再起動・再編・IBDは未実証。公開操作なし。

### 共同Ready後の候補審査と署名前の再照合
- 16e6ea6655。PANELの親台帳と実候補の時計で準備中と初回適格辺を分けた。資料収集、保存済み取引、手数料、署名、送信前のテンプレート照合を接続。隔離用Heartbeatの待機判定も更新。edge102/results は44対象、edge102/extract は92件。
- 72f73343b1。tb1-selected-exec-clock を既存のスケジュールRPCに追加。新契約のEXECについて、ノードがtip直下の受理履歴と両用途の予約を検査。CLIでtip、1辺前のコミット済み台帳、共同Ready、資格、Blue・DAAを照合。単独・共同作成、役務支払指示、署名済み再送に接続。edge103/results はRPCサービス・ノード・CLIを含む44対象のrustcメタデータ型検査に成功。変更したRPCサービスもedge20-treeから読取。edge103/clean.log に使用終了した7版のメタデータ整理を記録。ログ、SHA256と現行のキャッシュは保全。実空き約13.40→14.87 GiB。
- ffd8892cf7。EXEC候補の差し替え、期限とBlue下限の抽出試験を追加。edge104/extract は94件成功（既存92件を含む）。edge104/results はedge103の依存を再利用し、変更対象のmisaka_cliとmisakaの型検査成功。いずれも全体のCargo試験、実RPC、実署名、実台帳の証跡ではない。
- 次の阻害点はOriginal。qf1_original_carrier::check_certified_slot_open、bmr1/qf1の復元判定、paid_hex64.rs、paid_submission.rsのwindow_closedとIntakeEnd、final_horizonの固定Blue算定を確認する。anchor/submission.rsのcheck_follow_on_candidateは本体からの呼び出し未確認。選択親・実受理子に基づくOriginal、G14、Finalの予約と原期限を、署名前、合意、復元で整合させる。旧契約や別の監査用プロファイルに適用しない。隔離運転は未開始。公開操作なし。

### 選択辺の有償Original受付と送信前照合

- 6d2457bc70。実親からCHOと受理子まで履歴を逆行し、同一枝のEXEC証明書と直後の子を特定。保存済み予約、共同Ready、登録原期限、PostFinal、既受理スロットを照合。選択辺契約で履歴を照合できない場合に旧Blue判定を代用しない。メタデータ型検査 edge105/results。
- 980f2d90dd。tb1-original-clock を推論前と署名済みパケット再審査に接続。RPCは事前検査専用。合意受理は親台帳から独立再計算。edge106/intake.log は期限判定抽出3件、edge106/results はメタデータ型検査。
- 62950f04c6。候補選別でも同じ履歴を参照。tip本体の観測は再送保留だけに使用。edge107/pin・results は44対象のrustcメタデータ型検査成功、cursor.log は選択履歴7件。抽出器がExecEdge以降の新関数を巻き込んだ初回失敗を initial-extract.log に保存。抽出範囲を構造体までに直し、edge107/extract で既存94件成功。実RPC、Cargo統合、実署名・DB書込、再起動・再編・IBD、8台実走の代替ではない。
- 残件。G14とFinalの予約時刻検査はanchor/submission.rsに定義されるが本番呼び出し未確認。実Original、PANEL証明書、G14の受理子を各段階で再構成し、通常worker、テンプレート選別、合意受理で同じ期限と既存義務を検査する。費用UTXOと他用途占有、世代更新後の旧予約参照、再送、follow_planを設定した隔離実走を要確認。今回新規会期・公開操作なし。

### G14承認・Finalの選択辺照合（公開未発効）

- d6798fd085、87acee924e。通常の選択辺PostFinalに対して実親からCHOまで一度逆行し、EXEC証明書・Original・PANEL証明書・Finalの場合はG14承認の各収録点と直後の選択子を照合。親・予約・順序・元の抽選とhard end・Final期限を候補選別と受理で再計算。世代交代後はOriginalの親の予約を再読し、現在の台帳に同じROLE・有償の両バッチ、全費用入力が残ることを要求。edge108 は型推論エラー、edge109/results は明示型で44対象成功。
- 184a5ed55fcd2dfa27020fefc5e5492c223d2db9。tb1-follow-clock を追加し、G14の完全再実行後・承認署名前、Finalの資金署名前、保存グループの再送審査で、親、元のClaim・スロット・PANEL・承認・候補BlueとDAAを照合。各送信直前にも選択先端・時計を再確認。RPC結果を合意証拠にせず、不一致申立・Court・受賞には承認枠を適用しない。
- edge110/pin、results はrustcメタデータ型検査44対象成功。edge110/extract は既存抽出95件、edge110/cursor.log は子の欠落・別枝・同一DAA・Blue飛越・G14排他的終端・Final等号など20件成功。両抽出は重複あり。Cargo全体、実RPC往復、実際の選択枝における新規受付・繰越・再送の合格を意味しない。
- 次は隔離設定。scripts/ops/testnet12_tb1_isolated_rules.py --edge と testnet12_tb1_edge_booking.py の draft を同じ実契約から生成し、起動・再開経路と照合する。palw_candidate_v3.rs の extras.tb1_booking → palw_state_v2/ordered_prefix.rs の booking.apply → edge_booking.rs の台帳行は静的に確認。実台帳差分、費用・容量競合、実RPCと署名原本、DB互換・再編・IBD、隔離8台6交代とBFT停止時有償4台Finalは未実証。Mac実空き約13.45 GiB、下限12 GiB。新規会期なし、公開操作なし。

### 2026-12-23 JST 隔離候補のビルドと署名前の照合

- d6eb328e6d20510e4b13eed1c291ce87f8498d8f で隔離用の世代規則を見積もり、起動・Holder・再開の照合まで接続した。edge111/node.log の単体型検査と同 full.log の Python 82 件が合格。古い型検査中間物の整理は edge111/reclaim.log に記録。
- 作業ツリーの隣の build-edge111/build.json に固定条件、resources.jsonl に容量監視、build.log に実行記録。既存キャッシュを再利用し dev ビルドは 17分03秒、終了コード0。両バイナリの埋め込みコミット一致。misaka-rfc12-private-node SHA256 848d88d856aa353b43c0111f4966662d9910e01d143427eaf4a5cd70be7fc6bf、misaka SHA256 0ab56eecfa846ee3c304da1b9d412e8e5d52b0af71a24804f494990e657ecc48。
- run12 の genesis と経済設定を読み取り、署名なしで検査。PANEL の開始を20とした試算は共同ReadyからEXECまでの余裕が足りず NoObservationRoom。開始4で先へ進み、模擬試験では見逃した Python の max_edges の符号化順序違いを検出。Rust の service_bytes に合わせて Python のみ修正し、実行物の3用途の出力を固定検査に追加。build-edge111/check.log の新旧記述子照合と regression.log の83件が合格。Rustバイナリは同一。
- preview.py の後続負荷は診断専用で署名・実走不可。実際の搬送量、費用とUTXO、台帳予約、復元、8台6交代、BFT停止での有償推論から4台Final、公開条件の整理は未完。公開操作なし。

### 隔離後継鍵の再開条件（edge112）

- Holder の next_intent は実予約がある世代でも legacy 判定で常に停止していた。運転員と別保管の所有者が通る入口で、元契約と選択ブロック基準の世代を role_lock::applies で識別する。後者は既存の隔離 v4 委任だけに限定。世代決定と投影の不一致、予約欠落、枝変更、旧予約の代用を拒否する。
- 予約台帳を開き直し、親の権限、ROLE の凍結と選出、当該枝の祖先関係、適格 Ready を再検査する。旧期限、所有者・運転員署名、担保、費用審査を維持。発効規則や公開条件の変更なし。
- edge112/type.log で隔離機能付き kaspad_lib の rustc メタデータ検査成功。edge112/test.log で実モジュール抽出5件成功。実台帳の成功例、無人交代の実証は未完。build-edge111 は修正前のため次の一括ビルドで更新する。
- 分割ROLE委任は common-fees の単独行を要求する。世代ごとの予約費用は別の認可済み支払元・未使用入力と正規の搬送本文を用意する必要がある。既存委任への追記は禁止。

### 2026-12-23 JST 隔離候補の物理容量と実履歴の照合（edge113）

- RFC-0006 §9.2、RFC-0014。隔離用の世代規則の見積もりに、実予約と共通の Book と service_slots を使用。専用配分を先に照合し、共用上限から通常枠を控除して3用途とOriginal・G14・Finalの全変位を検査。各スロットの開始位置は変位ごとに最大1辺ずつ動くため、固定役務との競合は和集合で検出する。異なる変位を同時発生として加算しない。未使用の最大容量は実台帳の空き保証ではない。
- 選択辺契約の有償処理で、実際の親の予約・Courtに照らして当該段階の必要量が入らなければ、当該候補を許可しない。原期限・最終辺は動かさない。実取引群の費用・Mass・背景負荷は別に必要。旧契約への適用なし。
- edge113/type2.log でconsensus-coreと隔離previewのrustcメタデータ検査成功。edge113/observed.log で抽出89件成功（履歴再生1件を含む）。edge113/python.log で7対象91件成功。新しいshared_supply.rs内の台帳試験はCargo未実行。build-edge111は旧版のため試算と記述子の往復にのみ利用。
- edge113/trace.py で run12 のG2〜G7の5区間を選択親子ごと再確認。edge113/observed.rs と compare.py で初回受理子を0として16変位を比較。実際の旧記録の変位はすべて0。初案（edge113/narrow）は23/80。新規隔離用試算は後継のEXEC [148,155)、PANEL [167,175)、ROLE [284,316)、開始辺134・28・391、各段階56/22/20/20、凍結範囲286〜292・324〜330・558〜564。3用途の時間条件80/80。旧運転ログのcarriedを占有とした感度確認も80/80（edge113/compare.log）。有償実走・新規予約・選出・Finalの実績ではない。新しい負荷分布や他の進行比率は未測定。既存契約の変更なし。edge113/trial-spec.jsonの後続負荷は上限ストレス用で署名禁止。
- 現状、分割ROLEの単独委任に予約専用の費用行を追加できない。別の払出元でも、edge_booking::prepare は割当と確定本文を含む費用計画を要し、VSSの公開本文は選択された段階のcut確定後にしか生成できない。ダミー本文、既存計画の差替え、UTXOの二重予約は不可。実際の支払時点と世代拘束を照合してから新規会期に進む。

### 隔離候補のVSS費用照合（edge114）

- 基準315bb24136。選択辺のHolderが既存の署名記録を再読した後、Consistentの費用準備前に親の段階、用途別round、実cut、dealer、送信席、正規ファイル名、本文全体と当該世代の公開鍵による署名を照合し、選択ビューを再確認する。旧Blue経路と台帳の支出権は変更しない。
- edge114/test.log で実モジュール抽出試験1件成功（別cut、鍵、席、添字、本文、署名、長さの変更を拒否）。edge114/type.log でキャッシュ依存を用いたkaspad_libメタデータ検査成功。統合版のCargo回帰・実走ではない。
- 既存のTB1EBL03は予約時の正確な取引IDを要求する。今回の支払時照合でこの要件は代替できない。予約と公開本文の確定順序の解消、実台帳での予約受理・復元は未確認。隔離8台6交代・有償Finalの証跡は未取得。公開操作なし。

### edge115 選択辺VSSの予約前検査

- 961a5ec528を基準に、公開本文が予約後に決まるConsistent（第2段階、0始まり）専用の事前検査を追加。費用UTXO、支払元と釣銭、保存量、実受理起点の用途別round、dealerと署名席を先に固定する。実cutの確定後に照合する関数は共通VSS署名、本文全体、送金条件、現在の取引IDを要求する。通常の支出署名、原期限、選択枝での有効性の検査も別途必須。
- Projection::consistency_reservation_challenge は隔離条件、規則、選択親とroot、既存の債務・ロック、入力世代、ROLEと有償の順序・所有者、重複、合計費用、入力と釣銭からのstorage mass、格納上限を確認する。費用合意は専用署名文脈。既存の確定本文の支払承認とは相互に代用不可。試験鍵以外では署名していない。
- edge115/type2.log でconsensus-coreと隔離previewのrustcメタデータ検査成功。edge115/connected.log の5件は実費用モジュール・署名検査を抽出した試験。Projection全体、UTXO選択から台帳までの通し、Cargo回帰を含まない。
- 制約：新検査は事前計算のみ。TB1EBL03は従来どおり個別取引ID限定。別版の永続行と搬送、親からの復元・再検証、Holderの承認・支出と費用ジャーナル、実価格、隔離8台の確認が必要。新予約の受理や支出を有効にしていない。公開変更なし。

### edge116 隔離用のConsistent予約行・支払判定（363027d8f2から）

- 新規の隔離用TB1EBK01でフラグ4を定義。ROLE専用と有償同時予約を区別し、固定長99バイトの役務・費用条件を入力順に送る。未来の本文やcutは送らない。従来の個別取引方式と混在不可。既存の公開条件・発効設定に変更なし。
- 支払元の承認対象をTB1EBL04の実格納行全体に固定。親のUTXO、既存義務、容量、実格納長、全額、世代、合意上の前任を再照合してCheckedBooking経由で従来の単一行更新へ渡す。旧TB1EBL03のID検査を維持。世代交代で前世代の入力が並べ替わっても条件を変更できず、同一履歴で方式切替不可。以前のedge115事前検査digestは署名に使用しない。
- メモリプール、テンプレート、ブロックの共通費用判定で、親の履歴から現世代と第2段階の実cutを復元し、当該入力、費用条件、選択された署名鍵とVSS署名を照合する。元の入力署名検証、競合排除を維持。期限切れ・枝変更で旧条件を再利用しない。対象外入力はロックを維持する。
- edge116/observed.log 抽出94件成功。新旧形式往復、不正な混在・幅、入力順、前世代保持、別cut、対象外入力、競合除外を含む。edge116/type2.log のcore・preview、edge116/graph.log の依存9クレート（kaspa_consensus含む）はrustcメタデータ検査成功。Cargo全回帰、稼働ノードの書き込み・再起動・再編・同期の実証ではない。
- 残件はHolderの新形式組立・正式な費用見積もりと既存の自動支払上限への接続、費用journalの予約から実支払いへの接続、現世代の認可資材、実走。支出判定は有効期間内の親の履歴を再読するため、負荷も確認する。新規ビルド、隔離会期・公開操作は未実施。

### edge117 事前見積もりと実cutの支払い
- b71f2c6e1e 上の差分 SHA256 287b8a3b8efe0738c7e7679f96fb15b33de41d3d236d95403673f0c5204f9fce。TB1CFQ01で用途・dealer・送信席を固定し、署名済み本文と同じ長さで見積もる。実支払いには予約済みの入力と実際の署名済み本文を要求し、親の許可・価格・journalを照合する。
- edge117/graph.log は依存38クレートのrustcメタデータ検査成功。pricing.log は定数を補った抽出5件、observed.log はPython生成設定のRust読戻しを含む抽出95件、python.log は92件成功。Cargo全体と実台帳での実証は未完了。
- 次はHolderから専用支払元への転送と通常支払いとの排他、世代ごとの認可準備、統合回帰と隔離実走。公開操作なし。

### edge117 同一Holderでの署名済みConsistent引渡し
- 選択された役務席は同じHolderのoutbox原本から支払前後に署名グループ、実cut、round、送信席を再確認する。予約済みdescriptorの当該世代とownerを解決し、通常払いと専用払いで同じ本文を取り合わないよう照合。別席の署名をローカル生成しない。
- edge117/observed2.log は名称と席・段階の不一致を含む抽出96件成功。owner照合追加後のedge117/graph3.log はkaspad_libメタデータ検査成功。実ノードの署名・送信・台帳反映の証跡ではない。
- 次の課題は隔離split ROLEの既存署名済み計画を変更せず、別費用元と排他し、自動で当該世代に限って予約すること。単一候補のCargo回帰、8台6交代・有償G14 Finalの実証は未完了。公開操作なし。

### edge117 隔離v4の独立した予約支払元
- 6756f85e6d に追加。選択ブロック基準の隔離規則・split ROLE v4限定。未予約時はexchangeがstandbyのため、台帳の登録鍵・channels・世代・原期限・役務から席を解決する。独立した edge-sponsor-{assignment} の承認済み計画・費用鍵・入力を使い、既存の予約グループ、入力ロック、署名journalを通し、親と候補を再照合する。既存ROLE計画の延長はしない。予約後のConsistentは現席の署名済みoutboxと突合し、専用入力の支払待ちや支払済み時に通常払いへ戻さない。
- 別支払元は単一席の用途・順序・所有者・専用入力に限り、役務原資・予約・changeとの重複を拒否。既存の発効・合意判定、送信回数制限を維持。Python stage_sponsor は事前準備済みの鍵を読み出さず公開文書を照合・配置する。鍵との一致をRustで再確認する。
- edge117/graph-1797983069.log のkaspad_lib rustcメタデータ検査成功。edge117/observed3.log 抽出97件（専用席と順序など含む。実際の署名送信経路を除く）。python2.log 93件、配置試験追加後 stage.log 対象6件（重複あり、配置試験のCLI検査は模擬）。別支払元の鍵生成や署名、実送信・台帳受理の証跡ではない。
- 残件は実受理ごとの現在世代・原資・slot取得、セッション上限内の専用支払元の準備・自動承認と配置呼出し、通常CLIと実台帳での受理検査、再起動・再編・IBD、8台6交代・有償実証。公開操作なし。

### edge118 実受理起点の費用枠と4台の事前照合
- 01e1b46fd9 からの変更。承認対象のdescriptorに accepted_handover_v1 を明記したConsistent専用予約に限り、selected_prefix で認証したCHOの基準位置から両端をchecked_addで導出。ROLE・有償枠を同じ読取世代で一度だけ絶対値化し、既存の容量検査・承認・送信本文に渡す。旧指定は絶対値。受信・再生側に相対値や現在時刻の解釈を追加しない。
- prepare_generation は隔離manifestに対応する異なる4台で、選択枝・virtual parents・import世代と各支払元のacceptance、索引、ロック、mempoolの一致を確認。前世代の後継証明と現世代の割当・権限、期限、署名対象の順序を照合して既存CLIで未署名要求を準備し、同じ状態を再確認する。これは初回復旧後のCHO用であり初回復旧の代替ではない。
- edge118/check.log の39クレートrustcメタデータ型検査と追加変更後のholder.log成功。edge118/final.log は抽出98件（既存の抽出用fees/consentを再利用、Python→Rust相対値・従来形式・桁あふれ含む）。edge118/python.log は107件、4台の照合は模擬RPC。Cargo統合・実ノード・実署名の合格ではない。
- 残件は専用支払元の独立原資と会期予算、実負荷の義務枠を確定し、証明・世代取得からprepare_generation、CLIの一回限りの承認、stage_sponsorを無人運転に接続すること。既存edge113診断値を署名条件にしない。隔離8台実証、復元・再編・IBD、公開条件整理は未完。公開操作なし。

### edge119 隔離8台での予約、ROLE確定機会、共同Readyの照合
- 6f65b3e994 からの変更。隔離規則発効時の読取専用 tb1-edge-status / tb1-edge-joint を追加。選択tipと割当、取込世代・producerの安定、現在の予約を検査する。署名や送信を許可しない。ROLEの次の機会は本体の next_role_clock で確認し、有償側の失敗は paidFailed と区別する。
- 試験側でTB1EBK01の費用原資を他の8台の保留取引とも突合。選択子での受理後にCHOと受理子、割当、予約を照合。TB1JRD03は親での両目的の候補commitmentと受理後の本文、round、cut、anchor、定足数を照合する。旧TB1JRD02は従来の観測を維持する。
- edge119/check-1797984366.log はRPC、wRPC、gRPC、kaspad_libのrustc metadata検査成功。edge119/python.log は trial_edge / trial_fleet / trial_rounds / trial_pass / trial_handover / trial_progress / trial_empty / edge_booking 計136件成功（新規5件は模擬）。Cargo結合・実ノード実証ではない。
- 未完。独立支払元と会期会計、予約の承認準備から実際の提出、選択日程に対応する全経路の証跡監査、隔離再ビルドと実走が必要。現状の試験ドライバは単独の予約・共同Readyを対象とし混在バッチは保留。公開側の待機・配備を含めない。6交代、BFT停止下の実推論から同一Claimの4台Final、復元・再編・DB互換、移行条件と固定候補が全て揃うまでGoalは未達。

### edge120 隔離の待機席釣銭から6世代の予約費を分離
- c724e4e316 からの変更。新しい隔離会期専用の tb1-isolated-split --edge-binding-change を追加。通常の自己分割は従来通り。4〜7番の元出力と所有者、TB1KEY02署名、652,062 sompiの支払後の自己釣銭のみ。署名前に排他的な記録と鍵保存を行う。送金先の引数なし。旧会期の128本、担保、treasury、Job用49本、専用見積5,554,025 sompiを転用しない。
- 当初の2世代×13本を同時に確保する案は標準質量480,000に対し1,747,464で棄却。既存の隔離有償日程（edge23-paid/parent/horizon.pyのG5・G6）に合わせた試験配置。待機席4がG2・4、5がG3・7（各5本）、6がG5、7がG6（各13本）。世代ごとに予約1本、ROLEのConsistent 4本、有償時のみEXECとPANEL各4本。計46本各155,000,000 sompi。分割手数料は各1,000,000のまま。全8席の通常役務は各16本。今回の新規計画は通常各490回（6交代の試算468回）、追加分込みでも各535回、各回1,000,000の従来上限内。実際の有償日程・占有量・総pending枠が合うかは要実測。
- 4台の受理読取、署名済み取引のID・ハッシュ、支払先と全出力額を突合し、通常の許可原資には先頭16本だけを含める。session_inventory、mandate、prepare_successor で世代別に独立した期限・原資・手数料枠を検査。publish は同一会期ロック下で利用し、再照合後に非表示の配置先から上書き禁止のrenameで公開する。再開時の別鍵生成・再署名・上書きなし。
- edge120/type.log はedge118メタデータを使った分割exampleの型検査。edge120/test.log は再利用rlibでrustc --testの2件成功、実署名を含む合成入力の質量378,860と463,334。edge120/python.log は対象12モジュールの208件成功（4台照合・CLI・配置は模擬を含む）。旧run12の待機4席の実記録でID・hashと署名欄の形式確認のみ。新候補Cargo結合や実台帳での成立は未確認。
- 残件は新規会期driverで上記オプション、edgeSponsorKeys、490回の事前設定を固定し、全出力の実受理と照合、既存の49本の原資監査との接続、実負荷slot・費用上限の再検査、世代ごとの一回限りのCLI署名と配置呼出し、全体連続監査。その後統合ビルド、隔離8台6交代、BFT停止下の実推論・4台同一Final、復元と移行条件。旧実行用ファイル・既存DBは変更なし、公開操作なし。

### edge121 隔離会期の後継受理と費用署名の接続

- 0ecf99d5b9からの変更。RoundCaptureにSuccessorSessionを明示設定した会期で、前任の認証済み記録と後継開始の直接の受理子を確認し、世代別の費用許可を作る。座席0は隔離用の費用搬送担当。役務選出・定足数は変更しない。署名前後に4台ずつ両群の選択状態と未使用原資を再照合。署名要求と意図を永続化し、応答不明時の再署名を禁止。配置後は予約の親、担当席、支払者、入力順、取引ID、署名済みハッシュを照合。予約待ちに空ブロックを進めない。
- edge121/python.log は対象13モジュール215件成功。後半4台の原資変化、応答中断、署名済み原本の差替え等の模擬試験を含む。edge121/cli.log は既存build-edge111/bin/misaka（SHA256 0ab56eecfa846ee3c304da1b9d412e8e5d52b0af71a24804f494990e657ecc48）と旧会期の読取資料による5件・13件の合成例。common-fees検査とoperation-policy準備まで、署名なし。実台帳での成立は未確認。
- 次は新規会期起動時に待機4席の分割・全出力受理・費用監査と実負荷からのedge-duties.json固定を行い、SuccessorSessionを生成して連続監査まで接続。統合ビルド、8台6交代、BFT停止時の実推論と4台同一Final、再編・再起動・DB互換、公開規則の採択候補整理が残る。公開操作なし。

### edge122 待機4席のKEY釣銭分割と全174出力の照合

- 15d007efd7からの変更。新規会期のProgressロックと既存heartbeat workerを保持する起動側から testnet12_tb1_edge_standby.fund_standby を呼ぶ。計画・分割helperのSHA256、8席の署名済み委任、4台の選択状態、初回KEYの収録・原資・拘束を確認。分割意図を署名前に保存し、--edge-binding-change の出力を送信前と受理後で共通検査。送信意図を先に記録し、応答不明時に新規署名・再送をしない。
- 検査対象は常駐128本と世代別46本。getPalwAcceptanceReadsの上限64本に合わせ64/64/46本で同一選択点・4台一致、残高・支払先・重複・未使用を検査してからfunded-plan.jsonを固定。Job用49本は別途照合が必要。
- edge122/python.log 対象14モジュール219件合格。4台RPCは模擬。edge122/legacy.log はrun12保全記録の読取のみ。9受理記録、原資8件、先行64本、待機4席のKEY原本を照合。新しい46本の実受理や実署名の証跡ではない。
- 残件は起動側で490回・helperとplanの固定、fund_standbyとその後の常駐費用許可・継続委任の呼出し、Job原資との分離と全費用監査、実負荷の予約表とSuccessorSessionの接続。最新統合ビルド・実走・公開操作は未実施。

### edge123 常駐8席の費用許可と有償Job用原資の分離

- 29de88c626からの変更。testnet12_tb1_edge_opening.open_after_keys はProgressを保持する呼出元から初回KEY後の分割、8席の費用許可、継続委任、CLI再検査まで進める。費用許可・継続委任を別々に永続化し、署名途中の再発行は禁止。各承認の前後で署名済み委任、停止要求、174出力、初回復旧の釣銭を再検査。490回の計画を起動時から固定する必要あり。
- paid-next/treasury/change_chain.py と paid-next/paid-funding/funding.py の検査経路を現行ツリーの edge_treasury、edge_paid_inputs に移植。旧128本限定から常駐128本＋世代用46本に変更。旧コミット固定・Blue 308/DAA 154の代わりに当該会期の実行物とmanifest、最後の分割受理点の選択枝残存を照合。prepare_paid は原本と再照合した上で49本の未署名計画を保存する。送信機能は含まない。
- edge123/python.log は16モジュール240件成功。模擬署名・選択枝・49本の模擬受理、再送禁止、世代用出力差替え、選択枝離脱を含む。edge123/project.log はrun12の実復旧・KEY記録と新しい分割の合成例で174本の分離を確認。edge123/native.log では模擬規則と旧委任の混在が拒否された。edge123/archived.log は旧会期だけを使用。build-edge111/bin/misaka（SHA256 0ab56eecfa846ee3c304da1b9d412e8e5d52b0af71a24804f494990e657ecc48）で8席の既存署名24件のinspectと490回を指定した未署名要求16件のprepareが成功。新規の署名・送信はなし。
- 残件は新規会期の実起動側から上記入口を呼出すこと、世代用支出を含めた連続監査、実負荷の予約表、実際の有償支払・受理の接続、統合ビルドと8台6交代・BFT停止下の同一Claim Final実証、復元互換と移行条件。公開操作なし。

### edge124 世代別費用の一括予約と実支払の照合

- e6be1dd135 からの変更。SuccessorSession が世代別の許可原本・担当ノードの取込世代・選択点を SponsorAudit に渡す。Rustの TB1FEE02 の5件または13件を、ポリシーID、チェックサム、原資順、用途別action、費用、原期限、取込世代で照合。hubでの許可前に署名意図と署名原本を検査し、8台で直接の子の受理が一致したものだけを支払に記録する。未消化予約と支払を分離し、世代別のお釣りの再使用を拒否。
- 当初テストで1 sompiの見積差を上限内として見逃したため、TB1EBK01内の署名対象見積を予約の各行と比較し、後続のConsistentのラウンド・担当・質量も照合。親子の追跡はBlueの連番を仮定せず、親ハッシュ・単一親・DAAと実際の受理子を確認。旧日程契約固有のReadyやfreeze条件は維持。
- edge124/legacy.log で旧run12のReady照合が失敗。退避済みのrun12/testnet12_tb1_trial_handover.pyにあった、joint収録時からのexecWindow更新検査を統合。旧ROLE専用監査に原本照合を追加。edge124/prefix.log は40577fb144c6b220c8f0b87da1e7eb0d3493245aの保存記録を1〜6交代の各区間で再生し、累計354支払、111,983,160 sompi。メモリ上での署名原本1バイト変更を拒否。edge124/python.log は17モジュール249件成功。新しい一括予約・世代別支払は模擬。旧会期はJRD02であり新規会期の実績に含めない。
- 残件は起動上位driverと実負荷slotの固定、常駐・世代別・有償の全経路を通すdriver、JRD03/選択cut対応の終了時監査、統合ビルド・8台実動・BFT停止時のFinal・互換復元検査。新規署名・公開操作なし。

### 12/23 隔離候補 2da02b39d7ead123c2763d895482339625945848

- 今回の到達点は隔離8台で6交代、BFT停止下の有償Job・実推論・Claim・G14完全再実行・同一Finalの4台以上一致と復元系検証、公開規則候補・残存リスクの整理。公開配備・発効・公開Final待ちは別工程。
- build-edge125/obsolete.json に旧診断用metadata 188件の整理を記録（14305927168→15422857216 B）。初回の最終リンク付近で容量監視停止。build-edge126/obsolete.json に置換済み旧中間ライブラリ80件の整理を記録（13720150016→15195230208 B）。現行キャッシュで同条件再開。両ディレクトリはworktreeの兄弟。
- build-edge126/build.json、split-probe.log（分割試験の依存確認）、build.log、resources.jsonl、output.json、driver.exit。Cargo dev --locked --offline、終了0。再ハッシュ済み。node bd33792517db25bd2b0a7b954054e0f6ce17e97d22de3df5cd3a196124422c2b、CLI 003d6f8fd6f5b47796564a08b6bde67dda2b20aa28672a87cc17e7992811eae2 は埋込commit一致。tb1-isolated-split eea58c57c0d6ee5305cd023ed7283b97df026c7955354658729fd69c018b4ea2 は同時生成、commit埋込なし。
- 同ビルド依存を用いた分割ツールのrustc --test 2件成功（test.log）。署名なしの既存genesis読取でnative-quote.jsonとdiagnostic-demand.jsonがedge113とバイト一致。診断値の署名禁止。8台の新版実走・再編復元・有償Final・公開用採択はこの結果に含まない。

### 12/24 隔離8台の有償取引と選択時計の接続

- 固定Rust版2da02b39d7。ビルド後のHEAD変更はPLANS.mdのみと確認。事後にHEADを指したコミット検査は旧pinとの不一致で停止した。build-edge126の事前probe.logは分割試験時に上書きされたためsplit-probe.logへ改名。同じpinのbuild-edge125/probe.log、build-edge126のビルド成功・実行物の再ハッシュと実行時commit、edge127/result.logで別途確認。edge127/unsigned-onlyは診断用の新規genesisと再読込のみ。署名・起動には使用しない。
- 旧有償運転コードが差し替えていたFleetを統合。8台のpool、選択ブロック、直後の子の受理で、設定済みの原本と実取引のID、署名hash、UTXO、種別を照合する。TB1単独時は有償・セットアップ取引を許可しない。スポンサー原資と釣銭の競合検出を維持。旧実装のPairCutsを選択世代に接続し、G5/G6ではjoint受理後のtb1-selected-exec-clock、EXEC受理後のtb1-common-panel-intakeの8台一致を使用。候補Blueが飛んでも実際の親子とDAA、原期限、native dueを照合。旧契約用の固定Blue判定と分離。
- edge127/first.logの旧fixtureでtransaction欠落を修正。edge127/full.logでPython 18スイート274件成功。署名偽装、予約原資の流用、締切・親・受理の不一致、2 Job重複の模擬試験を含む。pair.log等の途中結果とは合算しない。Rust差分なし。
- 未実証。旧drive_paidの固定Blue/535件制限と128原資専用の更新処理、旧版のpin、立上げ後の設定、後続Original/G14/Finalの実時計、資金・実台帳の照合および終端監査を現行手順に統合する。BFT停止後の実推論・6交代・4台以上での同一Finalは未確認。

### 12/24 8台起動・DB再読込と世代別の原資検査

- 固定Rust 2da02b39d7、隔離devnet-1のみ。兄弟ディレクトリ edge128/restart.py で edge127/unsigned-only を起動。loopbackの8台（archival 4台・通常4台）をすべて停止後、同じ各DBで再起動。cold/warm の sample.json・funds.json・stopped.json、restart.logを参照。両回とも8個の異なるP2P IDで接続、選択genesis、DAA 0、9アドレスの初期UTXO一覧SHA256 7ae8ff5547be3d36fd3aa28a1c4e0c12c2ed8a23710fd08ae5e42e0d4bf832bb が一致。16プロセスとも終了0。空き約17 GiB。マイナーなし。旧版DBからの移行、予約後復元、再編、TB1成立、BFT停止後の機能実証には数えない。
- edge128/check.sh、materials.py、check.log。上記診断専用genesisに隔離鍵を生成し、CLIで8席の未署名資料と6交代のprepare-duty作成。仮の初回Blue 282、DAA 141、1席あたり最大468件に対し490件上限。未署名、未送信、役務未起動。診断値およびこのDBを有償署名に使用しない。
- SuccessorSessionとRoundCaptureに役務128件＋世代別46件の残高管理を接続。許可前にhubの署名原本、予約、source pin、費用、保有者の釣銭、原資競合を照合。直後の選択子で全件の受理が確認できたバッチだけを費用に反映。開始時・交代時に8台で64/64/46件の原資と残高を比較。edge128/combined.log 19スイート279件合格。edge128/records.log は旧run12の354件、計111983160 sompiを新しいJournalで再読込。新版実走の件数に含めない。
- 残件。実会期の運転入口は旧drive_paidの手動owners更新を廃し、session.balances.ownersを参照する。G1のみの固定時刻ガードと新世代の選択時計を分離。世代別追加義務を実資料で固定し、初期設定・支払・後続処理・終端監査まで通す。今回のDRY検査に有償会期の準備5400秒枠は使用していない。

### 12/24 18時台　公開RC3の履歴照合と隔離有償運転の受理境界

- edge129/public2.logでは旧custody06固定のpeer照合で停止。edge129/public.pyとhistory.pyで固定95fd3b44bdの読取専用RPCを再計測。read-*.json、continuity-*.json。公開4台でRC3実行物、選択DAA 35099、Blue 137062、block、UTXO・PALW commitment一致。edge69/public.logの34252も全台で同じhash・Blue・DAAかつisChainBlock。過去の固定記録からpeer欄が4台で変化、index 2のMainPIDとInvocationIDも異なる。測定中は安定。過去の起動状態の連続性を合格にせず、配備前に改めて照合する。
- scripts/ops/testnet12_tb1_edge_drive.pyに連続運転ループを追加。署名済み原本と候補の照合、直後の選択子でRoundCapture確認後にのみ準備用釣銭を反映し、別支払元の予約を役務原本と分離。G7と有償受理時計の終端条件を区別。edge129/tests.logの一時パス別名をfixture側で解決。edge129/combined.logは20スイート286件成功。模擬検査であり無人実走の証跡ではない。
- RFC-0006 §9.2およびgeneration.rs Rules::valid、ordinary_edge_supply_atを再読。現行のedge契約は公開では拒否、private-integration-configの隔離専用。現HEADをLinuxでビルドしてもこの予約経路は有効にならない。試験値転用・署名なし。次は実会期の入口と当該ループの接続、実資料の固定、終端監査、隔離実証、公開規則採択と公開用コードの接続、統合検証後にLinux配布版とFence。公開Final未達。

### 12/24　隔離8台の時計再開と有償親の接続

- scripts/ops/testnet12_tb1_edge_runtime.py。既存の親会期の開始時刻・5400秒準備・全体7200秒（終了余力45秒）、起動記録、候補commit、genesis、独立した8台のRPCと役務待受、元の100倍時計上限、progress.lockの排他を照合する。G1のBlue 308/318固定を廃し、実際の世代開始からPANELの初回cutまでの80秒の資料交換時間を配分。停止・許可消失・再起動時に勝手に署名を再開しない。親終了判定より前にheartbeatの終了を検査する構成。
- edge130/clock.pyとclock.log、edge127/unsigned-only/clock-{cold,warm}/clock-result.json。Rust 2da02b39d7、同じ診断専用DB、8台を2回起動。時刻1798104789763→1798104909763→1798105029763、各更新で全8台応答。中止指示時は更新なし。全16プロセス終了0、genesis・残高一致。DAA 0のまま。採掘・署名・送信なし。診断会期を有償親で拒否する。5400秒枠は未使用。
- edge130/reg.log 290件成功。その後、16待受の照合と役務撤回検出を追加、runtime単体5件成功（PID照合は模擬）。実署名用の親の固定入力・準備処理・worker・終端監査の接続、追加義務の実負荷確定、実会期での6交代と有償Finalは未実証。旧edge23-paid/parentを現候補として実行しない。

### 12/24　世代別追加義務を実際の承認用packet形式から導出

- edge_contract.rs の service_slots と有償 follow-on で既に価格付けする枠、台帳自体のstorage_room、旧契約の保管を追加計上しない。今回の追加義務はスポンサーが当該業務で保持する承認用packet本体のバイト数（第9列）のみ。ファイルシステムの使用量、推論コスト、既存Courtの余力の実測とは異なる。選択受理子の直後の予約を条件とし、ROLEは最終辺まで、支払側は最遅Finalの観測子を含めて確保。証跡の削除許可にはしない。
- edge_opening.open_after_keys で資金分割前にedge-duties.jsonを固定し、SHA256を第4戻り値で渡す。edge_sessionで再導出。edge_float.prepare_successorは実際のowner・費用・packetを使い、署名要求を返す前にサイズと全区間を再検査。診断で使った固定幅ラベルは実契約に入れない。
- edge131/size.py、size.log、projected-duties.json。2da02b39d7の隔離用CLIが出した需要と設定、模擬の支払入力、4通りの担当席×6世代で未署名のシリアライズを検査。G2/3/4/7各5本1090 B、G5/6各13本2933 B（ROLE側2845 B、支払側88 B）、1経路46本。edge131/combined.logのPython 294件合格。公開・隔離署名なし。実台帳の空き、受理、実負荷、再編復元を合格としない。新会期の上位起動処理に両pinと親の費用認証、実worker、終端監査の接続が必要。

### 12月24日 21:28 JST Linux候補回収・旧版復帰

- 固定版 4f8172837c0345a22b5f83cb5200ef4bf6b530e6。18:48開始。seat5 kaspad (EVM) 152分08秒、node0 misaka 56分40秒。各8 vCPU、Cargo 4 jobs、Rust 1.93 locked offline release。../edge132/ の prior-1798105633506601000.json、restored0/1、after-4.log、after-all.json 参照。停止した2台は旧RC3の実行物・引数で復帰。開始前 DAA 35106 / Blue 137077、復帰同期後21:26の4台は35163 / 137194、選択ブロック・PALW・UTXO一致、照合中のプロセスと取込は安定。
- ../edge132/linux-x86_64-candidate/ の build.json と SHA256SUMS。ELF・埋込commit照合後、回収先でも2本ともSHA256一致。kaspad 7e085b5409641cb7150c1084c3e2ffc9751d464ff4fd93aeee615db02079222b、misaka 4a6392277ec624a06fffdca5355789a5a8da1802df55187ef37f13109c8b4f68。
- 公開未配備。generation.rs の Rules::valid は公開edgeを拒否し、ordinary_edge_supply_at も隔離限定。ordered EXEC回帰、親とworkerの接続、隔離6交代・有償Final、復元検査、公開G1条件の採択と公開用規則接続が残る。診断値で署名せず、初回復旧権とQF1 REVIEW_HOLDを保全。

### 12/24 21:49 JST　有償2 Jobの隔離日程・worker接続、未署名

- Linux回収版4f8172837c、隔離版2da02b39d7以降の差分は運用Python・試験資料・文書。Rust再ビルドなし。edge133/link.jsonは既存CLIと同一依存物でリンクした入力検査器。edge134/jobs.log と plan.log は新規診断genesisに対する実SmolLM2-1.7B資材とBlue、Greenの2件の入力検査。実推論・Claim発行を含まない。
- scripts/ops/testnet12_tb1_edge_worker に旧隔離workerから、原資引継ぎ、G5開始までの履歴再検査、G14・Final観測、CLIプロセス制御を移植。49件の受理報告、モデル用7件を除く40+2件の原資、ROLE 128+後継スポンサー46の除外と継続ROLE 128を区別。旧版の完全一致Blue時計と旧ID検査が新版を拒否したため、隔離ID・選択親子・実受理・8席の選択時計照会に接続。旧会期の親スクリプトは未対応のまま起動しない。
- 実economicsはnotice 3799 - notice_width 3783 = 16 DAA。旧試験案のEXEC解放148に対し最後のcloseは147、最後のFinalは163。PANEL解放167が既に遅い。新規隔離案のみEXEC [156,162)、PANEL [162,170)、ROLE [284,316)。edge133の最初の1辺案は受理遅延0の模擬経路でOriginalが入らない。edge134はOriginal [315,318) に修正しG14とFinalにも各3辺を設定。既存契約、Court原期限は維持。初期5段階で各1本の模擬経路を確認し、別の進行比率でPANEL解放を飛び越す場合はnoFreezeとして拒否。
- ../edge134/replay.py、replay.log。旧run12の5経路×16 shiftについて、既存搬送を考慮した最短配置で旧案80/80 lateFinal、新案80/80 timingOnly。余裕1 DAAが48、2 DAAが32。時間、実再実行負荷、署名、選出、支払の成功を推定しない。epoch・親が異なる過去の実績を合算しない。
- ../edge134/ の native.log、prepare.log、restart.log、cold と warm の sample.json、funds.json、stopped.json、topology.log。新版実機8台で2回起動し各8 ID、DAA 0・genesis・初期資金一致、停止16/16終了0。起動引数と新版IDの照合は通過。署名・送信なし。この診断DBや鍵を有償に流用しない。
- 未接続。node 0 の実起動はheartbeat用で --palw-produce が無く、worker_connection._check_source と worker_path.followers の要件を満たさない。nodeの起動と bind_nodes の照合を同じ設定で直す。SourceRequestsOnly（支出0）の専用未使用入力・鍵・Bond・要求ディレクトリを役務、スポンサー、49出力や既存予約と隔離して実際の選択台帳で照合する。単なるargv追記で済ませない。元の費目別上限内で親の初回委任、モデル・wallet、実worker、終了監査を一つの起点に接続する。準備5400秒の1回限りの起点は未使用。無人6交代、有償Claim、G14、Final、再編復元、公開配備・Fenceは未実証。公開署名なし。
- ../edge134/final-reg.log Python 318件成功。別途 ../edge134/fixture.log 旧会期由来の模擬worker試験122件成功。実台帳受理・実G14判定の代替にしない。

### 2026-12-24 22:03 JST — edge135 隔離有償用の専用入力と8台再起動
- 非公開の新規会期のみ。node/CLI 2da02b39d7、../edge135/candidate/output.json。隔離補助ツールのみ再リンク（../edge135/test2.log、SHA256 a2d690f8c129cf84053e0bf191636e17dd6e8f18694121c30ed51f60ee0fdbae）。元の build-edge126 と Linux 4f8172837c は不変。
- KEY4 の受理済み自己釣銭から同一の手数料内で #26 に 155000000 sompi を分離。既存128＋46の支出権と別で、49件の資金経路にも含めない。producer は registered_pubkey = bond_state.pubkey なので bond 0 所有者を使用。G14席1..3とは別。SourceRequestsOnly の回数・費用上限をすべて0に固定し、実行プロセスの引数と環境変数を照合する。
- testnet12_tb1_edge_opening.open_after_keys → source → edge_restart.observers（先行4台に4台追加、停止後8台で再起動）→ edge_runtime.supervise。受理済みの最後の分割子に固定して委員会・175出力・9アドレス索引を独立照合。旧固定Blue 308/virtual 154を実走条件にしない。
- ../edge135/reg2.log Python 327件、非公開split Rust 2件成功。../edge135/parent/ の会期・時間監視は旧外部手順から移植、../edge135/watch.log 合成31件成功。過去5系列×16位相のみ時間検査80/80、実走成功率ではない。旧会期速度で準備4651秒、G7まで6471秒の推定。監視・外部親の最終固定は未完。
- 実走前。edge16/paid-origin.json 未作成。新規の一会期のみ準備5400秒、全体7200秒、終了余力45秒。旧親のwallet/selected capture・model・実行監督を現行の174保護入力と独立した出力#26へ接続し、全ソースと会期の版照合完了後に開始する。署名・送信・公開配備・Fence・Claim・G14・Finalなし。

### 2026-12-24 22:14 JST — 隔離 2da02b39d7 の支払とモデル登録
初期175出力のうちROLE 128本を分離し、8台で選択履歴、支払49件、支払確定点とBlueを照合してから登録する。edge137/full.log 367件、隔離親の edge135/full.log 81件成功。80条件の時間試算でG5まで4651秒、G7まで6471秒。署名権の開始前で、実時間・有償Claim・G14は未実証。次に登録入力・worker資金経路と起動手順を照合する。公開条件に変更なし。

### 2026-12-24 22:16 JST — G5準備境界
隔離版の署名なし登録検査（edge137/inspect_paid_job.rs、既存2da0ライブラリ）でDAA 12〜731のkernelとSmolLM2の登録参照を照合。旧準備終了1541を生成規則とJobの期限で照合する方式に修正。試験用G5の1560まで準備可能、1561以後は拒否。親側の時刻診断も修正し、edge135/align2.log 113件合格（前回と重複あり）。実走前。

### 2026-12-24 22:27 JST — 初回準備の実入力検査
旧版の一律7 DAA検査により、後継EXEC [156,162) の署名なし計画が拒否された。適用範囲を隔離版の完全一致する試験日程・導出済み規則に限定し、初回の7 DAAを維持。対象59件成功（edge137/window.log）。新規診断用genesisで8席のprepare-duty成功、初回141、ROLE 425、全負荷見積468,000,000 sompi（edge137/project2.log）。署名・送信なし。旧試験の支払上限535回は現行の490回に合わせる。

### 2026-12-24 22:40 JST — 隔離 edge136 終了とプロセス群の終了確認
e76d35354c の起動処理、Mac 2da02b39d7。許可済みの今回限りの準備上限5,400秒を使用。edge137/live.log、edge136-paid/isolated-316-2da0。4台一致、DAA41、Blue282・DAA140（候補141）、初回計画と実測額の照合まで。GPU補助の終了直後のkillpg(pid,0)がEPERMで停止。ノード終了4/4が0。署名・送信前であり有償Claim/G14の実績なし。台帳と起点は保存し再利用しない。停止後の読み取りで8席分の委任条件・鍵と計画が一致、空き容量の再測定値のみ変化。終了時はESRCHのみ終了と認め、権限エラーや残存中は上限内で再照会する。関連回帰17件、ローカル子プロセス群12組を確認。次回の5,400秒適用はユーザー判断待ち。

### 2026-12-24 23:17 JST — edge139 役務原資と再起動検査
今回の実証完了まで各隔離再試行の準備5,400秒をユーザー承認済み（edge138/approval.txt）。他上限維持。9aaecc68c2、隔離2da02b39d7。edge138/live.log、edge139-paid/recover02.log。Blue282で補助終了、初回復旧DAA145、4鍵146–149、原資確保と8台照合153。再起動時のPID検査で停止、runtime/stopped.jsonは8台正常終了。Claim/G14未到達。Mac実ソケットでlsof -FpがPIDに加えfdを返すことを再現。既存のPID・ポート・LISTEN絞り込みを保ち-tでPIDのみ厳密照合。実ソケットを含む6件合格（edge140/runtime.log）。旧会期の署名・台帳は保全し新規会期で再試行。

### 2026-12-24 23:41 JST — edge141 8台の再起動と旧停止記録
9993ecac7c、隔離2da02b39d7。edge140/live.log、edge141-paid/isolated-316-2da0/runtime。DAA153で8台起動・再起動とPID照合に成功。再起動の必須条件である最初の4台の正常終了票をControllerが現行8台停止と誤認。後続署名前に停止、8台正常終了。旧2組の正常終了票を厳密に照合し、現行停止票と全STOP指示を引き続き拒否。実時計ファイル、旧終了票2組の正規形式と8台の再開時刻ログを確認。7件合格（edge142/runtime.log）。新規会期で実走する。

### 2026-12-25 00:43 JST — edge143/145 予約競合とモデル取引の保存Mass
4c4d5061c7、隔離2da02b39d7。資料要求専用のbond 4出力26（支出不可）を競合予約へも誤算入。edge135/retry4/selected_inputs.pyで専用出力の同一性と重複禁止を維持し、開始時の実予約から分離。edge144/source.log、wallet.log、check.log。edge145で8台再起動と初期49件の受理を確認。Blue436、DAA217でbinding後のpool照合に失敗し8台正常終了。Claim/G14未達。CLI原本のmass=0に対しvirtual_processorはstorage_massを設定する。隔離モデル取引の同一スクリプト1入1出に限り、元原本と取引IDを保全し、支払原資からMassを決定して送信前に完全hashを固定する。edge146/replay.log（実原本10,000,000→9,588,150、Mass 17,181）、model.log（19件）。実際のpoolとの一致は再試行で確認。合意変更なし。

### 2026-12-25 01:17 JST — edge147 モデル登録受理と親状態の参照
b854aada8a、隔離2da02b39d7。edge146/live.log、edge147-paid/isolated-316-2da0/runtime。準備49件とbindingの実受理（Blue438、DAA218）、完全hash一致。enroll.cli/base.stdout.jsonは選択親がbinding収録ブロックでcontainer未反映、署名前に停止、8台正常終了。CLI selected_carriageが参照する親に受理結果が届くよう、各モデル段階の受理子と同じ起点では次の署名準備に進まず通常の次の選択子を処理。原期限・署名条件を維持。edge148/replay.logに実記録の再現、review.logに27件合格。委員会登録以降は未実証。

### 2026-12-25 01:52 JST — edge149 委員会・提案成立と署名前の費用検査
b9b4703856、隔離2da02b39d7。edge148/live.log、edge149-paid/isolated-316-2da0/runtime/setup-model。binding、enroll、proposalの受理票あり。4投票の原本生成後にquorum CLIが異常終了、決議送信なし、8台正常終了。stderrは保存されておらずCLIの直接原因は未確定。実要求4署名（各4627 B）のMAD2QC03はcompute 47178、589725 sompiで上限550000超過。既存の4席中3席の定足数でcompute 42547、531837 sompi。次会期は署名前に対象席と費用を固定する。上限・定足数は維持し原本は再利用しない。edge150/review.log 28件。決議・配賦以降は未実証。

### 2026-12-25 04:03 JST — 有償隔離 edge151 / edge153
db0e951afe、Mac隔離2da02b39d7、Linux候補4f8172837c。edge151で3票QC受理後、別モデル3件の配賦ゼロを検出し資本署名前に停止。edge152/NOTES.md を参照。edge153では隔離SmolLM2に限り初回1単位の継続条件を明示。公開配賦への転用禁止。G5実額確認は別途必要。
edge152/live.log、edge153-paid/isolated-316-2da0/runtime。8台再起動DAA153、binding 218、enroll 220、proposal 221、vote 223、capital 224 受理。G1・G2認証、G3開始。最後のrequest前Blue1983/DAA991。準備5400秒時点でG5目標1454に未到達、12プロセス起動票なしで停止。8台終了0、issuesなし。Claim、G14、Final未実施。署名済み会期の再使用禁止。
edge154/pace.csv の観測ファイル時刻ではBlue909→1509の600段に1876秒、100倍時計換算約756秒。履歴からの4651秒見積を実測扱いしない。次回は監視対象130件の親ディレクトリ照合を同一確認内でまとめ、全件の属性、リンク、親の再照合と全期限を維持。edge154/profile.log に単体測定。公開規則未採択、Fence未実施。

### 2026-12-25 05:16 JST — edge155と第5世代前の開発検査
0ec2fe39d2、隔離2da02b39d7。edge154/live.log、edge155-paid/isolated-316-2da0/runtime。資本受理、G1認証。G2 ROLE凍結の待ちで送信候補が来ず05:14:48停止。8台終了0。直前に履歴復元中の選択変更警告あり、遅延原因の断定は保留。期限超過停止とは区別。edge156/comparison.txtでBlue909→1309は1172秒から1067秒。
RFC-0006/0008/0011/0012/0020。G1/G2とG5/G6で合成Claim・G14・Final搬送検査を共通化。配賦とEXEC窓の事前照合、初回有償世代の受理子からbindまでに必要な全viewの保存を追加。edge156/fast.log 114件成功。実推論・選出・G14完全再実行と実台帳のFinalは未実証。現行隔離のG5/G6と公開採択条件を維持。
edge156/removed.jsonlは12月18日以前の未使用の旧中間物779件。空き14,002,282,496→16,678,465,536 B。履歴復元負荷の比較用に隔離ノードのみ同じ2da02b39d7のconsensus/coreとconsensusをopt-level=2でビルド。edge156/run.sh、edge135/optimized/{build.log,resources.jsonl,output.json,bin}。CLIと分割補助は検証済み同一物を再利用。完了後は埋込commit・SHA256と専用実行計画を再確認する。公開候補と公開パラメータには未反映。

### 2026-12-25 05:38 JST — ROLE凍結前の受理状況
edge156/recount.pyで受理子・signed hash・round・整合終端・資料root別の重複なし席数を確認。edge153の1407/1408は[3,3,4,4]、edge155の1406は[4,4,0,1]。後者は最大2者で凍結不能。欠けたReadyの原因は未特定。選択変更の警告だけでは因果を断定しない。新しい隔離観測とROLE伝播待ちの対象回帰はedge156/ready2.logの122件。RFC/ADR-0006の検証工程を更新。
edge135/optimized はビルド終了0、node 2da02b39d7 / b4d8e484b5906a7a4dda17b8333b7fc9ef9c343d3d7228d512bdb0e222f34b64。CLIと補助を含めSHA256再確認。edge157は新規隔離専用、SmolLM2、8台、2 Job計3要求、5400/7200秒、終了45秒確保、専用見積5554025 sompi、既存費目上限維持。新しい署名・原資・台帳だけを使用。公開配備、QF1解除なし。

### 2026-12-25 06:55 JST — ROLE資料交換と有償検証の切り分け
edge158/{material,audit}.logでG2の配布はedge153/155/157全て12/12。相互確認は46/48、35/48、39/48。揃った席数は各dealerで受理Ready数と一致し、後二会期の3席以上は2者のみ。edge157は8台終了0、公開操作なし。親更新との因果は未確定。edge158/exchange.log 133件成功。開始と打切りの観測は認証済み状態のroundで行い、鍵と資料の内容は読まない。既存80秒を空の親に前寄せし、取引を優先。原期限維持。比較単独では公開合格にしない。
最初の有償機会は現設定でDAA 1454のためG5。G1/G2の模擬搬送は実推論・G14承認を含まない。実台帳は資本発効と契約を維持。edge159はedge135/optimizedの同一実行物を使う新規隔離会期、SmolLM2-1.7B、8台、2 Job計最大3要求、5400/7200秒、終了45秒確保、専用手数料見積5554025 sompi、既存費目上限維持。新規鍵・資金・台帳のみ。公開規則、公開配備、QF1には変更なし。

### 2026-12-25 07:03 JST — 新しい選択親で役務資料が先頭から再送される問題

- 30619fffd7 の比較試験と分離した作業枝。edge158/restarts.log、G2で同一のnode・割当・有効化ブロック・席・取込世代に対する準備ログはedge153で144/170/193/259回、155で162/152/183/243回、157で134/148/186/219回。全て異なる先端。回数は再入の観測であり、各回の原因と未着への寄与率は未確定。
- successor_exchange::tick の選択投影が WouldBlock の場合、従来はstandby後のbegin_assignmentで完了ビットと巡回位置も初期化。修正版は送信先選択の手掛かりだけ保持。現行台帳からの交換窓の再開・役務認証・選択親再検査を毎回行い、同じ割当・発効・取込・席・鍵登録ブロック・用途別roundと祖先関係を確認できる場合だけ再利用する。他の停止、再編、再起動では破棄。鍵、署名、投票、原期限、Ready資格、入出力の認証検査は従来通り。途中の転送を親変更後に承認する変更は含めない。
- edge158/rt2.log Rust単独26件成功（各子で再開し30方向を進む模擬試験を含む）、loopback.logの4席の送受信2件成功（通常と競合、遅延あり、echoのみ）。固定済み依存に対するkaspad_libのrustc metadata検査はkaspad2.log終了0、警告23件。通常ビルド、実際の新バイナリの役務交換、失効・再編・再起動、6交代・有償実証は未確認。比較会期の途中にこの変更を投入しない。

### 2026-12-25 07:06 JST — 実時計の検証と支出のない選択区間の履歴復元
- 比較用の既存時刻試算は仮想時刻差÷100を実測所要時間と見なせない。edge158/pace-replay.logは元会期のview保存時刻による診断。edge153/155/157のBlue 909→1409の100ずつの15区間で、実測概算236〜376秒、仮想換算122〜133秒。G5到達見積はこの速度でいずれも準備5400秒を超える。新しい監督下のdriveでは単調時計を原起点とし100回または世代交代ごとに実測、合意時刻、予算残、目標到達の参考値を分離する。署名・送信・停止条件に使用しない。edge158/all-edge.log Python 170件成功。
- edge156/opt.sampleで選択履歴復元から手数料の支払例外を再導出する経路を観測。utxo_validation.rsの例外参照はinputsの走査内のみ。構築と検証で同じ未選別の全取引（GC2有効兄弟、または選択親＋順序付きmerge）に入力が一つもない場合に限り例外導出を省く。支出、担保、宣言衝突、既存義務、mempool、再生の入口は維持。edge158/fee.log 2件成功、consensus.log kaspa_consensus metadata型検査終了0（警告7件）。新旧受理・状態根の一致、実時間短縮の有無は再生・実走で確認が必要。この候補でのビルド・公開適用は未実施。

### 2026-12-25 07:19 JST — 8台の再起動直前のポート解放
edge159 (30619fffd7 + 2da02b39d7) は初回復旧・分割・8台観測DAA153の後、再起動前bindでEADDRINUSE。先行4台と追加4台は正常終了、後続起動0。直後のedge158/port-status.logに127.0.0.1:42800 TIME_WAIT、その後全ポートの排他bind成功。原エラーは番号を含まず同一原因とは断定しない。G2資料交換・Claimまで未到達。再利用不可。公開4台07:08 JST selected DAA35376、Blue137622一致。
両停止記録照合後の隔離再起動だけ、同じ予算で最大65秒、EADDRINUSEに限って全ポートのbindを再検査。監視、元時刻、許可、プロセス確認を維持し、再利用オプションや他者の停止は使わない。edge160/restart-tests.log 32件成功（実ソケット含む）。
新しい固定版はc688d8206e、4f850ce336に本修正を統合。Mac隔離node・CLIはedge160/run.sh一括、edge160/candidate/{build.json,probe.log,build.log,resources.jsonl,build.exit,bin,output.json}、完了後に埋込とSHA256の再照合、検査用pinの更新へ。依存グラフを再照合し、対象外の旧中間物577件を未使用確認後整理（edge158/removed.jsonl）。空き13810012160→16545759232 B。DB・鍵・現行成果物は保存。公開Fence・Final未達、公開候補への適用なし。

### 2026-12-25 07:36 JST — Mac隔離版固定と再試行
5d04e34ae39709784ba0f1f1122bf9d32f7b2bd9、edge160/candidate のnode・CLIビルド終了0、16分47秒。edge160/verified.log、両実行物の埋込40桁・サイズ・SHA256再照合。node 951350df67c394f5d3b7fc8e1b71b2e2a9c7937dd6a6f495761ecda59d48c740、CLI 0e7563fa7529b644dc0aff4de732d704669d9ec24e76634fdebf6cceb57e429c。分割補助は内容に変更なし、a2d690f8c129cf84053e0bf191636e17dd6e8f18694121c30ed51f60ee0fdbae。実行側の候補指定を更新。公開版ではない。
edge161は新規隔離SmolLM2-1.7B、8台、2 Job合計最大3要求、準備5400秒・全体7200秒（終了余裕45秒）、専用手数料見積5554025 sompi、既存費目上限と監視を維持。目的は8台再起動、G2交換と実経過の比較、そのまま進める場合のみ有償と連続交代を測定。従来の仮想時刻試算で完走を判断しない。実時間の上限を超える場合は新規署名せず停止。

### 2026-12-25 09:12 JST — edge161 の実測と開発試験の時間予算

- Mac隔離 5d04e34ae3、運転 c1797866a6、edge135/retry12。事前102件・履歴80条件、edge160/live.log、edge161-paid/isolated-316-5d04/runtime。初回復旧と8台再起動DAA153、ポート再試行0。G1〜G3の認証を各8台で記録。G2・G3の交換打切りで配布12/12、相互確認48/48、各dealerに受理Ready 4席。G4は交換開始時48/48、締切と認証は未観測。G2〜G4は初期の空の親をそれぞれ62.5秒、70.3秒、55.9秒保持。親更新中だけでの再現性と各修正の寄与は未確定。
- 初期準備1481秒、最終要求前Blue2549/DAA1274、準備5400秒で終了1。ゼロからの別会期に引き継がない。8台の終了0、issuesなし。DAA1454まで180不足。G5/G6の実Job、正規選出、完全再実行、G14、Final、6交代を未達とする。公開条件変更なし。
- 8席の独立した未署名準備・検査だけを4並行化。停止済み会期の同一公開資料を同じ実CLIでverifyし、8席すべて保存済みの認証IDと一致。edge162/serial.log 88.736秒、review.log 22.584秒。比較後の運転全体は未計測。edge162/combined.log 77件（重複あり）、追加の時間予算を含むcalendar 13件。受理済み原本・署名・支払・権限確認の順序は変更しない。
- edge162/forecast.log はpace-0〜2171（DAA153→1239）の運転中の平均DAA速度を延長した診断。準備対象216呼出しにverify 40呼出しの差を比例適用した仮定では初回DAA到達約95分、G7境界約129分。未測定のJobやG14の追加負荷を含まず、90分・120分内の通し実証には不足見込み。現在の承認枠の変更や試験の合格を意味しない。次の通し試験は時間予算の再確認後に新規会期で行う。

### 2026-12-25 隔離有償の検証分離とedge163の事前条件

- 第5世代はG14の一般条件ではない。現行隔離の通常資本配賦は起点12、期幅720、熟成1期、受理期0から1452発効、準備は1454。G4のEXECは1244まで。RFC-0012の初回EXEC v4の発効や開設実績をこの台帳に仮定しない。短い搬送回帰と8台実走を分け、後者で実推論、選出1席の完全再実行、元期限内のFinal、G7、停止を別々に記録する。公開採択はRFC-0006と0020で別途判定する。
- edge161の実時間系列で未短縮の準備6059秒、G7境界8111秒見込み。Job・G14の追加負荷は未観測。仮想時計試算に加え同一運転の連続した実時間系列を起動前に検査する。親の132ファイル照合は検査結果をキャッシュせず同一回の共通祖先を前後で照合、各fdと各file stampを再確認。edge163/bench.logでは平均約0.95→0.40ms。観測用スレッドのみ同一接続中再利用、例外時はRPC完了を待ち、輸入世代・応答・選択枝は毎回再取得。模擬8台の1観測約0.33→0.20ms。実運転の短縮幅は未確定。
- 今回のユーザー承認に限りedge135/retry13/trial.pyと当該scopeの両方が一致する場合に準備6600秒・全体9000秒、終了余裕45秒を適用。edge162/paid-origin.jsonは一度限り、別会期への流用不可。edge163-paidは新規分離、SmolLM2-1.7B、8台、2 Job合計最大3要求、専用手数料見積5554025 sompi、費目上限・原期限・署名・容量監視は維持。edge160/candidateの5d04e34ae3を再利用。edge163/combined.log 194件、edge162/check.log 親監視102件成功。結果記録先はedge162/live.logとedge163-paid配下。実走合否は別判定。
- 公開4台の読取はcustody06/allocation-1798157816211486000、edge163/read.logとstatus.log。12/25 09:16 JST selected DAA35424、Blue137718、19呼出しずつ再生一致。SmolLM2認可有効、当期空き770630683776 sompi、見積444562014000、次期35680。この点の空きで予約・今後の余力は保証しない。署名・送信・公開配備なし。

### 2026-12-25 第5世代の有償予約と推論前保留

- edge163-paid/isolated-316-5d04、親edge135/retry13、driver c23dfac8f1、実行物5d04e34ae3。09:23:55 JST開始、準備6600秒・全体9000秒を適用した1会期を消費。前回と同じSmolLM2、8台、2 Job合計3要求、専用見積5554025 sompi。edge162/live.log、runtime/drive、runtime/setup-model、runtime/stopped.json。初期準備1481→1037秒。受理はbinding 218、enroll 220、proposal 221、vote 223、capital 224。G1共同Ready 262。8台の認証記録はG1 433、G2 760、G3 1064、G4 1382。G2〜4の交換締切は配布12/12、相互確認48/48。G5開始1405、受理子1406。前回の準備上限到達を越えたがG5のTB1EBK01が伝播待ち10秒で未観測、10:50に終了1。8台終了0、issuesなし。資本発効1452、実Job・Claim・選出G14・Final、6交代は未実証。
- edge164/review.pyで保存済み原本の46原資を再構成。G2〜4は各5件の原子的予約と送信原本、G5は13件分の委任と支払方針、同意intentなし。送信後の伝播障害とは断定できない。署名準備を伝播と区別し、認証済み委任の固定親・当初期限内で段階別に観測。同意前、支払予約前、署名済み、伝播待ちを区別する。空の許可・再署名・時計の前進・無期限の更新を認めない。署名しない理由が時間以外にもあるかは未確認。次回はbooking-*.json、同意原本、13件分の予約、選択受理子の照合を優先する。
- 推論前に本体が保留した別件。実空き14395969536 B、保全余力24719239750 B、試行9770922 B。不足10333041136 B。実行先のstatvfsと現行式による早期照合を追加し、再起動時に記録する。実際の試行見積と既存保管義務は本体で再検査。見積による旧32 GB開始制限は復活させない。
- 旧ビルド成果物、未使用の再生成可能な中間物のみ元のパスで透過圧縮。edge164/{compress,intermediates,prior}.logの44+819+153件を使用・リンク・所有者・属性・SHA256と照合。現行配布物、実走中のDB、モデル、鍵、証跡は除外。実空き14397911040→26063552512 B。edge164/replay.logで当時の見積不足0、実推論成功の判定は別。edge164/full.logの対象399件成功。署名・合意期限・認可規則に変更なし。
- 最新の実時間系列を90分・120分で再試算。DAA1454は5315.497秒、2037は7232.646秒の見込み。第7世代境界のみで運転可能7155秒を超える。有償作業分の余裕は未計測。延長承認は再利用せず別途確認中。公開Fence未発効、公開初回権未使用、QF1保持。

### 2026-12-25 11:09 JST　edge163 第5世代の停止台帳を8台で照合

- edge165/{build.py,read.rs,check.py} は隔離候補5d04e34ae3の既存依存物を使う読取専用診断。8台とも終了コード0を確認。各datadirのactive世代を読取専用で開き、検査前後にファイル一覧、inode、サイズ、mtimeを照合した。新会期の起動、署名、送信、公開変更なし。
- 仮想DAA 1406の選択先は予約の対象sink 1b0d4fd2… と一致。選択先の親40cb7c01… とそのPALW rootを別に照合。全8台の選択先のPALW root、全360件から再計算したUTXO multiset、保存値が一致。edge165/results.json SHA256 05aee91eb848ff388773ba1d47b1121c2628bc0cf3b59ffd0df1d8c91235ca7c、検査exit 0。
- 予約本体1、ROLE 4、EXEC 4、PANEL 4の計13入力は全台で未使用、各155000000 sompi、支払先script一致、非coinbase。総入力額2015000000 sompiは支払手数料ではない。未使用という事実から、各時点のメモリ上の競合、役務の受付、署名直前の全条件の成立までは判定できない。同意原本作成前の停止理由は未確定。準備と伝播を分けた83563e5cffは実走前。
- 公開4台は11:08の1回の取得で選択状態一致に失敗、差分未記録のため原因未確定。11:09の再取得は同じ照合条件で4台の実行プロセス・選択状態が一致（DAA 35466、Blue 137803、edge165/recheck.log）。公開Fence、公開有償Finalは未達。

### 2026-12-25　有償予約の再現と新規隔離G1の保存量検査

- edge166/{read.rs,build.py,check.py,test.log} はedge160の固定済み5d04e34ae3依存物とedge163の停止DB（node-4）を使った読取専用診断。選択先のPALW rootと1段undoした親root、実際のCHO、受理子、台帳上の旧予約と13入力、元の署名前テンプレートを照合。運転中の世代・IBD状態だけは静止を仮定するため実動時の認可を証明しない。prepare_booking_from はbase 2521、ROLE Pending、paid Err(Invalid)。EXEC・PANELの規則ID一致、サービス開始1405、搬送1405、受理1406、phase 1、各窓の相対開始315/329/335で日程導出成功。待機延長だけでは予約は通らない。
- 旧条件の3,300候補、ROLE上限1 MiB、再開行450 B、追加索引なしで残り5,841 B。G5のROLEだけで4所有者・24枠・16入力、Book 3,584 B、実保存5,700 B。有償分も含む予約には9,165 B必要で3,324 B不足。未使用UTXOを除外せず、過去世代を含む全保持行、現世代の規則、入力ごとのgrant、外枠を合算する。ROLEだけが残る合意の判定と、共同予約を要求する署名前の停止を区別する。
- 新規の隔離有償6交代だけ、最初の署名前にG2〜7の保存量を計算。ROLE毎回、有償G5・6、各所有者の追加保管枠1件。2,313 / 3,442 / 4,571 / 9,165 / 12,655 / 12,680 B。再開行450 Bと追加索引207 Bの両方を見込む上限3,246候補、残り82 B。1件増で50 B不足。8候補と選出4席、原期限、Bond、各署名と有償予算は維持。旧契約、公開用上限、合意コードは変更しない。edge166/unsigned.logの旧資料の未署名試算で3,300、3,247、3,245を拒否し、3,246で準備可能。公開採択の根拠には使わない。G7より先の継続には保存済み予約の増加分と、未決着義務・再編に必要な情報を保存しつつ世代更新できるか別途確認が必要。
- 署名前の4台起動中、双方で欠落を確認したloopback接続だけ1秒後に復旧を試行する。元ブロックの再送は5秒を維持。同じ選択状態・接続・送信意図を再検査し、同一親の同じ相手への試行は1回。edge163で5秒以上離れた36回の再接続から1回3.5秒短縮を仮定。実測前の推定で、署名可否、合意期限、運転上限には使わない。
- 次回用 edge135/retry14 は新しい edge167-paid を専用に使用。SmolLM2-1.7B、8台、2 Job合計3要求まで、専用見積5,554,025 sompi、準備5,400秒・全体7,200秒（停止45秒込み）。前回の延長は再使用しない。実時間推定は準備5,189秒、終端7,107秒。有償実処理分は未確認。実行時は経過時間と停止境界を独立検査。G5の13件同意・署名予約・実受理、有償Claim・G14、G6再予約、G7、全台停止は未実証。
- edge166/full.log のTB1運用回帰742件、edge166/check.log の隔離実行管理102件が成功。既存の隔離ネイティブ候補を再利用する。

### 2026-12-25 RFC-0012 §3.5 隔離発効と公開RC3からの移行

- a367f68b45 / 5d04e34ae3 の隔離再試行 edge167-paid は提案221、YES 223、資本受理224。Blue 506 / DAA 252 の空許可と並行してノード1の通常 BASE producer が source_contract=None の PAV2 を DAA 253 で収録した。専用許可と異なる子を受理せず停止。runtime/stopped.json の8台終了0。対象の有償Claim・G14・Finalではない。次版ではこの役務を隔離でのみ要求専用とし、要求不在時は通常の採掘を開始せず、要求時は親と既存の資金検査に拘束する。
- 新規隔離だけで trial_local prepare --first-exec-v4。TB1 141、初回EXEC 142。世代規則ファイルのSHA256をノード・CLI・役務検査で共有。genesisを空の起点とし、既存市場への付与なし。配賦起点12、720 DAA、PostFinal見積、署名、元の期限を維持する。旧ファイルは従来のまま。選択台帳でプール、提案、開設、共同Ready、専用振替、通常配賦との分離、2件目と復元を確認する。G5固定の有償運転は発効検査と別に更新が必要。
- 公開RC3の4台各19読取を再生確認。custody06/allocation-1798166870674936000 は selected DAA 35480、Blue 137831。testnet12_first_exec_fence.prospective の新規上場専用案 35580 は edge169/profile.log で旧ネイティブライブラリの前後IDと設定読取を確認。現行市場の未使用を瞬間値から推定しない。mask=0 のままでは SmolLM2 は通常配賦のみ。旧市場移行には別途全履歴の照合が必要。公開直前に4台の選択親・取込世代を再取得し +100 を算出する。仮値は公開設定に使わない。G1未採択、公開署名・配備・発効なし。
- edge169/kaspa_consensus_core.log は隔離featureの型検査。edge169/first.log は81件成功。次の一括ビルド先 edge170/candidate、実行元 edge20-tree、入力と進捗 build.json / build.log / resources.jsonl、出力 output.json。再開時は終了コード、完全な埋込IDとSHA256を確認し、新旧の隔離記述子の読込と拒否境界を検査する。
- edge169/tb1.log のTB1回帰742件合格。Rustの新規チェックポイント単体試験は未実行。

### 2026-12-25 12:23 JST　RFC-0012 §3.5 隔離の選択台帳と再起動

- ネイティブ固定版 e4997c140dd5871c97d461be6ab5f6a94476a83d、edge170/candidate。終了0、埋込ID（node・CLI）、サイズ、SHA256を再照合。node 91f7b0f44c115162a861ea8a459ebd3748f03b6b2527112fea1464d0b524bd08、CLI b168bf013bdb7cb9d6e1053d501d72c5ac8f24a84e59edf833cdde86fe671b53、split a2d690f8c129cf84053e0bf191636e17dd6e8f18694121c30ed51f60ee0fdbae。edge170/check.log で旧入力と新規142の読込、異なる境界の拒否を確認。
- 新規隔離 edge171/isolated-316-e499。専用genesis、通常の有償profile、起点12・幅720、TB1 141、初回EXEC 142。4台の選択親を挟んだ照合を edge171/observation-281..291.json と edge172/replay.log に保存。連続11点×4台。DAA 140–141はプールなし。142のBlue 285で320084650080 sompi、286で444562014000、145の291まで上限を維持。通常配賦残額と控除額の和は各点の実加算累計に一致。当該区間にモデル登録・Job署名はない。
- edge170/run171.py は最終採取後のGPU終了情報の返却漏れで終了1。元記録を保存し、再実行用 run-reviewed.py を修正。プロセス残存なし、stopped.jsonで4台終了0。別途、発掘なしで同じDBを4台コールド再起動、edge172/cold/sample.jsonで同じ選択先と全配賦応答を照合。全4台終了0。8台の上場、共同Ready、個別利用、再編・IBDやFinalをここで合格としない。
- 12:16 JST 公開RC3は4台の選択DAA 35491が一致。edge172/read-only.json の35591は新規開設のみの試算。未使用証明の代用にならず設定していない。edge172/pin.json の旧照合点35480の直後の子も同じDAA。発効判定には選択親子が必要。旧Linux 4f8172837c は新版に含まれる修正を欠き、配備していない。
- 選択点の発効検査と8台採択直後のモデル別観測を運転経路に接続。edge172/tb1.log の746件合格。次の隔離会期は edge135/retry15、edge173、edge174-paid の新規領域を使用する。前会期の署名・資金・時間枠を再使用しない。

### 2026-12-25　初回Finalの先行記録と継続試験の分離

0a2cc08b30 からの検証枝。edge174-paid は署名済みのため、起動中のファイルや原期限を変更しない。新候補では testnet12_tb1_trial_pair が8台の受理と支払照合を確認した子で、testnet12_tb1_edge_drive が first-final-receipt.json を保存する。対象Claim、世代、各段階の収録ブロック、最終受理子を記録。第7世代と2件完了を待たず、後続の停止でも記録を残す。現行枝の再編確認と通常運転の合否は別。実行時に署名条件・予算・役務・期限を緩和しない。

合成試験 edge176/reg3.log 34件。G1初回のROLE必須収録直後にG14済みFinalを搬送し、受理前は未達、同世代で受理、次Job未着手を確認。先に完了した2件目の記録も上書きしない。実際のG1の資金・役務予約や公開Finalの実証には数えない。

### 2026-12-25　公開RC3の旧市場移行に必要な履歴の区別

- 保存した旧選択点33830から35495まで、edge175/route.json に4台同一の選択3330辺・4223受理IDと終端の累積受理根を照合。前後のプロセス・取込世代を確認。edge175/content.gz は1台の3414応答を保存し再生。16件は同一署名付き本文の複数候補があり一意収録元を主張しない。
- edge178/decode.log は受理非Coinbase 893件を再符号化。SeatReadinessProvedV2 887件（該当クラス380）、KernelRouteV1 6件の内部は全てAttestEligibilityExamV1。対象Attempt候補0。原本の取引内容を確認した範囲であり、旧資産の未使用証明ではない。新しい4台の停止DBで登録、同一資産、配賦、予約・移管・解放、既存義務と照合点以降の選択履歴を確認する必要がある。
- t12-market-close の保存済み作業 edge15-history と検査器を統合。既存の区間digestを変更せず、帰属不能と履歴未完備を保持し、新集計からは特権付与用のビット列を作成しない。edge178/meta3.log で e4997c140d の既存Macライブラリを使ったexampleテスト構成の型検査終了0。edge178/interval.log はDBアクセス以外の集計テスト15件、python3.log はPython側の53件合格。Linux実DB走査は未実施。
- edge172/read-only.json の公開親35491を再利用した過去の候補を e4997c140d のMacライブラリで読取確認。edge178/cut.log で35591の前後IDと旧過ぎる・同一・将来の履歴終端の拒否。edge175/exclusions.json は現SmolLM2に初回権を付与しない。試算値を配備に使わない。公開署名、初回権消費、配備なし。

### 2026-12-25　初回Final経路の上場前検査

- e4997c140d、edge174-paid、5400/7200秒、上限2 Job・合計3要求、専用手数料見積5,554,025 sompi。隔離8台で投票を収録したBlue 446（DAA 222）の子447（DAA 223）まで進行。採掘認可後のモデル別予約がなく、受理記録の確定前に停止。8台終了0、Job・Claimなし。旧会期の原本とDBを保全。
- edge179/child の4台再読。採掘認可あり、待機444562014000 sompi、予定・個別枠ともに0件。edge179/pages の4時点の親状態をネイティブで復号、再符号化と親IDを照合。Blue 438の親で市場なし、441の親（委員会登録DAA 219）でgenesis市場あり、446の親で提案あり、447の親で採択あり。既存市場の除外は正常。4台の再読はいずれも終了0。
- 新規隔離の初回上場専用MSKPDV09は固定クラスを委員会登録時の自動市場開設から除き、通常のRegisteredHex64採択で初めて開設する。起動時にネイティブの対象組を照合し、委員会登録後に未開設、提案受理後にモデル・提案ブロック・原期限を8台で照合する。旧02と公開網に遡及適用しない。G5/G6の2 Job運転を早期1件に切り分ける接続、実走、公開適用、公開Finalは未完了。

- 初回公開の最終工程S6を f2a962aa8d で確定。隔離設定 c43e9735ed のPython TB1回帰 edge179/full.log は750件中740件成功、10件はTrialLocal.generateの旧引数により試験開始前に失敗。試験側だけを修正し、09での再読込を追加。edge179/local.log は当該10件を含む起動・モデル・予約26件が合格。次のMac隔離候補はedge180/candidateに固定。例2本も同じソースで再作成し、署名済みの旧DBを更新しない。公開用Linux版と区別する。

### 2026-12-25 13:26 JST　初回専用枠の隔離版検査

- 41fd9636f91e2326a52f25c99c0bcb25a43595a5 のMac隔離版が16分50秒で終了0。edge180/candidate の build.json・output.json、ノード/CLIの埋込IDと4本のSHA256を再照合。edge181/link.json のJob検査器も同じ依存のMSKPDV09用。初回専用枠に新しい発行原資や認可例外は追加していない。Python TB1全体 edge181/tb1.log 751件合格。
- 実空き23,363,796,992 B。未使用の過去の生成物とキャッシュを個別にlsofで照合し、内容・所有者・モード・更新時刻とハッシュ不変を確認して圧縮（edge181/archive.log・older.log）。25,534,705,664 Bまで回復。既存DB、署名、原本やモデルは保全。
- 次会期はedge135/retry16・edge181・edge182-paid、SmolLM2-1.7B、8台、上限2 Job・3要求、5,400/7,200秒、専用見積5,554,025 sompiの範囲。新規クラス上場の前後と最初の有償Finalの証跡を区別する。既存のG5/G6運転は初回最短経路の証明にならない。公開操作なし。

### 12月25日 13:31 JST　公開4台の更新前とLinux用ソース

- edge183/prior-1798173066888423000.json で旧公開版の4台がselected DAA 35,519、Blue 137,909で一致。選択点・プロセス・起動設定を照合。今回の観測でFenceを設定していない。
- b1515ce03be76f4f9d75e4ef47985e59e3a17e5e をLinux候補に固定。edge183/prepare{0,1}.log・pre{0,1}.log でseat5のkaspad/evm、node0のmisakaの双方が事前検査に合格。旧キャッシュ4f8172837cを再利用。公開配備や署名は別操作。再開手順はedge183/RESUME.md。
- 初回公開手順書の旧配賦待ち記録を日付別に整理。隔離時の初回Finalを即記録し、TB1初回復旧の前提となる継続性実証とは独立して扱う。P0は同一の有償ClaimのG14完全再実行、承認と公開4台の正規Final一致で終了する。

## LLMarket-T12-AUTONOMY-P0　2026-12-25

[受入表](GOAL_T12_AUTONOMY.md)・[工程規則](agent-graph.json)・[状態と依存関係](docs/maintenance/t12-autonomy-contract.md)・[検証記録](docs/maintenance/t12-autonomy-journal.jsonl)。
外部証跡の基点は作業ツリーの隣の evidence/ と、既存会期の next06/。初回公開と本Goalを別集計する。既存の edge181・182-paid・183 は他の進行中の運転と共有する観測資料であり、再起動しない。

### graph-01 復元の整合性

RFC/ADR 0006、0014、0020。private_tb1_close → Handover::open → CommonHandover の予約と一回消費を restart_receipts で照合する。通常・非常の両開始で、予約と開始の片側欠落、別の合法DAA、Blue差異、席順・日程・規則違い、差分の各欠落と途中再生を検査する。元の署名と未決債務の再発行は行わない。旧割当と別の会期を検証済みにしない。対象は kaspa-consensus-core の lib 回帰。共有targetと既存の依存を使用し、稼働中の会期への負荷を抑えるためテストのcoreのみopt-level=0、debug=0、incremental=0。配布版や実ノードの設定を変更しない。

### graph-01 隔離検査の接続と再読

974f135247320223dd5b82e15312a5e6ccf2d05a の core01 はビルド終了0、試験実行物 SHA256 9931292e31c859d7f425afb2ac7374b4a28a413604980af5b3a439f408e7efe8。integration.log は693成功、10失敗、7除外。失敗は P2 所有者の固定資料を指定した fixture-rerun.log で同じ実行物により10成功。除外のうち genesis.log の1件は実入力で成功。重複する対象回帰は加算しない。

既存の edge181/live.log は41fd9636f9、MSKPDV09、Blue 308、DAA 153、8台再起動後、初回登録検査で失敗。資金配賦や署名を再実行しない。Job 寸法用と上場用の外部ローダを別々に固定していた。上場用を隔離ノードの --tb1-first-listing に移し、試行の prepare、load_session(launch=True)、job_listing で同じ genesis、規則、実行物と登録参照を要求する。旧会期の観測は保存する。初回上場の採択や役務の予約を代行しない。

次候補は索引の単独再生と最新の開始・有効予約の欠落も検査する。core02 の対象回帰後、同じ固定ソースの candidate で MSKPDV09、起動前検査、loopback 4台の異なるP2P ID、選択点、配賦、通常停止を照合する。新規隔離専用鍵・DB、署名送信なし。8台の有償運転には別途当該版の全25項目とworker・会期固有の固定資料が必要。

### graph-01 旧役務保管の復元回帰

d172e1220fee2d3c69f172671c80bd0c177e60db は隔離4台の起動、料金送信なし、genesis、初期17出力、正常終了を確認。DAA 0、Blue 0、同期未成立。検査器混在で停止した会期の公開資料を新しい実行物で照合し、モデル、inventory、開示長とhex異常を拒否した。2b7e555b48f9ce8872c3cb07a7024c1fd3dcbbf2 は試験のみ追加し、red/repro.log で旧予約欠落・架空予約・取消先変更・保存状態の欠落と架空予約が全て受理されることを確認した。旧役務の保管枠の過小計上と取消時の前任不一致が問題。実際の決済金額の変化や二重支払いは未観測。差分での元一覧照合、保存状態での未決Court保持、終了後の掲載継続と除去の両方を回帰対象にする。

### LLMarket T12 自律運転の隔離検証（2026-12-25）

[状態遷移と依存表](docs/maintenance/t12-autonomy-contract.md)・[工程記録](docs/maintenance/t12-autonomy-journal.jsonl)・[受入表](GOAL_T12_AUTONOMY.md)。acae144925 の MSKPDV09 で無取引の4台、再起動と新規同期の計8台がBlue 83、DAA 41で一致。役務復旧の保管予約は正逆・再読で検査。追加回帰で判明したI64登録の保存値と読取の矛盾は通常の登録器・旧bindingの両方で検査し、旧契約の同一性と新版の拒否条件を再試験する。署名・公開適用なし。有償Jobは別途原資・保管余力と固定候補を事前照合する。

[再検証と未達項目](docs/maintenance/t12-autonomy-review.md)。隔離用 cada65240507aecae911cebb31ca8ae23443291b、有償worker 6623e4bd63f57aa508babf03ca52775a156808ac。Rust対象1,044件、TB1 Python 753件、ドライバ103件成功。sync6 はBlue 83・DAA 41で4台と再起動・新規同期8台が一致。空ブロックのみ。実機の有償事前検査は2,245,071,344 B不足で署名前に停止。外部レビューは未取得。T07、T08、T10、T11を合格にしない。

### 隔離2 Jobの費目と共通要求数の照合

6d284dec9b の隔離引渡しでは、計画とダイジェストが一致しても専用費目間の振替や総要求枠の相違を検出できなかった。P0-3の入口は job_plan.derive → worker_connection.connection → paid_supervisor.budget → Runtime → provider。MSKPDV09は共通枠3件と49本の分割費用上限を照合し、2費目の個別上限とモデル費目を照合してから会期の許可を消費する。初回復旧とモデル拘束の余りを他費目に流用しない。MSKPDV02で共通枠の記載がない場合も実行時の上限は3件。公開合意、決済額、署名、保管余力に変更なし。費目の変更・欠落と正常入力を引渡し回帰で照合し、現場の上限照合と分けて記録する。

a1dd14780ec783576917914d735122e7081cced9 で8件の拒否、TB1 Python 756件・ドライバ103件成功。[費目の照合結果](docs/maintenance/t12-autonomy-review.md) と [Graph](docs/maintenance/t12-autonomy-journal.jsonl) に記録。実機の有償事前検査は保管余力不足で停止。次は容量回復後に同一候補の全検査から再開する。

### 2026-12-25　隔離での枝交代と保存台帳の再検査

ノード cada652405、試験開始時 60d9a5558f、観測検査修正 29b60b567f。[検査記録](docs/maintenance/t12-autonomy-review.md) の fork7 は新規4台ずつの空ブロック生成からP2P接続、旧枝の5件除去と9件追加、8台の報酬台帳照合、旧枝側4台の再起動まで一致。MAD2資料の型と時系列の誤受理を10件再現して修正。Rust 1,055件、MAD2 499件、外部ドライバ103件成功。公開4台の旧資料で33,240の予算移行、33,501の認可3/7をオフライン照合した。初回枠の未使用や現在の公開合格を意味しない。

[Graph](docs/maintenance/t12-autonomy-journal.jsonl) は有償運転のPREFLIGHTで保管余力不足。余力回復時は固定入力を照合して再検査し、同一会期で役務、2 Job、Claim、Final、受賞、成熟、決済、後継を追う。API回答の取得時は公開可能な抜粋との対応を確認し、ローカルで再現した指摘だけを修正対象とする。

### 2026-12-25　公開Finalの目標と第3世代の停止

12月26日23時 JST を目標に、[S2〜S6](docs/maintenance/testnet12-final-sessions.md)と[隔離実測](docs/maintenance/t12-autonomy-review.md)を追跡する。公開はSmolLM2の同一有償Claim、独立の選出席によるG14完全再実行と承認、正規Finalを4台で照合。公開採択、署名、Fence、独立監査の条件を維持する。

| 対象 | 入口・復元・観測 | 検証 |
| --- | --- | --- |
| P0-1/2 | 新規隔離316 DAAの計画、事前検査、通常Holder、TB1受理子と役務予約、保存した前任結果・受理子 | paid01のG3停止を再現。最大shift、原期限、空き、再編、競合を照合して別genesisで再試験 |
| P0-3 | モデル採択、配賦表示、初回プールと金額、Job受付・保存、期跨ぎ | 通常配賦と専用枠を分離、予約と資金の二重計上を拒否し8台で再読 |
| S6 | t12_paid_final.pyで元Claim、受理子、4台の親root・import・選択先を再照合 | 分岐、読取中の交代、再交代、安定した交代後の再読。署名者・原契約・実行記録は独立に照合 |

paid01は9f09644af8、実行物cada652405、MSKPDV09。8台第3世代ROLEで安全停止。前任結果の遅延でBlue下限と辺の上限が両立しない。設計工程に戻りRFC・ADR 0006に新規隔離用の検査を追記。既存DB、未決の予約、元の全署名を保全する。

paid02のソース固定前検査は resume8/ のTB1 763、MAD2 499、初回枠85、Final関連32件成功。Rust・Cargoの差分なし。実行物cada652405のdigestと埋込IDを再照合し、改訂した隔離プロファイル、新規会期、未使用の原資で続ける。旧会期の支出や予約は引き継がない。

## 2026-12-25 初回有償機会の分離

[契約、入口、期限、復旧と判定](docs/maintenance/t12-autonomy-review.md#初回有償execの検証と後継世代の検証を分ける)。paid02のG5同意意図待ちを未解決として追跡。次の新規隔離会期ではG1の専用原資で初回受理を検査する。起動後の条件変更、選出の固定、G2への原資再使用は行わない。

2026-12-25 第5世代の同時容量超過を解消する隔離日程を設定。初回Jobの開会点と原資確定点を区別し全履歴で照合。新会期で初回の受理を実測する。 [記録](docs/maintenance/t12-autonomy-review.md#初回jobの原資と選択履歴)

2026-12-25 paid04 は初回の原資再検査を通過。[CLI前後での承認済み世代の再照合](docs/maintenance/t12-autonomy-review.md#起動前と起動時の世代照合)を次の新規会期で再検査。

2026-12-25 paid05（48f4d1ddf5、実行物cada652405）初回Joint Ready Blue 525、DAA 262。provider起動前の固定間隔検査を元の承認済み期限285・619で修正。通常316維持。8台終了0、worker起動0、Claim・G14・Final未達。resume8/paid05/{paid05.log,replay.json,reg.log}。

#### 2026-12-25 22時40分　初回観測の時間見積もりと再開

公開4台は同一DAA 35712、Blue 138305でSmolLM2の認可と配賦を確認。第24期へ移り、現在の報酬不足388,561,314,325 sompi、通常Leadの候補枠不足908,485単位。最短候補DAA 36051は現在配賦の計算下限。実際の重み・原資・時計・TB1を使用前に読み直す。初回復旧は未使用。証跡 ../evidence/resume9/public/clock.json。

MSKPDV09の標準G14によるS2継続試験。独立ラウンド版の発効・有償実証に含めない。旧版実行物cada652405の通常経路で初回のprovider修正を検証する。初回観測に準備3,000秒、全体7,200秒、停止余力45秒を適用。DAA 275は初回受付の仮想DAA上限276未満の診断目安。第5世代の通常配賦DAA 1454を初回の時計予測に使わない。Joint Readyの正規受理子、BlueとDAAの元期限を引き続き実測する。関連回帰778件成功。既存会期を再利用せず、採択・予算・署名・原資・停止条件を維持。

#### 2026-12-25 paid06　初回有償workerの手前で停止

a07414f674、実行物cada652405、MSKPDV09、8台。選択Blue 525、DAA 262、初回Joint Ready実受理。原期限285・619の事前検査を通過。起動manifest不足でworker起動0件、8台終了0、Claim以降未達。保存資料で同じエラーを再現。genesis digest・params・schedule・時計原点・全5種のポート、初回EXEC外側の版とTB1の内側の規則、配信役のオフライン検査CLIを整合。実バイナリで11件の権限、supplierと後続10件の費用、配信役の入力検査に合格。再検査で署名・送信なし。関連96件とTB1回帰783件成功（重複あり）。次は同一条件で新規隔離。証跡 ../evidence/resume9/paid06/{joint-recheck.json,reproduce.py,replay.log,reg-after.log,short.log} 。独立回・公開発効の実証には含めない。
### 初回Finalの検証順序の変更（2026-12-25、f4ce3e429b）

[RFC-0008](docs/rfc/0008-g14-panel-and-verification.md) と [RFC-0020の8条件](docs/rfc/0020-devnet-release-and-migration.md#first-job-final) に従い、最初の有償Jobを独立に検査する。新規投入は1件。2件目が存在する前提で準備する会期は診断に限る。初回成功は同一Claimについて生成者を除く選出1席の完全再実行・承認と正規Final受理。公開T12では4台一致も必要。連続・成熟・決済・交代は別の必須試験として残す。公開承認・署名・Court・原期限を維持する。

| 条件 | 通常入口と初回検証 | 中断時の扱い |
|---|---|---|
| 1 | launch_identity、generation_pin、worker_portsで同一版を起動前に固定 | 設定混在は全体停止 |
| 2 | 受付時契約で担当を解決し、同じPaidCutsを使う | 新しい担当を推測しない |
| 3 | 実バイナリの権限・配信役検査、選択親で再照合 | 不一致では権限を渡さない |
| 4 | 1件だけのworkerで検査、別Job照会は試験失敗 | 旧2件契約を切り詰めない |
| 5 | Job原資・担保・容量・権限・要求数を予約 | 既存の支払・署名・保全義務を維持 |
| 6 | Joint Ready → EXEC → Original → PANEL → G14 → Finalの受理子を照合 | 収録と受理、再実行を区別 |
| 7 | 各受理点のハッシュと元設定を保全、読取専用で照合 | 稼働再開には正規枝・旧主体失効・予約と署名の照合が別途必要 |
| 8 | 個別不成立と共通障害を分け、変更入力に依存する最初の段階へ戻る | 選択枝不明、二重署名懸念、資金や履歴の不一致は共有範囲を停止 |

単独実動、片方だけの資金不足、役務停止・履歴欠損、restart・reorg、クリーン起動、公開照合は未達。既存paid07はd2bee7d4fbの2件分の起動設定を含むため、実績を単独実動へ合算しない。

[実行と保存点再検査](docs/maintenance/first-job-checkpoints.md)。単独の読取検査と受理監督を分離した。関連196試験成功。既存paid06資料で実CLIへ1件だけを渡し6件の権限と配信役の入力を確認。共同Readyの受理子から再照合。再検査用の基準ハッシュは 2a12ac1058d3109c4ae9493d6949267311c146b5b9ec145c5b6ba5d8e5eca9a4 。事後作成の診断記録で、稼働再開権限なし。独立した単独実行の予約・署名・実際の再実行・Finalは未達。証跡 ../evidence/resume9/single/{targeted.log,one-cli.log,provider.log,paid06.checkpoint,paid06.sha256} 。

#### paid07 の保存点と再検査

旧2件会期 d2bee7d4fb、実行物 cada652405、MSKPDV09、8台、初回Joint Readyの収録Blue 523、受理Blue 524、DAA 261。稼働中に取得した保存点 ../evidence/resume9/single/paid07.checkpoint の独立SHA256は e4799ef8120ed9075c93aa9322bdad9717462e4024d1bb5e6b70bf857c8562b0 。停止後に同じ値を再確認。全8台の終了0、worker起動0。EXEC・Claim・G14・Final未達。

起動直前の全件再照合を支払グループと誤判定。保存入力42件で再現し、同一点の2回の完全な照合を消費と分離。保存入力を使った会計のみの回帰と、合成した競合・選択変更・再消費等の6試験が成功。既存ドライバは変更せず、実動での修正確認は未達。後続の会期・世代交代を待たず、以後は1件目の受理段階ごとに検証する。証跡 ../evidence/resume9/single/{replay-fees.py,red-fees.log,green-fees.log,paid07.sha256} 。

#### 初回Jobのみの再検査結果

f4ce3e429b の2 RFCを作業ブランチに統合。2af0e9216b の検査コードで paid07 の保存点を再照合し、1件の起動前検査を実施。6件の権限・配信役の入力を実バイナリが読取、署名・送信0。関連202件、TB1回帰808件（統合側で終了0を確認）。追加の原資照合は保存された4観測者の当初配賦21入力が一致。片方の残高不足、共有出力、観測の不一致、保護対象を含む追加4件を含め対象61件成功。試験集合は重複する。

Agent Graph は単独実動の PREFLIGHT で BLOCKED。今回の検査は過去の配賦記録の検査に限定。稼働時の1件分の役務・担保・容量・資金の原子的予約とworker起動は未接続。次はこの接続を検査し、単独Jobの初回EXEC・Claim・G14完全再実行とFinal実受理を確認。後続Job・交代・受賞・決済は別枠で追跡し、公開4台・独立乱数方式の実証は未達。証跡 ../evidence/resume9/single/paid07-only/{verified.json,recheck.json,one-cli.log,provider.log,allocation.json,targeted.log,tb1-integrated.log,tb1-integrated.exit,scope.log} 。

#### 単独会期の起動処理（RFC-0020 初回Final）

新規の隔離専用 isolated-first-final-v1 を設け、元の上限内のSmolLM2-1.7B 1件だけを試験する。準備3,000秒、全体7,200秒、8台、要求最大3件、専用費目見積5,554,025 sompi、通常署名・元の全期限を維持。入力、見積、nonceは1件。既存の初期配賦49出力のうち20用途と配信1用途だけを起動時に再照合し、予備21出力は保護する。別のJobは作成しない。旧会期の権限は再使用しない。

[監督と停止](scripts/ops/testnet12_tb1_edge_worker/README.md) に従い配信役・候補3席・Final・受賞担当を先に検査し、生成者を最後に起動する。補助役の検査と原資の一括引渡しは通常validatorの予約実証と別判定。原資競合、起動中断、受理子の切替、5段階の受理保存を検査。単独Jobの完了で連続運転や公開合格を認めない。

#### 初回JobのEXEC受理とPANEL境界の診断（2026-12-26 JST）

69a5c2ebe3、MSKPDV09 isolated-first-final-v1、実行物 cada652405。first08 は新規1件のみ、8台の共同ReadyをBlue 527・DAA 263で確認。配信を含む21入力、7プロセス。EXECはBlue 551に収録、552・275で受理。EXEC証明書は561に収録、562・280で受理。異なるIDの登録用とslot用の試行記録は同じclose・証明書。後者を含む両記録の保存後0.426〜4.918秒で5回の空許可要求。Originalの保存も落選記録もないままPANELのBlue 568直前で停止。8台の終了コード0、監督下7プロセス停止。Claim以降の成功、当落、推論完了は判定しない。

証跡 ../evidence/resume9/first08/{verified.json,supervisor-pins.json,reg.log,driver-tests.log,preflight2.log,live.log,timeline.json,retain.log} と ../first08/isolated-316-cada/runtime/drive/ 。共同ReadyとEXECの保存点は停止後の再検査で一致。SHA256 はそれぞれ cfca696ae19d606d6655b6eaddf1301a2d58d332e57358444d950339b8e47e59、f79422684692263341ecf6edde95bd261090172b00fe67aa784531e509662172。保存点からの稼働・署名再開権なし。

[単独の隔離制御](scripts/ops/testnet12_tb1_trial_pair.py) は対象のEXEC・PANELに対する証明書を受理子と照合した後にそれぞれOriginal・G14を、G14受理後にFinalを待つ。空許可だけを各段階で最長120秒保留し、全体の上限内で打切る。非空候補、ROLE、既定の予約と厳密な境界は元の選択規則を維持。親移動・落選・監督失敗・上限で停止。合意時計・原期限・選出・二件契約の変更なし。保存点で旧制御の空許可への遷移と変更後の打切りを再現（../evidence/resume9/first09/boundary.log）。公開の実時間での活性は未証明。

公開RC3は00時35分の4台の同一選択点でBlue 138399・DAA 35758。初回復旧未成立、原資309298785553 sompi・784670単位不足。通常の先行条件での候補下限DAA 36051は成立保証なし。読取専用、証跡 ../evidence/resume9/public4/clock.json 。

対象のTB1回帰825件が123.335秒で成功（../evidence/resume9/first09/reg.log）。遅延・出力欠落・受理子改変・他のclose・親移動・監督停止・予算再設定禁止・ROLEとの競合を含む。

#### 初回Jobの公開処理を再検査（2026-12-26 JST）

a7d8a830c5、first09、MSKPDV09 isolated-first-final-v1、同一実行物。親105件、日程80件、起動前検査を通過。新規会期の8台で共同Ready（Blue 524・DAA 261）、EXEC（552・275）受理。両保存点の再検査一致。証跡 ../evidence/resume9/first09/{verified.json,supervisor-pins.json,retain.log,timeline.json,live.log}、../first09/isolated-316-cada/runtime/drive/ 。前回と同じく短期凍結を559で受理した後、6件の空許可を経て公開バッチを566で収録。567で受理し、同時に証明書収録。証明書の受理前にPANELの568が到来。生成者の paid_window_expired で採掘前に停止。8台正常終了。旧版の採掘処理の成否は依然不明。

初回日程のEXEC・PANELで、正規のcloseの受理・選択深さ3・DAA深さ1・親の公開開始DAA到達をすべて満たし、候補が期限内で空のときだけ、隔離制御で公開処理を待つ。各公開段階の合計待機を最長120秒、会期の当初上限内に限定。受理子、通常の非空選択、固定枠を保留しない。公開票や手数料の生成可否は従来のworkerとvalidatorが判定。EXEC保存点2件で旧版の空許可と修正後の停止を再現し、署名・送信0（../evidence/resume9/first10/{boundary.log,publication.log}）。旧会期の権限の再使用なし。

TB1回帰827件、123.452秒で成功。公開開始前、深さ不足、期限、受理子、応答欠落も検査（../evidence/resume9/first10/reg.log）。

#### 自然当選・単独Claim受理とG14の起動不備（2026-12-26 JST）

332a81153f、MSKPDV09 isolated-first-final-v1、実行物 cada652405。TB1回帰827件、各監督105件、日程80ケース。first10 では短期凍結556、公開558、証明書559を収録し560で証明書受理。試行記録後20.919秒で自然落選。登録閾値・Ticket・試行記録・落選記録を照合し、再抽選なしで終了。first11 は元の条件内で別のgenesis・原資・鍵・Jobを用意。後続Job・世代交代なし。自然当選し、同一Claim 103a9057729d82da9509ef62c7013321c97f14612cefa04aa6d2e3426c03bd2412ba12cfe2300a4c17a3558064bb67fb9d95f4eebb1f48d636871e286a16720b のOriginal（Blue 561収録、562・DAA 280受理）とPANEL（568収録、569・284受理）、PANEL証明書（575収録、576・287受理）を確認。共同ReadyからPANELの4保存点を停止後に再照合。両会期とも8台の終了コード0。証跡 ../evidence/resume9/{first10,first11}/{timeline.json,retain.log,supervisor-pins.json,verified.json} と ../evidence/resume9/first11/{Original,PANEL}.checkpoint 。

G14選出席の一時ファイル生成でENOENT。3候補とも出力ファイルの親だけ用意し、paid_hex64.rs が使用する再実行用ディレクトリが未作成だった。実推論後の比較・承認・Finalは未実施。隔離監督で候補別の再実行とCourt領域を事前作成し、実際の作成・書込み・同期・除去、所有者・権限・差替えを確認。旧会期のパスと署名は再使用せず、同じ3席の入力を一時領域へ写像して再現確認（../evidence/resume9/first12/paths.log）。公開改定、決済、独立ラウンドの発効なし。

起動前に保存先の欠落・共用・置換・リンク・権限・同期失敗を検出する回帰を含む833件が126.412秒で成功（../evidence/resume9/first12/reg.log）。

#### 1件目の有償JobでFinal実受理（2026-12-26 JST）

[単独Jobの実証と8条件の判定](docs/maintenance/t12-first-final-20261226.md)。99705debed、first12は自然落選、別会期first13は8台でClaim・G14・Finalに到達。初回到達の判定に後続Jobを要求しない。監督・空許可の調整は隔離専用。公開判定と全体のISOLATED_VERIFYは未完。旧Wasm生成物の可逆圧縮と古い未使用ビルド中間物2,299件の整理を実施。12月18日以降の生成物と依存を保護し、整理直前24,391,184,384 Bから25,560,367,104 Bへ回復。証跡 ../evidence/resume9/first12/{cache.log,retired-manifest.json,reclaim.log}。会期後の空きは約24.0 GB。次回の新規会期前に保存余力を再判定する。

#### 初回Final後の再検証（2026-12-26 JST）

RFC-0008・0020の初回判定は1件目の有償Jobの選出席による完全再実行と承認、同一ClaimのFinal受理で確定する。再検証では[保全済みの6保存点と同じ選択点の合意・会計記録](docs/maintenance/t12-first-final-20261226.md#post-final)から開始する。検査コードcce92f6aa6、既存隔離版cada652405。8台の停止DB複製の復元、3台のgenesis同期、4台のFinal保存行の照合に成功した。実reorg、稼働再開、継続運転の受賞・成熟・決済、後継Jobと世代交代、公開4台でのFinalは別個に判定する。

## 2026-12-25　TB1独立ラウンドの直接検査

- 起点 48f4d1ddf5、専用枝 codex/tb1-independent-rounds。[設計](docs/rfc/0006-tb1-randomness-and-release.md#independent-rounds)と[受入条件](docs/rfc/0020-devnet-release-and-migration.md#tb1-direct-round)。既存のFastFinal600部品を利用する合成試験。公開・隔離ノードの起動条件、合意コード、原期限に変更なし。
- 完全checkoutでの再現コマンドは `cargo test --locked -p kaspa-consensus-core --example tb1-direct-round` と `cargo run --locked -p kaspa-consensus-core --example tb1-direct-round -- 1000000`。この作業ではCargo再ビルドを避け、cada652405の既存Macライブラリを使用。起点までRustとCargoの差分なし。rustc 1.93.0で例とテストのみをリンク。証跡は隣接の `../tb1-direct-evidence/{check.py,manifest.json,tests.log,bench.py,bench.log,sample.json}`。
- テスト3件合格。通番範囲、先行回なしの直接検査、102で公開2席に制限し同じ鍵構成の103を独立に復元。EXECとPANELで各4通りの3席復元、各6通りの2席未成立、誤用途・重複・不正署名・別freezeを検査。CLI不正入力5件は終了2。
- Mac arm64、各10プロセス、順序を混ぜて起動込みの中央値は第1回40.816 ms、第7回39.063 ms、第100万回39.023 ms。所要時間にコンパイル・実ネットワークは含まない。先行回0。実際の任期権限・公開時刻は合成試験の対象外。
- 未実施は新profileの選択台帳への接続、先読みの容量・原資の原子受付、保存点A〜H、複数ノードの障害・再編・継続運転、独立審査、発効。稼働中の会期に差分を適用しない。

2026-12-25 paid05（48f4d1ddf5、実行物cada652405）初回Joint Ready Blue 525、DAA 262。provider起動前の固定間隔検査を元の承認済み期限285・619で修正。通常316維持。8台終了0、worker起動0、Claim・G14・Final未達。resume8/paid05/{paid05.log,replay.json,reg.log}。

### 2026-12-25　独立ラウンドの通常入口（隔離候補）

84d12415b0 の直接検査から、RFC-0006 の隔離用対応へ移行。T01 任期の署名と先行準備は resident_authority → fast_cycle → fast_vss::advance → fast_worker、T03 受付は jobs → fast_job_window → project_offer → bind、T05 復元は fast_jobs/validation と fast_vss/validation。EXECは collection → execution、PANELは Original → review → release → minimal_review_randomness。既存の費用・Court保護、役務のサービス・証拠期限を維持。第103回への飛越、旧署名domain、境界、重複、空Job、復元とundoを含む回帰を実施。T07分散運転、T08公開、T10独立審査は別判定。証跡は隣接 evidence/independent* に固定する。

#### 独立回の予約・再開の再検証

967cebb00d の隔離互換確認では Blue 83 / DAA 41 で既存4台の再起動と新規4台が同一点、PALW・UTXO・配賦一致、全台終了0。証跡は ../evidence/compat-ir/restart-diagnostic。既存契約の空の会期に限定し、独立回の分散成立とは分ける。拡張回帰でFinal観測の識別子後半の取りこぼし3件を検出したため、全64バイトで観測する。

次の固定版でT01は第100万回への直接遷移とundo、署名付き第102回の片側未成立と第103回の両Ready、4プロセスの局所VSS交換を検査。T03では既存Job・reviewを先に処理し、未到着packetを各用途 public 80、Ready 16 の上限まで予約、終了時は実保持量だけを課す。PANELは初回可能点で同じOriginalに一度だけ固定。残件は採択済み隔離profile・役務署名による実ノード分散検証と有償Claimから決済・後継まで。未発効。

### 2026-12-25　独立ラウンド隔離候補の証跡

固定した運転用sourceは `cd4b2796988127e2eab9d98e37d4c2734767d925`。正本はRFC-0006・ADR-0006の未発効の隔離比較とRFC-0020。PLANS記載の既存有償会期とは別。非公開のローカル証跡はこのworktreeの親から `evidence/independent-cd4b279698/` を参照。Agent Graphの継続記録は同所 `graph.jsonl`、設定・原点・SHA256・同一点・測定記録は `manifest.json`、ツールとノードの区別は `native/output.json`。履歴は `resume8/paid05/graph.jsonl` から継承した。

- T01。通常の選択状態のfixtureで第100万回の直接開始とundo、102片側失敗から103両Ready、同一点・期限・重複・改変拒否。別の4プロセスで3/4公開、2/4停止、遅着拒否と各用途の一致を確認。初期役務は試験用、通信はローカル。実台帳の新契約受理、実時間の遅延・再編や連続運転は未実証。
- T02・T03。旧版restart、原期限と保護枠、予約残量、Job受付窓を検査。失効全世代からの再授権、実有償Jobの原子受付と終了後の解放は未達。
- T04〜T06・T09。統合703、拡張199、決済246、保存済みT12のオフライン再生6、別途genesis・移行・資源検査。フィルタ別の重複があり件数は合算しない。市場の独立負荷2件は未実施。追加249件中3件で従来の報酬検査が203行で中断。主試験モジュールで区切り、分割後のコードと難易度設定2箇所を検査する変更を試験専用版で別途確認する。ノードとCLIは上記固定版を維持。
- 実ノードT05。devnet-1 private clock、既存MSKPDV09、無支出。4台の再起動と新規4台で選択点・PALW・UTXO・配賦を確認。停止記録は `../evidence/compat-ir2/stopped.json` と `../evidence/compat-ir2/restart-diagnostic/stopped.json`。このDBは互換診断用に保全し署名会期へ転用しない。
- T07・T08・T10・T11。MinimalGC2の採択済み隔離descriptor、実親と一致するP2・bootstrap、4席のowner・workerによる版2の任期同意、固定版独立監査が必要。既存有償workerは別版を固定している。署名・有償運転の前に新しい専用会期で再検査。実Claim、G14、該当GC2、Final・自然受賞・成熟・決済・後継は未計測。公開発効、配布版、公開4台の照合は未実施。
- 復帰手順。未配備なので公開側は切替不要。元の会期別DB・契約・署名journalを混ぜない。再現時は上記commitとlock・toolchain・埋込commit・digestを照合し、別の隔離genesis・専用鍵を使う。既存契約は原受付版で再生し、未発効の版2を旧DBへ持ち込まない。

#### 2026-12-25　監査差戻しとOriginal手数料の契約照合

3759eb5951 の追加回帰は248件成功、専用子プロセス1件除外。cd4b279698 の読み取り専用監査で、独立回で異なる任期の親と凍結キューの親をOriginal見積時に常に同一とみなす不一致を発見。この版は有償候補として保留。見積・署名準備・再読で使うfunding::quoteを登録済みの版別照合に集約し、funding indexから得るJob IDとslotを照合。T03・T05として実行版と旧版で元の親、登録集合、資金予約、役務世代、slotの取り違えを検査。支出前の照合fixtureだけで有償送信やPANEL成立を合格にしない。独立方式の実台帳・T10・公開の未達条件は継続。

#### 2026-12-25 22時　独立回の修正後再検証

固定した実行版は `1b111c815d4b3a9dfed477a126e7760c1cd8f570`（Mac arm64隔離用）。下記の結果記録のみの差分を実行版に数えない。ローカルの [判定表](../evidence/independent-1b111c815d/report.md)・[Graph journal](../evidence/independent-1b111c815d/graph.jsonl)・[manifest](../evidence/independent-1b111c815d/manifest.json)・[監査記録](../evidence/independent-1b111c815d/audit.md) を参照。確認コマンドは `python3 -B ../evidence/independent-1b111c815d/verify.py`。

- 原因は独立回のOriginal手数料見積でキューの親を無条件に使ったこと。両契約の保存状態を入力して旧判定の拒否を再現。共通照合に置換し、同じ監査者が指摘解消を確認。実払い後のPANEL・復元は未検証。
- 独立回の対象フィルタ6件、統合704件、拡張199件、追加248件、決済246件、保存したT12台帳の再読6件が成功。重複と除外内訳はmanifestに記載。第100万回への直接開始、片側失敗と後続Ready、4プロセスでのVSS交換は試験用の任期が前提。
- 別途、MSKPDV09既存契約で無支出4台・再起動4台と新規4台のBlue 83、DAA 41、選択点・PALW・UTXO・配賦が一致。全台終了0。ノードSHA256 `f7459aa8eacc4210306a1972a6fd66949d50bed3487ef740fc5f933efb70d7ba`。
- ISOLATED_VERIFY → BLOCKED。発効設定の表示検査で基底P2不在による拒否を確認。隔離genesis対応の採択済みP2・bootstrap・MinimalGC2、役務版2の各席同意が必要。新方式の実有償Jobから後継、全役務失効後の復旧、独立最終監査と公開条件は未達。新方式の公開切替なし。

#### 独立回の署名前容量検査と同意回帰（隔離のみ）

1b111c815dでは署名前の原資・共通資源検査に通っても、任期自身の記録で残量が初回準備の下限を割り、advanceが全回を見送る場合があった。RFC-0006に署名前の必要条件を記載。通常のholderによる提案と署名の両入口からfast_cycle::preflight_unsignedを通す。版2だけに適用し、発効・履歴再生・既存会計は維持する。固定後は符号化実量と境界（下限と1バイト不足）、undo/redo、照会内訳、選択済み役務fixtureからの新旧各8署名と元期限、既存の合意・決済回帰を確認する。実ノードの採択資料と同意は独立に必要。

#### 2026-12-25 22時30分　独立ラウンドの署名前検査

固定実行版 `38661d69684b95e22d64564bcb4e66db655659e0`（Mac arm64隔離用）。文書と[未署名CLI回帰](scripts/drills/tb1_independent_lease.py)の追加はバイナリを変更しない。[合否と再開条件](../evidence/independent-38661d6968/report.md)・[Graph](../evidence/independent-38661d6968/graph.jsonl)・[SHA256](../evidence/independent-38661d6968/manifest.json)・[独立監査](../evidence/independent-38661d6968/audit.md)。

- P0-1　独立回を含む対象9件成功。P0-2　選択役務fixtureで所有者・稼働鍵の新旧各8署名と期限を検査。全世代失効からの実復旧は未確認。
- P0-3　署名前の容量下限1,229,442 B（当該fixture）、1 B不足の拒否、prepare、undo/redo、内訳一致。CLI17件で4席が同じ契約を導出。統合704件、拡張202件、追加248件、決済246件、T12保存台帳6件成功。件数に重複あり。
- ISOLATED_VERIFY → BLOCKED。採択済み基底P2・bootstrap・MinimalGC2と4席の正規同意が必要。実Job・Claim・G14・Final・決済・後継と公開発効は未達。実ノードのUTXO・SCHEDULE、署名交換、担保拘束を含む最終監査は未実施。
- 証跡照合は `python3 -B ../evidence/independent-38661d6968/verify.py`。CLI回帰は `python3 -B scripts/drills/tb1_independent_lease.py ../evidence/independent-38661d6968/native/bin/misaka`。合成入力を使い、署名・送信しない。

### 2026-12-26　独立ラウンドと初回Finalの統合確認

a80008af22 の独立回と b38af94906 の初回1件の実行・証跡を統合。独立回の新規契約は隔離専用。実行物38661d6968とRustソース、Cargo入力を照合して再使用し、標準G14の既存Finalに対するDB再起動と新規同期を検査する。合意上の原期限・genesis・資産・旧署名を変更せず、新方式での新規受付と旧方式の再生は別々に判定する。主記録は LLMarket の時系列を維持し、独立回分岐の旧Graphは分岐側と上記証跡に保持する。

#### 同期中断後に保存済み本文からvirtualを復元する（2026-12-26 JST）

- 隔離の旧契約 first13 を独立回対応の実行物38661d6968で再検査。停止DBの複製8台、同期元と新規3台から旧Finalの受理・Court表・資産・決済時計を照合し、既存実行物と一致。新規独立契約を発効させない。
- 別の初期同期で使い捨て受信側1台をvirtual DAA 247で強制終了。残る3台のFinalを確認。同じDBの再起動ではBlue 580の本文が存在しても選択点が495に残った。接続中の二度の観測と240秒の診断上限まで進行なし。記録は ../evidence/resume9/integration14/interrupted1 。
- 実装上、body_processor は本文と先端集合を保存し、virtual_processor の処理は揮発性キューで待つ。既知の本文の再通知は次の処理を保証しない。起動時に既存履歴だけを対象に、pruning復旧処理後かつimport安定時の本文先端とvirtual親の不一致を一度照合する。通常のresolve_virtualを使い、選択・署名・合意・原期限・報酬規則は変更しない。
- 固定版で停止済みの同一DBを複製し、新規受信・採掘・署名なしで受理子、選択親とroot、全受理群、UTXO、Final記録と決済時計を照合。その後、隔離で新規の同期中断を再試験する。独立回の有償発効、実reorg、公開運用は別判定。

[同期中断の修正結果](docs/maintenance/t12-tb1-recovery-20261226.md)。1d2879f3d3の隔離実行物で旧版の停止点Blue 495からピアなしで580へ復元。別途、同一の選択点・virtual DAA 247で4台目を停止し、再接続前に同じFinalに到達。通常8台の再起動と新規3台IBD、既存受理・原資・Court行・成熟時計の一致を確認した。Python回帰177件。再検査用コードd0e0795726。公開G1未採択、全体ISOLATED_VERIFYは未完。

### 2026-12-26　初回Jobの独立再検査

[初回Finalの検証順序](docs/maintenance/testnet12-final-sessions.md)に変更。[検査と証跡](docs/maintenance/t12-first-final-20261226.md)の版c1a8282f72で共同ReadyからFinalの6保存点・5段階のworker・受理群を照合。PANELまでの再検査で後続参照0。実測コピーの不整合40件を拒否。Graph admission15 は ISOLATED_VERIFY → BLOCKED。旧契約での初回到達と、新規独立回の有償受付、全世代失効からの復旧、validatorの全資源原子予約、実reorgと決済、独立監査を別判定に維持する。公開G1の条件採択前に診断値で署名しない。

### 独立回の検証枠をJob受付で確保（2026-12-26、隔離用）

- 判定根拠はRFC-0006とADR-0006の隔離版2、RFC-0014・0020。署名した入力の締切後に到着するケース、候補を固定できてもPANELとGateCの期間が存在しないケース、未着手の2件が同じ空き数を参照するケースを追う。
- 生成前のholder、署名前のpreflight_unsigned、通常のverify_admission → check_initial_stock_parts → bind、EXEC build、保存履歴check_offerを照合する。候補DAAとPANEL公開開始とGateC証明書上限を区別する。手数料口座の未結合予約とWorkの実稼働を同じ上限で扱い、受賞・Court・決済と分離する。
- 固定版で、同時上限、引継ぎ中断、期限等号、旧契約、既存Ready・資産・保存点・IBDを検査する。実署名済み新規JobとT03全経路の実証は各前提成立時に別判定。

### 単独Jobの受付・復元の検証結果（2026-12-26 JST）

- 隔離版の実装23624a2cfd、復元と固定実行物69fc16fbb1、試験のみの修正e1b16825c0。[初回Finalの証跡と再検査手順](docs/maintenance/t12-first-final-20261226.md#初回jobの検証枠と復元時の期限2026-12-26隔離版)を参照。旧版でも再現した11件を切り分け、通常600件、履歴6件、重複しないbootstrap 1件が成功。署名なしの隔離ノードで8台復元と4台同期を実測。証跡128件の目録は `../evidence/resume9/atomic16/proof.sha256`、SHA256 `d8aa9276c6164c6652581ec18cde80d3ac05dd453ed36414487e235bd1b9ad63`。
- 次の確認は通常受付での複数Job競合、片方だけが不足した場合の予約不変性と書込中断、実reorgと全失効復旧。初回Finalの成否判定は引き続き1件単位。独立回の新規有償実動、公開初回復旧・公開Final、経済成熟・決済、独立監査は未達。

### 独立回の手数料入力の競合・解放・再読（2026-12-26、隔離）

- RFC-0012 §3.6・ADR-0012、RFC-0014・0019・0020。選択親での署名前と署名済み検査 → 通常のFastJob bind直前 → 検証費とOriginalの確定・解放 → 保存索引とdelta復元の照合。公開版と原本管理・期限の変更なし。
- 選択状態の同じ入力を両用途で競合させる。旧Jobの履歴が後続の拘束を上書きしないこと、未支出額と支払者、期限等号、解放前と解放後、Job ID順序、支払済み入力、元の索引が欠けた場合を確認する。独立回の新規署名実動と旧契約の復元実動は別に判定する。

- 2026-12-26 05時台の[初回の全21入力と解放済み検証費の再読](docs/maintenance/t12-first-final-20261226.md#初回の全21入力と解放済み検証費の再読2026-12-26-jst)。固定実装19aecb932a、読取専用検査589e1cf8f0。Rust754件・対象Python22件。隔離first13は初回Finalの使用16件、未使用5件を4台で直接照合。独立回の検証費の競合と解放を確認。次は署名済みJobの全受付・書込中断、全世代失効と実reorgの確認。公開の初回復旧はG1採択と原資・容量が前提。証跡は `../evidence/resume9/atomic17/` と `../evidence/resume9/public15/clock.json`。
