# 元の cohort6 fee prefix を継続する bounded runner のソースレビュー

対象は `continue_fee_prefix_v4_bounded.py`、SHA-256 `216b07dab8667327abcc299dda520464e9f2e98eaa6868f5c6927f9b1b09e047` です。ソースと固定された呼出先を確認し、阻害する orchestration 上の所見はありませんでした。この記録は実行結果、native の受理、61 個の完成を宣言するものではありません。

## 保持される境界

- 元の physical plan `5a5acf14e8830461fc4da29d275461709c1c84fd4a1ca74bf13f48e00aed9ee9` と config `45bcc19049f455d5f57f6dbef0b2173c16370ff54a04ebd893281158b2cca328` を固定します。65 ordinary transactions、61 physical coins、合計 ordinary send fee 上限 16,250,000 sompi、exclusive blue 5750 / DAA 2957 を変更しません。
- 呼出先は fee4 `3d38825044a1ad128dd629807080c21ecd8a108ec2ebc13f45d17913413e9b6f`、worker9 `de26009d496b56076d970d58d8ea1305bd09e08148e419b06e752e72d2929845`、scope6 `f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e` です。
- 開始条件は実際の accepted prefix 11 件、leaf 10 個です。最大 16 回、各 child process は元の coordinator の `execute --rounds 1` を一度呼ぶだけです。新しい plan の生成や失敗した intent の再署名・自動 retry はありません。
- 各回、元の `progress()` が未解決 intent を拒否します。完了後に accepted prefix の維持、1 件の新しい accepted receipt、予定 action 数だけの leaf 増加を確認します。エラー、partial path、child の非ゼロ exit は停止条件です。
- 各 forecast の前に既存の native/fleet 両 lock を取得し、四台の空 mempool と held checkpoint を取得します。これは直前の accepted receipt の runtime checkpoint と完全一致を要求します。coordinator/scope/pacer 自身の lock と競合しないよう、child process の前に outer lock を解放します。最後の `physical` は outer lock の下で一度だけ実行します。

## Forecast の意味と限界

各 group の残り leaf 数に対し、1 round で同時に進められる group 数を `active` として `ceil(active / 3) + 2` children を合計します。この条件付き packing forecast で fee 完了が blue 5670 以下になることを、次の unsigned round の開始条件にしています。残る 22 replacement operations の各最小 3 children と、最後の operation 前の 16-child reserve 条件に対応します。DAA を blue に換算しません。

これは native selector が毎回 3 primary を選ぶ保証ではありません。worker mass や実際の選択が edge 数を増やせば、次の回で計算し直して停止する可能性があります。個々の native operation と元の deadline の検証は変更しません。

7,200 秒の runner budget は child 呼出しの間で検査します。`subprocess.run()` 自体を 7,200 秒で中断する timeout ではありません。また held/forecast の lock は child の前に解放するため、forecast は head の atomic reservation ではありません。元の coordinator はその round 自身の review/source を保護しますが、runner の capture と coordinator の最初の review の間に別 operator が進めた head を比較する契約はありません。既存の sole-root operational ownership が前提です。

## Process guard

固定 driver `4198118d0aad5b74f03a056d66018526be4579e8297b22426813af3ae4fec267` の `scan_operators()` と recovery `0ce02a24677d59de9c61de7b93eb3d147d309eb44a1a3101ef2bc899b67a0cff` の `no_controller()` は exact basename の deny set です。未知の parent helper を一律に拒否する allowlist ではありません。runner、fee4、worker9 の basename は deny set にありません。名前の偽装、guard の削除、allowlist 変更は行いません。元の `pace_to.py` と native miner が実行中なら、元の guard の検出対象であることは変わりません。

根拠の guard source と定数は `rdc-c462-completion-evidence-20261210/continuation-gc2-integration-01/process-guard-review.json`（SHA-256 `247a8379f2ebbae2fea363964c9eaf703e98edaa83923d17bffb7d09c6722538`）で確認しました。新しいテスト framework、native 呼出し、RPC、実際の process scan はこのレビューでは実行していません。
