# PALWの自律的な採掘・受賞経路に向けたRFC改訂方針

- 更新日：2026-12-06 JST
- 確認対象：添付 `LLM-chain-pre (3).zip`。ZIPのcommit表記は `88501446af6a73820979581c89bbf532aecb8577`。
- ZIP SHA-256：`ffbafd995cac2032655b7ecf6c43a283ec77af06d3345d517dc77ea6fe171427`。
- 文書区分：**最新添付の静的コード分析とRFC改訂提案。提案部分は未採択。** 既存RFCに採択済みと記された規則とは区別する。
- 作業範囲：ソース・RFC・ADR・保存された作業記録の読取りと本書の作成。実装、既存RFC・ADR、PLANS.mdは変更していない。コンパイル、試験、ノード操作、ブロック生成、署名、支出、配備は実施していない。
- 証拠の範囲：Mac Studioや4ノードへ接続していない。PLANS.mdの実行結果は添付に記録された結果であり、今回の独立再実行ではない。
- 出典の照合：主要38ファイルをZIP内原本とbyte単位で照合し、一致を確認した。

## 1. 結論

RFCで補うべき中心は、**元契約に基づく工程間の引渡し、工程全体が成立する日程、未完了処理の自律再開**である。

最新添付では、以前の「第2登録のCourt予約が増えない」「EXEC証明書がない」という状態から進んでいる。PLANS.md末尾は、2件目のservice vectorとEXEC証明書を記録している。その後の直接の拒否は `QF1 Original arrived at or after PANEL close` である。[C01]

コード上、CLIがヘッダーから認証して読む状態はその親の処理後状態であり、Originalの締切は次の候補ブロックのblue scoreで検査される。**証明書の包含、クライアントからの認証付き観測、実推論、Originalの包含は同じ瞬間ではない。** この余裕を日程に含める必要がある。[C02][C03][C04]

また、TB1 holder、share交換、batchとcertificateの公開、資料監視などの自動処理は既に存在する。RFC-0019にも型付き診断、冪等提出、復旧、無人運転の規定がある。「自動workerがないから新設する」だけでは正しい方針にならない。既存の担当と通常APIへ、台帳上の未完了義務から次工程を発見する責任を割り当てる。[C07][C08][C09][C10][C22][R19]

優先する改訂は次の三つである。

1. **RFC-0006・0014：EXEC公開からOriginal受付まで成立する日程を、登録・凍結前に検査する。** 時計、親状態への可視化、前後依存、主要マーカー競合を含める。
2. **RFC-0019・0018：役割別workerの発見・実行・再送・復旧・失効を、選択枝の正規状態と結び付ける。** 手動requestファイル、開発者のproducer切替、工程ごとの再起動を通常運転の前提にしない。
3. **RFC-0014・0020：現在の共有turn実装と、採択済みの期限別予約仕様との対応を明確にする。** 単独部品の成功や第2登録の受付だけで、期限内搬送・連続採掘の完成としない。

自律性は無条件の成功保証ではない。必要な役割鍵・認可・許可済み資金・応答数・資料・搬送機会が成立する条件下で、人が工程ごとに操作しなくても進行することをいう。閾値不足やnative停止等では、成功を捏造せず、原因と元契約に従う終端・再開条件を示す。[R06][R19]

## 2. 最新添付で修正すべき現状認識

### 2.1 第2有償登録はEXEC証明書まで進んでいる

「第2 Claim」は以下では第2有償登録・slotを指す。Originalが未成立なので、Claim成立済みとは区別する。

| 添付の記録 | 到達した段階 | 読み取れること |
| --- | --- | --- |
| EXEC closeをblue 3642に包含 | close本文の包含 | この時点だけで全予約・証明書を判定しない |
| blue 3647の選択状態 | G14SVEC1・G14TRSV5が各2件、close receiptあり | 以前の「2件目のservice vectorがない」は最新状態の説明ではない |
| blue 3649 | TB1SFR01のfreeze証明 | 正規のfreeze公開工程が進んだ |
| blue 3651 | TB1REL03のrelease batch | shareの公開搬送が進んだ |
| blue 3652 | TB1CRT01のEXEC certificate | 証明書の包含を記録 |
| blue 3653の状態照会 | close receipt・certificateキーを各1件確認 | CLIが証明書付きの状態を確認できた |
| 次の候補 | PANEL close blueは3654 | Originalに必要な `candidate_blue < 3654` を満たせない |

出典は最新PLANS.md末尾。4ノードの証跡ファイル自体を今回取得したという意味ではない。[C01]

したがって、現在の分析を「まだ証明書がないので証明書を作る」で止めてはいけない。今回の記録が示すのは、**証明書を確認した時点で、その登録のOriginalを載せられる窓が残っていなかった**ことである。

### 2.2 コード上の拒否条件

`Qf1OriginalAdmission::check_certified_slot_open` は、元closeからPREPAREDのEXEC/PANELペアを読み、次を検査する。

```rust
if candidate_blue >= pair.panel().close_blue_score {
    return Err("QF1 Original arrived at or after PANEL close");
}
```

この検査はCLIだけでなく、Originalの合意検証からも呼ばれる。[C04]

CLIの `prepare_online` は実際のtemplateから候補blue/DAAを取得し、`prepare_with_tip` が推論前にこの判定を行う。コードのコメントも、選択ヘッダーが親状態をcommitし、新しいOriginalはそのヘッダーより後にしか入らないことを明記する。[C03]

今回の数値では、証明書を観測したtipのblueが3653なので、候補blueの最小値は3654である。一方、受付条件は3654未満。**同じ選択枝の通常伸長では、この登録のOriginalを今から有効にできない。**[C01][C03][C04]

これは締切検査を外すべきという結論ではない。PANEL抽選前に対象Original集合を固定する規則を維持する。既署名のPANEL closeを後から移動したり、既知seedを別roundへ付け替えたりする復旧は採らない。[R06]

なお、保存記録だけから「初めからどの実行順でも絶対に間に合わなかった」とは断定しない。手動操作・公開待ち・観測待ちの遅延と、最小の正常経路でも不足する日程を分けて検証する必要がある。

### 2.3 約145万DAAをMainnetの固定値として扱わない

`config/paid_devnet.rs::configure_deferred_award_duty` は、隔離用の共有Court日程を構成する。幅をmergeset上限から取り、`cycle = width × court_marker_period`、サービス単位をcycleと包含遅延から導き、data・filing・adjudication等を拡大する。今回の記録では幅180、周期2、単位361、profile hard 1,453,131である。先行Originalの受付1,485と合わせたhardが1,454,616となる。[C01][C17]

したがって、この数値をそのまま「Mainnetの欠陥」とするのは不正確である。ただし、位相予約による長い処理間隔、保持期間、同時受付数の制約は評価すべきである。通常ネットワークにも同じ設定・経路が適用されるかを確認して判断する。

## 3. 既存仕様・実装の位置付け

| 対象 | 最新添付で確認した事実 | 改訂で補う部分 |
| --- | --- | --- |
| TB1順序 | RFC-0006 §6.1にPREPARED→close→EXEC公開→Original→PANEL公開の順序がある | consumerが実行・提出まで終えられる日程の成立条件 |
| TB1容量 | stage_capacityは各carrierの必要Mass等を検査する。コメントは最小条件であり期限内搬送の保証でないと明記 | 工程間依存、観測遅延、共通marker、公開窓とOriginal締切の同時検査 |
| TB1 worker | 元の採掘役務処理、公開share、batch/reference、資金付き送信がある | 未完了closeの列挙と、元世代の義務を取り残さない発見契約 |
| 共有Court受付 | CLI・EXEC close・予約書込みに共有turnの判定が接続されている | 採択済み期限別予約仕様との完全な対応、実搬送と供給不足の検証 |
| 期限別予約部品 | deadline_calendarに段階依存・有界位置・一括予約がある | 本番呼出への接続は確認できない。既存共有turnと同じ機能と誤認しない |
| Final・受賞 | RFC-0015 §11で受賞と経済成熟の分離は採択済み | 通常workerからの生成・原資取得・包含追跡・復旧の責任分担 |
| 診断・復旧 | RFC-0019に型付き原因、署名済みbytesの保持、無人運転がある | 具体的な工程・時計・担当・次条件とコードの対応 |
| 保管 | RFC-0018は署名・曝露journalをchain undoで消さない | 全工程のローカル再開記録と台帳状態の二層管理 |

根拠：[C05][C06][C07][C08][C09][C11][C12][C13][C14][R06][R14][R15][R18][R19]

## 4. RFCごとの具体的な修正先

以下は追記・具体化する節の案である。新しいRFC番号や新protocolを増やすことは前提にしない。最終的な節番号は既存文書と整合させる。

| 優先 | 修正先 | 明記する規範 | 主なコード照合先 |
| --- | --- | --- | --- |
| P0 | RFC-0006 §6.1・§7・§9、ADR-0006 | EXEC証明書からOriginalまでの可処理性、元roundの発見・公開・失効、世代を跨ぐ未完了義務 | qualification、release_batch_carrier、successor_exchange |
| P0 | RFC-0014 §3・§4・§5・期限別共有容量節、ADR-0014 | 全工程の時間・搬送予約、共通marker、時計の区別、受付時の拒否条件 | stage_capacity、winner_service_vector、deadline_calendar、candidate_carriage |
| P0 | RFC-0019 §2〜§5・§11、ADR-0019 | 役割ごとの自律進行、認証された読取位置、原因code・次条件・費用権限 | paid_hex64、paid_submission、holder、funding、Consensus API |
| P1 | RFC-0004 §3・§5、ADR-0004 | 有償close成立時の予約、受付不能slotの正常終端、既知seedの再利用禁止 | moe2_exec_close、private_moe2_settlement、qf1_original_carrier |
| P1 | RFC-0008・0009、対応ADR | 選出1席の自律再実行、Final提出責任、資料・事後Courtの独立進行 | paid_hex64 Replay/Final、qf1_terminal_court、資料worker |
| P1 | RFC-0015 §11、RFC-0016の対応節、対応ADR | Finalから通常の受賞builderへ、原資取得と原子的な拘束・一回消費、経済成熟は別進行 | paid_hex64 Award、producer、moe3_award |
| P1 | RFC-0018 §5・§7・§8、ADR-0018 | 可逆な台帳と非巻戻しjournal、outbox・cursorの復元、契約別reader | snapshot、service vector validator、PublicScan、署名journal |
| P1 | RFC-0020、ADR-0020 | 共通経路での無人連続運転、起動profile、時計、通常網への適用範囲 | Cargo feature、daemon設定、paid_devnet、通常worker |

RFC-0011のDAG認証と経済成熟、RFC-0012の責任lot・費用・回収は既採択の意味を維持して参照する。自動化を理由にMAD2の認可権や署名閾値を拡張しない。

## 5. RFC-0006・0014：日程を工程全体で検査する

### 5.1 問題の根拠

`check_panel_schedule` と共通資格の構成は、EXEC/PANELの用途、同一chain、closeの順序、releaseの順序、各releaseとdeadlineの順序を検査する。[C06]

`stage_capacity::Reservation::admits_public_carriers` はVSS、公開batch、certificate等のcarrierをその資源枠へ収容できるかを検査する。しかしコメントは、blue scoreが飛ぶ場合があるため、これだけで期限内搬送を保証しないと明記する。release/certificateのDAA窓を選択ブロック数へ換算していない点も正しい。[C05]

これらの検査があっても、今回の記録のように、証明書が見える時点でOriginal締切が到来することは別に検査しなければならない。

### 5.2 追記する条文案：consumerまで含む時刻契約

> EXEC/PANEL計画は、公開shareを出せることだけでなく、対象の有償実行とOriginalの受付が成立するための時間・搬送の前提を明記しなければならない。PREPARED又は計画の受理時に計画全体を検査し、個別登録及びEXEC closeの受理時に、残余期間と既予約を用いて再検査する。
>
> 検査対象は、closeの安定性・freeze証明、share放出、release batch、certificateの用途受理、consumerに必要な状態の認証付き観測、規定実行、Originalの搬送とPANEL closeの前後関係とする。独立に並行処理できる工程は並行として扱い、前工程の受理が必須なものはその依存を維持する。
>
> 最小限の正常経路さえ成立しない計画は受け付けない。期限内包含・通信・正直holder応答に依存する保証には仮定を付し、成立する枠を数えただけで検閲耐性や実時間上の完了を保証したことにしない。

合意上の仕事上限・資料上限・検証量と、ローカルCPU/GPUの実測時間は区別する。実測は運用設定の余裕と対応能力の確認に使い、各ノードのCPU速度から異なる合意期限を生成しない。

### 5.3 時計の意味を固定する

| 値 | 使用する文脈 | RFCに明記する点 |
| --- | --- | --- |
| 選択tipのheader DAA/blue | ヘッダーと選択履歴 | 「そのtipまでの処理後状態」と同義にしない |
| state_at / state parent DAA/blue | 認証された状態と元契約 | どのブロックを処理済みかを明示する |
| candidate DAA/blue | 新しいcarrierの合意受付 | 親より後に含まれること、元窓への包含を検査 |
| selected-parentの辺数・系列位置 | 安定性、搬送順序 | DAA差やblue差から機械的にブロック数を作らない |
| ローカル時刻 | 通信・再試行・Devnet試験時計 | 合意時計の代用にしない |

`resolve_release` は元PREPAREDから元計画を解決し、公開時は状態の `last_point().daa_score` を元のrelease区間と比較する。一方、`paid_hex64::candidate_clock` は現在の候補ブロックの時計を取得する。この二つを診断上同じ「現在DAA」と表示しない。[C02][C03][C07]

CLIの認証付きcarriageでは、ヘッダーが親状態をcommitする分の観測位置を日程へ含める。nativeの別APIでより新しい状態を使う場合は、そこにどの認証・整合性があるかを固定する。未認証のtip状態を読むことで待ちを短縮したことにしない。

### 5.4 Originalの残余窓を明示する

受付直前の必要条件は、少なくとも次である。

```text
次にOriginalを包含できる候補のblue < 元PANEL closeのblue
```

最新記録では `3654 < 3654` が偽である。[C01][C04]

計画段階では、これに至る公開gate、共有マーカー、観測、実行、送信の余裕も必要となる。DAAとblueの将来対応を仮定する場合はnetwork policyに根拠を持たせる。根拠のない「1 DAA＝1ブロック」「100倍速なら必ず間に合う」を使わない。

実際のcertificateが遅れた場合も、正当なTB1公開義務は元契約に従って追跡する。**採掘に間に合わなくなったことを理由に、都合の悪い乱数の公開を省略しない。** 一方、そのslotで新しいOriginalを受け付ける権利は別に期限判定する。

### 5.5 正常な未成功終端

> Original締切を越えた登録は、同じseed・元slot・元署名のまま別期限へ移動しない。失効・未使用予約の解放・役務費用・未決義務は、登録時の規則で処理する。次の採掘は、正規の新round・登録・公開前freezeから開始する。
>
> 自動的に次の試行を計画する場合も、許可済み費用上限、同一仕事の一回性、未完了件数、元の曝露記録を維持する。失敗するたびに任意の候補seedを選べる再試行を作らない。

これは新たな全額返金規則の採択ではない。既存の資金・予算・feeの契約がどう終端するかを対応表で定める。

## 6. RFC-0019：役割ごとの自律進行を規範化する

### 6.1 自律運転の開始条件

運用者はnetwork/genesis、役割鍵、モデル資材、対応契約、受取先、費用の用途・支払元・上限、同時未完了数、資料保持方針を設定する。workerはその範囲内で実行・再送する。各Claimで同じ承認を再要求する運転を通常要件にしない。[R19]

役割の認可や他者の署名をworkerが代行できるとはしない。設定不足、資金不足、外部の閾値未達は明示する。新規受付を止めても、履行可能な既存の資料・Court・退任後TB1義務を一括で放棄しない。

### 6.2 担当と引渡し条件

表の担当は論理的な責任であり、同数の新サービスや中央schedulerを作る指示ではない。

| 前段で確認した正規状態 | 次に動く担当 | 自律処理 | 次工程へ渡す根拠 |
| --- | --- | --- | --- |
| 認可・資材・配分・予算・日程が有効 | Miner/client | 登録を生成し、公開前に固定。費用・容量を検査 | 元登録とEXEC closeの用途receipt、必要予約 |
| 受理済みEXEC close | 元TB1 holder | 元gateを検査し、元署名scopeでshare公開 | freezeと元Qに束縛された公開資料 |
| 有効なshareが揃う | publisher/relayer | batchとcertificateを組み立て、許可済み費用で搬送 | 選択枝の用途受理とcertificate receipt |
| 証明書・元slot・Original残余窓が有効 | Miner/client | 正規モデルの実推論、四Root、自然当選、Original提出 | 同一slotへのOriginalと予約付替え |
| 予定されたPANEL close | 元PANEL holder/publisher | 対象集合のclose、独立PANEL公開とcertificate搬送 | 元OriginalへのG14 duty |
| 自分への正規G14 duty | producer以外の選出1席 | 完全再実行、正常承認又は直接反証、必要時だけ資料取得 | 元duty・元責任lotへ結合した結果 |
| 承認とFinal条件の成立 | 許可されたFinal提出者/relayer | Final carrierの準備・送信・用途受理の追跡 | 選択枝のFinal receipt |
| Finalと受賞資格・元責任・原資・予算 | Miner/受賞builder/relayer | 元Ticketによる受賞candidate、伝播、受理追跡 | Ticket一回消費、受賞receipt、拘束と会計 |
| 事後義務又は異議 | 資料供給者・任意監視者・Node | 資料供給、適格反証、決定論的裁定、回収 | 元契約の責任終端 |

G14の候補poolが複数席でも、正常承認の担当は選出1席である。TB1のshare閾値、MAD2のモデル認可、G14の1席承認を同じ投票へまとめない。[R06][R08]

### 6.3 既存コードに対する具体的な接続方針

- daemonのholder起動と `HolderService` を再利用する。holderが設定されていないノードと、担当だが停止したworkerを区別する。[C08]
- `successor_exchange::serve_mining_requests` は元cohortのjournalを処理するが、自動fallbackの `scheduled_mining_close` は現在assignmentと正確なclose blueを使う。**元closeが受理済みなのに、現在世代と異なるため発見されない条件を残さない。** 元assignment別の未完了closeを台帳から列挙できる契約を定める。[C09]
- 保存済み `release-request-{round}` は補助に使える。通常経路が成立するための唯一の手動トリガーにしない。元の正確なblue値が存在しなかった旧計画を、近い値へ勝手に補正することもしない。[C09]
- `release_packets::batch/reference` と `common_control_ready` が既に行う、元freeze、batchの用途受理、templateのmarker照合を使う。公開資料を受け取ったことと、証明書が選択状態に成立したことを分ける。[C10]
- CLIの `Mine/Replay/Final/Award` は再利用できる処理単位である。これらのコマンドがあるだけで自律運転完了とはせず、常駐client/workerから同じ共通処理を起動する責任を明記する。CLIプロセスを無限に起動する独立の第二実装を作る必要はない。[C03]
- 資料側の `PublicScan` は、選択枝と再起動を考慮した有界cursorの既存例である。全義務を毎回全履歴走査する設計にしない。[C22]

以上は、検索した入口と呼出関係で自律連結を規範化すべき箇所である。全通常網に自動化が一切存在しないとする断定ではない。

### 6.4 検出・再送・完了判定

> workerは通知に加え、有界な状態照合で通知の取りこぼしと再起動前の未完了義務を回収する。元契約・元役割・元期限を読み、ローカル能力と費用権限を確認して、必要な署名・提出を実行する。
>
> RPC成功、mempool、block本文包含、用途の受理、選択枝、経済成熟を別状態とする。次工程はその工程が必要とする正規receiptを確認して開始する。成功の根拠をローカルの「送信済み」フラグだけに置かない。
>
> 再試行は、同じ署名済みbytesの再送、変化した選択状態の再読取、親依存candidateの再構成、新たな登録、元契約の終端を区別する。同じ有効入力を不必要に再生成しない。

### 6.5 費用供給

`common-fees.json` はgenesis、最大fee、assignment・packet・outpointを固定し、未設定時はfundingなしとなる。fee inputのpacket lockやBond・未成熟coinbaseの拒否もある。[C11]

RFCでは、通常の継続運転に必要な費用権限の更新・残高確認・役務別残余を明記する。すべてを手動で個別outpointへ割り当てる場合も、その有限リストが尽きると止まることを表示する。上限付きwallet連携を採る場合は、署名権・用途・期間を先に固定する。自動化を理由に他者資金や責任Bondを使わない。

## 7. RFC-0014：現在の共有turnと期限別予約を整合させる

### 7.1 既に接続されたもの

`paid_registration` は共有契約で `admit_shared_winner_service` を使い、`fold_exec_close_v1` は `preview_shared_winner_slots` でバッチを先行検査し、stock・service vector・予算を予約する。内部の共有受付は `admit_shared_winner_service_at` に集約される。Original・解放・復元に `validate_service_vector_snapshot` を使う箇所もある。[C12][C13]

`service_occupancy` は、異なる共有turnのcompute/transient Massを同時消費として足さず、検証量は合算する。旧予約の保護は残す。最新PLANS.mdに第2予約が記録されたことも、この進捗と整合する。[C01][C12]

したがって、旧報告の「共有受付がすべて未接続」という評価は改める。

### 7.2 まだ同一視できない二つの方式

| 方式 | 添付の実装 | 保証の範囲 |
| --- | --- | --- |
| 周期的なDAA位相 | `MarkerTurn=(period,phase,width)`、`(daa/width)%period`。生存予約に空いている位相を割り当てる | その位相でCourt搬送を許す。実際に選択ブロックが出て、期限内に搬送できたかは別 |
| 段階依存を持つ期限別配置 | `deadline_calendar::{bounded_positions,reserve_batch_with_stock}` | 与えた候補位置・上下限・資源に対する配置計算。現行検索では呼出は部品内の試験のみ |

前者はperiod 2〜16の有限位相を使う。今のperiod 2では、liveな同一calendarに空きがなければ第3予約は入らない。この実装から無制限の並行Claim処理を推定しない。[C12]

後者の `mod deadline_calendar` があることは、CLI・EXEC close・template・state writerへ接続済みの証拠ではない。`bounded_positions` と `reserve_batch_with_stock` の本番呼出は確認できない。[C14]

### 7.3 改訂・整合方針

既採択RFC-0014の期限別共有容量節は、選択系列上の位置、段階依存、最遅反証、全枠・stockの確保を要求する。現在の周期方式をその限定実装として使うなら、**どのnetwork policyと進行仮定で、その要件を満たすか**を示す必要がある。満たさない部分は、既存の期限別部品を通常受付・搬送・復元へ接続する実装要件として残す。[R14]

その際は次を規定する。

1. 共通markerを占めるEXEC/PANEL close・certificate、Original、Panel応答、Court、Final、受賞を同じ競合定義で扱う。補助VSS資料をすべて主要markerと数えることもしない。[C15]
2. TB1とCourtで同じ単位のcompute/transient Massを照合する。TB1 verifier workとCourt検証量、保持bytesを名前だけで足し合わせない。既存TB1→Court、Court→TB1の両方向検査を維持する。[C05][C12][C13]
3. 通常要求、分割反証、前後依存、応答間隔、最遅の適格提出、未決義務の継続を、元の契約に対して予約する。
4. 容量の予約、実際の搬送、供給記録、供給不足を区別する。空枠が経過しただけで履行機会があったと認定しない。
5. CLI見積もり、EXEC close、Original付替え、template、block受付、解放、importが同じ意味を使う。どれかだけ新しいcalendarへ変更しない。
6. 旧契約の専有予約を新規共有扱いへ書き換えない。新しい契約版・policyが必要な変更は、元履歴と発効境界を固定する。

通常producerには、元予約を守る範囲で未完了の制御・資料・Final等を継続的に選ぶ責任を持たせる。ただし、local templateの優先付けだけで全ネットワークの包含保証を主張しない。任意minerの検閲まで扱うなら、既採択の供給不足・責任・未成功終端の規則へ接続する。

TB1保持枠9 MiB、新Gas、全6軸の新換算制度、追加Panelをこの改訂の前提にしない。

## 8. RFC-0004・0008・0009・0015：正常経路を最後まで結ぶ

### 8.1 有償closeとOriginal

有償採掘closeの成功は、本文タグの存在ではなく、元登録・preparation・freeze・認可と、資金・slot・stock・service vectorの対応で判定する。`moe2_exec_close` はreceiptと採掘適格性を区別し、winner slotを持つ入力には追加の適格検査がある。旧評価closeを採掘権へ昇格しない。[C16]

Originalでは、元slotの予約を同じClaimへ一回だけ付け替える。未使用slot、落選、期限切れの終端は元契約に従う。既に公開済みのseedを使って登録を作り直さない。[R04]

### 8.2 G14とFinal

G14 workerは、選出された自分のdutyと元Originalを照合し、同じ実行契約・入力を完全再実行する。正常承認、局所化済みの直接反証、資料不足を区別する。正常承認・直接反証を任意対話に依存させない。[R08][R09]

Finalの提出者は、元契約の承認、認可、責任lot、未解決の適格反証・資料義務等を検査し、条件が成立すれば正規carrierを提出する。署名を持たないNodeがPanel承認を代作する要件にはしない。

3,783 DAA等の事後責任期間はFinal後の別義務である。正常Finalまでの待機に戻さない。同時に、既知の不正や適格な未決反証を進行のために無視しない。[R09]

### 8.3 PALW受賞

受賞と経済成熟の分離は、最新版RFC-0015 §11に既に採択済みとして記載されている。新たに同じ採択を求めず、通常の生成・搬送・復旧担当を具体化する。[R15]

正常な新契約では、元Final・Ticket・資格・Miner/Panelの元責任lot・Court・原資・予算・受賞期限を検査し、Ticket一回消費、受賞receipt、原資拘束、予算消費を原子的に処理する。後続アンカー30件を受賞待ちに戻さず、採択済みの経済成熟・支出・exportへ適用する。

受賞builderには、正規原資の発見・選定・不足時の原因・期限内の再試行を定める。原資を作るための処理が、これから成立させる同じClaimの受賞を必要とする循環依存を許さない。元Ticketを受賞準備の都合で再抽選しない。

### 8.4 Devnet専用sourceを通常網と混同しない

候補foldの `paid_devnet_source` 分岐は `is_paid_devnet()` で限定され、専用sourceのBASE workと元参照を検査し、そのworkを新規attemptとして計上しない。`private_source` にはsource-request、award-parent、signed-award等の試験連携がある。[C18]

この分岐があることを、Mainnetでも開発者がBASE producerへ手動で切り替える必要がある根拠にしない。逆に、専用sourceで成功しただけで通常網の原資取得が完成したとも判定しない。通常profileで適用する原資契約とproducer接続を、別に対応表で示す。

### 8.5 責任・会計・失効

受賞期限は、元quoteと元Final後の通常責任期限に従う。期限を越えた未受賞Ticketの権利を、係争による責任延長に便乗して延ばさない。解除済みの元lotを自動復旧のために再生成しない。[R04][R15]

成功・未成功・事後有罪・reorgの各経路で、受賞、Ticket消費、報酬拘束、責任slash、予約解放を混同しない。通常の支出可能残高が増える段階は、採択済みの経済成熟規則に従う。[R15]

## 9. RFC-0018：再起動・reorgで同じ義務を再開する

| 状態の種類 | 再起動・reorgでの扱い |
| --- | --- |
| 選択枝のreceipt・予約・Final・消費・会計 | 元契約のundo/redo/importで復元し、現在の選択状態を基準にする |
| share曝露・相反署名防止lock | chainの巻戻しで削除しない。保全できなければ該当署名を安全停止 |
| worker cursor・待機理由・ローカルqueue | 枝とimport世代を照合し、既存台帳から有界に再構築する |
| outboxの署名済みbytes・txid・費用入力 | 成立済みか再確認し、未成立かつ有効なら元bytesを再送する |

保存キーは元network/genesis、役割、assignment/round、freeze、registration/slot/Claim等の署名scopeと一致させる。tipを変えるたびに別義務として二重署名できるキーにしない。[R06][R18]

署名・share公開に先行する耐久lockと、公開後にも残る曝露記録を分けて扱う。private keyやshareを診断へ出す必要はない。

`validate_service_vector_snapshot` へ書込みと読込みを集約する現在の方向を保ち、service vector・所有者・Court時計・rate・turn・stockを同じ契約版で解釈する。新しい時計を保存した後にreaderだけ旧Original起算へ戻す不一致を許容しない。[C12][C13]

未完了義務の列挙に必要な索引・公開資料は、その義務の期間までpruningから保護する。一方、合意状態と同じ全履歴を新しいworker台帳へ重複保存する設計は要らない。ローカルqueueの並びやwall-clockのretry時刻を合意rootへ入れない。

## 10. RFC-0019：型付き診断を次動作に結び付ける

`tb1_certified_exec` は、tip不一致、receipt不在、certificate不在、freeze等の不一致で `None` を返す。CLIはこれを `missing selected EXEC certificate`、Consensus APIは `missing or inconsistent TB1 certified EXEC` にまとめる。[C03][C19]

これは今回の過去の報告が「まだ生成されていない」のか「見ている親状態にはまだない」のかを区別しにくい接続である。既存RFC-0019のerror envelopeを拡張し、次を返す。

| 必須項目 | 内容 |
| --- | --- |
| 対象 | 元登録、slot、Claim、assignment、purpose、round、契約版 |
| 認証した読取位置 | observed header、state_at、親、state root、import世代 |
| 判定時計 | state DAA/blue、candidate DAA/blue、元の下限・排他的上限 |
| 成立事実 | close、資金・容量予約、freeze、batch、certificate、Original等 |
| 次条件・担当 | 何が揃えば進み、どの役割が処理するか |
| 再試行区分 | 同じbytes再送、状態再読取、正規再計画、期限終端、整合性停止 |

論理的な理由名の案は次のとおり。wire値や新API名をこの分析で採択するものではない。

- `ReleaseNotOpen`：判定に使ったstate DAAと元公開下限を返す。
- `CertificateNotAccepted`：batch・certificateのどの用途受理が未成立かを示す。
- `CertificateNotVisibleAtSnapshot`：対象ブロックと、認証できた状態の位置を区別する。
- `OriginalWindowClosed`：最小候補blueとPANEL closeを返す。同じslotの反復採掘へ戻さない。
- `ScheduleInfeasible`：前後依存・搬送枠・期限のどの制約を同時に満たせないかを示す。
- `PublicationFundingUnavailable`：必要な用途と、許可済み支払枠の不足を示す。
- `SharesInsufficient`：必要数と有効資料数。秘密値は示さない。
- `PrimaryMarkerUnavailable`：対象予約と許される次の機会。未保証の将来包含を約束しない。
- `MiningReservationMissing`：本文包含と有償用途受理を分ける。
- `OriginalDutyNotDiscovered`：受理済みの未完了義務と、ローカルworkerの検出状態を分ける。
- `SelectedViewChanged / BindingMismatch`：元状態を再取得し、署名scopeを勝手に変えない。
- `Expired / ExposedAborted`：元の未成功終端へ進む。

一時的不通・未同期・未対応API・破損をすべて `found=false` にしない。公開gate前は正規待機、gate後にfeeなしなら設定/資金待ち、Original締切後は元slot失効と区別する。

## 11. RFC-0020：通常経路での自律運転を受入条件にする

### 11.1 Devnetの起動条件

manifestにcommit、target binary、feature、digest、genesis、params/schedule ID、契約境界、DB、署名journal、clock backendを記録する。保存された仮想時計が必要な台帳では、ノード・producer・補助workerの時計設定を起動時に照合する。[C17][C20]

`private-integration-config` と `private-integration-clock` は同じ機能ではない。今回の時計を読む入口には後者が必要である。一方、通常 `kaspad` もノードバイナリであり、「kaspadはノードではない」と一般化しない。隔離profileが要求する別入口とfeatureを明示する。[C20]

通常網で試験時計を使う設計にしない。OS時刻変更、既存header改変、DAA直接変更、時計検査無効化で成功を作らない。

### 11.2 無人運転の意味

初期の役割鍵・モデル資材・認可済み設定・用途別資金を準備した後は、通常workerが登録から受賞までの次工程を発見する。試験controllerは、初期化、障害注入、Devnet時計とブロック進行、観測を行ってよい。

ただし、controllerが毎工程でcertificateを手動生成する、stageファイルを選び直す、producerを切り替える、ノード再起動を成功トリガーにする試験は、通常経路の自律運転の合格としない。

高速生成は待機の短縮に使えるが、実推論・署名・P2P・資料取得に必要な処理時間を消せない。高速Devnetと通常時間profileの双方で、同じ前後関係と期限の意味が保たれることを確認する。

### 11.3 追加すべき試験仕様

以下は実装後の受入条件であり、今回実行した試験ではない。

| ID | ケース | 合格条件 |
| --- | --- | --- |
| T01 | header DAAがrelease下限、認証state DAAはその前 | 早期公開せず、実際の判定位置と次条件を返す |
| T02 | certificateがtipに包含、carriageはその親状態 | 未生成と未可視を区別。必要な認証状態へ自律追従 |
| T03 | certificate可視化後の最小Original候補がPANEL closeと同値 | 推論前に期限拒否。元登録の正常終端へ進む |
| T04 | 正常経路でも余裕のない計画 | PREPARED/登録/closeの所定段階で拒否し、部分予約なし |
| T05 | blueの飛越、同一DAAの複数ブロック | 時計を混同せず、保証外を成功としない |
| T06 | close成立後にholderを再起動 | 元close・元世代・元期限から公開義務を再発見 |
| T07 | share/batch/certificateの送信直後に再起動 | 同じ署名scopeとbytesを再利用。重複支出・相反署名なし |
| T08 | 世代交代後にも元closeが未完了 | 元cohortの資料・鍵・期限で追跡。現在seedで置換しない |
| T09 | 元close/batch/certificateを外すreorg | 従属処理を止め、署名・曝露journalは保持 |
| T10 | fee未割当・残高不足・費用上限超過 | 不足用途を表示。Bondや他者資金を流用しない |
| T11 | 先行Claimの責任・Court予約が残る間の後続登録 | 容量内で正規受付。両者の権利・予約・stockを保存 |
| T12 | TB1/Court/Final/受賞のmarker競合、最遅分割反証 | 予約と実搬送が一致し、供給不足を担当者不履行と混同しない |
| T13 | 正規の実モデル計算・自然当選・G14一席・Final・受賞 | 同一元Ticketを追跡し、4ノードの選択状態と会計が一致 |
| T14 | 上記を工程ごとの手動操作なしで複数回継続 | 必要な準備・資金・世代が続く間、自律再開し、次登録へ進む |
| T15 | 受賞後の再起動/reorg/import、新旧契約併存 | 元期限・責任・一回消費・拘束出力を同じ規則で復元 |
| T16 | 通常受賞と経済成熟の境界 | 事後Court終了や30アンカーを正常受賞待ちにしない。成熟前支出は拒否 |
| T17 | clock feature/設定の欠落 | 採掘開始前に検出。既存DBを壊さず、48時間の壁時計待ちへ黙って移行しない |

4ノードの比較は、同じ選択ブロックと同じ処理後状態に固定する。receipt、予約所有者、元責任lot、Ticket消費、原資、予算、UTXO commitment、PALW rootを照合する。単一Macの4プロセス成功を独立運用者や広域ネットワークの耐障害性まで確認した証拠にはしない。[R19][R20]

## 12. 合意変更と運用改善を混同しない

| 変更 | 位置付け |
| --- | --- |
| 状態位置・原因・次条件の表示、worker設定、元bytes再送、manifest | 既存合意を維持した運用・APIの具体化。公開API互換性は確認 |
| 元契約の期限に従う未完了義務の列挙・再開 | 既存の役務履行の接続。新しい署名権限を付与しない |
| 既定の検査とwriter/readerの食い違い修正 | 受理結果が変わる範囲を分析し、修正の有効化と履歴再生を計画 |
| scheduleの新しい拒否条件、close時計、予約権、状態schema、受賞条件の変更 | 合意上の意味が変わる。新契約版・policy/fence・移行根拠を明記 |
| 署名主体・閾値、期限の数値、容量・料金、支出権の追加 | 本書では採択しない。必要なら具体的な変更案として別途扱う |

現在の有効な契約を救うために、署名済み期限を延長したり、解除済みlotを復活させたりしない。次の新規契約で改善することと、既存責任の保全を両立させる。

## 13. 実装前に文書で確定する順序

1. **現在の停止位置を更新する。** 第2予約・certificate成立済みという添付記録を反映し、Original残余窓の不足へ原因を絞る。
2. **RFC-0006・0014で日程の成立条件を確定する。** 親状態の可視化とcandidate時計を明示し、既存公開窓・マーカー・実行・Originalの依存を一枚の対応表にする。
3. **RFC-0019で責任表と診断形式を確定する。** 元closeを誰が発見し、何を根拠に次へ進むか、費用と再試行を記す。
4. **共有Court仕様と実装の差を明示する。** 周期方式の限界を記し、期限別部品を含めた通常受付・搬送・復元の対応を確定する。
5. **既採択のG14・Final・受賞・経済成熟へ引き渡す。** 既存の分離規則を再設計せず、原資と未完了義務の自律処理を接続する。
6. **RFC-0018・0020に復旧と無人連続運転の受入条件を置く。** 個別コマンド成功と通常運転の成功を分ける。

この順序なら、実行のたびに次の停止点を手動で補う進め方から、**受付前に実行可能性を検査し、正規状態から各担当が継続する設計**へ移せる。

## 付録A：根拠ファイルと確認箇所

全てcommit表記 `88501446af6a73820979581c89bbf532aecb8577` の添付展開物。リンク先は今回確認したローカルコピー。元ZIP内の相対位置と関数名を併記する。

| ID | ZIP内の相対パス・確認箇所 |
| --- | --- |
| [C01] | `PLANS.md`：末尾の第2登録、親DAA、blue 3649/3651/3652/3653とPANEL close 3654の記録 |
| [C02] | `misaka/apps/cli/src/paid_submission.rs`：selected_carriage、selected_carriage_header、fund_tb1_release |
| [C03] | `misaka/apps/cli/src/paid_hex64.rs`：candidate_clock、prepare_online、prepare_with_tip、Mine/Replay/Final/Award |
| [C04] | `consensus/core/src/palw_tb1/qf1_original_carrier.rs`：check_certified_slot_open、prepare_certified、tip_carries_slot |
| [C05] | `consensus/core/src/palw_tb1/stage_capacity.rs`：admits_public_carriers、admits_short_freeze、Allocationと既存Court保護 |
| [C06] | `consensus/core/src/palw_tb1/qualification.rs`：check_panel_schedule、共通EXEC/PANELの順序検査 |
| [C07] | `consensus/core/src/palw_tb1/release_batch_carrier.rs`：resolve_release、元schedule、state DAA公開gate |
| [C08] | `kaspad/src/palw_tb1_holder.rs`：ConfiguredHolder、HolderService、request_common_release。daemonの登録も照合 |
| [C09] | `kaspad/src/palw_tb1_holder/successor_exchange.rs`：scheduled_mining_close、serve_mining_requests、tick |
| [C10] | `kaspad/src/palw_tb1_holder/successor_exchange/release_packets.rs`：batch、reference、用途受付照合。remote worker/certificate.rsも照合 |
| [C11] | `kaspad/src/palw_tb1_holder/successor_exchange/funding.rs`：Fees::open、authorized_packet、funded、fee lock |
| [C12] | `consensus/core/src/palw_winner_service_vector_fold_v1.rs`：MarkerTurn、available_marker_phase、admit_shared_winner_service_at、service_occupancy、snapshot |
| [C13] | `consensus/core/src/palw_state_v2/private_moe2_settlement.rs`：fold_exec_close_v1。CLI paid_registration、Court容量の解放・復元呼出も照合 |
| [C14] | `consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs`：bounded_positions、reserve_batch_with_stock。全Rustソースの呼出検索 |
| [C15] | `consensus/core/src/palw_tb1/candidate_carriage.rs`：transition_tag_with_splitとtemplate/受付の共有marker |
| [C16] | `consensus/core/src/palw_tb1/moe2_exec_close.rs`：Moe2ExecCloseRules、VerifiedMoe2ExecClose、mining_eligibility、into_mining_reservation |
| [C17] | `consensus/core/src/config/paid_devnet.rs`：configure_deferred_award_duty、Court周期・時計の隔離設定 |
| [C18] | `consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs`：is_paid_devnetで限定された専用source。kaspadのprivate_source/source_requestも照合 |
| [C19] | `consensus/core/src/palw_state_v2/qf1_terminal_court.rs`：tb1_certified_exec、receipt・certificate結合、snapshot検査。Consensus APIも照合 |
| [C20] | `kaspad/Cargo.toml`：通常/隔離binaryとprivate-integration-clock feature |
| [C22] | `kaspad/src/palw_tb1_holder/public_scan.rs`：PublicScanの枝照合、有界走査、永続観測 |
| [R04] | RFC-0004：登録、元Ticket、一回性、失効 |
| [R06] | RFC-0006：§6、§7、§9、§10、§11、共通役務の予約 |
| [R08] | RFC-0008：producerを除く選出1席の完全再実行 |
| [R09] | RFC-0009：事後Court契約と受賞時責任 |
| [R14] | RFC-0014：期限別共有容量、時計・搬送・保護予約 |
| [R15] | RFC-0015：§11の採択済み受賞・経済成熟分離 |
| [R18] | RFC-0018：状態保持、非巻戻しjournal、復元 |
| [R19] | RFC-0019：診断、冪等提出、復旧、無人運転 |
| [R20] | RFC-0020：Devnet、発効、通常経路と受入条件 |

本書は提案・分析成果物であり、実装済み、試験合格、公開有効化、Mainnet準備完了を意味しない。

[C01]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/PLANS.md

[C02]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/misaka/apps/cli/src/paid_submission.rs

[C03]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/misaka/apps/cli/src/paid_hex64.rs

[C04]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_tb1/qf1_original_carrier.rs

[C05]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_tb1/stage_capacity.rs

[C06]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_tb1/qualification.rs

[C07]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_tb1/release_batch_carrier.rs

[C08]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/kaspad/src/palw_tb1_holder.rs

[C09]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/kaspad/src/palw_tb1_holder/successor_exchange.rs

[C10]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/kaspad/src/palw_tb1_holder/successor_exchange/release_packets.rs

[C11]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/kaspad/src/palw_tb1_holder/successor_exchange/funding.rs

[C12]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_winner_service_vector_fold_v1.rs

[C13]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_state_v2/private_moe2_settlement.rs

[C14]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs

[C15]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_tb1/candidate_carriage.rs

[C16]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_tb1/moe2_exec_close.rs

[C17]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/config/paid_devnet.rs

[C18]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs

[C19]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/consensus/core/src/palw_state_v2/qf1_terminal_court.rs

[C20]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/kaspad/Cargo.toml

[C22]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/kaspad/src/palw_tb1_holder/public_scan.rs

[R04]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0004-fow1-execution-and-ticket.md

[R06]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0006-tb1-randomness-and-release.md

[R08]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0008-g14-panel-and-verification.md

[R09]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0009-court-and-claim-final.md

[R14]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0014-exec-schedule-and-capacity.md

[R15]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0015-dag-blocks-and-settlement.md

[R18]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0018-storage-pruning-and-ibd.md

[R19]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0019-clients-rpc-and-diagnostics.md

[R20]: sandbox:/workspace/scratch/4b31372cafac/palw_autonomy_latest/source/LLM-chain-pre/docs/rfc/0020-devnet-release-and-migration.md
