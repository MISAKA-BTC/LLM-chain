# T13 初回復旧の日程と配布版

[規則](../rfc/0006-tb1-randomness-and-release.md)と[判断](../adr/0006-threshold-randomness-and-custody.md)。対象は新規Genesisの初回共通復旧。既存Testnet12のDAA 37,616には変更なし。公開用の `public_edges::APPROVED` は空であり、未承認の網で移動量を指定しても発効できない。

## 第56候補の変更（新規隔離 W15）

初期5種の原本は必須。モデル認可に起動後の登録、BFT採決、登録者担保、モデル別の運転費分割を要求しない。Genesisに市場を作り、後から来る役務委員の就任処理では再作成しない。初回資本は実行する常駐1種に限定し、他モデルの原資は流用しない。初期市場の存在、運転の基準点、Jobを受けられる選択状態を区別する。初回の1種だけで5種実走の合格を付けない。旧候補の時間は第56候補の実測値に使わない。

## 第55候補 W15 の起動条件（新規隔離のみ・履歴）

Genesis固定の初期クラスは初期原本を参照する。追加モデルには従来のBFT決議を求める。旧Qwenからの置換はモデル・版・コンテキスト長の一致を原本で確認した場合だけに限定する。55aの単一モデル用オフライン原本のSHA256は `640ffe45c815920acf5ba92dd55620312d75efa76f4ab316f60411250e16c345`。会期への再使用は禁止。

準備の予定は事前分割後の25取引を4回に分け、最早DAA 8で紐付け、10で役務登録、12で資本、14で受理子、20で市場発効。Heartbeat換算2,400秒は下限であり、準備上限3,000秒の実測合格は未確認。市場基準点と8観測者の一致を確認して無人枠に移り、自動登録・共同Readyを待つ。再開で枠を延長しない。各生成資格、Blue、DAA、RateClock、実時間の観測と後続Jobまでの資源予約は実会期で個別に判定する。

### W15のモデル原本確認

2027-01-02に[MisakachainのQwen配布元](https://huggingface.co/Misakachain/Qwen2.5-1.5B-PALW-A16-runtime/tree/aae9559bae6abd91988b465728d2ccbb2039e435)を固定。公開の8リポジトリ、main履歴計56コミットのファイル一覧を確認した。このうちQwen2.5-1.5Bの15コミットにあるA16の配布版はgraph-v5@512、graph-v7@8192、graph-v7@2097152。2K原本は見つからず、ユーザー指示によりW15の有償対象から除外した。旧台帳と診断記録は維持する。8Kを二重登録しない。

- 8Kの手元の原本1,799,359,436 BのSHA-256は `b73600cfeef3f54fd6e9f6a831c504588aa3b20ea2506ae824799206201e8ac8` で配布元と一致。8K・2Mの配布マニフェストはソース内の登録資料とバイト一致。2M本体の全量再検査はこの確認に含まない。
- 配布版tokenizer.jsonのGit blobと7,031,645 Bを確認。SHA-256は `c0382117ea329cdf097041132f6d735924b697924d6f6fc3945713e96ce87539`。生バイトから計算したcommitmentは配布8K・2Mの該当64 Bと一致。確認記録はworktree親の `evidence/t12-devnet-succession/integrated55a/hf/{history,ranges}.json`。この照合だけでは新しいTIRを登録しない。
- 変換するクラスは `palw-tir-equiv` の `--require-registration --genesis-opening --genesis-tokenizer <tokenizer.json> --tir <file> --json` で旧版のクラス、inventory、artifact digest、重み、実行仕様、tokenizer、長さを照合する。変換前後の実行比較とTIRファイルの同一性も必要。元のクラスIDへ新しい実行仕様を付け替えない。
- 初期の追加クラスは原本に紐付け資料を含め、通常のtag 175の検証を通す。第55候補のBond 0の均等配分案は第56候補で撤回した。承認・手数料・担保上限は増やさない。選択親、採掘許可、署名、受理原本、昇格後の配賦、各Jobの独立入力を個別に確認する。

## 事前準備と確定

1. 固定した同一コミットでノードとCLIを作り、配布前後に各ファイルのSHA256と40桁の版を照合する。4席のJSON wRPCを別々のループバックポートに安全に転送する。相手の識別子とポートを事前に対応付ける。P2P識別子やバージョンの自己申告だけでは配布物の真正性や運営主体の独立性を証明できない。
2. 事前に実際の費用を見積もり、独立した未使用入力を5件準備する。JSONの `carrier` は復旧搬送用。配列 `seats` は承認本文の4所有者と同じ順で、各要素は `operator`（64バイトの16進表現）、`p2pId`、`port`、`fee` を持つ。`carrier` と `fee` の各値は `address`、`transactionId`、`index`、`minimumSompi`（見積額、正の整数）を持つ。鍵や認証情報を含めない。見積額はローカル検査の下限。実支払では原資、手数料、署名権限を再確認する。
3. 規則自体の有効化後に、旧席の未署名審査原本（本文、後継4鍵の拘束、旧計画）から `misaka mining prepare-tb1-recovery --template original.bin --readiness roster.json --daa-shift D --blue-shift B --output-packet proposed.bin` を対象網で実行する。DとBは独立の非負整数。4席の同期、入力、候補、残り枠が一致した場合に限り新規ファイルを作る。将来の受付開始を使う予測には現在の候補Blueを使う。時計が進めば再検査する。予定時刻の収録を保証しない。
4. 同じ原本の識別子を審査する。各旧席の `mining authorize-tb1-recovery` に `--readiness roster.json` を指定する。現地の選択親が4席と一致しなければ署名しない。差異は署名前に解消し、署名後の原本や一回消費の記録を消さない。復旧の発効点を選択親で確認した上で実候補を再検査し、選択受理と予約の可視化を待って所有者の同意と登録へ進む。収録機会が不足したら停止する。既存の責任は元契約に従う。

## 受入検査

運用監視下で外部キャッシュを `CARGO_TARGET_DIR` に指定する。`python3 scripts/ops/t13_release_pair.py --commit SHA --probe PROBE --case baseline --output REPORT` のPROBEは同一ソースのutilsビルドスクリプト実行ファイル、REPORTはcheckout外の新規ファイル。通常のソース検査と資源監視を併用する。モードの環境変数は直接指定しない。

- 無変更とコミットのみの比較は同じホスト・設定・依存・ツリーで `unchanged` と `revision` に `--baseline REPORT` を付ける。合意コアや共通ライブラリの再生成は不合格。
- 日程だけの場合はCargoを起動せず、両バイナリのSHA256が不変であること、異なる未署名原案と承認済み原本を区別できることを確認する。空DB・既存DB・再起動・再編・IBDで同じ確定記録、消費状態と未決責任を照合する。
- 規則変更は `rules` で対象の再生成を確認する。Cargo成果物、経過時間、最大メモリ、環境を保存する。小規模試験 `python3 utils/tests/release_pair.py` の時間は配布版の評価に流用しない。
- 隔離運転は[全46項目](../devnet/verification-46.md)を同一会期で記録する。特にA01、A06〜A08、D11では期限直前・飛越・重複・再編・原本不足・再起動後の拒否と再開条件も記録する。

準備結果の `calendar` には選択親、実候補、判定用の各時計をDAA、Blueの順で返す。`awaitingSelectedActivation` が真の間は旧席による原案の審査までに留める。`inclusionWindow.spareDaa` と `spareBlue` はそれぞれの最後の候補までの余裕であり、0はその軸の最終候補を示す。将来のブロック数や所要秒数として扱わない。

## 配布前の実引数検査とT12からの移植範囲

監視枝の `388decf6ce`、`0b1bff3ace`、`2611aaf17f`、`5ada452282`、`95ba6638b5` を照合した。T13の承認ファイル指定は `mining approve-tb1-enrollment --approval-out <新規ファイル>`。表示形式の `--output json` と併用できる。旧ファイル指定は受け付けない。

1. 配布用ノードとCLIの同一性確認時に、CLIの `--check-argv` で[合成引数](../../misaka/apps/cli/src/argv_check_cases.txt)を型変換まで通す。ヘルプ表示だけでは検出できなかった型の衝突を検出する。入力は実行ファイル名を除く引数配列のJSON配列で、256行・1MiB以内。設定や鍵を開かず、業務ディスパッチも行わない。実行物ごとに40桁のコミットとSHA256を照合する。
2. 本番作業に使う引数列は別途 `python3 scripts/ops/t13_recovery_argv.py MISAKA SHA256 COMMIT --launch < plan.json` で検査する。鍵そのものは入力しない。各行のオプションは独立した引数で指定する。計画は `recovery`（原案・前任3〜4席の承認・原資・送信・受理照合）、`seats`（0〜3席の順の4配列）、`topups`（任意件の見積と送信の組。不要時は空配列）。[構成例](../../scripts/ops/test_t13_recovery_launch.py)を参照。事前準備で未来の確定点を仮定した行は実行の許可にならない。各工程で選択点、対象版、入力、原本、署名または引数が変わったら再検査する。合成検査結果を実拠点の合格に使わない。
3. 各席について、同じ担当の所持証明と登録、登録と送信、4役の同じ就任条件、役務・運転方針の原本と署名部分の対応を照合する。前任が承認する復旧本文IDと後継の役務IDは別に照合する。同じファイル名の一致だけで内容や認可の一致を認定しない。
4. T13での搬送1件・登録4件の計5入力を全4席と署名側の選択親で再読する。金額不足、重複、既拘束の担保、外部支払、役務・Job・Court予約、発行原資の流用を拒否する。これは読取検査で、費用承認や排他予約自体を作らない。
5. 旧網の障害専用台帳、鍵、RC7期限、21入力の権限、期限切れでの再申請を新規Genesisには取り込まない。T13では選択済みの原本と一回消費を維持し、失効済み原本を自動再利用しない。

### 運転計画の引数と原本

監視側の `ea74610f41` から最終文書、鍵の保管先、送金記録の検査を移した。対象はコマンド実行前の `--launch`。各オプション名と値は別々の引数にする。4席の所持証明は、それぞれ別の保管先の `common-87-keys/common-signing-87.seed` と同じ役務鍵で委任する。検査対象は署名を組み合わせた役務方針、署名後の運転方針、準備した費用と保管計画。送金する場合はローカルRPC、対応する見積、確認フラグ、独立した署名記録が必要。パスの文字列を比較するため、同じ実体を異なる名前で渡さない。

有償隔離網は `--network devnet-1` と数値ループバックRPCを使い、全指令で同じ固定プロファイルと追加契約を明示する。ただし既存鍵を確認する `mining prepare-tb1-keys --existing-only` はCLIの有償設定読込対象外なのでプロファイルを付けない。公開用引数へ隔離設定を渡さない。検査では設定ファイルを開かない。公開Genesisの承認、ファイル内容、鍵の実在、台帳上の予約、資金の独立性、起動可否は別に確認する。RC7親に限定する `54998dea29` の記述子や `t12_expired` での再受付は適用しない。

### 選択受理後の初回鍵登録

RFC-0006の可視化1枠は選択子Cを指す。op 243が返すのはCの直親Pの処理後状態。Pが復旧収録点なら、裸のPや次候補の予想値だけで鍵登録を進めない。CLIは現在の選択子Cを固定し、Cのヘッダーと状態コミット、Pの識別子と予約の受付DAA・Blue、証明書、席ごとの登録済み履歴を照合する。未登録席数をNとし、CのBlue + N が初回交換境界未満、CのDAAが役務終了未満であることを要求する。選択子を登録候補として数えない。以後の実候補は自身の1席だけを差し引く。所有者と役務鍵を同居させる場合と別送する場合で同じ検査を使う。

監視側の追加差分は `54998dea29..79f2dee4f5` まで照合した。RC7に限定したReady原本、分割ページ、旧履歴の復元形式、T12向け発効条件は新規Genesisに導入しない。選択履歴の再確認はT13の既存op 243と署名直前のsink照合を使う。

### 初回常駐役務を使う場合の入口と測定

[RFC-0006](../rfc/0006-tb1-randomness-and-release.md#resident-service) と
[RFC-0014](../rfc/0014-exec-schedule-and-capacity.md#resident-latency) の新規G1を対象とする。
復旧原本で既に指定した公開枠を上書きしない。従来の隔離比較用ドライバー
`testnet12_tb1_paired_trial.py` は引き続き起点＋136／＋144 DAAを検査する。
新規契約の採択・発効、選択枝での有償設定とMinimalの一致、先行予約が必要であり、
この変更はどの網でも発効点を設定しない。

1. 鍵4席を選択受理した初代に対し、4台で同じ選択先端を固定する。
   `getPalwFenceSchedule` の view は `minimal-resident-lease-source-v2`、key は
   `<tip>/initial`。権限・役務の原資・容量方針・最後の鍵収録点・初回復旧・世代と
   取込前後の同一性を照合する。後継切替済み、役務失効、GC2停止、V3未発効では使用しない。
2. 4応答の viewJson を復号し、独立に照合した復旧収録ブロックを
   `scripts/verify/t13_lease_source.py --initial-recovery-block BLOCK --views V0 V1 V2 V3 --policies P0 P1 P2 P3 --out DIR`
   に渡す。各席の出力を既存CLIの `palw resident-authority prepare --kind native-lease` で検査する。
   4つの派生契約本体・資金拘束と容量予約の識別子の一致を確認する。これは署名前の照合に限る。
   署名権限・実際の拘束・登録には通常の有限委任、全席同意、選択台帳での受理が必要。
3. 現行の開始通番は署名済み下限と選択時計の通番＋4の大きい方。
   600秒周期の通番先頭まで最短設定で30分超〜40分の合意時間がある。
   開始20分前から両用途を非公開で準備する。これは復旧からの実時間やJob受付時刻を示さない。
   役務workerは各用途で未試行の直接搬送を優先し、応答不明でも永続記録を消費済みと扱う。
   交差照合、異議、公開条件、再試行数、通信費上限は変えない。
4. 受理候補の時計から `intake_sequence_for` が決める一組を使う。開始30秒前はその組の受付範囲外。
   両Readyの選択受理と空き、資源が揃ったときだけ支払元の拘束を読み、同じ選択状態で照合する。
   対象を観測して別の組を探したり、既に受理したJobの割当を動かしたりしない。

常駐版では `scripts/ops/t13_resident_latency.py` の同じ観測者を復旧前から使う。
cold、leaseVersion 3、collectInitialPrefix true、requests 空配列で先端を採取し、
通番決定後に collectInitialPrefix を外し、initialRecoveryBlock と observeCycles を指定して
`--continue-prefix` で前半を読み込む。出力は前半を含むので二重連結しない。
署名後の要求一覧に未受付も含め、同一起動・同一契約・同一枝のJob、Claim、Finalを照合する。
recoveryToLease、leaseToReady、readyToJob、recoveryToFinal と job 起点の final を別々に読む。
後から得た先祖に観測時刻を補わない。再編で外れたFinalは集計から外す。
これは1台での先端観測であり、4台一致、受賞、成熟、決済、公開再現の判定は各々の別証跡を要する。

### 初代EXEC・PANELの4台照合

同じ会期の4台で上の前半を含む観測を保存し、各台の最後のサンプルを同じ選択先端に揃える。
署名した実Jobのoffer IDを指定する。各計画のpinは各台のpeerと取込世代を使う。
同じ会期・Genesis・合意条件・計測条件で、時計の起点と取込世代は台ごとに独立して扱う。

```sh
python3 -B scripts/ops/t13_initial_four.py "$OFFER" \
  --observer plan0.json peer0.jsonl --observer plan1.json peer1.jsonl \
  --observer plan2.json peer2.jsonl --observer plan3.json peer3.jsonl
```

4台が同じ復旧以降の選択枝・親の状態・UTXO commitment・先端の処理後root、同じ契約と4鍵、
共同Ready、単一Job、支払済みOriginal、凍結した候補集合、EXECとPANELの各受付を返したかを照合する。
certificateOffsetsMsは周期開始を基準とする合意時計のミリ秒で、許容範囲は順に0〜30,000、240,000〜270,000。
壁時計の経過は各台のsecondsで読む。未観測の先祖の時刻は補完しない。
fourPeerAgreementは保存したRPC応答の一致、nativeFinalObservedはその時点の同一Final行の有無に限る。
最初の適格な辺での実搬送、独立した実行主体、完全再実行、無人運転、自然受賞、決済は各原本で別に検証する。

### 初回V3の署名前検査

隔離用の `verify-paid-devnet --initial-lease-preview P2絶対パス P2のSHA256 Minimal絶対パス MinimalのSHA256` では、元のP2 manifestと、外側のTX・市場設定から取り出したMinimal記述子そのものを指定する。署名・ノード起動・DB書込みはない。新規Genesisと元P2の契約ID、発効順序、時計・容量の記述、採択親の形式を照合する。元の単一モデル契約を変更しない。

新規の全採択モデル向けに `admittedClassesPolicyId` を導出する。提案時に他の条件を変えた場合は再計算し、固定した最終記述子で `usesAdmittedClasses` を確認する。Jobには実際の採択モデルを指定する。1件分の保護枠だけで不足する場合は `reviewShortfallBeforePreparationBytes` が正になる。ゼロでも進行中の準備と残債の分を含め、通常のworkerで再検査する。

この出力ではTX・市場の外包、選択親の実root、4台のDB監査、発効、役務同意を確認できない。全体の起動検査と選択枝での再照合を要する。旧固定日程の隔離driverや手書きのDB markerは使用しない。

### 初代P2の監査と再固定

新規の隔離Genesisで前身4台を停止した後、同じblock・DAA・Blue、前身のidentityとscheduleを指定したMSKGC203の提案を使う。
`--print-paid-devnet-genesis` で元のP2指定と `--gc2-bootstrap-sources FILE SHA256` を渡す。Minimalはまだ指定しない。
4台のDB、署名記録、必要な原本の通常監査がすべて成功した場合に限り、監査した7つのrootを反映した `initialP2Candidate` を返す。
`inputProfileId` は入力、`profileId` は候補。選択点、前身規則、EXEC annexや発効点は変更しない。
`manifestHex` を新規ファイル用に復号し、出力の `sha256` と照合する。新しいpinで再度同じ監査を行い、
`matchesPinnedBootstrap` が真、両IDが同じ、起動時にも実原本の再検査が成功することが必要。
この出力自体では発効、起動権限、Minimalの実親確認は得られない。既存のDBや原本は書き換えない。

最初のBorshファイルを用意する前は、同じ検査コマンドで `--gc2-isolated-profile` に代えて
`--initial-p2-terms ABSOLUTE_JSON SHA256` を使える。入力は32 KiB以内、IsolatedGc2Manifestと同名の各フィールドを持つJSON。
`confirmation_work_le` は下位から順に64バイトの配列。必須の初期値と形式は
[往復回帰](../../consensus/core/src/config/gc2_isolated.rs)を参照。回帰例の数値は実運転の承認値に使用しない。
提案は採択親の指定と照合するためにのみ使い、4台で確定するrootを推定値で置換しない。
JSON提案のままの起動や、Minimal・世代設定との一括採択は受け付けない。

### MSKGC203の前身から実親までの隔離準備

新規の隔離有償Genesisで先の再監査が一致した場合に限り、専用バイナリの
`--stage-paid-p2-prefix NETWORK MANIFEST SHA256 RELEASE_PROFILE` と
`--gc2-isolated-profile FILE SHA256`、`--gc2-bootstrap-sources FILE SHA256` を使用する。
各台に既存の正規化した親ディレクトリと未作成の絶対パスを割り当てる。
通常の隔離引数のうち `--devnet --archival --nodnsseed --disable-upnp --nologfiles --outpeers=0`、
`--appdir=...` と明示したループバックのlisten、rpclisten等に限定する。設定ファイル、KASPAD環境上書き、
外部WAL、取込、役務・署名・実時間EXEC、任意の起動済み世代の再開を許さない。

原本の4DB監査を同一プロセスで再検査する。Hは元のannexのactivation_daa。通常のブロック検査で
実DAAがH未満の履歴だけを受理する。trusted経路・pruning取込を閉じ、H以上の提案とヘッダはローカルで保留する。
次の仮想DAAがHを越える場合も最後の実親を失効させない。Hは引数や壁時計で指定しない。
再生のみの起動は採掘やDB複製を行わない。前身の完全ブロック再生と通常PoWによる後続ブロック生成を区別する。

W13の隔離準備で使う `--prefix-history ABSOLUTE_JSON SHA256` は、この新規prefix起動時に限る。
原資確認時に選択された末端からGenesisまでの全直接親と署名済み取引を含むブロック本体を保存する。
索引はGenesis、監査済み末端、親が先に並んだブロックIDとファイルの絶対パス・SHA256を保持する。
起動時に索引と本文を照合し、祖先の欠落、余分な枝、別の末端、発効以降のブロックを拒否する。
4 DBの原本監査を通した各プロセスで、未使用のDBへ通常のブロック検証と仮想状態の更新を順次適用する。
前身の検査結果を根拠とした検証省略、採掘RPCの同期要件変更、時計上書きは行わない。

`direct_bootstrap.run_prefix` は、最初の会期時計と原資台帳を引き継ぐ内部関数。
独立再生中に1台でも接続先が存在する場合、選択点、署名済み配分の受理記録または台帳世代が異なる場合は進まない。

版6の先頭1台だけが `--prefix-history` とともに `--prefix-follow` を受け付ける構成で、
8台の原資照合後に監督処理が一度だけ標準入力を渡す。Genesis、P2のID、監査済み末端、8台のID、
先頭ポート、前身と同じ手数料アドレス、元の準備期限を使用する。接続先は127.0.0.1の残り7台の
既定ポートだけで、通常の接続管理とハンドシェイクを使用する。unsafe RPC、外部の時刻、命令による
DAA指定、取引の差し込み、被選出者の指定は行わない。全接続を確認してから既存の
`PalwHeartbeatMinerService` を起動する。時計復旧のみのときはP2発効点で停止する。
新規W13初回上場を含む場合だけ、P2発効と役務開始の遅い方をDとし、D＋8で停止する。
D−2で既登録のGenesisクラスとコンテナを紐付ける。TIRの発効、共通受付、元の原資、署名、
選択された受理子を確認し、Dで委員会登録、D＋2で提案、D＋4で投票、D＋6で資本割当を開始する。
各段階で2位置を使い、8台の受理子と履歴が一致しない限り次の段階を開始しない。
D＋9がannexと受付期限の両方より前であることを起動前に検査する。接続を失うか、
原期限・容量・世代の条件を失ったら失敗とする。時計の進行は有償搬送・受賞・Finalとして計上しない。

再生終了点はMinimalの採択親にはできない。通常のP2P中継で後続ブロックの選択が揃ったら、
8台で選択・元の祖先・DAA・Blueと `minimal-resident-state-v1` の処理後Rootを再読する。
この確認と8台の正常停止を経て、最初の4台を次の検査に渡す。実際のP2P接続、自然な時計前進、常駐運転は実証が必要。

4台で元P2の発効後かつH未満の同じ実親と処理後root、Blue・DAA、規則識別子を照合して全台停止する。
元のP2と一致する完全なMinimal、TX、市場、採択親を指定し、通常の `--paid-devnet-node` で開始する。
既存のmarker・管理DBと実親の照合に失敗した場合、手作業で補正しない。準備中の失敗はそのまま保全する。
専用起動・4台での境界通過・再起動の実測は未確認。

### W13の隔離準備からMinimal・ROLEの検査まで

`direct_activation.bind_genesis` は新規Genesisの作成前に、空の会期ディレクトリの外で
`--print-direct-role-descriptor` を呼ぶ。予定の入力に genesis、prior_params、prior_schedule、
ROLE.freezePolicy は含めない。空の3識別子はこの検査形式に限り、出力の発効承認は常に偽。
固定バイナリが返した識別子をROLE.freezePolicyに入れ、通常のGenesis作成用ファイルのパスとSHA256を返す。

Genesis作成後、前身の起動計画と46行・TB1追加6群を固定する。資金準備前に次の3項目を
同一の会期内のJSONへ固定し、そのパスとSHA256を `direct_activation.prepare_paid` に渡す。

- role はGenesis作成前に使用した世代予定。期限、再開窓、3役務の契約と保護条件を固定する。
- proposal はP2の提案。genesis、network、bootstrap、exec_annex は含めない。
  承認した履歴・認証・dealer・成熟・確認量などの制限はすべて事前に固定する。
- market は contract が `W13-MARKET-1-wallet-v8` で、market、schedule、profile を含む。
  市場条件、基本マスク、原時計、容量、計量、再実行・経済・Courtの制限を固定する。
  資金準備前に `--derive-w13-market FILE SHA256` で新規Genesisの市場ID、TX、予定表、計量、
  検査、Jobごとの資源の識別子を導出する。予定表の purpose_domain・allocation_policy、
  profileの network・carrier_policy・job_class、reviewとretargetの clock_policy、
  reviewの candidate_rules・operator_boundary_policy・supply.probe_rule、economicsの
  meter・reference_job・target_rule・reward_rule は導出専用。原入力の書換えを拒否する。
  旧契約の読み取り・復元にはこの新規作成処理を使わない。

関数は同一のROLE識別子と原資計画を照合し、前身の停止記録からP2の選択点を埋める。
停止後、`--observe-w13-funding FILE SHA256 --gc2-bootstrap-sources FILE SHA256` が選択ブロック、
発効DAA、履歴上限を受け、4原本の同じ読取り経路から7項目を取得する。照合対象はPALW、UTXO、
EVM、受理順、認証索引、未決債務、保全資料。選択点とUTXOは8台で観測した値と一致させる。
発効・復元・書出しの指定を受け取らない。結果は direct-funding-inventory.json に保存する。
この入力から direct-observed-p2-terms.json を作成し、JSONとBorshで再監査する。3回の値が一致しなければ停止する。
8台の後続ブロック照合と停止後、Minimalだけを先に検査し、
その市場のparamsとscheduleを世代予定に結び、再検査する。両検査で同一のMinimal、Pythonで再計算した
世代ID、登録時のROLE識別子を要求する。期限やSTOPの検査に失敗すれば後続工程へ進まない。
成功時は元の時計と `direct_launch.seal_paid` 用の検査結果を返す。呼出元は封印までロックを保持する。

上記は内部の準備処理。相対予定だけでは署名者、原資、実際の7項目の原本、採択親、供給や選択位置を
確定できない。テストの予定、提案、合成したCLI出力は実会期に使用しない。

### 第48候補で資本の受理と市場の観測を分ける（2027-01-02）

対象は `cff9f1b101` の新規8台、W13版6、2 Job用の通常時計の前身。次の下限は
先頭のHeartbeatを時刻0に置き、単独生成・分岐なしで各段の処理時間をゼロとした計算。
一般のDAGのDAAを秒数に換算する規則ではない。実走で達成した時間でもない。

|選択点|最早DAA|準備開始からの下限|根拠|
|---|---:|---:|---|
|4所有者の各7出力、Genesisクラスの紐付け親|14|1,680秒|確認した釣銭で次に進む。4所有者は並行|
|紐付けの受理、MAD2受付開始|16|1,920秒|full > 14、open > full。登録前の独立した紐付けだけを先行|
|登録・提案・投票・資本の受理子|18・20・22・24|2,880秒まで必要|各工程の原本と受理子を8台で照合|
|次の選択点|25|3,000秒|準備期限ちょうど。市場未発効|
|市場とMinimalの共通発効 H|26|3,120秒|資本受理子 + 1 < H。仮想DAAや発効予定表は市場の観測原本にならない|
|ROLE発効|27|さらに後|H < ROLE。4登録、Start、Lease、Joint Readyは未観測|

再現箇所は `config/paid_devnet.rs` のfull下限、`initial_prefix/fleet.rs::stop_at`、
`direct_admission.py::window` と `preparation`、`direct_activation.py::_check`、
`moe3_order/batch/venue/view.rs::selected_listing`。
[RFC-0020](../rfc/0020-devnet-release-and-migration.md#devnet-12h)の市場基準点と観測者は準備上限内に揃える。
市場照会は選択DAAがH未満なら成立しない。全体に最低120秒不足し、起動・再読・通信の時間も必要。
[有限搬送](../rfc/0006-tb1-randomness-and-release.md#finite-paid-carriage)の4登録後の権限や
制御枠の8秒から4秒への予約は、この前身に生成権を与えない。監督処理でJoint Readyの待ちを
運転時間へ移すだけでは市場の条件を満たせない。開始時刻の付け替えは行わない。

`fresh` の日程は資本までの署名なし診断に限る。`prepare_and_seal_pair` は保存した市場原本を読み、
`prepare_paid` はネイティブで検査した市場の発効位置を使い、いずれも残り時間を
`market_opening` で検査する。期限ちょうどを含め、満たせない場合は所有者の送金前に停止する。
通過だけでは実際の選択状態、任期、供給資格、Joint Ready、2件のFinalを保証しない。

**変更案（未採択）**　RFC・ADR-0006と0014で、新規Genesisの初代4登録より前にも、
所有者の原資分割とMAD2の紐付け・登録・提案・投票・資本に限定した有限の有償搬送を認めるか決める。
Genesisで指定した初期名簿、独立原資、用途別の総数と費用、原本、署名、選択親、一回消費、
受理子の実処理、1席停止時の容量と期限を先に確定する。空搬送は認めず、実処理を持たない子は
通常のHeartbeatを待つ。RFC・ADR-0020には、準備内に市場の実測基準点と8観測者を揃えた後、
自動の初代登録・Joint Ready待ちを運転枠に算入する条件を明記する。Job受付には実際のJoint Readyを要求する。
採択前に生成権や監督境界を変更しない。再開条件は、同じ3,000秒と元の運転上限で、全工程の
支払・署名・受理子・予約・1席停止を含む日程が成立すること。公開発効は別判定。

### 第50候補で確認した発効位置の制約

投票の受理子22を採択親にして、資本を23へ収録し24で受理する案を点検した。
現状は `direct_bootstrap.run_prefix` から `_Admission.follow` が資本までの受理を取得する。
`_Admission.confirm` は資本受理子と8台の引継ぎ点の一致を要求し、`direct_activation` は
その引継ぎ点と採択親の一致を照合する。投票親に置換すると、この照合と資本の支出確認が欠ける。
22で前身を止めるには署名済み入力・未使用原資と選択状態を新しいprofileで再検査し、
通常workerで資本の収録・受理を完了する必要がある。現行の単なる設定変更では不可。
仮に24で市場を読めてもROLEは25以降、最短3,000秒となり、準備中のJoint Ready判定は通らない。

また `consensus/src/processes/difficulty.rs::palw_lane_advances_daa_v1` は
TB1制御枠をDAAの加算から除外する。初代4登録前の搬送拡張を採択した場合も、DAAの加速を前提にできない。
原本から受理子までの選択位置と、通常Heartbeatでしか越えられない発効DAAを別々に計画し、
同一DAAでの役務受付可否を検証する。現行の前身と市場時刻の拒否は維持する。

### 第51候補　初代Startの下限と2件目の受理子（2027-01-02）

第50c後の `76870203d4` を基準に、`direct_activation.prepare_and_seal_pair` と
`prepare_paid` から `direct_admission.initial_calendar` を呼ぶ。前者は保存済みの入力、
後者はネイティブの再読結果を使用する。各支払の入力、出力ID、釣銭、手数料、成熟上限を再計算し、
同時収録を想定する段ごとにCompute・Transient・Storage Massを照合する。
通常の120秒Heartbeatだけを使う前身で、資本受理子、市場発効、ROLE発効、最後の登録から
DAAが1進んだ親までを検査する。選択履歴3辺・Blueの進行3・4席分の実受理は起動後に別途必要。
経過時間の下限が残り時間に達した時点で止める。上限や生成権は変更していない。

`scripts/ops/t13_prefix_comparison.py` は `pair48-a02` の署名前の所有者計画を
既存のSHA256で固定して比較する。以下は実時間の下限の試算。後ろ2行は未採択で、起動入力を出力しない。

| 試算 | 原資完了DAA | 紐付け親 | 資本受理子 | 市場発効 | ROLE | 最短Start親 |
|---|---:|---:|---:|---:|---:|---:|
| 現行W13 | 14 | 14 | 24 | 26（3,120秒） | 27 | 28（3,360秒） |
| 4所有者の原資を各2本に事前分割 | 8 | 14 | 24 | 26（3,120秒） | 27 | 28（3,360秒） |
| 事前分割と発効工程集約を仮定 | 8 | 8 | 18 | 20（2,400秒） | 21 | 22（2,640秒） |

事前分割では各所有者の総額を変えず28送金を8・8・8・4件に並べる。各軸の最大は
151,984・242,496・429,353。集約案はfull DAA 9、受付開始10を仮定し、現行の
`14 < full` の検査には通らない。各発効条件の互換性、実際の供給・選択、起動時間は未確認。

`direct_preflight.ready_floor` は初代Startの合意時刻から署名済み下限と600秒周期を使って
最初のLeaseを計算する。共同Readyはその準備開始の900,001ms後以降。署名済み下限が
遅らせない場合でも、Startからの最短待ちは周期内の位置に応じて1,500,002〜2,100,001ms
（合意時間）。この値を実時間に単純加算しない。市場と8観測者の確定時に準備を終える案は
別の判断を要する。現行の共同Ready待ちとJob受付条件を維持した。

`_pair_plan` は送金前にGenesis原本の物理枠を、`unsigned_preparation` は発効後に
同じ規則の読戻しを使って `pair_calendar` を検査する。各Jobの7工程にそれぞれ再送1回を
含め、1席停止の4通りで前工程と同じ枠を消費しない。終了時刻には署名・伝播・検証と
時計ずれを含める。2件目のFinal受理子が1枠足りない境界も拒否する。市場の保護予約、
制御枠の割当、実際の選択親はネイティブの受付で照合する。

常駐workerはJob署名前に `response_stock` で供給者の登録鍵と資料応答・参照用原資を結び、
`job_position` でOriginal・審査用とともに8台の選択親、所有者、未使用、成熟、残額、
未確定入力との競合を再確認する。未確定の予約を将来の支払保証に算入しない。
実走再開には起動日程の成立、全工程の排他予約と既存の事前検査が必要。

## W14 の隔離Genesis（2027-01-02 承認分）

旧W13の市場最早3,120秒という判定は旧版に残す。`splitGenesis: true` を指定した
新規W14では、従来の41〜44の100 MSKをそれぞれ同一所有者の50 MSKずつに分け、
後半を49〜52とする。各所有者の前半は加入、登録、Ready、後半は4件の用途別出力。
署名原本と選択受理子が揃った系列だけ次へ進める。1系列中の欠損や二重消費は停止する。
初期10群は順にDAA 1、1、1、1、1、2、3、4、5、5。G14・配賦5、PANEL6、保持7、
共通受付8、full 9、open 10。登録前の生成権を追加しない。

原資28件を8、8、8、4件の4回に配置した場合の受理子は最早DAA 8。
紐付け、登録、提案、投票、資本の各受理子は10、12、14、16、18。
市場20は最短2,400秒。ROLE 21、登録安定に必要な親22以降は運転枠。
これは120秒間隔で各原本・子が最短で選択された場合の下限。実時間、Blue 3、
選択3辺、DAA 1、RateClock、支払原本、4席、Readyをそれぞれ再照合する。
運転開始時の市場基準点と、Ready後のJob監視開始点は別に記録する。
