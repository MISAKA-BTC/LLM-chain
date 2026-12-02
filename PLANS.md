# 実装計画と進捗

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
