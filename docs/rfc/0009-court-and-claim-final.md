# RFC-0009 — Court・単独反証・claim Final

- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 元claimに束縛された裁定

Courtは元Original、model/trace commitment、規範入力、対象position、演算、weight index、境界、担当義務を確認する。Nodeは全モデルを保持せず、認証された必要部分と有界局所再計算で判断する。

weightの値だけを受け入れず、登録model rootへのopeningとindex/type/shapeを検査する。別モデルの小区間、別trace、未認証境界で作った反証を拒否する。Merkle openingは同一性であり、関係の正しさはcheckerが別に評価する。

モデル別ルール更新を適用するclaimでは、元EXEC文脈のrule hash、実行descriptor、Panel duty、Court契約を解決する。現在の最新ruleではなく、元claimの規範関係で裁く。公式又は独自ランタイムのどちらが作った証拠でも、同じ認証・関係検査を行う。

## 2. 反証の完結性

Init、各Step、出力、Stop、ReadoutEndの全必須関係を局所checkerで覆う。不正な規範traceがあれば、資料を取得した能動的検証者が少なくとも一つの有界不一致を構成できる契約を持つ。

適格noticeを元期限内に包含でき、証拠を資源・時間上限内で搬送・裁定できることが必要である。全資料の永久秘匿・包含不能まで無条件に反証完了できるとはしない。その場合の成功停止と客観的義務違反を分ける。

## 3. 時間契約

時計の原点はclaim受付DAAのaである。対象の既存Batch公開profileでは最初のnotice期限は`a+3120`、係争hardは`a+10000`、最遅notice後の公開経路予算は6880 DAAとする。これらを秒、1 BPS、600秒決済目標へ読み替えない。

collect_until、material_until、責任終端、reorg保持を別欄にする。後から受理したreceipt、再掲Original、Panel対話、追加質問、再起動で原点をresetしない。保存済み署名期限を後から切り詰めて受付可能にしない。

受付時に最悪の公開依存グラフ、局所化、filing/collectionの重なり、各資源の具体予約が期限内に収まることを確認する。短い正常経路だけを見て受理し、紛争後に長いfallbackへ移さない。

## 4. 単独反証と肯定資料の優先関係

適格反証はPanelの肯定承認より優先する。多数票で算術不一致を正常化しない。複数の矛盾したclaimがある場合は、それぞれの元commitmentに対する客観的違反を判断する。

不一致箇所の対話局所化は任意である。すでに局所化された反証を直接受理し、相手の協力を必須にしない。単なるRootの相違だけではどちらが不正かを断定しない。

公式バイナリと出力が異なること、改造版を使ったこと、推論が速かったことは、それだけでは局所反証にならない。旧ruleでは合法だった省略法を新ruleのcheckerへ渡して有罪を作らない。違反が成立する場合は、使用実装にかかわらず元署名と責任lotへ帰責する。未定義又は矛盾した規範は安全停止・正規更新へ送り、事後解釈によるslashを行わない。

## 5. 資料不足と帰責

| 状態 | 成功・制裁 |
| --- | --- |
| 認証済み局所関係の違反 | 正規conviction、claim成功拒否、対象責任へ個別処理 |
| 署名した提供義務と包含機会が成立した不履行 | 当該契約に基づくPartyDefault |
| 検閲・包含機会不明・local資源故障 | NoSlashHold等の未検証処理。有罪へ自動変換しない |
| 元期限まで検証未成立 | 未成功終端。Final・creditを与えない |
| 不正な告発 | 認証された虚偽の内容・義務の範囲で責任を裁定 |

URL、ACK、署名一件だけで正直なPanelが全資料を取得したことにはしない。自分が取得できないという申告だけで相手の有罪や返金を確定しない。

## 6. 共有要求と供給者の競合

同じ資料は共有できるが、各claimの同意、原資、元期限、参照、責任を保持する。ownerの排他的な直列キューで公開反証を塞がず、正規の第三者供給を同じ認証規則で受理する。

供給者の初回notice、ready digest opening、終端material、対象範囲、費用は元caseから導く。予約、ACK、proof-of-retention風の表示を実際の取得・検査の代替にしない。

## 7. Final述語

対象claimの必要な肯定検証が成立し、元通知境界を満たし、適格な未解決case・不供給・有効反証・依存取消がないときにのみ成功Finalとする。署名数や未告発だけから成功にしない。

同batchではnotice、反証、失効、依存取消を成功効果より先に処理する。別claimに無関係な責任が残るだけで全チェーンを止めず、依存関係を認証して分離する。

## 8. 終端と責任保存

case終端、金融責任の適格解消、資料保持終了、prune可能を別に記録する。archived closeという表示だけで原資を解放せず、正規受付、同意、支払条件、元scopeへの結合を検査する。

未解決liabilityと必要なresponse eligibility履歴は、元Originalが再掲されたりhot cacheから落ちたりしても保持する。時刻経過だけで有罪・無罪・返金・成功を推定しない。

## 9. 保護容量と受入試験

既受理negative、資料応答、Court終端は新規Ticketや新しい乱数を待たず搬送できる容量を持つ。新claimや大量の合法異議がこれを二重予約しない。容量が足りない場合は新規受付を制限する。

偽weight、別モデル、偽readout、最後の合法notice、資料秘匿、owner共謀、公共供給、期限超過、任意対話なし、再掲、restart、reorg、cold importを同じprofileで検証する。小さいfixtureの収束を最大実モデルのCourt成立保証と扱わない。

## 10. Court容量・保持・時計の適用

既存court-capacity profileでは、claim寿命中に最初の一行分の予約poolを一回だけ与える。hard-deadline bucketの新規受理上限は`floor(reserve/2)`とし、超過は`CourtClaimAdmissionFull`として受理しない。最終時刻より所定service window以上前に受理された行が未裁定なら、対象profileの未成功・無報酬処理を行い、無視して成功Finalを残さない。

G-13の既存seat下限を適用するprofileでは240,000 BILIをdraw/bind/room/activation/seating共通関数から読む。この値を新しい全profileの自動下限にせず、profileと発効条件に束縛する。fused-attentionの既存Attemptで要求するtrace保持はlicenceから`4W + W_disclose`以上とし、保持約束と予算を受付時に確認する。

native claimの責任horizonは元署名入力と受付rulesetから`Final下限 + window_court`として導く。後続EXEC等が責任を延ばすprofileでは、短い別lifetimeで上書きしない。保持中の未払fee、資本、pending caseをhorizonまで追跡し、条件成立時の支払い、契約に従うrefund、個別slashを別遷移にする。

Panel-licensed Finalの記録専用eventは、対象profileが認めない限りbeacon sourceや合意creditへ計上しない。記録専用行の再読出しを、公開Court条件の成功として扱わない。

## 11. 直列witness filingの時計【提案】

既存accepted cursorが各partの受理後にしか進まないpipelineを対象に、clock version 2では`max(2, maximum_moves) * inclusion_margin`と全byte inclusionを加える案とする。実planでは`max(collection_daa, filing_daa)`等の既存合成を適用し、collect/material/bondとresource identityへ反映する。

旧versionの式・serialization・plan IDを新意味に読み替えない。実搬送上限を越えたplanは拒否し、本文だけでdoor上限を広げない。将来のbatch/prefetch実装を現行の時計の前提にしない。これは提案であり、有効化前に実carrier、全依存、供給、包含、最遅時刻、資源を確認する。

## 12. 共通caseの原子性

共有要求は元root・対象範囲・codecから導くcanonical identityを使い、owner任意のlabelで別義務へ割らない。同じ実資料とdecode済み回答に重ねて払わず、別の合法choiceや応答枝は単に先行ownerが選ばなかったことを理由に消さない。

response eligibilityは当該前提が実際に受理された時刻を保持する。Original再掲、case archived化、別の選択親からの履歴によって期限や資格を作り直さない。初回noticeの等号、terminal material、ready-root opening、金融解消は対象codecの正規境界で検査する。

caseの終端と金融責任の解消は別である。未解決責任、資料保持、返金可能残額、既成立役務を保存し、無関係なclaimの進行は依存関係を検査して継続できる。

## 13. 後発参加の時計と適格な反証

承認前から公開検査を受け付け、承認後も最初のnotice期限までは選出外から初回申立を受理する。期限内に包含したnoticeは元caseに固定し、notice締切後も元の係争hardと予算内で資料応答・証拠・裁定を進める。再掲、再起動、後発参加で時計を更新しない。Final後の処理は受付時profileの事後反証・責任期間に限る。責任や保存の期限だけを根拠に初回noticeを再開しない。

受付時に `D_hard − D_notice ≥ B_data + B_reexec + B_filing + B_court + B_chain` をprofileの同じ時計単位で検査する。最大許可仕事に必要な取得・独立再実行・搬送・裁定・包含の上界と既存profileの境界余裕を確保する。§3のBatch値の適用範囲を保つ。資料要求と既受理応答に予約容量を与え、正当な反証者自身の当選を待たせない。

各実行profileは入力・初期状態、model rootに対するweight位置・型・shape、対象演算（行列積、Attention、正規化、活性化等）、演算間接続、出力列・Stop、Readout・Ticket入力を局所checkerに対応付ける。規範実行と異なる許可traceの最初の相違がどの関係を破るか、元commitmentに対する有界openingと局所再計算で論証する。未対応の関係を持つprofileは公開対象に含めない。

### 当選候補限定Panelとの接続

新policyで個別Court予約を持つのは正式受理された当選候補である。未提出slotの登録義務と資料保持には元の終端規則を適用する。既受理の旧Claimへの申立権を維持する。 受付条件は[RFC-0004 §3](0004-fow1-execution-and-ticket.md)に従う。

## 14. 当選候補の局所証拠契約

EXEC close で当該 profile が有効な新規登録は、署名済み Court 時計に `G14LEVP1` を含める。Node は close の選択枝における設定と一致を要求する。契約は同時に保護する反証件数、1件の局所化に必要な異なる opening 数、必要なモデル断片数、同時に未応答でよい座標数を固定する。登録 decoder の全演算の上界がこの契約に入ることを受付時に検査する。既受理の Original は元の契約で裁定・清算する。

登録 artifact と規範実行契約が固定した inventory、program、tokenizer はモデル共通資材である。Miner と承認する Panel は、当選 Original の四Rootを再現できる入力、出力、各位置の record と tile を台帳外に保存する。資料供給契約は元 Claim の期限と責任主体に残る。各 Node は Original、登録根拠、承認、責任、裁定資料を保持する。台帳へ搬送したモデル断片は認証済み inventory root と葉 index で共有し、最後の保持義務が終わってから解放する。互いに異なる Claim の TRACE は各 Original 自身の commitment で認証する。

監視者は取得済み資料を直接使える。各 opening は四Rootに、子 tile は認証済み親位置に照合する。直接反証には相手の応答を必要としない。単独搬送に収まらない演算証拠は署名・Mass・元期限の制約内で搬送し、Node が局所関係を決定論的に判定する。不足時は誰でも有償で公開要求でき、第三者も履行できる。既存座標への重複要求で新しい予約や支払は生じない。

資料到着の判断は選択枝上の事実による。期限内の正規要求が未解決のまま hard に達した Claim は成功 Final を得られない。未応答枠が一時的に満杯なら再度受付機会を与える。持続的な予算枯渇には元 Claim、適格な未取得座標、有償申立てを束縛した公開記録を用いる。局所ファイルの欠落、署名済み保持宣言、URL、通信 timeout はいずれも判定根拠に含めない。供給者への実回収には契約、資金、包含機会、期限内の不履行の立証が必要である。

有限予約で処理できる異なる反証の数には上限がある。上限を越える有効な異議や包含を妨げる検閲のもとで、全ての正当な Claim の成功を保証しない。公開運用では第三者が資料を取得し、最遅 notice までに申立てを包含できるという前提とその限界を明示する。

### 分割反証と競合時の限界

単一の署名済み取引ペアで検証できる直接反証は、公開openingの残件枠を使わずに裁定できる。独立分割契約のない旧登録で複数ブロックにまたがる場合は、共通のopening・モデル断片を先に掲載し、最後の算術filingで対象と結合する。この間に別の有償要求が座標枠を使い切ると、新たな断片を必要とする反証は裁定まで到達できない場合がある。容量枯渇の適格な記録から未成功終端にできても、計算不正の立証と実回収は別途必要となる。公開可否の判定には、各許容演算の一括搬送上界または競合時にも完結できる分割反証契約を要求する。

### 独立した有償分割反証契約

新規登録は EXEC 公開前に、Claim ごとの分割事件数、証拠本文の最大長、断片長、各断片の最低手数料を署名対象に含める。全登録 slot の当選を想定し、この契約専用に保存・搬送・裁定を予約する。通常の資料要求が先着してもこの予約は消費されない。

反証者は全量を保有する局所 TIR 証拠を対象とし、元 Original、Claim、演算座標、本文 digest、総長、断片数、支払主体、元の裁定期限を固定する。最初の有償断片は notice 期限内に受付し、残りは同一契約の順序で hard 期限まで受け付ける。各断片とその参照の手数料は支払主体が負担する。期限内の部分提出には残りの断片を搬送する機会を残す。全量が揃うと Node は登録された実行条件と元の commitment に照合し、既存 Court の決定論的局所演算で裁定する。実回収の根拠は成立した裁定と責任 lot である。証拠の未完成や無効な申立て自体に Miner・Panel の責任は生じない。

保護されるのは採択した事件数と包含期限の範囲である。独立枠自体がすでに埋まった場合や継続的に包含が妨げられた場合に、後発者全員の回収を保証するものではない。既存 Original の元期限、供給契約、裁定・担保の義務はそのまま履行する。

資料保管者は `misaka palw court-archive save` の出力 `inventoryDigest` をバックアップ先とは独立に保存する。元のジャーナル領域ごと失った場合は、同じgenesisとClaimを指定し、`restore --inventory-digest <digest>` でバックアップの目録を認証する。各本文の長さ・digestも照合し、Panel役務の別名を復元する。既存のローカル目録がある場合は従来どおりそれを使用できる。
