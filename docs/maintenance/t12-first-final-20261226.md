# 1件目の有償JobのFinal実証

2026-12-26 JST。隔離会期 first13 は [RFC-0008](../rfc/0008-g14-panel-and-verification.md) と [RFC-0020の初回有償Job](../rfc/0020-devnet-release-and-migration.md#first-job-final) に基づく単独到達試験に合格した。後続Job・委員会交代なし。公開T12と継続運転の判定は保留する。

## 受理点

| 段階 | 受理子のBlue | 受理子のDAA |
| --- | ---: | ---: |
| 共同Ready | 525 | 262 |
| EXEC | 552 | 275 |
| Original（Claim） | 562 | 280 |
| PANEL | 569 | 284 |
| G14 | 578 | 288 |
| Final | 580 | 289 |

SmolLM2-1.7B、slot 0、世代1。独立した新規genesisで自然当選。G14の候補3席のうち1席が完全再実行し、他2席は未選出。生成者と選出席の担保は別。両者のjournalは位置0〜97、出力、処理件数、4ルート、Ticketが一致。G14承認の収録は577、Finalの収録は579。8台で各受理子を確認し、Final担当のstateRootと選択点のparentRootも一致。手数料はworker 4,639,310、配信322,212、合計4,961,522 sompi。報酬要求0。親の計測は1,806.178秒。8台終了コード0。

| 固定対象 | 値 |
| --- | --- |
| 監督・検証コード | `99705debed71ae31d57528c04ffb80504a07aca5` |
| 実行物の埋込commit | `cada65240507aecae911cebb31ca8ae23443291b` |
| ノードSHA256 | `f83282d5fe1c8ec9a4afe6dd83f504c2288909b6b184483cd8b5bc755c9a4eca` |
| CLI SHA256 | `9e0aef0ba59515c4199c4c81d160d84b0c345105a67dd003a22b62ac811e5dae` |
| Claim | `ec3b68f63db4a8ed73fd0658ea6aa6e569f3e215f38f212235d28aa32c278b486e11c58d953d3d2a4b946d3d2e1eeb18bad72c001eafcf2005d14f568b409dfe` |
| Final保存点SHA256 | `611a252127e15afdab808d341af245114d286f16781ddb03edcd923be3b8a97e` |
| 証跡目録SHA256 | `6b8d1621a8506b43c2ec86bced2e8008041840ea8d8a5ae6cfbe12d93f82c77a` |

## 8条件との対応

1. 実行設定はMSKPDV09 isolated-first-final-v1、8台、1件、7プロセス。ノードとCLIはRust差分なしを確認して再利用。公開版や独立ラウンド版には適用していない。
2. 初回復旧後の正規のJob受付、実worker、受理子を使用。通常世代との完全な同等性検査は残る。
3. 実行物の事前検査に加え、全候補の再実行・Court用ディレクトリを個別に検査。旧会期first11の未作成エラーを解消。
4. 他Jobの入力は不要。予備原資は保持。first12は別会期で自然落選し、同じTicketの再試行なし。結果を合算していない。
5. 初回分の21入力と役務を起動前に照合。通常validatorで全資源を原子的に確保する全競合・crash試験は未完。
6. 署名済み日程、選出、受理規則を保持。短期凍結・公開時とworker実行中の隔離空許可のみを制御。公開の実時間での活性は未確認。
7. 停止後に6保存点すべてを再照合。再検査は署名・再送・稼働再開を許可しない。Job開始前の再起動に加え、[Final後のDB復元と初期同期](#post-final)を確認。実reorgと署名者の稼働再開は未実証。
8. 保存した記録から受理親変更、照合台数不足、受理DAA変更、署名ハッシュ変更、genesis変更、G14受理子変更をメモリ上で検査し、全件拒否。複数Jobの一方だけの障害からの継続運転は別途確認する。

## 再検査

リポジトリの親にある保全済みの `first13/isolated-316-cada` と `evidence/resume9/first13` を使用する。親の `runtime/paid-parent-result.json` で `firstObservationComplete=true`。全会期の `sessionComplete` と `qualification` はfalseのまま。保存点単独では推論を再実行しないため `replayVerified=false` を維持する。実際の再実行は選出席の記録、承認・責任lot、生成者の記録の別照合で確認した。

```sh
sh ../evidence/resume9/first13/recheck.sh
```

証跡は同ディレクトリの checked.json、proof.sha256、retain.log、supervisor-pins.json、verified.json、reorg-fixture.log。試験は first12/reg.log の833件、first13/driver-tests.log の105件、first13/preflight2.log の日程80ケース。対象に重複あり。

## 残る条件

03時19分の公開RC3の4台はBlue 138522・DAA 35819で親候補、委員会、資金配賦、モデル状態が一致。手前の観測では親候補が不一致だった。初回復旧未成立、203,328,230,783 sompiと620,481単位が不足。通常の先行条件を満たし得る下限DAA 36051。時刻とFinal到達の保証はない。証跡は ../evidence/resume9/public9/clock.json 。公開への署名、送金、配備、発効は実施していない。

P0-1の比率変動耐性、P0-2の全世代失効後の復旧、P0-3の通常受付での原子予約は全条件合格に至っていない。受賞、Court実動、成熟、決済、後継Job、ROLE交代、公開4台Final、独立監査は本実証の対象外。APIレビュー結果はキーチェーン認証待ちのため未取得。

<a id="post-final"></a>
## 初回Final後のDB復元と初期同期

2026-12-26 03時24分〜03時28分 JST。対象は上記first13の同一Claim。検査コードは `cce92f6aa62c31b3a9610d6b6db411d8ab9d01f1`。[読取検査](../../scripts/ops/testnet12_tb1_post_final.py)と[回帰](../../scripts/ops/test_testnet12_tb1_post_final.py)を追加した。Rust差分なし。既存の隔離版を使用した。

* **停止DBからの復元**　8台の各DBをAPFSで個別に複製し、相互接続前に全台でBlue 580、DAA 289、virtual DAA 290を確認。元のDB全ファイルと時計のSHA256は実行前後で一致した。旧会期の鍵・worker・採掘許可を使わず、再送・再抽選・再署名なし。全台終了コード0。
* **初期同期**　同じDBの複製を同期元にして、別の3台をgenesisから起動した。ローカル接続のみで全台が580ブロックのIBDを完了。再確認時には同期元を含む4台から親状態の記録も取得した。受理履歴を検査したのはEXEC収録の直後からFinal受理までの29ブロック。使用したのは短い履歴であり、長期pruning後の取込みや実reorgは別試験とする。
* **合意**　一般のclaim-lifecycleとKernel Claim照会では該当レコードを取得できなかった。[合意側の保存処理](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)に合わせ、選択点のヘッダが拘束する親状態からkernel-aux-v32を再照合した。4台で表212のFOW1G14Fに同一Claim、承認ブロック、選出者、役務、生成者担保、Final DAAを確認し、同じsubjectのwork記録が一意に存在した。Courtの紛争処理そのものは試験していない。
* **会計**　5段階の収録・受理子、消費済み入力16件、9アドレスのUTXO 242件と委員会、供給量、報酬・決済状態が一致。順序が不定のUTXOはoutpointで並べて比較した。受賞記録なし、拘束額0、確定アンカーはFinal時・観測時とも0、設定深度30、settled=false。成熟や支払完了は未確認。
* **異常試験**　関連31件が合格。実測データのメモリ上のコピーでも、受信側の初期状態、観測者、枝変更、承認欠落、入力復活、偽決済、UTXO額、Court行欠落、親状態ルート、成熟時計の10件をすべて拒否した。実ネットワークでの再編や二重支払い試験を代替しない。

証跡は `../evidence/resume9/postfinal13/` の r2（8台復元）、s1（初期同期）、s2（親状態を含む初期同期）、reg3.log、faults.log、check.json。r1は保存点の外側と内部のJob記録を同形式と仮定した検査を起動前に拒否。保存点からClaimを取り出し、独立したdigestで全入力と選択枝を再検査するよう修正した。各試行の結果を合算して新しい有償Jobの成功とは扱わない。

### オフライン再検査

LLMarketのルートで実行する。証跡目録のSHA256は `bc4076899d64536c69e301aa3a21e982879fbe197060b70fd1240e34d8190e90`。この再検査は署名・稼働の再開権限を与えない。

```sh
(
  set -eu
  cd ../evidence/resume9/postfinal13
  echo 'bc4076899d64536c69e301aa3a21e982879fbe197060b70fd1240e34d8190e90  proof.sha256' | shasum -a 256 -c -
  shasum -a 256 -c proof.sha256
  sh check.sh | cmp - check.json
)
```

公開RC3は03時29分05秒 JSTに4台がBlue 138529・DAA 35823で一致した。対象モデルの採掘は認可済み。初回復旧が未成立で、197,297,386,202 sompiと609,714単位が不足している。通常の先行条件を満たし得る下限DAA 36051は変わらない。証跡は `../evidence/resume9/public10/clock.json`。公開Final未確認。APIレビュー結果は認証待ちで未取得。

## 受理記録とworkerの再照合（2026-12-26 JST）

検査版 `c1a8282f727d071c96a2904b9d8af7de89dd7bc7`。RFC-0008・0020の初回独立進行を[公開準備計画](testnet12-final-sessions.md)に反映した。対象は初回G1の隔離契約。Rustの合意・署名・会計処理と旧保存点を変更していない。

保存後の改変は独立digestで検出できたが、保存前の観測と選択点の不一致、およびworker側の不完全な明細は従来の部分検査を通った。実測のコピーをメモリ上で変更し、5段階とFinal全体で選択先・DAA・Blue・担当・権限・共同Readyをそれぞれ差し替えた36件と、G14明細欠落・受理root分裂・件数違い・受理子の重複4件を再現。修正後は40件すべて拒否した。この不具合は診断記録の判定にあり、ノードが不正な合意を受理した事実を示さない。

独立記録した保存点のハッシュを起点に、共同ReadyからFinalまで6件を再照合した。EXEC以降の各段階は `--check-worker` で同じ計画・担当・Claim・受理親子・署名済み取引群を照合し、本文から受理rootと件数を再計算した。PANEL受理子 Blue 569・DAA 284 では保存点の対象と該当worker記録だけに読取を制限し、78ファイルで完結した。新しい推論、実reorg、公開Final、報酬決済の証明には含めない。

検査はTB1回帰844件と、worker照合オプション追加後の対象63件で合格。重複するため合算しない。再起動、同期中断とIBDの既存証跡も再照合した。証跡は `../evidence/resume9/admission15/`。目録SHA256は `d1469119dd0a92105e48a5552c378f93c741d2e4833d7e74cf0d290b41493abd`。

```sh
sh ../evidence/resume9/admission15/recheck.sh
```

04時09分16秒の公開4台はBlue 138561・DAA 35838で一致。SmolLM2認可済み、初回復旧は未成立。原資171,450,909,429 sompi・容量569,340単位が不足。通常先行枠の下限DAA 36051だけでは署名・受付・Finalを保証しない。観測は `../evidence/resume9/public13/clock.json`。APIは既存要求がキーチェーン認証待ち。今回は公開可能な概要のプレビューのみ作成。

## 初回Jobの検証枠と復元時の期限（2026-12-26、隔離版）

[RFC-0006](../rfc/0006-tb1-randomness-and-release.md)・[ADR-0006](../adr/0006-threshold-randomness-and-custody.md)の独立回の隔離案を、[RFC-0020の初回条件](../rfc/0020-devnet-release-and-migration.md#first-job-final)のうち5・7・8に対応させた。初回の合否を2件目のJob、世代交代、受賞に依存させない。稼働版・公開発効は変更していない。

| 対象 | 変更と判定 |
| --- | --- |
| 受付と予約 `23624a2cfd` | 稼働数0、未着手2、上限2のとき旧稼働数のみでは次の予約を拒めなかった。未結合の検証費口座と稼働中Workを合算し、結合を1回だけ計上。Original支払後の枠、未実行と解除、旧契約との競合、結合中断を選択状態の試験で確認。 |
| 期限と復元 `69fc16fbb1` | 受付とEXECでDAA期限、PANELとGateCの成立可能な時間、手数料原資の成熟を各入口で検査。再読では当時のEXEC凍結のBlue・DAA・時計・役務と順序を照合。現在の先頭に原期限を移さない。 |
| 実行物 | Mac arm64、隔離dev、EVM、private-integration-clock。埋込版 `69fc16fbb1a0da541b1efabf4ed096180b806b59`。ノードSHA256 `e6fcf697c20bf9680e0a1dd48cf6e1467cd539119b130f67f9103c6d6051b4e2`、CLI `325aa08fd0791f25bc7979d79083cc9901a8aa07734b525c0c0804ad518ee541`。補助2件はdigestのみ。ビルド終了0、最小観測空き19,167,186,944 B。 |
| 初回の実ノード互換 | 標準G14のfirst13を固定し、停止済み原本を保全。8台を個別に復元、別試行で1台とgenesisからの3台を同期。選択Blue 580、DAA 289で12観測とも同一Claim、Final、受理29群、アドレスUTXO 242件、段階別消費16入力、残高・責任・決済状態が従来と一致。全台終了0、時計・原本不変。署名者0。受賞と決済は未成立。 |
| 回帰の失敗と修正 | 最初の拡大回帰は589成功、11失敗、1除外。旧版 `38661d6968` も同じ11件で失敗。10件は指定漏れのP2資料を固定digestで復元し合格。1件は試験が現行Job索引を履歴と誤分類していた。`e1b16825c0` で索引のキー・値・順序と履歴5件を分け、総計6件の監査を保持。試験モジュールの変更に限る。 |
| 最終回帰 | 通常600件、保存済み4台の歴史的設定による別枠6件が成功。通常実行時に除外された設定試験1件は別枠に含む。181件は通常600件の内数。独立回フィルタの15件のうち14件が重複し、別のbootstrap 1件を加えた固有の合格件数は607件。別途、未署名CLI 17件、保存点6段階、受理データの変異40件、互換観測の変異8件を検査。 |

### 証跡と限界

LLMarketのルートで以下を実行する。原DBや鍵の複製、再署名は不要。証跡の `native/build.json`、`native/output.json`、`regression/core/artifact.json` はそれぞれ固定入力、実行物、試験バイナリに対応する。

```sh
e=../evidence/resume9/atomic16
(cd "$e" && shasum -a 256 -c proof.sha256)
sh "$e/recheck.sh" | cmp - "$e/check.json"
```

公開T12の4台は04時44分27秒JST、Blue 138588、DAA 35851で親と状態が一致。対象モデル認可済み。初回復旧未成立、149,050,629,559 sompi・534,349単位不足。通常先行枠の下限DAA 36051は開始日時を確定しない。公開G1具体値未採択。証跡は `../evidence/resume9/public14/clock.json`。Agent GraphのAPIは既存要求がキーチェーン認証待ち。今回の公開可能な抜粋はプレビューに留めた。

P0-1は独立回の有償実動に必要な基底P2・bootstrap・MinimalGC2の採択と4席同意が未成立。P0-2は全世代失効・署名者の再開・実reorgが未実証。P0-3は署名付き通常受付で全原資と容量を競合させる試験、実際の書込中断、片方だけの障害からの継続が残る。今回の互換検査を独立回での新規Final、連続運転、独立監査の合格には含めない。

## 初回の全21入力と解放済み検証費の再読（2026-12-26 JST）

[RFC-0012 §3.6](../rfc/0012-bonds-budgets-and-slashing.md#atomic-job-reservation)の未支出入力と[初回条件5・7・8](../rfc/0020-devnet-release-and-migration.md#first-job-final)を検査。次の二つの結果は契約と検査境界が異なる。

### 独立回の隔離版

実装 `19aecb932a155d63bcc13cbbb1a4c0b5bcb282e9`。[検証費とOriginalの所有者](../../consensus/core/src/palw_state_v2/minimal_review_fee/ownership.rs)を両索引で照合する。解放済みの旧行を現行拘束の不在と解釈したため、未支出額を後続が拘束するとOriginalの再読は失敗し、検証費は旧行が先に現行索引を消す順序で失敗した。旧条件式の最小再現は `reproduce.py` と `before.log`。署名済み実台帳での旧版障害を観測したものではない。

- 事前検査と通常のbind直前で両用途の競合を検査。再読は、独立回が関与する再拘束のときだけ、先行解放の時点、元の経過時計、額・支払者、後続の現保有者を要求する。旧役務・支払済み額の再利用権を作らない。
- [試験](../../consensus/core/src/palw_state_v2/minimal_review_fee/ownership/tests.rs)はJob本体と親の設定を組み立て、実際の検証費prepare_reserve、bind_reserve、sweep、保存状態検査を通す。片方の原資不足、先行拘束と追加入力の不変性、両用途の交差、元期限の等号、索引欠損、Job ID両順の保存再読を検査。Original側の解放は試験入力。完全署名済みの通常受付、プロセス強制終了、実reorgは未実証。
- Rust通常603件、ROLE・復旧143件、保存した公開設定6件、first13世代設定1件、独立回フィルタ18件のうち重複外1件で固有754件合格。通常フィルタで除外された2件は対応する固定資料で別実行。CLIは未署名17件。Mac arm64の隔離dev・EVM・private-integration-clockでビルド終了0。ノードSHA256 `12760ed8b011493eedc8d9507682c833907643a85968eeb308483f0fe8d3e04e`、CLI `d10cdfbbe8f08f3409d0fef05a2f41f6400b6bbf8bc212befd4356abd97cddb2`、両方とも上記実装版を内蔵。ビルド中の観測最小空き18,015,354,880 B。

### 標準G14のfirst13を同じ選択点で再読

観測コード `589e1cf8f0ab9d4ad4e4876e9f8cd7e627a3f3fd`。元のMSKPDV09、Claim、genesis、Final保存点、Blue 580、DAA 289を維持。新実行物で8台を個別復元、別試行で1台から3台へ同期し、計12観測が旧版と一致。6保存点と受理記録の変異40件、互換性の変異8件を再検査。

アドレス集合には受賞用3件の宛先が含まれないため、[全入力検査](../../scripts/ops/testnet12_tb1_first_balances.py)を追加。停止済み原本から4台を再度個別に起動し、各台で同じ選択先と取込世代を照会の前後で確認。各台1回の getPalwAcceptanceReads で21件すべてを取得した。使用分は保存点が固定した各段階の受理済み取引と入力集合が一致し、未使用分は準備時の4台の観測と金額、script、受理DAA、coinbase区分が一致した。

| 用途 | 使用件数 | 未使用件数 | 未使用額 sompi |
| --- | ---: | ---: | ---: |
| EXEC・Original・PANEL・G14・Final | 5＋4＋1＋3＋3 | 0 | 0 |
| 受賞用 | 0 | 3 | 1,249,875,000 |
| 供給者応答用 | 0 | 2 | 10,000,000,000 |
| 合計 | 16 | 5 | 11,249,875,000 |

これは初回Final時点の入力保全の検査。未使用額を支払済み報酬、自由に使える予算、後継Jobへの承認と解釈しない。新規署名・採掘なし。全台終了0、時計と原DB不変。対象Python22件、実観測を変更した支出有無84件と金額・script・受理DAA各20件の計144件を全拒否。

### 保存証跡と残件

`../evidence/resume9/atomic17/` の127件の目録SHA256は `f3e95851714ce27d27015e73c55dfa33f06dc1d4616a1fbc0fb09ca35ab6edee`。LLMarketのルートから実行する。

```sh
e=../evidence/resume9/atomic17
(cd "$e" && shasum -a 256 -c proof.sha256)
sh "$e/check-balance.sh" | cmp - "$e/balance.json"
python3 -B "$e/verify-results.py"
```

05時21分52秒JSTの公開T12は4台がBlue 138616・DAA 35865に一致。対象モデル認可済み、初回復旧未成立。報酬原資124,927,251,237 sompi、容量496,666単位不足。通常先行枠の下限DAA 36051は成立保証ではない。公開G1具体値の採択、独立回の適用契約と4席同意、署名者の全失効復旧、実reorg、全資源の競合・書込中断、自然受賞・Court・成熟・決済・後継、公開4台Final、T10は未達。APIはキーチェーン認証待ちで新しい抜粋は未送信。

## 公開RC3での有償EXECの報酬枠と搬送競合（2026-12-26 JST）

06:52:52に4台が同じ選択点（DAA 35,897、Blue 138,680）と候補親に一致。SmolLM2の認可・配賦は有効、初回復旧は未成立。公開での署名・送信・配備・Fence変更は行っていない。隔離の初回Finalと公開RC3を区別する。

### 受付に必要な額

[通常EXECの見積](ordinary-paid-path-1221.md)と[選択受付](../../consensus/core/src/palw_model_market_v1/moe2/settlement.rs)に従う。EXECはブロック単位を消費しない。通常Leadを1件入れる下限DAA 36,051を、EXECを開始できる時刻に使わない。旧記録の「先行枠」はLeadのみを指す。

[事前検査](../../scripts/ops/testnet12_first_exec_preflight.py)で公開RC3のモデル別に `rc3OrdinaryExec` を表示する。新規上場向けの専用枠の有無と切り分ける。現在の配賦期の分母をT、対象の正の重みをw、予約済み額をRとして、全体で必要な累積額は `ceil((444562014000 + R) * T / w)` sompi。配賦期をまたぐ候補では判定を保留する。重みゼロ、旧期行、上限超過から次の受付時刻を推定しない。署名、担保、役務、見積と実際の親での受付は別途検査する。

| 選択台帳での観測 | 結果 |
|---|---:|
| 第24期の対象モデルの空き | 374,773,913,213 sompi |
| 見積に対する不足 | 69,788,100,787 sompi |
| 現在の比率で必要な期内全体累積額 | 165,164,650,414,060 sompi |
| 現在の全体累積額からの差 | 25,927,827,629,260 sompi |

4台の同一履歴636ブロックのうち第24期開始から435ブロックを確認。13時点で累積額が選択ブロック数×320,084,650,080 sompiと一致。重み・加算額・予約額が変わらなければさらに82ブロック分。取得履歴の同じ長さの554区間は全て41 DAA、所要105.63〜115.77分、中央値110.90分。選択DAA 35,938付近で再読する目安。期末DAA 36,400より前でも新規拘束や再編により結果は変わる。

### 公開初回復旧

上記636ブロックのうち、複数取引の171ブロックで、4台ともcoinbase以外の208件がすべてPALW lifecycleだった。これに他形式3ブロックを加えた174箇所を使用済みと仮定して[初回のみの試算](../../scripts/ops/testnet12_tb1_edge_review.py)を行った。元の選択位置から155 DAA以上の末尾がある327起点のうち、既存占有を無視すると327、占有を仮定すると189が時間条件を満たした。後者でfreeze不可134、Final期限超過2、Original搬送余裕不足2。全制御取引が必ず競合するとは限らず、将来の成功率、実予約や署名可否を示すものではない。

[RFC-0006 §9.2](../rfc/0006-tb1-randomness-and-release.md)のG1は相互運用試験用で署名不可。[現行の規則検査](../../consensus/core/src/palw_tb1/common_role/handover/generation.rs)も公開ネットで診断用edge設定を拒否する。公開用suite・EXEC・ROLE、日程・復旧窓、4席の委任・費用・保管、導入前の継続性と再編検査、移行対象と発効点が必要。独立回の隔離設定を公開契約に転用しない。

証跡は `../evidence/resume9/public-final19/`。4台の読取と照合、`exec_check.py`、`trace_review.py`、`trace-review.json`、対象9モジュール94件の `test3.log` を保全。GPT APIは合意レビューが出力上限に達し未取得。公開移行の短いレビューは取得し、指摘をEXECの枠分離、期境界、初回復旧状態の独立性の試験に反映した。

07:04:47の再照合は4台ともDAA 35,901、Blue 138,688。初回復旧なし、認可と配賦は有効。対象の空き381,666,307,019 sompi、あと62,895,706,981 sompi。上記と同じ仮定なら追加74ブロック相当。直近636ブロックの562区間で中央値100.07分。08:45 JSTごろは報酬枠の再検査目安で、公開復旧、Job、Finalの予定ではない。証跡は `../evidence/resume9/public-final20/`。

## 隔離G14後の選択枝切替と再起動（2026-12-26 JST）

隔離first13の保存点と実行物 `19aecb932a` を使用。G14受理子Blue 578までを通常受理で再生し、保存済みのFinal側2台（Blue 580）とG14側2台を別々に復元した。署名者0、新しいJobなし。初回試行ではHeartbeatの接続相手がなく、次の試行では補助プロセスがなく停止。いずれも全台終了0で原DB不変。3回目はG14側の2台のみをローカル接続し、元会期と同一のGPU補助プログラム、専用の隔離時計、coinbaseのみの許可で4ブロックを生成した。

元のFinal側で旧2ブロックの除外と新4ブロックの追加を確認。4台ともBlue 582・DAA 290を選択した時点で、全台の手数料入力が一致するという最初の検査は失敗した。[受付入力の照会](../../consensus/src/consensus/mod.rs)はvirtual UTXOを返す。新しい枝だけの2台は21入力のうち未使用8件。両方の枝を保持する2台は未使用5件。差は旧Blue 579の3入力、計1,249,875,000 sompiだった。

4台の停止DBから再起動後も同じ差を再現。全台で新しい選択先の親状態に当該Claimの `FOW1G14F` がないことを確認した。新しい枝のみの2台に旧2ブロックの原本を通常のブロック受付で渡すと、virtual親集合が2件に揃い、4台の選択履歴、全21入力、照会結果が一致した。選択先とDAAだけでは支出判定に不足する。親集合が異なる場合に判定を拒否する回帰を加えた。今回の結果から資金解放、再署名許可、再編後の再Finalや全失効復旧の成否は推定しない。全台終了0、元DB不変、GPU補助終了確認済み。公開網に隔離ブロックは送信していない。

再照合はLLMarketのルートで以下を実行する。停止中のDBや署名者は起動しない。

```sh
T=$(cd .. && pwd -P)
export B="$T/evidence/resume9/branch18" Q="$T/evidence/resume9/first13" R="$T/first13/isolated-316-cada"
(cd "$B" && shasum -a 256 -c reorg.sha256)
(cd "$T/evidence/resume9/public-final19" && shasum -a 256 -c public.sha256)
PYTHONPATH="$T/driver/first13:$PWD/scripts/ops:$PWD/scripts/drills:$T/evidence/mad2-wheel" python3 -B "$B/compare-reorg.py" fork03 reopen01
```

## 公開TB1の初回日程・4席・支払い元の照合（2026-12-26 07時台 JST）

公開RC3の4台でselected DAA 35,902、Blue 138,690。初回復旧なし、鍵登録0/4。役務候補4件の担保と接続設定を確認。役務を読んだ各50回と、各204回の原資検査は同じ選択点、virtual親集合で、後者では前者の4台の識別情報を各々照合した。復旧と初回鍵登録の5入力は、支払人、原額、確認DAA、成熟、住所索引で一致し、担保拘束・保留支出との競合なし。見積上限の合計3,162,273 sompi。支出・将来の使用予約なし。反復役務用の委任・原資の充足は未確認。

4席とも初期ROLE条件、役務委任、費用委任、費用計画、保管設定が不足（計20件）。運転側で必要な鍵のファイル情報も計7件不足。所有者が別の1席では所有者鍵を運転側に置かない。保管側、運転側の整合、実鍵所持と中継の確認は別々に必要。新しい事前検査は、通常の委任設定を検証後、初回5入力と継続原資を同一の選択点とvirtual親集合で照合し、流用・原額差・確認DAA差を拒否する。現地設定は変更していない。

保存した636ブロック中、171ブロックで208件の既存取引を観測。確認した入力と初回5件の重複は0件。初代の固定Blue契約を想定した316 DAAの両試案では、327起点のうち時間・段階枠を満たす起点はいずれも占有無視で24、保守的な占有仮定で4。ROLEはこの試算の対象外。別の選択辺方式の時間試算では既存lifecycle占有を排他的とすると189、最大単一段階のMassのみで327、全予約量のMassで313。専有取引や実予約、同時義務を省いた仮定の結果は初代の受理見込みには使えない。

[初回復旧の読取](../../consensus/core/src/palw_tb1/common_role/handover/generation/edge_contract/anchor/initial.rs)は元の固定日程を維持する。公開用suite、EXEC、ROLE、世代日程と復旧窓、発効点は未採択。初代を選択辺方式にする場合は新規の署名契約と規則IDが要る。隔離first13のG1有償Finalと、別会期のROLE継続は合算しない。[無人継続条件](../rfc/0020-devnet-release-and-migration.md)の同一系譜での第6世代EXEC・PANEL受理と第7世代準備は未証明。

証跡は作業領域の外部保存先で以下のとおり再読できる。署名もネットワークへの送信も行わない。

```sh
export PYTHONPATH=scripts/ops:scripts/drills
D=../evidence/resume9/public-final19
V=../evidence/resume9/public-final21
(cd "$V" && shasum -a 256 -c public21.sha256)
python3 -B scripts/ops/testnet12_tb1_first_window.py "$D/chain.json" --sha256 391a7ff543bc5c86f2b824bb7b719e873d3798f8bbfb8a1bfca0e718234eef39
python3 -B scripts/ops/testnet12_tb1_carrier_audit.py "$D/chain.json" "$D/subnets.json" "$V/carriers.json" "$V/1798236445763780000/summary.json"
```
