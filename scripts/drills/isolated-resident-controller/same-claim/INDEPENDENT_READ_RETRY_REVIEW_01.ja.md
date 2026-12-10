# direct / capacity 読み取り再試行の独立確認

## 結果と範囲

`READ_RETRY_FUTURE_SOURCE_MANIFEST.json` の新規9ファイルと各取り込み元を SHA-256 で照合した。`pace_to_native_read_retry_v2.py`（`b14bcee2344cd440d56108b9bf6d2588fa9e7d99e1b0655ae54058fa297f9e19`）と8つの呼出し元について、この限定した変更に阻害要因は見つからなかった。

独立実行は **56/56 PASS**。既存のテスト内ガードに加え、subprocess、socket、os の exec / spawn / fork / kill 等を拒否する外側ガードで実行した。禁止された呼出し、native 実行、RPC は0。実際の capacity 導入・起動・受理は実行していない。

| 証拠 | SHA-256 |
|---|---|
| `independent-read-retry-successors-01.json` | `c0bb6c01123bf264c15d73c01ab586c21f84d939d32aff6b743826d067499a33` |
| `independent-read-retry-successors-01-guard.json` | `d20c14cf93950cdf913e8f1e6679acd7ed1119129ab48bed726512c877b8bc9a` |
| `independent-read-retry-successors-01.log` | `0d7afae13618544badfa0dc6dcbcb04d8307102fff0d62326ceeb5cb8791a6b7` |

## ソース確認

dispatch は、元の direct `pace_to.py`（`7bcbf65e…`、引数なし）と、既存 capacity `pace_same_claim_capacity.py`（`103abf6d…`、正確な `--capacity-runtime PATH SHA`）に限られる。capacity の runtime 本体の型・導入済み descriptor・binary・topology・native genesis 検査は、変更していない元プログラムが引き続き実施する。wrapper は同じ引数で元プログラムを一度だけ `runpy` に渡す。

再試行対象は、正確な hash と `includeTransactions=False` を指定した `getBlock` に対する、保存済み実障害と一致する code=0 / data=None / 完全一致の `native root store is changing` エラーだけ。最大8回、再試行間0.2秒、既存の2秒境界は元 v1 と同じ AST である。この2秒は RPC 一回の時間を打ち切る総実行時間上限ではなく、次の再試行を始めるための境界である。

worker2本は wrapper 参照、1回の controller wrapping、実際の writer と再試行条件の receipt 記録だけを追加する。残る6本は対応する後継プログラムへの path / SHA の差し替えだけで、関数 AST は不変。worker の辺数・締切・fee・body照合・UTXO・選択済み受理・runtime ancestry は変更していない。既存 `runtime_env` が F を含む `PYTHONPATH` を渡すため、元 direct / capacity プログラムの clock / fleet helper imports は同じ経路を保つ。

capacity 元プログラムの clock 部分は、以前から存在する確認済み topology 選択の1行を除き direct と同じである。新 wrapper が native metadata の一致を省略する変更はない。

## 適用の境界

この確認は、manifest 内9ファイルの exact bytes に限る。別途作成中の capacity activation の2辺処理や runtime ancestry reader の拡張は、この承認に含めない。元 v1 / v8、以前の実障害記録、既存の実行 receipt は保持する。
