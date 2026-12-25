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
