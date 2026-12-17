# Testnet12 同時当選・DAG合流

## 12月13日 06:01 JST　複数leaseの同時観測

[観測ツール](../../scripts/drills/testnet12_dag_parallel.py)で `--capture-cycle LEASE SEQUENCE --profile-wide --outcomes` に、異なる4〜8台のローカルwRPCポートをそれぞれ `--rpc-port PORT` で指定する。追加の `--merge-sources` は側枝の元本文、`--final-mass` は署名済みFinalと子による受理の照合に使う。元会期の再掲載と個別Minerのログは従来の単一leaseモードで比較する。

- [RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md)に従い、照会したleaseに加えて全体索引で見つかったleaseを同じ先端で再照会する。空き、EXECに割り当てた枠と未登録の枠、Original、Final、Court、認証、発行額、生成枠を分ける。登録のない他のleaseは列挙しない。
- 仕事と認証は元の支持先別に集計する。索引の欠落、選択状態の変化、別leaseとの二重計上があれば全体の結果を確定しない。集計に出る側枝参照数は合流の成功件数に含めない。
- [Python 134件成功](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-frame1/observations/report.json)。[固定版の隔離準備試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/../../paired-verification-747cba3c3/offline-results2.log) は23・25・11・12・8・9件成功。最初の3群は前記134件と重複する。初回に欠落したQwen比較入力は同一commitの保存資料から補った。Qwenの新規実行は行っていない。
- [過去の未使用試験バイナリ6本](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-frame1/reversible/older.jsonl) は元のパスを保って圧縮し、ファイル属性、署名とSHA-256を照合した。空き30,402,170,880→31,768,666,112 bytes。DB・鍵・署名履歴は変更していない。
- [固定版の優先回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-frame1/run.py) はコンパイル中。成功時のみ[全回帰と通常・隔離ビルド](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/../../paired-verification-747cba3c3/continue_native.py)へ引き継ぐ。起動枠の消費と公開操作は行わない。

### 600秒区間に必要な搬送枠

[既存の容量記録](../evidence/palw/testnet12-dag-court-pressure-27360-28080.json)を[再計算](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-frame1/pressure/cycle-512.json)した。旧Testnet12のDAA 27360以上28080未満、ヘッダー時刻で完結した191区間が対象。各位置で計測済みの負荷にTB1と送金2件を加え、512トークンのFinal一組か先行Courtの搬送一組を追加する仮定。1位置を両方には使わない。

| 毎区間のFinal需要 | Finalだけで枠不足の区間 | 同数の先行Court搬送を加えて枠不足の区間 |
|---:|---:|---:|
| 2 | 0 / 191 | 1 / 191 |
| 4 | 1 / 191 | 149 / 191 |
| 8 | 149 / 191 | 191 / 191 |
| 16 | 191 / 191 | 191 / 191 |
| 32 | 191 / 191 | 191 / 191 |

この仮定で利用できたのは1,440位置中1,176位置。6,209トークンから6,210に変えるとtransient Massが16増え、同じ仮定でFinalを追加できる位置がゼロになった。モデル固有の上限ではない。実運転では各位置で元の署名済み取引と予約を照合する。先行Courtを押し出さず、受付不能は理由を記録する。並列検証の高速化だけでは不足した掲載位置を補えない。

## 12月13日 05:55 JST　補助の受領証と試験用支払いの分離

**12月13日 05:55 JST　公開保留。** 2 Job用の先行版 `a30201e2f` は回帰の途中で停止。8ノードの追加会期は未予約・未起動。 [一括回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/../../paired-verification-a30201e2f/private-regression.log) はCLI 425件成功、1件既定除外。Nodeは既知12件のうち10件を通過後、T-N1の正直なClaimの支払い試験で席3の入力を解決できず、終了時にDB参照が残り中断した。残りの1件は未実行。[監督](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/../../paired-verification-a30201e2f/advance.log) は全体合格を確認できず起動を拒否した。

補助の受領証送信が直前に記録されている。[通常Panel](../../kaspad/src/palw_panel/collector.rs) は同じscriptの空き出力を探す。従来の試験は同じscriptの別出力で準備証明を払い、合流後の釣銭を未照合で使用した。元ログは競合した入力のIDを記録していないため、直接の消費者は未確定。

[固定版](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-frame1/pin.json) は `744a07126` に試験用Rust 3ファイルのみ追加。試験支払いを別鍵に分け、席の役務署名を維持する。元出力内で通常・補助の支払枠を分ける。各掲載と次のUTXOを照合し、再読込時は専用釣銭を優先する。試験失敗でもサービス終了を待ち、元のエラーを返す。合意と通常Panelは変更なし。固定版での結果は未確定。

## 12月13日 05:46 JST　通常Minerと共有枠の固定版検証

[隔離検証版 744a07126](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/pin.json) の [7パッケージ型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/check-result.json) は418.44秒。[Rust対象回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/verified.json) は6パッケージで110件成功、失敗0件。内訳はConsensus 22、Core 17、Mining 4、PQ validator 4、RPC 5、Node 58。既定で除外される [GHOSTDAG表生成](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/ghostdag-generator.log) も同じバイナリで別に実行し成功した。先行版 [a87bf7858 の102件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-fit2/verified.json) は重複する。中間ログを含む3件を認識できなかった集計を修正し、原ログと各パッケージの成功件数を照合した。

- 通常の実装を呼ぶ回帰で、同時候補の順序反転、同一親での競合解消、他者のJobが混在する2・4・8・16・32件の候補列、全体索引とleaseの不一致を調べた。処理順の試験件数を自然当選数にしない。
- [Python対象133件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/observations2/report.json) と [容量関連の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/pressure/tests.log) は一部重複する。後者は保存済みの旧台帳を用いた試算である。[Linux用差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/linux/delta.sha256) は a5dfd5d4b から9ファイル。通常Linuxビルド、移行と復旧はこの版では未実施。
- 終了後、[再生成できる中間物](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/retired-libs.json) の使用状況を調べて整理した。[試験実行ファイル6本](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/reversible/pack.log) は圧縮して展開後のSHA-256を確認した。空き27,750,051,840から31,325,954,048 bytes。次の起動時には再測定する。
- **未実証**　5規模の同時自然当選、4台の新規GC2合流、支持先別の認証仕事・受賞・生成権の一回性、未処理Courtとの併走、別EXECへの実推論開始間隔。2 Job用 a30201e2f の監督は継続し、この変更を混ぜない。

## 12月13日 05:15 JST　同じ親での競合と複数Minerの処理順

**実ノードでの同時当選は2・4・8・16・32件の全規模が未実証。** 先行2 Jobの試験とは別に、次の通常経路を検証する。どちらの版でも [RFC-0015](../rfc/0015-dag-blocks-and-settlement.md) のSecurityParent、同じ仕事の重複排除、支持したAnchorごとの加算、報酬・生成権の発行条件を維持する。別の枝のFinalは元契約が許す再掲載を使う。1ブロックで複数のprimary markerを一括適用する仕組みは導入していない。

| 固定版 | 入口と変更 | 確認方法 |
|---|---|---|
| [a87bf7858](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-fit2/pin.json) | [Final候補](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs)の3入力を毎回照合する。同じ親でも他の未確定支出、担保、使用済み入力に阻まれた場合、独立した候補へ順番を渡す。[承認検査](../../consensus/core/src/palw_fast_worker_v1/minimal_review.rs)を履歴本体の読込みより先に行う | 元の署名・3入力、送信予算、競合解消後の復元、承認未成立・破損時の動作 |
| [744a07126](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/pin.json) | [通常Miner](../../misaka/palw/remote/src/tb1_exposure/minimal_producer.rs)の三者署名と所有者鍵を検証し、自分のEXEC割当済みJobをIDで巡回する。1回の処理で新規推論は最大1件。既存のプロセス別・資料保存先別の同時書込み制限を維持 | 件数別の他者混在、ページ変更、所有者不一致、署名・費用・保持上限、再開の確認。別プロセスの実推論の重なりを測る |
| 同上 | [周期RPC](../../rpc/service/src/resident_observation.rs)から受付と同一の[全体索引](../../consensus/core/src/palw_state_v2/fast_jobs/collection.rs)を照合 | `--capture-cycle` の `profileOccupancy` で総数・他lease件数・残り件数を確認する。欠測はnull、上限超過や部分列の不一致はエラー。未使用数だけで追加Jobの受付を認めない |

[停止後の照合](../../scripts/drills/testnet12_dag_miner.py)は `--capture-miners` に指定した保存先の `award-report.json` があれば、観測時の接頭部分と最終ログを照合し、同じ普通のMiner、同一boot、別EXECでの2件の開始時刻を再計算する。旧報告にMiner・EXECがなくても生ログと予約で確認する。結果は `replayedPair`。報告がない場合は診断だけを返す。どちらも独立の合格認定に使わない。

[Python回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/observations2/report.json)は133件成功。[旧会期](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-owners1/observations2/miner.json)の実測は1件の自然落選、同時推論0 ns。旧A/B試験データでは同じEXEC内の複数slotで後継周期を測れたため、異なるEXECを使うように修正した。モデルの組をまたぐ同じslotの再使用を拒否し、同一EXEC内では最初の推論開始だけを周期計測に使う。実動の600秒と複数モデルの合格は未計上。

[過去の2版の試験実行ファイル4本](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-fit2/reversible/old2.jsonl)は不使用、SHA-256、署名、属性を確認して同一パスのまま圧縮した。処理前の空き29,693,661,184 bytes、終了時30,471,516,160 bytes。並行ビルド分を含む。

## 12月13日 04:50 JST　4台の搬送元照合と通常holderの資金選択

**同時自然当選から合流までの実証は0/5規模。** 公開Testnet12で[旧形式の8ブロック](../evidence/palw/testnet12-dag-source-control.json)を読んだ。DAA 28940〜28944、異なる4台で同じgenesis・params・観測末尾・元本文・受理順が一致した。受理11件に親coinbase 8件を含む。複数枝を取り込んだ4ブロックに側枝6組があり、4組は受理0件、残り2組から計3件を受理した。既存のheader v2の比較であり、GC2のSecurityParent、同時Claim、認証仕事や報酬の合格件数は増えない。[採取と再照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-sources1/four.json)。

[搬送元の観測](../../scripts/drills/testnet12_dag_sources.py)は [RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md) と [RFC-0020](../rfc/0020-devnet-release-and-migration.md) に従う。`--merge-sources` を下記の `--capture-path`、`--capture-cycle … --outcomes`、またはコホートファイルと4〜8台のポート指定に加える。変更前の観測ファイルも保持する。V2は合流があるページだけをLowで照会し、元本文順・元block・TxID・取引hashを突合する。空の組を含む順序と元位置を集計用SHA-256に含める。各台の合流位置で受理した計8,192件までを照合し、超過時は区間を分ける。これを合意上の容量に使わない。側枝に同じ取引があっても、実際に親から受理した分は側枝の合流に含めない。全3件の掲載元を照合した上で元の署名済みFinalを比較する。

- [固定候補](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/holder-fit1/checked-inputs.json) `a5dfd5d4b` で[7パッケージ型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/holder-fit1/check-result.json)と[Rust 67件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/holder-fit1/verified.json)成功。通常holderは[動的な支払候補](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs)の手数料・釣銭・累計原資・storage Massを照合する。新規Finalは予約済み入力を先に固定し、残りを開示の大きい順に調べて元の署名順に戻す。先頭の少額UTXOで停止する問題を修正した。全組合せの探索は行わないため、異額のUTXOの組合せによっては調達できない。原資・担保・署名の追加は行っていない。
- [Preflight](../../scripts/drills/testnet12_lifecycle_preflight.py)は開閉時と各候補の観測DAAで後継の新規権限の期限を照合する。[旧8席の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/holder-fit1/archived-successor.json)は最大DAA 1462、最短の失効境界1970。前会期の原記録を再検査した。新規会期の権限は起動時に再確認する。
- [Python回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag-sources1/verification2/report.json)は130件成功。先行の129件と重複する。初回は試験内の重複入力の復元忘れとモックの呼出し数の参照先を修正し、全対象を再実行した。[Macの未使用中間物](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/holder-fit1/retired-libs.json)と[試験実行ファイル3本の可逆圧縮](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/holder-fit1/reversible/log2.json)で実空きは29,781,581,824から32,399,634,432 bytesに増えた。旧会期、進行中の別の固定版の資源、DBと鍵は変更していない。

## 12月13日　複数Finalの搬送と周期計測

**実ノードでの同時当選は0/5規模。公開保留。** 隔離検証版 [4bef4adec](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/pin.json) は [元の3取引の見積もり](../../misaka/pq/validator-core/src/palw_carrier.rs) と [常駐Minerの予算検査](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) を接続する。通常送金と競合した場合の [候補選択](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs) は、全件の競合検査を済ませた同一の署名済みFinalに限る。選択親、EVM、他の役務、通常送金の保護枠、依存関係のいずれかが制約になる場合は元の候補を無理に分割しない。受理済みの原期限と過去のjournalを維持する。

[検証入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/checked-inputs.json)はRust・設定差分183ファイルとPython 24ファイル、RFC 4本を照合した。[7パッケージ型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/check-result.json)は424.48秒。[初回のRust実行](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/regression.log)は90件成功、既定で無視される表生成1件。集計器がログを含む3行と無視1件を処理できなかったため、[同じバイナリで再実行](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/verified.json)した。Consensus 22件、Core 13件、Mining 4件、署名部品4件、Node 48件の計91件が成功、対象の失敗・無視は0件。2・4・8・16・32件の認証仕事の合算、競合Anchorと深度の分離はfixtureの結果。通常経路で自然当選した人数には含めない。

Macで[今回の再生成可能な中間物](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/retired-libs.json)を整理し、[試験用の5本](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/reversible)は展開後のSHA-256を照合して圧縮した。実空きは29,565,009,920から33,016,889,344 bytesへ増えた。Linuxでは旧 `bfbeec8b7` の終了、成果物hash、移行記録、未使用を確認して[旧中間物6件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/linux/retired-offline-rlibs.json)を整理し、[実空き](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/linux/retired-offline-after.json) は53,141,487,616から54,516,482,048 bytesになった。

[通常Minerの観測と回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/observed/report.json) はPython 127件成功。旧会期の [再集計](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/final-fit1/observed/miner.json) は実開始1件・自然落選1件・重複時間0。新しい公開履歴の[負荷計算](testnet12-public-capacity-evidence.md#既存courtの同時搬送と複数finalの競合)には既存検査と重複する回帰を含み、件数を合算しない。

- `--capture-miners` の `inferenceOverlap` は同一ホスト・起動世代・EXECで終了を観測した推論のうち、異なる予約が同時実行された最大数と、2件以上の時間の和を記録する。物理的な独立性、同時当選、Finalには別の証跡が要る。
- `intervalsNs` は個別Jobの開始間隔、`byExecutionAnchor` はEXECごとの最初の実開始と差。コホート入力の `starts` では、Claimを持たない試行にも取得できた元の `executionAnchor` を付ける。同一EXECだけの場合や対応が欠ける場合は周期の `within600Seconds` を未測定とする。別枝への切替は、正規の後継関係を確認するまで連続運転に算入しない。
- `--capture-cycle` では4台以上で通常経路の選択と一致した枠を確認する。発行・Court・認証・受賞の実績は別々に数える。元の3取引を選択枝へ再掲載した実績と、別枝のFinalを直接取り込んだ実績を合算しない。

**12月13日 03:32 JST　DAG合流は実ノード0/5規模。公開保留。** 検証版 `86f1bcef4` は元の署名を保ったFinalの再掲載に対応。6パッケージ型検査、Rust対象48件、Python対象125件合格。

[固定した7ファイル](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay3/pin.json)は先行版 `a30201e2f` からの差分。[型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay3/check-result.json)は448.6秒。[Rust回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay3/verified.json)はMining 4件、Node 44件。対象内の失敗・無視0。元の支払取引と別署名・別Mass・別支出を区別し、親切替、期限、再試行と元の署名journalを検査した。[Python回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/pair1/witness/report.json)は複数当選と旧枝の本文比較に模擬RPCを使った。[照合記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay3/checked-inputs.json)は開発中のRust・設定の変更182ファイル、Python 22ファイルとRFC 4本を記録する。別版の回帰件数を合算しない。

[試験用の再生成可能な中間物](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay3/retired-libs.json)の整理で空きは29,984,059,392から31,910,375,424 bytesに増えた。[回帰実行ファイル2本](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay3/reversible)は展開後のSHA-256を確認して圧縮した。12月9日の[旧隔離候補3組](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay3/reversible/old1.jsonl)には同一パスでファイルシステム圧縮を適用し、元のSHA-256・署名・属性を照合。終了時の空きは33,819,242,496 bytes。起動直前に再計測する。

先行する[2 Job候補の一括回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/paired-verification-a30201e2f/private-regression.log)は `a30201e2f` で実行中。過去の失敗・中断12項目、実モデルのメモリ、通常版のビルド、事前検査が揃うまで会期を開始しない。監督処理が既に動いており、重複起動しない。この会期に再掲載修正は含まれない。Linuxの `ec8821b4d` はさらに前の版。最新版の配布・移行試験と区別する。

**12月13日 02:55 JST　隔離版 `a30201e2f` のRust一括検証中。公開保留。** 旧会期 `35932d9e` と別の[追加1回の承認](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/paired-verification-a30201e2f/approval.json)を確認した。予約・起動は未実施。通常運転・時計・制御・容量の事前回帰73件合格。[Rust一括回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/paired-verification-a30201e2f/private-regression.log)、実モデルのメモリ計測、成果物と起動直前の容量照合が残る。2 Jobの連続試験で並列当選や公開時計の性能を認定しない。

検証用Gitで `058d65d3f` にPanel受領証のテスト修正を統合。旧版のCargoロックと参照を確認し、再生成可能な[プロジェクト内の中間物](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/pair1/retired-libs.json)を整理。実空きは25,289,641,984から33,939,869,696 bytesに増えた。起動時は30,969,239,750 bytes以上を再確認する。

**実ノード合格 0 / 5 規模。公開保留。** 2026-12-13 時点。隔離実走 35932d9e は全体上限で終了し、初回の自然落選と後継未開始を記録した。新規 Claim は 0/2 件。使用済みの会期、鍵、割当、原期限を再利用しない。

根拠は [RFC-0004](../rfc/0004-fow1-execution-and-ticket.md)、[0014](../rfc/0014-exec-schedule-and-capacity.md)、[0015](../rfc/0015-dag-blocks-and-settlement.md)、[0020](../rfc/0020-devnet-release-and-migration.md)、[ADR-0015](../adr/0015-dag-awards-and-settlement.md)。公開網の定数・時計・発効条件は変更しない。

## 同時当選時の候補抽出と実測

12月13日、隔離用のRust候補を `058d65d3fdb733ee5ad7e8a91fc15be3ee4e752d` に固定した。検証状況は下表で管理する。実ノードの同時当選は0/5規模。

| 検査 | 結果 |
|---|---|
| 途中版 `9f02ac29e` | 型検査成功、候補の巡回に問題を確認したため回帰ビルドを中断。合格件数に含めない |
| 修正版 `058d65d3f` | Mac隔離版の[6パッケージ型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/check-result.json)成功、298.1秒。[対象Rust回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/verified.json)はconsensus 49・core 135・mining 2・Node 53の計239件成功。対象内の失敗・無視0 |
| Python対象回帰 | 125件成功。DAGとMiner記録17、RFC判定12、取引26、移行5、ROLE 3、EXEC 7、事前検査23、推論時刻9、自律運転監督23。4台のRPCは模擬入力 |
| 旧版 `1c2f9459d` の[通常Miner記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/retained-miner.json) | 推論1回、17.147051秒。TicketがTarget以上で取引なし。後継の実開始・開始間隔は観測なし。新候補の合格実績に算入しない |

旧版 `d6ea29072` の[一括回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/../../../court-verification-d6ea29072/private-regression.log)はNodeで1,291件成功・2件失敗・1件無視。送信順序の検査は `058d65d3f` の対象回帰に含めた。自席の受領証を調べる旧テストは、既存の2経路で保持した受領証を複製する実装に追従していなかった。[旧検査の失敗と修正後の成功](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/q7-guard/result.json)を同じ本体で再現し、[試験だけの差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/collector-overlay/q7.patch)を重ね、両経路の呼出し位置と順序を検査した。旧失敗2件を含む[Panel関連10件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/collector-overlay/tests.log)が合格。1件は239件と重複。新候補で旧版の全試験を再実行した記録ではない。

Rustの固定先は隔離検証Git。開発用worktreeのPythonと試験差分は検証記録のhashで識別する。ビルド前に未使用の旧テスト実行ファイル2本を[個別に可逆圧縮](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/shortlist2/../shortlist-archive)して復元hashを照合し、空きは25,905,872,896から26,809,368,576 bytesになった。検査後に再生成可能な型検査メタデータを整理した。鍵・原台帳・署名journal・旧会期の証跡に変更なし。

[候補抽出](../../consensus/core/src/palw_tb1/qf1_original_carrier/template_packet/shortlist.rs)では、従来と同じ1役務32行の走査内で、Original付録・参照・両役務同意のClaimを突合する。通常の審査は1役務8行、重い検査の上限は既存の32回。各役務の到着順が異なっても同じ組を同じ回に渡す。署名前の候補名で真正性を判断しない。競合候補がある組は、各役務が8行以内なら別の回にまとめて審査する。旧形式の行が混在すれば従来の選択にも回を割く。

[通常のテンプレート](../../consensus/src/pipeline/virtual_processor/processor/template.rs)では準備時の候補を再利用し、送信前に選択状態と取引を再検査する。[MiningManager](../../mining/src/manager.rs)単位の巡回位置を使う。選択DAAの偶奇や進み幅に依存しない。再起動で位置は戻る。32行より後ろの候補、1役務8行超の競合、元のprimaryが他の組を指す場合、連続する入替えや期限切れには処理完了の保証がない。1 blockのprimary marker数を増やしていない。

### 通常Minerと台帳を対応させる

```sh
python3 -B scripts/drills/testnet12_dag_parallel.py --capture-miners "$ORDINARY_WORKERS"
python3 -B scripts/drills/testnet12_dag_parallel.py --capture-cycle "$LEASE" "$SEQUENCE" --outcomes \
  --rpc-port "$PORT0" --rpc-port "$PORT1" --rpc-port "$PORT2" --rpc-port "$PORT3"
```

同じコマンドに `--final-mass` を付けると、通常holderが搬送したMinimal Finalの3取引を選択された子の受理順で照合する。元のEXEC枠、予約、署名scriptと釣銭の形状、支払入力の一回性、TxIDと取引hash、RPC computeと計算値を突合する。`finalMass.groups` にトークン数・compute・transient・取引が宣言したstorageの合計を分けて記録する。storageの再計算には元UTXOが必要。子のない先端は `awaitingChild`、受理元を絞れない重複は集計中止。[過去の公開履歴との比較](testnet12-public-capacity-evidence.md)は新規Finalの収録証明に加算しない。

`--outcomes` を付けると、選択されたEXECから同じ先端までの履歴を一度だけ読み、当該lease・周期の全枠に対してOriginal、承認、Final、Court終端、認証仕事、実発行額、EXEC_TX予算を照合する。未掲載枠は `claim: null` として残る。元の登録と試行ラベルは取得できた場合にMinerの記録と突合し、照合できた項目を個別表示する。署名済み履歴、認証集合、状態root、いずれかのClaimの観測が台間で異なれば集計を中止する。

| 出力 | 読み方 |
|---|---|
| `sideReferences` | 元のOriginalが側枝にある件数。実効合流は本文と受理順を別途検査する |
| `courtWindows`、`courtUnresolved`、`courtVerified`、`courtRefuted` | 当該先端の状態別件数。累計の事件数・通信量は別途計測する |
| `certifiedWeightAtAnchor` | 当該EXECを支持する認証済みの異なる仕事の和。後続深度や他の競合履歴の重みには足さない |
| `issuedSompi`、`execTxSlots` | 後続確認と会計を突合した実発行額と、発行済み予算の状態別合計。未発行のFinalは枠数ゼロ |

[観測側の回帰125件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/pair1/outcomes/report.json)が合格。通常の旧会期の[Miner記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/pair1/outcomes/miner.json)も再読した。複数当選のRPC入力は合成。保管用に[過去の試験実行ファイル5本](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/pair1/reversible)を個別に可逆圧縮し展開後のSHA-256を照合した。既にOS圧縮済みの別の2本は保持した。

2番目のコマンドに `--capture-miners "$ORDINARY_WORKERS"` を追加すると、当該会期の停止済み通常workerの記録と読取り可能な同一先端を照合する。Minerの `job_id` は署名済みEXEC予約を指す。予約・close・slotからofferのJobへ対応付ける。別枝の試行は記録に残し、選択枠へ付け替えない。プロセスと同一起動内の単調時計、観測列、設定hash、CLIの落選時のTicketとTargetを検査する。起動票のバイナリhashは観測元との一致を確認するもので、配布物の検証は別途必要。署名やDB操作は行わない。

`minimal-resident-cycle-v1` はleaseの全offer、凍結列、Ready、EXECの各枠、Original未観測の枠を4〜8台で比較する。`sizesAboveContractLimit` は当該profile・周期の総Job上限だけで除外できる規模。別leaseの消費、[既存の審査上限](../../consensus/core/src/palw_state_v2/minimal_review/admission.rs)、共有Mass、Court予約、自然当選があるため、列挙外の規模であっても成立を保証しない。観測RPCの上限は64件。実際の運転で使う署名済み値を読み、テスト用定数を公開既定に転用しない。

## 12月13日 02:08 JST　固定版の照合

Mac用の隔離検証Gitで `ae7e0bfa4fc7679ffa0b1e061325f711b9697537` を固定した。開発用worktreeの文書とPythonの差分はこのRust commitに含めず、実行した計測器とテストのhashを[検証記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/verified.json)に残した。

| 対象 | 結果 | 証跡 |
|---|---|---|
| 隔離Node・CLIを含む6パッケージの型検査 | 終了コード0、289.0秒 | [入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/check-input.json)・[結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/check-result.json) |
| Rust対象回帰 | consensus 49、core 132、mining 2、kaspad 53、計236件合格。対象内の無視・失敗0 | [ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/rust.log)・[結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/rust-result.json) |
| Python対象回帰 | DAG 11、取引26、移行5、ROLE 3、EXEC搬送7、事前検査23、計75件合格。RPCは模擬入力 | [DAG](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/python-dag_parallel.log)・[取引](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/python-tx.log) |
| 同時当選の実ノード試験 | 2・4・8・16・32件のすべて未実証 | 同時自然当選と完全な4台の証跡なし |

先行版 [6732b427f](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/close1/verified.json) の228件は今回に加算しない。初代ROLEの原Blue直前の優先検査、通常送金で隔離heartbeatの待機を解除しない処理、GC2有効時の旧EXECテンプレート拒否を継承した。旧形式の拒否はGC2上の新しいEXEC_TXの生成成功を意味しない。

並行中のCourt回帰の作業領域を確保するため、未使用の先行試験実行ファイルを[1本目](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/close1/archive-dag.json)・[2本目](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/archive-dag.json)の順に可逆圧縮し、復元hashを照合した。実空きは順に26,465,128,448→26,750,386,176 bytes、26,288,463,872→26,693,488,640 bytes。型検査後に[前回](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/close1/check-metadata-retired.json)と[今回](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/route1/check-metadata-retired.json)の再生成可能なメタデータを整理した。今回の回帰終了時は25,952,014,336 bytes。

## 実装範囲

| 通常経路 | 今回の変更と上限 | 実動で確認すること |
|---|---|---|
| [holder](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs) | Finalの担当回でページ先頭から最大8件を再照合。適格な元期限の早い順、同期限はClaimのバイト順。選外の準備済み候補は次回再検査。署名済み有効group優先 | 先頭のPanel遅延中の他候補、旧枝の掲載後の正規再搬送、期限切れ、複数台での二重操作防止 |
| [認証履歴](../../consensus/src/pipeline/virtual_processor/processor/gc2_certificate_relay_v1.rs) | 2件ずつ独立に元履歴を再認証し、archiveの順で全件を再構成。追加コピーは予約した1件。奇数末尾も検査。並列不可時は直列、並列時の一時的な資源待ちは全体を直列再試行。矛盾時は停止 | 保存履歴の再構成時間・最大メモリ、直列との一致、奇数末尾、欠損、履歴切替、restart・IBD |
| [仮想親の選択](../../consensus/src/pipeline/virtual_processor/processor/gc2_virtual_v1/parallel.rs) | 検証済み同一単親の兄弟のうち、対象の通常PoWかつ空payloadのnative送金だけを追加。選択親を維持し、グループ、edge、取引数、merge depthを制限。VSS準備中・未処理Jobありでは追加しない | 送金競合の決定順、実効順序root、元の時計と契約、実際に対象となるblockの頻度 |
| [仕事量](../../consensus/core/src/palw_gc2/credit/history.rs) | 既存のWorkKey・AttemptContextKeyの重複排除、支持先ごとの加算、正の仕事を持つ厳密な後続の深度を維持 | 各Anchorの認証仕事と選択履歴上の寄与、reorg時の経済差分 |
| [経済効果](../../consensus/core/src/palw_state_v2/exec_carrier/tx_budget.rs) | 元仕事の発行条件を保持する。発行済み予算・受賞・拘束を個別照合 | 同一Finalの再掲、枝変更、再起動による受賞・予算の再生成がないこと |

**残る境界**　別枝のPALW・EXEC・Heartbeatや役務payloadは今回の追加親に含まない。GC2の履歴再認証はPanelの完全再実行とは別工程。現状の候補実行は1 primary markerを現在blockから取り出す。側枝の支払取引だけを消費すると正規履歴での元の役務が欠ける。兄弟のFinalが自動で同じblockへ移ることはない。

### 署名済みFinalの再搬送

通常holderの[候補探索](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs)は、親切替後に古い送信待ちgroupが他の候補を占有し続けないようにする。使用済み・待機中の再試行枠を更新せず調べ、元のClaimに別の開示や割当が出ても別groupへ自動で差し替えない。再起動時は保存済みgroupと通常の生存Original一覧を読み直す。

[支払元](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)と[署名journal](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/action_journal.rs)では、元予約、意図、支払入力、全署名済み取引のbytesが一致した場合だけ復元する。新しいFinalの予約digestには元期限を含める。旧形式は元のdigestと現行選択枝で再検査した原契約が必要。保存済みgroupの復元関数は署名鍵を受け取らない。送信前にローカルpacket、親集合、import世代と合意インスタンスを再確認する。送信上限は維持する。

検証版 `86f1bcef4` では、[支出者照合](../../mining/src/mempool/mod.rs)を通常holderに接続した。未確定の支出がローカルにある場合、保存済みFinalの該当位置の取引と署名・Massを含めて比較する。元の取引が一部残っていても[候補構成時](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs)に重複を除いて3件を元順序に戻す。新しい署名や他の用途の支払いには適用しない。

同じEXECの切替前に保存した `--capture-cycle "$LEASE" "$SEQUENCE" --outcomes` の出力を、切替後の同じコマンドに `--previous-cycle "$BEFORE"` で渡す。各ノードのRPCで旧掲載と新掲載の本文、異なるSecurityParent、同じ原承認・開示・署名・予約、新しい子での受理順を照合する。子が未観測なら `awaitingChild`、一致した組は `matchedSignedGroups` に残す。受理元の区別がつかない重複や台間の不一致では集計を停止する。旧ファイルは本文の取得先を示す。旧先端の正当性や旧枝の採用履歴はこの比較だけでは確認できないため `previousSelectionVerified` はfalse。新しい受賞や生成枠には加算しない。

残る実動課題は、[候補の遷移](../../consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs)と[mempoolからの除去](../../mining/src/mempool/handle_new_block_transactions.rs)を同じ実Claimで追うこと。側枝受信、正規枝受理、再編による解除、同じ署名での再掲載を別イベントとして保存する。再掲載で成立したFinalを側枝の直接合流に数えない。

### 通常MinerからOriginalを受け取る経路

[通常Miner](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/execution.rs)が作る4取引では、登録付き参照と、Miner・供給者の旧役務同意をそれぞれ包む `FCMSMIN1`、`FCMSSUP1` を使う。[mempoolの役務別索引](../../mining/src/mempool/model/transactions_pool.rs)と[送信前審査](../../consensus/src/pipeline/virtual_processor/processor/gc2_original_review_v1.rs)が旧tagしか見ないと4件が揃わない。

[局所選択](../../consensus/core/src/palw_tb1/qf1_original_carrier/template_packet.rs)は外側の役務名を認識し、登録とClaimに結び付く候補に絞る。候補名だけでは同意にならない。[審査](../../consensus/core/src/palw_tb1/qf1_original_carrier.rs)は元の内側の同意と共に、外側の2所有者の署名・Bond・元の責任期間を既存の検証関数で検査する。1役務8件の候補上限、32回の重い検査上限を維持する。再探索・期限切れ・取りこぼしを計測する。

[条件付き物理予約](../../consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/selected_slots/physical.rs)は従来の分類を使う。PLAN2の実行枠に条件付き役務が存在する場合は、外側の責任同意を伴う4件組をこの枠で受理できるとは扱わない。適用の有無は `gc2_conditional_original_id` と実予約で照合する。過去の署名数・Mass・受付可否を変更しない。

## 4〜8台から実効順を採取する

同じ停止先端を読み出せる検証ノードを用いる。下記の変数に観測開始blockのhashと各ローカルwRPCのポートを指定する。開始blockは最初のAnchor以前に取り、観測区間はGC2の同一契約内に収める。

```sh
python3 scripts/drills/testnet12_dag_parallel.py --capture-path "$START" \
  --rpc-port "$PORT0" --rpc-port "$PORT1" --rpc-port "$PORT2" --rpc-port "$PORT3"
```

各ノードの `getPalwFenceSchedule` に `view=gc2-dag-selection-v1`、`key=選択先端のhash` を指定する。読取りの前後で同一ノードのpublicationを確認し、ノード間は認証集合root・secureHead・confirmedHeadと選択履歴を比較する。世代番号はノード間で一致を要求しない。旧形式ではconfirmedHeadはnullのまま扱う。

各ノードで独立にSecurityParentを遡り、合流元を依存順に復元する。受理が空の枝も残し、RPCが返した受理IDの順序を維持して比較する。観測用上限は選択区間16,384件、候補ごとの側枝180件、起点とその直接親を含む履歴32,768件。上限を超えた場合、過去が閉じない場合、peer重複、先端・import世代・順序不一致の場合は中断する。上限は台帳の受付条件には使わない。

結果の `start`、`path`、`effectiveOrderRoot` は下記の同じ運転・先端の観測に対応させる。台帳の受理明細の照合には引き続きcohortファイルと各ポートが必要。受理順の一致だけではClaimの自然当選やFinalを認定できない。実効順序rootはヘッダーの値を比較し、RPCの平坦な受理列から独自にrootを合成しない。

## 試験と分母

| 自然当選数 | 主な比較点 |
|---|---|
| 2 | 同じExecutionAnchorの独立した試行。順序反転、重複、二重支払い |
| 4 | 2モデル以上。同じ役務担当や資金に依存する場合の拒否と再試行 |
| 8 | 同時Panel・Court、後継VSS・EXECと共有するMass、帯域、保持量 |
| 16、32 | 最大予約、期限、処理待ち、拒否理由。SecurityParent自身も1 groupを消費する |

1. 同一固定版・genesis・profileの通常Minerで、落選も含む実推論開始時刻、登録済みTarget、元のTicket入力と原資料を保存する。同時性は同一収集器の起動中に送出中の区間が全件で重なることと定義する。600秒内にあっても非重複の試行は別集計。
2. 同一先端の4〜8台で、元のAnchorより前からのSecurityParent列、合流元、実効受理、G14・Final、Court、認証仕事、受賞時の拘束、予算を突合する。全観測の信用集合は正規枝の経済結果と別に検査する。選択枝外の観測だけで受賞に数えない。
3. [計測器](../../scripts/drills/testnet12_dag_parallel.py)の入力は1規模1ファイル。形式は[合成入力例](../../scripts/drills/tests/test_testnet12_dag_parallel.py)の cohort 関数を参照する。元の台帳・登録・時刻証跡からの正規化と完全性の検査は別途必要。`profile` はGC2のcontractId、`node` は各ノードのp2pId、`effectiveOrderRoot` は観測先端headerのorderedAcceptanceRootとする。現行RPCだけで全項目を自動出力する接続は未完了。
4. 4〜8台の既存ローカルwRPCで照合するには端末ごとのポートを明示する。オンライン照合は版付きMinimal契約を対象とし、各Claimに登録時の `classId`、`economicsId`、`canonicalEconomicsHex`（FrozenJobEconomicsV1の690 bytes）を添える。過去の登録時の正本を使い、現在時点の見積もりに差し替えない。`natural-target-v1` から確認した元のグローバルTargetと整数CCUから、モデルごとのTargetと予約額を再計算する。FastFinalのprofileとGC2のcontractIdは別に照合する。見積もりだけで採択や支払権限は確認できない。
5. `minimal-resident-claim-v1` の `nativePostStateRoot` をviewの `stateRoot` と比較する。headerの `palwStateRoot` は親の状態を指す。元のJob、予約、Anchor、Work、四Root、適用2席の再実行記録、Final、発行、認証を照合する。認証済みの場合、`credit.receipt` はownCertificationのcertificate、`credit.block` はそのacceptedBlock。2席の条件はこの版の契約に限る。割当・抽選・承認者と元期限を比較し、異なるClaimが同じ承認ID・予約や実行枠を使えば拒否する。Minimalの `g14Block` は [PublicFinalReceiptのapproval](../../consensus/core/src/palw_state_v2/minimal_review/final_owner.rs) を指す。両承認の受理blockとDAA、Finalのsubjectと識別子を照合する。4件の複数モデル試験では `classId` と `modelRoot` の双方が複数必要。RPCのoffer.modelは採択IDなのでモデル資材のRoot照合には別途元登録が必要。
6. `merged` は受理0件も含む側枝の全groupを依存順、同順位はhash bytes順で指定する。観測開始点とその直接親までで過去が閉じなければ観測区間を広げる。側枝のOriginal・Finalには元groupの全 `carrierTxIds` を添える。元bodyの掲載順でIDを列挙する。MinimalのOriginalは4件で、元の四Root・Ticket・GC2付録・実行枠・Minerと資料供給者のFastCourt責任を検査する。Finalは3件で、要求・元Claimと予約の参照・開示を照合する。元body、他の全groupのbody、受理列を突合し、同じIDが複数枝にあれば、`--merge-sources` による掲載元の一致がなければ集計を拒否する。直列化した同一署名の再掲載は側枝合流に含めない。
7. Minimalの実発行は `award.coinbase` に名目額、`rewardCustody` に `custody=minimal-issued`、`issuedSompi`、`awardDaa` を記す。実発行額と未発行額、役務費の精算、後続仕事・Attemptの一意性、異なるAnchor数を元の確認記録で照合する。旧契約のlocked形式はオフライン診断専用。暫定Final時の予約拘束、独立性、全観測からの認証集合rootの独立再構成、全入力の網羅性、資料と署名の一次検査は別途必要。単独で公開可とは判定しない。

8. 親変更後の再掲載を追跡する場合は、正規枝で直接成立したFinalに `recarriage.previousBlock` と順序付きの `recarriage.carrierTxIds` を添える。旧block、再掲載先、受理先の子blockまでが必要。RPCの取引ID、全内容hash、入力署名・出力・payload等を比較し、選択枝の受付列で各IDが一度だけ現れることを確認する。`reportedRecarriedFinals` は入力の申告数、`checkedRecarriedFinals` は端末ごとの照合数。署名journalと搬送対象全件の完全性は別に照合する。

```sh
python3 -B scripts/drills/testnet12_dag_parallel.py COHORT.json
python3 -B scripts/drills/testnet12_dag_parallel.py COHORT.json --rpc-port 26001 --rpc-port 26002 --rpc-port 26003 --rpc-port 26004
python3 -B -m unittest discover -s scripts/drills/tests -p test_testnet12_dag_parallel.py
```

Final数は全送出数と受付数の双方で割る。側枝Originalの実効合流数は受付数、側枝Finalの実効合流数は成立Final数を分母にする。認証仕事利用率はこの標本で確認済みの仕事量に対する加点済み仕事量。全網のfork choice scoreを表さない。報酬は受賞時の拘束額をsompiで、EXEC_TXは発行元予算数と各状態の枠数で出す。Courtは件数と資料bytesを出す。間隔はMinerごとの同一起動中の単調時計の差。未観測は未測定とする。

計測器の出力は常に `qualification=false`。集計結果を単独で合格に使わない。元証跡に基づく同時当選数、自然当選、承認者、元契約、4台の再構成、容量不足時の保護と障害復旧の実測を照合して判定する。

## 12月13日 再搬送候補の検証

- Macの隔離検証用Gitで6ファイルを追加固定した `ec8821b4de3201355c55da501b255d1e02d315d4` の[型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay1/check-result.json)は正常終了。対象は同じ機能指定の5パッケージ。検証補助のPythonとRFCは開発用worktreeで管理する。先行試験バイナリを可逆圧縮して復元hashを照合した（[1本目](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-prep/archive.json)、[2本目](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-prep/archive-dag.json)）。別のCourt検証に必要な容量を確保するため、[初回の試験ビルド](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay1/rust-result.json)は一度中断した。[中断した17件の一時object](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay1/retired-objects.json)の整理で空き容量は26,190,299,136から26,697,310,208 bytes、2本目の圧縮後は27,101,536,256 bytesになった。
- 再開にあたり、署名済みの試験policyの上限150 sompiを2件で超える入力を見つけた。テストの2件目を100から50 sompiにした[試験専用差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-fixture/test-only.patch)を記録し、同じ本体、依存関係、featuresで再実行。実際の費用や許可額の変更はない。
- [Mac対象回帰の照合記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-fixture/verified-all.json)はRust 218件合格、対象内の失敗・無視なし。[初回93件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-fixture/rust.log)、[関連104件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-fixture/combined.json)、追加21件。子プロセスのログ行は重複加算せず、実行ファイルのテスト一覧、指定したfilter、各本体の最終集計と突合した。追加ではMinimalのsource・役務料・共有calendar・後続確認の境界を検査し、旧版 `d6ea29072` のCourt試験で失敗した[送信schedulerの順序](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-fixture/kaspad_lib-5005a19e1051812c.boundary.log)もこの版で合格。旧版の全試験合格を意味しない。
- Pythonは[DAG 10件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay1/python-dag_parallel.log)、[取引26件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay1/python-tx.log)、[移行5件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay1/python-offline_db_migration.log)が合格。模擬応答で同一IDの署名差、搬送元の重複、親・順序、Targetと予約額、名目額と発行額、Anchor重複による深度の過大計上を検査した。実機の多重当選の分母に入れない。
- Linuxの前候補 `bfbeec8b7` では全複製の旧版初期照合が一度停止した。親状態が一時的に利用できない場合と、選択状態・rootが変化した場合を分離した。再検証は既存T12の停止済みバックアップを読み取り専用にしたoverlay方式。DAA 24338、Blue 108907で旧版起動、前候補起動、同版再起動、旧版復旧の4回ともpeer 0、終了コード0。checkpoint、親の状態、経済snapshot、未処理義務が旧記録に一致した。[照合結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/replay-prep/linux-baseline.json)。再試行回数が全て0のため、初回停止の原因は未確定。
- Linuxでは中間版 `d6ea29072` の未開始ビルドを省き、同じ `ec8821b4d` の通常Node・CLI（EVM有効）と隔離移行を順次検証する。ユニット `t12-dag-ec8821b4d`、作業先 `/root/t12-offline-ec8821b4de3201355c55da501b255d1e02d315d4`。完了時に `sequence-exit`、`SHA256SUMS`、`migration-verified.json` と試験receiptを突合すること。既存の公開サービスとDBは更新しない。

## 12月13日 00:42 JST の固定版と検証

隔離検証用Gitの `74b04c3dcbce0528603b36103e7c8f427e3ab7c5` は前候補 `a2d92856b` に今回のRust 7ファイルを重ねた版。開発用worktreeの全差分や公開配布物のcommitとは区別する。Pythonと文書は開発用worktreeにある。

- [固定入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/pin.json)と[型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/check-result.json)を照合した。Macの隔離機能付きでconsensus-core、consensus、RPC service、kaspad、CLIの5パッケージと対象テストを検査した。
- [Rustの対象回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/rust.log)41件と[追加回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/related-result.json)110件が合格した。合計151件でテスト名の重複・失敗・無視は各0件。署名済みP2入力で2・4・8・16・32仕事の同一Anchorと競合枝を確認した。実効順序の別のfixtureは上限32 groupで親1件＋兄弟31件を受理し、親1件＋兄弟32件を拒否した。実網の最大Claim数を示す値ではない。
- [PythonのDAG回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/python-dag_parallel.log)7件と[取引回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/python-tx.log)26件が合格した。RPCは模擬入力。実行ファイル3本のSHA-256、テスト名、ログとスクリプトのハッシュを[検証記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/combined.json)に保存した。
- ビルド中に別試験の空き容量を保つため一度中断。使用していない[型検査メタデータ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/check-metadata-retired.json)、前候補の[旧core中間物](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/old-cargo.json)・[置換済み中間物](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/dag1/prior-intermediates.json)を整理し、同一版・同じ試験条件で再開した。
- 受賞・生成権を伴う複数の実Final、並列再認証の実時間とメモリ、実ノードの再編・復旧、600秒の維持は未確認。既存の署名・予算・発効条件は不変。
