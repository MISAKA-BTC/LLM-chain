# RFC-0011 — G14・公開Courtによる合意credit

- 文書区分：**DESIGN_SPECIFICATION**

- 改定日　2026-11-27。DESIGN_SPECIFICATION、採択済み。公開有効化はRFC-0020による。
- 判断理由は[ADR-0011](../adr/0011-independent-gate-c-certification.md)、Finalの遷移は[RFC-0009](0009-court-and-claim-final.md)に従う。

<a id="gc2-72h"></a>

## 最小検証GC2の72時間版（2027-01-01 正式採択・未発効）

[設計原則](../PRINCIPLES.md#gc2-72h)に従い、新規Genesisで明示する契約版を全網共通とする。登録時に網・Genesis・契約版、実行規則、公開時計と窓幅、供給・責任上限、Work評価条件を既存の署名対象とprofile commitmentに束縛する。旧版と区別できるID・符号化・試験ベクトルを発効前に固定する。版不明、旧署名・旧終端receiptの流用、ローカル設定による短縮・降格を拒否する。

| 選択履歴の事実 | 効果 |
|---|---|
| 元Ticketの自然当選、同一Originalに対する適格なG14と独立Gate Cの一致二承認、既存のFinal条件成立 | 両席の規範実行・CCU・署名・原期限・独立性・一回性を検査して通常Finalを記録できる。元の受賞・拘束条件を維持し、公開窓の終了をFinalの条件に加えない。 |
| [実供給開始](0009-court-and-claim-final.md#gc2-72h)と正規Finalの両方を確認 | [暫定Work](0015-dag-blocks-and-settlement.md#gc2-72h)に一度だけ登録する。起点は供給開始の実受理位置に固定する。 |
| 適格な申立、未履行供給、認証欠落、依存取消 | 該当する寄与を保留する。単なる未認証の申告で他の仕事を止めない。取消・不成功は寄与ゼロとする。 |
| 公開窓満了かつ適時事件・供給義務等の阻却原因が解消し、元契約の成功条件が成立 | 認証済み終端を一回記録し、合意weightと後続確認Workへの寄与を許す。報酬発行・成熟・支出は別途判定する。 |

同一処理単位の有効な要求・反証・失効・依存取消を先に評価する。保留解除時は元の起点・原期限・責任・一意索引を再照合する。通常Final、6時間経過、沈黙だけでは確定しない。以下に出る6時間版の条件は元契約の解釈に残す。安全性には独立した検証者、正規資料を取得し期限内に反証する能動的な第三者、正規の包含機会が必要であり、期間延長だけで保証しない。

## 1. 安全性の前提

旧G14単独profileでは独立Gate Cを廃止する。G14の選出1席が指定された仕事を完全再実行し、元claimとassignmentに署名する。選出外を含む誰でも全FOW1 claimを発見し、同じモデル・入力・実行資料を取得して再実行し、公開Courtへ提出できる。Public Panelはこの経路を使う参加者の呼称で、登録資格・抽選・定足数を追加しない。

安全性には、不正claimごとに少なくとも一人の正直な監視者が実際に検査し、資料を取得するか供給違反を申し立て、元期限内に有効な要求・反証が包含されて裁定されることを仮定する。監視者の不在、取得不能、検閲、Court容量不足の下では不正を見逃し得る。署名や未告発の件数から監視の実施を推定しない。

## 2. Finalと反証

各Nodeは選択枝で元claim、選出1席の有効な完全再実行承認、資料公開と供給義務、元の異議期間の経過、全依存、Courtの終端を確認する。期間中、未解決case、未履行資料義務、成立した反証、取り消された依存では成功Finalを与えない。根拠を欠く異議には元の有界受付規則を使う。正当な単独反証は虚偽承認に優先する。BFTはモデルの採用・停止・廃止を担う。

Minerの不正とPanelの虚偽承認は、各人の署名・義務・違反証拠・責任lotに個別に結び付けて裁く。片方の有罪だけで他方をslashしない。選出外の立証者も、元証拠・identity・決定論的分配planの条件を満たせば受給できる。累計実回収額から40%をfloorした枠の増分を一度だけ割り当て、残差をburnする。通常のPanel役務5%は別原資とする。

## 3. 合意・決済・保存

producer、validator、RPC、再起動・IBDは受付時profileと同じ選択親から仕事の適格性を導く。新profileでは上記の成功Final、当該効果が要する成熟・当選・未消費権利・依存・予算を検査する。独立抽選、attestation、SecurityCertified行を要求または合成しない。fork choiceのsafe weight・safe frontier、immature/live量の区分、rule E、EXEC credit、受賞・発行、settlement depthとsettled anchorに適用する。保留中の仕事から成功creditを先取りしない。受賞の選択と報酬UTXOの決済はそれぞれの原条件を満たす。heartbeatによる時計の進行だけでfrontierを進めない。

未決Court、資料供給・責任の元期限、依存、未消費権利、既受理の署名、reorg用の差分を保存する。pruned importは受付世代、Finalの根拠と未解決義務を検査し、巻き戻しで同じ元期限と残高を復元する。

### 3.1 G14成功Finalの認証済みアンカー（2026-12-05 採択、公開未有効化）

新契約の正規G14成功Finalは、選択枝上の元claim・attempt・workの一回帰属と同じ原子遷移で、発効済みの通常ネットワークでも認証済みアンカーに一度だけ計上する。初回はFinal受理位置と元契約版を保持する。G14票、複製、同一workの再掲、判定の再取得、heartbeatから加算しない。元Finalの基準値は自分を除いた後続のみを数えられるよう、計上後に保存する。

`settled_attempt_finals` の認証イベント、DAA ring、元Final位置を選択枝の差分に含める。旧契約の二時計・席の成熟・Bond判定などが新規イベントを誤って利用しないよう、旧consumerへ渡す旧アンカーの投影を維持する。新経済consumerは総カウンター差だけで判定せず、対象受賞より後の新契約の認証行を参照する。元の事後Courtの申立期間終了、未決義務・有罪・依存取消がないことを確認した行を成熟用に利用する。未終端の認証は記録し、不可逆な決済やDAGのsafe frontierへ先に寄与させない。この区別は、取り消された行を総カウンターから単純に減算して別の基準値まで変更することを防ぐ。

後続認証の記録、適格状態、集約値、後続の対象位置は一つの正規状態としてreplay・undo/redo・restart・archival/pruned IBDで一致させる。保持範囲は未成熟受賞・未決義務が参照する最古位置以上とし、圧縮時も対象位置より後の有効件数を決定論的に再構成できることを要する。

## 4. 移行と公開判定

新規則の開始点・network・profile版を明示し、claim受付時に固定する。開始前のclaim、既存Gate C抽選・署名・認証、成立報酬、検証lot、元期限は旧契約で完結する。現在時刻で既存claimを新規則に移さない。旧wire tagを再定義しない。移行未実装のノードで認証フラグを切って新profileの成功としない。

公開前に各FOW1経路で、正常な仕事、選出外監視者によるMinerと虚偽承認Panelの反証、資料不供給、期限境界、重複提出、旧新claimの同居を通常入口から試験する。無効claimのweight・EXEC・報酬・frontierへの寄与がゼロであること、有効claimがGate C票なしで進むこと、ArchivalとPrunedのIBD・再起動・reorg後のroot・責任・UTXO一致を照合する。1 BPSと平均600秒は測定対象で、異議期間を短縮する条件に使わない。

## 5. 後発反証の条件付き保証

対象claimごとに、認証された有界局所反証の存在、実際に活動する正直な監視者、資料取得または帰責可能な不供給、期限内の包含・処理、正しいcheckerと状態遷移、回収までの担保拘束を仮定する。公開前に、局所違反の存在から提出資格、期限・容量、個人署名と責任lot、実回収と一回決済までの各含意を、対象profileについて示す。資料不供給しか立証できない場合の裁定対象は対応する供給契約に限る。

もう一つの必須条件は不可逆な利益の防止である。初回申立可能期間、適格な係争・未履行義務、成立反証の各状態で、対象claimから生じる不可逆な合意weight、EXEC credit、確定報酬、safe・settled frontierへの寄与を各consumerでゼロにする。2026-12-05採択の契約では、正常な事後申立期間中に限り、選択枝に可逆なTicket消費と拘束出力を許す。その条件はRFC-0015 §11に従う。正常claim、独立した別claim、旧世代を対照に、同一処理単位の反証優先をproducer・validator・RPCで照合する。

## GC2新規契約

この節の選出・受付・期限・会計の規則は、従来のGC2契約に適用する。採択後の版付き新規契約は[最小検証GC2の規則](#最小検証gc2の新規契約2026-12-09採択)に従う。

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

G14は選出1席の完全再実行で通常の即時PALW生成と拘束出力へ進む。共通Panel登録は両役務を必須とし、同一ClaimのMiner・元G14担当を除く別のGate C担当の認証だけがGC2合意creditを発生させる。既存profileの独立Gate C廃止や2026-12-05のG14アンカーは受付時契約の規則であり、GC2の後続認証へ読み替えない。共通登録は[RFC-0008](0008-g14-panel-and-verification.md#gc2新規契約)に従う。

### GC2 隔離版の通常入力と認証境界

全体profileはRFC-0020の独立raw manifestにより固定する。WorkContext.protocol_profile、header contract_id、Gate C証明のprofileには同じ全体IDを使う。TB1 dealerの限定profile IDは別のscopeとして保持し、全体manifestに含まれる元descriptorから一方向に導出・照合する。旧dealer行のIDや署名を全体profileへ書き換えない。

WorkContextはRFC-0004の全フィールドをBorsh固定順でencodeし、domain `MISAKA/PALW/GC2/work-context/v1` のSHA3-512へ入力する。EXEC入力seedは `MISAKA/PALW/GC2/exec-input/v1` と認証済みEXEC値・ExecutionContextID、AttemptContextKeyは `MISAKA/PALW/GC2/attempt/v1` とExecutionContextID・そのseedから導出する。隔離入力写像v1は事前commit済みの相異なる256 tokenの対応表で64 seed bytesを64 tokenへ写し、commit済みpromptの前へ置く。各tokenは語彙内、合計位置数は元resource envelope内とし、全64 bytesを実計算に消費する。

新規登録は `MISAKA/PALW/GC2/exec-registration/v1`、元HEX64 contract長:u32LE、元contractのexact bytes、RegistrationTerms(version:u16と10個のHash64)の順で包み、全体bytesのregistration keyを専用 `MISAKA/PALW/GC2/exec-registration-signature/v1` domainでownerが署名する。旧signatureを再利用しない。raw termsに全体profileと意味commitmentを置くが、外側registration ID、将来のclose hash、anchor state/order、slot keyは自身の前画像に置かない。original_contractは `MISAKA/PALW/GC2/original-contract/v1` と全体profile・元contractのregistration keyから導出する。実close、slot予約、受理済みSecurityParent childがcommitしたclose後stateからWorkContextを一方向に確定し、最初の正直EXEC share前に元モデル・入力・targetと事前原資/役務を照合する。旧Original/G14行、ローカル設定、後から作ったWorkContextからGC2登録を合成しない。

隔離のbyte alphabetはtoken 3..=258をbyte 0..=255へ順に対応させる。prompt IDは `MISAKA/PALW/GC2/prompt-root-and-count/v1` とBorsh(prompt_token_ids_root_v1, token_count:u32)へのSHA3-512とする。EXEC受付では署名済みjob root/countから照合し、runtimeは実job IDsから同じroot/countを再計算する。これにより本文が未搬送の受付で自由なprompt値を認めない。

既存Original/signature containerの32-byte欄には、新domain `MISAKA/PALW/GC2/container-attempt-label/v1` とcanonical AttemptContextKey[64]へのSHA3-256だけを用いる。この値は搬送用labelに限る。lookup、credit、一回性、seed、資格の権限keyは常にcanonical64とし、認証receiptの署名と検証はcanonical64・全Original body・実input rootを相互照合する。32-byte label一致だけで別canonical subjectを統合せず、GC2で旧QF1 attempt関数を呼ばない。header/wireの64-byte値や入力seedをprefix32へ切断しない。

Originalの通常受付では、認証済みWorkContextと正規EXEC、規範計算の四つの意味commitment、四Rootとcount、Ticket、元Original blockを結ぶ。元G14の選出1席の完全再実行承認を別に検証し、選択枝上のOriginal/G14 openingを保存する。このopeningのreceipt、Gate C選出、Gate C票は同一のExecutionContextID・SubjectIDへ結合する。保管行の存在だけを元登録・G14の検証に代用しない。

Gate C証明の有界搬送v1は `MSKGC2C1`、version:u16LE、全体profile[64]、Original[64]、frozen_selection[64]、seed_certificate[64]、票数:u16LE、各票のPanelID[64]とML-DSA-87署名4627 bytesの順とする。票はPanelIDのcanonical byte昇順とし、同じPanelの重複を拒否する。受信前にprofileのmax_certificate_bytesと最大席数を照合し、末尾余剰・未知版・不完全な署名を拒否する。

搬送が自己申告する資格、元本額、自由なrosterを採用しない。受信者はfrozen selectionから、元の共有Panel登録、role世代、適格元本、各位置の予約、保持契約、元期限、独立TB1証明を認証済み履歴で解決する。未取得はVerificationPendingとし、偽の空集合や旧registryへfallbackしない。採択したm=3f+1、q=2f+1を固定し、faults、人口、予約、責任額、再実行窓、証明件数/bytesの上限は独立manifestに必須とする。

同じ共通検証器の結果を二つの用途へ分ける。搬送包含に依存しない観測creditは、元anchor・WorkKey・Attemptの一回性から再構成する。経済receiptは選択親で元資格・予約を検証し、RFC-0009の既定8段階のCourt更新後に反証・FaultReceipt・元本・期限を再検査してから、その選択枝の原子的deltaへ書く。同batchの入金で過去の資格を補わない。ローカルgossip集合を台帳rootへ混入させない。

### GC2 攻撃者

攻撃者はMiner、元G14 Panel、複数鍵、複数operator、複数Bondを支配できる。偽Root探索、資料隠蔽、選択的公開、私的fork、正当な鍵による虚偽署名、申立妨害、反証者へのSybil還流を試みる。Gate C・TB1・モデルBFTの一部も支配し得る。

別鍵であることを別人である証明としない。既知の同一actor等の除外は、同一運営者の全排除を保証しない。

### GC2 必要な仮定

| 仮定 | 内容 | 破られた場合 |
|---|---|---|
| 暗号 | 署名偽造・hash衝突が実用上困難 | 認証・commitmentの根拠を失う |
| 計算契約 | canonicalな数値意味と局所checkerが正しい | 正常計算の誤拒否、共通バグによる誤認証が起き得る |
| Gate C | 各対象委員会について所定の故障席上限と応答条件を満たす | 虚偽認証または認証停止が起き得る |
| TB1 | 固定後乱数の秘匿性・偏り耐性・曝露履歴が維持される | 都合のよい選出・先行試行が可能になる |
| 仕事生成 | 認証可能な一意仕事を生成する能力・機会について、採択した正直側優位がある | 正しい計算だけを使う枝支配はGate Cだけでは防げない |
| ネットワーク | 定めた範囲で正直参加者が接続し、認証・資料・取引が伝播する | 分断中の即時の収束や全反証包含を保証しない |
| 履歴同期 | 有効な最近の信頼起点、または必要な歴史計算再検証がある | 古い鍵による偽の認証履歴を識別できない場合がある |
| 経済回収 | 適時の証拠包含・裁定・拘束中の回収が可能 | 全ての不正者からの回収は保証できない |

Gate Cを追加しても、正しい仕事を多数生成できる攻撃者のprivate mining、永続的なネットワーク隔離、全認証者の共謀を無条件には防げない。

GHOSTDAGの既存安全性結果は、その論文の仕事生成・通信遅延等のモデルに依存する。LLMの可変時間、batch、閾値認証遅延、履歴結合、別の選択式へ置き換えても同じ定理が自動適用されるとは扱わない。 [参考資料](https://www.avivz.net/pubs/2021/phantom_ghostdag.pdf)

### GC2 今回の保証目標

- Minerと元G14一席だけの共謀では、偽計算から新しい合意weightを作れない。
- 同じ認証仕事を別carrier・署名subset・枝へ転載しても、新しい履歴支持を作れない。
- 秘匿枝内の経過時間・heartbeat・無告発だけでは、Gate Cや認証仕事を生成できない。
- 公開反証の包含が妨害されても、それを理由に未認証計算へweightを先渡ししない。
- 正常Claimの生成を、無効・未完成の反証で無期限に止めない。
- 採択した容量・ネットワーク・故障条件の下で、事後Courtと実回収、正常成熟を再現できる。

### GC2 Gate Cの署名対象

~~~text
GateCAttestation {
    network_id, genesis_hash, profile,
    SubjectID, AttemptContextKey, WorkKey, ExecutionContextID,
    model_rule_runtime_hashes, four_roots_with_counts, ticket,
    selection_snapshot_root, selection_seed_certificate,
    assigned_positions, signer_key_and_role_generation,
    liability_lot_ids, retention_contract_hash,
    material_manifest_root, original_deadline_contract,
    verdict = FULL_REPLAY_MATCH
}
~~~

将来のcarrierを選ぶ署名、競合枝の取引順序を承認する署名、「このTicketは枝Bでのみ消費してよい」という消費ロックは含めない。支持する計算前の履歴は既にExecutionContextIDで固定されている。

Gate C署名者が二つの異なる正しいforkの仕事を検証すること自体は違反ではない。このため、Gate C閾値は台帳のcommon-prefixやfinalityを直接与えない。

### GC2 独立選出

1. 母集団は成熟した**共通Panelプール**とする。G14もGate Cも同じ登録台帳を使い、model登録者が指定した保有者集合やGate C専用参加者集合を使わない。
2. 対象Original、元G14承認、母集団snapshot、抽選方式、席数、閾値、費用・容量を固定する。
3. 固定後に、EXEC・G14 PANELとは別の秘密材料によるTB1のGate C乱数を公開する。
4. 資本比例の正規抽選で席を割り当てる。同じ公開済みPANEL seedの再hashを、未来の独立乱数と呼ばない。
5. **同一Claimの元G14担当をGate C承認数へ含めない。** 同一と認識できるMiner、元G14署名者のactor/operator等を除外する。ただし別名義の共謀は故障予算へ含める。別Claimでは同じPanelがG14担当にもGate C担当にもなれる。
6. 正規抽選は元Claimにつき一回。失敗、無応答、abortも期間内の試行枠を消費する。

Original、元G14承認、母集団、抽選weight、席数、閾値、費用・予約、抽選対象の全識別子は、Gate C用途の最初の正直share公開前に固定する。乱数certificateの完成時刻をこの境界に代用しない。

新しいGate C乱数の生成・搬送を、対象仕事自身が得る将来のweightに依存させない。bootstrap用の初期資金・TB1役務・搬送枠はgenesisまたは既に成立した先行状態から供給する。

### GC2 席と閾値

新profileの初期設計は、m = 3f + 1席、q = 2f + 1の肯定承認とする。隔離Devnetの機能試験例はm=4、q=3、f=1である。4台のNodeと4つの検証席は別概念であり、同じ運営者が管理する4台から実ネットワークの分散性を推定しない。

この閾値を採用する理由は、定めた故障席数の下での肯定認証・応答余力を明確にするためである。PBFTの値と同じであることだけを根拠に、台帳BFTの安全性を主張しない。 [参考資料](https://www.usenix.org/legacy/publications/library/proceedings/osdi99/full_papers/castro/castro_html/castro.html)

公開m、q、故障割合、最大並列Claim、想定期間、許容誤認証確率は未採択とする。値と評価が欠けるpublic profileは有効化しない。

例えば単純な復元抽選でα=25%、m=4、q=3なら、悪意席だけでqに達する確率は約5.08%/Claimとなる。この値は公開利用に十分という推奨ではなく、4席の機能試験値をそのまま公開安全性へ使えないことを示す仮定付きの例である。

- 席数を満たさない場合は認証待ちまたは期限内の不成立終端とし、qを下げない。
- 登録時に両役務を成立させる適格母集団・容量が不足すると分かる場合は、新規Claim受付を制限する。既受付後の故障でGate Cが不足しても、元G14担当をGate C票へ戻して補わない。
- 否定署名の多数決で有罪にしない。客観的な不一致には局所反証を使う。
- G14署名の複製、他のGate C席の結果コピー、抜取り検査を完全再実行の代替としない。
- 各署名者は正規経路で入力・model・runtime・TRACE資料を取得し、全計算を再現した後に一致署名を出す。

### GC2 Sybilと担保

抽選権は、snapshot時点の重複使用できない適格元本に比例させる。同じ総元本を複数鍵へ分割しても、総選出確率・最大授権量が増えない方式とする。

同じBondが複数の抽選位置を得た場合、位置の重複度はそのまま故障席数へ含める。必要lotは各位置の責任額の合計を予約する。署名1個で複数位置を表現しても、責任だけ1席へ圧縮しない。

Panel登録者はepochごとに、G14とGate Cの両役務を含む役務枠と元本枠を事前拘束する。割当可能容量をsnapshotへ含め、割当順序を合意上の順序で固定する。抽選後に資金不足だから別人へ引き直す方式を禁止する。同じPanel BondのG14責任とGate C責任を合算し、Miner・TB1・MAD2等と元本を共有する場合も、共有元本台帳で重複を控除する。

### GC2 多数Claimによる委員会探索

資本比例の復元抽選、抽選前に固定された悪意資本割合α、正直席が不正計算に署名しないという単純モデルでは、

\[
\varepsilon_{\mathrm{claim}}
= \Pr[\operatorname{Bin}(m,\alpha)\ge q]
\]

を虚偽認証確率の評価に使える。期間内の認証試行数Lについては、

\[
\Pr[\text{少なくとも一件の虚偽認証}]
\le \min(1,L\varepsilon_{\mathrm{claim}})
\]

も報告する。union boundはClaim間の独立性を要しないが、各Claimの確率上限を成立させる乱数・資本・適応的腐敗の仮定が必要である。

同じ委員会を複数Claimに共有する場合は、委員会侵害による総Claim数、総weight、責任総額、外部価値を一括評価する。署名不足による停止確率は、虚偽認証確率とは別に計測する。

αは、Miner/G14除外、成熟条件、役務容量、元本拘束を反映した**各Claimの実際の選出対象snapshot**に対する悪意weight比率とする。公開評価では期間内の最悪値を使う。容量制約により非復元抽選・条件付き抽選・別の割当分布を使う場合、上のBinomial式を流用せず、実際の分布を評価する。

### GC2 即時受賞、Gate C、経済成熟の状態機械

| 状態 | 条件 | 許される効果 |
|---|---|---|
| REGISTERED | 正規登録、資金・役務予約、EXEC前固定 | 有限の計算・搬送機会 |
| ORIGINAL_ACCEPTED | 正規Original、Ticket、署名、期限 | G14審査 |
| G14_ACCEPTED | 選出1席の正規承認、通常受賞条件 | 即時PALW生成、枝上のTicket一回消費、AwardLocked |
| GATE_C_PENDING | 独立抽選・再実行中 | 元責任を維持。安全性creditは0 |
| GATE_C_CERTIFIED | q席の有効承認、元本・資料条件 | WorkKey一回の認証仕事credit。報酬は引き続き拘束 |
| NOT_CERTIFIED | 期限・資源・認証条件不成立 | creditは0。不成功終端は元会計に従う |
| CERTIFIED_UNSETTLED | 計算認証は有効だが、経済公開・精算条件が未成立 | 正しい仕事の認証を経済都合で取り消さず、成功報酬は未成熟のまま |
| AUDIT_CLOSED | 適時Court・資料義務の処理完了 | [RFC-0015のGC2規範](0015-dag-blocks-and-settlement.md#gc2新規契約)の履歴確認と合わせて成熟判定 |
| MATURED | 全成熟述語が真、未使用receipt | 一回の正規決済・出力解放 |
| REFUTED | 客観的違反の裁定 | 対象lotから実回収、対象未成熟報酬の処分 |
| SAFETY_FAULT | Gate C認証と有効な計算反証の矛盾 | [RFC-0009のGC2規範](0009-court-and-claim-final.md#gc2新規契約)の安全性障害処理 |

G14_ACCEPTEDは新profileの論理状態名である。旧Finalの全ての意味を一括で書き換えない。実装では旧Final処理との対応表を用意し、Court終端と区別する。

Gate Cの成立に長いCourt期間の経過は要求しない。ただし、元Claimの有効な完全反証が既に検証されている場合に、そのClaimを正常認証として進めない。

未完成の分割提出は有罪ではない。G14とGate Cの通常検証は継続できる。成熟・Bond解除への影響は、元契約が予約した有限保全に限定する。

Gate C不成立は計算不正の証明ではない。無応答や資料取得失敗だけでMiner・Panelの元本をSlashしない。


### Isolated GC2 native Original source and G14 binding

The isolated v3 profile retains the complete legacy `TB1ORG01` prefix and Claim
preimage. For the isolated `MSKGC201` profile, a first new GC2 Original requires
`MSKGC2O2 | OriginalBinding(322 B) | ML-DSA-87 signature(4627 B) | u32LE count | count * u32LE token IDs`.
Its exact suffix size is `4961 + 4 * count` bytes. The count and token root must
open the original signed registration, and every ID must fit that registered
runtime vocabulary. O1 (`MSKGC2O1`, 4957 bytes) remains a bounded historical wire
reader only and cannot substitute for a first O2 admission. Legacy registrations
reject either suffix. The new signature uses
`MISAKA/PALW/GC2/original-binding-signature/v1` and binds the full 512-bit
execution context, attempt, numerical work key, Claim, and all four counts,
roots and Ticket. The old signature remains mandatory. The SHA3-256 container
label is rederived from the full attempt and is never used as GC2 authority.

First admission requires the opaque authenticated runtime/anchor input. That
same native Original transaction retains `gc2/original-source/v1/{Claim}`;
replaying an already selected source rechecks the immutable full terms,
canonical attempt, numerical work key, legacy Claim preimage, R row, source
EXEC close, registration, slot and funding reference. Its optional forfeiture
authority was fixed by the new signed contract at Original admission and cannot
be attached to an earlier R or L. The source row has no dynamic allocation;
its exact Borsh sizes are 2364 bytes without forfeiture and 2500 with it.
The scanner rejects unallocated shapes before decoding. The finite authority
read set is six rows with a conservative 5658-byte ceiling.

Only the ordinary native single-attestor G14 approval creates the GC2 selected
Original opening. Its approval digest uses
`MISAKA/PALW/GC2/native-g14-approval/v1` over full profile, execution context,
subject, accepted PANEL certificate, duty and the single selected actor.
The accepting block remains separately recorded; signature encodings and the
approval carrier location are excluded from this digest. Restore checks
the source, native R/A/D rows and this exact digest together. The existing
Original opening bytes remain unchanged. A decoded full protocol row must also
match the independently installed local profile and the checkpoint activation
point before startup/import can expose the state.


### T12 isolated GC2: historical observation and the live window

The authenticated frozen assignment, original replay interval, role generations,
resource reservations, and the complete positive threshold determine a global
certificate's cryptographic validity. The receiving node's current DAA is not an
input to that historical observation predicate. Restoring the same complete
certificate and historical assignment produces the same observation after the
original interval has closed. Implementations must use the separate historical
verification API; substituting a fabricated in-window time into a live API is
forbidden.

An honest attestor creates a new positive replay signature only while the actual
local consensus DAA lies in the original half-open replay interval. The public
message-construction API requires that DAA and rejects requests outside the
interval. A signature binds the interval but does not cryptographically prove
when it was produced. The protocol does not claim a signature timestamp proof.

Economic application on the selected SecurityParent branch remains separately
conditioned on the real effect DAA and all frozen liabilities. Late observation
never extends expiry, revives a released reservation, changes the original
contract, or grants an out-of-window economic effect. Archive persistence accepts
only the exact bounded wire frame together with its matching opaque historical
verification; generic deserialization never constructs that authority. On restore
the node re-resolves the historical assignment and re-verifies the raw frame.


### T12 isolated GC2: bounded O2 input and producer proposals

The O2 reader checks the exact wire length and signed token count before allocating
any token vector. It computes the existing tiled prompt root with a bounded
frontier over borrowed IDs, then checks the registered vocabulary and input
geometry. The runtime consumes all 64 seed bytes as the fixed byte-token prefix
plus these exact original job IDs. Its new-domain owner signature commits the
full canonical attempt, context, work key and complete Original body/input root.
The 32-byte compatibility label cannot open an input, identify credit or merge
different full-width attempts. Original, reference, producer consent and funded
supplier remain one ordinary atomic four-transaction selection.

The complete O2 suffix belongs to the Original payload for compute/transient
Mass. The new GC2 service vector additionally charges its exact canonical wire
byte count to verification units, using the existing independent-witness hash
stream byte accounting convention. Legacy service vectors are unchanged. Actual
retained block sizes must still fit the original signed source-body cap; no
registration, service cap, reservation or expiry is enlarged after signing.

A public native RPC may return a versioned, exact-size work-context proposal
pinned to profile, genesis, selected header/state point/root/clocks, close,
accepted child, registration, slot, reservation and original expiry. An ordinary
worker rechecks all of those pins and derives candidate full-width input from
its verified model/decoder openings. This proposal and `ProposedInput` grant no
certification, accepted-link, reward or economic authority. There is no conversion
to an authenticated `DerivedInput` or `VerifiedOriginalInput`. The Node producer
and normal admission independently reconstruct the actual close, post-close
state and strictly restored accepted-child link, then derive and check input,
owner signatures and all four carrier conditions again. Producer packet checking
uses no fabricated block identity; normal admission binds only the actual block.
A changed selected context causes a fresh proposal or a typed stop.


### T12 隔離 GC2: Final の正規 attempt 所有権

新 GC2 Original の Final 一回性は、認証済み immutable Original source から再計算された
64 byte canonical attempt を key とする `gc2/final-attempt/v1/` 行で記録する。値は
`(claim_id: Hash64, final_subject_id: Hash64)` の固定 128 byte とし、同一状態内の
Original source、canonical numerical work の既存 full-width W 行、Final receipt と一致させる。
この行と W/Final の行は同じ native journal で適用・巻戻しする。

旧 32 byte container label の T 行は旧契約だけに用いる。GC2 の Final、award、funding、
permit、保持材解放の読者は claim から元 source を確認して完全長の index を読む。
label は元 source への整合チェックに限り、lookup・一回性・credit の権限にはしない。
既存 label と一致する旧 T 行が存在しても GC2 Final の許可・拒否を決めない。
GC2 行の欠落・不一致を旧 T 行で補完しない。


新 GC2 の reward settlement 一回性も full-width attempt を使い、
`gc2/consumed-attempt/v1/<canonical_attempt>` の固定 `(claim,work_key)` 行を
通常 award の同一 journal に保存する。MOE3 と private MOE2 はこの行を共有し、
新 GC2 について旧 `MOE3a` / private 32 byte attempt map を権限として読書きしない。
旧契約の map、claim 及び work の既存保存形式は維持する。native source が壊れている
場合は別の形式に戻らず拒否・保留し、履歴復元は同じ full-width 所有関係を再照合する。


### GC2 隔離版の最初の share と prospective FreezeConsent

独立 Gate C の最初の乱数公開を、その仕事自身の将来の GC2 confirmation に依存させない。旧 TB1 の finalized(close) や TB1SFR01 を新規授権へ読み替えず、MSKGC201 の新規契約は専用の FreezeConsent v1 を用いる。これは資金を事前予約した独立 dealer 四鍵のうち三鍵が、同一 round の固定された割当に一度だけ同意する証明である。枝の順序・最終性・報酬成熟・外部払出しを承認するものではない。

声明は version:u16LE、全体 profile、限定 dealer profile、round、元 authorization、preparation block、qualified material root、Original block、G14 block、FrozenSelectionID、selection policy、close block、SecurityParent、freeze_id の十三 Hash64、元 release_from_daa と deadline_exclusive_daa の二 u64LE で固定850 bytes とする。専用 domain `MISAKA/PALW/GC2/TB1/freeze-consent/v1` とこの Borsh 声明への SHA3-512 を ML-DSA-87 で署名する。証明は `GC2FRZ01`、声明、exact三票（seat:u8 と4627-byte署名）の順で14742 bytes。seatは0..3の相異なる値を昇順とし、未知版・過不足・余剰bytes・別声明・旧 domain 署名を拒否する。

正直 dealer は受理済み native 履歴と新資金同意を独立に確認し、実際の現在 DAA が元 release_from 未満のときだけ署名する。署名前に (全体profile, round) と exact声明を durable journal へ排他的に保存し、同じ round に別 close、別 assignment、別履歴への同意を出さない。失敗・再起動・reorg でもこの曝露拘束を消さず、同じ署名の再送だけを認める。四鍵中高々一鍵の Byzantine 故障と正直 journal の継続を仮定すると、三鍵 quorum 同士の交差には正直鍵が含まれ、同一 round の異なる freeze への二重授権を防ぐ。この仮定を ledger BFT finality の保証へ拡張しない。

native owner は close 後の専用証明 carrier の実受理本文を照合し、元 registration、Original/G14、全母集団、資格・責任予約、独立 qualified cut、全声明を再計算する。close→consent block は strict SecurityParent 履歴上にあり、実 header の DAA/blue 座標から閉鎖と受理の順序を確認する。最初の share は max(元 release_from の開始位置, consent の実受理位置+1) 以降、元 deadline 未満だけとする。復元・遅延観測では元の受理位置と全署名を再検証し、現在の到着 DAA で過去の証明の可否を変えない。署名された実時刻そのものを暗号的に証明したとは扱わない。

資金の新形式は `GC2DEAL2`、全体profile[64]、FreezeConsent version:u16LE=1、従来 FundingTerms exact bytes、四席それぞれ dealer・bond owner の二署名で37802 bytes とする。専用 `MISAKA/PALW/GC2/TB1/dealer-funding-consent/v2` は全体profile・版・FundingTerms・seat・両鍵を結ぶ。GC2DEAL1 の元 terms/record bytes は保持し、旧署名から新しい freeze 権限を作らない。正規新資金受付時だけ、元 transaction・acceptance block・profile・reservation・grant・payload commitment の固定394-byte追加行を同じ原子deltaへ保存する。この行は再認証用 opening であり、raw snapshot の存在だけで share 公開権限へ昇格させない。

Ready cut 後の preparation、close proposal と後続 FreezeConsent の三 carrier は元 funding の freeze stage に予約する。stage[4] の units>=3、payload>=14742、署名検証量>=3、新 funding 自体の admission payload>=37802 を必須とする。実 carrier Mass、I/O、transport、保持量・費用は共有 calendar から従来と同じ方法で引き当てる。容量不足を認めた profile の下で後から予約を拡張しない。旧 genesis と旧 Params/schedule の bytes は変更しない。


#### GC2搬送の段階別割当

[RFC-0014の選択枝共通マーカー予約](0014-exec-schedule-and-capacity.md#tb1gc2の選択枝共通マーカー予約)を採用した新規契約では、ディーラーの役務を段階別に、既存CourtとTB1のROLE・引継ぎを保護した後の空き枠へ割り当てる。各段階は元の署名対象の開始条件・排他的終了DAAと、先行段階の完了・最小包含間隔を満たす。現行の隔離候補を照会するときは、7段階の需要 `48 / 16 / 16 / 16 / 3 / 1 / 1`、合計101単位を用いる。この件数は当該候補の入力であり、新しい公開profileの設定値を定めるものではない。Ready後の準備、Original/G14の選出締切、FreezeConsent等はそれぞれ元の依存順と別のマーカー枠を維持する。

署名前の読み取り照会は、元の署名起点と予定する受付親で同一世代・同一の認可済み担当席が成立し、その権限範囲内に全段階が収まることを確認する。新規契約の署名は元の役務条件に加え、共有暦の版、予約起点と割当のcommitmentを結ぶ。資金受付時は実際の選択親で再計算し、署名済み割当と一致して全枠を確保できる場合に限り受理する。旧署名と旧予約は元契約で検証する。後継世代へ移す場合は、その世代の正規の担当席による新規契約として照会・認可する。reorg時の復元と期限内の追完・未成功終端はRFC-0014に従い、公開済みshareと署名ロックを継続して保持する。

#### Prospective GC2 native publication carriers and fees

The new GC2PLAN2/GC2DEAL2 service contract reserves at least three stage-4 units: actual preparation after the Ready cut, Original/G14 selection close, and the 3-of-4 freeze consent. These must all fit the original signed stage-4 window; no old budget gains extra units. The preparation cannot consume a stage-3 Ready unit after that stage has closed.

Each reference below is the exact 8-byte tag followed by full 64-byte identifiers in the stated order, with no trailing fields. It is carried by an ordinarily signed, paid lifecycle transaction and grants no authority by itself:

| Tag | Ordered fields |
| --- | --- |
| GC2PREP1 | dealer slot |
| GC2CLS01 | dealer slot, admitted Original claim, preparation block |
| GC2CRT01 | dealer slot, close block, actual release batch block, freeze consent block |

The native owner derives and checks the corresponding coinbase commitment. PREP/CLOSE/CONSENT/CERT use the validated own-candidate lane and store receipts at that actual block. Funding continues to use its actual accepting point and its accepted-transaction index to locate its source body. A release batch requires the signed, canonical distinct-holder 3-of-4 reconstructible quorum under the original prepared qualification. Prospective certificate validation uses the new freeze consent and original semantic branch/window, and does not require legacy finalized-head publication authority. Finalized economic settlement remains a separate gate.


### T12 isolated GC2: prospective common Panel enrollment codec

The `MSKGC2P1` enrollment explicitly consents to both the original G14 role and independent Gate C replay. It does not upgrade an old Panel enrollment or an old EXEC signature. The canonical packet is `tag[8] || terms[2974] || context_len:u32LE || original_signed_GC2_context || descriptor_len:u32LE || HEX64_descriptor || original_EXEC_signature[4627] || bond_owner_signature[4627] || worker_signature[4627]`. Thus the exact extent is `16871 + context_len + descriptor_len`. The descriptor opening is bounded to 65536 bytes and uses the registered layout/base/frame codec; context is bounded to the GC2 registration wrapper limit. Both counts and exact trailing extent are checked before heap allocation.

Terms version and role-generation are both one. The fixed terms bind full profile, original registration ID and EXEC slot, model, exact funding bond, worker verification key, explicit Gate C capital and separate G14 liability, original open/deadline/retention clocks, and the original resource-envelope digest. Owner and worker sign the same `MISAKA/PALW/GC2/common-panel-enrollment/v1` domain message, which includes these terms and the actual native bond-owner key. The original EXEC signature is independently verified; native admission reconstructs the registered runtime from the disclosed descriptor and class program. The packet alone grants no assignment, collateral, capacity or credit authority.

### T12 isolated GC2 prospective Panel P2

新規の隔離版2契約では、ownerとworkerが元の登録・EXEC slot、G14責任額、Gate C総元本Cに加え、Gate Cの引受位置数kに署名する。タグは `MSKGC2P2`、terms.versionは2、P1の固定terms末尾に `gate_c_positions:u16LE` を加える。固定termsは2976 bytes、固定packet部分は16873 bytes。署名domainは `MISAKA/PALW/GC2/common-panel-enrollment/v2`。登録ID・予約ID・役務scheduleもP2 domainに結ぶ。元のEXEC署名とP1登録はそれぞれ署名時の形式で検証する。

`1 ≤ k ≤ min(max_reservations_per_panel, max_positions)`、`C ≥ k × minimum_liability_per_position` を検査する。位置iは0起算で、元本額は `floor(C/k) + (i < C mod k)`。各位置に別々のlotを設け、署名済みのG14責任額は独立のlotに置く。EXEC前に各登録ごとにG14の完全再実行1回とGate Cの完全再実行k回を、元jobの実行量・採択済み料金・期限で共通資源台帳に予約する。原資・席・資源不足は受付時に判定し、抽選後の再抽選や未署名の元本補充を行わない。

The isolated P2 contract retains the union of verified positive signers and their assigned positions across equivalent C1 certificates actually included on the selected branch within the original signed replay window. Duplicate carriers and signer subsets preserve one credit and one charge per liable position. Gossip alone creates no economic liability. Original scope, selected assignment, independent seed, exact signed position and native lot must match. After an eligible ordinary computational refutation, append the individually proven Gate C debits in canonical PanelID and position order to Miner/G14 collection for the same filing. Allocate only the increment in floor(the original contract rate times cumulative actual recovery). Unsigned positions incur no debit. Release the remaining backing under the original deadlines and unresolved obligations. Prebook the bounded signer evidence, positions, recovery and distribution rows inside the original P2 EXEC stock. Transfer the permanently retained adverse-work allowance from the live booking in that same selected-state delta.

### 既存P2の通常見積りと有限後続Work

元のP2では、各登録slotの全enrollmentについてG14と引受positionの役務を計上する。通常quoteは、実EXEC foldが使う同じvalidatorと需要計算からfull replay数、資料・metadata保持量、service vector、hard/retention horizonを取得する。元仕事1件分だけの見積りをP2全体の受付可能量として返さない。既にP2需要に含まれるfault/evidence stockを重複加算しない。

担当母集団・position・独立性を検査できない見積りはpendingであり、complete populationを確認した見積りと区別する。必要な最小full replay数は選出人数・引受上限・同一ClaimでのG14除外から導き、現行例の定数9を別の規則として固定しない。元Claimと後続の各登録slotは別poolとして数え、同じ署名や資料予約を別Workの役務として再利用しない。

有限後続Workのquoteと署名前guardはRFC-0014の同一親合算を使う。必要な確認仕事量・深度、独立性、元期限、Courtの保持義務、成熟と一回決済を維持する。新規capacity descriptorは資格や経済条件を緩和せず、新しい資源・日程契約をどのunsigned後継から使うかをRFC-0020の境界に結び付ける。

### GC2の正常時にNodeが検証する内容

完全再実行は元のG14担当と独立したGate C担当の役務として検証する。Nodeの正常経路は、元Claim・四Root・署名domain・選出割当・定足数・期限・選択枝に束縛した証明書を検証する。証明書に全TRACEと共通モデル重みの搬送を要求しない。証明書以外の開示と取引を含む実搬送量はRFC-0014の予約に含める。Courtの局所反証、資料供給、署名者責任および安全性障害の規則を維持する。


### 隔離GC2PLAN6の条件付き予約と認証

署名元と受付親の双方で、隔離のTB1KEY05後継契約、同じ4席と権限を認証する。署名する上限はGC2の七段階ごとの単位数、①元slotのOriginal 1件、②そのOriginalを対象とするG14 1件である。各段階の資源・料金・期限、元の登録・所有者・位相・選択親を予約commitmentに含め、DEALの資金拘束時に元の条件を再検査する。署名時の単位数は利用可能回数の上限であり、将来の固定辺を割り当てない。過去のGC2PLAN4は従来の固定位置・符号化で元署名を検証する。 TB1KEY06の新規後継契約に接続する場合は、[RFC-0014の既定日程](0014-exec-schedule-and-capacity.md#tb1後継契約の既定日程と共有枠)を使い、引継ぎ・Original・G14・GC2の成立性を署名前に照合する。各carrierは元契約の上限・期限と先行段階の実受理に従う。

最初の段階はPLANとDEALの実受理および必要な交換完了後に開く。各後続段階は前段の実際の終了と署名済みの辺間隔を要する。空の随意段階では元の受付機会・未決の適格義務・実支払を確認し、選択枝に明示の終了を記録する。実際のOriginalには元のEXEC受理、推論、自然当選、元slotの照合が必要で、PANEL close前に受理する。G14にはそのClaimに対して選出された正規の1席、元PANELの受理と完全再実行を要する。両方が同じ選択枝でGC2 Closeに先行する。異なる役務が一つのブロックの同じマーカーを重複消費することはできない。

GC2PLAN6のCloseは有償の準備、同じ登録slotのOriginal・G14の受理後、署名済みの最終blueまでの実候補で検査する。独立Gate C再実行の凍結済み開始DAAには、そのCloseの実DAAと「元終了DAAから採択済み最大再実行幅を引いた値」の大きい方を用いる。終了DAA・Panelの個別引受期間・最大再実行幅を保持し、署名は実際の有償certificateが選択枝で確認された後に限る。隔離P2の最大再実行幅は640 DAAである。GC2PLAN4以前の再実行は同じ元署名のrelease-from DAAで開始する。

署名済み上限までに空きがある候補でだけ役務を消費する。期限までに不足した場合は元契約の未成功終端・資料保持・返還・責任条件を適用する。署名・資金拘束・当選・G14・Gate C・Final・支払は各々の実記録で判定し、選択枝が変われば受理・消費・終端を可逆差分で戻す。公開用profileの発効と実証は別途判定する。

## 最小検証GC2の新規契約（2026-12-09採択）

この節は版付きの新規契約に適用する。この版の符号化・profile ID・有効化境界を固定してから新規受付を開く。従来のGC2・P2の選出数、署名閾値、予約、期限、責任、会計、履歴検証は、従来版で受理した契約に適用する。

### 通常の検証と暫定承認

1. Minerは事前登録と正規EXECに従って実推論し、[RFC-0004](0004-fow1-execution-and-ticket.md#最小検証gc2との接続)で自然当選した元Ticketを持つOriginalを提出する。受理された各ClaimについてG14・独立Gate Cを割り当てる。以後の受賞まで同じ元Ticketを参照する。落選試行には再実行役務を割り当てない。
2. G14は対象モデルと実行仕様に適格な集合から1席を選び、完全再実行1回を行う。GC2は元Claimに対応する独立乱数と固定済み適格集合から別の1席を選び、独立に完全再実行1回を行う。Miner・G14・Gate Cは異なるoperatorとし、同一支配者の別鍵を独立席として数えない。資格、申告・観測できるoperatorの境界、元本、モデル取得能力を割当前に照合する。
3. 両席はそれぞれの役務domainで、元Original、WorkKey、実行契約、四Rootと再実行結果、選出位置を認証する。Nodeは結果が元のcommitmentと一致する有効な承認2件を確認し、暫定承認を記録する。Gate Cの承認定数1は、この版の再実行役務だけに適用する。TB1の乱数公開証明・ROLE引継ぎ、MAD2の署名定足数は元規則に従う。
4. 不一致がある間は暫定承認を認めず、適格な証拠はCourtへ渡せる。離脱・無応答は元期限と固定した候補順に従って自動交代する。交代回数と費用を事前に制限し、独立性を再照合する。候補不足・期限切れでは未成功として終端する。交代は元Ticket・乱数の引き直し、期限延長、異議回避に使わない。

この版の正常時の完全再実行は合計2回。Nodeは署名・割当・資料commitment・状態遷移を検査し、Courtでは認証された局所反証を決定論的に裁定する。署名は結果と責任を認証する。独立した再実行者・監視者、資料取得、期限内包含が成立する条件を安全性評価に記録する。一席化に旧P2の検出率や定足数の保証を流用しない。

暫定承認、公開反証受付、適時事件の裁定、経済成熟と支払いを別状態として保存する。公開反証は[RFC-0009](0009-court-and-claim-final.md#最小検証gc2の6時間公開反証)、決済と後続Workは[RFC-0015](0015-dag-blocks-and-settlement.md#最小検証gc2の暫定受賞と決済)に従う。

### 通常の2 replayでのCCU照合

[RFC-0013 §10](0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬)のprofileでは、G14と独立Gate Cは各自の通常の完全再実行で、同じ元Claimの推論と規範計数を照合し、計数事実とmeter版を役務承認に結ぶ。Nodeは両役務について、同じ計数事実への正規署名と自ら再計算したCCUとの完全一致を検査し、虚偽の値の過少・過大を問わず承認を拒否する。6時間の公開反証はCCU水増しや虚偽承認にも適用する。照合と帰責の規則は[RFC-0013 §10.4](0013-model-work-accounting.md#104-g14gate-cの虚偽ccu申告を拒否する規則)に従う。計数専用の再実行や役務委員会は追加しない。

### 最小検証GC2の元snapshot、native承認と確認起点

新規Job版2の候補snapshotは、review欄自身を除いた静的Job scope、元selected parent、元modelと数値実行rule、元review policy、MinerのBond・operator・既知支配成分、本人とJob ownerの鍵、元期限、および昇順の適格候補を固定する。候補には当時の登録世代、worker鍵、payout、両役務の能力、責任と料金capを含める。snapshotをJob全体の署名とoffer IDへ結び、EXEC登録のregistration-set commitmentも同じofferを指す。復元時に最新候補や現在のBond残高を使って元snapshotを作り直さない。

自然当選Original後の両抽選は、元Claim・Original・offer・snapshot・役務・実freeze clockをそれぞれのTB1 scopeに含める。全位相の有限境界とcertificate期限を元profileに固定し、既存EXEC/PANELの結果を独立Gate Cの公開証明として転用しない。Gate C候補から実G14の既知支配成分を除く。交代は元候補順と時間枠内で行い、追加乱数、期限延長又は旧責任のすり替えを行わない。

`MNRJOB02`、両役務の `MNRAPR02`、実allocationとlot、原署名と規範CCUの照合からnative二承認receiptを発行する。通常Finalはこの実receiptを参照し、元Ticket・Work・Attemptの一回消費を行う。旧PanelDraw、旧P2票又は定足数証明書を合成しない。役務の成立、供給開始と6時間終端、合意credit、貨幣の発行は別のreceiptである。

後続確認Workとして数えるのは、その仕事自身の公開窓と適時義務を終了した正のnative creditである。その仕事の貨幣成熟は条件に含めない。新規の貨幣発行前確認では、元仕事の実Finalを不変起点とし、後続WorkのEXEC anchorが同じFinalを含む受理済みnative状態を参照したことを検証する。元GC2のaccepted selected ancestry、子headerの親状態commitment、元profileのWork閾値と深度を使い、自己Workを除外し、同じWorkとAttemptを一回だけ加算する。深度は正のWorkを持つ異なるanchorの数とする。金額sourceや架空のAwardReceiptを先に作って起点を代用しない。

この確認の保存枠は、元の署名済みGC2成熟profileの最大progress/custodyから有界に導出し、Job受付時に全幅を確保する。実発行では選択親と状態root、元Final identity、自己certificate、確認Work列、正の合計と深度を同じ幅へ保存する。旧monetary Award起点と新Final起点は明示的に区別する。履歴探索のcursorは候補の手掛かりであり、別の親状態へ持ち越した場合も全Workとanchorを再検証する。元資料bulkを回収した後の復元でも、保存したnative元情報と一回性を照合する。

<a id="trace-replay"></a>

### 最小検証GC2の通常Finalと公開反証（2027-01-01 正式採択・未発効）

[再生成契約](0010-materials-and-funded-delivery.md#trace-replay)でも、正規G14と独立Gate Cがそれぞれ完全再実行し、同一の元仕事に対する二承認receiptと既存の一回性等を確認すれば、通常Finalの記録に公開窓の満了や全Nodeの資料取得完了を要求しない。通常Nodeが一致させるのは同じ選択履歴に対する合意判定である。

[72時間版](#gc2-72h)を含め通常Finalだけでは公開窓は開始しない。以下の時間値は旧6時間版に限る。両承認と元契約の実供給開始が選択枝で揃った起点から21,600秒が経過し、適時未決事件・未履行供給義務がなく、有効な反証等による失格がないことを確認して初めて合意weight・後続確認Workに算入できる。自然当選、経済成熟、ExecCredit、支払は各々の条件を維持する。再編で起点を失えば元の選択履歴に従い判定を戻す。

### 最小検証GC2のoperator本人登録と同一支配の履歴

新規共通Panel登録の `MNROPR02` は、`version:u16=2`、network、profile、review policy、元selected parent、前世代登録ID、generation、effective-from DAA、operator公開鍵とoperator ID、既存Bond、worker公開鍵、申告control group、昇順の `(model, numerical execution rule, ability commitment)`、両役務を表す `role_mask=3`、G14/Gate Cの各責任額とfee上限、active状態をBorsh順で含む。公開鍵はML-DSA-87の2592 bytes、末尾はoperator本人と既存native Bond鍵による各4627-byte署名とする。双方とも `tag || body` 全体を署名し、domainはそれぞれ `MISAKA/PALW/MinimalGC2/operator-consent/v2` と `MISAKA/PALW/MinimalGC2/operator-bond-consent/v2` に分ける。operator IDを既存BondのIDおよび開示operator公開鍵の規範IDに照合する。Bond owner署名だけではoperator本人の申告に代えない。

モデル列は既存 `PALW_MAX_CAPABLE_CLASSES=16` とnative Bondのモデル能力に従い、数値実行規則は登録モデルのTIR版・graph root・layout digestからNodeが再導出する。元profileの両役務責任額と、役割ごとの初期・交代fee上限の大きい方に一致する登録だけを受け付ける。単一登録の最大carrierは18090 bytesであり、実受理は通常の署名済み有償lifecycle搬送・Mass・native保存量の検査を通す。現在のactive登録数に加え、明示profileの `max_registered_operators` と `max_operator_registrations` で全operator数と更新履歴を有限に制限する。モデルごとの候補数 `max_candidates` と全登録履歴の上限は別に扱う。満杯時は新規登録を保留し、既知関係や未決責任の根拠を消して空きを作らない。

元profileの `operator_boundary_policy` は固定native規則IDに一致させる。IDは `MISAKA/PALW/MinimalGC2/operator-boundary/v2` domainと空tupleのBorsh符号化から規範digestで導出し、単なるnonzeroの任意IDを認めない。受理済みの全世代から、同一operator、同一Bond、operator/Bond/worker間で再使用した同一署名鍵、および本人署名済みの同一control groupを連結する。entity種別は別domainで符号化し、連結成分の最小node IDから規範control IDを導出する。active解除、鍵変更、group変更でも、同じ選択枝で既に認証した結合を消さない。新しい候補集合では最新のactive世代・元モデル能力・未拘束額を確認し、Minerと同じ成分を除く。同一成分の複数登録にはpanel ID昇順の最初の適格登録を一件だけ用い、候補全体もpanel ID昇順とする。これは認証できた関係の集約であり、非公開の共謀が存在しないという暗号的保証ではない。虚偽宣言への帰責には具体的な署名・所有権の客観的証拠を要し、モデルBFTへ追加の運営者選出権限を与えない。

元JobのsnapshotにはMinerのnative Bond鍵と実Job owner鍵を保持する。元Jobの署名で認証した両鍵の委任関係を同一支配の結合に加え、将来snapshotでも既知関係を消さない。復元時はsnapshot親までに受理された登録・世代・署名・当時の連結成分と照合し、後日の登録やBond残高で過去のsnapshotを変更しない。Bond解除後も元の認証済みMiner鍵を保持する。登録それ自体では両役務の責任額を引き当てない。自然当選後の実選出席だけを、既存BMR1のPanel/Gate C purposeとGc2G14/Gc2GateC dutyに結び、通常のcommitted balanceへ同じ原子差分で反映する。旧P1/P2の予約・元署名・期限・責任を新登録へ転用しない。


### 最小検証GC2の固定料金、実UTXO支払と通常入口

新規Job版2は候補snapshot、元親、Miner Bondとowner、profile、両役務policy、独立乱数規則に加え、専用 `fee_input`、総上限 `fee_maximum_sompi`、1入力2出力の `fee_envelope`、1支払い当たり通常tx費上限 `fee_transaction_maximum_sompi`、初期固定料金 `role_fee_sompi[2]`、交代固定料金 `replacement_fee_sompi[2]`、有限の `fee_finalization_daa` を全体署名へ含める。owner、元報酬Bond鍵、Original fee payerの3署名を別domainで照合し、第三署名者が専用fee payerも兼ねる。入力を省略したときに料金、締切又は資金を暗黙に採択しない。

固定料金と上限は別である。初期固定料金は正値で元初期cap以下、交代を許す場合の交代料金も正値で元交代cap以下とする。交代無しの場合だけ交代料金0を許す。候補は初期又は交代のいずれにも選出され得るため、operatorの引受上限は両capの大きい方以上を満たす。元Jobが全許容positionの固定額と最大2×(交代回数+1)件の通常tx費を収めることをchecked arithmeticで確認する。fee capの署名は任意の金額の支払指図ではなく、この範囲の元Job固定料金を受け入れる資格であり、実assignmentと成功署名を要する。

受付は実UTXOのunspent、額、payer script、coinbase成熟、既存native lock、同候補の消費を照合する。Bond、元報酬予約、Original搬送料、他Jobの専用入力と共有できない。十分な正のpayer changeを残せる額を要求し、実受理と同時に元inputを専用native lockへ結ぶ。単なる署名、残高申告又は上限をfunded/paidと表示しない。

`MNRFEE02` は元offer/claim、allocation、役割、初期又は交代の位置、source sequenceを指す。元役務の正当な完全再実行 `Matches` 署名を確認した後、その一件に限って元payerの通常署名取引を認める。入力は現在の専用head一つ、出力0はfreezeしたnative Bondのpayoutへ元固定料金ぴったり、出力1は同じpayerへの正確な正のchangeとする。通常script検証、正のtx費と元cap、実Mass、元envelopeを省略しない。worker鍵をpayoutへ置き換えない。無応答又は未成立の位置へ成功料金を発生させない。

実取引の選択枝での通常受理だけが一回debit receiptを作り、lockを次changeへ同じ差分で移す。署名・送信・見積りでは進めない。実成功は役割ごと最大一件で、二件の支払履歴を元Jobの固定長slotに保存する。終了後も未払の成功料金があれば同じ専用headを保持する。新成功が生じない終端で全既成立料金を払い終えた場合は、同じ未使用payer出力のlockを解除する。新たな返金mintや自動spendを作らない。

Fの確定、遅延支払権の保全、5%枠からの元payerへの一回精算、未使用分の不発行、Courtと後続Workを先行させる発行条件は [RFC-0016の固定料金精算](0016-position-market-and-rewards.md#最小検証gc2版2の固定役務料金と5枠の精算) に従う。虚偽署名の回収は元責任lotからの別契約であり、専用feeのlockだけからSlash又は強制支払権を導かない。

通常の照会は固定したselected blockに対し、operator preflight、候補freeze、役務fee quoteと未払一覧を返す。`palw minimal-operator` はoperator本人とBond owner、`palw sign-review-job` はJob owner・報酬Bond owner・payerを明示した鍵で署名し、署名前の元親・native所有者・候補snapshotを再照合する。署名済み通常carrierを排他的な新規ファイルへ保存し、明示 `--submit` の場合だけ送信する。保存・送信と実native受理を区別して表示する。`palw review-fee` と `palw pending-review-fees` は読み取り専用であり、実支払権又は署名を生成しない。無人payerは別の本人署名済み有限支払policyがある場合だけ、同じquote・普通署名・outbox・実receiptを使う。

## T13の条件付きUTXOとの接続（2026-12-29 設計採択・未発効）

[共通精算規則](0012-bonds-budgets-and-slashing.md#t13-conditional-utxo)を適用する。認証、後発反証、失権、成熟の判定は元の受付契約を使う。Finalだけで未成熟出力を消費できない。認証の撤回と支出の巻戻しは同じ選択履歴で検査する。
