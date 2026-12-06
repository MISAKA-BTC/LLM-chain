# 実装計画と進捗

## 次回 testnet-12 更新の実行計画（2026-12-03）

起点は `pre@41479b695`。更新の完了点は、候補を管理4ノードへ配備し、同一選択ブロックの台帳 commitment と資産状態が一致すること。公開 Final、ブロック生成、決済、POSITION 売買はその後も継続する。各回は以下の成果が得られたときに閉じる。署名待ち・ビルド待ちで同じ調査を反復しない。

| 回 | 工程 | 次へ進む証跡 |
|---|---|---|
| 1 | 配備対象、仕様と実装の不足、バイナリ作成前後の依存を特定。 | 確認済み。旧4席の公開manifest、SmolLM2採択root、承認済み5取引の上限を再利用。現行コード上、登録HEX64には市場移行と初回復旧の有効化が両方必要。I17に独立SCHEDULEの公開元・選択枝readerが欠けている。 |
| 2 | TB1・旧Courtの容量と期限を確定。市場移行、当選target・難易度snapshot、保存量、Court期限、対象経済契約の適用境界をまとめ、各値に実測・仕様の根拠を付けて採択を求める。後継席の公開鍵と署名可能な保有者を確認。 | 適用前後の契約表、旧責任と通常処理の余裕、担当者・採択待ちの一覧。足りない測定だけ実施。 |
| 3 | SCHEDULEの独立VSS・freeze・publication・certificate、割当とnative RateClockを選択枝上の実readerに接続。active/staging DBの双方、生成・受理・一回消費を接続。並行して登録→FOW1→G14→Court、決済・POSITIONの入口と履歴互換を統合。 | 署名者の差で割当が変わらず、reorgで別集合に再利用できないことを含む実装と回帰ケース。未採択値は公開有効化しない。 |
| 4 | 全実装統合後にソース、Cargo.lock、toolchain、target・featureを固定し、許可を得て対象試験・最終ビルドを実行。 | commit埋込みを先に照合し、原則1回のLinux配布用releaseでcommit・SHA256・試験ログを保存。 |
| 5 | 同じ候補で実台帳リプレイ、restart、reorg、archival/pruned IBD、隔離環境の実モデル経路を検証。 | 旧債務・残高・commitment一致、旧版へ戻せるバックアップの復元確認。修正した場合は候補を更新して影響範囲を再検証。 |
| 6 | 配備許可後に有効化前に4台を協調更新。各unit・DB・席固有journalを保全し、起動バイナリ、genesis、schedule、同期と同一親のcommitment・会計を比較。 | 4台分のbefore/after、共通block IDとroot、復旧可能な退避先。途中で不一致が出たら公開有効化を見送る。 |
| 更新後 | 正規3署名によるTB1再始動、独立ROLE継続、市場移行・SmolLM2結合・MAD2認可・配分、実LLM→当選Claim→G14→Court→Final。元Ticketによる実ブロックと一回消費、MOE3決済、POSITION配分・購入・売却を追跡。 | 同じClaimから4ノードのblock・決済・取引IDと前後残高を照合。実票・自然当選・流動性に依存。 |

6回は承認、採択と候補検証が順調な場合の作業配分。I17の新規接続と回帰修正を考慮した計画枠は8〜10回。長い工程は次回に継続する。稼働中Hotfixの配備digestは `c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87`。前回バックアップの使い回しを避け、次回更新直前の各台の状態から取得する。

- IBMの同期済みtestnet-12でvirtual DAA 23,734、照会前後のsink `1c591ff155403bd1bed49f94a6a413adc48bfd7304464cfc7a9324f70b194f2c5f9addc7abdb5321c2ac21aa7f7275b1d952b4c0a443faf3e6a2f10d00453117` が一致。MAD2委員会未登録、SmolLM2の認可なし・停止なし。5取引のYES受付照合では、元提案の開示に加えて同じ選択枝の登録inventory・初回container root・結合DAAを確認する。Python 26試験通過。実署名・支出なし。

- MOE3原資テンプレートを作るNode側でも選択枝の保持Originalを読み、header hash・取引Merkle root・job reference・予約済みslotを照合。保持メタデータの破損を本文欠落と区別。CLIは有効化境界前に実候補のDAAで原資契約版を選ぶ。Rust構文・差分確認のみ、実原資・売買は未実証。

- 有償HEX64のオンライン採掘とG14再実行に、同期済み候補templateのblue score・DAAを使用。推論前にOriginalの受付、Courtの四期限、供給者署名鍵・手数料・責任期限を照合し、提出時にも最新の候補で再検査する。候補時計を取得できる経路ではblue scoreに1を重ねて加えない。実推論・公開Finalは未検証。

- TB1CEV02の受付で正規取引IDと署名済み本文を席別に保存。証拠期限後かつ最終事件の終結後の担保解放で本文を圧縮し、取引IDは維持する。ROLEの4件分41,784 Bをノード・署名前レビューに追加。取引の手数料負担だけから立証者を特定できず、適格者への支払いは未実施。

- TB1CEV02の正規矛盾証拠受付で、同じ状態差分に対象席のCourt事件を開き、元のBondと世代の資料枠を保持する。事件記録の本文とlotの元outpoint・indexを照合。正規の裁定・実回収と受取資格から事件を閉じる公開経路は未接続のため、公開有効化前に残る。Rust実行未確認。

- TB1HCR01の証拠保存下限に短時間freeze・release・公開参照・用途別資料を算入。段階8の3予約を同時に収容できることを設定読込と署名前レビューで確認する。各下限と共有枠の1 B境界を追加。公開有効化・実署名は未実施。

- SCHEDULEの受理側でcoinbaseと照合したcertificate commitment・blockをseedに結合し、生成予定とEXEC消費の両方で照合する。freeze・block・commitmentの個別不一致を扱う回帰ケースを追加。実reader全体と公開Finalは未検証。

- 次回IBM候補のビルド対象をkaspad・misakaの同一Cargo実行にまとめた。運用CLIの長形式バージョンから完全commitを照合し、各SHA256と鍵照合コマンドの有無を確認する手順を追加。ビルドは未実施。

- 後継4席の準備。指定4ノードの標準CLIと /root/t12/misaka のうち存在した実行ファイルの mining help で prepare-tb1-keys の表示を確認できなかった。次の成果物に misaka-cli の misaka を含める。既存席から公開資料のみを取得する --existing-only を追加。旧4席の認可と後継4席の鍵登録は別で、実鍵生成・実署名なし。

- TB1HCR01の未発効profileに、公開VSS資料の段階8予約下限を接続。EXEC・PANEL各470,000 B、ROLEは初回証跡込み501,073 B。Nodeの設定・割当判定と署名前レビューに同じ境界を適用。Python境界試験済み、Rust実行未確認。

- FinalとMOE3原資テンプレートが選択枝に保持したOriginal本文を共用。prunedノードで元blockのRPC本文が取得できない場合にも、保持本文と正規Claim受付の一致を検査する。Rust構文と差分確認のみ。実受賞・決済は未検証。

- 採択前の固定容量表を作成。＋236案を3世代の未決保持まで署名前レビューで照合した。表は公開presetから独立。単位と最大入力の論理量を照合後に採択する。

- SmolLM2認可の5件目（YES集約）で、投票中の委員交代後でも元提案の固定rosterを照合して手数料準備を継続できるようにした。同一tipの提案・commitment・登録済みmanifest・市場移行・予算を確認する。新規提案は現在の委員会を照合する。関連運用試験26件通過、署名・送金なし。

- 更新方針。第2工程の採択対象は固定profileの論理資源上限。VPS・ストレージ固有の追加計測を再始動条件から外す。公開VSSの4種は最大470,000 B／用途。IBMのDAA 23,721（sink 3eafa738…e40d8ba、照会前後で一致）でSmolLM2のMAD2委員会未登録、有効YESなし、モデル配分行なしを確認。testnetのFinal・決済を優先し、初回3署名と市場・MAD2認可の準備を並行する。

- 初回再始動と鍵登録4件について、Nodeが書く役務・Bond・鍵・認可の台帳値を計上。3署名なら計45,065 B、4署名なら49,693 B／ノード。既存行更新を含む論理書込量で、物理DB増分は未測定。

- ＋236案の6列の必要条件を整理。公開transportは39,804 B/block以上、段階8の合意上の保存量は2世代62,150 B以上。旧割当に未決caseが残る場合、元の3用途の段階8と1割当枠が追加で必要。署名前レビューで6列と枠数の制約を表示。I/O、実効verifier予算、実資料を含む保存上限は未採択。

- PANEL close＋236案を公開まで照合。既存161窓の最速公開は開始＋118 DAAで＋119〜120に到達し、最小排他的期限は＋121。152窓がclose後600秒以内。ROLE準備と重なる場合も2件送金・Court保護後の公開搬送余裕は315,394／24,296 Mass。全6列・世代重複と実署名は未確認。

- 第2工程で、共同ReadyとEXEC closeを通る163窓をOriginal搬送まで投影。PANEL close＋228 blueでは既測CPU推論267.188秒を確保できる窓が0。＋232／＋236では各161窓で確保、残り2窓はclose欠番。＋236案のPANEL公開期限とROLE容量の照合を続ける。

- 第2工程でEXEC closeの正確なblueと排他的な公開開始DAAを署名前レビューに接続。共通190開始点のうち共同Readyまで条件を満たす163窓すべてで＋220 blueのcloseは＋110 DAAより前に存在。実登録・freeze署名・公開は未確認。

- SCHEDULE Readyを既存workerの永続outboxに保存し、再送には最初の署名bytesを使用。復元時は席・round・計画期限・選択枝上のVSS終端と暗号化shareを再照合。未保存、破損、別枝を区別する。workerでのround発見、資金付き搬送、再起動実走は未完了。

- SCHEDULEのReady署名準備で、4席のVSS公開終端をNodeと同じ受理履歴から復元し、本人のcross-check・complaint・訂正shareを照合。roundと席に結合したjournalへの暗号化保存後にML-DSA-87で署名し、tip・import世代と生成packetを再確認する。通常workerからの呼出し・搬送と実行試験は未完了。

- 第3工程の独立SCHEDULE準備で、呼出元から渡されていたdealer終端を、選択枝で受理したVSS取引から4席分再構成するよう変更。交換・complaint・reveal・consistencyの境界を事前計画に固定し、VSSとReadyの合計走査量を制限。未発効codecの変更。署名worker・公開設定・実行確認は未完了。

- Finalのオンライン署名前準備でも、同期済みテンプレートから候補DAAを取得する。EXEC証明・元期限・原資予約の検査は署名前と再送前で共用。署名前の本文入力は既存の明示ファイルを維持。構文・差分確認のみ。

- 第3工程で、公開Finalの署名済み送信前検査も候補テンプレートのDAAで行うよう変更。EXEC closeとOriginal本文は選択枝の保持資料を優先し、欠落時はブロックRPCから取得して共通Final検査へ渡す。公開Finalの実送信・prunedノードでの実行確認は第5工程以降。

- 各段階＋2案でVSS条件を満たした166窓の共同Readyを再検査。EXEC freeze＋220 blue、公開開始＋108 DAAで86窓、＋110 DAAで163窓に候補あり。残る3窓はReady境界または搬送blueの欠番。署名前の履歴レビューにNodeと同じ両時計条件を追加。

- IBM選択枝512ヘッダーでPANEL先行準備の日程を再評価。最大件数1件/blockで、固定VSS終端と搬送機会をともに満たすのは共通190開始点中、最小幅0、各段階＋1は154、＋2は166。最小幅案を署名用の推奨から除外。署名前のRPC計測に候補日程の境界欠落・搬送機会検査を追加。

- 2送金保護案でPANEL→EXEC→ROLEの準備日程を試算。公開搬送の下限は94,407／249,108。EXEC・PANEL準備だけ逆順にすると共同ReadyとPANEL訂正が重なりtransient上限を5,956超過。署名前レビューに原因となる段階とblue・DAA位置を追加。相対日程は未採択。

- Courtと通常送金1件／2件を保護した場合のVSS公開4段階の下限を各用途48／96 blueと算出。既存193ヘッダーでの到達中央値62.32／123.80分。後者は2用途の公開VSS同時予約不可。容量レビューに各窓の収容数と下限を表示。採択値は未設定。

- 第2工程の後継計画レビューで、多世代の資料保持と前任ROLE公開・後継blueピークを合算して6列を検査。通常送金2件を保護する案のTB1上限は409,801／273,404、1件案は428,799／303,716。実計画の採択と実署名は未実施。

- 第2工程の通常処理保護を、旧Court 1件と標準送金1件／2件の形状で試算。候補71,201／196,284と90,199／226,596（compute／transient）を比較し、署名前レビューに実partitionでの収容数を追加。未採択。

- 第2工程進行中。既存193ブロックから、TB1下限を常時専有すると同じブロックに入らない取引を3件確認。最大超過は41,108 transient Mass。全48取引のwireを配備版と照合し、超過3件を含む42件は旧席準備、6件は旧licenceと確認。この標本にCourt搬送は含まれず、旧義務の操作上限と期限から別途保護量を求める。選択親でつながる193ブロックの54個の42 DAA窓では、TB1下限とCourt最大形状1件がtransient上同居できる機会は各72〜75件。DAA 23,689で21件の元時計を同一tipで取得。全件turn 42、進行中Court/DA sessionは0件、7件はvoided。両Mass列およびV11操作別予算を照合。単一Court搬送の保護量は仮定した形状で52,203 / 165,972。templateは実選出carrierのMassのみを控除し、未使用TB1予約は通常取引に利用可能。標本48件でselector Massを照合。通常処理を同時に保証する保護量の採択は未確定。[容量の採択資料](docs/evidence/palw/testnet12-tb1-capacity-adoption-review.md)。

- MinerとOriginal受付は登録時の同じticket_qualifiesで判定し、target同値を拒否することをソース照合。G14承認・不一致notice・Court資料応答は送信時に直前tipのDAAを使っていたため、Originalと同じ同期済み候補テンプレートのDAAで元期限を再検査するよう修正。Rust構文と差分確認のみ。実送信・Finalは未確認。

- SmolLM2初回bindingの署名前レビューが返したselectedTipを通常CLIの資金選択・previewに渡し、送信時は再審査したtipを実RPCで各broadcast直前にも比較する。tip変更時は予約を維持して再審査。CLIと運用例の構文・差分確認のみ。実送信・ビルドなし。

- IBMの同期済みtestnet-12でvirtual DAA 23,704、照会前後のsink `7c579b35119f0341a282805b9241da5262e00271e43674e49d7a31eac6d696e758ebabc127468a56e88103c74484dc94d66cb7aab9556ca38c9294a2e08faca8` が一致。SmolLM2認可用の承認済み2 outpointは登録者script・額（6,081,608,351 / 243,264,334,061 sompi）が一致し、両方とも未消費、照会対象mempoolに競合なし。binding署名前レビューも開始・終了時のsinkを照合し、同じ親を持つ兄弟tipへの切替を検出する。Python認可・予算試験25件成功。署名・支出なし、市場移行とMAD2認可は未成立。

- SCHEDULE Ready票の準備履歴でもfreeze・releaseと同じヘッダーhash・本文Merkle root検査を使用。選択枝の受理位置と照合した有入力のlifecycle取引を対象とする。同じヘッダーのまま本文が欠落した場合の回帰ケースを追加。構文・差分確認のみ。

- 工程2・3のSCHEDULE期限を既存193ヘッダーで比較。release開始をfreeze＋7 blue、期限を開始＋5 blueとした最速モデルは共通183窓すべてに収まり、中央値795.673秒、600秒以内0窓。実収録とパラメータ採択は未実施。旧RFC-0055 §5（6eee79eda）もRateClockのorigin・認証規則をactivation recordに委ねており、現行I17へ移せる具体式の根拠にはならない。

- RFC-0014 §3の公開先行期間0を明示設定した場合に、設定検証器だけがprofileを拒否する不整合を修正。公開と割当の署名slotは別々に検査し、正のpermit寿命を維持。設定fingerprintと境界の回帰ケースを追加。稼働presetは未変更。現行RFCはRateClockをparentとprofile更新則に結び付けるが、testnet-12向けのミリ秒への具体的な変換規則は今回の照合では特定できていない。

- SCHEDULEの送信前集約で、変更前は1席の破損packetで他3席も破棄し、各dealerに総matrix予算を渡していた。席別認証と受理側と同じdealer別予算を使い、有効な3席が収まる場合はその組を搬送する。予算27/26と破損1席・2席の回帰ケース追加。構文・差分確認のみ。

- SCHEDULEのfreeze署名者とcertificate受理側でReady終了・公開開始の境界検査を共通化。freeze・release取引とも選択枝の受理位置、入力、実ブロックのMerkle rootを照合する。境界ケースを追加、実行未確認。

- 第3工程のSCHEDULEで、選択枝で受理されたfreezeに対する3〜4席のML-DSA-87公開shareを検査し、席順のTB1REL01本文にまとめる処理を追加。通常workerからの資金付き送信、収録、実reader、実行試験は未完了。

- 第3工程のI17。1つのfreeze blockで同一workを異なるroundのcredit集合へ重複登録する入力を、各集合のcommitmentが正しくても拒否。現行形式のsnapshotでも解放後のlockから同じ重複を検出し、別blockの再予約を区別。回帰ケース追加、実行未確認。SCHEDULE専用RoundRef・FreezeIdと既存の署名済みrelease集合のcertificate検証を接続。producer/validatorはfreezeに束縛されたseedを要求。事前準備用RoundRefから、roster・Ready票によるqualificationと公開時のrelease照合を接続。Ready票用の選択枝readerを追加。受理済み取引のindex・ID・受理位置を照合してqualificationを検証する。release batchも選択枝の取引受理・公開位置から引き、署名票から再構成したcertificateをcoinbaseと照合するreaderを追加。certificate候補の選択親・予定blue scoreからcoinbase markerを組み立てる関数を追加し、受理側と再構成処理を共用。heartbeat templateにprofile有効時のSCHEDULE marker照会を接続。既存markerを優先し、候補の親・blue scoreを再照合。CloseHistoryにinstanceのacceptance data読取を接続。Ready窓・資源参照・公開窓を元計画とともにRoundRefへ束縛し、certificate生成と検証で同じ期限を再計算。SCHEDULE安定化の受理記録・3辺/blue差3/DAA差1と元4席中3署名を公開前後共通の再構成経路で照合。署名準備時に選択tipの未公開freeze行・正規席鍵・確認深度を照合し、network/世代/round単位の永続ロック後に署名する関数を追加。同じ選択tip・import世代と準備済みrosterで3票を集約する関数を追加し、Nodeと個別票検査を共有。署名前にReady終了・確認3辺・証明搬送・受理が元の公開下限に間に合う最小blue差を検査。share署名関数で受理済みfreeze・公開窓を照合し、投票外の席も同じfreezeに拘束。公開本文digestの永続ロックを追加。観測tip後に搬送を開始するため最短公開幅は4。workerからの起動・投票交換、独立VSS、元計画・公開候補を解決するCarrierHistory本体は未接続。

- SmolLM2 の初回 PALWART3 結合先としてユーザーが root `2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be` を採択。未署名bindingを正本へ保存し、運用試験に使用。市場移行の発効、登録者署名、公開台帳での受理は未実施。

- IBM の同期済み testnet-12、DAA 23,684（前後同一 sink `feb6f19dad4fdb1d0ca5dad468fd55155aac2552b5a37b64931e710e7ed94651bf86a9d93acafeb619b7183d6b74895e775ed96c39309c755573e0ee397cc6dc`）で再照合。配備版 getPalwProducerFacts が SmolLM2 に TIR_CLASS_CONTAINER_UNBOUND を返した。attempt の判定は登録クラスの選択状態に PALWART3 結合行が存在しないときのもので、未結合を確認。旧 BASE executor :5 の全 claim（truncated=false）を23,593の非終端一覧と比較し、同一21 ID・同一段階、openCourts 合計0。内訳は provisional 3、panel_bound 3、receipt_licensed 15。将来の Court 保護 Mass はこれだけでは決定できない。

- TB1 再始動ツールで保護量未入力をゼロとして署名資料を出力できたため、既存 Court・通常処理用の両Massを指定してから出力するよう修正。試算と既存署名の検査は独立。

- seat7 の getServerInfo で 26314 は未同期（DAA 19,224）、26354 は同期済み（23,683）。SmolLM2 の資金準備・受理照合と MAD2 CLI の profile 確認で同期状態を検査。Python の対象16試験成功、Rust は未ビルド。

- DAA 23,682 の対象4ノードで配備 schedule ID と264項目の一覧を照合。市場移行境界は応答に含まれず。seat7 の別サービスを区別する RPC ポートを [MAD2 運用手順](docs/devnet/palw-testnet-mad2.md) に記録。

- SmolLM2 の公開登録 manifest に元の投票用 mad2TermsHex を含め、承認済み運用ツールから登録・投票準備に同じ資料を渡せるようにした。rollout 原本と正本の公開抜粋は各々の SHA256 を固定。運用回帰15件成功。公開台帳のコンテナ結合状態は未確認。

- IBM DAA 23,681 で SmolLM2 のクラス・inventory 一致、MAD2 委員未登録、YES・モデル別配分行・市場なし。配備版の照会ではコンテナ結合を判定できなかった。mad2-admission の選択状態に TIR inventory と実際の PALWART3 結合 root・成立 DAA を追加し、同じクラスの結合前後を比較する回帰ケースを追記。Rust 試験・配備は未実施。

- SmolLM2 の委員会登録 CLI が読み取る[公開 manifest](docs/evidence/palw/testnet12-mad2-enrollment-public.json)を保存。IBM の DAA 23,680 で MAD2 plan ID と一致。MAD2AU01 の 20,980 bytes は旧計画と割当 terms に分解し、専用 domain の割当 digest を旧計画の commitment と照合した。version 1、epoch 0、f=1、異なる4鍵。旧TB1と鍵集合が一致し、権限は用途別の割当で判定する。登録・投票・支出は未実施。

- TB1 初回復旧の[旧計画公開 manifest](docs/evidence/palw/testnet12-tb1-predecessor-public.json)を rollout の委員会公開記録から取得。10,520 bytes の domain 付き SHA3-512 が testnet-12 の固定 plan ID と一致し、旧4席の ML-DSA-87 公開鍵を席順に照合した。後継計画への3署名は未取得。

- 受賞原資の BFT 役務照会を決済 fold と照合。原資 DAA で BMR1 policy・期間・計画を選び、元の委員会と支払先を検査する。旧契約は従来の期間を使用。受賞証跡19件とSmolLM2売買証跡13件の Python 試験成功。Rust reader のビルド、実台帳の決済・売買は未確認。

- V11 適用時の旧BASE単発申立てを合意コードと照合。想定57,677 BはOneMoveのobject上限34,000 Bを超え受付不可。1入力1釣銭なら単一申立てのtransient上限165,972。session・通常処理・既存Finalの異議予約は別途保全する。

- IBM の同期済み testnet-12（選択tip DAA 23675、照会前後同一）で MAD2 委員会未登録・SmolLM2 未認可を確認。TB1HCR01 の予約式と既存 carrier 形状から、公開窓を分けても既存Court・通常処理へ残せる transient Mass は最大250,892と算出。旧BASE契約との適合と採択値は未確定。

- SmolLM2 の投票 CLI は、選択台帳から開いた ballot と依頼の commitment を署名・手数料付き組立ての前に照合する。manifest の policy/version は元提案と照合し、委員交代後に新しい委員会を参照して元提案を拒否する重複判定を除去。Rust のコンパイル・実署名は未実施。

- MAD2 委員交代後の SmolLM2 有償認可照合を修正。RPC は提案・決定の元 anchor に固定した委員会を返す。投票前照合、YES の照合、5取引の手数料監査でこの委員会を使用し、旧応答は従来の commitment と掲載取引で検査する。Python の認可・予算試験23件成功。Rust ビルド、公開認可・送信は未実施。

- 初回 TB1 後継計画の署名前レビュー・公開 carrier 容量の Python 回帰試験 46 件が成功。期限切れの拒否と packet 未作成を検査する試験の旧診断文を更新した。ML-DSA-87 の分離署名は試験鍵で検証。公開網の旧席署名と有効化は未実施。

- 初回 TB1 の署名前に使う Python の RPC preview でも、署名 CLI と同様に testnet-12 の genesis と同期状態を照合する。別 genesis・未同期を拒否する回帰ケースを追加。署名取得・台帳適用は未実施。

- MAD2 委員交代・投票後の証拠受付（元枝 8edd9bccd）を既存の BMR 役務計画と統合した。公開 evidence_window_daa と定足数喪失時の恒久回復規則は未確定。
- aux212/C03 の原資付き permit は cold 復元時に Original または旧認証 Final の責任期限と照合する。旧 MOE3PAY1 の残余は元契約のまま。公開 burn 開始 DAA は未設定。
- 別実装の I10〜I13（基点 3d2788820）は公開 HEX64 経路へ必要部分を移植した。既存の監視 worker、証拠分割形式、BMR1 の回収を維持し、固定 Qwen の私設 wire・別の回収キューは追加しない。資料供給者の署名、取引ごとの中継 Mass、選択枝の資料による IBD 応答を統合。生成・ビルド・実機試験は未実施。

- I10〜I13 の監視 worker、資料要求・供給、反証の分割搬送、Court 裁定と責任 lot の回収・保持を I16・I17 の当選受付・容量予約・ExecCredit と統合した（統合 48c451825、受領側補完 7ea4ac7ee・fbfff5057）。公開 profile は無効。ビルド・実働試験は未実施。同一 Claim の公開 Final・決済、restart・reorg・IBD は未確認。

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

## 耐量子性修正（2026-12-03、添付版の検証記録）

本節は添付ZIPの基点 f010b24a0 とその変更後ソースについての記録。統合先preでの試験結果は別に記録する。下記の過去のBMR1実測・配備記録は今回の検証証跡として流用しない。

1. アドレスと鍵導出を変更禁止として元ソースを保存し、既存12語復元と4 network prefixの独立固定値を照合する。
2. UTXO要素写像をV1/V2に分離し、V1の全byte契約を保存、V2はfull-input SHAKE256と専用final domainを使う。selected-parent全UTXOの再計算と旧root照合を切替・reorgに接続する。
3. DB v8→v9はmetadataだけを同期更新し、旧行・世代を保存する。V2状態のtagを永続化する。pruning point自身のDAAでimport方式を決め、streamと実表の二重検査を行う。
4. 新規乱数生成を24語に限定し、入力拒否をwalletのclose/storage書込みより前に行う。既存12語のparse、import、鍵導出は維持する。
5. ML-DSA-87の検証backendと固定長検査を揃え、MAD2の共通検証で固定roster/定足数を確認する。TB1 channelの非canonical鍵・再利用確認を追加する。RFC-0006のsuite記載を87に一致させる。
6. 固定Rust toolchainで部品・認証・方式境界・DB・通常pipelineの試験とビルドを実行し、失敗原因を残す。結果は `docs/evidence/pq-hardening-2026-12-03.md` に記録する。

2026-12-04 JSTに実装と選択対象の検証を確定した。Rust試験は重複を除く74件が成功。アドレス関連35ソース比較・7独立固定値、UTXO V1/V2とTB1 contextの参照計算が一致した。kaspad（default EVMを含む）・wallet-core・palw-remote（private-tb1-tirを含む）のcargo checkも成功した。codegenのSIGKILLを受け、17件は同じtest.rsとproduction public APIを使う依存固定の外部projectで実行し、元ソース・検証規則は変更していない。全unit/workspace suite、release build・実台帳・複数ノード試験は完了扱いにしない。TB1とLtHash構成全体の量子安全性の定量的合成評価も未完である。

公開presetの `utxo_commitment_v2` は `None` のまま。公開採用には対象networkの発効DAAの固定、全参加ノードの更新、実台帳replay・複数ノード同期・切替負荷の検証が必要であり、この作業では実行しない。アドレスの変更や旧commitmentの上書きで互換性を解消しない。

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
- 後継計画の期限見積り用にIBMの公開testnet-12で選択親192区間を読取。DAA 23099→23195、blue 106400→106594、ヘッダー時刻差15,219.072秒、飛び越したblueは2、最大1区間の増分2。終点3532fe185fe1a3aec4f1c7c96fe9fccb5377a73304cdd23dd125b8f5c8801bf58dd7810cc911d1dc7950f525db8187e0a40c911becf3d6b05c34a6bd35003b37が取得後も選択枝であることを再照合。資源別容量・包含保証はこの標本から導出しない。
- TB1容量の初回負荷標本（docs/evidence/palw/testnet12-tb1-resource-baseline.json）。稼働RPCのPIDを固定し4台で30秒・5秒間隔。IBM/95/5/169の1コア換算平均CPUは55.8/6.0/6.9/55.2%、標本最大RSSは11807/2939/11887/9731 MiB。通信はホスト全体、I/OはノードPID。ブロック当たり・既存Court専用の値ではない。隔離Macの既存バイナリで各5回、dealer列公開検証0.19–0.21秒、多項式復元の既存試験0.04秒、プロセス間のdealer私信試験0.06–0.09秒。全件成功。全段階を起動した後継構成での予約単価は未確定。
- MAD2委員会登録単独は1取引、公開payload 20,980 bytes。既測定の同形式1入力・釣銭1出力のmass 37,575（payload 19,374 bytes）に1,606を加えて39,181、規定relay式の手数料と推奨上限は489,762 sompi。DAA 23,205でIBM RPCの前後sink一致、登録者の成熟済み0004533d…:2（6,081,608,351 sompi）が未使用。署名前に再確認する。登録CLIに既存bondを手数料元から除く選択状態チェックを接続。提案・技術開示・投票は別費用。資金承認・送信・新規ビルドなし。
- 1件のFinalに範囲を限定。RFC-0008の正常承認にMinerとの追加対話は不要。RFC-0006 §9–10の後継4席×3用途について、lease検査は12予約IDの非ゼロ・一意性を確認し、共同ReadyはEXEC/PANELのIDをQualRootに束縛する。公開batchには既存の件数・message bytes・復元matrix上限が適用される。これらの上限から、原期限付きの役務・資料保持の予約実体や既受理Courtとの同時履行余地を導出する実装は確認できず。次は対象1計画の各窓に既存予約を割り当てて差分を特定する。通常CPU再計測、最大BPS、同時Claim数、旧対話の負荷試験は対象外。既存VSS試験15回を再利用する。
- SmolLM2の現候補のMAD2経路は登録・提案・技術開示・3署名の集約の4取引。measurementなしの既存codecでpayloadは20,980 / 2,915 / 604 / 24,346 B、同形式の1入力1釣銭のmass固定部18,201、手数料489,762 / 263,950 / 250,000 / 531,837、計1,535,549 sompi。初回container bindingは別取引469,687、合わせて5取引2,005,236 sompi。DAA 23,218の同一sinkで登録者coinbase 0004533d…:2と0002221002a2…:1を確認。提案と開示は異なる入力を使用し、各段階の釣銭は確定後に再利用する。公開投票組立も登録bondの手数料使用を拒否するよう変更。資金使用・root選択・公的投票は独立、配備と選択状態の照合前に送信しない。
- 後継holderのConsistent/Ready草稿作成では、あるdealerのInvalidDataで後続dealer・他用途の検査まで毎回打ち切っていた。該当dealerを未処理にして再試行し、同じtipの独立dealerを検査した後で最初のエラーを報告するよう変更。公開署名や定足数は変更なし。独立ROLEのVSS私信・Ready検査は存在するが、release要求とbatch組立はEXEC/PANELのみ。次roster候補の安定freezeとROLE専用公開・選出は未接続。構文と差分のみ確認。
- IBMのDAA 23,220、同一sinkで旧予約21 IDと同じexecutorの全非終端claim（truncated=false）を突合。25 ID中4 voidedを除く21件はReceiptLicensed 13、PanelBound 3、Provisional 5。旧一覧外の4件はDAA 23,050–23,052受付。全25件のopenCourtsは0。現21件のreserveHardは31,613–33,052。ProvisionalのphaseDeadlineは過去でもbindBackstopは23,652–23,683、PanelBoundのphaseDeadlineは23,521。epoch 23,440を予約解放境界に使わない。これは当該executorの既受理義務の一覧であり、TB1 controlの保証帯域への換算ではない。証跡 docs/evidence/palw/testnet12-court-reservations-23220.json。
- 1件の後継計画の署名前レビューに、資金付きcarrier 1件ずつのcompute/transient massと段階別の最少収録ブロック数を追加。各用途のReady最少9件は195,498/396,432 mass、EXEC/PANEL公開batchは3席×3 dealerで29,394/74,736、4席×4 dealerで33,401/90,764。stock 500,000上限で各用途の公開段階が個別最大なら苦情5、訂正2、Consistent 2、Ready 2ブロック以上。異なる段階の最大値は同時発生を仮定しない。DAA 23,220のsinkから選択親12ブロックは全てcoinbaseのみだったが、既受理Courtの将来の容量を空きとして割り当てない。Python計算と差分確認、署名・ビルドなし。
- 当選候補限定Panelの設計をADR/RFC-0004に採択し、RFC-0006/0008/0009/0014/0020へ接続した。公開有効化境界は未設定。登録済みHEX64実行CLIにmine操作を追加し、実推論後のTicketを元登録のtargetと比較し、落選時はOriginal署名・資金取引の生成前に空取引列を返す。旧登録用Original操作を保全。native受賞時と同じ厳密比較を使用。登録policyの版付き束縛・native受付での強制・予約付替え・回帰試験は未完。構文と差分のみ確認。
- 登録済みHEX64のowner署名文脈v2でTicketQualifiedPanelを選択。資金付きEXEC closeの登録DAAでv1/v2を検査し、後からOriginal受付時のDAAでpolicyを再決定しない。有効化DAAは未設定。v2の認証済みOriginalは四RootからのTicket一致・厳密target・producer同意が成立した後にのみPanel intakeを生成する。証明のない旧入口はv2を拒否する。Minerの既存Original操作でもv2は落選を署名しない。版別の登録キー・target境界の回帰試験を追加しRust構文と差分のみ確認。実行、予約付替え、配備は未完。
- v2当選候補は、署名済み登録から導出した元予約IDについて、選択親と受付fold中の双方で同じclose・slot、元期限、open/live、claims=1、消費ベクトル0を要求する。検証済みpublic G14とPANEL索引が欠けるときはOriginal行を書かない。既存のclose・slot単位の一意索引へClaimを結び、同じ資金を再予約しない。EXEC資金予約の検査であり、期限別Panel/Court容量の事前予約・付替えの全検証は残る。Rust構文・差分のみ確認。
- 当選限定境界の登録検査を、HEX64 v1/v2に加えて旧固定モデルPrivatePaidQf1の有償EXEC closeにも適用。有効化後の新規登録では固定モデルprofileを拒否し、CLIも登録署名前に止める。境界前の署名済みcloseと既存Claimは元規則で再生する。3種類の文脈を実codecで読み、境界前後双方の可否を照合する回帰ケースを追加。Rust構文・差分を確認、試験実行・有効化なし。
- MOE3受賞側は元Originalを再認証し同じTicketとtargetを再検算するが、モデル認可は移行境界を渡さず旧決定行を参照していた。資金テンプレート、価格anchor・原資blockでの受賞検査、台帳決済、次blockの市場再試行を各状態のDAAと現行protocol cutに接続し、CLIも同じ条件を使う。旧期間では従前の決定行を参照。claim・work・attempt・sourceの一回消費と分配式は既存処理を使用。Rust構文・差分と呼出し元のみ確認、実決済・実行試験は未実施。
- testnet-12公開committee manifestのPANEL policy本文2,813 BをSHA3-512で既存のnetwork commitment 45c05435…0b759と照合。選出1席、1 closeあたりmax_originals=16。v2登録を含むEXEC closeで、同じPANELに入り得る全slotを当選率に依存せず数え、当該policyの上限超過を登録前に拒否する。0/1/16/17、policy欠落・不一致の回帰ケースを追加。これはPANELの1 close件数上限であり、既存Courtの期限別予約・資料供給容量は別途必要。公開本文と境界はPythonで確認、Rust構文・差分のみ確認。
- 全slot落選時のPANEL closeを静的に照合。holderは資料割当0件のpolicy carrierを生成でき、native側は選択親の認証済みintakeが空の場合だけ0件を許す。certificateのdraw件数0では個別の役務を作らない。空carrier・異なるpolicy・端数の割当の回帰ケースを追加。既受理Courtの並行履行、ROLE継続、実チェーンの空closeは未実証。
- 後継ROLEの資格確認を `tb1-successor-ready` の `ROLE/selected` で実装。照会時のselected tipと復旧計画からROLE固有のReady期限を引き、既存の署名・VSS再生で全dealerを検査する。期限前／該当blue位置通過時にcutがなければfound=false。1024 blueの照会上限超過はエラー。特定cutを指定する既存操作も維持。これは資格の照会段階であり、候補lease集合の安定freeze・ROLE share公開・roster選出は未接続。Rust構文と差分のみ確認。
- 次epochのROLE候補調査に `--t12-role-lease-inventory` を追加。指定block・state root・header commitmentに一致する公開testnet carriageから署名済みlease行をIDのbyte順に走査し、指定期間を全て覆い、BMR1のactive bondと保有lotに一致する行を列挙する。callerによる候補IDの手選択は不要。実UTXO残高・未決役務との容量競合・採択済み順位規則は別途freezeで照合する。Rust構文と差分のみ確認。
- TB1のlease担保と復旧計画の用途別予約を返す照会で、selected parentを照合した後もvirtualのUTXO残高を直接読んでいた。virtual差分を逆適用して、当該親に存在した額を同一read guardで取得するよう修正。未変更・virtualで追加／消費／置換・ストアエラーの回帰ケースを追加。Rust構文・差分のみ確認。ROLE候補集合のfreeze・容量検証・公開は未完。
- RFC-0006 §4の通常後継ROLEについて、lot単位の重み・鍵重複時の選出・SHAKE streamの解釈を一意にする未採択案を同節へ追加。Python hashlibで8候補の全順位ベクトルを算出。選出4席の同時予約・安定freeze・公開は未実施。
- TB1署名前のlease照会で同一tip・blue・DAAのcommitteeを照合し、旧計画一致、旧PREPARED不在、復旧世代未使用を要求。raw planでも全releaseより前に包含できるDAAがない場合を拒否。Python模擬応答で正常1・拒否9を確認。IBMの実RPC（testnet-12、DAA 23,244）は旧形式でselectedTip・bootstrapPreparation・initialRecovery等を返さず、未使用の証明は取得不能。署名・送信なし。
- TB1復旧のstable anchorを署名前lease照会に接続。指定tipのheader・GHOSTDAG・pruning pointからfinality点を計算し、署名対象anchorのselected-chain祖先関係を受付処理と共通の関数で確認する。署名前にtip・DAA・anchor・finality点を照合し記録する。Python模擬応答で正常1・拒否6、Rust構文・差分確認。公開ノードでの新RPC実行、正規署名、配備は未実施。
- HEX64 Minerとnativeは同じ登録targetの厳密比較を使用。Mine/Originalの事前検査にnativeのPANEL締切・slot使用済み照合を共通化し、次blockの最小blueで既に受理不能ならartifact読込・推論前に停止する。実受付では候補blockの実blueで再検査する。既存の二重Original fixtureにMiner側と共通の拒否理由を追加。Rust構文・差分のみ確認。
- G14再実行と選出席の不一致通知で、native承認と同じselected parent・chain・Claimのdraw照合を使用。再実行では実Originalと署名対象、1席、producer除外、期限の照合後にartifactとinventoryを開く。Minerも署名権限の照合後にモデルを開く。Rust構文・差分のみ確認。
- 当選限定登録の資金予約をMinerとOriginal受付で署名済みquoteのbond・登録class・最大報酬・close DAA・満了DAAに照合。受付foldは既存決済と同じ差分検査で、同じblock内で元予約が置換・増減した場合を拒否。正規のwindow離脱のみ許す。これは資金予約の同一性であり、Courtの期限別calendar・資料容量の予約付替えは未実装。Rust構文・差分のみ確認。
- Court役務calendarの予約APIをslot別hard deadlineの一括入力に対応させた。既存残枠を基にbytes/work/io/controlを期限順に仮割当し、全件成功時だけ更新する。既存の単一期限の入口も同じ処理を使用。既受理Court占有・期限違反・途中枯渇・成功時割当の回帰ケースを追加。HEX64登録からの全packet導出、保持stock、個別Claimへの所有権付替えは未接続。Rust構文・差分のみ確認。
- 登録済みHEX64のEOSありモデルでは、従来の最短traceだけで当選限定登録を受け付け得た。新規登録はowner署名前とnative EXEC closeの両方で、frame＋job＋全decode limitのtrace容量を要求。Original受付でもcloseの認証済みdescriptorから四木の件数を照合し、数値当選しても不正な件数の候補はG14割当前に拒否。旧登録は元の上限。早期EOS・最長実行・件数不一致の回帰ケースを追加。Rust構文・差分のみ確認。Court packetの実割当は別途未完。
- 当選限定Originalの受付でEXEC固定のHEX64 descriptorをClaim別に保存。Court資料応答のtemplate・受理で、このdescriptor・元attempt・要求index・trace rootに対するHEX64 openingを照合し、奇数幅の木の余分な兄弟を拒否。履歴Claimの資料ケース形式は維持。Minerはv2当選時に位置別trace・Readout・入力・結果をClaim名のjournalへ確定してから署名する。落選時は一時ファイルを破棄。奇数幅・異なるdescriptor・範囲外indexの回帰ケースを追加。Rust構文・diff確認のみ。journalから任意の要求位置の応答生成、予約付替え、実testnetのFinalは未確認。
- 当選限定HEX64のCourt資料供給を追加。paid_hex64の material_request_status で選択中のClaim・actor・要求block・traceIndex・期限を取得し、export_hex64_material_reply.py が保存したOriginal journalからその位置のTB1MREP1を生成する。material_reply は選択中のEXEC slot・Original・要求blockを再照合し、nativeと共通のopening検査を通してから手数料入力で応答を構築する。3葉全位置のwire完全一致、範囲外と改変拒否のPython試験2件成功。Rust構文と差分確認済み。Rust実行・公開台帳への応答・Finalは未検証。
- RFC-0004/0009のhard-deadline bucket分を接続。EXEC closeで署名済みの当選限定slotごとに、既存のCourt要求・funded escrowと同一の上限で一行予約する。Originalのfoldで同じ行の所有者をClaimへ変更し、別Claimの資金参照を拒否する。署名済みhard DAAを過ぎた容量索引はbudget clockで削除する。固定幅キー・任意Claim値をnative wireに登録。旧登録には行を追加しない。既存義務を含む満枠、付替えの総数保存、二重付替え・誤期限、期限境界、未使用行解放のRust試験を追加。Rust構文・差分のみ確認。期限bucket一行の予約と、各段階のbytes/work/io/control・保持容量・同時受付枠は別で、後者の全接続と実台帳検証は未完。
- 外部申立ての同時受付枠が有効な区間で、EXEC closeの当選限定slotと既存のin-flight Claimを元の上限で合算。異なるhard-deadline bucketのslotも同時占有に含め、既存Claimの初回申立権と進行中sessionを保護する。登録予約のClaimへの付替えでは占有数を維持。従来の受付診断も同じ残枠を使用。旧実測21/21は現在値として未確認。期限を分けた満枠・既存session占有・付替え・期限超過のRust回帰ケースを追加、構文・差分確認済み。Rust試験、実testnet、段階別サービス量と保持stockの検証は未実施。
- 登録済みHEX64の最大decode時に必要なOriginal本文と四木のleaf原文のbytesを、descriptor・job長・Readout幅とcodecから導出。署名前の登録出力とEXEC closeで同一式を使用し、各slotで台帳に記録。Miner・Original受付で認証済みcloseから再計算して照合し、Claimへの付替え後も数量を保持。Minerは実際のJSONL長を別表示する。既存ローカル実行証跡のTicket・Readout長・codec長によるPython照合はSmolLM2-135Mで28,544 B、tiny_mixtralで28,934 B。testnet対象モデルの実績ではない。Rust構文・差分確認。物理ディスクの予約、モデル本体・索引・複製、全役務の容量上限、実testnet実行は未検証。
- SmolLM2-1.7B候補に固定された旧ローカル審査reportのSHA256（97888f47…）、descriptor・artifact・job digest、Input／Answer root・四Root由来Ticketを再照合。入力100、出力2（上限到達）、幅2048の一試行で、正規leaf＋Originalは25,728 B（本文320、入力400、答8、Readout 16,896、Trace 8,104）。同じ試験当時の公開資料の割当済みdiskはProducer 40,960 B・Panel 24,576 B、artifact本体は別。公開chainの実Claimではない。新規登録用CLIは選択親の生存slot全体を未割当／Claim割当済みに分け、正規資料bytesの合計と親block・DAAを表示する。付替え・締切の集計回帰を追加、Rust構文・diffのみ確認。総保存上限は未確定。
- TB1後継ROLE用の読み取りRPCと収集スクリプトを追加。指定した役務期間を満たすleaseの台帳担保と選択親UTXOを照合し、32行ずつ走査する。空の途中ページを継続し、先端変更・重複・カーソル停滞・未対応RPCを拒否するPython試験2件成功。Rust構文・差分を確認。候補席数の実測、roster確定、後継計画の署名・有効化は未実施。
- 当選限定の3担当を同一入力 f1b6e6dda から分離し、主作業ツリーへ統合。fdb581179 はOriginal・G14承認・資料要求/応答・Finalの各取引群を既存compute/transient Massと照合し、既存割当＋未割当＋新バッチの正規資料bytesを保存枠と照合する。公開用の保存上限は未採択。1段階の収録可能性を確認する処理であり、全slotと既存Courtが期限までに収まるcalendarの証明は残る。担当統合時に共通Original検査を見直し、署名検査前に数値落選・四Root不一致を除外。4つのRoot・attempt・descriptor・Ticket改変のRust試験を追加。
- 95846d69d は後継4席の鍵所有署名・元4席中3署名の署名依頼生成、個別journal、集約検査。81d0310c7 は有償HEX64のYES署名前に旧市場の残債と移行状態を照合し、集約取引をnative MAD2検証に通す。稼働IBMの読み取りはDAA 23,280、元計画 d352aa5b…e0999f、稼働版のcommittee RPCに初回復旧・準備の状態項目なし。全担当統合後のRust構文と差分を確認。OpenSSL 3の試験用鍵で署名検査を含むTB1 Python試験5件成功。コンパイル、正規署名、資金使用、公開適用、実Finalは未実施。
- 当選限定Originalの最終受付条件を両方のnative入口で共通化。closeのDAAが切替後なら、担保を照合済みの当選予約を伴う候補だけがOriginal索引に入る。非有償のlocal EXEC登録からPanel仕事を作る経路を遮断し、切替前登録は元規則を保つ。資料応答のMass見積もりは、正規計算時のEnd 210 Bから、Courtが開示を受理するrecord上限4096 Bへ修正。1件の差はcompute 3,886、transient 15,544（現行係数）。G14不一致通知と参照取引のMassも追加。受付境界・資料4096/4097 BのRust回帰を追加。
- 署名担当f3af1e631の後継計画検査を統合。各保有者が署名前に自ノードで安定anchor、使用済み世代、4席の担保と共通期限を検査。モデル担当8660856e3の資金付きcarrier修正を統合し、手数料控除後の実際の釣銭からstorage Massを署名前に設定。TB1・署名Python試験7件、HEX64資料応答Python試験2件、変更Rustの構文・差分を確認。新規ビルド・実署名・送信は未実施。期限別の全slot予約と公開用保存枠は未確定。
- TB1役務の共通化。RFC-0006・ADR-0006・RFC-0012に移行境界、共通資格、独立ROLE選出、既存Bondの拘束、履歴義務を記載した。TB1RCV02初回計画、旧4席による認可検査、TB1KEY01鍵束縛、TB1CRF01候補固定、TB1CRA01割当を実装。予定境界は未設定。共通方式の実署名・4ノード適用・有償ClaimからFinalまでの実証は未実施。
- 共通方式の公開Ready検査、選択枝上のEXEC/PANEL joint Ready、ROLE shareの保管・署名前journal・公開証明の検査を接続した。TB1CHO01で事前固定した日程を開き、選出済み4席の鍵を照合して次epochを記録する。TB1CEV01は同一席・同一freezeの矛盾署名を受理する。共通役務違反のCourt終端・回収額と受取資格の接続、共通EXEC/PANELの採掘側release・実Claim、異議時のVSS訂正の公開は未完。PythonのTB1試験11件成功。公開testnetの署名、ビルド、取引、Finalは未実施。
- DAA 23,333の同一ブロックを4つの異なる同期済みpeerで照合した。PALW header commitment、親状態root、UTXO commitment、params・scheduleが一致。23,335のIBMではMAD2委員会未登録、SmolLM2-1.7Bの有効認可・MOE3市場・配分行は未成立。証跡は docs/evidence/palw/testnet12-four-nodes-23333.json。
- 93ba0dd75を基点に全適格Bond保有者からの選出へ変更し、共通EXEC/PANEL batch・certificate・役務ワーカーと4ノードの有償Final照合を統合した。RFC-0006 §10の段階別予約は未実装。現行leaseのID・Bond拘束・共同Readyを資源予約の代用にしない。署名前の計画でblue/DAA別のMassと、一枝・4 Ready dealer時の保存対象別論理量を算出する。保存量は公開キャリアと役務ファイルの内訳であり、物理容量・Court競合・枝変更時の上限は別途検証が必要。共通PREPARED、実計画の3署名、実投票、公開適用、実Claim/Finalは未実施。
- 共通TB1ワーカーは確定済みassignmentの運用公開鍵から自席と相手を解決する。successor-peers.json の共通方式は listen（ローカルIP:port）と endpoints（運用公開鍵のchannel_commitment小文字hex → 相手IP:port）を指定し、channel-{通信鍵commitment}.pub に各用途の公開鍵1952 bytesを置く。各commitmentは SHA3-512(ASCII "MISAKA/TB1/testnet12/holder-channel-key/v1" || 公開鍵)。当選していない参加者は待機する。旧custodyを同じディレクトリで引き継ぐ場合は legacy_journal_slot に元の席を指定する。旧assignment固定設定は従来通り。epochが変わると進捗キャッシュだけを初期化し、露出journalは引き続き監視する。席交代のRust回帰を追加、構文確認まで。公開境界・実ROLE更新は未確認。
- 署名前の容量表示に4席のVSS私設通信を追加。実装のwire幅から、各用途でdealer 12交換×9,238 B、cross-check 48交換×9,106 B、3用途合計1,643,832 B（再送・IP/TCPヘッダ除外）。通信時間および確保済み台帳容量とは別。公開対応のMass計算には加算しない。
- 初回復旧とROLE更新で、3用途×9段階の予約と同時占有を台帳に記録する実装を統合。共通PREPAREDは確定した共同Ready・用途別予約・元の運用鍵をcoinbase markerに束縛する。EXEC close・当選Original受付・PANEL close・公開証明・Court/Finalが元登録を参照するよう更新した。ML-DSA-65の共通役務と従来のbootstrap記録は個別に復元する。公開用容量、既存Court等を守る実配分、起動境界と正規署名は未確定。Rustは構文確認まで。
- MAD2採択後に既存Bond所有者が未配分の資本を対象モデルへ割り当てるCLIを追加。既存割当とseasoningを保全する。IBMの mad2-admission 読み取り DAA 23,341 で委員会未登録、SmolLM2は未認可、モデル別配分行なし。共通復旧Python 5件、TB1履歴・署名・候補走査7件、4ノードFinal照合fixture 1件が成功。試験用署名のみ。公開取引・実配備・実Claim/Finalは未実施。
- 公開VSSの各段階で、署名済みblue窓に取引を丸ごと収録できる必要条件を予約受付に追加。苦情・訂正・整合・Readyの最大件数、release batchと証明参照を既存Massで検査する。4席・Ready窓4 blueなら最大16件に1ブロックあたり4件分の枠が必要。先端競合・blueの欠番・既存Court義務を含めた配送保証は別途確認する。
- IBM DAA 23,346で192区間の選択枝とpruning pointを実測。先端blue 106,898、pruning blue 31,800、差75,098。64区間ずつのblue/DAA差は65/32、64/32、64/32。現行のfreeze公開はfinalityとpruning ancestryをともに検証する。各区間のヘッダ時刻で換算した追いつき1回は約69〜72日相当。署名前の --timing-rpc-port は3用途の期限余裕とEXEC公開からPANEL closeまでの余裕を表示。予測で閉鎖や公開を認可しない。証跡 docs/evidence/palw/testnet12-common-tb1-clock-23346.json。
- 共通VSS通信鍵を受理済み鍵登録から復元、handover後も元の役務で期限内のEXEC/PANEL要求を処理する。MAD2登録前のモデル別の移行債務を確認する入口を追加。MOE3受賞時に有償HEX64の元Ticket・同一ClaimのFinalを照合し、売買前後のPOSITION残高を同一state commitmentで読み出せるようにした。変更範囲のRust 21ファイルの構文、Pythonの復旧・残高等33件が成功。ビルド、正規3署名、公開取引、実Final/受賞/売買は未実施。
- EXEC・PANEL・ROLEの公開後、単一枝・1割当世代・4 dealer・新規通信鍵12個に必要な役務ファイル107個の論理量は1ノード97,169 B。4ノードそれぞれでDBと同じデバイス上に同じ長さの試験ファイルを置き、ディレクトリ込み462,848 Bを実測した。未決Court、複数世代、snapshot等を含む総上限は未確定。未裁定の不一致・未回答資料・未決裁定があるClaimはhard DAA後も資料予約を保持する修正を統合。証跡 docs/evidence/palw/testnet12-tb1-custody-allocation.json。
- 共通Readyは署名対象を先に永続予約し、再起動・枝替えで元の予約と異なる終了点のshareを書き足す経路を閉じた。既存ファイルを保全。OpenSSL 3で共通復旧Python試験7件成功。Ready再試行・Court保全のRust回帰は追加・構文確認まで。SmolLM2の正式投票には市場移行後の委員会登録、提案・開示の台帳受理が先行する。
- TB1RCV02の旧4席中3署名が、初回世代の基準params ID、初回復旧・共通役務の両有効化DAA、段階別容量policy IDを同時に束縛するよう修正。署名前のローカル確認・手数料支出前の確認・台帳受付で同じ規則を再計算する。初回profileに基準IDを固定し、後続版での履歴再生時も使用する。公開profileは未設定。OpenSSL 3でPythonの共通復旧試験8件成功、変更Rustは構文確認まで。共通役務の矛盾署名の証拠受付からCourt未決索引の設定・解放までの接続は要確認。
- TB1 freeze窓のMass検査に共同Ready（EXEC枠、payload 72 B、compute/transient 18,273/30,252）と候補固定（ROLE枠、236 B、18,437/30,908）を追加。1入力・釣銭1出力の搬送に必要な下限。復旧Python試験8件成功、変更Rustは構文確認まで。ROLE矛盾署名は選択親・DAA・元freeze policyを照合する。TB1CEV01は署名した席を特定できるが立証者・受取先を認証しない。現行QF1判決は有償Original専用で、共通TB1事件の正規開閉と回収は未接続。未決索引だけの登録、fee入力先への報酬、未回収元本からの発行は行わない。
- SmolLM2-1.7BのMac上の登録済みclass（1,866,691,136 B、SHA256 23ae215b…b45f）とtokenizer（9ca9acdd…e47c）を実ファイルから照合。IBM DAA 23,357、読み取り前後同一sink ec40d4ec…c1630 でauthorityEnrolled=false、effectiveAdmissionYes=null、market=null、モデル別配分行なし。稼働版はmoe3-migration-claims-page未対応。新規HEX64提案の生成と投票では、nativeが提案受付に使う初回復旧・現行プロトコルの両有効化境界を照合する。投票先は選択親にある当該modelのHEX64開示受付anchorに固定し、停止モデルへの有償YESを拒否。Rust構文・差分確認済み、ビルド・正式投票・公開Finalは未実施。
- 公開Finalに向けて容量・有効化境界、初回3署名、有償FOW1認可を別担当Goalに設定。旧監査に現れた3 executorをIBM DAA 23,359で再照会（同一sink、全3件truncated=false）。非終端の有償AttemptはBASEに21件、SmolLM2はこの範囲で0件。21件はBASE市場の変換中に待つ義務であり、切替後の委員会登録自体の前提には含まれない。公開snapshot用監査に、実際の市場移行と同じ判定関数によるClaim別表示を追加。docs/evidence/palw/testnet12-market-claims-23359.json。
- 容量担当の採択資料を docs/evidence/palw/testnet12-tb1-capacity-adoption-review.md に統合。計画担当は元4席の公開manifestと元計画IDを再現し、DAA 23,360で既知8本のactive Bondのoperatorが相異なることを照合。後継4席の選定と正規署名は未実施。FOW1担当は同一manifestから20,980 Bの登録payloadを再現し、DAA 23,359で支払候補2本のUTXOを照合。委員会登録489,762 sompiを含む5取引合計2,005,236 sompiを支出上限候補として承認依頼。資金使用・正式投票なし。
- ユーザーはSmolLM2有償認可のtestnet資金使用を承認。使用元はDAA 23,359で照合した登録者UTXOとその確認済み釣銭。委員会登録は489,762 sompi以下、container binding・委員会登録・提案・開示・3署名集約の5取引合計は2,005,236 sompi以下。再送・再構成時も同一予算で照合する。市場移行・各署名条件を満たしてから実行。現時点で支出0。ビルド・配備の許可とは別。
- 承認上限を正規の1入力構成で再計算。binding/登録/提案/開示/3票集約は469,687/489,762/263,950/250,000/531,837 sompi、合計2,005,236。bindingのsubmit-objectに --fee-outpoint を追加し、指定外UTXOの代用を防止。提案と開示を別々にbroadcastすると単独収録で手数料だけ消費し得るため、同一親・同一markerでのローカルテンプレート包含を実装中。支出0。
- 有償SmolLM2の提案と開示について、選択親・完全な署名済み取引2本・正規coinbase受付commitmentを固定し、通常の未競合取引と同じheartbeatテンプレートでPoWへ渡すローカル入口を統合（52f04e149）。元のCourt等の取引・3軸Mass・EVM内容を保全し、束を共有mempoolに個別送信しない。対象Rustの構文とdiffを確認。実行による包含と台帳受付は未検証、支出0。
- SmolLM2の5取引について、各段階に署名済み取引ID・入力・実費を一度だけ予約するSQLite台帳を追加（87dcd8009）。提案と開示の予約は一体で、再送は同一内容のみ許容する。一時DBの回帰3件成功。heartbeatの通常取引・EVM内容と3軸Massは最終coinbaseへの変換後にも照合し、公開用packetの読取はtestnet-12の正規genesisに限定した。送信・ビルドは未実施。
- TB1の4席・1用途の正常な私信交換は60セッション・署名検証120回。段階別の公開検証回数と既存測定の適用範囲を採択資料へ追記（c99802f76）。検証workの固定値と発効境界は未採択。
- bindingはdry-runで予約した取引IDを再構成時の送信直前に照合する。残る4取引は専用CLIで許可UTXO・確定釣銭の由来・未決支出・実費を確認し、共通予算へ予約してから署名済み取引を出力する。Python対象試験5件成功。IBMのtestnet-12でDAA 23,373の同一選択親を挟んで登録者UTXO 2本の額・script一致とmempool/orphanの未使用を照合（docs/evidence/palw/testnet12-smol-funding-23373.json）。実署名・送信・ビルドなし、支出0。
- 既存Mac debugバイナリで現行ML-DSA-65 Readyの正例224回と本文/domain変更の拒否を確認。32回×7群の中央値5.464 ms/件（d01299d1d）。公開復旧の容量レビューに、割当を閉じた後も残る段階予約の台帳キー・値1,958 B/割当と共有索引を追加（49f8ccf11）。OpenSSL 3使用の関連Python試験8件成功。どちらも本番向け容量上限の採択値ではない。
- MAD2の片方がmempoolに混入した場合、その取引と本文内の子孫だけを外し、Courtを含む他の取引で採掘を継続する変更を統合（e9da6be41）。Rust回帰は追加・構文確認まで。IBMのDAA 23,375で選択親ヘッダーのPALW root・128桁の取引ID・payloadのRPC形式を照合した。公開署名・支出・ビルドなし。
- 2026-12-02のユーザー決定をPRINCIPLES・AGENTS・RFC/ADR-0006・Goalへ反映。新規の耐量子署名は全用途ML-DSA-87。上記ML-DSA-65の5.464 msは旧方式の参考記録に限定する。新しい検証鍵は2,592 B、署名は4,627 B。Ready 1件は4,839 B、4席4 dealerのreleaseと参照に必要な最低量は57,010 compute／142,360 transient Mass（06f1f2463）。署名前レビューとnativeの予約判定を更新。既存方式で発行された署名・台帳は歴史的に再検証する。共通役務の生成・受付の87移行と実行検証は作業中。
- 共通TB1の87用版付き鍵登録・VSS・Ready・release・矛盾証拠の検証（8502c0242）および共通役務の専用鍵生成・通信・Ready・release署名（f98f830db、d307267e8）を統合。資金付きReady/ShareRelease作成時の旧4 KiB読取上限をcodecに合わせた。OpenSSL 3.6.3で一時鍵のReady署名を検証し、旧domain・旧tagの拒否を確認。署名前レビュー9試験、Ready試験1件成功、変更Rust24ファイルの構文を確認した。Rust型検査・実ノード・発効は未検証。VSS不一致時の共通Complaint/Reveal/Consistentを作るローカル入口は未実装。
- 共通VSS補正の生成と署名前対象保存（a4fe2a1b5）、署名・窓・fieldを検査する資金付け入口（b41615d69）を統合。Rust実行試験は未実施。公開Finalの期限調査で、holderのpruning待ちとNodeのnative finalized待ちが同じpruning点に依存することを確認。短期の期限設定だけでは解消しないため容量採択資料へ依存関係を追記。秘密曝露の安定条件・公開境界は未変更。
- 後継計画の署名前レビューで、EXEC・PANEL各公開期限のDAA余裕と、最初の有償OriginalがPANEL閉鎖に間に合うblue余裕を合わせて表示するよう変更（829aac2e4）。EXEC公開に余裕があってもPANEL閉鎖が先行するケースを含むPython回帰9件成功。日程推定は合意判定に使用しない。公開用計画の長期日程と短期RFC改訂案のどちらを検討するかユーザーへ照会した。
- SmolLM2の公開売買検査で、市場決済の直前直後を4ノードの選択枝から取得し、元報酬の購入・LP・Miner分配と供給量を独立計算するようにした。買い・売りの各受付区間も登録モデルの価格式、手数料丸め、市場とBond残高の実差分に照合する。同じ区間に別の市場変動があり差分が一致しなければ検証は成立しない。Python対象22件成功、Rustは構文確認まで。公開約定・売却代金の実UTXO・Finalは未実証。
- 短時間TB1をRFC-0006 §6・ADR-0006に設計案として追加。DAA 23,346の192 selected-parent区間から、各closeの3辺・Δblue≥3・ΔDAA≥1の二段待機は約8.0〜8.3分、証明包含各1辺を加えると約10.6〜11.0分。EXEC/PANEL/ROLE共通の深度・固定本文・ML-DSA-87の3/4署名を検査するRust部品と回帰ケースを追加し、構文確認。旧公開条件は稼働中。署名前ロック、枝をまたぐ役務の一意性、carrier・受付fold、holder公開とNode公開の統合、実行回帰・公開実測は未完。ビルド・配備なし。
- 短時間freezeの候補profileを既存の容量表と別domainで識別し、初回復旧の署名対象へ束縛。Nodeの予約検査と署名前レビューで、3用途それぞれのclose後のcertificate枠に14,277 B・32,478 compute／87,072 transient Massを要求する。未有効化。IBM DAA 23,409の直近192選択親区間で3辺・blue差3・DAA差1の履歴を再生し、条件成立までの中央値272.551秒、さらに1辺を含む中央値320.375秒（189区間）。実証明の包含・share公開時間は未測定。Python対象11件成功、Rust構文・差分確認。証跡 docs/evidence/palw/testnet12-short-freeze-depth-23409.json。
- 短時間profileのHolder側で、計画の予約に記録したpolicy IDとローカル採択profileを照合し、EXEC/PANEL/ROLEの候補集合・深度を確認してからML-DSA-87のfreeze票を作る処理を接続。秘密準備時にだけ作成するround別journalに署名本文をfsyncし、再起動後の異なるclose・破損・journal欠落を拒否する。3用途で1席あたり追加15,255 B（論理量）。現段階ではroster・4鍵の由来を固定するためcohort準備段階でpruning履歴を要求し、その準備待ちは短いclose確認の実測に含まれない。短時間profileでのshare放出は未接続。Python回帰11件成功、Rust回帰は追加・構文確認まで。ビルド・実署名・公開有効化なし。
- TB1SFR01の3票集約を資金付き取引の作成入口とNodeの台帳遷移へ接続。元share公開と同じ選択枝のPREPARED／ROLEから署名本文を再構成し、共通役務の予約policy、元期限、3席の署名、closeの深度と鍵の由来を照合する。台帳はroundごとに受理block・close・FreezeIdを1回記録し、pruned carriageの固定幅走査も追加。票順の正規化・重複席・短い票のRust回帰を追加し、変更Rust 6ファイルの構文・差分を確認。型検査・Rust試験・実収録・share放出・Finalは未実施。
- 短時間方式のHolderで、元roundの証明受理行にclose・FreezeIdが一致してからEXEC/PANEL/ROLEのshareを署名する経路を接続。署名前の曝露予約と署名直後の再照合を共通化し、再起動時に版付きmanifest・専用journal IDを照合。closeの枝落ちは当該roundに永続停止を記録し、確実に記録できた場合は他roundの再開を妨げない。証明なし・不一致・再起動・枝落ちのRust回帰を追加し構文確認。容量レビューのmanifest差分を含むPython対象11件成功。Nodeの公開batchと最終公開証明の短時間ゲート、実行回帰、公開Finalは未完。ビルド・署名・配備なし。
- ROLE後継割当のNode検証を短時間profileに接続。元round・close・FreezeIdに一致するfreeze証明の受理blockがshare batchの選択親以前にあることを確認してから、既存のVSS再構成・ROLE選出・担保検査に進む。EXEC/PANEL/ROLEの資金付きbatch作成でも、短時間profileでは一致する証明を要求。未知の予約policyは拒否。旧ROLEは元のfinality条件で再生。Rustの証明不一致・欠落の回帰を追加し、変更4ファイルの構文と差分を確認。EXEC/PANELのNode側publication切替・実行回帰・実testnetは未完。
- 218ecc135で短時間TB1のEXEC/PANEL公開証明をテンプレート生成・台帳受付に接続。share batchの選択親までに、同じclose・freezeの証明が受理されたことを検査する。遅延・別枝・履歴欠落のRust回帰を追加し構文確認。実行は未実施。新世代の鍵登録・ROLE引継ぎblockのpruning到達待ちは別に残り、世代開始から10分の公開は未実証。
- 初回共通TB1の署名前レビュー（--timing-rpc-port）に短時間profile専用の世代準備見積りを追加。最新の割当・4鍵がpruning点に入るまでの1回の待機を共有し、3観測区間のDAA速度と各用途の排他期限から余裕を表示する。DAA 23,346の既存観測なら約69.2〜71.7日。Python回帰14件成功、合意条件・署名・配備の変更なし。
- RFC/ADR-0006に長期の世代準備待機を外す未採択案を追加。初回認可は後継の鍵資料にも署名し、通常交代は独立ROLEで決まった後継の資料を前任3/4が認証する。親世代ごとに署名を一意にロックする前提、累積鍵侵害の限界、欠員時の停止と容量・IBD試験を明記。現方式の鍵・割当の安定判定はHolderとNodeで共通化しRust構文と差分を確認。実行試験・採択・発効は未実施。
- 初回後継鍵固定・独立ROLE結果の前任3/4認証を設計採択。TB1RCV03は元計画と4席の運用鍵・用途別channelを旧4席で認証し、正規のowner登録で照合する。TB1HCR01は元ROLE、4席、鍵、次計画・元期限、容量・担保を検査し、同一親世代の後継を1回記録する。先行認証と旧役務終了後の有効化を分離。署名workerは台帳から本文を再構成し、VSS準備時に作った永続ロックへ署名前に保存する。新profileのHolder/Nodeは認証済み世代と鍵を選択枝上で確認し、毎世代のpruning待機を外す。各世代の公開証明本文・署名を台帳に保管。CLIで前任3票から資金付きcarrierを組み立てられる。4ノード間での自動収集・送信、期限後の独立回復、実運用での鍵保管終了と回帰試験は残る。Python14+2件成功、Rust構文・差分を確認。公開鍵保有者の実署名・ビルド・配備・発効なし。
- 前任4席の既存接続で、同一ROLE後継の署名を席別に検証・交換し、最初に揃った3席の TB1HCR01 を保存する処理を統合。再起動時の証明再照合、異なる本文・誤った席・2票の拒否をRust試験に追加。証明の保存先は役務ディレクトリ配下の `handover-{genesis}/{parent_authority}.packet`。資金付与は `--t12-common-role-control` の `authorize_handover_packet` と `packet_file` で別途行う。差分・Rust構文のみ確認。実行試験、実署名・収録、公開Finalは未確認。
- 初回再始動の署名本文・確認資料・carrier出力を容量policyのdigest照合に結び、TB1RCV03の席順・operator・Bond・鍵commitmentを署名前に表示。鍵を固定するprofileの時間確認から不要なpruning深度問い合わせを除去。初回carrierの4鍵分256 B、通常交代のHCV1片道4,698 B、4席の各方向に1回で56,376 B、各席の追加論理保存上限33,724 Bを反映。これらはcodecとファイル形式に基づく値で実測帯域ではない。OpenSSL ML-DSA-87を含む対象Python試験18件成功。公開署名・配備・Finalは未実施。
- 2026-12-03 JST、testnet-12の各wRPC listenerを所有するPIDからバイナリを照合。4ノードのSHA256は既配備BMR1と一致。virtual DAA 23,446でsinkが一致し、直前に観測した共通anchorのheader PALW rootも一致。SmolLM2-1.7Bの登録artifactは候補inventory rootと一致、inflight 0。G14はPanel 1・事前ready 0。承認済みの登録者UTXO 2本の額・scriptを確認。これらの照会は市場移行や有償descriptor採択を証明しない。公開候補のSHA256は65169689…、状態はunsigned candidate。署名・支出なし。証跡はdocs/evidence/palw/testnet12-smol-model-23446.json。
- SmolLM2有償認可の事前確認を段階別に修正。従来は移行済みgenesis市場にも初回登録条件を再適用し、正規の提案・投票が停止した。登録後は選択親の委員会marker・policy・versionをmanifestと照合し、各genesis市場の移行中または完了の台帳行を確認。二重登録と未登録での提案・投票は拒否。BMR1基準e4da2f2d6にはpalw_current_protocol_v1がなく、開発版の既定値もNone。公開境界は未設定。対象Python回帰8件成功、Rustは構文のみ。ビルド・署名・支出・公開有効化なし。
- 初回TB1署名前レビューで、各段階の不可分なcarrierのMassと件数、全3用途の単一割当の6列ピークをnativeの区間規則で照合する。短時間公開3用途のDAA窓を重ねると、transient Massだけで596,832が必要で500,000を超える。順次公開案を採択資料に追記。1割当が収まっても既存Court・前世代の負担と競合しないことは台帳で別途確認する。対象Python試験22件成功、公開値の採択・署名・ビルド・配備なし。
- DAA 23,449のIBM公開testnetヘッダー193件で、EXECとPANELを同じ連続系列上で順に再現。各closeでselected 3辺・Δblue≥3・ΔDAA≥1と証明包含1辺を置き、最初の包含と同時に次のcloseが可能と仮定。両方を観測できた185開始点で577.970〜736.530秒、中央値638.155秒、600秒以内5件、先端打切り8件。重なる標本であり成功確率ではない。署名・share・実推論・当選Original受付・Courtは未計時。実乱数の公開・Finalは未実施。証跡 docs/evidence/palw/testnet12-paired-short-freeze-23449.json。
- 短時間TB1の3用途で、元のclose・選択親・import世代に照合して永続ロックした自席の署名票を、既存4席の接続で交換する処理を統合。役務ディレクトリの `freeze-certificate-{round}.packet` に異なる3席の証明を保持し、資金付与CLIは証明1本または従来の3票を検査する。EXEC/PANELの対象closeは引き続き正規release requestで指定。各用途のSFV1は全12方向へ各1回で56,376 B、3用途で169,128 B（再送等除外）。容量表は席ごとの最大4票と証明ファイルを計上。Python回帰23件成功。Rustは構文と差分のみ確認し、実通信・3席署名・収録・share公開は未実施。
- 通常ROLE世代交代が期限切れとなり正規3署名を得られなかった場合の個別回復案をRFC/ADR-0006に提示。元のROLE結果・登録鍵を復元できる事故だけを個別更新で固定する未採択案。公開条件・合意コードは変更していない。元期限内のfreeze票再送では保存済み票の署名と元journalの本文を確認する処理を追加。票があるのにjournalがヘッダーだけの場合は停止し、再署名や本文の再設定を防ぐ。Rust回帰を追加、構文・差分のみ確認。公開Final未達。
- commit事前検査に既存のutils build-script実行ファイルを直接使う経路を追加。SHA256 a930793836b46dfc29afbd8ff243afe13f42b672eb73b272b29fdbc90a636d6e で、通常・detached・linked・packed refs（単独とlinked）、ref更新、期待commit不一致と埋め込み無効時の拒否を確認。Cargoは起動せず、今回の確認範囲は既存実行ファイルが出すメタデータ。Cargoキャッシュの再実行判定・配布バイナリへの実埋め込みは最終ビルド時に別途照合。
- TB1HCR01の公開carrierについて、計算・transient Massが十分でも段階の搬送枠が不足する計画を、署名前とNodeの割当受付で拒否する処理を追加。例としてPANEL Ready 16件をblue幅8で運ぶ段階は9,678 B/ブロックが下限。旧profileの履歴判定を維持。Python対象回帰24件成功。Rustの境界試験を追加し構文・差分を確認。公開値・境界の採択、実行ビルド・実台帳試験は未実施。
- 署名前の容量照合にTB1全体のpartition外に残るcompute/transient Massを追加。TB1HCR01でどちらかを使い切る表は拒否。--protected-block-massで既存Court＋通常処理の独立算出値を与えた場合、片方でも足りなければ署名資料を書き出さない。未指定は未確認として表示。V11の34,000 Bは一部で再構成量を含み、保護Massの確定値として使用できない。対象Python試験25件成功。合意値の採択・新規ビルド・公開有効化は未実施。
- IBMの同一sinkでDAA 23,455に対象executor :5の一覧（truncated=false）と全21詳細を再照合。ReceiptLicensed 13、PanelBound 3、Provisional 5、全件openCourts 0。この21件に現時点で期限切れによる解放対象なし。次のPanel期限は23,521、Provisionalのbind backstopは23,652–23,683。旧役務を進める場合の適格席と専用費用はSmolLM2用5取引の承認とは別。
- Mac Studio上のSmolLM2-1.7B実資材と既存SDKで未署名bindingを再生成。保存済みBorshと全バイト一致（SHA256 7c340b64da102b5bf72c6068d093049b1aa519fe41bea83a0f8e086e3770961d）。初回binding手順にindex・segmentの実体照合を追加し、1,869,559,364 Bの正規segmentの通過と不一致の拒否を確認。登録者によるroot指定、公開台帳でのbinding・MAD2認可は未成立。
- SmolLM2認可5取引の運用手順を更新。選択親のTIR登録とinventoryを照合し、同じcontainerの登録済み状態ならbindingへの再支出を停止。後続4取引は指定rootの台帳受付を要求し、異なるrootで全段階を停止。Python対象試験9件成功、Rustの構文を確認。公開台帳での受付、署名・支出、ビルドは未実施。
- RFC-0004の当選候補限定Panelの有効化境界は関数内定数で、将来値を設定してもfork IDに現れなかった。登録時DAAに適用する専用Paramsを追加し、既存のfingerprint・schedule・fork IDに接続。全presetは未設定。市場移行は別のcurrent protocol境界で、登録済みHEX64にはさらに初回復旧境界が必要。None/never・境界前後・他network拒否のRust回帰を追加し、構文・差分を確認。コンパイルとRust試験、公開有効化は未実施。
- aux212-c03-integrationの未コミット作業から、BMR1責任lotによる当選資料保持を5b161c2f6で統合。未解決Court、拘束中または責任期限当日のlot、モデルの退任review中の資料を容量に計上し、同じ判定でGCから除外。責任期限・別claim・欠落lot・容量と解放の回帰2件を追加。Rust構文と差分を確認。permit保持、旧MOE3PAY1残額の元契約、cold復元との一致は引き続き未確認。
- MOE3の決済receiptは購入POSITION総量だけが一致すれば、LPとminerの内訳が1 atomずれても保存額の検査を通過した。quoteとreceiptの両方で購入額に応じた同じ整数配分を適用し、総額不変のずれを拒否するRust回帰を追加。独立計算を含む既存Python証跡試験19件成功。Rust構文・差分確認まで。公開決済は未成立。
- 195896392で当選予約の一回消費記録を受賞の可逆deltaに統合。新規当選Claimの所有者・予約・元の資料責任期限を結合し、資料の容量計上とGCは同じ期限当日を含む。全状態復元時は元Original期限とCourt窓から再計算し、permitとreceiptを双方向に照合。route単体の復元は窓を持たないため構造照合まで。旧発行分の処分権限は追加していない。Rustの境界・復元回帰2件を追加し統合後の構文と差分を確認。実行はビルド許可後。
- 公開SmolLM2の売却証跡をdf2a23bb5で統合。注文txid・model・受付DAA・move indexに対応する支払行を四者の同一carriageで追跡し、売却net・coinbase出力・選択枝での受理・queue消費を照合する。同額同宛先が複数でも、先頭最大8行の台帳順とcoinbase末尾の任意のinclusion bountyを照合して位置が一意なら採用し、複数の位置が残れば拒否する。注文観測Python試験7件成功、Rustの位置境界試験を追加して構文確認。公開売買・支払実績は未取得。
- 初回TB1後継計画の署名前レビューで、公開tipから各用途の最初のblue cutまで最低2の余裕と、認可期限DAA（終端を含まない）を同時に照合。HCR01＋timing RPC指定時、選択tipが既に超過していれば署名資料の出力を停止。観測した後続ヘッダ増分で受付可能・窓超過・観測不足を区別する。対象Python試験20件成功。実計画値、正規3署名、公開有効化は未確定。
- DAA 23,469のIBMで既存21件の共通classをPALW-BASE-0/rc（build_ledger、isBaseClass=true）と照合。TIR登録が必要なTirShardCourtAccusedの計測値はこの旧契約の必須量から除外できる。署名済みローカルCourt取引のseal・filingを比較資料に追加。BASEの全搬送上限・公開容量値の採択は未完了。

- TB1 容量レビューに旧 BASE-0 の class 別 close と署名済み申立ての条件付き Mass を記録。13件の保存済み replay は三根一致、実 leaf のサイズは未測定。
- 初回 TB1 再始動の新規署名入口を鍵固定 v3 のみに限定。専用 lease の旧署名生成を廃止し、元4席の既存世代ロックと履歴デコードを維持。署名資料の生成も TB1HCR01 に統一。Rust はビルド前。
- 旧専任 lease の VSS 署名4入口・release 要求・稼働 worker の旧チャネル搬送／秘密公開を削除。共通 ML-DSA-87、旧公開済み秘密の journal 監視、履歴検証を維持。Rust 5ファイルの構文を確認、ビルドと実行は未実施。
- 旧専任Holderのrelease署名・ML-DSA-65チャネルの送受信・新規custody作成をライブラリから削除。旧custodyの検査、曝露journal再開、共通役務のML-DSA-87送受信と予約済み署名処理を保全。変更5ファイルの構文確認のみ、ビルド未実施。
- IBM の testnet-12 DAA 23,477（sink f818c6d1313a400a076a8d5a756d900b1666f0a6e53275582622da73d5cd520fe5a93d8fe05aa2227e3389b23d2cce0030da08cbd2af0345dc12b470356c6c0a）で、承認済み原資2件の額・script・未使用・mempool競合なしを照合。小額原資6,081,608,351 sompiは DAA 14,267 の coinbase。binding手順で署名前と送信前に同一親・成熟・原資を再確認する。未署名・未送信。
- 旧 TB1RCV01 の署名依頼・carrier と専任 lease の新規生成を Python CLI から削除。保存済み元席・後継席署名の検証、旧 lease の原資・予約・期限の照会を維持。復旧関連23試験成功、旧出力オプション4種の拒否と履歴 lease の読み取りを確認。
- 公開4ノードの異なるpeerでDAA 23,477の選択header・親・PALW/UTXO commitment・carriageの親state rootが一致。各carriageは1,710,071 Bの先頭ページを照合。DAA 23,479の同一先端でtb1-committeeは旧bootstrap plan、ML-DSA-87、commonAdmission/QF1 active。配備版RPCにinitialRecovery/bootstrapPreparation欄がなく、正規3署名や後継計画の成立はこの照会では判定不能。原票 testnet12-four-nodes-23477-tb1.json。
- DAA 23,477 header が拘束する親のcarriage全1,710,071 Bを公開4ノードから別々に取得。SHA256 b4e5cb2bb315257ab88b428c80f41af35ea88e6e3e9c8928c25018281eb5e1b0。配備版 e4da2f2d6 の mad2_admission_authority は aux 212 の mad2-authority を読む。from_state の省略対象は claim-local であり、当該 Borsh キー列が全体で0件なので親状態に委員会登録行は存在しない。旧・共通TB1復旧行のキー列も0件。復旧 v3 carrier の受付は配備版に未実装。証跡 testnet12-four-nodes-23477-tb1.json。

- MOE3 復元監査：新規発行契約の未決市場原資が旧単発 retry 行へ移された状態を、checkpoint・carriage 共通検査で拒否する。旧原資の期限後拘束を維持。ソース差分のみ。復元・reorg・IBD の実行確認は未実施。
- MOE3 成立時の POSITION 配分検査を ae5b8dc9e から統合。購入額と LP 配分額から整数丸めで両受取量を再計算し、合計を維持した 1 atom の付け替えを拒否する回帰ケースを収録。Rust 試験の実行はビルド承認後。
- POSITION 売却代金の照合を df2a23bb5・99dca58c6 から統合。注文由来の payout 行を coinbase の順序付きバッチ・出力 index・消費まで追う。Python の対象7試験成功。Rust ビルド、4ノード実決済は未実施。
- POSITION 実証で受理直後の選択状態 DAA と署名済み注文期限を照合。期限超過・許容窓超過は残高差が正しくても拒否。最大窓は Rust 正本から取得。Python 対象8試験成功、公開取引は未実施。
- 公開 pre の 1af96d613 を基点に TB1・有償 FOW1 系列 ce817afe2 と aux212/C03 作業スナップショット 892097de5 を統合。旧 MOE3PAY1 の期限後残額は ADR-0016 の拘束維持を適用。SmolLM2・TB1 の Python 対象試験計40件が通過した。Rust のビルド・実行、履歴復元・公開 Final の確認は未実施。
- 初回復旧の新規署名資料・carrier生成を共通関数でも TB1RCV03 に統一。旧形式の提案照会を維持し、RFC-0006 §9.1 の適用範囲を明記。ML-DSA-87 テスト鍵を用いた3席認証を含む Python 20試験成功。公開4席の鍵固定・実署名は別工程。
- 初回認可1件と後継4席の鍵登録4件について、署名前の容量照会で既存Court・通常処理の保護Massを控除し、不可分な取引が収まる最小ブロック数を算出する。保護量未指定・他処理なしの下限は同居可能と仮定して2、初回認可を別ブロックに置く場合は3。公開網の期限・保護Massは未採択。
- 前項の2／3ブロック試算を訂正。Nodeは初回認可と各鍵登録に個別の lifecycle ブロックを要求するため、実装上の最小は1＋4＝5。後継4鍵が揃ってから新規VSSを最初のexchange cut未満で準備する条件も、観測tipを使う署名前照合に追加。公開期限の採択・実収録は未実施。
- IBM の公開 testnet-12、DAA 23,485 に固定した連続193ヘッダーを照合。認可収録から4席目の鍵登録まで毎選択ブロックに1件収録する仮定では、4区間のヘッダー時刻差は189窓で中央値318.330秒、95百分位372.247秒、最大385.079秒、blue差4〜5。認可直前の親から数えた5区間は188窓で中央値410.335秒、最大525.095秒。観測最大のblue進行にも合わせるなら、最初の交換cutは認可収録blue＋6以上が必要。これは鍵登録までの標本下限で、私信・VSS・再送・公開までの10分保証は未確認。原票 [選択ヘッダーと分布](docs/evidence/palw/testnet12-tb1-key-registration-clock-23485.json)。
- 有償SmolLM2の登録前に現物を照合。Macの登録artifact（1,866,691,136 B）、候補index（129,035 B）、segment（1,869,559,364 B）のSHA256が登録資料・運用手順と一致。署名前の3点照合を[手順](docs/operations/models/testnet12-smol-binding.md)に反映し、掲載したPythonで現物を検査。4 VPSの / と /dev/shm をそれぞれ同一filesystem内の通常ファイル・同一長で検索してSHA256を比較。登録artifactはIBM・5.104.81.23・169.58.232.113で一致、95.111.236.186では未検出。候補indexとsegmentの同一ファイルは4台とも未検出。外部配信・別マウント・圧縮保存は調査範囲外。登録者のroot選択、配布、実署名、台帳受付は未実施。
- SmolLM2 bindingの事前確認で、選択台帳から合意検証と同じ関数でActive登録者を解決。元Bond outpoint・ML-DSA-87公開鍵由来のアドレスを照合し、運用CLIも署名前に鍵から同じアドレスを再導出する。受理済みbindingの後続工程には現時点の登録者状態を追加条件にしない。対象Python 9件成功、Rust構文を確認。ビルド・実署名・公開送信は未実施。
- SmolLM2手数料の釣銭を再利用する際、履歴取引のpayloadを予算予約の段階と照合。bindingでは版・class・候補container rootも照合する。公開IBMのDAA 23,483で出力を含むgetBlock応答の取引ID・金額・script型を確認。保存済み未署名Borshの識別部が一致。別段階・別rootの拒否を含むPython 9件成功。実取引・資金消費なし。
- 公開Finalの4ノード照合で、保存したG14承認ブロックの実体も検査する。Final receiptの承認block・元Claimの原資参照・chain domainを照合し、Nodeと共通の関数で選出席の署名・元期限・coinbase markerを検証する。既存のreceipt単独・Original照合モードは保持。Python収集試験1件（成功・承認欠落・reorg等）とRust構文を確認。公開Claimによる実行は未実施。
- 公開IBMの同一sink、DAA 23,490で登録7 classのAttempt診断を照合。BASEを含む4 classは外部Court予約21/21、SmolLM2はTIR_CLASS_CONTAINER_UNBOUND。後者だけからCourt余力は判定できない。前回のPanelBound 3件は引き続き同phase（期限23,521）、Provisional 5件のbind backstopは23,652〜23,683。完了前に空席として扱わない。現行preの当選限定slotはEXEC close時に reserve_winner_court_bucket から既存予約と共通の受付枠を検査するため、同状態が有効化時にも続けば新規slotは満枠で拒否される。[観測原票](docs/evidence/palw/testnet12-attempt-court-23490.json)
- DAA 23,491 の同一sinkで旧PanelBound 3件を個別確認。全件rebound済み（22,480〜22,482）、openCourts=0、accusationPending=false、receiptPause.open=false。配備版 e4da2f2d6 の sweep_deadlines は deadline < ctx.daa_score で適用する。23,521までは期限内であり、現状が続くと23,522以降の最初の適用で2回目のtimeout終端の対象になる。Voidedは外部予約の対象外。3件の自然終端、同時新規流入と空き枠は適用後の実台帳で再確認する。[Claim別の観測](docs/evidence/palw/testnet12-rebound-court-23491.json)
- 有償HEX64当選候補用のEXEC登録ツールで、選択親の外部Court予約、既存session、署名するquoteの期限bucketをモデル読込・署名前に検査する。台帳適用と同じ受付条件を使用し、実予約は収録時に再検査する。満枠・空き・Claimへの付替えの前後に事前照合を加えた。Rust構文・差分のみ確認。ビルド・Rust試験実行・公開登録は未実施。

- MOE3 発行 outpoint が結合された受賞の復元時に、原資 DAA の役務 plan と BFT 支払済みフラグ・認可主体を照合する。旧市場未配分90 sompi、BFT拘束5 sompi、翌期間のplanがあるケースの復元回帰を追加。Rust構文・差分のみ確認。ビルド・復元実走は未実施。

- 4ノードの有償Final証跡の保存前に、Python側でも登録descriptor・同一attempt・四Rootと件数から元Ticketを再計算し、署名済み257-bit targetと厳密比較する。現行登録経路の固定値は2^255。既存HEX64ベクトル2件でtarget一致拒否・1大きいtarget受理・Root順序不一致拒否を照合。対象Python試験2件成功。実Finalの採取は未実施。

- 公開4ノードの同一sink（DAA 23,496）でヘッダーPALW commitmentと追跡中の旧PanelBound 3件・4クラスの受付診断が一致。3件は期限23,521のまま、配備版の受付診断は21/21。期限超過による空きは未観測。[4ノードの実測](docs/evidence/palw/testnet12-four-node-court-23496.json)

- 初回TB1復旧の署名前レビューは、観測したselected-chainの各区間で復旧後4件の後継鍵登録まで最初のVSS cutより前に収まるかを集計する。blue飛びと観測末尾の打切りを区別し、推定だけで有効化しない。旧v1公開計画のオフライン再読時の未定義変数も修正し、オンライン世代境界の照合は維持。ML-DSA-87試験鍵を含む現行22件と履歴3件が成功。正規署名は未取得。

- TB1HCR01の1席・3用途・後継認証完了時の保存レイアウトを4台で実測。稼働DBと同じデバイス上の隔離ファイル131個で各台259,369 B logical、712,704 B allocated、ディレクトリ込み761,856 B。旧87構成の125,899 Bとの適用範囲を採択資料に明記。実鍵・台帳操作なし。複数世代・Court・DBを含む総上限は未確定。

- SmolLM2の初回binding署名前・送信前の選択台帳照合を review-binding に統合。後続4取引と同じ固定SHA256の委員会manifestを一時コピーしてnative照合に渡す。元登録者、root候補、承認UTXO・成熟・mempool・同一親を確認。変更manifestをnative実行前に拒否する回帰を含むPython試験10件成功。実署名・送信・支出なし。

- POSITION売買の4ノード証跡に、元Finalと同じclaim・attempt・close・slot・reservationを持つ受賞ブロックのcoinbase出力を追加。発行outpoint・スクリプト・金額・原資DAA・消費済み予約と照合し、直後の選択ブロックで4台の受理IDを要求する。売却代金が支払待ちでも原資照合は先に保存する。既存Python経路試験8件成功、Rustは構文のみ。実受賞・売買照合は未実施。

- RFC-0016 §2.3の登録者あり市場で、現行境界以降の売買はowner、および採用版で受取権を持つcontributorのbondを選択台帳から解決できる場合に約定する。宛先不明時の旧fee burn・ownerへの振替を防ぎ、購入は既存の返金経路を使う。端数でfeeが0になる注文も同じ受付条件。受取bond欠落・配分0のRust回帰を追加。構文・差分確認のみ、ビルド・公開有効化なし。

- MOE3市場の署名前照会を実際の約定判定に同期。moe3-market の tradingAuthorized に登録者feeの受取先条件を含め、CLIは未解決の場合に署名・資金入力選択前に理由を返す。genesisと境界前後のRust回帰を追加し、変更4ファイルの構文・差分を確認。Rust実行、公開配備なし。
- MOE3 の cold 復元・pruned IBD の共通検査で、受賞記録と消費済み attempt の一対一対応を検査する。初期実装 382d08d76 から発行時に両方が保存されることを確認。重複・孤立した attempt を拒否する回帰条件を追加。Rust 構文と差分のみ確認し、ビルド・復元試験は未実施。
- 通常の TB1 世代交代を保存済み台帳から監査する読み取りコマンドを追加。tb1-ready-fixture --read-t12-handover CONFIG testnet-12 CARRIAGE BLOCK ROOT HEADER_COMMITMENT SUCCESSOR_ROLE_ROUND で ROLE 選出結果・後継4席の鍵 commitment・前任3席の ML-DSA-87 署名を照合する。退任済み世代も round を指定可能。試験条件を追加し Rust 構文と差分を確認。ビルド、実台帳の証明書での実行は未実施。
- IBM の testnet-12 で同一 sink（DAA 23,502）の照会前後を固定し、SmolLM2 の承認済み手数料原資2件がいずれも未消費、登録者 script・想定額と一致し、当該ノードの mempool・orphan pool に競合入力がないことを確認。署名・送信は未実施。署名時に再照合する。[原資照会](docs/evidence/palw/testnet12-smol-fee-sources-23502.json)
- SmolLM2 初回 binding の署名済み object を予算 DB の隣に保存し、再開時の送信 ID・費用上限を永続予約から復元する手順に更新。lookup は既存 DB を読み取り専用で開く。SmolLM2 Python 試験11件と Bash 構文を確認。公開署名・送信なし。
- SmolLM2 の後続4取引で、署名済み取引と費用予約を同じ永続DBトランザクションで保存し、標準出力喪失後に lookup --include-transaction で同じ署名済み本体を取得可能にした。提案・開示の一括保存、再読、異なる本体の拒否を含む対象Python試験12件成功。公開署名・送信は未実施。
- 短時間TB1の採択資料にfreeze証明・batch・公開参照の3収録を含む観測窓を追加。既存193ヘッダーで1用途中央値480.255秒、EXEC・PANEL通算は181窓中600秒以内0件（最短885.747秒）。実収録・推論前の楽観試算。署名前レビューの対象Python試験23件成功。
- TB1署名前レビューに1用途のcloseから公開参照までのDAA・blue差と排他的期限の標本下限を追加。DAA 23,485までの187窓は全てDAA＋3、blue＋6〜7。最速収録仮定はclose DAA＋4、さらに1〜2ブロック遅れる標本では＋5が必要。対象Python試験23件成功。期限の採択・有効化は未実施。
- SmolLM2 の Miner・Panel 共通の tokenizer.json（2,104,556 B）を Mac と4 VPSで読み取り照合。SHA256 9ca9acdd…888e47c と長さを含む keyed BLAKE2b の登録 tokenizer ID 57c55fb2…515ac2 が一致。/ と /dev/shm の同一 filesystem 内の通常ファイルで IBM 3件、95.111.236.186 5件、5.104.81.23 1件、169.58.232.113 6件。該当パスの存在を確認した範囲で、運用中の端末の設定や実Claimでの読込みは未確認。再現手順を binding 運用文書に追加。
- 2026-12-02 17:59 UTC、登録済み SmolLM2-1.7B artifact が未検出だった 95.111.236.186 に、Mac の一致済みコピーを復元。IBM と同じ /root/bmr1-rollout-e4da2f2-20261202/models/smollm2-1.7b-instruct.class.palwtir に、受信側で 1,866,691,136 B・SHA256 23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f を照合後、上書きなしで設置。設置後の空き 18,193,674,240 B。ノード設定・サービス・台帳の変更なし。候補container bindingと実Claimは未実施。
- 有償 HEX64 の Miner・G14 再実行が、認証済み EXEC close 内の一意な descriptor disclosure から base・frame を直接取得するよう統合。従来のローカル指定は照合用に維持。SmolLM2 候補の実 wire から base 218 B・frame 272 B と descriptor の一致を確認。Rust 構文・差分のみ確認、ビルド・公開推論は未実施。
- 有償HEX64でG14完全再実行が出力したjob token IDをFinal・Awardの作成端末へ引き渡せるようにした。両端末はEXEC枠の署名対象の件数・prompt rootに照合し、規定の公開用token開示を生成する。従来の元job・tokenizer方式は維持。Rust構文・差分を確認、ビルド・公開Finalは未実施。
- 公開IBMのDAA 23,512にて getPalwNodeStatus の fenceSchedule 末尾は22,850、schedule ID は 150dfc19b6ba278259e6b672bf91e0d9d275a1ac08372ad1dd10c9f3dac43b8d。preの初回TB1復旧（登録済みHEX64認可でも使用）の関数内固定Noneを独立の合意パラメータに移し、Params・schedule・fork IDに接続。全presetは未設定。境界前後・対象network・未設定の回帰を追加し、Rust構文と差分を確認。公開境界採択・ビルド・台帳有効化は未実施。
- 共通Bond役務の境界をtestnet-12専用の合意パラメータ・fork scheduleに接続。公開初回復旧だけを先に有効にすると旧専任leaseと旧復旧carrierを受け付ける期間が生じるため、共通役務が初回復旧時に既に有効であることを設定検証で要求。RFC-0006に明記、未指定・逆順・同時境界の回帰条件を追加。Rust構文・差分を確認、公開値は未設定。
- TB1初回世代の容量表と基準パラメータIDを関数内の固定NoneからParamsへ移し、合意設定・schedule・後継計画の署名対象へ結合。共通役務の境界だけを設定した場合、短時間公開・前任認証が欠ける場合、またはTB1がブロックMassを使い切る場合を設定検証で拒否する。公開容量・DAAは未設定。既存の署名前Python試験23件成功。追加したRustの設定・ID回帰は構文確認のみ。
- 公開IBMの同一sink（DAA 23,515）で追跡中3件はいずれもpanel_bound、期限23,521。新規当選slotは外部Court受付と期限bucketを検査したうえで別途資料在庫も予約する。その在庫上限が固定Noneで全slotを拒否していたため、当選限定の有効化境界に結合した合意パラメータへ移し、署名前の検査と台帳適用に同じ値を渡す。全presetは未設定、上限未指定・0での有効化は設定エラー。境界・ID回帰を追加しRust構文と差分のみ確認。
- SmolLM2の未署名HEX64候補（docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json）と既存リプレイの「2+2=」4 tokenで、当選限定の有償試行1 slotに必要な資料予約を算出。frameは9+64+17+6=96 token、最大生成2 token、幅2,048。decoder_spec.rs の maximum_work_material_bytes に従い、Original 320 B、入力・出力ID 408 B、Readout 16,896 B、Trace 8,104 B、合計25,728 B。登録時のTrace上限は最低102葉。同時に保持する既存資料・予約に加えて25,728 Bの空きが必要。これは公開パラメータの採択値でも実ディスク測定でもなく、TB1の段階別MassとCourt枠は別に検査する。
- 資料GCと復元のpermit照合を共通化。署名済み当選登録または発行原資に紐付く受賞でpermitが欠落していれば資料圧縮を中断する。どちらの識別子も持たない履歴受賞の読み取りを維持。Rust構文と差分のみ確認。
- I16・I17受領側 5139783be を 7583caed7 に統合。通常CLIとfixtureで有償登録のCourt・保存量・target照合を共有し、受賞原資の出力上限とv1/v2境界を維持。I17の将来slot割当は独立SCHEDULEとし、公開presetの難易度・target・ExecCredit policyは未設定。競合解消後の差分・Rust構文・依存宣言を確認。実carrier/RateClock reader、正規publication、コンパイル、復元実走、公開Finalは未確認。
- I17のcold checkpoint・pruned carriage共通の復元入口で、ExecCredit発行元の受賞、予約・freeze・署名ロック、消費済みslotとcursor、取消との競合を照合。解放済み予約の履歴は保持する。回帰試験のソースを追加し、構文と差分を確認。実際のIBD・reorgは未実施。
- DAA 23,523、公開4ノードの同一sink・PALW commitmentで旧PanelBound 3件がいずれも23,522にvoidedとなったことを確認。対象executorの非終端は20件（Provisional 2、PanelBound 4、ReceiptLicensed 14）。以前21/21だった4 classの配備版診断はBASEで拒否理由なし、他3 classは当epochのモデル機会枯渇。空き3枠とは推定しない。SmolLM2は引き続きTIR_CLASS_CONTAINER_UNBOUND。証跡 docs/evidence/palw/testnet12-court-after-panel-timeout-23523.json。
- 通常Minerは落選時に正常な観測結果と空のtransactionsを返す。output-packet指定時に提出不能な空ファイルを書いていたため、落選時は新規ファイルを作らず、同じ出力先に旧packetがあれば取り違えをエラーにする。落選・空の署名段階・既存ファイル保全の回帰を追加。構文と差分のみ確認。
- SmolLM2の未署名PALWART3候補を管理4台に配置。各ノードの既存TIRから重みを再利用し、index・segmentのSHA256がMacの候補と一致することを4台すべてで確認。パスとdigestは docs/operations/models/testnet12-smol-binding.md。登録者署名・支出・公開bindingは未実施。
- SmolLM2署名前照合がcarriageの対象親をsink自身と比較していたため、sinkが選択した親と対象親を照合し、親の適用後状態をcommitするsinkヘッダーのpalwStateRootを使用するよう修正。4台ともsink DAA 23,527、親23,526、両ヘッダーのrootは異なる。旧23,523証跡のheaderPalwCommitment欄はRPCのpalwCommitmentであり、同ブロックのpalwStateRootを今回別途4台で照合した。IBMの同一sink前後でMAD2委員会未登録、SmolLM2、モデル未認可、市場nullを確認。署名前Python対象試験8件成功。支出・署名なし。
- 初回TB1復旧より後に共通役務を有効化する設定はNodeが拒否するが、署名前の計画生成は両境界より後の開始日なら通していた。署名本文の生成前に同じ順序を要求し、同時境界・逆順の回帰とRust/Python共通digest例を更新。OpenSSL 3を使ったPython対象24件成功。実鍵の署名・公開値設定・ビルドなし。
- SmolLM2のMiner・G14用tokenizerを4台の候補containerに併置。各台で2,104,556 bytesの登録commitmentとSHA256を読み戻して照合した。モデル実行・署名・台帳変更は未実施。
- TB1初回復旧の署名前評価で、4席の運用鍵登録を選択履歴上に投影する際、最後に観測できた登録blockのDAAも元の役務期限と照合する。blueに余裕があっても期限ちょうどの登録を成立可能件数に含めない。Python対象試験3件成功。公開パラメータ、署名、配備に変更なし。
- TB1HCR01の2世代同時保持をIBMの台帳と同一デバイスで測定。全channel鍵更新を想定した1席分は262ファイル、ディレクトリ込み1,478,656 B。候補の運用保存量として容量採択資料に追記。公開profile・署名は未変更。
- 初回TB1で4鍵が揃った時点のVSS開始可否を、各用途の実workerのreleaseFromDaa条件で署名前に集計。既測189窓の4選択区間はDAA＋2。登録と私信開始の境界を含むPython対象26試験成功。
- 共通TB1の実worker間隔と既測193ヘッダーを使い、4席・3用途の全VSS私信に必要な待機時間を評価。共通blue締切が認可＋6では観測完了187窓中9窓が44.5秒未満、＋7では186窓中0窓。通信時間とDAA制限を含む公開値は未採択。
- TB1の後継鍵準備と席別の鍵束縛取引を通常CLIに接続。各席の既存ML-DSA-87署名処理をfixtureと共有し、通常CLIは現在のsinkと手数料UTXOを照合、署名済みpacketを排他的に保存してから別コマンドで提出する。Rust構文と差分を確認。ビルド・鍵生成・署名・送信・公開有効化は未実施。
- 初回TB1再始動の旧席による認可を通常のmisaka mining authorize-tb1-recoveryへ接続。既存fixtureと同じ選択台帳preview・鍵読込・一世代一本文の署名journal・排他的な署名出力を使用。Cargo manifestをoffline/no-depsで読み取り、Rust構文と差分を確認。コンパイル、実署名、公開有効化は未実施。
- 初回3署名certificateの手数料付与を通常CLIへ接続。指定sinkのヘッダー・選択親・carriageのcommitment、ローカルNodeのquorum preview、手数料入力を照合してpacketを保存。既存の通常CLIから別途提出可能。Rust構文・差分のみ確認。署名・費用使用・公開適用なし。
- TB1署名前レビューに復旧certificate＋4鍵登録の5取引分の費用を追加。通常CLIの1入力1釣銭で3署名なら3,162,273 sompi、4署名なら3,220,123 sompi。Python対象26件成功。Rustの実builder回帰を追加（未実行）。SmolLM2予算に含めず、実支出なし。
- 共通役務workerの署名済みReadyを通常CLIで照合・資金付与し、提出用packetへ保存する経路を追加。既存fixtureと署名検証・手数料作成を共有。ReadyのRPCは明示cutと従来のROLE/selectedに加え、EXEC/selected・PANEL/selectedの各固有締切から集計する。構文・差分のみ確認。実署名・費用使用・公開Readyは未実行。
- 通常CLIの fund-tb1-joint-ready を実装。同じsinkでEXEC・PANELそれぞれのReady締切、round、dealer定足数、未記録、EXEC freeze前の余裕を照合し、手数料入力を検査して共同Ready取引を保存。用途・round・tip取り違え拒否の回帰を追加。Rust構文と差分のみ確認。実収録は未実施。
- 共通役務の短時間freeze証明・release batchの資金付与を通常CLIに接続。元のpurpose/closeに固定し、fixtureと組立・署名検証・復元処理を共有。選択台帳に従って各段階を個別に保存・提出する。Rust構文と差分のみ確認。実公開・支出・ビルドなし。
- 通常CLIでEXEC・PANELの公開参照取引を作成可能にした。元のclose、batch親と現在のcarriage、選択チェーン上の収録body・coinbaseを照合する。構文・差分のみ確認。実certificateの収録、Final、I17のSCHEDULE receipt接続は未確認。
- 2026-12-03 04:37 JST、公開testnet-12の4台を読み取り照合。DAA 23,547、blue score 107,308、選択block fe8e2f040cc7dad1…156642f75 で親・PALW/UTXO commitment・親state root・合意設定が一致し、4 peer IDは相異なる。169.58.232.113の対象JSON RPCは26354（26314は異なる設定で未同期）。IBMの稼働RPCは tb1-committee を返すが tb1-successor-joint-ready は unknown view。後継共同Ready・新規有償Finalは未確認。実測ファイル fleet-20261202T193723Z.json はローカル claims-evidence に保存。
- 公開IBMノードの同一sink前後（DAA 23,549）でSmolLM2のMAD2委員会未登録、effectiveAdmissionYes=null、market=null、配分行なしを確認。5取引の署名前レビューに、ローカル設定のgenesis・合意パラメータID・有効化スケジュールIDと稼働RPCの照合を追加。市場移行の採択境界をローカル設定だけで成立扱いしない。Python対象14件成功、Rustは構文のみ。署名・支出なし。
- 公開4ノードのSmolLM2受賞・売買の照合を拡張。受賞元の選択親で署名済みPanel支払先・同periodのBFT planを開き、受賞前後の受取人別未払行から、順序付きcoinbase出力と4ノードでの受理まで追跡する。既存残額との合算時は受賞寄与額と出力額を別記。BFT planなしの枠は未払いとして記録。Python対象9件成功。Rustは構文のみ。実支払・公開Finalは未確認。
- 通常CLIの有償登録・実計算前に、指定blockが選択チェーン上にあり、carriageの親・commitmentと一致することを照合。G14は採掘Originalの再実行前に受付と共通の署名・EXEC登録・四Root由来Ticket・登録時target検証を使用する。既承認・反証済み・期限後の承認処理は実推論前に終了。構文・差分のみ確認、公開推論と署名は未実施。
- 共通役務の公開VSS（complaint・correction・consistent）の署名済みpacketを通常CLIで検査・資金付与する入口を追加。用途別roster、ML-DSA-87署名、選択チェーンの先行cutとblue score、現在sink、手数料入力を確認して提出前packetを保存。各取引の手数料試算・builder回帰を追加。Rustは構文のみ確認。初回3署名・VSS送信・支出は未実施。
- 共通TB1の係数・署名journalを初期化する際、公開用markerの永続化直後に停止すると秘密材料のディレクトリが見つからず復帰できない順序を修正。割当単位の保存先を先に永続化し、同じ材料の公開だけを再開できる。旧markerのみが残る場合は再生成を拒否。中断位置2種のRust回帰を追加（未実行）、構文と差分確認。運用資料にworkerの公開VSS packet名を記録。
- TB1の署名前レビューに、鍵登録後のEXEC・PANEL公開用制御取引の内訳を追加。苦情がない場合はネイティブworkerの規則に従って公開consistentを0件とする。各用途3 dealer・各3 Ready・3 releaseなら25取引7,579,650 sompi、4 dealer・各4 Ready・4 releaseなら39取引11,744,774 sompi。ROLE・採掘・Court・再送・初回5取引を除く。Python対象27件成功、支出なし。
- TB1HCR01容量表を照合し、3用途の私信交換・苦情・訂正・整合確認・Ready・release・certificateで検証作業予約が0でも、他列が正なら通ることを確認。新profileの設定検査、初回・通常交代の割当受付、署名前レビューで拒否するよう修正。21箇所とpartitionのゼロ値を含むPython対象27件成功。実測単位・十分な予約量・有効化境界は未採択。Rustは構文確認のみ。
- I17のSCHEDULE受領側で、EXEC_SLICEがslotとcreditを占有する前に、実headerのnetwork、選択親、receiptの署名anchor・producer、slice形状・payload rootを照合する。履歴の読取失敗はローカルエラーとして返す。正常例と6種の不一致の回帰を追加。Rust構文・差分のみ確認。正規publication reader・公開Finalは未確認。
- 有償EXEC登録の通常CLIで、開いているEXECのblue score・release DAAとCourtのtrace葉数上限を鍵・artifactの読込前に照合する。登録窓はvalidatorのPREPARED照合、remoteの登録・投票と同じ判定に統一。境界回帰を追加。構文・差分確認のみ。選択headerがcommitする親stateと、次のcloseでfreezeを束縛する実際の選択親の対応は引き続き確認が必要。
- 通常CLIの有償HEX64登録で、台帳照合に使うcarriageの親と、次のEXEC closeがfreezeへ含める選択親を分離。request.parentは現在sinkに固定し、出力にfreezeParentを明示。提出時も最初の送信前にcloseをdecodeし、その親のfreezeでPANEL支払指図の署名と登録窓・sinkを確認する。ノードは引き続き実templateの親で検証する。Rust構文・差分のみ確認、取引送信・公開Finalは未実施。
- TB1共通Readyのnative検証時間を切り出す任意実行の対象試験を追加。4つの公開テスト鍵で受理・別鍵拒否を確認後、合意側のverify_common_readyを各64回・5組計測する。IBMの既存releaseディレクトリでは当該テスト実行ファイルを確認できず、今回はRust構文・差分のみ確認。実測、容量採択、後継3署名は未実施。
- 2026-12-03 05:07 JST、公開4台は同一sink（DAA 23,558）・親・PALW commitment、異なる4 peer ID。全台でSmolLM2の委員会未登録、有効YESなし、市場なし、モデル指定配分行なし。IBMで承認済み原資2件（6,081,608,351／243,264,334,061 sompi）は金額・scriptが一致し、当該入力を使うmempool取引0件。署名前チェックを公開genesisと選択親headerのDAAにも固定。Python対象14件成功。資金未使用。照会記録はローカル claims-evidence/smollm2-{mad2-20261202T200754Z,fees-20261202T200846Z}.json。
- IBMでJSON RPC 26314を所有する稼働PIDのバイナリSHA256が公開Hotfixのc06b3e6b…09ae87と一致。DAA 23,560の同一sinkで、genesis Qwen 8k旧市場はopen、準備金161,246,540,513,507 sompi。Hotfix e4da2f2d6のCommonAuthority適用は旧市場が存在すると委員会行の書込み前に拒否する。SmolLM2の登録bond・inventoryは承認対象と一致し、bondはactive。公開署名前の診断を移行境界未設定・将来DAA・市場照合欠落に分けた。署名・支出なし。生の照会はclaims-evidence/smollm2-enrollment-20261202T201138Z.json。
- 公開IBMノードで市場・holder照会の前後とholder RPCのtipHashが一致（DAA 23,560）。Qwen 8kは在庫311,587＋当該holder 10,000＋retired 178,413＝500,000 whole POSITION、baseも241,077＋198＋258,725＝500,000。Qwen準備金161,246,540,513,507 sompi。既存のDAA 22,933実台帳fixtureの市場移行回帰に、旧holderの1兆atoms償還・再償還時の差分0・他市場保全・償還単体のundoと全差分redoを追加。構文のみ確認。実市場移行・償還・売買は未実施。ローカル証跡 claims-evidence/market-holder-20261202T201328Z.json。
- 初回TB1HCR01の署名前レビューで、ROLE freezePolicyを通常交代用CommonRoleTermsから、そのnext_scheduleを400 BのScheduleOpeningから再計算する。署名対象を出力する前に役務期限・後継EXEC/PANEL順・strideと次世代への加算上限を確認。両commitmentの不一致、正しくcommitされた進行不能なstride、ROLE placeholder違反を含むPython対象29件成功。後継者は実ROLEで選出する。運用計画の値・署名・公開有効化は未確定。

- 通常CLIに ROLE 候補集合の freeze と後継席割当用の参照取引の作成を追加。freeze は選択 tip の ROLE Ready quorum と既定 policy を照合し、割当は元 freeze と選択枝の公開 batch・署名済み share を照合する。Rust 構文確認のみ。実署名・包含・世代交代・公開 Final は未確認。

- 通常世代交代の `mining fund-tb1-handover` を追加。holder が保存した TB1HCR01 を、選択 tip の実 UTXO を読む RPC から validator と共通の受付関数へ渡し、要求した後継 authority ID と一致する場合だけ手数料付き取引を作成する。実署名の取得、送信、台帳受理、後継世代の開始は未確認。変更した Rust 6 ファイルの構文と差分の空白を確認した。

- 通常世代交代の開始取引 `mining fund-tb1-epoch-start` を追加。指定 tip が commit した親状態から後継認証・公開鍵・3署名を照合して schedule opening を取り出し、旧公開窓の終了、新世代の開始窓、選出席、段階別容量を確認して TB1CHO01 を作成する。手数料付き packet の送信・包含と次世代の VSS 開始は未確認。

- 通常CLIの署名済み Original 送信時に、推論開始後の締切経過や予約失効を検出する照合を追加。送信直前の選択tipがcommitした親状態から EXEC の登録・seed を開き、同一の四Root・Ticket・固定target・署名・原資・Panel締切を再確認する。実際の包含時スコア、coinbase marker、採択はvalidatorで判定する。Rust構文と差分のみ確認。実送信・Finalは未確認。

- 通常CLIに公開testnet-12用の読み取り照会 `mining review-mad2-enrollment` を追加。公開genesis・params・scheduleと指定sinkを照合し、委員会・市場移行・登録者・containerを表示する。既存の手数料予約前レビューと読取処理を共通化した。予算・認可準備のPython回帰14件成功。Rust構文確認のみ。登録・支出・投票は未実施。

- 2026-12-02 20:29 UTC 公開4ノードのサービス別JSON RPC（IBM 26314、5.104 26344、95.111 35354、169.58.232 26354）で、DAA 23,566 の同一ブロックが各選択枝にあり、header の PALW state root と params ID が一致することを確認。4台とも MAD2 authority 未登録、SmolLM2 authorized=false。IBM の旧Qwen市場は open、準備金161,246,540,513,507 sompi。台帳書込み・署名・資金使用なし。生の照会は claims-evidence/fleet-palw-admission-20261202T202920Z.json と ibm-admission-20261202T202819Z.json。

- 通常CLIの `mining sign-mad2-model-vote` を追加。指定した公開tipのモデル・投票中anchor・期限を確認し、親状態に記録されたdescriptor・committee・commitmentに対する自席のYES／NOだけを既存journal経由で署名する。fixtureの提案照合・票集約処理をCLIライブラリと共通化。実鍵による署名、委員会登録、有償認可、ビルドは未実施。

- MAD2提案・開示のpacketで、RPCが照合した親状態とheartbeatが次に採掘する選択tipが1ブロックずれる問題を修正。両hashを保存し、minerは直接の選択親関係、期限、取引とnative markerを照合する。委員会登録・提案・集約票のbuilder出力を元の手数料予約と同一DB transactionで保持し、中断後も再署名せず復元可能。Pythonの予算・認可試験16件成功、Rust構文確認。公開収録・支出は未実施。

- MAD2の委員会登録・集約票もheartbeatのローカル入力に接続した。手数料予約DBから署名済み取引・元の親・markerを復元し、voteは元の提案期限も照合する。Pythonの予算・認可試験18件成功。Rustの単一票回帰を追加し、構文のみ確認。公開収録、台帳上のモデル認可は未確認。

- SmolLM2の `verify-vote` を追加。有効なYESのmarkerをRPCに出し、同一tipで承認済み候補のdescriptor・inventoryと世代、元の提案と集約票のcommitment、3件の予約済み署名取引と実ブロックの本文・親・期限を読み取り照合する。採掘許可・配分は別に記録。Python回帰19件成功。公開網の票・認可は未実測。

- TB1初回復旧の署名前レビューで、ROLEが固定する最初の通常後継計画にも採択候補の同じ容量表を適用する。VSS搬送・単一計画の予約ピークを照合し、初代のみ成立する計画を検出。対象Python試験33件成功。世代をまたぐ空き容量と実際の署名・収録は別途確認する。

- TB1HCR01の後継認証は前任ROLEの期限内に台帳のAllocationを照合するため、稼働予約が最低2世代分必要。署名前チェックで認証可能な最も遅いDAA・blue scoreにおける両世代の予約ピークを計算し、下限でも収まらない計画を拒否する。未決Court・他の予約・実際の収録時点は台帳で別途照合する。対象Python試験34件成功。

- I17のEXEC_TX受理で、同じpublication・署名anchor・roundからproducer用のpermitを再導出し、receiptのcredit・予約・slot・証明書・選択親と照合する。選択チェーンとmerged carrierに共通適用。座標やcredit集合の不一致を扱うRust回帰を追加し、構文確認済み。実行・実receiptでの確認は未実施。共通ROLEのScheduleOpeningは3用途の世代交代用で、独立SCHEDULEの供給実装は調査した作業ツリーから見つからなかった。

- 通常ROLEの後継認証に必要な時間を既存の193ヘッダーで再生。ROLE割当後の4鍵登録と前任認証には最低5選択ブロックを要する。両端のある182窓でfreeze→認証の中央値886.658秒、全観測窓を含む排他的期限はfreeze DAA＋7。実署名の収集・実収録は未計測。署名前レビューに集計を追加し対象Python試験35件成功。

- 公開4台でDAA 23,574の選択block・PALW rootが一致。SmolLM2のMAD2委員会未登録・YESなし・市場なし、配分行は取得されず。証跡はローカル claims-evidence/smol-readiness-20261202T204949Z.json。登録後の照合用に verify-enrollment を追加し、選択台帳の委員会marker・policy・versionと予約済み署名取引の本文・親・収録blockを確認する。対象Python試験20件成功、Rust構文確認のみ。資金未使用。

- 通常heartbeatはQF1 Originalの取引タグを認識してもclaim markerを生成せず、既存の台帳試験はそのmarkerを手入力していた。選択親で認証済みEXEC closeと公開証明の祖先関係を照合し、候補ブロックのblue/DAAで共通Original受付検査に合格した場合だけcoinbaseへClaim IDを入れるよう接続。既存試験の正常系を自動markerに変更。Rust構文と差分のみ確認、ビルド・実行・配備は未実施。

- MOE3受賞の通常CLIで、親状態を共有する別ブロックを報酬原資として指定できた。署名前に原資ブロックと指定した選択ブロックの一致を確認し、送信前にもその実body・元ClaimのOriginal・原資script・選択tipを照合する。保存済みpacketも同じ送信検査を通る。Finalのheartbeat markerは既存の共通検証を使用。Rust構文・差分を確認し、ビルド・公開決済は未実施。

- 通常CLIに mining moe3-source-template --original-block を接続。選択枝に収録されたOriginalからjobを読み、登録producerの通常宛先で原資指定RPCを要求し、返された同期済みtemplateの補助金と契約別宛先を照合する。原資要求が無効な場合の旧RPCの通常templateへのフォールバックを修正。隔離producerもSRC1/SRC2を保持し候補DAAで照合する。両版と親不一致のRust回帰を追加。構文・差分のみ確認し、公開採掘・決済は未実施。

- 公開testnet-12の通常PALW producerに、運用者が特定の親とjobへ原資を指定する入口を接続。mining moe3-source-template の producerRequest を MISAKA_T12_MOE3_SOURCE_REQUEST が指す運用者管理ファイルへ原子的に置く形式。候補DAAの契約版、coinbase実体の正額補助金・宛先、台帳上の資金条件を照合する。署名前・公表前に要求と選択tipを再確認する。過去親の要求は通常生成を妨げず、資金指定だけでは受賞やTicket消費は成立しない。構文・差分確認のみ。公開環境の設定・署名・配備なし。

### testnet-12 初回TB1認可の署名前確認

- 初回は旧4席のうち3席が、同じ後継4公開鍵を含む v3 本文の `approval_id(domain, body)` を認可する。署名CLIは配布profileの初回復旧DAA・共通役務DAA・初回容量profileから `authorized_ruleset` を導出し、旧計画、世代1、選択台帳、ローカル席鍵を照合する。現在は採択値が揃わず、署名依頼用IDを確定できない。通常世代交代のhandover票は初回認可に使用しない。
- 容量採択資料末尾の69〜72日/回は旧commitでのpruning待ちの観測。新規登録に短時間公開profileを選ぶ際はRFC-0006「短時間公開profile案」に基づいてfreeze条件と有効化境界を採択する。旧ML-DSA-65 Readyの計測値を共通ML-DSA-87の予約値に流用しない。
- TB1短時間公開の署名前レビューで、選択ヘッダの終点時刻が始点より古い区間を10分以内の件数と所要時間統計から除外。EXEC・PANELの連続区間では逆転件数と先端の観測不足を別計上する。DAA・blueによる期限試算にはこの時間フィルタを適用しない。逆転時刻の回帰を含むPython対象32件成功。
- 2026-12-02 21:03 UTC、IBMの選択親193ヘッダ（DAA 23,484〜23,579）でTB1SFR01の最短搬送順を再計算。1用途のclose→publicationは187区間で中央値468.384秒、最大563.830秒、DAA差2〜3。EXEC公開と同時にPANEL closeを置く楽観条件でも2用途合計は181区間で最短777.320秒・中央値951.312秒・最大1076秒、10分以内0件。署名収集、実推論、候補受付、Courtは時間外。10分を2用途合計の期限とする根拠は得られず。観測窓のみを覆う1用途の排他的DAAオフセット4は採択値ではない。入力と集計は claims-evidence/tb1-freeze-window-20261202T210344Z.json。
- 初回後継4席の公開鍵登録に必要な4選択子ブロックのDAA差を署名前レビューに追加。IBMの既存193ヘッダでは189区間でDAA差1〜2。旧短時間profileの枝で復旧と4登録を同時と仮定していた準備期限試算も、観測最大差を加えて最終鍵から成熟を数えるよう訂正。鍵拘束v3では観測幅を報告し、枝ごとの受付・登録機会は従来どおり個別に評価する。対象Python試験32件成功。
- 有償MinerのオンラインOriginal生成で、PANEL締切・登録期限・資金・モデル認可を、状態をコミットした選択ヘッダのblue/DAAで事前確認する。従来はその親のscoreを使い、提出時点で閉じた枠にも実推論を開始し得た。履歴Court処理と既存オフライン入口を維持。Rust構文と差分を確認、ビルド・推論・公開送信は未実施。
- G14では指定ヘッダのDAAで完全再実行前に排他的期限を確認し、直接反証のCLIにも同じ時計を適用。実推論後の署名済みPanel返信については、有償取引の最初の送信前に現在の選択枝でOriginal・未承認・Court状態・割当を再取得し、ブロック検証と共通の関数で期限、席順、全返信署名を確認する。確認中にtipが進めば既存packetを再試行できる。構文・差分確認のみ、Rust実行と公開Claimでの確認は未実施。
- 共通ReadyのML-DSA-87実測について、管理4台の /root・/opt・/usr/local の既存実行ファイルを調査。5.104のconsensus-core試験6本（うちreleaseは6,155試験）、95.111と169.58の旧debug試験でも対象の計測関数を確認できず、IBMの同範囲には該当実行ファイルなし。システムOpenSSLは4台とも3.0.13で87を列挙しなかった。今回の調査で検証単価は得られていない。次回許可済みビルドの同一最適化試験バイナリを再利用する。
- 登録済みSmolLM2のMAD2提案・program開示を通常CLIへ接続。指定ヘッダに束縛した親状態から既存builderで2取引を作り、再送用packetを保存し、送信前に最新の選択枝で同じ開示・提案を再検査する。運用手順を更新。構文・差分確認のみ、公開署名・支出・ビルドは未実施。
- 登録済みHEX64の正式投票について、既存の独立した委員署名から手数料付き集約取引を通常CLIで作成・保存できるよう接続。送信前に最新の選択枝で最初の決定として受理可能かを照合し、YESは停止状態・市場条件も再検査する。既存決定と矛盾する票は通常の認可提出から除く。Rust構文・差分確認のみ。公開投票・支出・ビルドは未実施。
- SmolLM2委員会登録などの釣銭を後続の認可費用に使う際、履歴指定のblock hashを実ヘッダと照合し、元の署名済み取引が予算DBにあれば署名を含む全取引フィールドを収録内容と比較する。RPC付帯情報は比較から除く。IDのみの旧予約は既存のUTXO・入力元・原価照合を継続。署名差替え・履歴block不一致を含むPython対象21件成功、支出なし。
- 有償Finalの署名済み3取引の提出に、現在の選択枝での再照合を追加。最初の手数料取引を送る前に、公開profile、EXEC証明、元のClaimと資金予約、Court期限、開示されたjob、G14承認・未処理義務・既Finalを合意側のFinal検査で確認する。確認中にtipが変われば同じpacketで再試行。構文・差分確認のみ、実行試験・公開Final未実施。
- IBM公開台帳DAA 23,585で旧BASE executor :5の全51行を取得（truncated=false、前後同一sink）。DAA 23,359の21件とClaim IDで照合すると当時PanelBoundの3件が23,522でpanel_unavailable終端。他の18件に加え、新規3件（受理23,522〜23,523）が現在の非終端21件を構成し、内訳はReceiptLicensed 15・PanelBound 3・Provisional 3。全行openCourts=0。Finalの1件はDAA 22,920の履歴。期限経過で3件終端しても新規受付があり、空き3枠とは扱えない。このexecutorの旧債務をTB1予約採択時に考慮する。生の照会は claims-evidence/legacy-executor-20261202T211953Z.json。
- IBMのgetPalwProducerFactsで同じexecutor :5を使い、SmolLM2（DAA 23,585）はTIR_CLASS_CONTAINER_UNBOUND、旧BASE（23,586）はhard-deadline bucket 0の21/21で拒否。各照会は前後同一sink。これは稼働版Attemptの診断。preの当選候補用予約はcheck_winner_court_roomで共有ingressと候補の実期限から求めるbucketを個別に検査する。旧BASEのbucket 0を全モデル・全期限の空き枠に換算できない。原票は claims-evidence/court-facts-20261202T212126Z.json と court-base-2d2c430d2589a212.json。
- 有償EXEC登録の通常CLIで、署名policy・target・対象期限のCourt予約・資料保存上限を指定tipヘッダのDAAで照合するよう訂正。状態を確約するヘッダと、そこから開示した親状態のDAAを診断で区別した。PANEL公開開始が登録の排他的期限以降になる要求も合意検査と同じ境界で署名前に拒否する。実際の受付時点での最終判定はclose収録時。Rust構文と差分のみ確認、ビルド・署名なし。
- I17のproducer bondのActive条件をpermit作成側からcreditの共通適格性検査に集約した。予約後にproducerが退任した場合も、merged carrierの選別と台帳消費時に同じ条件を照合する。既予約の解放・取消は引き続き可能。SCHEDULEの正規publicationを供給する具体的なCarrierHistory実装は統合先に見当たらず、公開の未来slot割当は未実証。Rust構文・差分のみ確認。
- TB1時刻観測と同じIBM選択枝193ブロック（DAA 23,484〜23,579）の実搬送を確認。coinbase以外は23ブロック・48取引、全てPALW lifecycle。配備版の取引サイズから再計算したcompute Massは全件RPCと一致。各次元上限500,000に対しピーク（DAA 23,532）はcompute 145,663・transient 496,972。実搬送に4席release batchを上乗せすると17/193、ROLE証明単体なら11/193、ROLE同時予約198,984 transientなら21/193で上限超過。空きブロックへの繰延は計算に含めていない。連続最速包含を期限保証に使えず、既存契約の残作業・期限と別途照合が必要。個別txid・両Massは claims-evidence/tb1-block-mass-23484-23579.json。
- DAA 23,484〜23,579の同一193ヘッダと実搬送をblock hashで結合。4席の短時間公開を3ブロックに順次置くと、1用途の10分以内はMass制限で178/187、既存取引との同居を避けると162/187。後者の観測最大DAA差5から、close+6を1用途の排他的期限のレビュー下限候補とした。2用途合計は両ケースとも0/181。採択・署名・配備なし。
- 短時間公開を使う有償EXEC登録の構造的な最小間隔を訂正。EXEC closeから確認3辺、freeze証明、release batch、publication、当選Originalが続き、その次以降にPANEL closeが必要（blue差8以上）。初回共通復旧の署名資料作成と通常Minerが、7以下で成立不能な計画を拒否。8は最速包含の必要条件で、推論・署名・混雑の余裕は別。境界試験を含むPython対象33件成功、Rustは構文確認のみ。
- 初回ROLEでcommitする通常交代の計画にも有償Originalの提出窓を照合。短時間公開のblue差7で署名資料作成を拒否し、8で作成する境界を確認。署名集約にも同じ開示資料を要求。対象Python試験33件成功。公開網での正規署名・Finalは未実施。
- 通常ROLE交代の期限候補を既存取引込みで再計算。193選択ブロックの182窓で、4鍵登録と前任認証までを覆う排他的下限はclose DAA＋8、割当DAA＋5。署名収集などの実時間は別途必要。各窓の包含候補を保存。
- 有償HEX64のMAD2提案と定足数取引を準備するCLIは、指定ヘッダが現在のsinkであることを照合する。提案の有効化・世代・期限、投票と集約の期限・合意更新の事前判定には、そのヘッダのDAAを使う。開示した親状態のblockは引き続き取引資料に保存。Rust構文と差分を確認。コンパイル・実署名・資金使用は未実施。
- 通常CLIにMAD2委員会登録の取引準備を接続。市場移行・共通認可の有効化、genesis市場、委員会manifest、登録者の成熟した手数料UTXOを選択先端で照合し、資金ファイルの上限内で作った取引を保存する。提出時に先端の変更を拒否。Rust構文・差分のみ確認。実署名・送信・ビルドなし。
- 通常委員会登録CLIも、指定したモデルに期待するcontainer rootが台帳で受理済みであることを支払署名前に照合する。SmolLM2用5取引の既存運用と同じ順序。運用Python試験12件成功、Rustは構文のみ確認。候補rootの採択を依頼、署名・支払なし。
- I17のSCHEDULE予約をRFC-0014 §3の未来slot条件に合わせた。包含猶予内の古い署名slotを持つcarrierでも、凍結時のRateClockが既に到達したslotには新規予約できない。slot 10のcarrierが現在slot 12で到着する境界試験を追加。Rust構文・差分を確認、試験実行はビルド許可後。独立SCHEDULE publicationと具体的CarrierHistoryの接続は未完了。
- IBMの公開testnet、DAA 23,593の同一sinkで既存Courtを再照合。23,490で追跡した8件のうち3件は23,522でPanelUnavailableによりvoided。同じexecutorの非終端一覧21件（打切りなし）には23,522〜23,523の新規3件が入り、内訳はreceipt_licensed 15、panel_bound 3、provisional 3。旧BASEのhard-deadline bucket 0は21/21、SmolLM2はTIR_CLASS_CONTAINER_UNBOUND。期限到来による個別終端を新規有償Claimの空枠として計上しない。原票の要約は docs/evidence/palw/testnet12-attempt-court-23593.json。
- SmolLM2の初回binding用にverify-bindingを追加。認証済みcarriageのclass・inventory・containerと、選択枝の受理ID、mergeset内の搬送ブロック、予算予約の入力・実費・釣銭を同一tipで照合する。対象Python試験13件成功。公開binding未成立のため本番の受理証跡は未取得。
- 初回bindingの実証を受理ブロックの前後で照合するよう更新。状態遷移は同じrootへの再提出を無変更で受け入れるため、取引IDの受理と最新状態のroot一致だけでは初回の証拠にならない。親状態の未bindingと受理後の期待rootをnative readerで照合し、両ヘッダーのcommitmentを出力する。再提出を拒否する境界を含むPython対象13件成功。公開binding未実施。
- G14承認後の有償Finalについて、取引準備と提出が同じ公開profile・work・Court・資金の検査を使うよう統一。オンライン準備は認証済み親状態を開示したヘッダーのDAAで期限を判定し、reviewDaaを記録する。親時点では期限前、ヘッダーで期限到達となる場合の不要な待機と、公開Final無効時の手数料署名を回避。Rust構文・差分のみ確認、ビルド・公開Finalは未実施。
- commit事前検査に実checkout指定を追加。独立に固定した40桁の期待値、cleanなルート、既存utils build-scriptのfull/short出力をCargo開始前に照合する。配布kitのlocal/5104ビルドにも同じ期待値を渡す。既存実行ファイルで4種類のGit配置とref更新・不一致を軽量再現。releaseは未起動。
- 有償Court資料応答の準備で、参照する親状態に加え、指定ヘッダーのDAAが資料期限内か確認する。署名済み応答の送信直前にも現在の選択枝で要求ブロック・Original・attempt・期限を再照合する。期限直前と期限当日の境界を既存試験に追加。Rust構文と差分を確認し、ビルド・実行試験は未実施。
- 初回TB1の3署名を依頼するpreviewと手数料準備で、現在のtipの次に取り込み可能な最小blue scoreからVSS準備猶予を照合する。運用側もtipが最終包含可能scoreに到達した時点で閉じる。TB1RCV03の送信前に現在の署名・期限・後継鍵を照合し、同じtipの台帳で未使用世代・anchor・担保・段階別容量を再確認する。境界試験を更新し、Rust・Python構文と差分を確認。実署名・送信・ビルドは未実施。
- TB1通常交代の容量レビューに、前任世代の未解決caseが後継の公開窓まで続く場合の6列の必要量・不足量を追加。合意側Calendarと同じくEXEC・PANEL・ROLEの保持予約を元期限後も数える。採択資料での条件付き試算であり、実際の未決件数や公開値は未確定。対象Python回帰1件成功。ML-DSA-87のnative Ready計測ログは取得できず、容量値の採択・ビルド・公開有効化は未実施。
- 公開4ノードを各自のローカルwRPCで同時照会。選択ブロックDAA 23,600でhash・親・PALW root・params・scheduleが全件一致、照会中sink不変。判定DAA 23,601でSmolLM2は委員会未登録、有償認可なし、市場なし、モデル別配分行なし。元データは docs/evidence/palw/testnet12-smol-four-node-23600.json。配備前の稼働台帳における観測。
- moe3-awardのClaim照会に、同じ受賞workから発行されたI17 ExecCreditの状態と判定DAAを追加。予約中と消費後は凍結ブロック、集合、期間、用途を表示し、消費済みなら正規certificate、署名anchor、slot、搬送・受理ブロックを保存行から表示する。発行前の受賞履歴はexecCredit=null。Rust構文・差分を確認。正規SCHEDULE供給元、実receiptでの照会、公開網の消費は未確認。
- 初回TB1RCV03の署名者が呼ぶnative previewにも、復旧収録後の4席分の鍵登録が最初のVSS交換期限より前に完了できるかの下限検査を追加。任意のPython時刻観測を使わない署名・資金準備・送信でも同じ制限が効く。最も早い用途の期限との等号・加算オーバーフローのRust境界試験を追加し構文確認。OpenSSL ML-DSA-87を使った署名前レビューのPython回帰33件成功、skip 0。公開署名・ビルドは未実施。
- SmolLM2の既存Mac実行（入力4・生成2 token、3.111秒）と193実ヘッダを再利用。既存取引を動かさず、EXEC公開後にOriginalを別blockで収録し指定blueでPANELを閉じられるかを、同じ157開始点で比較した。差8/10/12/16の成立窓は70/120/135/132。差12の22件はPANEL予定blockが使用中。公開有償推論・当選率を表さず、署名・通信・各用途DAA窓は別条件。比較原票 testnet12-smol-original-window-23579.json から全4件を独立に再計算。
- POSITIONの実売買証跡に注文取引自体のnetworkFeeSompiを追加。注文と元取引の各ブロック本文を認証し、入力のtxid・indexで参照した金額合計から全出力を引く。買いの釣銭を売りに使うケースは買いブロックから解決し、他の原資は --funding-block で追加できる。資料不足なら未解決outpointを列挙し手数料をnullにする。売買Python回帰9件成功、Rustの手数料境界試験を追加・構文確認、公開約定と実手数料は未確認。
- 初回TB1RCV03の署名後に収録が遅れた場合も、実際の収録blue scoreで後継4鍵の登録余裕を再判定する。最初のVSS交換締切までに4件を収録できない候補は一回限りの復旧を消費しない。RFC-0006と署名前の履歴窓集計を合わせ、Python対象33件成功、Rust構文確認。公開適用・実署名・ビルドは未実施。
- 初回TB1RCV03後の鍵登録4件について、DAA 23,484〜23,579の既存193ブロックで実取引を温存して収録余裕を再算出。全48取引がlifecycleのため23ブロックを除外し、後続4件まで観測できた166窓でblue差4〜7、DAA差2〜4、最大618.123秒。鍵登録だけで全観測窓を覆う最初のVSS交換締切の下限は復旧収録blue＋8。私信時間・混雑余裕を含まない。原票要約と入力digestは docs/evidence/palw/testnet12-tb1-initial-binding-headroom-23579.json。
- SmolLM2有償認可の5取引を同一選択先端で精算照合する verify-budget を追加。初回binding・委員会・正式YESの既存監査を通し、収録済み取引の入力と釣銭を承認済み2原資からたどり、予約額・各上限・総額上限と照合する。対象Python試験23件成功。実支払・公開認可は未実施。
- I17の予約時にSCHEDULE公開用の別global slotと公開先行期間が残るか照合する。これで最速の公開でも使用できない区間にExecCreditを拘束することを防ぐ。RFC-0014 §3とRust境界試験を更新、構文・差分確認のみ。正規SCHEDULE publicationとnative reader、実行試験は未完了。
- 通常Minerの有償登録準備は、署名quoteの期限が属するCourt bucket番号・DAA幅・上限と、旧Claim数・当選候補用予約数を選択台帳の受付判定から出力する。評価DAAと参照blockを併記。満杯時の拒否と共有session制限は同じ判定を維持。予約追加前の内訳の境界試験を追加しRust構文を確認、ビルド・公開登録は未実施。
- 当選候補限定の通常MinerはEXEC登録の所有者署名・資金同意署名前に、選択台帳の予算コピーで実際の見積と同じ担保・モデル別報酬予約を試す。成立時は評価DAA、配分epoch、報酬上限、必要責任額とBond額を出力し、実予約はclose収録時に行う。remoteの予算再生もMOE3に旧tierカタログを要求していた前置検査を除去し、個別quoteの正規市場検査を使用。Rust構文確認のみ。公開資金使用なし。
- 公開CourtのEnd／LastChunk資料要求を作るworkerが、正規profile有効後もprivate設定のみを見てUnsupportedとなる経路を修正。選択tipの台帳DAAと同じ公開検証境界を確認してから、draw・期限・既要求・反証状態を照合する。隔離genesisの既存条件を維持。境界前後と未有効profileのRust試験を追加し構文確認、ビルド・実要求・公開Finalは未実施。
- G14の不一致通知も通常CLIの送信直前に選択枝の担当・元Original・Court状態・期限・ML-DSA-87署名・同じ関係の既通知を照合する。ブロック検証と同じ署名検査を使用し、署名前には既反証のOriginalを除外する。選出席と対象外席、締切前と締切当日の試験を既存fixtureに追加。構文確認のみ、公開通知・ビルドは未実施。
- POSITION売却の受理前後で、同じ注文・DAA・move indexに属するowner／contributor手数料の受取先・額を既存の選択枝snapshotで照合する。見積のうちqueueで追跡できない差額は明示する。Rust・Python構文と差分のみ確認。実売買、受取人の着金、pool・burnへの差額の帰属は未実証。
- TB1初回復旧の組立者が、承認済みassignmentに対して先着1〜2席のML-DSA-87署名もオフライン照合できるようにした。検証済み旧席番号と残席数を返す。certificate生成には従来どおり異なる3席以上を要求。既存の署名試験に部分受領のケースを追加。構文と差分のみ確認、実署名未取得。
- TB1復旧のオフラインPython回帰33件成功（OpenSSL ML-DSA-87、skipなし）。使い捨て旧席鍵で1・2署名の部分照合、定足数未満の組立拒否、席番号を取り違えた署名の拒否、3署名certificateの全バイト（manifest・席順・署名列）を照合。実運用の前任署名と公開台帳での受理は未確認。
- IBM公開testnetの選択sink a4d084b495809f4c（DAA 23,611、判定23,612）でSmolLM2の委員会未登録・認可なし・市場なし・モデル配分行なしを照合。別の選択sink 1af2c4efb8d166ad で承認済み2原資（0004533d…:2＝6,081,608,351 sompi、00022210…:1＝243,264,334,061 sompi）の金額・登録者script一致、mempool／orphan poolに使用入力なし。各照会中sink不変。初回binding候補rootの採択を確認中。支払・署名は未実施。
- IBMの公開JSON wRPCを所有するkaspad実体は既配備e4da2f2版のSHA256 c06b3e6b…と一致。稼働版のParamsには市場移行用palw_current_protocol_v1がなく、統合版の公開既定値も未設定。SmolLM2のroot採択後も、5取引の支出には市場移行の発効が必要。委員会登録の共通レビューと直接の資金付きfixtureが、共通認可・市場移行の両方の発効と1件以上のgenesis市場の全件適格性を要求するよう統一。Rust構文と差分のみ確認。
- MAD2の通常CLIで委員会登録・個別投票に使っていたgenesis／合意params ID／schedule IDの照合を共通化し、提案＋開示と正式定足数票の搬送取引にも適用した。現在sinkのcarriage取得・手数料署名より前に接続先とローカル設定の相違を拒否する。Rust構文と差分のみ確認。公開取引作成・送信・配備は未実施。
- TB1初回復旧と4席の鍵登録について、5つの別ブロックで既存義務を保護した後に残る両Massの余裕を署名前レビューに追加。鍵登録の実装サイズから保護可能な上限はcompute 447,835／transient 334,180。照合用の限界値であり、公開予約値の採択ではない。負の余裕が出る案は署名資料・certificateを書き出す前に拒否。Python対象33件成功。公開値・署名・ビルドに変更なし。
- TB1初回復旧の既存193ブロックで、4鍵登録後からVSS交換締切までの余裕を、既存lifecycle取引と4席3用途のworker最低待機44.5秒を合わせて再評価。認可blue＋8では6窓が不足、＋9では締切まで観測できた161窓が全件条件を満たし最短125.916秒（末尾9窓未観測）。容量採択資料に記録。私信の完了・公開期限は未実証、ビルドなし。
- TB1共通VSSの送受信は用途別にblue交換締切とreleaseFromDaaの両方を照合する。channel公開鍵の取得時には過去blockの読取とキャッシュの永続化があり得るため、選択tip・IBD世代を再確認する位置を両鍵取得後の私信開始直前に移した。待機中に枝や世代が変われば転送せず次pollで再評価する。Rust構文・差分確認のみ。通信中の枝替えと4席の期限内完了の実動確認は未実施。
- MAD2の登録済みHEX64提案では、提案と開示の手数料入力に署名する前に、台帳と同じopen_registered_hex64で候補を開く。個別投票・定足数集約にも同じ検査を使用し、候補JSONに記載されたtokenizerIdと、投票資料のinventoryRootを選択登録・提案に照合する。旧投票資料で補助フィールドが省略された場合も元のdescriptor・開示検証を維持。Rust構文確認、周辺のSmol予算・搬送Python回帰23件成功。Rust実行・有償認可・実Claimは未確認。
- 公開Finalの4ノード照合で、Original・G14署名・Final証跡を開くローカルreader自身のgenesis／params ID／schedule ID、commitした子・親・PALW rootを、各ノードが一致したcheckpointと比較する。証跡追加後も同じreceiptを要求。readerのschedule違い・子違いを含む対象Python試験2件成功、Rust構文確認。実Final・Rustビルドなし。
- 公開Final証跡のG14署名検査に、認証済みEXEC登録のowner鍵と元Originalのproducer bond鍵からそれぞれ再導出したactorを記録し、選出された署名者がどちらとも異なることを照合。4ノード報告でも同じ条件を要求する。各除外対象との一致を拒否するケースを含むPython対象2件成功。Rust構文確認。実Finalや実参加者の独立運営は未実証。
- I17のSCHEDULE受領側で、実readerが認証するfreeze署名slot・公開署名slot・公開時RateClockを区別した。producerのpermit作成とvalidatorの消費（TX／SLICE）でfreezeと公開の別block・署名slotの厳密な順序・公開時の先行期間を照合し、TXではplanとreceiptの3座標の一致も要求。等しいslot、未来slot、先行期間不足、加算overflowのRust試験を追加して構文を確認。正規publicationの供給と実readerは未接続。ビルドなし。
- 有償MinerとG14再実行の共通入口で、任意のローカルbase/frameを認証済みEXEC開示と比較してからartifactを開く。登録済みrootとクラス定義でdecoder・tokenizer・入力条件を検査し、実際の重みのinventory rootとleaf数を照合してから推論に入る。誤った開示や入力で明示的なinventory走査を始める順序を修正。Rust構文と差分を確認、ビルド・推論・速度計測なし。
- 元Originalの保存journalからCourtへの資料応答を作る際、通常CLIのmaterial_request_status出力を直接指定可能にした。受付済み要求のClaim・actor・Trace位置を使い、descriptor・attempt・Trace root／件数・照会DAAと要求期限を照合する。送信直前の選択枝の再照合は従来どおり。Python対象3件成功、Rust構文確認。実要求・送信なし。
- 保存済みCourt資料応答の送信時に、選択枝の未決要求と期限に加えて、署名済みpayload内のTrace recordとMerkle pathを再照合する。元Originalのdescriptorと履歴互換の検証分岐は台帳処理と共用。Rust構文・差分確認のみ。実送信・Finalは未確認。
- I17の消費済みcreditの復元時にも、予約集合を固定したblockとSCHEDULEのcertificate公開blockが異なることを要求する。両者だけを同一にしたsnapshotの拒否試験を追加。Rust構文・差分確認済み、試験実行と実IBDは未実施。正規publicationとnative readerの供給は引き続き必要。
- TB1初回3署名前の計画レビューで、ROLE freezeから次世代の最初のVSS交換締切まで、初回交代と以後の反復交代の両方に最速包含でも必要なblue差14を照合する。差13の各拒否と差14の境界を含むオフラインPython試験34件成功。署名・公開有効化・ビルドなし。
- 再始動前の管理対象4ノードで、稼働testnet-12のバイナリSHA256がすべてc06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87であることを確認。選択block DAA 23619／blue 107453のPALW・UTXO commitment、各ノードの親状態root、genesis・params・scheduleが一致（docs/evidence/palw/testnet12-pre-recovery-fleet-23619.json）。IBMのDAA 23620で既存tb1-committeeは4席・ML-DSA-87・QF1 activeを返すが、後継計画のtb1-recovery-anchorはunknown view。現行配備では署名前の正規anchor照会に進めない。読み取りのみ。
- SmolLM2のMAD2署名済み登録・提案・定足数取引の送信前にノードのgenesis・params・scheduleを再照合する。登録は送信する取引そのものから台帳validatorと同じ関数でplan・委員割当を再検査し、市場移行・未登録条件と確認済みsinkを要求する。周辺の手数料・搬送Python回帰23件成功、Rust構文確認。Rustの実行、送信、実資金消費なし。
- POSITION実売買の最終証跡には買い・売り両注文の全原資outpointの解決を要求する。両方のnetwork fee、購入gross、着金確認済み売却netを用いて2注文合算の現金・POSITION増減を出力する。原資資料不足時は確認済みの支払証跡を保存し、不足outpointを示して終了。Python対象10件成功。実取引・ビルドなし。
- SmolLM2のPOSITION売却時、受理前のモデル所有者・採用提案者のbond支払先と配分率から各手数料を整数で独立計算し、注文別queue行と照合する。改善poolへの留保は有効な方針と累計phi_inの受理前後差で検査し、同一ブロックの別の入金が混在して差が合わない場合は照合不成立。受取人違い・行欠落・pool差額・ゼロを含むPython対象11件成功、Rust構文確認。実売買・手数料着金・ビルドは未実施。
- POSITION売却の所有者・貢献者手数料を注文別queueキーごとに、同額同一受取人でも個別に追跡する。支払ブロックの順序付きcoinbase出力、次の選択ブロックでの4ノード受理、queueの消去を確認し、売却元金・他の手数料とのoutpoint重複を拒否する。別ブロック支払と重複拒否を含むPython対象12件成功、Rust構文確認。実台帳での着金は未確認。
- 購入時も注文と受理DAAに固有のowner／contributorの行を特定し、買いの前後の4ノード照合済み市場snapshotで手数料・pool累計差を検査する。支払先・金額・coinbase出力・次blockの受理・queue消去まで追跡し、売却代金や売却手数料との出力使い回しを拒否。自動検索に該当行がない場合は正確なbuy move indexを指定する。Python対象13件成功、Rust構文確認。実取引・ビルドなし。
- 通常ROLE交代の前任期限と後継開始をclose DAA＋8と仮定し、既存193ブロックから鍵登録・前任認証後の実際の空き切替候補まで再計算。観測できた178窓の必要blue差は17〜20で最速下限14では全件不足。＋9・＋10の結果も容量採択資料に記録。VSS完了・発効DAA・採択・署名は未確定。新規計測・ビルドなし。
- 初回TB1の署名前レビューで、通常ROLE世代とその次世代の容量重複も照合する。署名対象のblue・DAA strideで全用途の窓と保持期限を移動し、前任証拠を保持した状態で後継を認証できる容量の下限を計算する。初回交代は65単位で収まるが通常交代は69必要な試験で、上限68の拒否を確認。対象Python35件成功。3世代以上の保持や公開台帳での認証・切替は未確認。
- TB1の2回目の世代交代レビューに、初回復旧世代の残存予約を含めた。初回証拠期限前なら3世代の同時割当数と全6列の必要量を照合する。初回と前任の双方に未決事件がある場合は、元期限後も保持するphase 8を別途試算し、新規割当が収まるか表示する。排他期限ちょうど・1 DAA前・割当上限2/3の境界を含むPython36件成功。公開設定・ビルド・署名に変更なし。
- TB1の検証作業量採択に向け、Ready単体と同じ最適化済みテスト実行ファイルで短時間freeze証明1件の通常検証（14,277 B、3席ML-DSA-87）を計時できるようにした。既存の正規証明fixtureを共用。対象名・分母・除外工程を容量資料に記録。Rust構文・差分確認済み。ビルドと計時は未実施で、所要時間・採択値は未確定。
- I17の未発効共通carrierで、固定集合・roster・policy・未来slotを含むfreeze、freeze block、独立seed、割当結果commitmentからScheduleIdを再計算する。producerのTX permit準備とvalidatorのTX／SLICE消費で照合し、異なる署名者組合せでも同じfreeze・seed・割当のIDを維持する。関連4 worktreeにCarrierHistory等の具体実装は見つからず、割当の正規再計算、publication、native reader接続は未完。Rust構文・差分確認のみ。

- G14 完全再実行で一致した Panel の保存 journal からも、選択中の Court 資料要求への Trace opening を生成可能にした。CLI は対象 Original block を返し、exporter は Claim・block・要求座標・Trace commitment・期限を照合する。不一致 journal は拒否。Python 対象試験4件成功。公開台帳での資料供給・Final は未確認。

- TB1 初回3署名前の通常ROLE継続審査で、同一strideの反復により過去の複数世代が証拠期限内に残る場合の、割当数と6資源列の必須保持量を算出する。最新の認証可能DAAでも不足する案を拒否。37件の対象Python試験成功（ML-DSA-87対応OpenSSL、公開署名は未取得）。

- SmolLM2の委員会登録・有償descriptor提案/開示・YES票の読戻しで、搬送ブロックの署名済み本文とPALWの状態に加え、選択子ブロックのnative受理IDを照合する。部分受理・重複IDは費用精算の成功扱いから除外。関連Python試験23件成功。実取引の提出・支出なし。

- I17のEXEC_SLICEは後続anchorのcovered-slice裁定でconsumptionを記録する。通常foldが搬送ヘッダ自身を受理anchorとして消費する経路を拒否し、cold/pruned snapshotも同じ組合せを拒否する。復元fixtureに自己消費の拒否を追加。Rust構文確認のみ、実行試験・profile有効化は未実施。

- TB1容量採択で未測のrelease多項式復元・証明照合について、4席のうち3/4公開席×3/4資格dealerの4組を同じ最適化バイナリで個別計時する入口を追加。Rust構文確認のみ。時間・容量の採択値は未確定。

- MAD2のモデル別配分照会を選択ブロック自身のDAAに固定し、同一epochの実在する行のみ表示する。行が欠けている場合にも選択epochと次の配分境界DAAを返し、SmolLM2の票受理監査で記録する。境界への到達は配分発生を保証しない。Python 14件成功、Rust構文確認、ビルドなし。

- 2026-12-03 08:12 JST、公開4ノードの選択sinkとヘッダーのPALW commitmentが一致（DAA 23,628、blue 107,471）。照会中のsink移動なし。4台ともMAD2委員会未登録、SmolLM2の有効YESなし。復旧anchor照会は4台ともunknown view。署名・送信なし。原票 claims-evidence/fleet-recovery-and-admission-20261202T231235Z.json（SHA256 f7d8d07e88ff8520e65bbeb1aba048f7a59cf2bdef284096a01c9d625429c7d4）。

- 当選限定OriginalのFinal後、決済資格の再読が新規採掘認可を要求していた箇所をFinalと同じ元契約の照合に統一。停止・廃止審査・Courtの拘束は維持。旧契約と新契約、停止・承認欠落を区別する回帰fixtureを拡張。有償登録CLIは証拠期限前に失効するMOE3見積もりを署名前に拒否する。Rust構文・差分確認のみ。公開決済・ビルドなし。
- MOE3市場購入の再試行2経路で、当選済みClaimの元予約の消費者を照合し、後日の採用YES更新と分離した。安全停止・廃止審査、公開Court、署名期限を維持。旧受付との分岐と停止時の拒否を回帰試験に追記。Rust構文・差分のみ確認、試験実行と実決済は未確認。
- 2026-12-03 08:20 JST、公開4ノードの異なるpeerで選択block 7a976802291f5c98…（DAA 23631、blue 107477）のPALW commitment・復元親root（08bf1d7e3d7443b5…）・UTXO commitment（3b522639c8b1143b…）が一致。全4台でscheduledTb1PlanIdは旧d352aa5b…、tb1-recovery-anchorはunknown view。Seat 7の正規JSONポートは26354、同ホストの26314は別プロセス。前任署名・取引送信なし。
- SmolLM2のMAD2採択監査で、承認候補のprogram disclosure、model、inventory、containerから登録参照を再計算し、選択台帳のregistrationRefと署名済み開示payloadを照合。Python対象試験23件成功。IBMで前後sink一致（DAA 23632）、登録者の承認済み2 UTXOは額・script一致、mempool消費なし。委員会未登録・YESなし。既配備RPCにはselectedBlockがなく、前後sink照合は採択証明に用いていない。支出・ビルドなし。
- SmolLM2採択監査で、台帳のkernel contractと委員会policy、署名時のReadout・世代・期限からMAD2PR02本文を再構成し、収録取引と照合。委員会の開設blockとroster markerを含む提案commitmentも再計算する。kernel・rosterを個別に変えた場合の拒否を確認し、対象Python試験23件成功。公開YES・有償Claimは未実証。
- 通常ROLE交代の既存193ブロック標本を再利用。前任期限をclose＋8 DAAとした案では、最初の交換締切をclose＋20 blueにすると、両端を観測した173窓で切替後の最短145.669秒、標本外9窓。4席のVSS完了時間は未実測。旧pruning待機の外挿を容量審査資料で履歴として明示。稼働設定・ビルド変更なし。
- 共通TB1 workerに、各席で用途別30件の異なるVSS送受信が成功した時点の経過時間と転送直前のtipを記録する処理を追加。再送は重複計上せず、計測値は合意判定に使用しない。4席の経路番号の回帰試験を追加、Rust構文・差分確認のみ。4ノード実測と公開Finalは未実施。
- 通常ROLE交代の前任workerが、世代2以降にも初回専用のローカル日程ファイルを開いており、ファイル不良で正規の後継認証を停止する問題を修正。初回は固定長の原本を確認し、以後は選択枝の前任receiptから日程を導出。初回4席に必要な公開資料を運用手順へ追記。回帰試験を追加しRust構文・差分確認済み。実署名・実行試験は未実施。
- 未発効I17で、同一世代・roundの実予約からworkとTX／SLICE用途を正規順でハッシュし、凍結宣言のcredit_setと台帳適用前に照合。RFC-0014に符号化を明記。独立計算した固定ベクトル、順序逆転、欠落・重複・用途変更のRust回帰を追加。構文・差分確認のみ。独立SCHEDULE publication・割当再計算・実readerは未完。
- 未発効I17の新規予約で元freeze block・世代・round・用途を履歴lockに残す。cold checkpoint／pruned carriageの共通復元時に、解放済み予約も含む全workと用途から同じcredit_setを再計算し、現存hold・消費行も用途まで照合。旧形式のfreeze・lockは旧読取を保全。解放後の用途変更と旧lockによる新freeze復元の拒否を回帰試験に追加。Rust構文・差分のみ確認。実restart／IBDは未実施。
- G14の完全再実行に合格した承認は署名バイトを含めて台帳markerを作るため、再準備時に同じdutyで別markerになる問題を修正。席の鍵と同じディレクトリに最初のML-DSA-87署名を上書きせず永続化し、完全再実行後にduty・席・domainを検証して使用する。再試行、異なるdutyの署名、mismatch判断との競合の回帰を追加。Rust構文・差分のみ確認。公開Claimの受理・Finalは未実証。
- TB1後継計画の署名前容量審査をnative予約条件に合わせ、受付blueが初回締切以上、受付DAAが公開開始以上、または公開期限が証拠保持期限を超える計画を拒否する。境界を含む対象Python試験38件成功。公開署名・有効化は未実施。
- TB1の署名済みReady（TB1RDY03）をCLIで送信する直前に、現在の選択tipがコミットする世代鍵・用途別roundと、次のblue scoreにおける受付窓を再照合。審査中のtip変更も送信前に検出する。Rust構文・差分のみ確認。公開Readyの収録、4席のVSS完了、Finalは未確認。
- testnet-12の4サービスで実行中の /proc/<MainPID>/exe のSHA256を直接照合し、全台 c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87。新workerのVSS完了ログ文字列は4台とも未収録。新workerの席・用途別計測に開始tip、転送成功直後のtip、開始・転送前import epochを追加し、締切との照合手順を更新。構文・差分確認のみ。実VSS完了時間は未測定。
- 公開4台のSmolLM2照会で authorityEnrolled=false・authorized=false（nowDaa 23640〜23641）。全台の選択履歴で同一block 364a3450f31eff26e3b258a8247f84b8b59c04c17cea8ca7860e339338e850cb97d8c7fc6c2bed8423628f9d31095b4bd24edaa9a78f56eaa86efbed380bef4d（DAA 23639）、palwStateRoot b9239a2f20d3760bb608e3dc2d9d20e0bfe7094741592f015856c7c16163be77c84e87407c3beb156b465309a7b4a908ce3fb5f7c9358da1277e91e1ce46bcbf を確認。初回委員会登録前のgenesis市場審査に、移行中・完了済みの重複拒否を追加。対象Python試験14件成功、Rustは構文確認のみ。資金使用なし。
- 未発効I17の新規roundで、最初に消費されたpermitの認証済みSCHEDULE seedと割当rootをfreeze行に記録。producer・merged slice・消費側が以後の割当と照合し、cold/pruned復元で全消費のScheduleIdを再計算。旧freeze形式の読み取りを維持。未公開の消費・割当差し替え・消費の欠落を検出する回帰ケース追加。Rust構文と差分確認のみ。正規publication供給・実reader・公開有効化は未完。
- 共通TB1のPANEL closeを通常CLIに接続。提供者が選択枝のslot順で全Originalの資料割当へ署名し、別の支払者が既存Mass・fee入力で搬送する。送信前に同じEXEC close・受付集合・署名・期限を再照合し、同期済みテンプレートのblue scoreが計画と一致する時だけrelay。旧packetの読取と登録済みG14 policyを維持。Rust構文・差分確認済み。ビルド・新CLI実行・公開網収録は未実施。
- 共通TB1のPANEL署名に必要な受付一覧を通常CLIの mining review-tb1-panel-intake から読めるようにした。指定sinkがcommitする親状態、EXEC close、期限と全Originalをslot順に提示。署名側も同じ読取で容量・各期限・行数を事前照合する。初回bootstrapの旧固定窓は運用文書で履歴と明記。Rust構文・差分確認のみ。
- 通常CLIに mining review-g14-claim を追加。指定sinkがcommitする親状態から、同一ClaimのOriginal・選出席・certificate・承認block・Court判定を照会する。署名や資金を必要としない。Rust構文・差分確認のみ。正規receiptによる実行は未確認。
- I17のfreeze受付で、署名slotより進んだRateClockからも最早公開時の先行期間を確保し、先行期間0でも公開carrier自身のslotへの割当を拒否する。RFC-0014と境界試験を更新。小範囲9,360組で式と可能な公開slotの全列挙が一致。Rust構文・差分確認のみ。実readerと公開証明は未接続。
- 初回TB1後継計画の署名依頼作成に任意の --preview-rpc-port を接続。出力前に同じ未署名packetをノードの選択tipで審査し、assignment・ruleset・DAA・tipを照合する。署名前の各席の再照合は維持。対象Python試験39件成功。公開計画の審査・署名・収録は未実施。
- SmolLM2の3票集約前に、費用journalの提案・開示2取引と選択枝での一回受理を照合し、登録した委員会・投票期限・提案commitment・要求anchorが一致する場合のみ手数料の準備へ進む。verify-proposalで署名前にも照会可能。対象Python試験23件成功。公開投票・資金使用なし。
- TB1容量採択用のVSS完了計測で、実転送後の選択tipのblue・DAAを当該用途の排他的期限と照合。枝の順序・import世代・完了tipを再確認した標本を区別する。構文と差分確認のみ。4席×3用途の公開実測値は未取得。
- 通常CLIのFinal準備・提出前照合で、台帳適用が拒否する既精算attemptを検出する。review-g14-claim に --final-marker を指定すると、同一Claimの台帳上の公開Final receiptを要求し、Final DAA・承認block・duty・Miner・支払先を照合できる。Rust構文と差分確認のみ。公開Final未実証。
- 公開4ノードの異なるpeerでDAA 23646・blue 107508の共通選択block f55db0b4824e24e6…を固定。PALW・UTXO commitmentと親stateRootが全台一致、前後のimport世代と選択親も一致。原票 claims-evidence/palw-fleet-final-baseline-djplzymh.json。読み取り専用のG14/Final照会は、先端伸長後も指定ブロックの選択状態・親・commitmentを再照合して同じ状態を返すよう修正。Rust構文・差分確認のみ。公開Finalのreceiptは未実証。
- 初回4鍵後の私信搬送量を既存193ヘッダーと原取引から再計算。締切blue差9/10/12で1用途あたり最短窓の平均下限は353,052/235,368/141,221 B毎選択ブロック間隔。署名前のオンライン日程審査にblueと公開開始DAAの先着判定・未観測の区別を追加。対象Python試験40件成功。実VSSの転送時間・公開容量の採択は未確定。
- 通常CLIの有償Mine／Originalで、親状態の使用済みslot検査に加えて、現在の選択tip自身の認証済みbodyも確認する。同じEXEC close・slotのOriginalがそのtipで既に正規受付検証を通る場合、次の選択ブロックのreceiptを待ち、重複推論と署名を避ける。Rust構文・差分確認のみ。実推論・公開Final未実証。
- 有償Originalの提出時にも、現在の選択tip本体に同じEXEC close・slotの受付可能なOriginalがあるかをMinerと同じ検証器で調べ、該当する場合は最初の取引送信前に停止する。closeとtipのhash・取引Merkle rootを照合。元の親状態と実Originalを使い、同slotと別slotを区別する回帰を追加。Rust構文・差分確認のみ。実送信・公開Final未実証。
- 共通PANELの一覧・提供者署名・資金付け・送信を、指定sink自身まで適用したノードの台帳readerへ接続。親状態に未反映の最終Originalも対象とし、署名済みpacketは同じ選択点の全受付行と通常の検証器で照合する。送信時はtemplateのDAA・正確なclose blueを確認。旧形式の提出packetを維持。Rust構文・差分確認のみ。実PANEL close・公開Finalは未確認。
- PANEL close送信直前に、複数親テンプレートのPALW状態rootを審査済み選択tipのcommitmentと照合する。異なるrootを拒否する回帰ケースを追加。実行確認と公開Finalは未実施。
- G14照会に --require-original を追加。同一ClaimのOriginal receiptから受付blockを特定し、ヘッダーのhashと期限を照合して受付DAAを取得する。--final-marker と併用する4台照合手順を記載。実Claimの証跡は未取得。
- 初回TB1の収録後に旧席署名を実収録時のDAA・blueで再検証し、署名済み計画と後継4鍵を台帳receiptに照合するCLIを追加。4ノードで照合し、鍵登録に使うdutyAssignmentを取得できる。実署名・収録の確認は未実施。
- 初回TB1のオンライン日程審査で、通常CLIが親状態から復旧役務を読めるまでの1選択区間を計上。復旧収録から4席目まで最短5区間。既存193ヘッダーの188窓ではblue差5〜6、DAA差2〜3、291.517〜525.095秒。VSS通信時間・実収録の証跡は別途必要。
- 初回TB1の送信前審査を同期済み実テンプレートのDAA・blueと親状態commitmentに接続。親の推定時刻だけでは見落とす期限切れ・鍵登録余裕不足・予約競合を再審査する。旧席の署名前previewも鍵登録CLIが親状態を読む1区間を計上。構文・差分確認のみ。
- 通常CLIの初回鍵登録と既存取引を考慮し、193ヘッダーで私信の時間枠を再計算。blue差9は6/161窓でworker待機44.5秒を下回り、差10は観測160窓すべてで確保（最短125.916秒）。用途別DAA先着と4席の実転送完了は未確認。容量採択資料に記録。
- 12月3日00:25 UTCに4台の稼働exeがBMR1 Hotfix digestと一致。各unitの直近24時間のVSS完了計測行は0件。Hotfixソースには計測点が存在せず、同じログの再監視では4席×3用途の実測を取得できない。unit別の件数を容量採択資料に記録。
- 後継鍵登録TB1KEY02の通常CLI送信を、同期済みテンプレートのDAA・選択親の状態rootに固定した受付検証器へ接続。新しい枝の席・鍵・期限・署名を送信前に再審査する。構文・差分確認のみ。公開4席の登録は未実証。
- I17のSCHEDULEで、自身のfreeze・乱数公開ブロックを同じpermitの搬送先または消費の受理先とする循環を、通常受付・状態適用・cold/pruned復元で拒否。4種類の復元回帰ケースを追加。構文・差分確認のみ。正規publicationとnative readerの接続・公開実証は未完了。
- SmolLM2の初回binding受理監査と釣銭原資追跡で、収録payload内の14,740 Bのbinding全体をMacの未署名候補SHA256に照合し、ML-DSA-87署名欄の長さと末尾も検査。実物の未署名openingを照合、予算・認可用Python試験23件成功。root採択は別途照会中。登録者署名・支出・台帳受理は未実施。
- 有償Originalの送信前に、同期済み実テンプレートのblue・DAAで登録時target、署名、PANEL締切・資金期限を既存検証器で再審査。tip blue＋1を実際の収録可能scoreとみなす経路を削除。Rust構文・差分確認のみ。実送信・Final未実施。
- TB1容量用のVSS完了標本で、各用途の30経路の初回成功時のtip間の祖先関係・import世代を逐次照合。途中で履歴が分岐した標本は完了時に元の枝に戻っても除外する。再送・役務処理・合意規則は従来どおり。Rust構文と差分を確認、実測は未実施。
- I17のmerged EXEC受付とstate適用に、受理側の署名slot・RateClockに基づく包含期限を統合。実blockは選択親を照合し、テンプレートは同じ枝の時計をreaderへ要求する。MOE3では市場消却の有効化後、買い注文の認証済み入金outpointを受理時にUTXO差分とMuHashの双方から除去する。差分検査のみ。実reader・正規publication・返金を含む台帳再生と公開Finalは未確認。
- MOE3 v2受賞原資の役務引落、市場成立時の準備金振替、期限後消却を実ブロック・virtualのUTXO差分とMuHashに接続。復元時は選択tipと未処理の役務・市場振替を照合し、受賞照会から各入力と残余outpointを追跡できる。BFT支払の有無・手数料・市場成立と失効を区別する試験コードを追加。差分・Rust構文確認のみ。実台帳での支払、売買、復元は未確認。
- MOE3 v2の市場初回評価を署名済み開始DAA・期限内に限定し、開始前の市場購入は既存の再評価待ちへ接続。復元では保持されている終端ヘッダーのDAAを受賞・元期限と照合する。期限当日の約定、翌日の消却とその逆の拒否を試験コードに追加。構文・差分確認のみ。過去ヘッダーがprune済みの場合はそのDAAの実照合はできない。
- TB1初回復旧の手数料署名前にも同期済み実テンプレートで証明書を審査。選択tip・DAA・blue・合意パラメータと、previewのassignment・ruleset・親状態rootを照合してから原資を署名する。前任席による認可時も署名journalの固定前に同期状態を確認する。実署名・資金使用は未実施。
- 初回TB1復旧の収録照会に --expected-transaction を追加。指定時は実ブロックのMerkle rootと唯一のlifecycle取引を検査し、資金署名時の取引ID・保存証明書に結び付ける。同じ固定blockでの4台照合手順を追記。Rust構文と差分を確認、公開網の実収録は未確認。
- SmolLM2の投票前審査とYES成立後の審査で同じ候補照合を使用する。投票前にも固定descriptor、登録参照、kernel、Readout、program開示、rosterを署名済み提案と照合するため、MAD2照会で現在の保留提案のopeningを公開。descriptorと開示の不一致ケースを追加。署名・支出・台帳受理は未実施。
- 公開testnet-12の4台（IBM、seat5、seat7、Host 95）の各loopback RPCでvirtual DAA 23,665、sink `880b0b5bc1f31b4d9fce6c649aeb924849313c1098ba098a4acdc95ce698030c7c17b070c5d744ce13c4b69ca34f2a7789d4c17854ae61d42ad7a4331f35c276`、同ヘッダーのPALW root `6d70ebb3a9bfe41c9d8b0617f0b67cc1364aefba983d82c02a8793b1393742b34b553c1d9bcd87f4063d80e0f2d974fb42102fc56b3777e14b7a8cfc6b5beb1c` とUTXO commitment `1f5f7411a9b2615c47138fd6e3af9b4ff98baa98db10601384b47f65bd01be4dde540e8f675afac85098a02300beaa455288d486e4365d096e210270a3123cea` の一致を確認。SmolLM2のmad2-admission照会は4台ともauthorityEnrolled=false。稼働版の応答にselectedBlockの値がなく、この照会自体はsinkに固定できない。7ed0a45a5の認可・予算Python回帰23件が成功。正規の委員会登録・採択・公開Finalは未実証。
- 上記と同じ選択ブロック `880b0b5b…31f35c276` に固定して、4ノードから親状態carriageの全ページを読み取った。ページごとにblock・parent・root・offset・全長を照合し、取得前後に選択枝を確認。親は `863a8ee2b56a23a4a0443e931d05387399dc8324ef381b0afe5a4038fe2607fe417546598e7e73f7e11afdc73a95a2f65110b440d4e4440dd8e862a23c4a76a1`、全1,729,235 BのSHA256は4台とも `0731e14caecef41fa783aa2733a71582528c4f91eec9cd4b1988b28dd859d550`。Hotfixの委員会受付が書くauxキー（table 212、Borsh Vecの長さ14、ASCII mad2-authority）は全バイト列で0件。carriageから除外され得るclaim-local表は144であり、当該親状態に委員会登録行が存在しないことを確認。DAA 22,760の共通認可有効化と実際の委員会登録は別工程。署名・支出なし。
- IBM の公開 testnet-12 で SmolLM2 の `moe3-market` と `mad2-admission` を連続照会。両応答の nowDaa は 23,737、前後の sink は同一（4d30612b4da0e0adf63040bf09b7e04cb3ef727a76c1cbc1b5fd6b884631f0b0a94aa324a73e0f7764f689d49e1697a07a11d75fd0d8a4b8a657789253cf6cfc）。対象市場なし、委員会未登録、有効 YES なし。応答は block 固定ではなく、container 結合の有無はこの RPC から判定できない。登録・署名・支出・配布は未実施。
- 同じ sink `4d30612b…253cf6cfc` の親 DAA 23,735 で、4台が返した carriage の全 1,729,235 B の SHA256 が `43fe8fb226b2988ee8b45010844bf69e91313ad50abaf79dc50087b4f4a8a1df` に一致。Hotfix の carriage は非空の staged_courts を Borsh で全件直列化する。SmolLM2 class の生 64 B は19箇所、TirContainer の必須キー（enum tag 11 + 同じ64 B）は0箇所。従ってこの親には別rootを含め初回結合行がなく、5取引のうち初回bindingを省略できない。ノード提供の状態を照合したもので、クライアント側で state root は再計算していない。稼働 Hotfix の install_genesis_market は旧市場がある genesis を拒否し、現行の送信手順が要求する市場移行の開始判定 palw_current_protocol_cut は同版にない。登録者の署名・支出は市場移行対応版の適用後に再照合する。
- MAD2の署名済み登録・提案・quorumの通常CLI送信で、同期ノードの実テンプレートから収録候補DAAを取得し、既存の市場移行・投票期限検査へ渡す。選択tipのヘッダーDAAで検査していたため、次ブロックで期限を超える取引を事前に検出できなかった。審査に使うcarriageは従来どおり固定ヘッダーの親状態。Rust構文・差分のみ確認。実登録・投票は未実施。
- TB1HCR01のROLE保持予約に、候補上限に応じたfreeze台帳行と後継4席の割当行を追加。署名前の継続計画審査とNodeのfreeze受付に接続。Pythonの復旧計画回帰53件が成功。公開容量・有効化境界・実署名は未確定。
- 通常交代後のROLE freeze作成に、選択枝のhandoverと前世代のfreezeから当該世代のtermsを導く経路を接続。初回のみ外部openingが必要。通常CLIの手数料署名前にもNodeと共通の候補保存枠検査を実施。Rust構文・差分確認、公開網での世代交代は未実証。
- 公開SmolLM2用の4台照合に --distribution-only を追加。実売買前に同一Finalの受賞原資、coinbase受付、POSITION購入・配分とMiner残高差分を既存の照合器で記録できる。受賞・注文検証のPython回帰33件成功。公開Final、配布の実測、実売買は未実施。
- SCHEDULE のfreeze投票・share解放・batch集約・certificate読取りで、汎用の資格情報を直接渡す経路を除去した。freeze blockの選択履歴からVSSとReadyを再構成した結果を受け取り、別block由来の結果を拒否する。Rust構文と差分を確認。公開profile用のnative carrier・RateClock readerと正規publicationの実動は未完了。
- 公開Final準備。TB1HCR01のROLE保存予約に4席の鍵登録と受理位置12,468 Bを一度だけ計上。EXECの共同Readyが両用途の履歴を再検証する段階にも正の検証作業枠を要求し、Nodeと署名前審査を統一した。容量レビュー回帰53件成功。SmolLM2の承認済み5取引について、各段階で確定する入力・手数料上限・釣銭を運用手順に記録。公開profileの採択、後継計画の実署名、MAD2認可、実FinalとPOSITION配布は未実施。
- 共同Readyの署名前審査で選択履歴の署名検証回数上界を日程から算出。各用途の4窓が50/18/18/18 blueの候補では1回の共同Ready読取で最大5,200回。容量単位の採択に使用できる値で、実行時間・全検証作業は別。Python回帰53件成功。
- SCHEDULE証明書読取時に署名anchorと受理側の選択親の双方から証明書blockを照合し、検査した2点をseedに保持。通常のEXECテンプレートと消費検証に接続し、異なるanchor・選択親への流用を拒否する試験を追加。Rust構文・差分のみ確認。実readerの結線・正規publication・公開FinalとPOSITION配布は未確認。
- Final後の原資準備は通常CLIの moe3-source-template から --output-request でtestnet-12 producerの選択親固定ファイルを直接作成できる。同期・補助金script照合後にatomic作成し、既存依頼を上書きしない。RFC-0014のExecCreditは成熟した仕事に由来し、その同じ仕事の初回報酬に対して将来のcredit消費を事前条件にしない。共通carrier有効時の包含検証と、MOE3の元EXEC予約・Final・成熟・市場決済の検証はそれぞれ必要。Rust構文と差分を確認。公開取引、配布、Rustビルドは未実施。
- TB1署名前審査に共同Readyの論理読取上界を追加。50/18/18/18 blue案は208本文、非coinbaseのMass算定サイズだけで上界26,000,000 B。coinbase・ヘッダー等を含まない。公開容量の1 MiB案は全履歴を再読する現実装に対して未裏付け。Python回帰53件合格。VPS再計測・公開profile変更なし。
- TB1HCR01初回共同Readyは判定後にreceiptとPREPAREDを保存する。この2行の最大1,680 BをEXEC予約に一度計上し、Nodeと署名前審査を統一した。実Borsh長のRust回帰を追加。Python回帰53件成功、Rust構文・差分確認。初回履歴走査の代替資料には使えない。
- TB1共同Readyの履歴再読にcoinbaseの出力・payload上限を反映。208本文の日程では取引部分のMass用サイズが計43,027,296 B以下。ヘッダー・GHOSTDAGと独立した値。Python回帰53件成功。公開設定・署名・資金使用なし。
- 管理4台で /root・/opt・/var/lib の深さ6まで（DB・target・Gitを除く）を読み取り確認。common-87-keys ディレクトリは検出されず、PATHのCLIから現行鍵準備コマンドも確認できなかった。別保管の有無は未確認。容量採択前に4席の公開資料とBondを署名依頼と同じ符号化で照合できるオフライン入口を追加。実鍵生成・署名・ビルドなし。
- IBM testnet-12 DAA 23,748、照会前後のsink 440b8852781b9414bc461f9c12e6d7b530a173ab733263f4cdc0d69152409c28fdb849972aa4a4aa121f60e380dd709c5dd72e3d835fb75932b851eda2467e34。getPalwBondDetailでgenesisの0〜7すべてactive、異なる登録operator IDを確認。現行Hotfixはtb1-common-candidates照会未対応。8件ともgenesisの所有鍵とoperator鍵が別で、従来の候補抽出は全件を除外していた。未発効のTB1HCR01で登録原本のoutpoint・所有鍵・operator IDを照合するよう初回と通常ROLEの共通入口を修正。8件の正例・別outpoint・誤IDの拒否をRust回帰に追加。構文・差分のみ確認。役務鍵、実資金余力、4席選定・署名は未確認。
- 公開testnet-12 DAA 23,749で4台の異なるP2P IDが同じsinkとgenesis Bond 8件の観測値に一致。getPalwAcceptanceReadsで全8 outpointが各93,906,321,001,040 sompiの現存UTXO。各Bondの台帳担保をカバーする。全8件に既存lockがありwithdrawalHeld=true。8件の比較はTB1資格判定のUTXO額条件までで、個別のWork gate余力・BMR1予約・対象exposure・全候補集合・後継4席の確定は別。証跡は docs/evidence/palw/testnet12-genesis-bond-backing-23749.json。
- SmolLM2の承認済み手数料原資をIBMの同期済みtestnet-12で再照合。DAA 23,750、前後のsink 6d41b495e16ffd758c9eefe52549e56c40e535deb83bc5cda4c40166bce1b9f854b6e28bc9352ad6852bb295b24d84fe63e7830db89a4dc2dbee8fd99f50db93 が一致。登録者宛の2出力は6,081,608,351 sompi（DAA 14,267）と243,264,334,061 sompi（DAA 7,742）で想定scriptと一致し、同ノードのmempool・orphan照会で競合支出なし。市場移行発効、登録者署名、送信直前の資金再照合は別。署名・送信なし。
- DAA 23,750、IBMの同期済み選択sink 6d41b495…f50db93 の前後一致で getPalwModelRegistry は bondsActive=25、bondsWithHeadroom=14。Hotfix の registry は全Bondを走査してActiveを数えるため、この時点の全TB1候補数には25という上界がある。14はready用の担保倍率を使う別の集計。後継4席を決める根拠には使わない。容量案でこの時点の全Activeを収容する場合、ROLEの候補保存の可変項は132×25=3,300 B（他の固定項は別）。8件のgenesis Bondだけを母集団とせず、署名前・収録時の実候補集合を共通判定器で確認する。
- SCHEDULEの通常TX producerが参照するpermit一覧と署名直前の再照会に、同じ選択sinkのtemplate RateClockを接続。未来・期限超過slotは署名対象から外し、時計履歴が読めない場合はview取得失敗を返す。包含時には別途、受理carrierより前のslotを要求する。境界回帰を追加しRust構文・差分確認。具体的な公開CarrierHistory reader、公開FinalとPOSITION配布は未確認。ビルド・配備なし。
- TB1署名前レビューは通常ROLEのcommitmentと突合したtermsから公開証拠の保持下限を表示する。候補上限25の例はEXEC 506,637 B、PANEL 504,885 B、ROLE 609,311 B。計1,620,833 B/割当。容量レビューのPython回帰54件成功。合意値の採択・公開署名・配備なし。
- 初回TB1共同Readyの署名前容量レビューにBorsh取引一覧の論理読取上界を追加。208本文の日程は50,373,024 B以下で、ヘッダー・GHOSTDAGを含まない。容量レビューPython回帰54件成功。公開設定は未変更。
- Nodeの共同Ready・用途別Readyで、選択親だけが必要な走査をcompact GHOSTDAGの親リンク読取に接続した。テンプレート・受理ではmergeset全体の外部形式へのコピーを省き、同じcut・blue score・祖先の検査を適用する。Rust構文と差分確認。実測・ビルド・公開有効化なし。
- 並列統合。旧4席とは別の後継候補のoperator順を :7/:0/:5/:6 として公開outpointと照合（候補JSON SHA256 6e164a2ac1346b706f76906655b2afc2714106c882ae06c0aeb1d5e19474e679、528 B符号化）。ユーザーが役務鍵の未作成を確認。候補資格と正式選定は未確定。SmolLM2の初回支出前に対象市場もYESと同じ関数で照合し、同じFinalの受賞CLIは専用補助金の選択tip本文を直接取得できる。モデル認可・予算Python回帰26件、受賞・POSITION照合33件成功。実署名・公開取引・配備は未実施。
- 後継候補の鍵はユーザー確認で未作成。既設testnet CLIの同一digestの key pubkey を用い、秘密を各運営端末に保ったまま4役務鍵と独立storage.keyを現行形式で準備する手段を追加。既存keysetへの再生成を拒否。公開テストseedでIBM CLIとOpenSSLの2,592 B公開鍵digestが一致。ローカルfixtureでcommitment・権限・上書き拒否を確認。実席への保存配置は別途確認。
- 署名済みMOE3受賞の送信時に、最初の手数料取引を送る前に3件のmarker・原資参照・実開示を再解析する。専用補助金、保存済みまたは認証済みのEXEC closeと同一ClaimのOriginalを使い、合意側と同じresolve_moe3_award_workで照合。Rust構文と差分確認。公開受賞・資金使用・Rustビルドなし。
- 分離保管の鍵登録を統合。役務端末は4鍵の所持署名、Bond所有者端末は選択枝の席・初回commitment・全署名を照合し専用journalに固定して既存TB1KEY02を認可する。CLIの分離2段階と従来の同居入口を保全。Rust構文・差分のみ確認。SmolLM2のtimed v3、job 1〜447 tokenの場合、同じClaimのFinal手数料750,000 sompi＋受賞783,750 sompi。実額は署名した入力と釣銭で照合する。公開鍵配置待ち、公開署名・資金使用・配備なし。
- ユーザー指定の4台に後継候補の役務鍵を新規作成。IBM :0、5.104 :5、Host95 :6、169.58 :7、各ホストの /root/testnet12-tb1-successor-bond-<index>/common-87-keys に保存。各席の役務・EXEC・PANEL・ROLEとstorage.keyは各0600・32 B。公開JSON4件のSHA256を各保管元と照合し、署名前の共通検査で全16公開鍵の長さ・非重複・commitmentと席順 :7/:0/:5/:6 を確認した。公開資料は docs/evidence/palw/testnet12-tb1-successor-public/。Bond所有者の署名・候補資格の最終照合・旧席3署名・有効化は別工程。秘密は各端末に保管、公開取引なし。
- 初回後継候補の署名前公開資料にgenesis、元計画ID、世代1、4席順のroster commitmentを併記。生成には既存の復旧本文と同じ符号化を使用。共同Readyの選択枝走査で必要なblue scoreをcompact headerから読み、署名前レビューには日程から求めた親リンクとscoreの読取回数上限を表示する。表示bytesはこれら2項目の論理量で、本文取得・祖先照会を別計上。容量レビュー54試験成功、Rust構文を確認。署名・ビルド・公開有効化なし。
- 共同Readyの受理・template経路は候補blockのhashでcompact blue scoreと既存の通常／保持本文を読み、全headerの再取得を省く。50/18/18/18 blueの日程で共同Ready単体の候補を64 MiB、ML-DSA-87検査8,192回として容量レビューに記録。総partition・有効化境界は未採択。
- 初回と通常ROLE交代の日程について、署名前レビューに共同Readyの論理読取上界（本文＋compact ancestry）、実予約、上界を覆うための追加bytesを表示する。各日程から独立に計算し、署名検査回数と未採択のwork単位は別欄で扱う。公開policy・署名本文は変更していない。
- SmolLM2初回bindingの登録者鍵の保管をIBMで確認。DAA 23,763の同一sinkで4ノードのBond :1公開鍵（ML-DSA-87、2,592 B）が一致し、そのaddress payloadと承認済み原資script、IBMで鍵から導出したアドレスを照合。採択済み14,740 B openingから署名messageを再計算。4台ともMAD2未登録・有償認可なし。署名・送信なし。
- DAA 23,764の同一sinkで後継候補4席のBond所有公開鍵・operator・Work gateの入力を4台で照合し、各所有者端末で同じアドレスを導出。:6はHost95で所持署名、169.58で所有者認可。運用中の鍵は64文字hex（:6は末尾LF）で従来のraw専用所有者readerでは登録不能。TB1所有者と有償CLIの入力にhex対応を追加し、役務鍵のraw形式を維持。Rust構文・差分確認。実署名・配備・ビルドなし。
- 旧4端末の既設委員会JSONの公開鍵を元TB1 planの同番号席と照合。既設ディレクトリに通常readerが要求する2種の既定ファイルがなかったため、TB1初回署名・MAD2採否票で対象席固有の既設ファイルを読めるよう修正。署名journalの位置・domainは維持。ML-DSA-87対応OpenSSLの模擬3票集約を含むPython回帰54件成功。Rust構文と差分を確認。実票・ビルド・送信なし。
- ROLEのfreeze・選出結果公開の各履歴再読を含め、初回・通常交代の6列容量表候補を更新（公開未設定）。＋236日程の3世代カレンダーで論理I/O 99 MiB、検証作業12,672、保持9 MiB。候補partitionは128 MiB／16,384単位。既存Court・送金のMass余裕も照合。Python回帰54件成功。
- ROLE段階7はReady履歴とbatchを含む105本文、対象読取25,437,082 B、ML-DSA-87最大2,604回、復元最大80セル・乗加算360回・逆元16回。初回・通常交代の署名前レビューに反映。Nodeではbatchの親だけを読み、有効な公開条件を確認してから本文を取得。Python回帰54件成功、Rust構文・差分確認。公開署名・変更配備なし。
- testnet-12のTB1HCR01段階表を設計値として採択。新規署名依頼・本文・証明書の出力を採択済みstagePolicyIdに固定。発効境界・旧席3署名・公開有効化は未確定。
- Node側にも初回復旧の採択済み容量表を実装。共通役務を有効にする設定の検査で別表を拒否する。Rust宣言の28行を採択済みJSONと照合し、署名前ツールと同じpolicy IDを再計算。Rust構文確認のみ。公開presetの境界は未設定。
- 公開4台でDAA 23,770（blue 107,758）の選択親・PALW/UTXO commitment・復元state root・旧params IDを再照合。初回後継計画が参照する旧params IDと採択容量表をtestnet-12 presetに保持し、共通役務・初回復旧の発効境界は未設定。証跡は docs/evidence/palw/testnet12-pre-recovery-fleet-23770.json。
- TB1共通役務・初回復旧の発効DAA算定方針を採択。実装統合・ビルド許可時の4台の最大virtual DAA＋512を共用。4台観測CLI、Node設定、署名依頼の出力に反映。数値固定・ビルド・公開有効化は未実施。
- TB1署名本文・依頼・証明書の出力時に、ビルド許可時の4台観測を再読し、最大virtual DAA＋512と計画の両境界・旧paramsを照合。別の境界で出力を拒否する回帰を含むPython対象59件成功。境界の具体値と署名は未確定。
- 有償Miner・G14・Court・Final・受賞CLIのEXEC close／Original入力にblock hash指定を追加。選択枝の保持本文、未保持なら同hashで認証したRPC本文を使う。Original送信時の再照合も保持済みcloseに対応。既存のファイル入力を保全。Rust構文確認のみ。
- MAD2の登録前レビューと採択後の監査で、旧市場の移行workerが次の有限ページで待つ実Claim IDを照会できるようにした。SmolLM2のYES票・市場生成・移行中・モデル別配分を同じ選択tipで別々に確認できる。承認・予算Python26件成功。Rust構文のみ確認。
- SmolLM2の署名済みMAD2提案・YES票について、レビュー後に選択枝が伸びてから収録された場合の照合を通常提出経路に合わせた。元tipから実収録親への同一枝上の連続、正確な署名済み取引、子による一回受理を検査。委員登録の親固定は維持。Python対象27件成功。
- I17のSCHEDULE準備は、freezeブロック適用後の選択状態から世代・roundの予約行を読んで全freezeを保持する。freeze署名・share公開・certificate再構成で同じ内容を照合し、同一ブロックの別予約への準備結果の流用を拒否する。Rust構文と差分のみ確認。公開profileと実reader接続は未完了。
- I17の時計選定で、Nodeの仮想先端のPMTと指定ブロックのPMTを区別した。既存の `calc_past_median_time_for_known_hash` は指定枝の候補値を与えるが、親PMTだけを全carrierの時刻にすると、同じ親で中央値が進まず、cursorがそのslotを消費済みの間は次のheartbeatも作れない場合がある。公開profileの時計規則を決める際は、同一親からの次slot生成、許容timestamp上限、分岐・IBDでの同値を一緒に検証する。TB1の＋512境界はこの時計選定に依存しない。
- testnet-12の現行プロトコル（MAD2・MOE3等）はTB1共通役務・初回復旧と同一DAAに切り替える方針を採択。Node設定検査で部分設定・異なる境界を拒否し、4台観測ツールに3項目を出力する。公開presetの具体値はビルド許可時の観測待ち。後継署名・モデル認可・公開取引は未実施。
- SmolLM2の署名前レビューにも3境界を接続。稼働Nodeとparams/schedule IDを照合したCLIの市場移行・共通役務・初回復旧のDAAが欠落、不一致、未到達なら資金使用前に停止する。TB1署名用rulesetも同じ境界を要求する。認可・予算のPython対象27件成功。実署名・台帳認可は未実施。
- 有償登録のCLIと選択枝の登録を再読するMiner・Panelの出力に、同じ登録key・難易度snapshot・33 byte target・当選候補限定policyを表示。最初のtarget確認はモデル読み込みと所有者鍵の使用前に移した。既存有償経路は厳密なTicket < 2^255。新しい公開profileの初期targetに同値を使う方針は採択照会中。Rust構文・差分確認のみ。
- 有償登録CLIとNodeのEXEC close受付でCourt契約の発効、BMR1責任の開始、署名期限・資金期限を同じ関数で判定する。Nodeが拒否する期限でCLIが役務鍵を読み、署名済み登録を作る食い違いを解消した。候補限定Panelを設定してCourt policyが欠落したprofileも設定検査で拒否する。境界の回帰ケースを追加し、Rust構文と差分を確認。公開preset・実行試験は未変更。
- SCHEDULEのVSS・Ready・freeze・release取引の読取は通常のblock本文が枝刈り済みの場合に同じhashの保持本文を参照する。どちらの本文もヘッダーhash・取引Merkle root・選択枝の受付index/取引IDを照合する。保持本文の正常／欠損回帰を追加してRust構文・差分を確認。全必要本文の保持およびpruned IBDの実動は未確認。
- 枝刈りはSCHEDULE検証に使う取引本文に加え、各ブロックのacceptance dataも削除する。現行Courtの台帳保持はOriginalとEXEC closeに限定され、SCHEDULEのVSS・Ready・releaseの受付履歴全体を復元する根拠にはできない。選択枝の状態・GHOSTDAG・受付データの読取でDB障害をpanicさせず、欠落とDBエラーを呼出側へ伝えるようにした。SCHEDULE専用の期限付き保存とpruned IBDの実証は残る。Rust構文・差分確認。
- SCHEDULEのfreeze集合がそのcarrierの適用終了時にも拘束されるよう、同じworkのfreezeと解放・取消を同一carrierに含む組合せを状態書込み前に拒否する。逆順・3種類の終了操作・別workの独立操作を対象に回帰を追加。別blockでの正規再予約と履歴読取を維持。Rust構文・差分確認、実行未検証。
- 初回復旧のオフライン本文生成でも、共通役務が初回復旧より早い旧候補を署名前に拒否する。発効DAAの前後両方向と、3境界が一致しても4台観測からずれた計画を個別に試験。旧rulesetの符号化ベクトルを維持し、新しい同時発効の照合値をRust/Pythonに追加。関連Python 59件成功。1入力1釣銭の現在の見積式では正規3署名の復旧1件554,025 sompi、4席の鍵登録が各652,062 sompi、初回5件計3,162,273 sompi。SmolLM2の承認済み5件とは別で、支払元・実署名・送信は未確定。
- DAA 23784 の同一選択親でIBMの公開RPCからTB1初回5取引の手数料候補を確認。復旧はIBM、鍵登録は各Bond所有者の1入力。所有者script・非coinbase・未使用・mempool競合なし・Bond登録なし・SmolLM2原資除外を確認した。総上限候補3,162,273 sompi、釣銭は元所有者。支出承認待ち。候補は docs/evidence/palw/testnet12-tb1-initial-fee-candidates.json。
- TB1初回5入力と総額3,162,273 sompiの手数料上限をユーザーが承認。固定した証跡から各席の未署名FUNDINGを生成する運用入口を追加し、5入力の独立・上限合計・支払script幅を照合。通常CLIは資金署名前にmempoolとorphan poolの競合も確認する。3署名、公開配備・有効化は別工程で、支出なし。
- SCHEDULEの既存割当はquantum発行経路であり、公開候補の受領readerが要求する凍結済みExecCreditの割当式は未確定。RFC-0014 §3.1に保護枠を除いたslot集合とcredit集合の独立順位付け案を記載し、PythonとNode.jsで同一の割当・rootを確認した。採択・実装・有効化は未実施。
- 承認済みTB1初回5入力を4台のローカル予約込みPALW拘束一覧とstake bond全件に照合。各台が元のDAA 23,784を選択枝に保持し、同ブロックのPALW・UTXO commitmentが一致。IBM 180、seat5 173、seat7 166、Host95 25件の各PALW一覧と指定5入力の交差は0、stake bondは各台0件。観測時の非拘束を確認、署名前に再照合する。証跡は docs/evidence/palw/testnet12-tb1-initial-fee-lock-review.json。
- SmolLM2有償登録のモデル別配分をソースで追跡。共通認可のepoch更新は当該枝で採掘認可を照合し、有効Bond割当などの適格資本の期間平均が整数で正となるモデルに行を書く。新規割当にはseasoningがある。MAD2採択だけでは行生成を保証しない。公開確認時は同一選択親で認可・割当の有効epoch・モデル行を照合し、有償登録CLIの fundingAtParent で指定額の予約可否を確認する。実台帳でのSmolLM2配分成立は未確認。
- IBMのtestnet-12、DAA 23,789でRPC照会前後のsink一致。SmolLM2はMAD2未認可・委員会未登録、モデル別配分行なし。epoch 7の配分行はbaseの1件のみ。照会した同一取引のBond :0〜:7は全件effective・pendingとも空。該当8出力の外の割当は未調査。証跡 docs/evidence/palw/testnet12-smol-capital-23789.json。
- 資本割当の受理はActive Bond、登録済みclass、割当総額、増加sequenceを検査し、MAD2採択前でも準備可能。epoch 7内で受理された新規割当は720 DAA・seasoning 1の条件でepoch 9（DAA 24,880）から反映可能。公開用候補のcapital-assignment照会に保留割当の反映epoch・DAAを追加し、foldと同じ待機式を使用。未設定・保留・反映後の回帰を追加。Rust構文と差分のみ確認。割当の所有者署名と独立手数料原資は別途必要で、取引は未作成。
- DAA 23,790のIBM同一選択先端で8 Bondともproducer floor不足0、SmolLM2受付理由はTIR_CLASS_CONTAINER_UNBOUND。epoch 7観測の他モデル総weight固定・SmolLM2初回7期平均・未予約なら、20,165,333,013 sompiの資本割当で反映epochの2番目のDAAに1ブロック相当の枠。1 sompi少ない場合も独立計算して境界を確認。将来の報酬枠・実登録の保証ではなく、Bond・手数料原資は未指定。証跡 docs/evidence/palw/testnet12-smol-assignment-sizing-23790.json。
- SmolLM2結合・MAD2手数料の署名前照合で、登録者Bondを含む署名ノードのPALW拘束一覧も調べ、指定入力または釣銭が拘束中なら拒否する。DAA 23,791に4ノードで承認済み2入力と各拘束一覧の交差が空。Python対象28件成功。署名・支出なし。証跡 docs/evidence/palw/testnet12-smol-funding-locks-23791.json。
- 通常CLIに bond assign-capital を追加。指定Bondの初回割当（sequence 1）を対象に、同じtipで登録クラス・Active Bond・未割当・担保内金額・登録者公開鍵を確認してML-DSA-87署名済みobjectを新規ファイルへ出力する。手数料入力と上限を指定する既存のlifecycle送信経路で使用可能。既存割当の置換・自動送信なし。RPCのtip・Active表示に回帰表明を追加。Rust構文と差分のみ確認。
- SmolLM2初回資本割当の独立候補は登録者Bond :1、割当20,165,333,013 sompi、sequence 1。承認済みの両5取引の固定入力を除外し、4ノードで非coinbase・同額同script・PALW拘束なし・stake登録なし・mempool/orphan競合なしの22件から最小額を選定。1入力1釣銭・payload 4,786 Bの上限候補287,337 sompi。指定入力、元所有者釣銭、4台の観測は docs/evidence/palw/testnet12-smol-assignment-funding-23792.json。採択待ち、署名・支出なし。
- SCHEDULEのVSS・Ready走査で、native受付履歴がindex 0の1件のみのgroupは、既存のbody検証規則上coinbaseのみと確定する。件数を走査予算に算入した後、当該bodyの保存・読出しを不要にした。他の取引を含むgroupは従来どおりbodyと受付座標を照合。枝刈り済みcoinbaseのみの成功と通常取引本文欠損の拒否を対象に回帰追加、Rust構文・差分確認のみ。受付履歴自体の保存とpruned IBDの実証は残る。
- TB1のNode側close検証はcoinbase markerを通常・保持済み本文の双方から役務側と同じnative codecで読む。ヘッダー、本文、受付、GHOSTDAG、祖先照会で行欠落とDB障害を区別し、破損を枝刈り扱いする経路を除去。欠落・不整合の回帰ケースを追加。Rust構文・差分確認のみ。SCHEDULE受付履歴の期限付き保存・IBDは引き続き未実証。
- TB1のテンプレートと検証で、通常DB・本文キャッシュに行がなければ、処理中の枝の状態に保持したQF1資料から本文を復元する。復元側は指定block hash・ヘッダー・取引Merkle rootを検査し、EXEC close・Ready・coinbase markerで同じ本文を使う。旧bootstrapは枝状態を渡さない。破損時は停止。Rust構文・差分確認のみ。復元可能な対象はQF1が実際に保持した本文であり、SCHEDULE受付履歴全体の保持は別途必要。
- QF1本文を2件で共有し、1件の保持終了後にcarriageへ直列化し、native preflight・期待state rootを指定したcold復元・本文全bytes照合を行う回帰ケースを追加。最後の保持終了で削除する差分を巻き戻し、元rootと本文を復元してから再適用する。Rust構文・差分確認のみ。実行試験、公開網のrestart・IBDは未実施。
- TB1初回後継計画の署名前previewに --preview-pay-address を追加。同期済みtemplateのDAA・blueをNodeへ渡し、同じtip・時計・親PALW commitmentについて計画が受付可能か照合する。将来期限の見積りだけを行う従来モードも維持。IBMの現行ノードでtemplate取得成功（DAA 23,796、blue 107,810）。公開後継計画の受付判定・署名は未実施。対象Python 55件成功。
- 旧席のcommon-authorizeでも鍵を開く前に同期済みのローカルtemplateを取得し、選択親・親commitment・実blue score・計画本文をNodeのpreviewと照合。発効済みで計画の受付開始前ならDAAだけを有効開始まで進めた見込み確認を許し、支払時は実時計で再検査する。登録済み旧席公開鍵からtemplate宛先を導出。署名・支払が同じ応答検査を使用。Rust構文・差分確認、関連するオフラインPython 55件成功。Rust回帰ケースは実行前。公開署名・支払なし。
- TB1初回復旧の旧席署名と資金署名前に、ローカルNodeのconsensus schedule IDも照合する。指定5入力の未署名Fundingを5064a2f35の証跡と照合し、入力・額・承認DAA・個別上限と総額の一致を確認。公開署名・送信なし。
- 初回資本割当CLIは予算開始とモデル別配分開始が異なる場合、配分epochを確認してから所有者署名へ進む。配分未設定・開始直前・epoch 0のRPC表示を既存回帰に追加。手数料搬送は既存の明示outpoint・合計上限・tip照合を利用する。Rust構文と差分を確認。資本割当署名・支出なし。
- モデル別配分RPCは、候補DAAが新epochに入り選択親がまだ旧epochの場合、旧weightから新枠を外挿していた。切替前の残枠0と、切替後に集計待ちの未確定値（null、allocationRollPending）を区別し、既存の台帳受付規則に合わせた。Rust境界ケースを追加、構文・差分のみ確認。
- SCHEDULEのVSS・Ready走査でnative受付索引が枝刈り済みでも、選択親本文のcoinbase 1件で受理ヘッダーのaccepted ID rootを再現できれば、役務取引がない区間を通過する。通常の台帳検査と同じroot関数を共有し、走査枠は1件消費。他取引を含む区間、本文欠落、DB障害は通過しない。境界回帰を追加しRust構文・差分を確認。実pruned IBD、通常取引を含む受付履歴の復元は未確認。
- SCHEDULEのVSS・Ready走査で、受付索引欠落時に単一親・全件受理の区間も復元可能にした。保持本文、全tx ID、受理ヘッダーの完全なaccepted ID rootを照合してから本文順に役務取引を読む。走査残枠とMerkle作業領域を先に検査する。部分受理・複数親から役務の受付順序は推定しない。順序・部分受理・複数親の回帰を追加。Rust構文と差分のみ確認。一般の受付索引保持と実pruned IBDは未完了。
- SCHEDULEのfreeze証明とrelease batchの読取りにも、枝刈り済み受付の選択親本文照合を接続。受理ヘッダーが裏付ける範囲で、指定搬送block・一意の取引ID・funded lifecycleを検査する。本文にあるだけの部分受理、異なる搬送block、coinbaseでは公開扱いしない。該当ケースを既存回帰に追加。Rust構文・差分のみ確認。複数親・部分受理の一般復元、実pruned IBDは未完了。
- SCHEDULEの一般履歴を調査。with_accepted_archive_v2 は枝刈り対象と同じAcceptanceData DBキーを参照するため、独立した復元元にはならない。RFC-0014 §3に復元可能な2条件とarchival・pruned照合対象を記録。通常起動でwith_exec_carrier_readerを呼ぶ箇所とCarrierHistory具体実装も未確認。初回有償ClaimのFinalと、受賞後のExecCredit割当に必要なこの実装を区別する。
- DAA 23,804の公開4ノードで各照会の前後のsinkと同一ヘッダーのPALW state rootが一致。SmolLM2はMAD2委員会未登録・未認可、モデル別配分行なし、登録者Bond :1は割当なし。epoch 7の総weight 154,618,351,126,956は割当候補の算出時と一致。Host169の公開JSON RPCは26354で、同居の26314は別プロセス。署名・送信なし。証跡 docs/evidence/palw/testnet12-smol-allocation-review-23804.json。
- IBMの公開testnet-12 DAA 23,806で前後同一sinkのもと既知のexecutor Bond :0〜:7を照会。8件とも打切りなし。旧reserveに影響し得る非終端Attemptは :5 のbase classに21件（receipt_licensed 15、panel_bound 3、provisional 3）、SmolLM2は0件。移行workerは該当モデルの元債務を待機する。委員会登録後の認可事前確認はgenesis市場の移行中状態も受理するため、これら21件の終端をSmolLM2の認可前提にしない。全Bond横断調査ではない。証跡 docs/evidence/palw/testnet12-market-claim-review-23806.json。
- 公開Final証跡の読取りで、元のEXEC closeのDAAに対する当選候補限定policy・難易度snapshot・257-bit targetを署名済み登録と照合する。snapshotとclose DAAを証跡に保存し、4ノード収集側は保存済みcloseヘッダーのDAAと照合後にTicketを再計算する。境界を取り違えた証跡を拒否するケースを含むPython 2試験成功、Rustは構文確認のみ。初期targetの新規採択・有効化・ビルドは行っていない。
- SmolLM2の報酬配分・売買の証跡収集時に、認可準備と同じSHA256固定の候補定義を読み、Finalの元登録に由来するclass・descriptor・inventory・tokenizerの全件一致を要求。各識別子を個別に取り違えたケースを含むPOSITION 15件と認可19件のオフラインPython試験成功。Rustは構文のみ。候補の固定は台帳認可を代替しない。
- 有償EXEC登録CLIが親のDAAでtarget・資金・Court条件を固定していた。オンラインでは同期済みtemplateのDAAで評価し、そのblue scoreがEXEC closeと一致することをNode受付と同じ条件で署名前に確認する。早過ぎる・遅過ぎるblue、公開DAA到達、無効期限の境界ケースを追加。Rust構文と差分を確認。ビルド・Rust試験・公開署名は未実施。
- 署名済みEXEC closeの提出直前にも同期templateのblue・DAAを取得し、Nodeと同じclose位置を照合。Panel支払指示の有効期限も同じDAAで確認する。TB1共通Readyのオンライン資金署名・提出ではtemplateのblueでVSS受付窓を判定し、DAG上でblueが複数進む場合にも対応。Rust構文・差分確認のみ。公開取引・Rust試験は未実施。
- 通常heartbeat minerは空のextra dataでtemplateを取得し、EXEC closeを完全検証してから選択親に結合したfreezeをcoinbaseに格納する。templateとNode受付で、blue・公開DAA・round期限に対する同じ位置検査を準備履歴復元前に実施。Nodeはcoinbaseのfreeze不一致も履歴読取り前に棄却する。Rust構文・差分確認のみ。公開網の同梱・受理は未実証。
- 有償EXEC登録のcloseとprogramは同一ブロックが必要だが、CLIの通常送信は取引単位。testnet-12の既存heartbeatパケット読取りを拡張し、register-paid-hex64の出力を直接指定してclose・program・最大3件のPanel支払指示を一括掲載できるようにした。選択親・元署名bytes・異なる費用入力・Mass・Nodeが生成したfreezeを照合する。専用の回帰ケースを追加。Rust構文・差分確認のみ。公開採掘・実行試験は未実施。
- 通常heartbeatのローカル掲載経路を当選Originalにも接続。CLIが保存した3取引（資料供給ありは4取引）から署名済み登録期限とClaim IDを取得し、四RootのTicket・固定target・所有者署名を照合。選択親に対する完全なNode受付検査とcoinbaseのClaim markerを経て、全取引が一致した候補だけを採掘する。Rust構文・差分確認のみ。実LLMの当選、公開Original受付とFinalは未実証。
- G14の完全再実行で一致した場合に限り、CLIの保存パケットにClaim・duty期限・承認markerを含める。通常heartbeatは1席の承認とClaim参照を同時収録し、Nodeが選択枝のdutyと署名から生成したmarkerを確認する。通常RPC送信でも新形式の期限・markerを照合し、旧形式は既存検査を維持。形状・Claim取り違えの回帰ケースを追加。Rust構文・差分のみ確認。公開G14・Finalは未実証。
- 公開Court終端後のFinal要求・元Claim参照・work disclosureの3取引を通常heartbeatに同時収録する経路を追加。CLIは選択枝の審査結果からFinal markerと元EXEC予約の失効DAAを保存し、RPC再提出時にも両方を再照合。minerは全3取引とNodeが生成したmarkerを照合する。欠落・別Claim・空disclosureの回帰ケースを追加し、Rust構文・差分を確認。公開Final・決済は未実証。
- MOE3受賞のCLI準備・署名と送信前検査で、原資blockのDAAに加え同期templateの決済DAAでも同じOriginalの予約・Court・未消費条件を確認。原資の支払scriptは原資blockに適用された契約で照合し、子で予約が失効する場合は送信前に止める。オフラインでは原資DAAを下限とする。Rust構文と差分のみ確認。実決済・資金使用なし。
- SmolLM2の承認済み手数料入力を確認する際、各outpointをgetStakeBondでも照会する。stake行あり・応答形式不明を拒否するオフライン試験を含む関連Python 28件成功。IBMの公開testnet-12 DAA 23,815で照会前後のsink一致。元入力2件は額・所有者script一致、mempool/orphan競合なし、PALW拘束一覧に該当なし、stake RPCのavailableはいずれもfalse。観測はIBM 1台。署名・支出なし。証跡 docs/evidence/palw/testnet12-smol-admission-inputs-23815.json。
- 新規有償登録の初回難易度を採択できるよう、testnet-12 genesis・Ticketの整数順・厳密比較・33 byte targetを docs/evidence/palw/testnet12-initial-ticket-difficulty-candidate.json に固定。提案するsnapshot IDはファイル全bytes（末尾LFを含む）のSHA3-512、743d8c130582c901da91b9ce0bccf5542c626b7232dde7287b748bb7b0fa12933df70b0623181a26eae6b41502db0823d3c0a0330441112a9bb0d5ccb576fa93。PythonとNode.jsで一致。RFC-0004 §4の式にD=2を代入した2^255と、直前・一致・直後の判定を照合。ユーザー採択待ち。公開設定・発効DAAは未設定。
- I17の選択枝readerで、搬送枠を報酬検査へ渡す前にnetwork・世代・RateClock・容量を台帳適用と同じ関数で検査。templateでも将来・期限切れの受付slotを拒否する。native履歴の具体readerと公開有効化は未接続。
- RFC-0014 §3.1候補のslot集合commitment、work・slot順位、割当rootの計算を実装。101→TX、105→SLICEの例とrootをPythonで独立再計算。Rustの構文確認のみ。割当policyは採択待ちで、公開readerへの接続・公開設定は未実施。
- SmolLM2の正規YESを照合した同一選択tipで、登録者Bondの初回資本割当のclass・金額・sequence、保留／反映、実epochのモデル別配分を照会する verify-assignment を追加。異なる枝・epoch・割当の拒否を含むPython関連29件成功。公開網の割当・署名・支出は未実施。
- testnet-12 DAA 23,820で初回復旧・4鍵登録の承認済み5入力を4ノードで照会。各照会前後のsink、4台のsinkとヘッダーPALW state rootが一致。5入力とも所有者script・額・確認DAA・非coinbaseが一致し、mempool/orphan競合・PALW拘束・stake登録は観測されず。使用時は再照合する。署名・送信なし。証跡 docs/evidence/palw/testnet12-tb1-initial-inputs-23820.json。
- 初回TB1の公開certificate組立は、4席から届いても全署名を検証し、元席番号順に3席だけを収録する。Mass事前審査も実収録3署名に合わせ、承認済み復旧手数料上限554,025 sompiを超える4署名形式の生成を回避。試験専用ML-DSA-87鍵による4席・不正な第4票の拒否を含むPython 55件成功。実席署名・公開送信なし。
- 初回TB1復旧のノード設定検査と署名対象ruleset生成で、既配備params IDと採択済み段階表をともに照合する。旧params IDを取り違えた候補が別の署名対象を生成できた箇所を修正。固定値をDAA 23,770の4台の証跡・署名前の運用検査と照合。関連Python 60件成功。Rustは構文・差分確認のみ。発効DAA・署名・配備は未実施。
- 公開Finalの4台照合で、元EXEC closeとG14 dutyの証明書に一致するEXEC・PANEL公開を同じFinal状態から取得。両certificateとPANEL closeの選択枝ヘッダーを保存し、EXEC closeからFinalの子まで8段階のblue score順を検査する。公開順逆転を含むオフラインPython対象2試験成功。Rust回帰を追加し構文のみ確認。公開Finalは未観測。
- 当選Original受付でexecutor・producerのG14除外IDをその登録契約に基づき保存。PANEL抽選で当選Originalの除外行またはproducer IDが欠けると旧候補集合に戻れた分岐を閉じた。既存の旧契約の候補と重みを維持。両ID欠落・片方欠落・適格席のみの選出候補・旧履歴のRust回帰を追加。Rust構文と差分のみ確認、公開抽選・ビルドは未実施。
- G14承認CLIが元duty期限だけを見てCourt hard期限後にも完全再実行・署名し得たため、選択台帳のhard終端（当日を含む）と元期限の早い方を再実行前・送信前に適用した。旧packetも実送信時に同じ終端を照合する。資料要求workerとG14不一致noticeも初回／継続の申立期限に合わせた。Rust構文と差分を確認。ビルド・公開実行は未実施。
- 初回SmolLM2のCourt予約下限を固定済みdescriptorのbase・frame双方のBLAKE2b commitmentを確認して算出。現行check_evidence_stockはinventoryの1,330,311葉 × PARAM_FRAGMENT_BYTES 34,820 Bだけで46,321,429,020 Bを課す。最短jobを1 token、max_position_tilesを楽観下限1とすると、4木の件数97/2/64/99、98位置のtileと4木のopeningがさらに1,613,712 B、合計46,323,042,732 B以上。実際のtile数・仕事資料・2つのsource blockは別途必要。これはこのモデルの現行検査式による論理量で、採択値や物理ディスク量ではない。TB1保持9 MiBをCourt上限に流用できない。公開Court profileの検査に、少なくともOriginal本体・2つのsource枠・証拠枠が1件収まる条件を追加し、登録時と同じchecked算術を使用。境界・overflowのRust試験を追加し構文のみ確認。未採択・公開設定なし。
- Courtのパラメータ断片予約を、各葉の最大搬送量の積から、登録programの全テンソル実体長・各葉の4 B索引・各Merkle経路の64 B siblingの総和へ訂正。全葉を異なる提出者が提出しても各葉1回分を予約する。SmolLM2の1,330,311葉では索引と経路が1,771,037,084 Bで、テンソル本文と他のCourt資料は別に加算する。0〜256葉で総経路数を葉ごとの独立計算と照合。実openingとのRust回帰を追加（未実行）。公開値・署名・支出の変更なし。
- SmolLM2の登録program BLAKE2b・tokenizer IDに一致するPALWTIR1のheaderを読み、重複のない1,332 tensor instanceの長さを合計した。採択済みrootのPALWART3 pack記録（index SHA256を再照合）のweights.bytesと一致し、inventory root・葉数も登録資料と一致。Courtの全parameter断片1件分は本文1,866,642,528 B＋索引5,321,244 B＋27,589,310 sibling × 64 B＝3,637,679,612 B（3.388 GiB）。最短jobかつ1 tile/位置という既出の下限でも他openingを含む証拠枠は3,639,293,324 B以上。実際のposition tile、Original・source枠、既存の義務は別に確保する。公開profileへの値の設定は未実施。
- 登録SmolLM2の最短job（98位置）でCourtのtile数を確定。roundtrip PALWTIR1のprogram BLAKE2bが登録descriptorと一致することを確認し、Borshのblock・commit・shape・scheduleを末尾まで読み取った。DecisionLogits::for_nodeと同じく各commitを64 lane単位で切り上げ、各位置0〜97でpre 32＋layer 832×24＋post 800＝20,800 tile。max_position_tilesをこの最小適合値にした場合、check_evidence_stockの現行式は98×20,800×(4,170＋15×64)と4木・全parameter断片の合計14,095,876,664 B（13.128 GiB）を要求する。証拠枠のみであり、Original・source枠・既存義務・時計条件は別。台帳設定・ビルド・署名は未実施。
- SmolLM2では証拠枠を13.128 GiBに増やすだけで受付可能にならない。登録programの最短jobを独立にデコードし、check_evidence_stockが時計検査より先に呼ぶhex64_history_bounds::checkのopening漸化式を照合。attn+mlpのcommit node 25（Clamp、入力node 24、出力2048 lane）は1 laneの上界12,289 openingで、MAX_TILES=512を超える。これは静的拒否条件であり、実際に12,289個の異なるtileが必要という測定ではない。実readerは(position,tile)を重複排除する。既存codec内に収まるかは、value依存の選択肢も含む一意座標数・parameter piece・元素数・termsの上界を検証する必要がある。別に現行時計式は最短jobで2,038,662資料座標×要求応答2回、data最低4,077,324 DAA（daa_per_service_unit=1）を要求する。どちらもTB1の公開待機とは別。公開時計・stockの採択前にこの二条件を解決する。ビルド・台帳実行なし。
- Courtの1反証に必要なopeningの受付上界を実readerのキーに合わせた。同一位置では「現在のtoken＋直前occurrenceのcarry tile＋当該blockで対象nodeより前のcommit tile」の全座標数でも上限を取る。履歴KV・前位置のstate writerの参照は別に加算し、この上限を適用しない。登録SmolLM2のattn+mlp node 25では現在位置の上界が12,289から33になり、512件枠でのこの過大評価を解消。モデル全体の受理・時計・parameter pieceは未確認。履歴込み512/513境界のRust試験を追加し、構文と差分を確認。ビルド・公開有効化なし。
- Courtのparameter断片数を各param instanceのinventory葉数で制限し、rank-2 MatMulの直接左辺では各出力laneが読む1行内の断片数を使用。右辺の列読みにはこの短縮を適用しない。登録済みSmolLM2最短jobのprogramを独立にデコードして3 blockの全17 commit nodeを照合。node 42の断片上界は2,083から6（6個の別param各1葉）になった。現在の数値検査で拒否される定義は9から2に減り、残りはlayer node 159（elements・terms・履歴opening）と265（opening上界833、上限512）。公開clockの受付判定は別途未解決。Rust構文・差分を確認。ビルド・台帳検証は未実施。
- Courtの同一位置のopening上界が512を超える場合、対象laneの演算から全入力を逆にたどり、実際に到達できるcommit出力・carry・tokenだけを重複排除して数える。登録SmolLM2のlayer node 265ではnode 246の128 tile＋node 178の32 tile＝160。既出の833件による拒否を解消。node 159は現在位置で96 tileだが履歴参照と演算量の上限は引き続き超過する。重複分岐・commit境界・tokenを含むRust回帰を追加し構文と差分を確認（Rust試験は未実行）。公開受付・期限は未変更。
- 登録program（BLAKE2b 0352ec7c…）のlayer node 159を1出力laneから独立に逆展開した。H=98で同一headのQ109が1 tile、K124・V76が各98 tile、合計197入力＋対象1。scoreのnode 132は98×64項、138・144・153が各98項、計6,566 terms。Gather 134/155のdataはconstで、index値は履歴座標を変えない。memoと同じ(node, element)単位で数えると20,366演算要素。H=1/2/64/97/98の各lane 0/63/64/2047を座標展開で照合し、それぞれの値は207H+80要素、67H項、2H+1入力tileと一致。Rust実評価・全programの一般的受付判定ではない。現行の静的受付拒否は残るため、重複を扱う一般的な上界を、登録時の計算費用も制限して実装する必要がある。既存parameter_coverは旧step binding／dissection leafを要求し、この入口では直接利用できない。
- Court静的検査の演算量に、Demandの(node,element) memoに対応する一般上界を追加。共有入力への要求を逆順で合算し、各nodeの異なる要素数までに抑える。commit済み入力で停止し、別contextに移るFixed stateは従来の上界を使用する。SmolLM2のH=98・node 159の式を独立計算し、867,844,693要素／124,234,110項から633,143要素／207,074項に縮小した。まだ1 head内に固定される軸を区別しないため、各131,072の上限を超え、受付拒否は継続。共有入力とstate境界のRust回帰を追加、構文・差分確認のみ。
- 単一laneの需要で固定された軸に由来IDを付け、broadcast・transpose・縮約・MatMulのbatch軸等で同じ座標が保存される範囲だけ演算量の上界を絞った。複数入力経路で由来が異なれば固定を解除し、履歴長を表す可変軸から固定幅を差し引かない。登録SmolLM2を独立にデコードして同じ軸規則を適用すると、H=98のnode 159で20,366要素・6,566項となり、前回の座標展開と一致。両演算量は各131,072の範囲内。履歴tileの受付検査はなお拒否し、Court期限も未解決。軸の回帰試験を追加（未実行）、Rust構文・差分を確認。
- Courtの履歴tile上界を修正。HistAppendの[H,row]を[H,groups,width]へreshapeし、同じgroupが固定され、幅が64 lane単位で整列する場合に、各過去行で参照可能なwriter tileを数える。別経路の参照は加算し、不整列・group未固定は従来の読取回数を上界とする。登録SmolLM2最短jobのnode 159で、H=98のK・Vは各97履歴tile、現位置上界96と合わせて290入力tile（上限512）。独立した座標展開の197入力tileもこの範囲に入る。登録programの静的な数値上は最後のnode 159も収まる。Rust受付実行、Court期限、署名、有償認可は別途未確認。整列・未固定・H=1等のRust回帰を追加し、構文・差分を確認。
- Court監視workerのTrace探索を追跡。外側の位置recordは順に読み、初めて異なる位置で兄弟hashから最初の異なるtileへ降下する。資料待ちのたび同じ探索を再開しても、照合済みのローカルtileとMerkle経路を1位置・深さ＋1件まで再利用するよう修正（SmolLM2の20,800 tileなら最大16件）。選択枝の公開資料・要求状態は毎回読み直す。別位置・競合枝での上限・取得失敗のRust回帰を追加（未実行）。これで同じ先頭からのLLM再実行の繰り返しを削減する。全要求者の保存義務と単独反証者の期限を区別しており、公開時計の値は未変更。Rust構文・差分のみ確認。
- SmolLM2最短jobで、同一選択枝・1人の監視者が最初の反証までに要求する異なるopeningの保守的上界を算定。外側4木262、Readout対応tile最大64、選択tokenと期待tokenのlogits最大4、初回の異なる位置のMerkle降下16、局所証拠の入力＋出力513、計859。20,800葉の各不一致位置で降下回数が16以下であることを独立確認。応答ごとの再送、他者の合法な要求・処理枠、包含遅延、既存資料義務を含む期限保証ではないため、これを根拠に4,077,324 DAAを置換しない。監視workerは同じtip上で認証済みHistoryWorkのattempt、Ticket、四Rootをtile照合で再利用し、tileごとのOriginal本体の再読込を除去した。公開openingの両経路認証と監視結果返却時のsink・import epoch確認を維持。Rust構文・差分を確認、ビルド・公開実行なし。
- 同一DAAで複数Claimの資料要求が競合すると供給者に帰責できるmarkerは1件だけだが、応答workerは座標hash順の先頭64行だけを走査していた。選択枝の既存の予約索引から候補DAAの対象を1件取得し、期限内・未応答・元Claim一致を確認してworkerが最初に試すよう変更。固定支払元・提出資料の検査を維持し、対象外・供給不能なら通常の走査を続ける。ページ内重複を除き、同じtipでもvirtual DAAが変われば再照会する。合意上の予約・既存の期限は変更なし。Rust構文・差分を確認、実供給・ビルド未実施。

### 当選候補限定Courtの公開設定候補（SmolLM2最短job、未採択）

| 設定対象 | 推奨する扱いと適用範囲 |
|---|---|
| 資料取得 | 単独監視者の初回反証まで最大859座標。全要求者に認める座標は2,038,662。現行の予約式は data ≥ 4,077,324 × daa_per_service_unit。署名済み供給者に帰責する場合、正の包含遅延より間隔が長いため最小間隔2でも8,154,648 DAA。公開設定は保留し、全Claimで競合した際にどの要求が期限内に搬送できるか確定する。 |
| 資料保持 | 最短job・1位置20,800 tileの証拠枠下限は14,095,476,628 B。旧式14,095,876,664 Bから、親Traceの応答前予約と応答後に可能な全子tile予約の重複400,036 Bを除いた。Original・参照元2枠・既存義務は別途確保する。TB1の9 MiBは別枠。誤ったTraceの反証にも使うため、正常時のtile数で署名済み上限を切り下げない。 |
| 期限・料金 | 初回申立後に取得・再実行・提出・裁定・包含を収容し、保持・責任を裁定期限以上かつ資金期限以内に収める。正の包含遅延、保護Mass、搬送料、供給者の署名済み支払条件が揃うまで公開profileを無効に保つ。 |
| 分割搬送の接続 | 直接反証を分割するとき、最初の有償openingを準備する段階で、同じClaim・索引に既に保持したパラメータ断片を本文まで比較する。一致した断片は再送不要、不一致は支出前に拒否する。未登録・一致・不一致の回帰ケースを追加。実行前。 |

- Court資料要求の見積りと受付が搬送候補のDAAで同じバッチ期限を使うよう統一した。workerは設定内の座標を最大16件ずつ見積もり、先行要求の応答待ち中も別の座標群を要求できる。期限・Mass・支払・既存予約は各搬送で照合する。全落選・混合・全当選の予約付替えと期限後の二重解放、Trace親子の予約ピーク、バッチ境界・重複・枝変更の回帰ケースを追加した。Rust構文・差分確認のみ、実行前。全Claimが競合する際の期限保証と公開設定は未確定。
- Court資料要求は、同じ親を必要とする座標と既要求を除いた後、同一枝上で最大16座標を一度照合し、期限・保持枠に収まる最長の先頭部分を見積もる。供給契約がある場合、台帳writerと同じ開始DAA式で先約を照合し、先に競合しない座標を送れる場合はその範囲を選ぶ。先頭から競合しても第三者供給は可能であり、供給者への帰責は実際の包含機会を要する。監視者側の半数ずつの再照会を除去。全Claim走査中の一時的なOriginal本文欠落は他Claimを妨げず再照会する。予約競合と本文回復の回帰ケースを追加、構文・差分確認のみ。
- 有償Challengeの通常CLIで relation=tir_lane は witness に完全なPALWHCW1、relation=exec_input は disclosure にEXEC入力反証を指定する。Nodeと同じ判定で直接提出、または最初の不足opening／パラメータ断片と元Claim参照を準備する。分割時は各段階の台帳受理後に同じwitnessで再準備し、finalFilingがtrueの段階で裁定用の反証になる。オンライン署名前・公開Court反証の再送前に候補DAAと選択枝の初回／継続期限を照合。workerも分割搬送・応答期限をvirtual DAAで判断し、同じtipでDAAだけ更新されれば公開要求を再走査する。旧走査journalの読取と部分走査の進捗を保持。大きなwitness入力・誤った形式・時計更新と再開の回帰ソースを追加。Rust構文・差分確認のみ、実送信・裁定未実証。
- 分割反証の署名済み2取引を送信する直前に、元のClaim・Original・時計と現在の選択枝を突合する。パラメータ断片はNodeの包含処理と同じdescriptor・inventory path・重複・残容量の検査を使用する。第三者が持ち込むopening（0x83）はブロック受付と同じwire解釈・四Root／tile照合・応答予約の付替えを使用する。枝または候補DAAが検査中に変化した場合は送信前に再確認を求める。通常要求との識別、単一座標・別Claim・受付期限の回帰ケースを追加。資金とmarkerは従来どおりNodeで包含時に検査する。Rust構文・差分確認のみ。
- Courtの登録時再実行見積りで、history軸を持つ出力は各位置の実行範囲 min(position+1, window) を合計する。98位置・window≧98なら1本のhistory軸は9,604から4,851軸単位へ訂正。固定軸、複数history軸の残り、各laneの最大演算費用、全提出者の搬送・保持枠は維持する。単独監視者の859座標を登録時の再実行回数の上限には使用しない。局所反証workerは不足した最初の入力座標を記憶し、同一Claim・Original・import世代の同じ選択枝で資料が届くまでは、モデルを開き直さず現在の台帳で要求を再見積りする。別枝・再import・資料到着後は通常の検証に戻る。history窓飽和・複数軸・overflow・枝変更の回帰ソースを追加。Rust構文と差分を確認、実行前。
- 新規の署名済みCourt時計を持つ全登録slotについて、EXEC公開前に裁定期限の取り得る区間と共通の同時処理枠を予約する。CLIとNodeは署名条件から同じ区間を求め、旧Court・他slot・受理済みOriginalを含む最混雑区間の余裕を確認する。DAAの全数走査は行わず、実在する義務の区間端で集計する。当選時に同じ予約を実期限とClaimへ一回だけ付け替え、未提出分の資料枠は元の資金期限後に解放する。旧形式の未割当stockは元の受付条件で処理する。復元時の所有行・正の資料量・期限の関係、全当選／全落選／混在、満杯の中間区間、再送、差分の再適用・巻き戻しの回帰ソースを追加。ソースと差分の静的確認のみ。複数Claim間の資料搬送Mass・検証量・供給者の包含機会を期限まで保証する全体の割当は別に残る。公開値は未設定。
- 新規の期限区間付きEXEC予約から成立したClaimでは、有償資料応答の割当に先約済みの他Claimと既存Courtの処理予約を反映する。最大16座標を元の順序で収容し、各座標の区間内に署名済み包含遅延を確保する。バッチをずらす余裕は hard − (notice + data + reexecution + filing + adjudication + inclusion) の未配分分だけとし、実際に使った余裕をClaim別の可逆な行から一度控除する。先約同士の競合で枠が取れない座標も第三者による供給を受理できる。供給者への帰責には実ブロック・原資・料金・期限の観測が必要。早期の適格応答では当該座標が所有する未来のmarkerを解放する。旧Claimの期限式を維持。256配置の全探索との照合、既存Courtと他Claimが同時に予約済みの例、期限端・残余ゼロの試験ソースを追加。コンパイル・試験実行は未実施。EXEC公開前の全登録分について搬送量・検証量を期限別に確保する残件は継続。

### SmolLM2最短jobの容量・期限比較（旧 pre aa1ad0f61、改訂 f07221882、公開値未採択）

SmolLM2最短jobの登録済み幾何を使用する。入力97、回答2、Readout 64、Trace 99、98位置、各位置20,800 tile。候補は局所反証2件、各859 opening・16 parameter leaf、同時未応答は最大16。独立した分割反証は2事件・各4,394,899 B・断片16,384 Bを候補とする。全申立者がこれを越えても成功 Final を保証するという意味ではない。

| 資源 | 旧契約 | 新契約の候補値・算定根拠 |
|---|---:|---|
| Nodeの証拠予約/当選Claim | 14,095,476,628 B | 通常 2 × (859 × 5,130 ＋ 16 × (34,820 ＋ 364)) ＋ 独立分割 9,124,850 = **19,064,078 B**。全証拠枠で **99.8648%減** |
| 合計保持予約/slot | 旧証拠＋仕事資料＋2 source | 証拠19,064,078 B＋仕事資料25,482 B＋2 × 採択したsource body上限。モデル共有時も最後の保持者の責任をカバー |
| 共通モデル重み | 証拠枠に全断片3,637,679,612 Bを計上 | 登録済み重み本文1,866,642,528 Bを提供者で共有。Nodeに搬送した認証済み断片はinventory root・leaf別に1本文 |
| 提供者のTRACE | 各tileの最大応答・個別認証経路を証拠予約に算入 | 2,038,400 tileをoff-chainで各1回保存。rank ≤ 4、64 lane × 4 B、frame 20＋4×rank B、長さ2 Bより、tile本文ファイル ≤ 599,289,600 B。位置・入出力journalは別。実測使用量ではない |
| 資料取得 | 4,077,324サービス間隔 | 2件枠で3,436間隔以下の直列搬送予算。最小間隔1なら3,436 DAA、帰責の例で間隔2なら6,872 DAA（旧8,154,648 DAA比99.9157%減）。包含・裁定・再実行・noticeは別 |
| 独立再実行 | 資料取得ごとの全量再実行を予算化 | 深さ15で1件あたり最大17回の全量相当と688,914,432局所評価単位。実行費用の式は登録programとjobに依存 |
| 搬送・裁定 | nativeの本体・参照・手数料を計上 | 本体と参照のMassは維持。独立分割は1ブロックに断片と参照。最大断片の2取引は24,180 Bと7,731 B。合計compute 53,331／transient 127,644。slot全体の予約は全段階の各軸最大。実入力のstorage Massも包含時に検査 |
| 提出・裁定期限 | 元clockに固定 | 資料用断片32＋通常事件2＋独立分割2×269で提出572間隔、裁定4間隔以上。資料取得を含めると計4,012サービス間隔。notice、再実行、包含を加えた値をhardの下限とする。元のnotice・hard・material・liabilityを個別保存。未解決の元義務を保全 |

算定根拠は `local_evidence::check`、`split_case_stock_bytes`、`winner_service_rate`、`NativeCarriageMassParamsV22::non_contextual_envelope`。最大断片のnative本体は署名済み取引の固定部分7,491 B＋manifest・index等305 B＋16,384 B、参照は7,491 B＋240 B。testnetの係数から、2入力合計のcomputeは31,911＋2×(10,000＋71×10)、transientは31,911×4。1回の終端検証には署名済みreplay rateに加えて5,787,664単位/DAAを予約する（局所裁定上限262,144＋1,048,576、本文4,394,899、269×305）。登録の再実行予算は2件合計で34回の全量相当＋1,377,828,864局所単位を収容する。旧契約について同尺度の比較可能な検証ピーク・実効Massの実測値はない。

採択候補の費用は既存relay料率を `r` sompi/1,000 Massとして導く。最大断片ペアの非contextual分は本体・参照それぞれ最低 ⌈96,720×r/1,000⌉、⌈30,924×r/1,000⌉ sompi。分割契約の最低手数料は最大断片の本体側を候補とし、予算を立てる際は最大538ペアを数える。実際の支払には正の手数料・元の上限・合法な釣銭・実入力のstorage Massを照合する。供給者側は別に1,718応答ペアを確保する。期限の候補は採択するサービス間隔 `d` に対し、data ≥ 3,436d、filing ≥ 572d、adjudication ≥ 4d。帰責用の例 `d=2` なら6,872、1,144、8 DAA。包含余裕と再実行速度を加えたhard以前に正常に収容できることを確認して採択する。発効は全検証後に別途固定し、既存登録には元の期限と義務を適用する。

受入ソースには重複・奇数葉・破損snapshot、共通断片の最終参照、全当選・混在・失効、算術境界、Mass不足、署名時のclockと実予約、座標の有償枯渇、TRACEの上限と再認証を含む。公開採択にはモデル毎の境界・供給手数料・包含遅延・通常交通の保護量と容量表が必要。今回の比較は静的な算定。ビルド・実行試験・実testnetの結果は後続工程で記録する。

- 通常の監視workerは選択枝の資料と、提供者から直接取得したopening／Original・Panelの保存journalを四Rootで再認証する。新契約の数値tileはオフチェーンファイルの位置索引から取得し、資料提供のたびのLLM再推論を省く。局所反証は一括で組み立て、元の搬送上限を超えれば同じ証拠から不足分を段階提出する。
- CLIの登録見積りと `getPalwCourtState` は署名時clockとClaimへの実予約量を表示する。`misaka palw court-archive save|restore|gc` はdigest付き保存、再取得、明示GCに対応する。GCには同一Claimの確定済み決済と現在枝での責任終端、照合済みバックアップが必要。回収可能性が不明な資料は保持する。
- 新規slotのCourt予約は既予約のTB1 Massを除いた余裕を利用し、後続のTB1計画もCourt予約に照合する。両時計の対応が定まらない区間はピークの重なりを保守的に計上する。包含保証の実測は未実施。

- 独立分割契約を含まない旧登録では、先行する有償要求がClaim全体のopening枠を使い切ると、不足断片がある分割反証の裁定・回収は保証できない。一括で検証できる直接反証の経路は残る。RPCにこの区別を追加した。独立分割契約を署名した登録の上限と受付条件は下記を適用する。
- 有償供給契約は新しい局所profileで全応答分の署名済み手数料原資を検査する。2件×859座標なら応答取引と参照取引の各手数料合計×1,718以上を明示承認し、2入力ごとに全turnの支払後も正の釣銭と必要Massを確保する。最低手数料は各取引の実効Mass × 採択relay率 / 1,000 の切り上げである。登録preview・再送・template・合意で同じ資金条件を用いる。公開料率は未採択。

### 通常要求から独立した有償分割反証

新規登録では通常要求と独立に局所TIR反証を複数ブロックで搬送する。登録previewと受理時に署名済みの事件数、最大本文・断片長、保持量、各軸のMass、検証量、必要な搬送・裁定期間を照合する。署名後に通常要求が満杯になっても、専用枠が空いている反証者はnoticeまでに開始しhardまで同一支払者で継続できる。専用事件数を超える任意数の反証者への包含保証はない。費用は各搬送ペアにかかり、初回断片だけでは回収を発生させない。

静的な容量比較例（公開profile未採択）。通常証拠9,939,228 Bに、2事件・各最大4,394,899 B・断片16,384 Bを仮定すると、1事件269断片、専用保存量は計9,124,850 B、証拠枠の合計は19,064,078 B（18.18 MiB）。専用枠には本文・事件ヘッダ・各断片の索引と支払記録を含む。この値はNodeの証拠領域の算例であり、共有モデル、供給者の台帳外TRACE、元本文その他のClaim保持量は別途扱う。公開profileにはモデルの許容演算、Mass、元期限内の全段階、既存義務と包含余裕を満たす設定が必要。今回ビルド・動作確認・公開適用は未実施。

現行native Courtマーカーは1ブロック1件のため、新規の分割対応slotは期間の重なる別slotがある間は登録を待つ。同一EXECバッチやhard当日でも同じ受付規則を用いる。この保守的な制限は公開時の並行度に影響する。

### 統合後の型検査・対象回帰（866f32db7 に対する修正）

`cargo check --locked --offline -p kaspad --bin kaspad -p misaka-cli --bin misaka` は終了コード0。TB1・MAD2・Courtを対象に、次のコマンドで62件成功、失敗0、無視0、対象外6,250件。公開設定の変更はない。実台帳リプレイ、4台への配備、公開Claim以降の決済はこの検査の対象外。

```sh
cargo test --offline --locked -p kaspa-consensus-core --lib -- palw_tb1::common_rebootstrap palw_tb1::common_role palw_tb1::common_keys palw_tb1::winner_capacity palw_tb1::winner_clock qf1_terminal_court palw_winner_service_vector_fold_v1 current_protocol_config_tests palw_tb1::stage_capacity palw_tb1::rebootstrap mad2 claim_court_admission split_prefix
```

### 初回 Ticket と G14 後継 policy の採択・回帰

testnet-12 新規有償登録の D=2、target=2^255、snapshot 743d8c13…576fa93 を採択。旧 PANEL 候補順を公開 close が拒否する現象を再現し、同じ3候補・重み・提供者を規定順にした後継 commitment ea8f2bbb…441fd81 を採択した。RFC-0004・0008、ADR-0008 に記録。新規登録の適格性、元 EXEC に基づく policy 選択、CLI・RPC、履歴契約の境界を接続した。公開 preset の有効化境界は未設定。

kaspad と misaka-cli の型検査は終了0。TB1・MAD2・Court の拡張対象試験は109成功・0失敗、手動資源計測3件は既定の ignore。実行フィルタは `palw_tb1:: palw_court_capacity_fold_v1:: mad2 claim_court_admission split_prefix qf1_terminal_court palw_winner_service_vector_fold_v1 current_protocol_config_tests`。公開網の Final は未実証。

### MAD2証拠窓と資本割当入力の再照合

DAA 23,389〜23,485 の既存193ヘッダーから、32 DAA と64 DAAの経過時間を算出し、採択照会用の比較を docs/devnet/palw-testnet-mad2.md に記録。公開4台を読み取り専用で照会し、全台同期、virtual DAA 23,932、同一sink 3a41189a11b0b4a3c2ae9f23f64cd9f5b24634c40ecb4c7697844a90b77595b7a46b9d2c54e5de81bcf9d2f32da46615b6660e58e628afc8f5c8b8a444b880e5 を確認した。SmolLM2の委員会登録と有償認可は全台とも未成立。testnet12-smol-assignment-funding-23792.json の指定手数料入力には2,776,218,151 sompiが残り、4台ともPALW拘束・stake・mempool消費は検出されなかった。登録者Bondは既知かつ拘束中。送信直前に再照合する。

### testnet-12 初回委員会の役務鍵と資金

MAD2証拠期間64 DAA、SmolLM2初回資本割当20,165,333,013 sompiと指定入力の手数料上限287,337 sompiを採択。別取引 MAD2BD01 の指定入力と手数料上限721,562 sompiも承認済み。4台のDAA 23,934の照合結果を専用入力原票に記録した。IBMと169.58では既存 serviceSeats JSONを確認できず、指定順で4台に各2個のML-DSA-87役務鍵を生成。CLI digestと既知の公開鍵導出ベクトルを照合し、公開部分のみ集約した。未署名manifestと用途別assignmentはMAD2手順書を参照。担保額、役務終端、所有者の同意、公開有効化は別工程。登録搬送20件・手数料予算10件の対象回帰成功。

### 初回MAD2役務の採択

4台で同一sink 0f216fb994631f79dac1a11e9c1bad34a3732f692ee61acaec6d16189c30a1536d62e41c80f365e89bb3c0bac53c997d1ed0644de90f5a148d4c5a2a27d7f9b2、virtual DAA 23,938。:0/:5/:7/:6の順で Work の上限から committed を引いた余力の最小値は45,745,484,890,319 sompi、全席のproducer floor不足は0。各席20,165,333,013 sompi、役務終端は発効＋4,096、通常の解放可能点は＋4,160を採択した。署名前の独立照合器を4席の実公開鍵・試験用境界で照合し、額・終端・証拠期間・席順の不一致を拒否した。実境界、実署名、台帳拘束は未実施。

### testnet-12 初回MAD2のモデル制御と廃止審理

新規公開profileのモデル停止・解除はBFTに限定する。停止・解除のburn取引をモデル制御に取り込まず、署名・受付とも操作ごとの鍵割当とdomainを照合する。初回4席には廃止審理開始・恒久廃止決定の両権限を付与し、開始時に固定する審理期限の上限を64 DAAとする。開始と最終決定は別々の定足数証明を要する。採択値はRFC-0017 §10とMAD2運用手順に記録した。個別Claimは元のG14・Court・期限に従う。

kaspad・misaka-cli の型検査は終了0。TB1・MAD2・Court等の対象回帰は110件成功、失敗0、手動資源計測3件はignore。公開presetの発効DAAは未設定。公開配備、実署名、資産操作、公開ClaimのFinalは未実施。

### 初回MAD2設定の配備前照合

固定serviceSeats manifestから初回ModelGovernanceProfileを出力できる。仮の境界100,000でRust型の全16項目・型、停止/解除の割当、4件の既存同意digestとの一致を確認した。旧full protocolと同時の発効、担保解放DAAのオーバーフロー、manifestの変更を拒否。初回委員会と担保同意の2取引を同時収録する際の残りMassを運用手順に記録した。境界と公開presetは未変更。

### 担保付き登録ペアのheartbeat搬送

専用heartbeatの担保付き2取引に、旧TB1計画の存在だけで候補化される経路があった。新公開MAD2 profileの発効、policy一致、役務終端前を候補作成時に要求する。登録者の取引と別枠同意の手数料入力をともにmempool・PALW拘束・stake・成熟の照合に含めた。候補の再構築前後でcoinbaseを含む実取引のcompute・transient・storage Massを既存検査が照合する。実鍵で署名した公開取引の収録は未実施。

kaspad・misaka-cliの型検査は終了0。heartbeatの対象試験7件、SmolLM2運用試験31件、TB1・MAD2・Courtの対象試験110件が成功し、手動資源計測3件はignore。

### 初回TB1共通役務の通信先準備

4ホストの後継鍵の保管ディレクトリをファイル名で照合した。IBMはBond :0、5.104は :5、169.58.232は :7、95.111は :6。各VPSの自ホストIP割当、候補TCP 26217のlistenが空であること、各指定先に既存のtestnet12-successor-custodyがないことを確認した。公開鍵と候補bindingsに結合した4設定をMac上で準備し、各自のlistenと4つの到達先（自席を除く12方向）をオフライン照合した。VPSへの設置・ポート開放・VSS実通信は未実施。共通復旧レビューの対象試験54件成功・1件skip。ROLE交代後に新しい役務鍵が選ばれた場合は当該鍵の配送先を照合する。

### SmolLM2最短jobのRust受付式での再現

登録クラスのBorshメタデータ13,938 BをローカルのSmolLM2-1.7B-Instruct PALWTIR1から抽出し、既存候補JSONのdescriptor・class ID・inventory・program・tokenizerを `DecoderSpec::open_registered` で再照合した。1 job token、固定frame 96、2申立枠で通常CLIとEXEC受付が共用する `check_registered_winner` を試験した。全資料を要求する旧契約は同じclockを拒否し、新しい局所契約は通過した。

区間1 DAA、各source上限500,000 Bという試験条件で、合計予約20,089,560 B（通常・分割証拠19,064,078 B、仕事資料25,482 B、source 2件）。直接反証搬送のピークはcompute 49,837・transient 113,668。資料取得3,436 DAA、提出572 DAA、通常証拠9,939,228 Bの各下限を1だけ下回ると受付を拒否した。再実行予算の積は17,579,362,038,244単位で、1単位不足も拒否した。これは決定的な仕事量で、1 DAAで実行可能という計測ではない。公開clockには別途、実装で賄える再実行期間、通知・包含余裕、資料保持・責任を満たす原資期限が必要。

`cargo test --offline --locked -p kaspa-consensus-core --test smollm2_court_admission` は1件成功。候補の公開設定と稼働ノードには変更なし。

SmolLM2の登録済みHEX64 descriptorを指定して、Mac上の既存workerで1 job token、frame込み97入力の最短jobをオフラインで計測した。2出力・98位置のTRACEとReadoutの再照合が成功。プロセス起動込みで生成11.157秒、再実行11.144秒（各1回）。公開VPSの負荷・包含時間を含むCourt期限は未確定。再現入力とdigestは [計測記録](docs/evidence/palw/testnet12-smollm2-framed-replay.json) に保存した。

公開4台の既存実行物をSSHで照会した。各台のrolloutにSmolLM2のPALWTIR1が存在した。調査した配置で見つかった単体の `palw-tir-generate` は5.104の旧debug版（SHA256 a07bb81a4fcbd1f2278623eac7a05e7faff797b9502248586126c49df43bd603）で、登録frame・descriptor照合・全位置TRACE・Readout再照合のCLI引数を備えていない。今回のVPS上の再実行は未計測。

公開候補の `misaka mining paid-hex64` はCLI内の `infer` を呼び出す。公開予定の最短jobを隔離検証する際は、artifact inventory照合から、98位置のtile保存、再実行journalのflush・保持までを含めて測る。別プロセスのMac計測で一致した四Root・件数・元Ticketを計測記録に追記した。これは固定のローカルattempt用の比較値で、自然当選や公開Claimの証跡には使わない。

### 有償CLIの実モデル再実行とCourt資料の読み戻し

misaka-cli単独の対象試験で、Unixの通常Court資料readerが必要とするtir-execがoptionalのためリンク前に失敗することを確認し、Unix依存にnode機能を指定した。kaspad・misaka-cliの型検査終了0。既存TB1・MAD2・Court対象回帰110件成功、資源計測3件はignore。

Macの非最適化test profileで、実SmolLM2を開き、登録済みクラス・descriptor・inventoryを照合して通常CLIのinferを1回実行した。固定attemptの四Root・件数・Ticket・出力は既存の独立workerの結果と一致。98位置のjournalと343,216,384 Bの役務用tileファイルを永続化し、先頭・末尾位置の全tileを読み戻して各rootを再構築した。inventory照合まで6.141秒、役務資料の同期・保存完了までを含む合計119.879秒。これは台帳外資料の実サイズである。公開Linux版の期限やNodeの合意予約値には転用しない。再現コマンドは `PALW_SMOL_ARTIFACT=/path/to/smollm2-1.7b-instruct.class.palwtir cargo test --locked --offline -p misaka-cli --lib shortest_registered_job_retains_authenticated_tiles -- --ignored --nocapture`。公開取引・署名は使用していない。

### 公開受賞原資の期限

有償登録CLIのquote期限照合を、MOE3市場支払時の証拠期間と報酬拘束の両方に合わせた。拘束終了DAA当日を含む契約では、資金を次のDAAまで使用できる必要がある。登録可能なOriginal受付期間内の発効を考慮し、署名前に不足を拒否する。受理後の契約・合意規則に変更はない。資金期限の算例はSmolLM2運用手順を参照。kaspad・misaka-cli型検査終了0。支払側の境界試験を含むTB1・MAD2・Court関連111件成功、手動計測3件ignore。

### 初回SmolLM2の搬送と旧Courtの同時収容

有償供給を含むv3登録本文4,327 B（固定長15 hash、ML-DSA-87所有者鍵、両policyタグ、Moe3Atoms quote）、99葉、1 slotの既存受付fixtureで `winner_service_rate` を照合した。段階ピークはcompute 91,949／transient 200,460、fixtureの再実行率で検証17,579,367,825,908単位。両軸500,000から採択済みTB1 partition全量と同時に引くと、通常取引・既存Court・coinbase等に残るのは308,051／39,540。SmolLM2の直接反証だけのMassを使うとこの余裕を過大評価する。対象回帰1件成功。

IBMの同一選択tip DAA 23,975で、既知の旧Claim 21件はreceipt_licensed 13、panel_bound 1、voided 7。全21件で進行中Court・DA sessionは各0。voided以外の14件は全てnotice期限前で、将来の要求・元の予約を保全する。既存193ブロックの非coinbase取引を同時に足す静的比較では、TB1全枠と新1件の併用で23ブロックが残余を超えた。観測96 DAAには各々少なくとも1つ残余内のブロックがあった。包含保証・旧義務の将来のピーク・公開上限の採択は未確認。[対象Claim・比較条件](docs/evidence/palw/testnet12-smol-winner-mass-23975.json)

### 新Claimと旧Courtを別ブロックで搬送する場合

当選1 slotと標準送金1件は110,947／230,772 Mass、旧Courtの34,002 B搬送1手と標準送金2件は90,199／226,596 Mass。各ブロックに必要な保護量を両形状の列ごとの最大にすると110,947／230,772。採択済みTB1容量digestを署名前レビューで照合し、全TB1 partitionを引いた後も289,053／9,228 Massが残ることを確認した。初回の外部保護量として採択を照会中。

既存193選択ブロックの両端のDAAを除き、各42 DAA窓で元取引を残し、TB1全枠を保護した。各DAAで新Claim用に1ブロックを選び、そこを旧Courtの候補から外して数えた。53窓すべてで新Claim用42枠を確保でき、旧Court用は別に30〜33ブロック。これは観測列で各旧Claimが1手を要すると仮定した収容例。将来のブロック生成、手数料、複数手の順序、実際のUTXOのstorage Mass、期限内包含を保証しない。候補や署名本文の出力・公開有効化は未実施。[形状・原票digest・窓別集計](docs/evidence/palw/testnet12-smol-winner-mass-23975.json)

### SmolLM2初回Court設定の採択案

[公開設定候補](docs/evidence/palw/testnet12-smol-court-profile-proposal.json) は登録1 token、当選1 slotを対象とする。全 `from_daa: 1` は型付き検査用の仮値。公開presetには設定していない。

- notice 3,120 DAAは公開Batchで使った初回申立幅を維持。帰責用包含猶予1に対してサービス間隔2は現行設定検査を満たす最小の整数。通常2申立×859座標の要求と応答に6,872 DAA、32モデル断片・通常2 filing・独立538断片に1,144 DAA、4裁定に8 DAAを計上した。再実行128 DAAは2事件×17回のprefix再実行を含む候補値。Macの非最適化最短job 119.879秒を34回繰り返す参考値は約68分。128 DAAは旧窓の速度で約5.7時間だが、VPSでの局所演算、配信、包含の上界は未実証。壁時計を合意判定には使わない。
- 末尾包含に32 DAAを確保し、全段階の合計11,304 DAAに再割当余裕256を足してhard 11,560。material・liabilityは14,562。最短登録期限はOriginal＋11,561。観測済み市場証拠期間3,000と最終日までの報酬拘束を含めると最短原資期限はOriginal＋14,562。これは余裕ゼロの資金下限であり、実際には最新Original受付、受賞・決済ブロック向けに原資期限を延ばす。過去64 DAAの中央値170.53分で外挿すると最短登録期限まで約21日、原資下限まで約27日。
- 1件の論理予約20,089,560 Bに対して総stock案32 MiB（残余13,464,872 B）。旧義務の予約を優先し、不足時は受付を待つ。1件の署名contextに対する3軸需要は91,949／200,460 Mass、137,344,553,588検証単位。公開前に他の保護枠と現台帳を再照合する。
- 既存の製品relay料率10,000 sompi/1,000 Massを使用。最大16 KiB断片の最低本体料金案967,200 sompi、参照の非contextual最低309,240 sompi。供給者応答ペアの非contextual Massは62,772＋30,924＝93,696。保護上限案100,000の残り6,304は入力固有storage Mass等の余裕。実費・資金入力・包含・支出許可は別途必要。
- 最短jobのRust受付式、局所／分割予約、供給者との間隔、段階別サービス需要、元期限・原資の等号と1 DAA不足を対象試験1件で照合した。公開網の有効化、署名、Linux公開候補での全体検証は未実施。

初回Court案で異議がない場合も、`qf1_court_outcome_at` は `qf1_hard_end = hard_until + 1` まで Pending を返す。初回申立期限（Original＋3,120）の通過だけではFinalを作成できない。最短のDAA下限はOriginal＋11,561で、選択枝上の期限処理による `HARD_CLOSED`、G14承認、未解決義務なし、原資とproducer資格の継続も必要。約21日は過去の速度でこの下限に達するまでの外挿であり、Final取引の包含予定ではない。根拠は `consensus/core/src/palw_state_v2/qf1_terminal_court.rs` の `fow1_public_final_cut`、`qf1_court_outcome_at`、`HARD_DUE` 処理。公開設定の採択前に静的確認した。

2026-12-04　新規契約の事後Courtを採択。従前の11,560 DAA案は正常Finalの公開設定から外す。RFC-0009とADR-0009に状態遷移、旧契約、DAA窓、経済・合意リスクを記録。実装では登録版を署名時に固定し、公共Finalの認証、MOE3受賞／精算、ExecCreditが共用する `qf1_court_outcome_at` の呼出しを用途別に点検する。受賞後の市場支払い・既決済を後発Court状態で無効化しない。公開値、実装・回帰・公開実証は未完。

事後Court実装 056626854・101aad1db。EXEC v4署名本文はFinal最終DAA、Final起点の申立幅、Miner・Panel責任額を拘束する。新規Originalの予約と期限を照合し、選択枝上の登録・責任lot・G14承認に基づくFinal、申立期限更新、受賞時の元Final照合を接続。資産exportの時計と責任拘束を分離し、既存の原資・export cap・成熟検査は維持。旧版受付は元の契約述語を使用する。v4の公開受付は閉じている。

101aad1dbでkaspad・misaka-cli型検査終了0。TB1・MAD2・Court対象回帰は113成功・手動計測3件ignore。新規試験は署名契約、Final後の受賞可否と反証後のreceipt保全、責任期間中の支払と期限短縮拒否を含む。非最適化テストで既存の設定試験が既定stackを超過したため、同一テストバイナリを32 MiBのテストスレッドstackで再実行した。全経路の正規登録からの統合試験は未実施。未決事件の拘束・回収完了と解放、不正者の新規採掘資格、公開profileの認証とCLI、新規行のreorg・IBD、正規署名・有効化は後続工程。

2026-12-04　v4計算反証の裁定時に、署名Minerおよび虚偽承認したPanelのoperator・Claim・役割・決定blockを選択枝に記録する。同じoperatorの別Bondを含む新規v4 Originalを拒否し、供給者不提出・旧契約は元の処理を維持する。snapshot検査は停止行と元の裁定・契約を双方向照合する。資料GCはv4のMiner・Panel・供給者の実lotも確認する。最終差分のkaspad・misaka-cli型検査終了0、TB1・MAD2・Court回帰114成功・計測3件ignore。未決事件に対する期限後の拘束と回収完了後の解放、実ノードのreorg/IBD、公開有効化は未実証。

2026-12-04　事後Court契約のFinal収録時にMiner・承認Panelの解放予定を初回申立最終DAAの翌DAAに設定する。期限内noticeの継続権、未解決の資料・反証、廃止審理、計算違反の未回収がある場合は拘束を維持する。元の責任期限を越えて残る役務は選択枝の保留行に移し、毎ブロック順番に1件を再確認する。型検査（kaspad・misaka-cli）終了0、TB1・MAD2・Court対象回帰115成功・3件ignore。新規回帰は残額ゼロの2件で未決拘束、別件解放、事件解消後の解放を確認した。正額の担保での期限後回収、公開profile・実Claim、reorg／IBDは実動未確認。

2026-12-04　事後Courtの正額担保を状態遷移で確認。Miner 101・Panel 99 sompiを個別Bondに予約し、未決事件により元期限20で保持した後、DAA 21で回収処理を実行した。元期限と同じDAAの申立では回収0、期限内DAA 7の申立では計200を回収し、立証者用留保98・burn 102。再処理後もBond・残額・回収receipt・累計は一回分だった。TB1・MAD2・Court対象は116成功・0失敗・計測用3件ignore。この試験は裁定から呼ばれる回収関数の境界であり、実取引による受付・署名検証・立証者出力作成・公開Finalは対象外。

2026-12-04　事後Court profileを合意設定、EXEC close検証、通常の有償登録CLI、RPC照会へ接続。設定のない網の既定値はNone。新規有償HEX64はclose時点の版・責任額・Final期限・申立幅と一致する署名本文を要求し、報酬上限、実予約可能なMiner責任額、PANEL公開開始を検査する。kaspad・misaka-cli型検査成功。TB1・MAD2・Court対象回帰117成功・計測用3件ignore。署名対象の版・金額の不一致と、発効・設定IDを検査した。公開用経済値の採択、実設定による署名済み登録、公開網でのFinalと決済は未実施。

2026-12-04 03:25 JST　4台でvirtual DAA 24,064と同一sinkを確認。IBMの選択親193ヘッダー（DAA 23,968〜24,064）の64 DAA重複窓66件は167.02／170.16／172.87分（最短・中央値・最長）。既出候補3,783 DAAの外挿は6.86／6.98／7.10日。1週間の設計値採択を照会。公開切替DAAの算定には別途ビルド許可時の4台を使用する。[選択枝とcoinbaseの実測](docs/evidence/palw/testnet12-post-final-clock-24064.json)

同じ枝の直近12件のcoinbase宣言補助金は全て0 sompi。MOE3の正額原資は適格な選択親のworker補助金からsplit・既拘束額を控除し、対応する実出力も照合する。この12件から有償Claimの実払額は算出できない。ソース上の初回サイジング例は、120秒presetの初年度総補助金上限444,562,014,000 sompiをquote上限Rに置くと、export上限250‰の現行予算式ではMiner予約が4R＝1,778,248,056,000 sompi。quote上限と実支払額は異なる。Panelに同額を仮定し全額回収可能なら、立証報酬49%が同一主体に戻る保守的ケースで、純損失は単独2.04R、共謀4.08R。最大不正利益をRと置いた例の損益境界は検出・立証・回収確率49.02%／24.51%。外部利益、検閲、DAG選択への影響を含む安全性や検出率は未実証。報酬・両者の拘束額は未採択。実運用にはmodel別予算、BMR1のminer_cap・panel_principal、Bondの予約可能額と受賞原資の再照合を要する。

2026-12-04 03:30 JST　公開4ノードの同一sink（virtual DAA 24,065、RPCの次DAA 24,066）で、SmolLM2の委員会未登録、有効YESなし、登録者の割当なし、epoch 7のモデル別配分行なしを再確認した。8 Bondの表示上の exposure ceiling − committed は45,745,434,890,319〜46,270,553,296,090 sompi。初回候補1席1,778,248,056,000 sompiを各々上回る。実際の原資・他の義務・gate room・席の適格性は収録時の検査を要する。将来の配分epochで、既出の初回割当試算どおりSmolLM2のweightが他モデル合計と同じで既予約0なら、報酬上限444,562,014,000 sompiを予約できるepoch累計原資の下限は889,124,028,000 sompi。1 sompi少ない場合は配分が1 sompi不足する。現在epochの累計額を次epochへ繰り越す前提は置いていない。[実測・条件付き算定](docs/evidence/palw/testnet12-post-final-quote-24065.json)

2026-12-04　公開前に同じ設定ファイルを鍵・RPCなしで照合する `misaka config review-paid-profile --daa DAA` を追加。通常の有償登録、実計算、署名済みstage送信で、override指定の有無を問わず、既存の同期・genesis・params ID・schedule ID照合を通す。省略した設定で別profileの署名準備に進む経路を閉じた。kaspad・misaka-cli型検査成功。公開既定profileの両ID、非有効状態、不正な設定ファイル拒否のCLI対象試験1件成功。ソース同一の既存バイナリでTB1・MAD2・Court対象回帰117成功・3件ignore。採択値入り最終設定の照合、配備、実登録は未実施。

2026-12-04　事後Court設定を通常のJSONから読み込み、testnet-12の起動時合意検査と発効前後のfork IDを検証した。従来のoverrideが既存の経済安全条件を落とす問題を修正し、native設定が同一の有償profileで元の条件を保持する。未来の事後Court・供給者・BMR1設定を発効前の接続識別値から外し、SCHEDULE宣言は設定のfingerprintに含める。試験用の小さい予約でMiner・Panel別の担保不足を拒否。kaspad・misaka-cli型検査終了0。TB1・MAD2・Court・fork ID回帰120成功、計測3件ignore。実公開値での起動、公開Claim・Final・決済、実ノードのreorg・IBDは未確認。

2026-12-04　SmolLM2最短jobで新規登録v4を再算定。旧Court候補のcompute 91,949では署名対象が4,327 Bから4,359 Bに増えた1枠を収容できない。同じ供給・分割・検証条件で必要な予約はcompute 91,981、transient 200,460、検証137,344,553,588単位。公開採択前の算定。旧候補JSONはv3の記録として保持。3,783 DAAの事後申立案は旧notice 3,120では登録拒否。登録開始からFinal最終点までをF DAAとし、旧案の裁定・保持余裕を維持する場合、notice＝F＋3,783、hard＝notice＋8,440、material・liability＝hard＋3,002。Fは後継計画のPANEL公開・G14収録に必要な幅を含む。Rust対象試験のF＝16は算式を確認するfixture値。早いFinalの申立期限は実FinalのDAAから起算。最短jobの受付・予約試験1件成功、公開網での経過時間は未実測。

2026-12-04　＋236 blue案の既存512ヘッダーでEXEC closeからG14承認・Final候補までを投影した。PANEL公開後に完全再実行時間を置き、承認とFinalを別の選択ブロックに載せる条件。Darwin実測11.144秒を仮定すると259窓で11〜13 DAA（最短29分16秒）、旧CPU試行267.188秒の感度比較では257窓で13〜14 DAA（最短31分54秒）。いずれもEXEC closeから10分以内は0件。候補F＝16 DAAはこの標本で後者の最大値に＋2 DAAの余裕がある。署名・資金・実収録・全VSS条件・完全な公開workerの処理時間は未検証。早期Finalのソース経路はあるが、10分周期はこの日程で実証できない。署名前reviewに任意の再実行時間を渡せるようにし、Python回帰54成功・環境依存1件skip。[標本・日程・除外条件](docs/evidence/palw/testnet12-post-final-panel-projection-23715.json)

2026-12-04　PANEL締切の候補を同じ512ヘッダーで再比較。署名前レビューは各窓でEXEC公開からOriginal搬送までのMiner時間も検査できる。EXECは＋220 blue・公開DAA [110,116)、PANEL closeは＋228／232／236 blue、公開DAAは順に[116,122)／[116,122)／[118,124)。前任と初回の未決事件を含む3世代容量検査は3案とも成立。MinerとPanel各267.188秒の感度ケースで、Finalまでの観測窓は0／261／257、最短は算出不能／26分42秒／31分54秒。＋232で観測したEXEC closeからFinalまでの最大は12 DAA。実測フレーム時間（Miner 11.157秒、Panel 11.144秒）でも最短は＋228で20分15秒。10分達成を目的に切替日程を詰める作業はここで区切る。＋232は比較候補、実際の署名対象と公開日程は未確定。段階別VSSの実搬送・自然当選・実収録はこの投影の対象外。[観測と容量比較](docs/evidence/palw/testnet12-smol-panel-calendar-comparison.json)

2026-12-04　固定serviceSeatsから導く実際のMAD2割当・初回Ticket snapshot・v4最短SmolLM2の容量候補を同一JSONに入れ、通常CLIの設定読み込みと合意起動検査を確認。試験境界100,000の直前は3機能が未発効、境界では最大quoteのFinal期限100,016と申立幅3,783。CLIにactiveWinnerTarget・activeWinnerServiceCapacity・activeModelGovernanceを表示し、旧targetと新規登録targetを区別した。公開値や実台帳の受付を示すものではない。CLI対象試験1成功、kaspad・misaka-cli型検査終了0。BFT役務支払計画の権限付与は照会中。委員会の登録・廃止権限と個別に確認する。

2026-12-04 04:07 JST　対象4サービスのsystemd MainPIDから実行ファイルを読み、全台でBMR1配備digestに一致した。各専用wRPCで同じsink（DAA 24,079）、同じヘッダーのUTXO commitment・accepted ID Merkle rootを確認。Host113には別appdirの旧nodeとpinnerも稼働している。次の4台更新対象は同ホストの seat7 / JSON 26354。席別unitとappdirは[更新前の実測](docs/evidence/palw/testnet12-preupgrade-units-24079.json)に記録した。前回の backup_stopped.sh は before.json の旧DBを参照し、既存の rollback/cold-complete があれば実行を終了する。次回は旧rollbackを上書きせず、承認された停止時に現在の active/ と席固有journal・実効unitから新しい復元世代を採る。今回確認したのは前回の記録の存在まで。現DBのコピー・復元・停止は未実施。この観測DAAは発効境界の算定には用いない。

2026-12-04　初回有償Claimと継続運用の担保需要を分けて算定した。[DAA 24,065の8 Bond](docs/evidence/palw/testnet12-post-final-quote-24065.json)で表示された各Bondの（exposure ceiling − committed）を、1役あたりの候補責任額1,778,248,056,000 sompiで整数除算すると、outpoint :0〜:7の順で26、25、25、25、25、25、25、25役分。表示余力をすべて利用でき、各ClaimにMiner・Panelの2役分のみが必要という静的試算では同時100 Claim相当。実際の受付には選出席・各役の資格、当該枝のWork gateと責任lotの検査を要する。7日間拘束したまま10分ごとに新規Finalを1件継続する場合は1,008 Claim・2,016役分を同時に支える必要がある。期間内の資本増減、期限後の未決事件、実DAA速度はこの比較に含めない。初回1件を試すために継続時の担保総額を事前調達する条件は追加しない。

2026-12-04　4台のHotfix復元対象を各unitのMainPIDから照合。全台で現用appdir配下の meta、consensus-001、utxoindex のDBロックを確認した。systemdの実効DropInPathsには /run/ 上の設定がIBMで6件、Host95で1件、Host5で3件ある（Host113のseat7は0件）。停止前に各unitのFragmentPathとDropInPathsの実ファイル・元パスを控え、/etc/のみを復元元としない。IBM・Host5・Host113の /run/misaka-palw はtmpfs上のホスト共有メモリ予約台帳。署名journalは席別に保全し、過去のホスト共有予約を稼働中の別プロセスへ上書きしない。3台の資料provider指定は同じHost113のHTTP endpointで、8088のlistenerはseat7とは別のpalw-evidenceプロセス。seat7更新中も既存資料を供給するこのプロセスを更新対象に含めない。今回は起動引数・DBロック・unit・listenerの読取りまで。応答資料の完全性や新設Courtの供給能力は別途実証する。

2026-12-04　初回testnet-12検証用に事後申立3,783 DAA、quote上限444,562,014,000 sompi、Miner・承認Panel責任各1,778,248,056,000 sompiを採択。MAD2初回委員のBFT役務計画認証権限を有効にする設定を用意した。支払周期64 DAA、役務任期4,096 DAA、3/4署名、既存5%と登録席の受取先を使用。固定公開manifestと発効境界から同一の設定を組み立てる手順は docs/devnet/palw-testnet-mad2.md。仮境界100,000でCLIの発効前後の設定照合1件、境界移動を含む設定生成1件、Smol準備用Python試験31件が成功。kaspad・misaka-cliのlocked/offline型検査終了0、TB1・MAD2・Court等のRust対象回帰は重複なし139件成功・失敗0、手動計測3件ignore。実発効DAAはビルド許可時に4台から算定する。公開release・署名・配備・支出・実Finalは未実施。

### 2026-12-04 Mac Studio 隔離 Devnet（開始時点）

単一の作業ツリー `mac-devnet-2b67d21d6` を detached HEAD `2b67d21d62e08d232139eed1afa4c9e1469e9e29` に固定。Cargo.lock SHA256 `f15ae74bdcd56a6520679f3b94476b66c5951375baa769286c7d435aa0b8e92d`、指定 Rust 1.93.0。隣接する `mac-devnet-state-2b67d21d6` に専用saltと4席別のdb、keys、journalディレクトリを作成。初期観測の空きは16,803,152 KiB、モデル照合後は15,800,408 KiB。12 GiBを保つためにこの時点で追加使用できるのは約3.1 GiB。既存targetは `/private/tmp/palw-g14-admission-sdk-target` で別作業のCargo利用を観測。

SmolLM2-1.7B-Instructの既存packageを読み取りで照合した。manifest 129,035 B、SHA256 `6c312bc26bc3a669071853053a8ef36620845490cf1ae86f65496628ac6dc6f2`。segment 1,869,559,364 B、SHA256 `abc008b8fad3e2cad8f66be89fa81c81257dfa5034faff8f334674abb9211af6`。パスを含む両ファイルの照合結果は状態ディレクトリの `shared-model.json` に保存。モデルの台帳登録・実行は未実施。

`shasum -a 256` と `file` によりLinux候補kaspad（x86-64 ELF）のSHA256は `145099f419dcf57e74d34d84bc2fb0c23a0a0e4899b79007f63b1def8572d05a`。既存Mac診断用misaka-rfc12-private-nodeは `608d92875fd034691c56eaa0fb4e8c824b110dff729abfe12459a6facf3128bf`。同一候補版であることは未確認。後者を `--testnet --netsuffix=12 --private-probe-profile=native-v1 --private-probe-salt=<ローカルsalt> --print-private-probe-profile` で起動すると終了1。provider courtの発効までにprobabilistic constraintsが必要という起動時エラーを返した。これは旧ローカル実行ファイルでの観測。

候補ソースでも別に制約を確認。`Params::validate_palw_current_protocol_v1` は共通TB1とTicket付きPanelの発効に公開testnet-12 genesisまたはgenesisで認証されたmainnet paid profileを必要とする。`palw_t12_initial_recovery_cut`、MAD2の `public_model_profile_at`、fixtureの `read_state` も公開用に束縛される。既存fast paid profileは旧Qwen3用で、close後のpruning待機を含む。隔離SmolLM2の受理条件を実証するには専用genesisに前任plan・役務・発効条件を結び付け、ノード、署名者、読取ツールで同じ条件を導く実装が必要。4ノード未起動。Claim ID、Final、受賞block、決済ID、POSITION、事後Court、復元実測は未取得。

同じSmolLM2 packageのPALWART3索引からmagic、版3、header長、末尾64バイトを読み、作成時のpack.logと照合した。container rootは `2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be`。実測した索引SHA256と単一segmentの名前・長さ・SHA256もpack.logに一致。重みinventory rootは作成記録上 `d1d5fad69a2b91fab49cbd95539a5a5e93134fc277e70dd6eefb7c7a6b67c685d0f9a51ec36cdaa19f39f8c455a268d69a7e6c060197490b1150b3fd8ad3ca81`。今回の照合範囲はファイルの同一性まで。

Devnet専用差分が承認されたため、既存の4席別鍵ディレクトリにローカルのML-DSA-87 seedを作成し、公開部分を devnet-1 の初期manifestにまとめた。`python3 scripts/drills/mac_paid_devnet_genesis.py ../mac-devnet-state-2b67d21d6`。対象ファイル `paid-genesis-v1.borsh` は85,812 bytes、SHA256 `3cda7d027af179aea1d05e26a9a94ce1b1e087810f375522197d6d20508a31e6`。初期案の `genesis.manifest` は診断作業中に生成した別ファイル。実行に使うのはMAD2の鍵を含む前者。manifestに前任4席、8組のBond owner/operator、資金用公開鍵、MAD2投票・停止・解除各4席を収録。候補のprofile.jsonのSHA256も固定。full DAA 64、初回復旧DAA 128は隔離実装の初期設定で、実際の発効と4台の合意は未確認。

Mac候補 `0af744b3ddcb00a54583c97ec943ee2f7ff2ec7a` でprivate nodeのoffline locked check・buildが終了0。MacバイナリSHA256 `440d4097f59ceed9e4d62c3923e5f0c71f87f885a198043f13419c34aee6ba3e`。状態ディレクトリの `inspect_candidate.py <binary>` でMainnet・公開testnet-12・異なるmanifest digestを各終了1で拒否。正しいdevnet-1も初回検査では終了1。短窓Devnetのclaim_retirement_daaがepoch_length以下のため、確定Claimを集計前に失う組合せを起動検査が検出した。4ノードの台帳試験開始前の結果。

`a92cf868bf89ead61d13383f66a93bbcd96d636d` でDevnetの保存期間とBond下限をRCと同じ選択にし、軽量な検証CLIを追加。`cargo build --offline --locked -j 3 -p kaspa-consensus-core --features private-integration-config --example verify-paid-devnet` 終了0。正しいmanifestでのCLI検証は終了1。先の保存期間検査を通過し、次はkernel-routeの発効記録照合で停止した。`palw_probabilistic_constraints_v1` の既存記録は公開testnet-12のgenesisとDAA 18,400に束縛されている。コマンド・終了コード・拒否本文は状態ディレクトリの `verify-a92cf868b.json`。Devnetに同じ発効記録を流用した実績はない。

実装候補 `4cc1e28544bdfabc6f636826c969794450aaf1d2`。private node、読取CLI、前任署名者のmanifest digest・genesis検査を共通化。後継者の通信先は隔離用の共通役務設定でloopbackに限定。選択台帳の初回復旧と所有者認証済みの役務鍵からローカルroundのdomainを再構成する。Macで `cargo check --offline --locked -j 3 -p kaspad --features private-integration-clock --bin misaka-rfc12-private-node --example tb1-ready-fixture` は終了0。OpenSSL 3を使った `test_tb1_common_recovery_request.py` 既存回帰55件は全件成功。公開網上の署名や送信は行っていない。

起動を拒否したkernel-route発効記録は、genesis・DAAの組と証跡を照合する。既存の公開記録には公開testnet-12限定の免除と推定値も含む。実装者から独立したレビューが要件に含まれる（`consensus/core/src/palw_kernel_route_arming_v1.rs`）。この隔離genesisに対する記録は未確認。さらにfull DAA 64には、ModelOne・retention・G14の先行発効とbundleのmirrorの一致が必要で、現状の組み立ては公開網用の先行DAAを引き継いでいる。今回の起動拒否より先の検査については静的確認。4台のノード、実台帳復旧、Claim・Final・受賞block・決済・POSITIONはいずれも未実証。

### 2026-12-04　隔離Devnetの前任・後継鍵と発効順

基準 `2b67d21d6`、実装候補 `e97e26e3824e8ab10fbb50c72edc38c6a55f40f3`。同じmanifestをネイティブローダーで照合したgenesisは `d586019eafa1e10ab374939c63c449df90c95bbb448fe9613de7e20ff9e1d1e29faf8ac9cbb5bd2e00ed90e1c53d84cb6c17f9471180902dec3fe7cee604e722`。前任planは10,520 bytes。再生成時のmanifest SHA256は既存値と一致し、前任plan IDはnative値に一致した。

同じ4席のjournalに共通役務の通常鍵作成・読取関数で後継者鍵を作成した。署名と4用途計20公開鍵の重複なし、同一journalの再読込一致。ループバックの相互接続先を4席に設定。状態ディレクトリの `prepare_seats.py`、`seat_bindings.py`、`check_seat_bindings.rs` が各工程。初回の後継候補には各席の先頭Bond（出力0～3）を用い、operator順に並べた。4件ともnativeのowner/operator素材、operator ID、outpoint、各93,906,321,001,040 sompiのgenesis出力、後継鍵commitmentを照合。4件の未署名候補表SHA256は `8cf1ee7e9493b3bf4fa6e41d1b5d37584f1ec06bdfd146750903d259acecfd5a`。選択台帳上の適格性・拘束・復旧署名は未実証。成果物 `devnet-prestart-report.json`。

`1fc07a7a8` で歴史的な発効リストの共通setterを使用し、隔離genesisのfull DAA 64に先立って順番に発効するよう修正。DAA 60 G14、61 ModelOne、62 retention、63共通受付。既存Macライブラリの個別検査による順序照合ではModelOne・retention・admission・fullの4件が成功。全体検査は発効記録を要求する。通常の記録照合関数の結果は公開genesis×18,400のみ受理、公開genesis×60、隔離genesis×18,400、隔離genesis×60は各 `NoRecord`（`check-kernel-record.log`）。既存ドリルには記録検査等を省略する別のgenesis markerがあるため本候補では使用していない。

共通復旧のPython CLIにも `--paid-devnet VERIFIER MANIFEST SHA256 RELEASE_PROFILE` を接続。公開経路の既定値を維持し、隔離側は鍵commitmentと復旧bodyに固有のnetwork/genesis/predecessorを反映する。候補表出力には4ノード同一checkpointの観測が必要。既存回帰55件および復旧レビュー3件が成功。実Devnet manifestを既存検証バイナリへ渡した復旧準備CLIは発効記録不足で終了2。中間候補a866eab6aの検証CLIはcrate内限定APIを参照してcheck終了101。認証済みmanifestの公開getterへ改修し、e97e26e38の `cargo check --offline --locked -j 3 -p kaspa-consensus-core --features private-integration-config --example verify-paid-devnet` は終了0。現候補のノード実行バイナリは未作成。4台のDBは空のまま。公開testnet-12上の操作は実施していない。

### 2026-12-04　隔離devnet-1の試験開始条件

基準は `2b67d21d62e08d232139eed1afa4c9e1469e9e29`。Mac候補 `6e1a3cdc3f49aca7f9221c78fce30ceee4dd2751` のprivate nodeを既存targetにlocked・offlineでビルドした。SHA-256は `f8a747d59e4b95f74e292d65fcad4e910830f73d343951f4a0672fb9215b61a1`。Nodeの `--print-paid-devnet-genesis` と独立した検証CLIの両方が、同一のgenesis・params・scheduleを返した。manifest SHA-256は `3cda7d027af179aea1d05e26a9a94ce1b1e087810f375522197d6d20508a31e6`、paramsは `fa89ff55512314e42ea0c86f0c86c456b7323f22c114f48f860b3890fefe7fbc`、scheduleは `13f2bc8043d8afb9a7043c9f0e2529f9f07c8d5471764012b2a0a071031119ac`。前任4席、初期Bond 8件、G14発効DAA 60、full DAA 64、復旧DAA 128。Nodeで同じmanifestをtestnet-12・Mainnetに渡した検査とdevnet-1でpinを変えた検査は各終了1、正しいdevnet-1は終了0。公開網との通信は行っていない。

1台目の起動はロガーの二重初期化で終了101。private node入口の重複1行を削除した候補は `2eba09fcfccdaedee05a4d62c44f34d9e1f0de56`。共通復旧リクエストの回帰試験55件が成功。独立レビューは未実施。Linux公開配布候補の検証は対象外。

修正後のMacバイナリSHA-256は `10311c00dcc46897c3351d2618f90867a0821f19a32d3c449acf335bba5317c1`。同じ4件のprofile受理／拒否が再現した。起動コマンドは `PYTHONPATH=scripts/drills python3 ../mac-devnet-state-2b67d21d6/start_four.py /private/tmp/palw-g14-admission-sdk-target/debug/misaka-rfc12-private-node`。各ノードのRPCでgenesis、params、scheduleを照合した後、loopbackで接続した。2026-12-04 13:02 JSTにnode 1がheartbeat `d96332d3d5f04e469d9baf6296209c0d378841cc3266343d5bcb28bf854f16fa32d9e249d2f8732bb090535143788e8bdf32479f7d44ca4acb4e57454c5850bc` をsubmitし、node 2〜4もrelayで同じブロックを受理した。ログ4本と `../mac-devnet-state-2b67d21d6/four-node-heartbeat.json` に受理時刻を保存した。

12 GiBを保護する容量監視が12.25 GiBで4プロセスを停止した。停止後の実空きは 13,147,312,128 bytes。ビルドのリンクと旧バイナリ保存が重なった時点には12,565,316 KiBを観測し、12 GiBを17,596 KiB下回った。DB、鍵、journal、モデルは保存した。最初のheartbeatは次のブロックがclockを進めるためのもの。TB1の3署名再始動、MAD2、実有償Claim、G14、Final、PALW受賞ブロック、決済、POSITIONは未実証。4台の選択状態root・UTXO commitmentを同一checkpointのRPCで実測する作業も未完了。

容量停止後、同じmanifest SHA-256を照合し、格納済みの前任plan（10,520 bytes）を取り出して、4台のjournalにある既存signing.seedからOpenSSLで導出したML-DSA-87公開鍵と席順に比較した。4/4が一致。署名・journal更新は行っていない。復旧署名者の通常経路は `confirm_common` で稼働中の選択台帳を照合してから署名するため、停止中の鍵照合は初回復旧認証の証跡に含めない。

### 2026-12-04　候補2eba09fcfの4台再起動・初期復旧準備

指定された別作業のCargo target 4件を削除し、42,364,829,696 bytesを回収。同じMacバイナリ・genesis・DB・鍵・journalの4台を再起動した。初回heartbeatを全台で再読し、同じ選択ブロック・親・PALW state root・UTXO commitment・params・scheduleを確認。さらに再起動後の新しい選択ブロック `f3f7b0071ba0f1a71fe6dd38b9a9dc46c13a6b655d229f7a799752d18754a60dbaa4f62a2f6378ecf8dba6c4ef0ea2d5b1912c7d04c9cec83ae81de1e13a6cc2`（DAA 1、blue 4）で同項目と4つの異なるpeer IDをRPC検証した。状態ディレクトリの restart-heartbeat-selected.json、live-recovery-fleet-boundary.json。4ノードの接続数は中心3、他は各1。genesisのBond担保0–7と別に、各owner宛の手数料出力41–48（各10,000,000,000 sompi）を4台のUTXO indexで照合した。four-node-fee-floats.json に保存した。

復旧カレンダーの未署名ドラフトは、最初の同時VSS案ではcompute容量100,000に対して140,889を要した。固定容量表を保ちPANEL・EXEC・ROLEのVSS期間をずらした案で、共通CLIによる初代・後継・ローリング世代の予約検査を通過。通過案の採用・署名・支出は未実施。DAA 128前のネイティブpreviewは通常の発効検査で拒否された。実際のblue/DAA、未決責任、発効後の状態・資金・アンカーを照合してから署名する。独立レビュー未実施。

### 2026-12-04　隔離Devnet運用CLIの接続検証

候補 3b64eecb761be3a6b76a3382ecc50378d85bb5bd のMac用 misaka を単一targetでビルドした。SHA-256 は 36156fde1930b55809159b37aec638de19188776516e2348a2702d6febc051df。DAA 7で同じ選択ブロックを返す4台のうち1台に対し、PYTHONPATH=scripts/drills python3 ../mac-devnet-state-2b67d21d6/check_committee_cli.py で5ケースを検査した。公開2網と非loopbackはRPC接続前に拒否し、誤ったpinはmanifest読込で拒否。正しいpinで実ノードの選択状態を照合し、発効前のMAD2担保同意レビューは funded MAD2 profile is inactive で終了した。committee-cli-profile-results.json に選択ブロック・CLI digest・全終了コードと出力を記録。担保同意、委員登録、投票は未成立。独立レビュー未実施。

### 2026-12-04　隔離モデルの初期登録条件

候補 513964d79 のMac Node（SHA-256 `23c118875366052c27a0f1ae50806ce85abd8c577edc24f7e41d04c9e475d69e`）とCLI（`52d62703a72a52a6ed19cc5a70bc7337631b24769b387b058f34d85da55cc895`）を一括ビルドした。従来の隔離manifestのgenesis・params・schedule・容量IDを再照合し、運用CLIでは公開網選択を拒否、隔離G14照会では存在しないブロックを拒否した。operator-build-checks-513964d79.json。既存4ノードのDAA 10でBond 0がactive、担保93,906,321,001,040 sompi、拘束ゼロ、別の手数料出力41が10,000,000,000 sompiであることを照合。registrant-bond-and-fee-four-node.json。

現行3クラスには実行対象SmolLM2-1.7Bがない。発効後の登録に必要なBFT新規クラス審査はReadoutBindingのcontext 8192を要求し、実物のlayoutは512。既登録HEX64審査では元クラスと同じinventory・container bindingを要求する。発効前に登録する手順を採らず、未送信の登録準備を取り止めた。既存隔離genesisの台帳・鍵・journalを保持している。

RFC-0007 §2に沿って、保存済みのprogram、layout、inventory、tokenizerから同じclass IDを再構成した。Devnet用v2 manifest案に14,002 bytesのモデル情報を含めた。SHA-256 `ef5fe170b34d19c33580e4e46130685faeecc8ea85661c32bd680cea7c4b2707`、初期機能DAA 16、復旧DAA 40。既存v1 manifestも元のdigestを再現。v2のモデルはgenesis登録候補で、HEX64の委員決定・実行・受賞は未実施。独立レビュー未実施。

### 2026-12-04　SmolLM2を含む隔離genesisのネイティブ検査

基準は 2b67d21d6。候補 e55346b69 は通常のgenesis検査で IR class が拒否された。候補 3a475475891a7defa8ccc789343c473f54d4f1ef は隔離manifestに結合された1件のモデル情報を照合した。Mac用Node・CLI・検証用exampleの同時ビルドは9分46秒、終了コード0。NodeのSHA-256は `38f88c5b6b81715d183822384b9d36787a17854f0f97c9fadf9a7de1210bd8d9`、CLIは `b24345b21ea3e1dfbb347b2d225a08156e543a2d98ee7b9294c44258db523fe2`。両方で埋め込みfull commitを照合した。検証用exampleは `8d3ab760c5b0e5c961b02ee6f60dbeaaf37795f7ffd65e658d3ad6126cb06807`。example自身にfull commit文字列は見つからず、同じビルドログと実ファイルdigestで識別する。

`probe_model_genesis.py 3a4754758` でv1とv2を受理し、取り違えたpin、mainnet、testnet-12を拒否した。`check_model_opening_tamper.py` でtokenizer改変、モデル欠落、v1への追記、サイズ超過を拒否した。v2 genesisは `82ee0ee52a281e96133d39a8bccb201d190bc9d0b5166575fe865c0213298f142146d54d132f3ae1ae27b8b2ff54e1df00762cba0ef6a2b02bedf062db141ad2`。旧4台の共通選択ブロックはDAA 19、blue 39、`b54f608a2c8fd524623495149e46d987b2fb78fa0b36094138ef69e7dc3f7cda96c481d41d304b7e1a3c8b39d308f0be3d6895f230973a9ef7a59f4f3fbd4f16`。切替前の親状態・UTXO commitmentは last-v1-checkpoint.json に保存した。旧台帳を保持して同じ4ポートをv2に切り替えた。Linux配布候補の検証、独立レビュー、有償ClaimのFinal・決済は未実施。

同じMac用Nodeを使う4台が新しいgenesis・params・scheduleで同期した。初回heartbeatの選択ブロックは `7b97789f8d744398c0978c574c4ed1c9f017c2f5fec8312a236c709cbde3c44665c9ccd6fd966e8f111ce49eca0bb0aeab5e16a073086fcf164cd557d783f888`、DAA 0、blue 1。異なる4 peer IDのPALW・UTXO commitmentが一致した。4台のクラス台帳にSmolLM2を含む4件、UTXO索引に専用treasuryと8件の手数料出力を確認した。証跡は live-recovery-fleet-boundary.json、four-node-model-registry-v2.json、four-node-fee-floats.json。SmolLM2の初回container bindingは専用出力41で411,850 sompi、compute mass 32,948の見積り。genesis-smol-binding-quote.json のdry runは台帳受付前。unsigned-seat-bindings.json は4席の鍵とBondの未署名照合。TB1カレンダーの初代・ローリング世代のROLE handover余裕は158 blue、最小14 blue。これは署名・復旧取引前の容量審査である。

### 2026-12-04　隔離TB1の資金準備と運用CLI

候補 3a4754758 の4台で、各custodyの既存鍵から導出した公開鍵と前任planの4席を照合した。v2-predecessor-custody-check.json。署名はまだ行っていない。CLIによる復旧取引の費用見積りは3署名で554,025 sompi、鍵登録は1席652,062 sompi。通常Court 1件と送金2件のMassを別途確保した。前任署名・担保登録・通常世代交代の受付証跡は未取得。

手数料UTXO 46、47、48をそれぞれ同じ所有者への16出力に分割した。各取引は同一候補の ValidatorKey::build_funded_split_tx を使い、Devnet manifest・genesis・元UTXO・所有者を照合。最初の250,000 sompi提示は手数料不足で拒否され、全台で未使用を再確認した。実際の最低額301,560 sompiで3件を送信し、DAA 4 / blue 10で全4台の索引に48出力、合計29,999,095,320 sompiを確認した。3件のtxid・全出力・選択rootは four-node-worker-fee-outputs.json に収録。手順は publish_worker_fee_splits.py と observe_worker_fee_splits.py。モデルbinding、委員登録、TB1復旧の予定入力とは重複しない。

資本割当とMOE3 POSITION売買の既存CLIはDevnet用プロファイル引数の対象外だった。専用CLIでこれらの操作を許可し、genesisモデルの初回割当ではmanifestが指定したモデルと最初の採掘Bondを照合する変更を追加した。資本割当を資金化する際のMAD2正式YES、descriptor、MOE3市場、所有署名、金額、UTXO検査は維持。公開網の指定は従来どおりDevnet用プロファイル読込前に拒否する。この時点の署名・割当・売買は未実施。

CLI専用候補 1649f88fedec199afecafd5f205929ad44533e91 は8分52秒でビルド終了、SHA-256 `10441a1ad7021407298327386f0fb28c90d50913a6b20cb04f374c48507eceef`、埋め込みfull commitを確認した。Nodeは同じ 3a4754758 のまま。check_capital_cli.py の9ケースで、Devnetでは資本割当の金額0と期限切れのPOSITION売買を通常条件で拒否し、mainnetとtestnet-12では3操作ともDevnetプロファイルの指定を拒否した。capital-cli-1649f88fe.json。保存した4本のMAD2公開鍵と各席のballot鍵を照合し、TB1と別の署名journalを準備した。独立レビュー未実施。

4台のネイティブSDKが同じ選択headerに対してRPC carriage全ページを取得・復元し、親状態のcommitmentを検証した。read_model_duty.py --prior の実測は親DAA 8、TB1復旧前の結合済み席0。対象のSmolLM2 binding fenceは、4台のgetPalwFenceScheduleで `palw_tir_container_identity_v1` がDAA 12に設定されていることを確認した。four-node-container-fence.json。

SmolLM2のgenesis container bindingを通常の有償取引で送信し、選択DAA 13、blue score 27で4台すべての登録DAAとcontainer rootが一致した。手数料411,850 sompi、txid `ab004c05c4eb3b51e272556241a0f0096a3fccddd3407e81b926fc87bf1fbd9e74fd98a1c89d63c8c55232f673d321b49b1b7459f0b646b77467c3b1d77f524e`。four-node-genesis-container-binding.json に選択block、PALW・UTXO commitment、4台の照合結果を記録。これは隔離候補の初期bindingの実測であり、MAD2採択と有償ClaimのFinalは別途検証する。

SmolLM2 bindingの実際の釣銭から第1署名者用に16個のUTXOを生成した。選択DAA 13・blue 28で4台の各16出力と総額9,999,286,590 sompiが一致した（four-node-first-worker-fee-outputs.json）。4署名者合計64出力のうち60個をReady・freeze・release等の手数料用に指定し、各署名者に独立したSCHEDULE通信鍵のpeer設定を適用。同じ4 DBで再起動し、同じblock・PALW commitment・UTXO commitment・genesis・params・scheduleを再取得した（worker-reload-before.json、worker-reload-after.json）。4台のSDKによる親状態の復元も一致、DAA 13で後継の登録済み席数0。専用台帳以外への送信は行っていない。

実行予定の入力をUTF-8の `Hello`（改行なし）とし、保存済みSmolLM2 tokenizerとgenesisの登録commitmentを照合した。ネイティブの登録済みdecoderでtoken ID 19556、frame 96 token、最大生成2 token、必要なtrace容量99葉。採択済みのCourt条件で当選時の予約量20,089,560 bytes、直接反証のcompute mass 49,837・transient mass 113,668を計算。手順は inspect_paid_job.rs、実測は paid-smol-job-01-geometry.json。モデルの正式YES・EXEC乱数・当選・Claimはこの準備測定の対象外。

4台のcapital-assignment照会で元Bond :0はactive、未割当。SmolLM2のselectedEpochAllocationは空。実行中のmanifestから組み立てた配分policyは起点DAA 12、epoch 720 DAA、seasoning 1 epoch。epoch 0で初回割当を収録すると通常の昇格条件 `submitted_epoch + 1 + seasoning_epochs` により発効下限はDAA 1,452。初回TB1役務の終端DAA 395を越える。これは初回割当の発効下限の計算であり、資本割当・最初の予算確保・実受賞の実測値は引き続き各世代の選択台帳で照合する。証跡 paid-job-allocation-profile.json と pre-recovery-capital-clock-*.json。

選択DAA 16、blue 34の4台で共通admissionとQF1 fenceの発効を確認した。tb1-committeeのinitialRecoveryはinactive、currentProtocolActiveはfalse、G14設定は1席。QF1機能の発効とSmolLM2有償枠の正式な認可を区別する。four-node-qf1-fence-before-recovery.json。capture_common_preparation.py --before は同じ候補のネイティブSDKで4台の親台帳を開き、初回復旧前のcohort authority、successor、EXEC/PANEL共同Readyの3件がすべて空であることを確認した。

### 2026-12-04　隔離devnet-1の可変速時計

基準は `2b67d21d6`、Mac用候補ノードのソースは `765b0b4a0493c6429dacb2a5c1915e6fa890dba4`、実行ファイルの SHA256 は `40307df225c29b4368eecf608e5fa53ec023c68b2314bd1fd474d99d107530c6`。直前のノードは `3a4754758`、有償CLIは `1649f88fe`。時計の追加差分は `git show 765b0b4a0` で確認できる。既存のプロセス内試験時計を、専用バイナリの manifest 認証済み paid Devnet 起動経路から利用する。起点からの累積時刻は実時間の100倍以内で、1命令の上限は既存のheartbeat間隔120秒。通常のheader timestamp・PoW・DAA・各合意期限を用いる。生成許可は親ブロックとvirtual DAAを固定する。公開設定の追加変更は0件。このバイナリによるgenesis照合で mainnet、testnet-12、誤ったmanifest digestの3件を拒否した。

保存した同一4台の通常速度の観測区間は14:48:46からの1,624.139秒。21本の選択heartbeatの最初と最後の差は20ブロック・10 DAA（14→24）、1ブロック平均81.21秒、1 DAA平均162.41秒。証跡は作業領域の `mac-devnet-state-2b67d21d6/variable-clock/{before,baseline,artifact}.json`。独立レビューは未実施。Linux配布候補の試験結果には算入しない。

4台の既存DBを引き継ぎ、選択DAA 24・blue 49から、32本の正規heartbeatを経てDAA 40・blue 81の同一ブロック `d54e45ef0ed57eabf1484933d19a45071a7e8f7db2686af2f49d04f2eebdaa74ffedd17e51fac92b469781b47eb4ad035ca195d573d0258d4039f59c1bf7b2fe` に到達。実時間40.891秒、0.783 block/s、0.391 DAA/s。通常区間比は双方63.55倍。PoWには既存の並列探索・Metal探索を使用し、devnet-1のnetwork IDで計算したnonceをCPUとノードで検証した。各ノードで選択ヘッダー・UTXO commitment・復元したPALW状態を照合した。証跡は `variable-clock/rates-to-40.json` と `variable-clock/checkpoint-81.json`。

初回復旧tx `576b4058603ed0c91f9272bf7192f1503da269928579a3153d7e7fef12bd0021a7dc760ffefaeb724286fbb02788fdcbcb99bec5802fe0c359b534f92b7dd880` は旧genesisの選択DAA 40、blue 82で4台一致。前任席0・1・2の署名、後継4席の鍵結合、DAA 44で委員登録、DAA 46でSmolLM2の正式YESとminingAuthorizedを確認。資本割当の取引と2つの資料供給者手数料UTXOも4台一致。旧台帳の確認位置は `mac-devnet-state-2b67d21d6/preserved-before-final-calendar.json`。初回スケジュールではEXEC closeがDAA 252より前、Final有効幅が3799−3783＝16 DAA、PANEL公開がDAA 295。最大でもFinal期限267で、後継も同じDAA差を保つ。署名前の検査がこの食い違いを見逃していた。非公開プロファイルの日程検査に初回・後継それぞれの必要条件を加え、旧日程の拒否、境界等号とその1 DAA超過、既存の55テストを確認した。

ユーザー承認に従い旧4台を停止してDB・journalを保存し、同じ4台・同じポートを新しい隔離genesisに切り替えた。新genesis `728920a9d64794335eb99552ac6d363efe2260965dc03627b8990e661f6ed9d674f614dc6e1a8c1dd7b62ccdf2e1dc5b5353ed770bbb886c898dda325e056ef2`、manifest `aea8329aff8d675d3355591665f87ec54da3d4c432b958d5181531759e1bb15a`。前任の初回署名journalは世代1を端末単位で固定するため、新genesis専用の前任鍵を生成した。8 Bondの所有者・運営者、後継の用途別鍵、委員鍵、資金鍵は再利用した。候補日程はEXEC close blue 492、公開DAA 248、PANEL close blue 504、公開DAA 254。後継のオフセットは680 blue・340 DAA。実測のFinal証跡は未取得。

新genesisでの実測。SmolLM2のコンテナ結合とworker用の64手数料UTXOを4台で照合し、このうち60入力をworker設定に割り当てた。連続したblue 49〜81（DAA 24〜40）は36.432秒、0.878 block/s、0.439 DAA/s。旧genesis通常区間比71.33倍。新genesis前任の席0・1・2による初回復旧取引 0fc3fb0a776883ab5b90179380fc1ba824a2967805ed50e2d7bfa83ed41f5fcd6e27e5fcb5bc63a6e1d38ece4ebcf11a2b802ba8a8a8f37b45cbfcea9f29a090 をblue 82、DAA 40の選択ブロックで4台とも確認。証跡は mac-devnet-final-calendar/variable-clock/rates-to-40.json と four-node-funded-recovery.json。操作者の日程検査の回帰56件成功。

新genesisで委員会のBond同意・登録をDAA 42、3席の正式YESとSmolLM2の有償FOW1認可・MOE3市場をDAA 44で4台照合した。DAA 46で元Bond :0の20,165,333,013 sompiの割当申請を確認し、資料供給者の独立した2入力も照合した。選択blue 99で4台の親台帳を再構成し、初回復旧の後継4席と用途別鍵・登録Bondの結合を確認した。証跡は同作業領域の four-node-mad2-enrollment.json、four-node-model-yes.json、four-node-capital-assigned.json、four-node-supplier-response-inputs.json、four-node-initial-operational-keys.json。

後継4台でEXECとPANELについて、各席の暗号化VSS記録16件（各用途64件）の存在を用途別ラウンドIDと照合。PANELのReadyは4 dealer × 4 holderの16署名を実ブロックの有償carrierで確認した。4台一致のReady取引の未使用change 16件を抽出。原本は variable-clock/PANEL-ready-inclusions.json と four-node-paid-claim-fees.json。

新genesisの共同PREPAREDは世代1、選択ブロック 3e98d20c18e7368bc8185ee3a7abb0502830a4fd4bffafd28dcf7369168a6ddd09861730a8cea1e247b64a0c3b8b0a2debbfc7d5caf8e63c5661322b96acfaad。EXEC/PANEL各16件のReadyを確認した。EXEC close用の有償5取引とPANEL候補3席の真正な受取同意を準備し、通常のPoWでblue 492・DAA 245の候補 0ebe5203dde6ae1d8c698d5d1198e1f362c154d6cb97efe08f8b543895c9800a0af9e25040165dc72d9abd88a16dad4a80417442bfe41603468c1279d22908b3 を生成。選択はblue 491。状態遷移は「TB1 EXEC close has no preparation」で候補を除外した。Qf1TerminalUpdate::CommonJointReadyはCOMMON_PREPAREDを書き、同::ExecCloseは旧Pキーを無条件で要求する。正規の共同Readyは旧キーを書かない。証跡 mac-devnet-final-calendar/four-node-exec-close-refusal.json。EXEC certificate、実推論、Ticket、Finalは未成立。

ユーザー承認後の隔離Devnet候補は `99995de6a729948a9857284dfe398110e2c5b8c1`。ノードのEXEC closeはmanifestで認証したdevnet-1で既存の共同PREPARED検証を呼び出し、CLIは同じプロファイルで署名済み事後Court契約を読み、既存のFinal判定に渡す。通常網の旧PREPARED・Court期限の条件を維持する。ノード・CLIをMac Studioの既存targetで一括ビルドし、完全commitを事前照合し、両バイナリへの埋め込みを確認した。ノードSHA256は `e940f12fa4309bb08139821b62a8b119d27d4da6c0dcdfbc69495efd6d8b5c8c`、CLIは `d19afbc3eb531761e2a4af3a4b2ba69f103ac7a9a81a4c97f893ddf73e3f3980`。両方で同じ隔離プロファイルのMainnet・testnet-12・不一致manifest digestでの使用を拒否した。ビルドログとプロファイル照合は `mac-devnet-final-calendar/build-99995de6a.log`、`profile-e940f12fa4309bb0.json`、`variable-clock/artifact-99995de6a.json`。TB1日程検査56件成功。独立レビュー未実施。

`99995de6a` で4台が保持していたblue 491に復帰。元の有償5取引をCLIで再投入し、実PoWのblue 492候補 `d3a0426becacc52ef76d1a0daf5366fceb2285e2e787ca74864781d52b89cf0c793d21b6f46255ee7900d7828d8e2e6a095f5c2b8008e93d3d221c98d9bac827` を生成した。3台のDBのtipに候補が記録された直後、状態の再読込が `unallocated TB1 Court row key` で停止。4台目は候補時刻とノード時計の差による同期待ちで、親を保持。DBのtipを読み取り専用で比較し、追加された8行のうち `BMR1/QF1/1/` のEXEC権利行（識別子12、modelとreservation、bool）が既存のnative事前検査ではBMR1専用scannerに渡るが、Borsh復元では同scannerに渡らないことを特定した。既存の型・キー長の検証を両入口で共有する復元修正 `c7b98cc545763fa7486a4c51e3504f131b6752bf` を追加した。この時点の4ノードの一致とFinalは未確認。

`c7b98cc54` のMac用ノードSHA256 `2e26b822e32c3f1553f4e19d19e4dd4b45425b357529cf945cb875bdb736ca5a`、CLI SHA256 `1f2558f1993efba5da05dc8954213dec7ef1ef45ada18518103c78d9d1ec3888`。両バイナリで埋め込みcommitと認証済みプロファイルを確認し、Mainnet・testnet-12・不一致digestで隔離プロファイルを拒否。旧DB・journalをそのまま起動し、同じ署名済み5取引を含む保存済みPoWブロックを通常のsubmitBlockで再投入した。4台がDAA 245・blue 492の同じEXEC closeを選択し、5取引を全台で照合した。証跡は `mac-devnet-final-calendar/paid-close-b0611f3358ada371ece4864388b6ca565adb6353a95ba650d6e6c3358341e2ad76bf7cfd1254c597166cf67fd3cd0a05ffa83576ba94c8ee7d087e78dad59230-funded-included.json` と `variable-clock/artifact-c7b98cc54.json`。

復元後、4台で通常のEXEC freeze（`TB1SFR01`）、release batch（`TB1REL03`）、certificate（`TB1CRT01`）取引を順次収録した。選択certificateは `9f0b40b2b46b738febb038b71a59fa3f7c47a450798ce8fbc19d4b783502d405545b50b1ef7c7ab9b41a8e40275c625eca186b4217e61ef66b8b43d1433c90ae`（DAA 249・blue 501）。4台の証跡は実行領域の `EXEC-d3a0426becacc52e…-TB1{SFR01,REL03,CRT01}.json`。操作者スクリプトのファイル名がAPFSの上限を超えたため、ファイル名中の親IDをその全バイトから計算したSHA256で置き換えた。元のClose、親、取引参照はそのまま使用し、追加ブロックを出さずblue 502・DAA 250で有償slot 0のSmolLM2を実行した。

実SmolLM2の初回計算は122.273秒。D=2の正規targetで自然当選し、Claim `822fe2a3f32c1b9c978c26d8fac68815bb792016036a116e231fc00d88eb2b0f62a4a159664b8400b26443f95fba01eceaa76c83d04a34c67d1ca9932d405d84`、attempt `67ed6462dd70e9d5d650cd55c9c52f75f73b21d8d49a170758df0f11c5341f08`、実Ticketとトレースを保持した。Originalの初回PoW候補 `2c0e4ec4d62d82e45abc27b3b6212c8e3d344a90ac2c9d377f60105cebe04899657bbf8b78587969d59e1ef23bb36a6dbb5718d307d0c1bd1e2834bbf042f5e6` は `QF1 liability differs from accepted contract` で選択されなかった。供給者のBondのBMR1 sequenceは1で、申請したlot 492は誤り。4ノードの認証済み親stateを照合して次のlot 2を確定し、同じClaim ID、attempt、Ticketを使用する再提出を開始した。照合記録は `mac-devnet-final-calendar/four-node-supplier-lot-before-original.json`。

資料供給者のlot 2で署名し直した実SmolLM2計算は、初回のClaim ID、attempt、Ticketを含む計算bodyと完全に一致した。最初の除外候補に由来する受付済み取引キャッシュが再提出時に残った一方、4台の4入力はすべて未使用だった。既存DB・同一バイナリの通常再起動後、lot 2の4取引をDAA 250・blue 503のOriginal `0919afb3a6f002960d162cf17cac68495c4ba4d29f8d2c9f35fa286890544a31691b39d0f042574d1d2cc9cd23cc116ab63bf16e1218b593bf714dfae1f14b01` に収録し、4台で選択を確認した。証跡は実行領域の `mine-*-supplier-lot-2-packet-included.json`。PANEL準備でClapの全体出力形式と出力ファイルのIDが衝突するため、CLIだけの修正 `f5b6e2bd8ea08633ef0c583702834e7d63c6cf02` で個別出力を `--output-assignments` に変更した。PANEL close境界blue 504の直前で台帳を保持。

4ノードのCLIによるPANEL intake照合も成功し、blue 504で選出すべきOriginalが上記Claim 1件だけであることを確認した。証跡は `mac-devnet-final-calendar/four-node-first-original.json`。CLIで旧 `--output` の別名を加えると全体オプションと衝突することを実行で確認したため、別名を外した `cc5d81ee2769bf52b2665eee5077ecfce6302a73` をビルドしている。ノードは `c7b98cc54` のまま、blue 503で保持。Final・PALW実ブロック・MOE3決済・POSITION配分はこの時点で未確認。

CLI `cc5d81ee2` はビルドと `prepare-tb1-panel-assignments --help`、公開網・不一致pin拒否を確認。ノードは `c7b98cc54` を継続使用。PANEL close `7c21f5a0e96d03b1adabd904b284a13b0ea55075ecd2fb29a6d3b47a7ac623e078e51eedcf590f53ad956a89753c61473d5728880cf21ddbb7891c924f9461cb` をDAA 251・blue 504で4台が選択し、通常のfreeze・release・certificateを収録。PANEL certificateは `646bd9bd1fb073feb79ff6129f5c07b2d24c083f573366c886ee25bbfdaa64667c5861c7711b0fe9708115fea24bb7147191c2a97dfe9c11f6e8b15e1f5040ca`（DAA 255・blue 513）。DAA 256・blue 514で、台帳で選出された1席の実SmolLM2再実行を開始。証跡は `mac-devnet-final-calendar/resume-panel-cli-cc5d81ee2.log` と `variable-clock/artifact-cc5d81ee2.json`。

PANELで選出された席はBond :2。実SmolLM2完全再実行でOriginalの計算body・Ticketと一致し、G14 marker `1f4bc2ddae45f7265b9266d09bb18a599bef4f6becd785368db7532bdd558b89fdbf52d1bf35d9abc0ef670f8e61975a5a02917e9ba3c282ddfc77efc627a2e4` を生成した。候補 `fa10c997a52bf47345b09dbd5d722eaecf3c9b3dc9e61b63ab353dab51d366473493a9a13c00e2eb0a036eb624700897b43fcdb83714cd12eac33872b00c50f5` は必須の `G14LOT01` 同意をCLIが出していないため通常のBMR1検査で拒否。CLI `79866b9cf8ed07adce052a04ebadc55558b662b8` は同じ台帳から責任条件を取得し、選出席と独立Bond所有者の署名を別の有償carrierとして同梱する。ノードは同じ検査を適用する。台帳はDAA 256・blue 514で保持して再提出を待つ。

選出席とBond所有者のG14責任同意を含む3取引をDAA 256・blue 515の `d3097e5593a0ed7a844ff687d85aeccd053d91446ffb06c0dba869302ffe314324e106086600e4f77422d61a9185434a5092921efcb0a00d1957b8c4267762bd` に4台とも収録。再計算body・answer・G14 markerの一致を確認した。Finalの3取引はDAA 257・blue 517の選択ブロックに入ったが、DAA 258時点でFinal receiptは存在しなかった。ノードの `prepare_fow1_success_final` が署名済み事後Court契約でも旧Original期限で早期復帰し、coinbaseにFinal markerを積まないことが原因。隔離Devnetで台帳の事後Court契約を既存の `final_from_disclosure` に通すノード修正 `2352dcdb5a3a422fde20005a0c4e34c00b16fe4f` を追加した。再提出用の3入力は先の3取引の未使用changeで、4台で照合した。再提出では採掘許可前にテンプレートのcoinbaseに正規Final markerがあることも検査する。現時点でFinal成立は未確認。

### 2026-12-04　隔離Devnetの有償Finalと高速な再開点

同じ4 DBを保持し、Final再提出の署名済み3取引をheartbeatの通常経路から収録した。先の検査は汎用 `getBlockTemplate`（algo 6）のcoinbaseを見ていた。Final markerは `heartbeat_adapt_block_template` がその後に設定するため、汎用RPCでは3取引の同梱を確認し、選択された実ブロックでmarkerと3取引を再照合した。Mac用ノードは `2352dcdb5a3a422fde20005a0c4e34c00b16fe4f`、SHA-256 `8ae752fdf63c19194ef91d26089dd0aa73d7b9b9c48d16674b85bb4e30e0ffc4`。有償CLIは `79866b9cf8ed07adce052a04ebadc55558b662b8`、SHA-256 `64d204c803007f2e9e31a430c3986c201739f24e3bf295ba5a9d1cdf29a7f588`。この工程で新規コンパイル・DBコピーは行わなかった。

同じClaim `822fe2a3f32c1b9c978c26d8fac68815bb792016036a116e231fc00d88eb2b0f62a4a159664b8400b26443f95fba01eceaa76c83d04a34c67d1ca9932d405d84`、元Ticket `5a0db2c0ca989562ebe6b6efa4eb9d3186a33b5e6b174a7399f98ce9d664fc12`。Finalブロック `39c4e2d6164281815406edd07d06115192ea3aace5257f52b169aeab28e7511e828c4bfe852c7a3908afdf3cc4df1d83ae35bf4ccadc7299c241c89018dfa3e4`（DAA 258、blue 519）。その直後の選択子 `3978409fed4d7fa6c1a566193ec46e438a39951884e6be4d69112319e881d298be6389e0e7547cad987a1feb4e0bc0e1d8e34c60c8c0b3454b04c9a46cd568c4`（DAA 259、blue 520）で、4ノードのFinal receipt、元Original、G14承認、選出actor・duty、親PALW state root、UTXO commitmentが一致した。Final markerは `7eb8c7e5675877df1c6e772087f8eb0a9d0f4972cde305fd6295ac19be081673f6affe9e656bce1a80856b1e98ec867a7d0985eec6dfd55b738852980782d247`。証跡は `mac-devnet-final-calendar/four-node-final-*.json`、`resume-final-native-heartbeat.log`、`variable-clock/blocks.ndjson`。Original選択からFinal選択まで1,883.231秒、G14承認選択からFinal選択まで1,110.452秒。再起動・診断を含む実時間。初回復旧境界から4台の照合完了まで6,196.400秒。事後Courtの3,783 DAAはFinalの前提待機に使っていない。

RFC-0020 §4に従い、DAA 26,000の直接初期化の代わりに、正規ブロックで進んだ同じ早期発効プロファイルと4台の保存済みcheckpointを再利用する。manifestから初期Bond・隔離資金・SmolLM2のclass opening・初期委員会を組み立て、固定プロファイルはDAA 12〜40に発効境界を持つ。容量表はmanifestと認証済み経済設定から解決し、難易度・blue・累積work・成熟・epoch・pruningの履歴は各DBに保持する。後継結合、MAD2の認可、資本割当、担保・使用資金の確認は上記の実台帳証跡に基づく。初期manifestに置いたBond、初期資金、SmolLM2 class openingについては、その初期値を検証済みとし、通常の新規登録・資金移転・公開網のDAA 26,000までの履歴の検証には算入しない。通常速度は0.012314 block/s・0.006157 DAA/s、現行genesisのDAA 24〜40の高速区間は0.878360 block/s・0.439180 DAA/s（71.33倍、同区間で換算した待ち時間の98.60%短縮）。

同じDAA 259の4台で元FinalのMOE3原資テンプレートを事前検査し、現行 `MOE3SRC1` の申請を受理、候補の宣言subsidy 444,562,014,000 sompiを確認した。検証時の選択ブロックやPOSITION残高への変化はない。この事前検査は実原資・受賞・決済の証跡に算入しない。

再開用の `scripts/drills/paid_devnet_resume.py` を追加。保存済みの4 DBを使い、genesis・設定のpin、選択headerとPALW・UTXO commitment、累積work・難易度・pruning point、TB1・モデル・資本・市場・手数料UTXOを同一tipで再読する。DAA 259で実行し、4台一致の結果を `mac-devnet-final-calendar/resume-checkpoint-daa-259.json` に保存した。現行profileの発効、TB1初回復旧、SmolLM2のartifact bindingとMAD2有償認可、開設済み市場、active Bond、有効な非coinbase手数料入力を確認。資本割当申請20,165,333,013 sompiは発効予定DAA 1,452で、DAA 259のeffective assignmentとselected epoch allocationは空。今回の再開点を資本割当の成熟証跡には算入しない。

同じgenesisの100倍設定区間を連続した32選択ブロックで個別に計測した。blue 297〜329の24.329秒で1.315302 block/s・0.657651 DAA/s、通常区間比106.81倍、換算待ち時間99.06%短縮。手続間の保持や再起動を含む全区間の倍率とは別に、継続生成時の実測として `mac-devnet-final-calendar/variable-clock/rates-steady-blue-297-329.json` に記録した。

4台で同じ姿勢のFinalから作成した `MOE3SRC1` を起点に、既存バイナリの標準BASE producerへ、既存Bondの所有鍵と台帳で確認した別手数料UTXOを指定した。2026-12-04 17:45:30 JSTに通常の抽選を通ったalgo 6ブロック `d9498f318e5c74fcb14221c7d9e53c5b42f05a4930195a118d62770fbf9d5d841bc038e46e21d0dba7610cfb87ff0d084d1d60d68eb112e83218bec7de932eb2`（DAA 259、blue 521）を4ノードが選択。元Final専用の宣言subsidyは444,562,014,000 sompi。通常の署名済み受賞3取引を同じ親へ提出した。これは報酬原資の選択と搬送の証跡であり、受賞ブロックの選択とは別に計測する。

4台の選択headerがcommitするBMR1状態から、元Claimに対するMiner Bond :0とPanel Bond :2の責任lot 2を照合。双方の予約上限と残額は1,778,248,056,000 sompi、契約の元期限はDAA 15,492。Panelの責任行のactorはFinal receiptの再実行承認actorと一致し、Lotは両方ともheld。証跡は `mac-devnet-final-calendar/four-node-responsibility-3978409fed4d*.json`。

受賞候補 `bdba633768aedd8151714176a64d65755e80eb0a29256f0f2bd10e13ffef7858fb2d9f03b1d285d2399203b175b3f702d696eb477b75cacd12ed0cf7c7566663` を2026-12-04 17:49:07 JSTに実生成。4台で元原資の子として本文を取得したが、選択枝では `MOE3 source subsidy already allocated` により除外。原資ブロック自身のBASE claimの実エスクローは320,084,650,080 sompiで4台一致。旧候補はV3 R-capでworker予算全体を留保するため、専用宛先を持つだけではMOE3のcoinbase出力が生じない。4台の選択は同じ原資 `d9498f318e5c…`、DAA 259。Ticket消費receipt、MOE3決済、POSITION増加は未確認。候補生成を受賞実績には算入しない。証跡は `mac-devnet-final-calendar/four-node-first-award-refusal.json` と4台の `node.log`。

候補ソース `01f389661beeb989eeaf032d363fede599a799e7` は、認証済み隔離profileの正規受賞候補で、原資が元仕事専用スクリプトに結合され、同じFinal・原期限・未使用予約・Courtの検査を通った場合に、原資自身の記録済みエスクローとskip carveを控除したworker予算だけを受賞のcoinbaseへ割り当てる。テンプレートと検証が同じ計算を用い、役務や元の承認・成熟・支払い条件は保存する。通常網では既存の留保額を使用する。既存の親固定producer運用を認証済みDevnetにも適用し、再起動後は同じ原資に対する署名済み3取引がテンプレートに揃ってから1回の採掘を許可する。`retry_award_with_candidate.py` に再開手順を準備した。既存build.rs実行ファイルで候補full commitを確認。候補のコンパイル・動作検証は未実施、起動中候補のSHA-256は `8ae752fdf63c19194ef91d26089dd0aa73d7b9b9c48d16674b85bb4e30e0ffc4`。

候補 `01f389661` は撤回。選択枝の `palw_dns_retirement_v1` は未発効で、発効済みoverlayのworker枠72%は実エスクロー320,084,650,080 sompiと同額。未使用のworker残額がないため、この案はビルドしなかった。旧原資の予約は保存する。

後続候補 `de7225394f6f939813c403d88eb72e67620a4c61` では、認証済みpaid Devnet限定で、新規原資ブロックのcoinbaseを `MDVSRC01` と元Claimに結合する。原資ブロックの正規BASE workと親状態の有効な元Finalを検査し、同じ原資からBASEの別作業報酬を予約しない。直後の選択子が同じ元予約・同じ原資スクリプトでMOE3受賞を検証する場合に限り、そのworker枠を使う。旧原資、全既存エスクロー、通常網、Final・責任・成熟・消費の規則を変更しない。ユーザーからMac Studioの隔離ノード1本のビルド許可を受け、同候補のfull commitを既存build.rs実行ファイルで照合後、`cargo build --locked --offline -j 3 -p kaspad --bin misaka-rfc12-private-node --features private-integration-clock --timings` を開始した。CLIは既存の `79866b9cf` を使う。

旧producerは受賞候補の除外後に通常BASEブロック2本を生成した。停止直前の4台一致のfull hashは `4af29913a9469f37e5aec32109359d190d5aa80b5aef6d8fb2e0ec94028d2fa1a31f84345004f4d1d893d5ceab8bf1d4b494a612e4de1df21d7cb359c10b6d79`（DAA 260、blue 523）。この位置で新規受賞receiptがないことと、旧原資・同じFinalが選択履歴にあることを確認した。保存済みDBを通常終了。新候補では親固定運用を使う。証跡は `pre-marked-source-common-tip.json` と `pre-marked-source-stop.json`。

保存済みOriginalと正規G14の再実行結果をJSONから独立に再照合。4つのroot、各要素数 `[97, 2, 64, 99]`、回答、元Ticketが一致した。Bond :2の再実行の観測時間は123.298秒。`mac-devnet-final-calendar/mine-*-supplier-lot-2-result.json` および `replay-*-responsibility-{result,timing}.json`。

`de7225394` のMac隔離ノードは既存targetで9分41秒、終了0。バイナリSHA-256 `27176e4469c0ff755e4a88df9732cf628c3173a293cd6d269d067b4480566770` と埋め込みfull commitを照合。隔離devnet-1の元manifestを受理し、mainnet・testnet-12・変更pinをローカルの起動前検査でそれぞれ終了1と確認した。証跡は `build-de7225394.log`、`build-preflight-de7225394.log`、`profile-27176e4469c0ff75.json`、`marked-artifact-de7225394.json`（すべて `mac-devnet-final-calendar/`）。

候補 `de7225394` で元4 DBのDAA 260・blue 523を同じcommitmentで再開。4台が2026-12-04 18:14:58 JSTに通常生成されたalgo 6の専用原資 `e90fc834f4ad54dba0a088813db1935822e6b4133a4dbbd692ed412a97adcd36f69ea1ac8f0714f8027e9474226410ea2b1e5ca4b713296d7b3e2b600ea4c155`（DAA 260、blue 524）を選択した。元FinalのClaimを `MDVSRC01` で照合し、このBASE作業について別の報酬Claimが作られていないことも4台で確認。証跡 `marked-moe3-source-de7225394.json`、`marked-source-no-own-escrow-de7225394.json`。

旧受賞候補に含まれた手数料取引は後の通常ブロックのUTXO受理で元入力を消費していた。新原資への初回送信はorphanとなったため、各元取引の同じ所有者・スクリプトの釣銭3件を4台で確認して署名し直した。3件のmempool受付と、汎用テンプレートに3件すべて・同じ新原資・worker出力320,084,650,080 sompiがあることを照合し、同じ親でPALW採掘を許可した。証跡 `four-node-award-marked-fees.json`、`marked-award-template-*.json`、`marked-award-stage-ready.log`。この時点の原資出力はテンプレート上で検証した値。

2026-12-04 18:17:34 JSTに、同じFinalと新原資を使うalgo 6の受賞候補 `6e40b78a64a0a067ab2306a91f6f3d3f9d15c851edb512bb0ae0446e49cb8acd03da0e1592aa3f14befc7f0d0ecd0d444fbab5d2d942e1de627180985a94122d` を実生成した。4台で同一本文を取得し、原資重複割当の検査を通過した。4台とも `FOW1 export awaits settled-anchor maturity` で選択枝から除外した。4台一致の選択は専用原資 `e90fc834f4ad…`、DAA 260、blue 524。再採掘許可ファイルは退避しており、同じ候補の再生成は停止している。証跡は `marked-award-refused-6e40b78a*.json`、`marked-award-settlement-ready.log` および各ノードの `node.log`。

元Final直後と現在の選択親がcommitするFOW1仕事receiptを4台で開き、当該G14 Finalと結合した仕事のsettled-anchor基準値がどちらも0であることを確認。4台の現在値も0、次ブロックの有効深度は30、休止判定はfalse。受賞receiptなし、市場の実準備金・minerのPOSITIONはともに0で、元Final直後から変化なし。現行の `SuccessFinal` の公開G14分岐は仕事receiptへ基準値を書き込むが、実装済みのsettled-anchor加算箇所へ接続していない。heartbeatのDAA進行だけでは加算されない。受賞時の検査は `moe3_award.rs` の `check_anchor_maturity` で、事後Court 3,783 DAAの経過とは別の条件。元Ticketの一回消費、選択枝でのMOE3決済、POSITION配分と再消費拒否は未実証。

保存済みcheckpointの再開検査に `--award-claim` と `--award-work` を追加。4台の親state commitment、kernel aux commitment、元G14 Finalへの結合を照合し、受賞receiptとsettled-anchor値を読み取る。現在の選択点で実行し、未成熟の資本割当とepoch配分を `--require-ready` が引き続き終了1で報告し、存在しない仕事も拒否することを確認。証跡は `four-node-award-anchor-clock-de7225394.json`、`resume-checkpoint-award-clock-de7225394.json`。

候補 `ebf9a3030037ed22d88fed733e725611d37adb83` で、元隔離genesisのDAA 261以降に受理した後続G14成功Finalを正規のsettled-anchorカウンター・ringへ一度ずつ計上する。元FinalとDAA 260までの保存済み履歴に遡及せず、新規Finalの基準値は自分の加算後に記録する。受賞に必要な深度30、G14承認・Courtの条件および公開網の合意規則は維持する。Rust構文の解析、`git diff --check` と既存build.rsによるfull commitの照合を実施。ユーザーから当該候補の隔離ノード1本の追加ビルド許可を受け、同一targetで `build-ebf9a3030.log` に記録を開始した。

後続の正規G14手続と資本成熟に必要な初回ROLEを進めた。既存4台でblue 543を保持し、4席ともROLEの私的交換記録16件が揃っていることを確認。blue 544・592・616の各VSS区間を正規ブロックで進め、各境界で公開訂正packetの有無を確認した。blue 642・643で署名済みReady 16件すべてが4台の同一選択枝に入った。証跡は `role-vss-entry-543.json`、`role-vss-phases.log`、`four-node-role-ready.json`。blue 664からの汎用テンプレートには、blue 702限定の署名済みROLE freeze取引が先行して入った。取引を `role-freeze-staged-blue-664.json` に保存し、同じ手数料入力で期限内に再掲できるようblue 664で生成を保持した。

`ebf9a3030` の許可済み隔離ノード1本のビルドは9分41秒、終了0。SHA-256 `88cf6413df1e1bb48c2cfd4c32a84fa2c786aa6003be53c4321aa7438bee7345` と埋め込みfull commitを確認。起動前検査でdevnet-1の同じmanifest・genesis・params・schedule IDを確認し、mainnet・testnet-12・誤pinを拒否した。blue 664で、4台のネイティブROLE Ready cutと全4 dealer適格を再照合し、後継の鍵結合用4入力とepoch-start用1入力を確保済みと確認。証跡は `profile-88cf6413df1e1bb4.json`、`four-node-role-ready-cut-664.json`、`four-node-role-successor-fee-preflight-664.json`。

稼働切替の最初の試行では、旧BASE producer向けに保存していた候補のうち起動時の手数料照合を通る入力がなく、3台のobserverを正常終了した。現在のROLE進行はBASE producerを必要としないため、同一4 DBをheartbeat構成で起動した。早期取り込み防止のため、保存済みROLE freezeの手数料行1件だけをローカルworker起動構成から一時保留。署名済み取引と元設定の両方を保持する。証跡は `g14-anchor-fleet-ebf9a3030.log`、`g14-anchor-fleet-heartbeat-only.log`、`g14-anchor-fleet-heartbeat-only.json`。

候補 `ebf9a3030` の4台で保存済みDAA 329・blue 664の選択headerとstate commitmentを照合。元G14 Finalの仕事receipt、基準値0、現在のアンカー値0、受賞receiptの不在を再確認した。切断した1 peerは既存の隔離P2Pへ再接続し、同じ台帳上で進行を再開。予定のblue 702・DAA 348で元の署名済みROLE freeze取引を取り込み、4台でブロック `d8959f4c07c5f8a0d87c4f83b3ad4330137c02292e2bbb19a418e487b502c2b594743da9ff6ead8a536cccc2d2cb757b4f6285e9460a5ad050ca054c03c6d85c` を選択した。次headerがcommitしたfreeze行と4 dealer適格のmask 15を照合し、保留していたローカル手数料設定を復元した。証跡は `g14-anchor-resume-original-final-ebf9a3030.json`、`four-node-role-freeze-block-702.json`、`four-node-role-freeze-state-702.json`。

ROLEの実行窓で `TB1SFR01`（blue 730）、`TB1REL03`（731）、`TB1CRA01`（732）を4台の選択枝に順に入れた。旧補助readerはROLE行の読み取り時に `unallocated TB1 Court row key` を返したため、4台のheaderがcommitするaux rootを再計算して、後継割当 `2b6e55ec56e0cb6e47d941dc7bf3799101c758157a943d91f80f27fca3021aeb74b74f37ce7dcd15dca084541cc5e6ffc7dd910b0c92a749e77c63b150a3419c` とBond席 `:3, :0, :2, :5` を照合した。既存CLIの正規possession・owner署名を使って4鍵結合をblue 734〜737で受理し、blue 738のcommitmentで4台の `TB1KEY02` 行と署名済み取引の本文が一致した。証跡 `four-node-role-TB1*.json`、`four-node-generation-2-selected.json`、`four-node-generation-2-operational-keys.json`。

旧委員席0・1・2の後継認可 `TB1HCR01` がblue 738で選択され、次headerのaux commitmentから署名済み証明packet・後継authority・元委員からのedgeを4台で照合。既存の復旧取引の釣銭を使ったepoch startをDAA 395・blue 796のブロック `3c2d3c4846aca39573208d17b9cd443049db485a5d6465bce3251a28691bb237664bffe28ecb30378ed644a7bbb3a5125260bca192302ec68a9e3385af630428` で受理し、後続headerの第2世代handover行を4台で読み取った。証跡 `four-node-generation-2-certificate.json`、`four-node-generation-2-handover.json`。

第2世代の既存非coinbase手数料候補を4 workerで各16件照合し、重複のない60件をReadyとfreeze・release・合流制御向けにステージした。署名日程上、次のPANELの最初の境界はblue 860、EXECの最初は1,012。blue 859・DAA 427でPANELの私的交換記録16件ずつが全4席に存在することを確認し、既存CLIでReadyを搬送する手順を起動した。証跡 `four-node-generation-2-worker-fee-inventory.json`、`generation2-worker-fees-staged.json`、`generation2-panel-ready.log`。

### 2026-12-04　既存4ノード隔離Devnetでの受賞・決済再開

- 同じ Mac Studio の `devnet-1` を保存済みDBと署名journalから再開。稼働ノード `ebf9a3030037ed22d88fed733e725611d37adb83` の SHA-256 は `88cf6413df1e1bb48c2cfd4c32a84fa2c786aa6003be53c4321aa7438bee7345`。既存CLI `79866b9cf8ed07adce052a04ebadc55558b662b8` の SHA-256 は `64d204c803007f2e9e31a430c3986c201739f24e3bf295ba5a9d1cdf29a7f588`。実行には既存の認証済みgenesis限定G14アンカー計上を使う。`resume_generation2_role.py` は署名済みのローリング日程と既存CLIを使って次のROLE取引を搬送する。
- 第2世代PANELのReady 16件が4台の選択枝に収録された。DAA 477・blue 959で、元Claim `822fe2a3f32c1b9c978c26d8fac68815bb792016036a116e231fc00d88eb2b0f62a4a159664b8400b26443f95fba01eceaa76c83d04a34c67d1ca9932d405d84` と元Ticket `5a0db2c0ca989562ebe6b6efa4eb9d3186a33b5e6b174a7399f98ce9d664fc12` の保存済みFinalを照合。Finalブロックは `39c4e2d6164281815406edd07d06115192ea3aace5257f52b169aeab28e7511e828c4bfe852c7a3908afdf3cc4df1d83ae35bf4ccadc7299c241c89018dfa3e4`。受賞に必要な後続アンカーは0/30、受賞receiptは空。元Finalは資本配分反映前に成立した。台帳でSmolLM2のMAD2認可と開設済み市場を照合。割当20,165,333,013 sompiの昇格予定はDAA 1,452、effective assignmentとepoch配分はともに空。証跡は `mac-devnet-final-calendar/first-award-resume-blue-959.json`、`four-node-generation-2-PANEL-ready.json`。
- 通常の参照速度は0.012314 block/s・0.006157 DAA/s。既存のMetal nonce探索とネイティブPoW検証を使った連続区間は1.315302 block/s・0.657651 DAA/s（106.81倍、待機99.06%短縮）。元Finalまでの実測は上記6,196.400秒。選択枝での受賞ブロック、決済ID、POSITION増加量、受賞実時間は未成立。
- DAA 702・blue 1,409 の4ノードの親state commitmentから、元Claimの `G14CLK01` と `G14SVEC1` を照合。元Original受理DAA 250、事後申立の終端4,041、専有Court処理枠の終端12,489（当日を含む）、資料・責任の原期限15,491、資金期限33,013。現行規則では後続の激突しない新規有償登録はDAA 12,490以降。資本割当反映だけでは受付可能にならない。証跡は `mac-devnet-final-calendar/four-node-award-service-clock-1409.json`。
- 正規ブロックによる再開区間blue 980〜1,223は243ブロック、122 DAA、226.598秒。1.072385 block/s・0.538399 DAA/s、参照DAA速度の87.44倍、換算待ち98.86%短縮。第2世代ROLEのReady 16件と予定blue 1,382のfreezeは4ノードで収録を確認した。証跡は `mac-devnet-final-calendar/variable-clock/rates-resume-blue-980-1223.json`、`four-node-generation-2-ROLE-ready.json`、`generation-2-role-freeze-included.json`。
- 署名済みローリング日程のEXEC受付上限をCourt枠の終端と照合。第37世代のEXEC release開始DAA 12,488は現行のCourt枠内。次の適格候補は第38世代（EXEC closeはblue 25,652、release開始はDAA 12,828）。これは署名済み日程と現在の枠からの算定で、選択枝での資本・枠・受付を登録前に再照合する。元Claimの受賞成熟は別に同一枝で確認する。
- 第2世代のfreezeから、短縮freeze証明、正規release batch、ROLE選出参照を既存CLIで順に収録。第3世代の選出4席の鍵を登録し、前任席1・2・3の証明とepoch startを4台で照合。第3世代はDAA 735・blue 1,476のブロック `efdb294c088b1cf07fc2e2eea95682f80a425fe17b818781692e3ab2a0738689fd5ee62ff32e53b3cbac90f2a26f9500baa583abae6431e3db87f2666cbd9046` で開始。2件の使用済み釣銭は、同じ所有者の4台一致の未使用出力に署名前に差し替えた。証跡 `four-node-generation-3-{selected,operational-keys,certificate,handover}.json`。既存のループバックRPCとPoWのみで、`advance_role_to_epoch.py` を第3世代から第38世代までの境界付き実行として起動した。
- 新規SmolLM2仕事用に同じartifactとtokenizerで1 byteの別入力 `A`（語彙ID 49）を準備。旧供給者lotの2入力を使い回さず、既存CLIで同じ隔離供給者の受取先に各2,200,000,000 sompiの新規応答UTXOを作成。各手数料250,000 sompi。DAA 966・blue 1,937で4台一致し、commit済み責任台帳で2入力が未割当、次の供給者lotが3であることを確認。証跡 `four-node-next-supplier-response-inputs.json` と `next-supplier-fund-*-sent.json`。登録時には新しい選択親で再照合する。
- 第3世代から第4世代への正規ROLE引き継ぎを自動手順で実走。旧契約のReady・freeze・短縮freeze証明・release・後継選出・4鍵・前任3署名を選択枝で扱い、第4世代がDAA 1,075・blue 2,156の `ecb1ddbdeaed1ddeab383c9b8623e91b11ef741002ef0479a016b0f1b0e1b7eb9aa6c8735fb5d6d503ec58e0357451670e07946ca7cc002d60f6b8c80dd8d7ed` で開始。one-block親commitmentの照合と再起動を伴わない搬送は `four-node-generation-4-handover.json`、運用計測は `role-advance-3-through-38.log`。第3世代の連続426ブロックは403.054秒、1.056930 block/s・0.528465 DAA/s。照会間隔を短縮した後続区間は別に測定する。

### 2026-12-04　保存済みFinalからのPALW受賞を再照合

4台の選択ヘッダー `30ff9f254d3c02896d5b44b9064529197fb1fc2eff3fe6754c7ba0e3555774d5b57d5945d756804c92083e1c2e00072ab19a2ab509549abb1068ce061d3da276`（DAA 5,305）で元Claimの受賞receiptは空、後続アンカーは0/30。SmolLM2の資本割当とepoch 7のモデル配分は有効。配分残高162,282,917,590,560 sompi。元登録の資金期限はDAA 33,013。既存producer手数料候補16件は使用済みで、同じ財布で4台一致の非coinbase候補16件を確認。元Original用の原資テンプレート照会は成功。実原資の生成や受賞の証跡には算入しない。

親commitmentに結合する元ClaimのMiner・Panel責任lotは、両方とも `held=false`、残額0。元契約の事後申立終端は4,041。解除済みの元lotを維持中として示すことや、遡って同じ期限を変更することはできない。RFC-0011は新G14 profileにも各効果が要する成熟を維持し、RFC-0015 §2は受賞時の成熟検査を要求する。実装は同一受賞遷移で `Fow1CertifiedPaymentV1::check_anchor_maturity` と予算消費・出力計上を実施する。RFC-0015 §5の決済frontierは別の条件。現行profileの30を削除してよい根拠は確認できず、heartbeatはアンカーを増やさない。コード・設定・台帳は変更せず、受賞ブロックとTicket消費は未成立。証跡 `original-award-recheck-5304.json`、`original-award-funding-and-bonds-5305.json`、`original-award-source-preview-5305.json`。

4台の同じDAA 5,305で、元EXEC close・Original・Finalの3ブロックが現在も選択枝にあることを確認した。元Ticket `5a0db2c0ca989562ebe6b6efa4eb9d3186a33b5e6b174a7399f98ce9d664fc12` のslot 0に結合されたepoch 0の予約はopenかつlive。報酬予約444,562,014,000 sompi、予算消費は全項目ゼロ、予約・Claim・attempt・workのMOE3消費行はいずれも不在。予約の `reuseNotBefore` は965、排他的失効境界は33,014。これは元予約が残る証跡であり、別に0/30の受賞成熟と解除済み責任lotの制約が残る。根拠は `mac-devnet-final-calendar/original-ticket-unused-at-5305.json`。

4ノードの履歴ヘッダー（DAA 4,041〜4,043）がcommitする親状態を開き、両責任lotの実解除を特定。DAA 4,042・blue 8,089のヘッダーでは親のMiner :0・Panel :2のlot 2が各1,778,248,056,000 sompiで拘束中。直後のblue 8,090のヘッダーがcommitする状態では両方が0・held=false。解除を取り込んだ選択ブロックは `e4b71dbb27f0697ee60ad411c45664943d61e79a6eef0d2c25aa35a9cea7063f1b5d8293ed8c722f954e83732a5cdc92124b152a23b4ce38269be8c90bc8824c`。証跡 `mac-devnet-final-calendar/original-bond-release-boundary-4042.json`。同じ選択枝のアンカーカウンターは正方向に単調増加し、現在0のため解除前にも後続アンカーは成立していない。既存の責任予約は同じClaim・役割の契約行がある場合に再予約を拒否する。

### 2026-12-05　新規有償G14契約の受賞・経済成熟・Court共有容量

採択した候補1・3・4と通常ネットワークでのG14アンカー計上を、[RFC-0004](docs/rfc/0004-fow1-execution-and-ticket.md)、[RFC-0009](docs/rfc/0009-court-and-claim-final.md)、[RFC-0011](docs/rfc/0011-gate-c-and-consensus-credit.md)、[RFC-0014](docs/rfc/0014-exec-schedule-and-capacity.md)、[RFC-0015](docs/rfc/0015-dag-blocks-and-settlement.md)、[RFC-0016](docs/rfc/0016-position-market-and-rewards.md)および対応ADRに反映した。後続深度30は新契約の受賞条件に使わず、経済側の隔離検証値として扱う。受賞へ合意weight、frontier、EXEC creditを直接付与しない。既存の署名済み契約と解除済みlotは元状態で扱う。

| 接続順 | 実装入口と検証 |
| --- | --- |
| 1 | `config/params.rs`、`palw_tb1/exec_registration.rs`、`palw_tb1/moe2_exec_close.rs`で新しい受付版、policy digest、署名、共有暦の発効を結合する。旧設定・旧wire・旧予約のreplayはそのまま検査する。発効値と搬送・経済深度はネットワーク単位で固定する。 |
| 2 | `qf1_terminal_court.rs`の`SuccessFinal`と`transition_builder.rs`の認証差分をつなぐ。G14成功Finalの一回帰属、元Final位置、有効な後続認証の投影をrootに含める。旧アンカーに依存する席・Bond・vestingの経路と、新しい正規G14経路を検証する。 |
| 3 | `moe3_award.rs`の`apply`と`utxo_validation.rs`で受賞・原資拘束の原子遷移を実装する。元Miner・Panelの両lot、元期限、親と適用中のCourtを再検査する。既存の即時役務支払・市場反映を新契約に適用する前に成熟へ移し、通常spend・redeem・exportを全入口で照合する。 |
| 4 | `palw_winner_service_vector_fold_v1.rs`、`palw_court_capacity_fold_v1.rs`とCourt搬送で期限別枠を予約・消費する。旧exclusiveの保証を既予約として反映する。最遅の適格申立を含む全段階を検査し、満杯・DAA飛越・undo/redoを比較する。 |
| 5 | `palw_bond_budget_v1.rs`の`release_due`とTicketの状態記録をつなぎ、新契約の未受賞失効・予約解放を一回化する。同じ候補のCourt優先と期限境界、保持・責任の連続性、再送拒否を確認する。 |
| 6 | 同じ候補版の4ノードで正常Claimを複数連続受賞させる。保護期間が重なること、未成熟の支出拒否、正規成熟後の一回決済、後発反証、restart・reorg・archival/pruned IBDを照合する。検証commit、候補バイナリdigest、Claim・Ticket・Final・受賞hash、実測を記録する。 |

この改訂で確認したのは規範文書間の参照とソース上の接続点。実装・発効・新契約の実台帳検証は未実施。旧隔離Devnetの元Ticketおよび解除済みlotはこの変更で復元しない。

2026-12-05　実装に着手。新規有償HEX64 v5のEXEC署名本文にpolicy digestと受賞期限上限を追加した。v4の署名本文・規則は維持し、v5の受付は会計・Court容量の接続まで拒否する。Originalからv5条件を保存し、正規G14成功Finalの一回帰属と同じfoldに、選択位置付きの新契約アンカーと元Claimからの逆引きを追加した。旧認証時計とは別の名前空間を使い、snapshot取込み時に連番と元Finalへの結合を検査する。Rust構文と差分を確認。型検査・回帰・実ノードの検証は未実施。

同日の追記。原資templateと受賞foldの双方からv5の元Final・受賞期限・元Miner/Panel責任lot・未決Courtの検査を呼ぶ。受賞foldは親と適用中の両方を検査し、拘束原資の遷移に未接続のv5は拒否する。次の接続は `moe3_award::apply` の原資拘束と、`utxo_validation.rs` のUTXO差分。実際の受賞、4ノード受理、型検査は未確認。

2026-12-05　v5の受賞foldに、元Ticket・予約の一回消費、受賞receiptと拘束原資を同じ可逆差分で記録する処理を接続した。v5では役務支払queue・POSITION市場・EXEC creditを受賞時に更新しない。元quote、原資の出力額と報酬外残額、役務の宛先と金額を保存する。専用coinbase出力はgenesisと元jobに結合した通常支出不能スクリプトで作成する。RPC・producer・CLI・受賞検証で版を照合し、PQ出力の例外を専用の発効境界とcoinbaseに限定した。復元時は拘束行と元Final、受賞、原資、役務を照合する。専用スクリプト、ネットワークとslot結合、発効前後と通常tx拒否の回帰を追加。Rust構文と差分を確認済み。v5の受付、Court共有容量、Ticket失効、経済成熟後の決済、型検査と4ノード実証は未完。

2026-12-05　v5の未受賞権に、Original時の受賞期限索引、成功Finalによる元契約内での期限短縮、受賞と排他的なExpired記録を接続した。期限の次の選択点で通常の予算掃引と受賞検査に先行して、未使用報酬を現行会計窓と該当する元epochへ戻す。Court予約・資料保持・BMR1責任lotは各自の処理を続ける。復元ではPending・Consumed・Expiredの排他、期限・予約・元Finalとの結合を検査。未使用報酬の一回返却、受賞済み枠の拒否、予算差分のundo/redo回帰を追加した。Rust構文と差分の確認まで。Court共有容量、v5受付、対象回帰の実行と4ノード実証は未完。

2026-12-05　v5用Court共有容量に、EXECの予約順で未使用のマーカー位相を割り当てる処理を追加した。従来のcompute/transient Mass・検証量・保持stock検査は継続する。旧専有契約は保護中の競合を拒否する。予約行をOriginalへ付け替え、通常Court搬送と供給者の予約候補をその位相に限定する。復元時に容量行・所有者・位相の競合を照合し、重複窓と旧契約を対照にした回帰を追加した。現時点の位相はDAAで表した搬送機会であり、実ブロック包含の保証は別途必要。最遅の適格反証、選択枝での実際の枠供給、優先度と時計条件の検証が残る。v5の受付は停止中。Rust構文と差分を確認した。

2026-12-05　v5の設定境界、署名側とEXEC closeの契約導出を接続した。genesis、経済深度、裁定時計・搬送暦、資料・分割反証・容量の採用値をpolicy digestに含める。Court枠の幅はDAAが1点ずつ進む仮定から外し、通常mergeset上限以上の幅を確保する。経済状態のRPCは、受賞位置より後の有効G14アンカー、事後Courtの終端、safe frontierを照合する。拘束原資の支出は引き続き不可。型検査の初回はメモリ計量の新規フィールド漏れと失効行の所有権エラーで終了101。両方を修正し、同一キャッシュで再検査した。現行Macプロファイルの2 DAA/役務単位は新しい共有暦を満たさず、v5発効値はまだ設定していない。

再検査は終了0（2分03秒）。対象はMac隔離ノード `misaka-rfc12-private-node`、`tb1-ready-fixture`、CLI `misaka`。型検査ログは `/private/tmp/misaka-v5-mac-check-1796435894.log`。同じキャッシュで合意coreの対象回帰を開始した。実ノード・署名・DBの操作は行っていない。

2026-12-05　統合回帰の最初のコンパイルで、v5試験のHash64参照・供給者枠のテスト呼出し・従前のDevnet規則追加に追随していなかった2件の明示的なfixtureを修正した。同じキャッシュに対する合意core回帰は再実行中。旧v1/v2 manifestと公開設定を保持し、隔離v3 manifest `7d3492493fdbb7aa498a9b92f6035a67369a914466359a36c0ae82abd6a2001f` を公開v2入力から再現した。v3のみ共有Courtの2位相と経済深度30を設定し、搬送期限を合意上のDAA増分上限に合わせて算定する。事後申立幅3,783 DAAは既存値を引き継ぐ。v3の4席に新規DB・journalのパスを割り当て、元のモデル登録データと席鍵を再利用する構成を `../mac-devnet-v5/local-nodes.json` に保存した。v3の起動、DB作成、署名は未実施。元の4ノードの状態と旧証跡を保全した。

2026-12-05　旧DevnetのEXEC作成スクリプトがCourt hard値12,239とquote幅32,768を固定していたため、v5用の作成手順を分離した。候補ノードの起動前照会に、検証済みv5の署名時計・受賞発効境界・搬送周期・資源上限を含める。v5用EXEC作成は4ノードでgenesis・params・scheduleを照合し、元Finalの最終DAA、Court hard、資料・責任の保持範囲を正式に読んでquoteと登録の終端を算出する。資本割当の照会対象もv3のpremineに結合する。Pythonの算出と不正境界の拒否、差分を確認。合意coreの回帰コンパイルはPID 70572/70573で継続中（ログ `/private/tmp/misaka-v5-mac-regression-1796436173.log`）。この時点のv5起動・署名・受賞は未実施。

2026-12-05　v2とv3 manifestの公開鍵ブロックおよびSmolLM2 class openingがバイト一致し、manifestの版・隔離nonceが異なることを照合した。v3側では同一の公開モデル入力だけを準備し、既存DB・署名journalの複製や起動を行っていない。旧ノード／CLI／照合バイナリはAPFS cloneで保全。旧ノードのSHA-256は `88cf6413df1e1bb48c2cfd4c32a84fa2c786aa6003be53c4321aa7438bee7345`。読み取り専用の起動前照会で旧バイナリは保存済みv2のgenesis・params・scheduleを再現し、v3を拒否した。回帰は同じcargoジョブを監視中。

2026-12-05　合意coreの対象回帰8件が成功（失敗0、6319件対象外）。署名契約版、Court枠、拘束出力、未受賞失効と予算差分の巻戻しを含む。候補commit `a0817360e8cbbd226a7d31db9b23f335c8ecd706`。既存のbuild.rs実行ファイルが同じ40桁を解決することを確認し、Rust 1.93.0／aarch64-apple-darwin、Cargo.lock SHA-256 `f15ae74bdcd56a6520679f3b94476b66c5951375baa769286c7d435aa0b8e92d`、既存targetで隔離ノード・CLI・TB1補助ツールの単一ビルドを開始した（ログ `/private/tmp/misaka-v5-mac-build-1796438810.log`）。v3の起動前検証と、既存のMetal nonce探索を使う隔離時計の準備手順を配置した。まだv3時計の初期化とノード起動は行っていない。

2026-12-05　v3のpredecessor計画が新manifest内と一致することを確認し、4席の既存運用鍵から署名・EXEC・PANEL・ROLE・SCHEDULEの公開情報を読み取り専用で再導出した。全席で保存済みの公開鍵・commitmentと一致。鍵ディレクトリのsymlinkは既存のcustody検証が拒否したため、v3の0700ディレクトリに鍵ファイルだけをAPFS cloneした。署名記録・役割のロック・資金状態・台帳は複製していない。v3のloopback連絡先を準備し、候補ビルドを引き続き監視する。

2026-12-05　候補ビルド完了を待つ起動前照合ジョブを開始。完全commit、バイナリSHA-256、v3 manifest pin、3,783 DAAの事後申立幅、共有Court設定を照合した後にのみv3専用時計を初期化する。旧バイナリを与えるとcommit不一致で拒否し、v3のsummaryと時計は作成されないことを確認した。既存の4台起動手順とMetal探索を使うv3起動に、既存loopbackポートがすべて空いていることの検査を追加。旧4ノードは稼働を維持しており、v3は未起動。

2026-12-05　候補ビルドは終了0、所要10分25秒。検証commitは `a0817360e8cbbd226a7d31db9b23f335c8ecd706`、MacノードSHA-256は `0c542b8f936f6c6d6cb8612d8c9b736a12cb1db1dc1992a4dc4405676221d63e`。読み取り専用の起動前照会で、隔離v3のgenesis、consensus params・schedule、新契約の発効DAA 40、Courtの2位相と各180 DAAの搬送帯、3,783 DAAの事後申立幅、経済深度30を取得した。証跡は `../mac-devnet-v5/manifest-summary.json`。同じ合意coreをリンクした照合例で、同じgenesis・params・scheduleと前任params IDを確認した。

旧台帳の4ノードは切り替え直前に同じ選択DAA 5,305・block・PALW state root・UTXO commitment・再構成した親状態を返した。同期フラグはいずれもfalse。RPC観測を `../mac-devnet-v5/v2-before-handoff.json` に保存してから旧4ノードを正常停止し、元DBと署名journalを保存。同じloopbackポートで隔離v3だけを起動した。最初の起動はPythonモジュールの参照パス不足でノード起動前に終了し、既存drillのパスを指定して再実行した。新genesis・Bond outpointと既存4席の鍵から未署名の後継結合を作成し、初代・ローリングROLEの未署名カレンダーを容量検査した。

2026-12-05　v3の4台でgenesis・params・scheduleのRPC照合が完了し、最初の正規heartbeatを4台が受理した。低DAAの複数のfork境界では通常P2Pの再接続が入り、遅れた場合は検証済みのcoinbaseのみの同じブロックを4台の隔離RPC内で再搬送した。再搬送は `allowNonDAABlocks=false`、同じgenesis・params・scheduleと直前の親を検査して行う。この実測をPALW受賞のP2P伝播証跡には含めない。CLIのSHA-256は `5ffb063eea095fda0680f0e27879055aadcaafd1cc577be1d999cdbcd3597c6b`。

配分の季節条件から、epoch 0の割当が有効化される最短DAA 1,452に28 DAAの予算形成余裕を置き、未署名の初回EXEC closeをDAA約1,480／blue 2,962、EXEC公開をDAA 1,483、PANEL公開をDAA 1,489に設定した。初回復旧受付はDAA 40～102、初代の役務終端はDAA 1,630。旧カレンダーをこのgenesisで署名しておらず、初回のROLE交代前に受賞へ進める構成。配分が実際に有効になり、必要な予算と原資があることはEXECを署名する時点の選択台帳で検査する。

2026-12-05　v3がDAA 40／blue 81の同一選択ブロックに到達。DAA 20〜38は35.779秒、1.006 block/s・0.503 DAA/s。旧4台の通常観測値との比較で81.71倍、同一進行量の待機時間を98.78%短縮した。初期の起動・接続待ちとfork再接続を含むDAA 0〜40は361.784秒、17.96倍。証跡は `../mac-devnet-v5/variable-clock/rates-to-40.json`。v3のtreasuryと独立した手数料UTXO 8件を4台で確認した。

初回のCLIパッケージ指定に `paid-devnet` が欠けていたため、署名前に引数検査が停止した。同一commit・同一キャッシュを用いて22.29秒で作り直し、CLI SHA-256 `1cd4dda7b58d6480a332befabe6f4e03bab23a0eb7ffb85b3c2f62af089ec859` と稼働中のノードのSHA-256が同じことを確認した。前任の署名鍵4本をgenesis内の前任planと照合し、鍵のみ新しい保管先へ配置した。前任0・1・2席の署名で通常の初回復旧を実施。復旧取引 `2ce88d929c864fca5231670aaf0ab93622fb8f6476fadc0f38e834bf4a06b20642b42a88b0327971a0ec29f897765dc537da513ba97bd1c0d4588bc89eaff269` はDAA 40／blue 82の選択ブロック `20a3fe4a1b98a1f37a6635eec3d260d499910750ac563c74b09e4c8b307d455290dd4d22e70dfe9f7cd8a92b63e922af1470b569c3dcb886104cca5387bd61a4` で4台一致。直後の子から復旧receiptを全台で照合した。証跡は `../mac-devnet-v5/four-node-funded-recovery.json`。旧署名journalの行は持ち込んでいない。

2026-12-05　隔離v3のSmolLM2 artifact bindingをDAA 41で収録し、子のDAA 42で4台のcontainer rootを確認。MAD2の4席の担保同意と委員会登録はDAA 43の選択ブロック、3席の正式YESはDAA 45の選択ブロックで収録し、DAA 46の4台で有償FOW1認可と開設済み市場を照合した。資料供給者の返信と参照用に独立した2出力、TB1 worker用の手数料権限60件も4台の台帳から準備。証跡は `../mac-devnet-v5/four-node-genesis-container-binding.json`、`four-node-mad2-enrollment.json`、`four-node-model-yes.json`、`four-node-supplier-response-inputs.json`。候補coreにリンクしたネイティブ照合で、同じSmolLM2 tokenizer、入力ID 19556、96 token frame・最大生成2 token、四Root構築に使う99葉、20,089,560 bytesの当選時予約量を確認した。実推論・G14・Finalの証跡とは別の事前検査である。

v3専用の有償carrierペーサーは、要求取引がmempoolにあり、4台のgenesisと選択親が一致している間に、親のheartbeat時刻から計算した通常の1区間を進める。取引指定つきの採掘許可は維持する。commitmentが親状態を指す照会では必要な子ブロックも通常生成してから台帳状態を確認した。

2026-12-05　SmolLM2の割当20,165,333,013 sompiはDAA 48／blue 97で4台一致、epoch 0受付・epoch 2反映予定、正規昇格境界DAA 1,452を台帳で確認した。旧4席由来の後継鍵については、4件のOwner結合carrierと各釣銭を同じ選択枝で照合した。手数料と認証済みVSS連絡先を読み込むため同じ4 DBで再起動。DAA 50／blue 101の選択ブロック・PALW・UTXO commitment・親状態が再起動前後に一致した。子のblue 102で4席の結合、genesis、初代assignment、EXEC・PANEL・ROLEのround IDを4台の親状態から再構成した。証跡は `../mac-devnet-v5/four-node-capital-assigned.json`、`four-node-initial-key-carriers.json`、`four-node-bound-after-reload.json`、`four-node-initial-operational-keys.json`。

2026-12-05　初回PANELの私的VSS記録を4席×16件で照合し、公開境界まで既存Metal探索と正規heartbeatを使って進行した。DAA 100〜400の300 DAA／600選択ブロックは541.555秒、0.554 DAA/s・1.108 block/s。旧通常観測比89.97倍、待機時間98.89%短縮。始点・終点の選択ブロックとコミットメントは `../mac-devnet-v5/variable-clock/rates-daa100-400.json`。これは資本配分・VSS境界への進行区間である。

2026-12-05　DAA 1,480／blue 2,961でSmolLM2の有効配分と共同PREPAREDを照合した。EXEC登録はv5本文4,439 bytesの符号化時に `Limit` で拒否され、署名・登録前の同じ選択点を保持した。原因は `exec_close_carrier.rs` の搬送長上限と符号化長一覧にv5の固定長が欠落していたこと。両入口を修正したcommitは `6f20e6edd89fbd066fc09f55eeb9088f5d1e6291`。同じキャッシュでノードと有償CLIを再ビルド中。PANEL・EXECのReady証跡と既存DB・journalを保持し、ビルド後に同じ点から再開する。

2026-12-05　修正版commit `6f20e6edd89fbd066fc09f55eeb9088f5d1e6291` のノードSHA-256は `259c9795f2ee6476b98439527d3a87fa28523c9147a76a4e536d9c80296c4654`。保存していたDAA 1,480でv5 EXEC登録を収録し、EXEC freeze・release・certificate、実SmolLM2計算、Original、PANEL certificate、選出1席の完全再実行、G14成功Finalを成立させた。FinalはDAA 1,492、Claim `b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc`。4台の同一選択点による証跡は `../mac-devnet-v5/four-node-final-b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc.json`。受賞用source templateと独立した手数料入力の事前照合は完了。source producerはclass `f1c563...623c8` の当該epoch機会不足で待機中。PALW受賞ブロックとTicket消費は未確認。

2026-12-05　有効配分を持つSmolLM2を通常producerへ指定し、同じFinalの原資候補 `ae7e377b8b1b7bd8510b11fb5fbebb2257f4bac51cff5c8391c918ca85bddc2b767cdf1a76bae8856e2fa4d397c868755924dea0997aaf318bebe9d0aaabe4c2` が自然当選した。body検査がcoinbase本文の拘束スクリプトをPQ標準外として拒否したため、選択枝への収録は成立していない。v5発効時の固定された拘束スクリプト形状を本文にも受理する修正commit `711464ad2809258a86ce59c4f9b0eb26267140d6` を追加した。発効前・別スクリプトの拒否を回帰対象に含める。元Claim・Finalと4 DBは保持し、同一キャッシュで候補を再ビルド中。

2026-12-05　coinbase本文の修正版 `711464ad2809258a86ce59c4f9b0eb26267140d6` はビルド成功、ノードSHA-256 `a77668c20032d5ec0e2d8135696b50252698471dd9de6a9dc3f38ba766a4b2a0`。発効境界の対象回帰は `kaspa-consensus` の既存テスト全体のコンパイルでEVM featureに依存する未解決import、既存型推論とPurpose網羅漏れにより終了101。対象テスト自体は未実行。ログは `/private/tmp/misaka-v5-custody-regression.log`。

同じFinalに対するSmolLM2 source候補 `8e8cc05c2a6cad545dc81a02ae720121a83db56c1246133ee95a13b90477ed862ca38ed1dfe6bbda0c83ecda9da58897d6c0e7722d0df6c646c7d2a74ee9c0c9` はbodyを通過したが、隔離sourceが要求するBASE workと一致せず選択枝から除外された。BASE sourceの合意foldはそのworkを新規Claimとして計上しない一方、producer事前検査は新規Claim用のモデル機会枠を要求し、資本未配分のBASEを停止していた。producer側に、隔離Devnet・BASE・機会枠拒否・親を固定したsource要求に限定し、元Final・Ticket・責任・原資を通常APIで検査してから残りのproducer資格を再検査する修正 `0453206c88f89e241879504a5639070638ea9e12` を追加し再ビルド中。BASEの抽選・署名・sourceの合意検査は引き続き実行する。

2026-12-05　修正版 `0453206c88f89e241879504a5639070638ea9e12` のノードSHA-256は `3322b52212a05c7bc695e5f49730b6d43c0faf6edbfb0299f2d26cc1025542a0`。BASE原資ブロック `5972e50e02976b694d1f9130f704c07262d2eccca64f363da42ba2a8b643395f7375397796e02ec6c97aed734fc8167d5663a80349d5230620e6001e016fe1b3` は4台の同一選択枝に収録。元Finalの受賞carrier 3取引を収容した自然当選候補 `63b3b3119af5d8f0631cb79afa929e13e57a72881b66497f59222e62fe980a19073ed9f371e2bd4fb55178e55a968d98060c54a3a723d20df5e8d7bf45a2127b` の処理後、4ノードは状態再読込の責任期限不一致で停止した。4台受理・Ticket消費は未確認。原因は新契約で保存したCourt責任期限を復元時に旧契約のOriginal期限から再計算していたこと。署名済みPost-Final Court時計、Final subject、資金attemptの所有関係を照合する修正commit `2fe9a6db08c8fecacd777605c8486ad8045ab3f0` を作成し、同じDBとビルドキャッシュで再開準備中。旧契約の検査は維持する。

2026-12-06　受賞候補本文を4台のDBから読み出し、同一のcoinbaseと署名済み受賞3取引が存在すること、3取引のIDが送信記録と一致すること、選択親が上記BASE sourceであることを確認した。元Ticketは `50c545cba5deada7e72077af81e3e110d19257a3179bff7996cb5b964de9b069`。候補はDB上にあるが4台ともまだ非選択。証跡 `../mac-devnet-v5/saved-award-candidate-four-node-before-reselection.json`。責任期限修正版 `2fe9a6db08c8fecacd777605c8486ad8045ab3f0` はビルド成功、ノードSHA-256 `b9d90e844c850cdd9a6aa8069ae3add21e2f528d8e6e186dee043e299eb9bf1e`。同じ4 DBで再起動できたが、PALW tipは候補、virtual選択親はsourceというクラッシュ途中状態が残り、親状態の厳密照合でテンプレート生成が保留された。保存済みdeltaを使ってvirtual親の状態とrootを再構成する修正、旧テストのfeature条件・型・Bond分類修正、責任期限の復元回帰をcommit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` にまとめた。対象回帰を実行中。

今回の専用BASE sourceのマーカー、source workを新規Claimに計上しないfold、機会枠のproducer例外は `is_paid_devnet()` とprivate featureに限定される。一方、元Finalに結合するsource template・原資スクリプト・通常合意検査は公開経路にも存在し、公開側は `public_source_active` の有効化条件を使う。今回の成功を公開ネットワークで同じBASE例外が使える根拠にはしない。

2026-12-06　4台に残っていた候補を変更せず、各ローカルRPCの `submitBlock` で再提出した。4台ともsuccessを返し、`63b3b3119af5d8f0631cb79afa929e13e57a72881b66497f59222fe980a19073ed9f371e2bd4fb55178e55a968d98060c54a3a723d20df5e8d7bf45a2127b` を同一選択枝に採用。元々候補本文は4台に伝播・保存済みで、今回の再評価は各台への明示再提出で行った。正規heartbeat子 `08619274ebb54352ad3248d5815ea1ba413f5ae6f93e6fc9872206fe1dd4492f0c2126ed3950f6d8c6324cb6ff233f940de50754f9ce9d800951e5e128484d7d` の同一親状態で受賞receipt、元TicketのworkConsumed、再消費templateへのAlreadyConsumed、原資 `320084650080` sompiのcoinbase UTXO拘束、経済成熟0/30、G14アンカーordinal 1を確認した。MinerとPanelの元lotは各 `1778248056000` sompi以上でheld。Final DAA 1492、受賞DAA 1494。Court時計に結合されたlot終端はDAA 1457619で、3,783 DAAの申立幅より長い採用済み搬送・責任時計に拘束される。証跡 `../mac-devnet-v5/four-node-deferred-award.json`、`../mac-devnet-v5/four-node-responsibility-08619274ebb54352ad3248d5815ea1ba413f5ae6f93e6fc9872206fe1dd4492f0c2126ed3950f6d8c6324cb6ff233f940de50754f9ce9d800951e5e128484d7d.json`。受賞後の再起動照合と対象回帰は未完了。

2026-12-06　選択子のstate proofを4台で取得し、署名済み時計の責任offset `1456133`、Original受付DAA `1485`、保存済みCourt責任期限と受賞permitの包括DAA `1457618`、Miner・Panel lotの解除境界DAA `1457619`、同じFinal subjectを照合した。証跡 `../mac-devnet-v5/four-node-award-signed-clock.json`。同じ選択点でMiner bond予算表示も4台一致し、受賞後window reward `1084731314160` sompiを記録した（`../mac-devnet-v5/four-node-award-budget.json`）。この値には当該受賞以外の予約も含まれるため、単独の受賞額として扱わない。

2026-12-06　commit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` の `kaspa-consensus` 非EVM既定featureで対象テストバイナリがコンパイルされ、coinbaseの拘束出力・発効境界回帰 `deferred_custody_output_requires_coinbase_and_its_own_fence` は1件成功、終了0。従前の未解決import、型推論、Purpose非網羅のコンパイルエラーは解消。ログ `/private/tmp/misaka-v5-integrated-custody-test.log`。同commitのMacノードを単一cargoジョブでビルドし、受賞後DBの再起動照合を準備中。

受賞参照の詳細: EXEC close `da9922334b43cd57cc32f2a608e08196163497871285bdca9167277ccde0c8d86423f06504fdc2d08ffdc9024e1d2a5a8b82f55c5b7057f91879c8a93cd376db`、G14承認 `1e2e3210b6f8d29ae57f5bba7893d99f9fd4715fadf0684733d0214f233f4d45132c4546234ebafafc50b961e32533097bce7fbe4ae9d75400b6c62eec2f5626`、Final marker `e3de08913166ee255bac8a3c6ffcd149afaf16327ef20761ca660d8311b528e10f3b7684b101def2e66b17b1cc562a9609e350868eb5d799b2748368c23b9757`、拘束原資outpoint `2569fdd90f71ba552c6b2026f94d5bcf7477e3ac28dfb364343b0ae6f3e44ca0e5fce236d406d62bd65ac394c95cd6f6550885e581ea5d4c59e2e6efb24e1094:0`。Final記録完了2026-12-05 20:33:51 JSTから候補再提出による初台受理2026-12-06 01:23:51 JSTまで実時間約4時間50分。この間には不具合解析、ビルド、停止・再起動を含む。旧0/30問題の解消後、後続30アンカー待ちやCourt満了待ちは発生していない。restart deltaとreorg delta、受賞予約再オープンの既存テスト各1件も成功（`/private/tmp/misaka-v5-restart-delta-test.log`、`/private/tmp/misaka-v5-reorg-delta-test.log`、`/private/tmp/misaka-v5-award-store-test.log`）。

2026-12-06　commit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` のMac隔離ノードビルド成功（10分27秒、SHA-256 `ba7940ff7b7ce58b3641b09f3600d6eb4a7d18fe0076db649ef15d15795a910a`）。同じ4 DBとjournalを使い受賞後に4台を再起動し、同一選択子 `08619274ebb54352ad3248d5815ea1ba413f5ae6f93e6fc9872206fe1dd4492f0c2126ed3950f6d8c6324cb6ff233f940de50754f9ce9d800951e5e128484d7d`、PALW受賞ブロック、receipt・Ticket消費、拘束原資、両責任lotと署名済み時計が再起動前と一致することを確認した。証跡 `../mac-devnet-v5/four-node-award-after-restart.json`。新しい責任期限の対象回帰を単一cargoジョブで実行中。

2026-12-06　同commitのcore回帰 `post_final_permit_horizon_restores_signed_clock_and_requires_its_final` は成功（ログ `/private/tmp/misaka-v5-final-permit-test.log`）。同じテストバイナリでsource受付profile、原資scriptと元slotの結合、旧受賞permitの復元、旧原資権利、共有Court位相と旧専有維持、重複窓、未受賞予約の失効を対象とする7件も成功（ログ `/private/tmp/misaka-v5-final-selected-regressions.log`）。実台帳の受賞後再起動時にはcoinbase拘束UTXOも4台で再起動前と一致した。共有Courtのこれらは予約・容量の回帰であり、複数の実Claimの連続受賞実証ではない。

2026-12-06　4台の同一選択点で元EXEC予約ID `b5413ab7401a3ad29d11b15cc9c3240b216a051ff2444c38f3fceccf342feafbe2d3da8d49976c59611b051899c9237b8ce05cd18f495dd5aeeeaf6a8af65834` の `claim-budget` 行を照合した。署名済み予約上限 `444562014000` sompiのうち、受賞receiptと拘束UTXOに等しい `320084650080` sompiがconsumedに計上される。証跡 `../mac-devnet-v5/four-node-award-reservation-consumed.json`。同じ選択状態のCourtマーカー予約は4台一致で周期2・位相0・幅180 DAA、位相1は未予約（`../mac-devnet-v5/four-node-court-marker-reservations.json`）。位相の空きだけでは全資源を確保した別Claimの実受付を証明しない。同commitのCourt service vector回帰8件は全成功（`/private/tmp/misaka-v5-court-capacity-full.log`）。

2026-12-06　共有Courtを追加照合。既存の合意遷移回帰 `claim_court_admission_workspace_v2` 10件は成功し、複数slotの資源予約、過負荷拒否、割当、delta適用・巻戻しを確認した（`/private/tmp/misaka-v5-court-admission-transitions.log`）。これらはv5共有マーカー指定の実Claim受賞を示さないため、v5位相指定で2 slotを同一transitionに予約し、3軸容量・位相重複・delta replay/revertを検査するテストを追加して実行中。既存受賞Claimや署名済み期限は変更しない。

実装範囲の監査: `moe3_award.rs` のv5拘束出力は通常scriptが `OP_FALSE` で終わり、`moe3_deferred_award_status` は経済条件の計算結果と別に `spendable: false` を返す。今回の受賞・拘束と再起動実証は成立しているが、成熟receiptの生成と成熟後にこの出力を一回だけ解放・支出する正規経路の実証には使えない。支出・経済成熟後の実証は今回の対象外であり、公開前の別途検証を要する。RFC-0014 §共有容量とRFC-0015 §11.3にある複数の実Claimの並行・連続受賞および境界試験も今回の1件の証跡では証明されていない。

2026-12-06　受賞後・再起動後の同一state proofで、元Claimに紐づく `G14ANCH5` が各ノードに厳密に1行、対応する `G14ACLM5` がordinal 1であることを確認した。証跡 `../mac-devnet-v5/four-node-award-g14-anchor-unique.json`。これは本Claimの実台帳上の一回計上を示し、後続reorgやIBDの全経路を実ノードで実証したものではない。事後Final関連の元lot、反証とreceipt、契約境界、credit復元の既存回帰5件も成功（`/private/tmp/misaka-v5-post-final-extra-regressions.log`）。

2026-12-06　v5の周期2・幅3を指定する合意予約入口 `reserve_winner_service_vector` の追加回帰 `shared_marker_slots_reserve_capacity_together_and_replay_atomically` が成功（終了0、`/private/tmp/misaka-v5-shared-slot-transition-test.log`）。2つのslotについてstock・3軸serviceと別位相を同一transitionへ書き込み、2枠満了と資源上限の拒否、snapshot検証、同一deltaの適用と巻戻しを確認した。テストのみのcommit `e871dd3ea`。実証に使用したノードは前記commit `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` のままで、テスト追加によるノード再ビルド・再起動は行っていない。このfixtureは2つのEXEC slotの予約を確認するものであり、複数の実Original/Claimの受付や連続受賞を示さない。

2026-12-06　4台の過去選択ブロックのstate proofを検証し、Finalブロック `438292f03dbf979885778eacd9b90851cd5b432e8fd2ba1357afbb37543ffced5affda270f16ec2aaab06482954b9880a982546dfd8ae6e93c1b94d8e4cca65d` の適用前後に元ClaimのG14アンカーが0→1件となることを確認した（`../mac-devnet-v5/four-node-g14-anchor-transition.json`）。同様にPALW受賞ブロックの前後で、受賞receipt、元予約の消費permit、原資、拘束の4行が同じ状態遷移で不在→存在へ変わることを4台で照合した（`../mac-devnet-v5/four-node-award-atomic-rows.json`）。予算消費額は別途 `four-node-award-reservation-consumed.json` で4台一致し、合意foldの `consume_exec_slot_reward` は同じtransition builderで実行される。前後state proofから予算行の差額自体を直接証明したものではない。G14承認の復元・reorg、source予約の一回性、旧原資、未受賞失効の既存4回帰も成功（`/private/tmp/misaka-v5-restoration-followup.log`）。

2026-12-06　署名済みCourt時計の下限を実ClaimのEXEC登録資料と4台のstate proofに照合した。実SmolLM2の登録geometry `[97,2,64,99]` は1件859 opening、同時2件で、依存する要求・応答を各座標で逐次収容するため `2×2×859=3436` service turnを要求する。v5の同じ合意profileはperiod 2、DAA幅180で、`marker_calendar` はservice delayを少なくとも360 DAAとし、署名値は361 DAA。したがって同profile・同需要を維持した資料取得の保守的下限は `3436×360=1236960` DAA、実署名のdataは `3436×361=1240396` DAA。3,783 DAAは事後申立幅であり、この資料取得・裁定時計を含む責任lot全体の期間ではない。並行opening 16は依存する逐次最悪ケースの要件を短縮しない。証跡 `../mac-devnet-v5/signed-court-clock-lower-bound.json` と `/private/tmp/misaka-v5-court-clock-bounds.log`（geometry・逐次期限の既存回帰2件成功）。この下限は今回profileと現行規則に限定し、他の採用済みprofile一般の下限とは扱わない。現Claimの署名済み時計は改変しない。

2026-12-06 訂正: 先に「Miner・Panel lot終端／解除境界がDAA 1457619」と記載したのは不正確。これは両lotの元契約上の最大deadlineであり、無条件の通常解除予定ではない。Final `1492` の受理時に `schedule_final_release` は、事後申立幅 `3783` のinclusive noticeまで拘束し、その翌DAA `5276` にMiner・Panelそれぞれのrelease sweepを予約する。受賞後・再起動後の同一選択状態で、この2つのexpiry entryが `5276` にあることを4台の認証済みstate proofで確認した。supplier役割14のexpiry entryは `1457619` に残る。証跡 `../mac-devnet-v5/four-node-liability-release-schedule.json`。sweep時に適時noticeに基づく追完権、未決Court・資料義務、関連reviewまたは未回収の反証がある場合、元契約のdeadlineまたは解決まで保持される。未決がなければ予定境界でrelease可能だが、DAAを進めて実際に解除したわけではなく、今回のGoalは解除を待たない。旧記録の1,456,133 DAAは資料取得・追完の最悪時を収容する署名済み時計として正しいが、正常時のMiner・Panel一律拘束期間ではない。競合する未決義務がlotを保持し、他のreleaseを妨げない既存回帰を含む3件は成功（`/private/tmp/misaka-v5-liability-sweep-regressions.log`）。

2026-12-06　並行受付の検証準備として、受賞済みv5台帳を維持し初代ROLEの正規handoverを実施。blue 3013から、4台の隔離clock更新を受理履歴に沿って再同期した上で進行。64件の私的VSS記録、既存の16手数料入力、署名済みReady 16件を4台の選択枝で照合（`../mac-devnet-v5/four-node-generation-1-ROLE-ready.json`）。ROLE freezeはblue 3172、certificateとrelease batchは作業者が既に正規搬送した取引を4台で照合し再利用、次世代4席の鍵結合と前任3席の署名certificateを確認（`../mac-devnet-v5/four-node-generation-2-certificate.json`）。世代2 epoch startはDAA 1630・blue 3262、block `b2d588d42c1f5d66dec39499fadbd1a721ef5e4a13c752fc8988c560260134659fdc9d7edb0c61a44193e65b5d77a3a780190a70e5a8715e0a033bd2a368ba0c`（`../mac-devnet-v5/four-node-generation-2-handover.json`）。使用済みだったfreeze費用入力は、同じ署名者の選択済みReady釣銭から4台一致で置換（`../mac-devnet-v5/parallel-role-freeze-replacement.json`）。まだ第2の有償Originalは登録していない。

2026-12-06　第2世代のEXEC・PANEL・ROLEについて、同一選択親blue 3263までに4席すべての私的VSS交換が完了したことを各node logで確認した。4台のUTXO照会で一致する未使用のworker費用入力を60件準備し、先のClaim・受賞・資料供給者に割当済みの入力と重複しないことを確認（`../mac-devnet-v5/four-node-generation-2-worker-fee-inventory.json`、`generation2-worker-fees-staged.json`）。並行受付の検証は進行中で、これだけでは第2 Claimの受付を示さない。

2026-12-06　第2世代のPANELおよびEXECの署名済みReady各16件を4ノードの同一選択枝へ収録した（`../mac-devnet-v5/four-node-generation-2-PANEL-ready.json`、`four-node-generation-2-EXEC-ready.json`）。共同Readyはblue 3603の `b4344c4f2ebca455ac61476a96c82f49a7ffcf0216f8bfda75738a8c3e25ebb1b6abb6656f3645de340ee9c02f355752f16ff4ac2cf60faf2d569649c290a60e` に収録し、子の4台でholder maskと元のparent stateを照合した。Python 3.9の整数API差異とmacOS標準LibreSSLのML-DSA非対応は隔離用スクリプトとOpenSSL指定で解消した。

同じ既存SmolLM2 geometryによる2件目の登録は、blue 3641の4台共通選択親 `47d8a5d0abee92be2f452b670c5f0e97c24e93afc651e1599e098821e69de04cd51c937bcc716f4c4bd32d53af5e87d3c21c082e60cc55e133372c99e2ab1eff` で、署名前の通常CLI事前検査が `winner service transient Mass exhausted` を返し成立していない。既存ClaimのCourt保護は維持され、新しいClaimや取引は登録していない。v5の署名済みservice capacityはtransient 239999、実Claimの要求は200460であり、追加のTB1未使用枠も含めた同時容量検査は両需要を収容できなかった。位相1が空いていることと3軸容量が十分であることは別条件である。短縮geometryの試行は、登録済みdecoderまたは資金条件との不一致で容量検査より前に拒否され、容量不足を解消したとはいえない。保存済みの元Claimやその責任lotを変更していない。複数slotの合意transition回帰は成功済みだが、このprofileでの複数実Claim受付は未実証。

2026-12-06　同じ第2世代close候補DAA 1820でのtransient不足を、署名済み需要とTB1予約表から定量化した（`../mac-devnet-v5/parallel-court-capacity-bound.json`）。元の実SmolLM2 slotの署名前reviewでは1 slot 200460、同一geometryの2 slotは400920。Court基礎枠239999とTB1枠260000に対し、既存EXECのDAA [1823,1828) のphase 6・7だけで111852+87072=198924を確保済みである。実装の `future_mass_peak` はこの将来peakを残し、残余Court枠は高々301075、2 slotに対して少なくとも99845不足する。ほかのTB1予約によって実際の残余はさらに小さくなり得る。これは現行の保守的集計方式に対する上界であり、すべての安全な期限別スケジューラで並行処理が不可能という証明ではない。RFC-0014 §新規有償契約の要求する依存関係・期限別の実枠割当と、現在の `remaining_winner_rates` が実施する生存slotのベクトル合算とは区別する。マーカー位相だけを根拠に一律割引したり、TB1の将来義務を取り除く修正はしていない。

2026-12-06　実測profileの数値による回帰 `smol_parallel_slots_require_real_tb1_headroom_despite_distinct_marker_turns` を追加した。先行slotに位相0が存在して位相1が空いていても、TB1 releaseの予約198924がある場合は2件目がtransient不足で拒否され、TB1枠が実際に全て未使用という仮定では同じ3軸需要が受付可能になることを検査する。このtestは現行の保守的実装の安全境界を固定するもので、実際の第2 Claim受付や期限別スケジューラの実装を示さない。関連修正の統合前のため未コンパイル・未実行。今回の関連修正をまとめてから検証する方針に従い、ノード再ビルド・再起動は行っていない。

2026-12-06　共有markerのfixtureを拡張し、2 slotを別々の合成Claimへ付け替えた際の各位相、state delta適用と巻戻しを検査するコードを追加した。実署名Originalの受付を再現するものではない。単一Cargoジョブで2件の追加回帰を試験しようとしたが、変更crateのテストバイナリ生成が約28分継続したため、合意修正をまとめてからビルドする今回の方針に合わせて中断した（終了130）。したがって追加分はコンパイル・実行とも未確認。既存バイナリ、4 DB、journalは変更しておらず、並行実Claim受付も未成立。最初にキャッシュ設定が合わず開始された依存コンパイルも数秒で中断した。`git diff --check` は成功。

2026-12-06　RFC-0014の期限別予約に向け、`consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs` に単一段階の予約部品を追加した。呼出側が保証済み選択系列候補とDAA上下限を明示し、marker・bytes・compute/transient/storage Mass・検証量を各候補で検査する。必要数を確保できない場合は入力を変更しない。候補順・DAA境界・資源不足・原子性の単体fixtureを同梱した。DAAからブロック数を推定しない。これは未接続の部品であり、候補位置の合意上の保証、各stage間の依存、stock、登録順と期限順、既存TB1・旧契約の予約、state deltaと復元の統合は未実装。今回のノードには反映していない。rustfmtと `git diff --check` のみ成功し、コンパイル・テストは未実行。

2026-12-06　期限別予約の未接続部品に複数slot・複数stageのバッチ選択を追加した。各slotの次stageを期限、登録順、slot ID、stage番号で選び、前段の最遅完了DAAと応答間隔・選択blue後継を満たす候補を使う。全段階が確保できた時だけ入力の資源残量へ反映し、途中不足・重複slot・演算overflowは変更なしで拒否する。入力長と反復量は制限する。合成fixtureで優先順、依存間隔と途中失敗時のrollbackを記述した。候補位置の保証、旧契約とTB1予約、保持stock、on-chain状態遷移・undo/IBD、および合意発効への接続は未実装であり、この部品だけで受付可能と扱わない。rustfmtと `git diff --check` は成功、コンパイル・テストは未実行。

2026-12-06　期限別予約部品だけを子moduleとして読み込む軽量harnessで `rustc --test` を実行し、枠不足時の変更なし、選択位置とDAA上限、複数slotの優先順・stage依存、重複slotとdelay overflowの4件が成功した。harness生成・コンパイル・実行の終了0。最初のファイル単独コンパイルはmodule階層がなく `pub(super)` を解決できず終了1であり、親moduleを設けて再実行した。これは当該独立部品の検査で、合意crate全体の型検査や先の2件の統合回帰、実Claimの受付を示さない。独立unitsだけを同一stageにし、依存するunitsは別stageとする制約を明記した。既存nodeバイナリ・DBへの適用は行っていない。

2026-12-06　期限別予約部品に、保持stockと全stageの一括確保を追加した。要求stockをchecked加算・減算し、stock不足またはstage確保失敗時に双方を変更しない。独立harnessでstock不足、成功後の残高、stage失敗時のstockと暦の不変を含め計5件が成功（終了0）。このharnessは合意crateの統合試験ではない。確認した現行 `DeferredAwardPolicy::signed_terms` はCourt時計・暦・capacityをdigestに含み、既存EXEC closeには将来選択位置の保証を表す一覧がない。既存署名の意味を変更したり、DAAから仮の未来ブロックを生成したりして新部品を受付へ接続していない。実台帳での並行受付と復元は未確認。

2026-12-06 訂正: 未接続の期限別予約部品が使う候補位置を `blue` から、固定した親に対する選択ブロックの順序番号 `ordinal` へ改めた。選択blue scoreは飛び得るため、将来の固定blue値を各ブロックと同一視しない。前記「選択blue後継」はこの部品の現行表現としては選択位置の後継を意味する。各位置のDAA上下限、位置が期限内に現れる仮定、reorg時の親固定は依然として呼出側が正規に保証する必要があり、今回生成・仮定していない。独立harness 5件は修正後も成功、合意経路は未接続。

2026-12-06　未接続の期限別予約部品に、親DAAと明示された選択ブロック当たり進行上下限から各ordinalのDAA範囲をchecked arithmeticで生成する処理を追加した。下限0を受理し、実測速度から正の進行下限を推定しない。各位置の容量から既存義務を差し引き、選択ブロックの出現と入力boundsが採択されたnetwork policyに基づくことは呼出側の責任であり、この部品は保証しない。marker容量異常、上下限の逆転、overflowを拒否する。独立harness 6件成功、合意crate・実台帳への接続と検証は未実施。

2026-12-06　未接続の期限別予約部品の候補位置に、totalから通常枠、TB1、既存Courtを各資源軸ごとにchecked subtractionする `PositionBudget` を追加した。どの軸でも既存義務が容量を超える場合とmarker二重予約は拒否する。残余を与える位置生成と、全6軸超過・marker占有のfixtureを含む独立harness 7件成功、終了0。TB1の既存 `Resources` とCourt部品の資源単位・軸順の対応付け、選択状態からの正規な予約読取、連続するclockの保証、合意受付および復元は引き続き未接続・未検証。入力されたbudgetの真正性はこの部品では検証しない。

2026-12-06　新規有償契約のMass受付を、生存slotのベクトル合算から共有マーカー位相のピークへ切り替えた。`winner_exclusive_marker` は分割反証policyの有無のまま残し、専有拒否は共有暦を持たないcloseに限る。CLIの共有Court事前検査は `check_shared_winner_service_vector`、EXEC closeの `reserve_winner_service_vector` は暦があるslotを同じ位相ピークで検査する。compute/transient Massは、共有暦の新規slotについてはそのslot自身と全ブロックを専有する旧予約だけを足す。別位相の既存slotは同じブロックに載らないため合算しない。位相を持たない候補は最混雑の既存turnに載り得るため、そのピークを加える。検証量は生存slotを合算する。旧契約でマーカturnのない行は全ブロックを専有し続ける。TB1の `future_mass_peak` は減算せず、後続TB1予約は `tb1_mass_fits_winners` でCourtの最混雑turnを保護する。6軸の `deadline_calendar` は単位が異なる未接続部品のままで、合意受付には使っていない。対象回帰はソース上の `shared_turns_do_not_sum_mass_and_still_sum_verification` までで、コンパイル・実行・4ノード再起動・第2実Claimは未実施。先行Claimの責任期間中に別Claimを通常経路で受け付ける実証は未了。

2026-12-06　資料要求の搬送位置とCourt搬送の受理が、他の生存予約が持つ主要マーカーを避けるようにした。`court_marker_held_by_other` は、共有暦の行についてはその位相のDAAだけを、turnのない旧行については生存中の全DAAを、所有者以外に対して使用中とみなす。`supplier_marker` と分割反証を含むCourt搬送のfoldは、自分の予約turnに加えこの条件を使う。template生成とUTXO受付は従来どおり `transition_tag_with_split` で1ブロック1主要マーカーを検査する。`another_reservation_holds_only_its_own_marker_phase` は未コンパイル・未実行。

2026-12-06　template選択が、ノード受付と同じ `transaction_primary_tag` で主要マーカーを1ブロック1件に制限するようにした。先に収まったEXEC close・PANEL close・証明書・Original・Panel応答・Court・分割反証・公開Final・MOE3受賞は残し、同じtemplateの後続主要マーカーはpoolに残して次ブロックへ回す。VSS・Ready・releaseは主要マーカーに数えない。分割反証は公開資料と分割policyが有効なときだけ主要マーカーになる。`admission_and_template_share_one_primary_marker_per_block` は未コンパイル・未実行。特定DAAの位相へproducerが再配置する処理はまだなく、空いた次templateへの繰延である。

2026-12-06　`two_overlapping_smol_slots_fit_in_the_remaining_transient_room` を追加した。実測の2 slot（transient 各200460）は、TB1を引いた残余の上界301075に対して別turnなら受付側を通る。この301075は上界であり、他のTB1予約で1 slot分の200460を下回れば2件目は拒否する。空のcloseに2 slotを並べる場合と、位相0が既にある台帳へ2件目を `admit_shared_winner_service` する場合の両方を含む。1 slotを400920に膨らませた需要は同じ残余で拒否する。位相を持たない検査は2件目を足して拒否する。未コンパイル・未実行。4ノードの第2 Claimは未実施。

2026-12-06　期限を過ぎてservice vectorを解放したブロックでも、復元時と同じ `validate_service_vector_snapshot` を通す。turnだけ残る、または同じ位相の重なりが残る解放は受理しない。未コンパイル・未実行。

2026-12-06　Originalが共有予約をClaimへ付け替え、時計を書いた直後にも、復元時と同じ `validate_service_vector_snapshot` を通す。付替え後の所有者、hard、Claim turnが予約と一致しないOriginalは受理しない。未コンパイル・未実行。

2026-12-06　共有暦を書いたEXEC closeの末尾で、復元時と同じ `validate_service_vector_snapshot` を通す。重なる予約が同じマーカーturnを持つこと、Claimへ付けたturnが予約と一致すること、定量行にvectorがあることを、そのブロックの受理前に拒否する。未コンパイル・未実行。

2026-12-06　空いているマーカーturnがないEXEC closeに加え、予約turn外のCourt搬送も、templateが主要マーカーに選ぶ前に外す。award referenceは残す。Finalと受賞が同じ参照を使うためであり、参照自体は主要マーカーではない。未コンパイル・未実行。

2026-12-06　`a_legacy_row_blocks_shared_admission_through_its_inclusive_hard_daa` を追加した。turnのない旧予約はhard DAA当日まで共有受付を止め、その次のDAAからは新しい共有slotを受け付ける。未コンパイル・未実行。

2026-12-06　共有暦を持つslotが一つもないcloseは、書く前の一括検査もCourt容量の読み出しもしない。旧形式のcloseを、共有容量が未設定であることだけで拒否しない。

2026-12-06　一つのEXEC closeに入る共有slotは、stockと資金を書く前に `preview_shared_winner_slots` で全部見る。先行slotの検証量は加算し、Massは別turnのまま、位相は先に取ったものを使用中とする。不足ならclose全体を書かない。`one_close_previews_every_slot_before_writing` は未コンパイル・未実行。

2026-12-06　定量前の旧service windowも、hard後は `qf1_unresolved_post_final_duty` が残る間は新規予約を止める。資料義務が閉じても分割反証かopening exhaustionが残る旧契約を、定量済み予約より先に空き枠へしない。未コンパイル・未実行。

2026-12-06　`shared_admission_accepts_a_free_turn_and_stops_when_the_calendar_is_full` を追加した。旧専有行がある間は共有受付を拒否し、1位相が空いていればMassとturnを同時に通し、period分の位相が埋まった次のslotはturn不足で拒否する。未コンパイル・未実行。

2026-12-06　CLIの共有Court事前検査とEXEC closeの予約が `admit_shared_winner_service` を共有する。Mass、検証量、空いているマーカーturnを同じ順で見る。close側だけ、今書き込んだ未定量のservice windowを既存の旧予約とみなさない。未コンパイル・未実行。

2026-12-06　service vectorのhard後の生存条件を、マーカーturnと同じ `qf1_unresolved_post_final_duty` に揃えた。資料義務、未完了の分割反証、opening exhaustionのいずれかが残る間はMassをTB1との共有枠に残す。資料義務だけが閉じても分割反証の搬送枠を先に手放さない。期限を過ぎたbucket解放も同じ義務が残る予約を消さない。未提出slotに所有者はいないので、資金期限後の失効は従来どおり行う。未コンパイル・未実行。

2026-12-06　templateは、採ったCourt搬送（資料要求・応答・直接反証・分割反証・parameter・terminal）が選択親の予約turn外、または他の生存予約の主要マーカー上にあるとき、その搬送だけをpoolへ戻す。award referenceは残す。EXEC close、証明書、Original、公開Final、MOE3受賞はこのturn制限の対象外で、1ブロック1主要マーカーの繰延だけを受ける。未コンパイル・未実行。

2026-12-06　新規TB1予約のMass検査は、Courtの最も忙しいturnのcompute Massとtransient Massだけを既存TB1ピークに足す。Courtのverification unitsが上限を超えていても、その理由だけではTB1を拒否しない。Court側の受付は検証量を従来どおり加算する。未コンパイル・未実行。

2026-12-06　重なる2件の資料保持は、各予約のbytesを一度だけ足す。`overlapping_claims_share_material_stock_until_the_cap` は、実測の約9.9 MiBを2件置いたあと、64 MiB枠の残りちょうどまでは受け、1 byte超過は予約を書かずに拒否する。未コンパイル・未実行。

2026-12-06　マーカーturnを失ったservice vectorは、再び全ブロックのMassを専有する。共有受付はturnがある間だけ別位相のMassを足さない。`dropping_a_marker_turn_returns_the_row_to_every_block` は未コンパイル・未実行。解放処理自体はturnとvectorを同じ遷移で消す。復元時の `check_winner_stock_snapshot` は、Court slot・stock・service windowの同一予約を二重所有者として拒否し、service vectorの対応も検査する。この経路は既存のcheckpointとpruning carriageの検査に接続済みで、今回その呼び出しを変更していない。

2026-12-06　受賞バイナリ `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54` の `remaining_winner_rates` は、マーカー位相に関係なく生存中の全service vectorのcompute Massとtransient Massを同じ残量から引いていた。現行の `service_occupancy` は、共有turnを持つ行のMassを候補のturnへ足さない。検証量は足す。turnを持たない旧行は全ブロック分として残す。この差分は未コンパイル・未実行。停止中の node-1 の最新WAL `000243.log` では、同じ予約が37回とも次の値だった。期限 1457629、turn `(2, 0, 180)`、service vector は close 1480、hard 1454616、compute 92061、transient 200460、verification 45785376306。別の位相は無かった。SST `000242.sst` にも同じマーカーキーが2回ある。これは選択tipの状態復元ではなく、書かれた予約が位相0を持つことの記録である。同じWALの `G14TRCL5` は Claim `b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc` を期限 1457629 と turn `(2, 0, 180)` に結んでいる。`G14CLK01` の hard は 1454616 で vector の hard と一致し、accepted 1485 は close 1480 以上である。`G14VCLM1` は compute 92061、transient 200460、verification 45785376306 で vector と一致する。したがって現行の所有者検査はこの行を壊れた予約として拒否しない。位相1は空いている。2件目は同じ幅180ならこの transient を足さない。検証量は2倍の 91570752612 になる。`live_phase_zero_assignment_admits_the_same_rate_on_phase_one` はこの形を、assigned stock・時計・rate・Claim turn ごと再現し、位相1への同じ rate の受付と、位相を持たない検査の拒否を見る。同じ Claim の搬送は DAA 1820（位相0）では自分の turn であり、DAA 1980（位相1）では外れる。最新WALでは期限 1457629 の `G14SSLT1` が37回あり、値は `Some(Claim)` に版タグを付けた66 byteである。`G14SWIN1` と `G14CSLT1` は0回なので、所有者検査は割当後の stock 経路を通り、版なし stock としては拒否しない。未コンパイル・未実行。

2026-12-06　`two_shared_slots_reserve_when_only_one_slots_mass_fits` は、実測の1 slot分のtransientしかない容量へ、共有カレンダー付きの2 slotを `reserve_winner_service_vector` で書く。合算すると拒否される需要は、書込み前に拒否する。未コンパイル・未実行。

2026-12-06　先行ClaimのCourt hard 1,454,616は、Original受付1,485に採用プロファイルのhard 1,453,131を足した値である。`deadlines` は `hard_until = accepted + policy.hard`。公開テンプレートの原時計は notice 3,799、data 6,872、reexecution 128、filing 1,144、adjudication 8、inclusion 32、hard 12,239、単位2 DAA、slack 256、supplier delay 1である。v5の `configure_deferred_award_duty` はマーカー周期 `180 * 2 + delay = 361` を新しいサービス単位にし、data・filing・adjudication を `ceil(原期間/2) * 361` で伸ばす。dataだけで 3,436 * 361 = 1,240,396 DAAになる。reexecutionは3倍の384、inclusionは周期360へ上げる。合計hardは 4,799 + 4,012 * 361 = 1,453,131。1,485 + 1,453,131 = 1,454,616。materialとliabilityは原時計のhard超過分3,002を足し、1,485 + 1,456,133 = 1,457,618。予約キーの1,457,629は資金期限であり、このhardではない。マーカー暦が実際に要求するのは単位361以上、inclusion・filing・noticeが周期360以上であることだけで、6,872 DAAのdata期間を約181倍する必要はない。ただしこの長い時計は既にgenesisの合意パラメータと先行Claimの署名期限に入っている。ここで式を戻すと既存DBの再生と先行契約が別プロファイルになる。今回の検証ビルドではこの式を変えず、先行期限を維持したまま第2 Claimの受付へ進む。

2026-12-06　型検査と対象回帰。`cargo test --locked -p kaspa-consensus-core --lib` は HEAD `e871dd3ea09f7ed55d0462391cbeb045df4e9673` を期待commitにして実行した。作業ツリーは未commitの差分を含む。`live_phase_zero_assignment_admits_the_same_rate_on_phase_one` を含む11件は各1 passed、失敗0。初回の試験コンパイルは `candidate_carriage` の試験が兄弟モジュールを `super` で参照して失敗し、`super::super` に直したあとの再実行である。`cargo check --locked -p kaspa-consensus --tests` は、templateのタグ参照を8 byteの値にしてから成功した。exit 0、dev profile、1m10s。`cargo build --locked --release -p kaspad --bin kaspad --timings` は exit 0、13m59s。成果物 `target/release/kaspad` の SHA256 は `2f8ccb49e5b6b99c790e67aa8f96734d4070614c2896d0a10a901c3bcc4034d7`。このバイナリは `--print-paid-devnet-genesis` を持たない。4ノードの起動入口 `misaka-rfc12-private-node` を `--features private-integration-config` で release した。exit 0、12m21s。SHA256 は `1cd4c88bba3cb1240d77b4fc06a99a9a5b9db43f56fb5e46d165fc76ac38de94`。`--print-paid-devnet-genesis` の consensusParamsId は `ac6dc59b62a722e139aae09801d998d2a0bb299854213fc230afe8bb50107322`、schedule は `c572b29d820b48e0fa8c36fe7bb11ce77ef442306de1ee52a66d195a431b6e92` で、既存devnetのcheckpointと一致する。時計は hard 1453131、単位361、幅180、周期2。4ノードを既存DBでこのバイナリから起動した。4ノードともRPCのconsensusParamsIdとscheduleが一致し、選択sinkは `47d8a5d0abee92be2f452b670c5f0e97c24e93afc651e1599e098821e69de04cd51c937bcc716f4c4bd32d53af5e87d3c21c082e60cc55e133372c99e2ab1eff`、virtual DAA 1820で、checkpoint-3641と同じである。選択tipの状態carriageは4ノードとも state root `4758635c16acd236056318b2fc7ecfdc1827d1f4f9928ddc87e3180c6d78c752e8f8fa8d23e175aed5cb486aa709a1e9a7c7bae9babbf5451f3dd4df4d08a57f`、389,398 byte、header DAA 1820、blue 3641。node-1のcarriageには先行Claimの行が各1件ある。`G14CLK01` は accepted 1485、notice 5275、hard 1454616、materialとliability 1457618。`G14SVEC1` と `G14VCLM1` は close 1480、hard 1454616、compute 92061、transient 200460、verification 45785376306。`G14TRCL5` と `G14TRSV5` は期限 1457629、turn `(2, 0, 180)`。`G14SSLT1` はそのClaimを指し、`G14HARD1` は 1454616。第2 Claimの受付は未実施。`misaka` を `--features paid-devnet` で debug ビルドし、exit 0、8m00s。既存の登録要求（parent は sink `47d8a5d0…b1eff`、preparation `b4344c4f…90a60e`）に対する `register-paid-hex64` は、Court容量の前に `paid HEX64 registration differs from the registered decoder or funded terms` で終了した。exit 1。台帳への提出はしていない。decoderの `max_new_tokens` は2で、保存要求の decode limit 1 と max leaves 98 は全文decodeの必要量に足りなかった。decode limit 2、max leaves 99 にした要求で `register-paid-hex64` は exit 0。registration key `2c30b8be70529634340379a5409429591e15e9e1fe5c4c9d744c0cbbc655824444fec3bc868633dd`。需要は compute 92061、transient 200460、verification 45785376306。受付時の残余容量は compute 189555、transient 250891、verification 137344553588。Court bucket は既存予約1、上限10。これはCLI事前検査であり、EXEC closeの台帳受付、Original、Final、PALW受賞は未実施。

2026-12-06　停止原因はCourtの合意受付ではなく、再起動時に可変クロックが付いていなかったことだった。`misaka-rfc12-private-node` を `--features private-integration-config,private-integration-clock` で release した。exit 0、13m58s。SHA256 は `a8096738041207cfbe89bcb558c92b38b5bfdc2f405b96ffbad311e97d412fed`。型検査、11件の回帰、それ以前のreleaseは再実行していない。`start_four.py` は `variable-clock/origin.json` と `clock.json` があるとき、4ノードへ `KASPA_TEST_CLOCK_ISOLATED=1`、`MISAKA_PAID_DEVNET_CLOCK`、`MISAKA_PAID_DEVNET_CLOCK_FROM_MS`、heartbeat permit、nonceディレクトリを渡す。保存クロックは選択tipのtimestamp `1796714275528` より229ms遅れていたので、再起動前にそのtimestampへ合わせた。OS時刻、既存header、DAA、時刻検査は変えていない。4ノードのRPC identityは一致し、仮想時刻は壁時計より先行した。選択tipの次heartbeat slotは120秒先で、約48時間の壁時計待ちには戻らなかった。登録キー `2c30b8be70529634340379a5409429591e15e9e1fe5c4c9d744c0cbbc655824444fec3bc868633dd61d9e2ae9c0281e151f49ebbbc4718dc716c3fd29e13a1d9` の既存packetは、期限 `deadline_exclusive` 1454968、quote deadline 1457969、親 `47d8a5d0…b1eff`、5つの未使用資金入力、再提出で同じ5つのtransaction idを返し、作り直していない。Metal heartbeat scannerを同じクロックのnonceディレクトリに対して起動した。4ノードの選択枝はブロック `7c175034961d6680443d7705ddb3813e85fe6bd2e91f7f7f38a4c33c89a81b11916087eb99b708370f673cfe00ac50f9273abbf5685e8caecf17051d2bc96093`、親は元のsink、header DAA 1820、blue 3642、virtual DAA 1821、timestamp `1796714531111`、algo 8。state root は4ノードとも `b8a8bf3e0b0b112cf6e9264d12b0562c1f1a46836bb0cef1b89a2c37ac668fff51bbc43b92e51c1fef1d6b6ac2922a5ada9a26868b95fd4ae812d34bf41a6689`。ブロックは `TB1EXC01`、`TB1PAY01` 3件、`FOW1MP01` を含み、coinbase extraは64 byteで `d80d40e5…` から始まる。証跡は `../mac-devnet-v5/paid-close-second-shared-funded-packet-included.json`。選択状態の `G14CLK01`、`G14SVEC1`、`G14VCLM1`、`G14TRCL5`、`G14TRSV5`、`G14SSLT1`、`G14HARD1`、`G14MBYT1` は各1件のままで、先行Claimの行は残っている。第2 Claimのservice vectorは増えていない。Originalの既存手順は、先行のsupplier response入力が `G14SOWN2` として残っているため同じ入力を再利用できない。先行lotを維持する `fund_next_supplier_inputs.py` の追加入力はまだ無い。Original、G14、Final、PALW受賞、Ticket消費は未実施。

2026-12-06　先行supplier lotを残したまま、`fund_next_supplier_inputs.py` で応答出力を2件追加した。1件目はblue 3644、2件目はblue 3645に収まり、`four-node-next-supplier-response-inputs.json` を4台の選択枝で確認した。この入力で `paid-hex64` のmineを実行すると、推論の前に `missing selected EXEC certificate` で終了した。参照は `tb1_certified_exec`。closeブロック `7c175034…96093` は4ノードの選択枝に残っているが、証明書は無い。heartbeat permitは仮想DAAを1つ先にずらして置き、次のslotがquote期限へ進まないようにしてある。現在の4ノード選択sinkは `bbd4181af4d8737dd20dc7c6b3f355453a2a4d186691f59ab784495e303b54d6d954af864e06939d560e4287c59811fe60ec78da54cf838e711dc5743b5b89b2`、virtual DAA 1822、blue 3645、state root `d974acb48e96a185f66e07f0053c1f48dce4a9e6b589b77a1ec3895fd3abb657d8d7367fefe862815abf2558fd17597ad105ac8d291cdb29250b48e3e5a76854`。G14、Final、PALW受賞、Ticket消費は未実施。

2026-12-06　可変クロックで選択枝を header DAA 1823、blue 3647、sink `e8ef0f6ccc5923b56024ef675175b2f32a03c3e36d76743dcbb27314fe4a9d437cefb16af4c5b22f4585fffc2ca1e029abb36af7c2c4328b07a995a61249aa23` まで進めた。4ノードの選択状態には第2 Claimの行が増えている。`G14SVEC1` と `G14TRSV5` は各2件、`G14MBYT1` は2件、`TB1/exec-hex64/` は2件、close `7c175034…96093` の receipt キーは1件ある。証明書キーは0件。node-1のjournalは同じ時刻に `TB1SFR01` の freeze certificate packet を書いた。未使用のgeneration-2手数料 `44716b04…8705fe:0` で `fund-tb1-release --stage freeze --purpose EXEC` を実行すると、`successor release outside the published interval` で拒否した。選択状態に残る mining round は close blue 3642、release DAA 1823、deadline 1828 である。公開検査 `resolve_release` はこのDAAをその公開区間に含めていない。Original、G14、Final、PALW受賞、Ticket消費は未実施。heartbeat permitは仮想DAA 1824に置き、tipを1823に止めている。

2026-12-06　公開区間は選択状態の親DAAで見る。header DAA 1823のtipでは親が1822のため区間外だった。1ブロック進めた親DAA 1823で、generation-2の手数料をnode-2のready-fee.seedで署名し、4ノードの選択枝へ順に収めた。freeze `TB1SFR01` は blue 3649、release batch `TB1REL03` は blue 3651、証明書 `TB1CRT01` は blue 3652、transaction `d4948eb39532ce6dc64d69c46e26b859dff96f0584155738746a007d0410070a4353ddb41a89f3e2cc4ccab8ecfd2b5dfd67d121e8ff2cf4a94a38c38009e6ac`。次のblue 3653で receipt キーと証明書キーが各1件になった。`paid-hex64` のmineは `QF1 Original arrived at or after PANEL close` で終了した。PANEL close blue は3654で、証明書が見える状態の次の子はblue 3654になる。Original、G14、Final、PALW受賞、Ticket消費は未実施。tipは `ce372085721d55bbbe635c987d3fec8605eb16cd3f9fbd81b0baf640dd31fa49323768d05ea43c4dffeca373fa1191b1ec02e6391c9e419363b5394a227d1219`、header DAA 1826、blue 3653。
