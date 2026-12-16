# TestnetでのRFC実証

このドリルは、実operator・公開第三者・分散運転を得られるTestnetで使う。現在のMacでは入力契約・集計・反例を検証する。根拠は[実装・測定と移行の段階を定めるRFC-0020](../../docs/rfc/0020-devnet-release-and-migration.md)。通常の役務、資金、公開反証窓、回収、受賞、確認Workの受付と期限はnative実装に従う。

現在の実装は `minimal-resident-state-v1` と `minimal-resident-claim-v1` の通常ROLE・lease・Claimを対象にする。公開calendar V2の採択だけではMinimal契約を公開発効できない。testnet-12の正式profile（採択済みの公開P2 V2前版・既設cycle・I17と一致する限定移行）、該当RPCと実際の参加・資金を備えた時点で本運転に進む。API未提供、別の契約、同期不成立ではその理由を残す。

## 観測開始

公開候補の端末上で、通常設定で動く4台のJSON wRPCを観測できるようにする。外部ホストでは運営者が用意した認証済みトンネルを使用できる。下記の値は実際に合意した構成、固定ビルド、運営者が検証した各peerから取得する。4台のノードは独立管理者の人数を表さない。

profile JSONには次の情報を入れる。

| キー | 内容 |
| --- | --- |
| schema, runId | `misaka-testnet-qualification-v1` と今回の実験ID。同じ実験をworker eventのrun_idにも設定する |
| network | `name` は `testnet-12`。genesis、params、schedule、publicP2Activation、minimalActivation は通常RPCおよび発効条件と照合した識別子 |
| source | `path` は実行中の候補checkoutの絶対パス、`fullCommit` は40桁、`wrpcClientSha256` はその `scripts/drills/misaka_wrpc_json.py` のSHA-256 |
| candidateNodeSha256 | 全台の配備対象バイナリの完全なSHA-256。実配備・稼働時間との照合は運営者が確認した運転記録に残す |
| sampleSeconds | 1〜600秒の測定間隔。4台の読取時間・ネットワーク負荷に応じて事前に選ぶ |
| nodes | 4要素。それぞれ `name`, `host`, `port`, `p2pId`, `serverVersion`。nameはtiming入力のexpected_nodesに合わせる |

profile・証跡・ログは固定checkoutの外に置く。実行時にGitのHEADと作業ツリー、wRPCクライアントのハッシュを照合する。profileと全台の観測先を確認した際のSHA-256を固定する。次の例では `q` は `python3 scripts/drills/testnet_rfc_qualification.py --profile profile.json --profile-sha256 "$PROFILE_SHA256"` を示す。

~~~sh
q collect --hours 24 --output native-24h.jsonl
q collect --hours 168 --output native-7d.jsonl
q claim --claim "$CLAIM_ID" --output claim.json
q assess --review reviewed.json --review-sha256 "$EXTERNALLY_CONFIRMED_REVIEW_SHA256" > qualification.json
~~~

2つのcollectは同時に開始できる。worker eventと時刻を合わせ、各完了条件の前後に観測を連続させる。各処理は予定時間に加えて1サンプリング間隔を取得する。各回は4台とも同期済み・native import安定・通常ROLE・active lease・選択枝・profile一致を照合し、時刻、選択点、root、ROLE、leaseを新規JSONLへ逐次保存する。途中で欠損、オーバーラン、取得エラー、停止があった記録はそのまま残す。collectの終了コード0は採録終了を表し、実証はassessで判定する。claimは各台のmoving tipで同じClaimの受理済みreceiptを取得し、Original・Court・Final・発行の各該当blockが全台の選択枝にあることを確認する。実際の各Claim IDで必要回数実行する。

## 外部審査と入力形式

`reviewed.json` は運営者・審査者が**証拠の内容と由来**を確認して発行した記録である。呼出し元は、本物の審査者から確認済みのdigestを別経路で取得する。digestだけから、実世界の支配関係、秘密鍵の管理者、公開可用性、最終認定の発行者を推定できない。ドリル自身が審査者の署名や認証局となることはない。未取得の結果は該当groupを省き、達した工程だけ取り込める。

ルートに `schema: misaka-testnet-reviewed-evidence-v1`、`run`（runId）、`profile`（固定profileのSHA-256）を置く。以下の各groupには `decision: accepted`、`reviewer`（実審査者）、`evidence` を設定する。表の各資料は `evidence` 配下の同名キーで、値は `{"path":"レビュー資料からの相対パス","sha256":"実ファイルのSHA-256"}`。証拠はreviewed.jsonと同じディレクトリ以下に格納する。参加者の秘密鍵・seedを収録しない。

| group | 消化する証拠 | 機械照合の追加入力 |
| --- | --- | --- |
| independence | custodyAndControl、signedRoleRegistration、selectedReplayReceipts | group直下にclaim、claimReadback（claimコマンドの出力への参照）、actualControllers（受理済みMiner・G14・Gate Cのoperator ID→審査済み実管理主体）。3者の一致・重複、reviewerの実受理、control groupを照合 |
| publicRefutation | externalFilerCustody、publicMaterialAcquisition、paidFiling、selectedCourtDecision、originalDeadlineAndLiability | claim、claimReadback、filerController、partyControllers（元3役のoperator ID→実管理主体）。実取得・有償反証・当事者からの独立性と6時間の実公開機会・元期限内の責任を審査する。選択枝に元ClaimのClosedRefuted裁定を要求 |
| unattended24 / unattended168 | deploymentAndCollectorCoverage、interventionJournal、fundingJournal | samples（該当collectへの参照）、timingInput（同一実験・期間の通常worker実event入力への参照）。前者2群を別々に判定 |
| economy | observedIssuance、settlementAndPositionBalances、spendableReinvestment、naturalWinRateReview | claim、claimReadback。7日間の自然当選計測、元Work・原資・成熟・実費・発行保存則、分散環境での実支払と再投入、自然当選率の分布・統計上の限界を照合。平均目標は600秒。数値の許容幅は採択済み基準・外部審査に委ねる |
| certification | issuedCertification | `rfcs` 内の `0001`〜`0020` 各項目に対応する `rfc`, `adr` の現行文書SHA-256、`reviewer`、`decision`、`evidence.acceptance` を指定する。Mac試験の証跡と各RFCの適用範囲・公開の条件を照合した正式認定を参照する |

24時間・7日間の3つの監査資料はJSONを使う。いずれにもrun、profile、startUtc、endUtcを記載する。deploymentAndCollectorCoverageにはsourceCommitとnodeSha256ByPeer（P2P ID→実稼働候補の完全SHA-256）、実配備を確認した証跡を含める。interventionJournalとfundingJournalには全窓の記録が揃った場合のcomplete、およびmanualActions配列と、実際の行為履歴を含める。署名・手動資金補充・手動介入の発生や観測漏れはその通り記録する。timingInputは同梱の `isolated-resident-controller/timing/timing_analysis_v3.py` の入力で、観測期間、運転者別に監査したcoverage、予定機会、実worker event、選択枝とreorgを処理した自然当選記録を含む。

各peerについて観測の始点から終点までに選択block、blue score、DAA、native時計が進んだことを照合する。期間途中のreorgは許容する。自然当選は選択枝確定後のClaim・blockの識別子、実発生時刻または同一monotonic domainの計測区間を照合し、測定窓への算入・除外と矛盾する記録は未実証とする。Court・経済の評価では元の承認者、公開窓の承認ID、有償発行に対応する同一Final・Work・selected parentと消費確認を照合する。

assessの結果は標準出力へJSONで返す。終了コード0は全項目に必要な外部審査と観測の照合成立、1は不足または不一致、2は入力エラー。確定済みの認定は証跡として取り込む。Macのfixture、自己申告だけの集計、別世代の短期fixture、手動当選や短縮窓をTestnetの実測に含めない。

自然当選の計測窓は開始時刻を含み、終了時刻を含まない。境界をまたぐ発生時刻の推定区間は未確定として扱う。

4台のnative観測は、当選率の分母に使うworker運転窓の開始から終了までを覆う必要がある。収集をworker計測より先に開始し、worker計測終了後まで継続する。

無人運転は24時間・7日間でそれぞれ観測する。開始間隔と実件数は性能指標とし、600秒の上限や毎時6件の換算件数は課さない。観測窓は始点を含み終点を含まない。予定機会の欠落、重複、順序不明、世代引継ぎの未確認は合格に数えない。4台の観測頻度と平均当選目標は別に扱う。

Jobの開始間隔は `cycleIntervalsSeconds`、実推論の開始間隔は `inferenceIntervalsSeconds` に分ける。実推論は選択履歴上の元Job・lease・世代に対応する `inference_started` の実発生時刻を使う。同一worker、同一の起動時計、同じstreamで隣接する機会ごとの最初の開始を比較する。同じ機会の再試行と並行処理を後継に数えない。欠測・再起動をまたいで補間せず、実測できる組がなければ未実証とする。UTCは別の単調時計の観測が期間内にあるかの確認にだけ使う。Job開始・提出の時刻で推論開始を補わない。起動識別は実workerの単調時計名に含むboot、または明示した `boot_id` を使う。`jobsWithStart` と `jobsWithoutStart` に実推論開始を観測したJob数と未観測のJob数を併記する。間隔の計測だけで全Jobの実推論や完了は認定しない。

外部審査済みの deploymentAndCollectorCoverage には、対応する timingInput ファイルの SHA-256 を `timingInputSha256` に記録する。監督記録から通常workerが連続稼働した区間を `workerCoverage` 配列に時系列で記録する。各要素には `startUtc`、`endUtc`、稼働継続を示す真偽値 `running`、対象期間の予定機会を漏れなく照合したことを示す真偽値 `scheduleComplete` を含める。全窓の稼働を確認できない場合は未実証とする。ノードの応答だけでworkerの稼働を推定しない。

経済循環の判定では、元の認証済みWorkと証明書IDを4台のClaim記録から照合する。発行に使った後続Workとattemptの重複、発行DAA後の受理、EXEC基点の実数と記録された深さの不一致、個々の512ビット重みの合計と記録値の不一致を検出した場合は未実証とする。
