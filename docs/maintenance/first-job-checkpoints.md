# 初回有償Jobの検証手順

対象は [RFC-0008](../rfc/0008-g14-panel-and-verification.md) と [RFC-0020の8条件](../rfc/0020-devnet-release-and-migration.md#first-job-final)。正規受付・選出・署名・原期限・公開反証・Courtと資産保護は元の契約を適用する。

## 1件分だけを実行物で検査

隔離の実行設定と承認済みdigestを先に照合する。初回Jobの入力は単一のslot 0、モデル1件、生成者と異なる再実行候補3席、Finalと受賞要求の担当を指定する。モデル採択と原資を再確認する。inspect-first-job は実行物の検査専用で、終了時に権限も起動コマンドも返さない。受賞の発生を待たない。2件用の run に1件版を渡しても実行できない。

~~~sh
export PYTHONPATH="$PWD/scripts/ops:$PWD/scripts/drills"
python3 -B scripts/drills/paid_autonomous_four.py inspect-first-job "$MANIFEST"
~~~

単独の検査向けに必要な入力以外を与えず、後続の照会があれば失敗させる。既存の2件契約や未使用額を単独の署名・支出権限に変換しない。全役務と原資の一括予約を伴う単独の実行権限は別途必要。

## 保存点からの読取再検査

この検査は8台の隔離会期で、副作用のないローカル照合だけを行う。会期と出力は別ディレクトリに置く。パスは別名を含まない絶対パスとする。初回の共同Readyを例に示す。

~~~sh
umask 077
set -eC
python3 -B scripts/ops/testnet12_tb1_first_checkpoint.py "$SESSION" --stage JointReady > "$CHECKPOINT"
shasum -a 256 "$CHECKPOINT" > "$DIGEST_FILE"
~~~

EXEC・Original・PANEL・G14・Finalでは --stage PANEL --child-blue "$ACCEPTING_BLUE" のように対象と受理子のBlueを渡す。収録ブロックのBlueでは完了にならない。受理点で作成し、ハッシュを独立した記録に固定する。後日の再検査で元の記録やハッシュを上書きしない。

~~~sh
python3 -B scripts/ops/testnet12_tb1_first_checkpoint.py "$SESSION" --recheck "$CHECKPOINT" --sha256 "$TRUSTED_SHA256"
~~~

署名や資金移動はない。保存点は選択親子・受理root・構成・資金記録を元ファイルに対応付ける。保存点単体でDBを復元できない。再検査時のハッシュは当初の独立記録から取得する。署名journal・未決義務・実行物本体は会期側で保全し、稼働再開を別に判定する。読取検査は過去の受理記録しか確認できず、現在の正規枝や署名者失効は確認しない。

## 変更時の戻り先

| 変更・失敗 | 読み取りで再照合する範囲 | 次の検証 |
|---|---|---|
| G14入力処理・完全再実行 | 同一ClaimのPANEL受理子まで | 元の選出席と入力で完全再実行し、承認・Finalを再検査 |
| Final処理 | G14受理子、実行結果と承認原本 | 原期限と係争条件の下でFinal受理を確認 |
| 原資・受付・任期・設定 | 変更された入力の最初の依存点より前 | 互換性がなければ必要範囲の再同期 |
| 履歴欠損・枝の変更 | 最後に一致した正規の受理子まで | 旧署名・曝露・支出と予約を保持し、再送・再抽選・予算復活を禁止 |

合成試験の成功、既存2件会期から抜き出した単独入力検査、1件のみを新規投入した実動、公開4台の同一Claim照合は別判定。最終候補はクリーン起動からの通し実証も行う。

## 起動前の資金照合

既存の2件契約では Supervisor.bind が全42入力を照合する。実行物検査の後、Runtime._review が同じ選択点で全入力を再取得する。両方の検査で未決入力を含め8台を確認し、消費件数は0を維持する。2回目を省略したり、最初の結果を再使用したりしない。3回目の全件照合、途中の選択点変更、部分集合、競合、再消費は停止する。

次回の隔離用ドライバで使用する実装は scripts/ops/testnet12_tb1_edge_worker/fee_overlap.py の FeeGuard と selected_views。ドライバ組立時にこの版を固定して検査する。停止済み会期のハッシュ固定済みドライバを上書きしない。この2件契約の検査器には1件分の支出権限はない。単独検査と資金照合の回帰は次で実行できる。

~~~sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B -m unittest test_testnet12_tb1_first_checkpoint test_testnet12_tb1_first_receipt test_testnet12_tb1_trial_pair test_testnet12_tb1_initial_window test_testnet12_tb1_fee_overlap
~~~

## 保存済みの原資をJob単位で照合

隔離MSKPDV09の既存会期では、共同Readyの保存点と同じ独立ハッシュを指定する。元の配賦計画・確定記録と4観測者の出力から、初回Jobの20用途とPANEL配信用の1用途だけを照合する。

~~~sh
python3 -B scripts/ops/testnet12_tb1_job_funds.py "$SESSION" --recheck "$CHECKPOINT" --sha256 "$TRUSTED_SHA256"
~~~

別のJobの不足はそのJob内で処理する。共通の配賦資料が改変された場合や同一出力に複数の所有目的がある場合は共有範囲を停止する。元の配賦時の観測と現在の残高は異なり得る。元の4観測者は隔離会期内の観測者であり、公開4台の合格には使えない。起動時には選択親で未消費・競合・担保・役務・容量と署名済みの予約を再照合する。
