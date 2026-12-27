# T13の市場・報酬を4台または8台で照合する

[全46項目](verification-46.md)のB01、C01〜C05、D02〜D03に対する部分試験。
`scripts/drills/t13_market_rewards.py` は隔離有償Devnetの最小検証v2と上場試験v6を対象とする。
標準G14や旧契約の完了判定と混ぜない。実行には `singleFill` 対応版、同じ会期の
`local-nodes.json` と `manifest-summary.json`、独立DBの4台または8台が必要。
BASEの復旧用登録と有償6モデルの登録・認可・TIR結合を各時点で確認する。
認可前、上場中、板移行後、MDC-24、BFT停止の各シナリオはそれぞれ専用の観測を行う。

既定は先頭4台。8台で検証する場合は、`t13_market_rewards.py` の3時点、
`t13_payment_reuse.py` の支出前後、`t13_reinvestment.py` のすべてに `--eight` を付ける。
個別に7クラスを照合し、6有償モデルの登録・認可・結合が8台で一致した場合に限り市場の観測へ進む。
同じ系列の途中で台数や順序が変わった場合は再開条件を記録し、以前の出力を上書きしない。

## 実走への組み込み

- 同じ会期で、全6モデルそれぞれに専用の買い手・売り手を用意する。対象の板では試験注文と競合する注文を入れず、観測中は両者のPOSITIONを他の目的で動かさない。全モデルの通常workerを起動し、各時点で全観測ノードの選択先が揃ったところを読む。観測器は時計操作・署名・提出・再送をしない。
- 各入力JSONの最上位は `genesis`、`minimalActivation`、`models`。前二つは固定Genesisと最小検証の発効ID。最後は有償class IDをキーとする6件の辞書。ID、所有者はすべて小文字128桁の非ゼロ16進数。注文・Claim IDの使い回しを拒否する。各段階で前の入力を保持して次のフィールドを追加する。
- **before** では各モデルの `buyer`、`seller` を指定する。通常の採掘開始と注文前の残高を記録する。**open** では連続板で売り指値とそれより安い買い指値を置き、各注文IDを `sell`、`cancel` に追加する。ともに未約定で拘束を検査する。
- **settled** では安い買い注文を取り消し、売りと同量で売値以上の買い注文を約定させ、`buy` を追加する。買い注文の余剰返還、双方の同一約定行、maker価格、両脚の5%切捨てBurn、売却代金とPOSITION増減を照合する。板の表示は暫定。取消・約定の後、原Jobの `claim` と報酬の市場決済より後に受理された同一モデルの後続Jobの `successor`（Claim ID）を指定する。確認Workを与えた先行Jobとこの後続Jobを混同しない。
- プロセス・import世代の変化、親の選択枝離脱、観測ノード間の不一致や読み取り途中のtip更新は合格にしない。失敗時は観測ログを残し、原因を確認して読み取りだけを再試行する。出力は新規ファイルに限定。チェックポイントのSHA256は直前の成功出力にある値を使う。

```sh
python3 -B scripts/drills/t13_market_rewards.py "$HOME_RUN" before before.json "$RUN/before.json"
python3 -B scripts/drills/t13_market_rewards.py "$HOME_RUN" open open.json "$RUN/open.json" \
  --previous "$RUN/before.json" --previous-sha256 "$BEFORE_SHA256"
python3 -B scripts/drills/t13_market_rewards.py "$HOME_RUN" settled settled.json "$RUN/settled.json" \
  --previous "$RUN/open.json" --previous-sha256 "$OPEN_SHA256"
```

## 判定の境界

自然Original、独立再実行、Final、Court、認証済み確認Work、原予約と名目報酬、実費償還と未発行額、実発行額、BFT支払、サービス費と市場準備金の支払元・釣銭、MinerとLPのPOSITION配分を照合する。BFT保留や市場期限切れBurnは本シナリオの成功に含めない。各モデルのJob、Work、予約と原資の重複を拒否する。

注文IDの見かけの一致、支払い予定、後続Job受理だけでは支払先のUTXO反映・再投資・無人継続を確定できない。C03とC05は別途、受取先の実UTXO、再支出の入力と釣銭、後続Job原資、同一workerの公開journalと受理payload、手動介入の有無を追跡する。独立原資での並列進行はB05で測る。長期運転・再編後の回復、MDC-24の発行上限はC06〜07・D04〜05で測る。結果の `unattended` は `not_checked` のままとする。

## C03・C05で支払先から後続Jobの手数料まで追う

会期台帳のC03とC05に、対象の有償モデル、Claim、受取人、発効IDと観測時点を記入する。
事前に `devnet_verification.py check "$RUN/verification.json" --ready` で全46行を確認する。
以下は新しい照会に対応した隔離有償DevnetのArchival 4台または8台で、各モデル・支払いごとに別の出力先を使う。
照会は読み取り専用。署名、資金投入、再送、workerの設定変更は行わない。

- `resident-service-income-v1` は繰延報酬の成熟、役務費の引落し、単一受取人の単一イベントと実際の出力を結ぶ。通常workerで再利用するには元から署名済みの `service_income` 権限と一致する `gc2_profile` が必要。以下の `PAYER` はその受取人。秘密鍵は渡さない。
- `minimal-resident-refund-v1` は最小検証v2の支払済み実費と名目報酬の5%の小さい方を追う。別の試験で両コマンドから `--service-recipient` とその値、2回目から `--income-journal` とその値を外す。実費償還は収益に算入しない。

選択親での配分と直後の選択子での支払いを確認し、出力が成熟して未使用の間に1回目を保存する。
通常の後続Jobが受理され、選択子でその取引を確認でき、釣銭が未使用の時点で2回目を保存する。
`UNSPENT_SHA` は1回目の標準出力にあるSHA256。各IDは小文字128桁の16進数を用いる。

```sh
python3 -B scripts/drills/t13_payment_reuse.py "$HOME_RUN" "$CLASS" "$CLAIM" "$ACTIVATION" "$RUN/unspent.json" \
  --service-recipient "$PAYER"
python3 -B scripts/drills/t13_payment_reuse.py "$HOME_RUN" "$CLASS" "$CLAIM" "$ACTIVATION" "$RUN/spent.json" \
  --service-recipient "$PAYER" --income-journal "$CUSTODY/autonomous-income-$POLICY-$INDEX" \
  --previous "$RUN/unspent.json" --previous-sha256 "$UNSPENT_SHA" \
  --packet "$CUSTODY/resident-job-$TEMPLATE-$ORDINAL.signed" --offer "$NEXT_OFFER"
```

`--offer` は後続Jobの受理までを確認し、`successorFinalChecked=false` と記録する。
後続ClaimのFinalとCourtで確認したWorkまで揃い釣銭も残っていれば、別の出力先で
`--offer "$NEXT_OFFER"` を `--successor "$NEXT_CLAIM"` に替えて再照合できる。
すでに釣銭が使われた場合は受理時の証跡を保全し、後続Finalを別途同じOffer IDで照合する。

支払いと同じ出力を唯一の入力とし、同一受取人への釣銭と搬送手数料の和が元の支払いに一致する場合だけ
`direct_job_fee` と記録する。合算払いや支払い待ち行列の繰越、複数入力、取り逃した観測、選択枝離脱、
世代変更や観測ノード間の不一致はこの手順では未確認とする。台帳には出力JSONの相対パスとSHA256を残す。
支払いの再使用だけでは、権限、利益再投資、無人運転、二重請求拒否、低活動時の独立再開は未確認。
それぞれの実証が揃うまでC03・C05を一括合格にしない。

## workerが記録した再支出と選択履歴の照合

新規の役務収入は、名指しされた送信内容または常駐Jobの実際の搬送費を見積もってから記録する。使用中、ほかの予約に拘束中、手数料不足、残りの登録総額超過の候補は新しい枠を消費しない。既存予約の再試行では元の入力だけを再確認する。保存済みの記録が上限を超える場合や、同じ出力の由来が変わった場合は処理を停止する。

通常の資金確認のたび、未確認の再支出から最大2件を順番に調べる。再起動時は元の予約を読み直す。新しいJobが来なくても、送信原本、予約、消費済みの入力と未使用の釣銭を確認できた時点で `autonomous-reinvested-*` を保存する。未確認のまま釣銭が動いた場合は実測を補えない。

役務収入での `direct_job_fee` の出力を保存後、workerの観測ブロックの直後の選択子を指定して次を実行する。
`WORKER_POLICY` はfast-cycle workerの認可ID、`WORKER_PEER` は受取人workerを実行する観測ノードのP2P ID。
`RESERVATION_INDEX` は同じ運転ポリシーの `autonomous-reservation` の末尾番号。入金履歴の番号とは独立している。

```sh
python3 -B scripts/drills/t13_reinvestment.py "$HOME_RUN" "$RUN/spent.json" "$SPENT_SHA" \
  "$CUSTODY" "$WORKER_POLICY" "$WORKER_PEER" "$RESERVATION_INDEX" "$OBSERVATION_CHILD" "$RUN/worker-spend.json"
```

単一の役務入金と単独のJob予約に限る。元のJobテンプレート・試行番号から送信記録を特定し、支出時に保存した署名済み取引全体のSHA256、予約と署名意図、再支出記録、選択子が保持する観測時の親状態ルートを照合する。確認後に釣銭が使われても履歴照合は可能だが、状態の取得期限内に行う。発効権限の独立検査、手動介入がなかったことの監査、利益再投資の全額検算、低活動からの再開は別に必要。
