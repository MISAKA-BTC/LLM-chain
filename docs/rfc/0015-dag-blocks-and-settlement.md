# RFC-0015 — DAG・PALWブロック・台帳決済

- 文書日付：2026-11-26（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0015](../adr/0015-dag-awards-and-settlement.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 合意の権限

PALWの正規仕事・権利・合意規則に基づいてDAGを選択する。BFTのモデル採用/停止は対象モデルの認可であり、DNS validator、別BFT ledger finality、reorg vetoを復活させない。

同じ親状態、ブロック本体、適用policyから全Nodeが同じ遷移とPALW state rootを計算する。RPC応答や外部サービスの「承認済み」を合意状態の代替にしない。

## 2. 受賞ブロックの条件

受賞候補は元claim、model/profile、正規Ticket、当選権利、仕事キー、producer/beneficiary、選択親、報酬原資、署名を束縛する。validatorは親状態からFinal、公開Court条件、受付版が受賞に課す成熟、現在の停止/取消、期限、予算、未消費を再計算する。新規の事後Court付き有償契約には§11を適用する。

署名検査、当選確認、権利消費、予算減算、work identity、報酬出力、market適用が必要なprofileではその決済を、同じ原子遷移へ結合する。途中だけ成功して二回支払いできる状態を作らない。

## 3. 通常受理と伝播

producerは通常submitBlock経路を使い、他peerはP2Pで受信して同じ検証を行う。特別な台帳書換え、検証省略、別の強制受理RPCを成功経路に置かない。

初回受理、重複再提出、選択履歴への包含、報酬UTXOの生成、決済を別イベントとして記録する。heartbeat・通常block・既受理block再送をPALW受賞と数えない。

## 4. DAG上の一回性

複数modelや並行siblingの仕事を扱う場合も、canonicalな順序・mergeset上限・期限・認証・消費キーを共通化する。RED取り込みや別親への再掲で同じ仕事のweight・報酬を増やさない。

Panel anchorのproducer特権と採用認可を混同しない。anchor/grinding、遅延claim、認証未成立区間、partition後再合流を含めて合意の収束を評価する。局所実行検証が正しいだけでDAGのcommon-prefixが証明されたとはしない。

## 5. 決済frontier

claim Final、公開Court条件、受賞block選択、報酬出力の包含、safe/settled frontier、支出可能性を別状態にする。報酬出力の受付位置を覆う認証済み後続attempt等、対象profileの決済条件を満たしてからSettledとする。

直前frontierが報酬位置の一つ前まで進んだだけでは決済済みにしない。DAAだけの進行や未認証後続attemptを確定根拠にしない。整数の境界と包含位置はprofileの正規比較を使う。

## 6. 取消とreorg

認証失効、conviction、依存取消によるweight/権利停止は対象scopeへ伝播する。消費済み権利、未成熟報酬、確定済み取引を一律に同じrollback対象とせず、受理時規則に従う。

選択枝から受賞が外れたら旧報酬を現在枝の決済と表示しない。同じ権利を別候補が消費した場合は、署名、claim、権利、Panel、全peer受理を再検査してから観測checkpointを更新する。

保存deltaのundoで親root、redoで子rootと全会計を再現する。市場処理は同じblockの更新前reserveから再計算し、改変された差分を適用・巻戻しの両方で拒否する。

## 7. EVM/native接続

nativeの正規支払・権利をEVM側へ結合する場合も、同じsourceと一回キーを共有する。EVM表示、receipt、pendingの楽観実行から確定native残高を作らない。最終決済は共通frontierと対象会計規則に従う。

## 8. 受入条件

実LLM claim由来の受賞を通常経路で生成し、3peerで同一block hash、選択状態、適用後root、仕事キー、権利消費、予算差分、報酬出力を照合する。重複block、別候補競合、公開異議期間中の受賞、資金不足、選択親変更、再起動、reorg、pruned復元を検証する。

## 9. EVMとnativeの状態境界

EVM状態の正本は対象profileのselected-parent lineageと正規に取り込まれたpayloadである。DAGに本体が存在するだけのpayloadや楽観的RPC結果を確定EVM状態へ含めない。遅延受理・mergesetの取り込み順と再実行範囲はparent選択に結び付け、rollback後に同じ正規順序から復元する。

nativeは8小数、EVMの表示単位は18小数とするprofileでは`EVM_NATIVE_SCALE=10^10`を固定する。deposit/withdrawは実native原資と一回キーに結合する。withdraw額がscaleの整数倍でない場合に無断丸めして通貨を作らない。reserve lock、mint対応、burn対応、native払出しの保存則を同一遷移で検査する。

ヘッダー拡張を採るprofileでは、64-byteの`evm_payload_hash`、64-byteの`evm_commitment_root`を規定順に扱い、`EvmPayload64`、`EvmCommitment64`等の既存domainで照合する。EVM内部の32-byte値をnative Hash64へ暗黙変換しない。EVM署名とnative PQ署名は異なるdomain・実行環境に閉じる。

chain ID、gas schedule、payload limit、script bridge、receipt形式と発効はnetwork policyへ固定する。未採択の並列lane・別finality案を現行の受賞条件へ追加しない。EVMの存在はLLM計算の暗号学的証明を許可するものではない。

## 10. 係争と不可逆な支払い

同じ選択親・受付世代で異議期間、同batchの申立・失効・依存取消を評価してから当選権利の使用、受賞支払い、safe・settled frontierの進行を判定する。反証が勝ったclaimの寄与を追跡し、不可逆な出力・外部確定が一度も発生していないことを履歴で検査する。

## 11. 事後Court付き有償G14の受賞と経済成熟（2026-12-05 採択、公開未有効化）

本節を新契約の共通規則とする。ネットワーク、genesis、発効境界、契約版とpolicy digestを合意設定に固定し、EXEC登録の署名とcloseで選択する。境界をまたいでも受付済みの契約を再分類しない。旧契約の署名、期限、経済規則、未決責任、解除済みlotは元規則で扱う。未知版、前提の欠けた設定、未対応の履歴・checkpointは拒否する。

| 遷移 | 選択状態で検査する条件 | 書き込む結果 |
| --- | --- | --- |
| G14成功Final | 元契約の有効なOriginal、producerを除く選出1席の完全再実行承認、認可、依存、Courtの受付条件、Miner・Panelの責任lot | 成功Finalと仕事の一回帰属、認証済みアンカー。事後Courtの申立期限を固定する |
| PALW受賞 | 選択親の元Finalと同一Ticket、元の仕事・当選・producer・受取先、資格と元Ticket固有の成熟、受賞期限、未消費、未解決の適格反証・資料義務がないこと、責任lot、原資と予算 | Ticketを一回消費し、原資と予算を減算し、受賞receiptと拘束出力を一つの状態遷移で作る |
| 事後Court | 元の申立・資料・裁定期限と署名主体。適時申立から生じた追完権を保持する | 係争・義務・裁定を記録し、経済成熟前の該当出力を停止または裁定処理へ送る |
| 経済成熟 | 受賞位置を覆う認証済み後続仕事、DAGのsafe/settled frontier、対象Claimの事後Court終端、依存・失効・取消を再検査する | 当該受賞原資を会計・支払いの対象にできる。成熟receiptを一回記録する |
| 報酬支出・export | 成熟receipt、元原資に結合した未消費の決済権、一回キー、対象の価格・会計規則 | Native、POSITION、EVM等の効果を一回確定する |
| 責任解除 | 元lotの期限と適時申立に基づく全未決義務・回収の終端 | Miner・Panelのlotを各々一回解放する |

### 11.1 受賞の境界とDAG安全性

受賞は選択親に結合する。同じ候補ブロックで有効な申立、取消、資料義務、失効を受理した場合は、その更新を適用してから受賞を再検査する。親で既に成立した資格と原資を、同じブロックの後続認証や入金で補わない。Miner・Panelの元lotの目的、本人と元同意、元インデックス、保持中フラグ・必要残額を親と適用中の状態で確認する。通常の責任解除で再確保はしない。

受賞の最終包含DAAは署名済みquoteの終端と、元契約が保証する通常責任期間の最終包含DAAの早い方とする。後者は選択枝上の元Finalに対する署名済み幅で導出する。実際の責任が係争で延長されても、受賞期限は延長しない。Final前の外側期限と、Final後の導出期限を同じ契約に束縛する。正規Finalを含むブロックの子から受賞を許す。登録時に、許容する最終Finalと元Ticket固有の成熟から、責任解除とquote終端の前に受賞を包含できる余裕を確認する。[RFC-0004 §5](0004-fow1-execution-and-ticket.md#5-一回性と原子的な会計)

新契約の受賞には、受賞位置より後のアンカーを要求しない。受賞・Ticket消費・拘束出力そのものに新しいsafe weight、safe frontier、EXEC creditを付与しない。DAG選択は既存の選択親・順序・rootと独立の合意credit規則に従い、受賞の観測をsafe/settledと表示しない。後続認証を必要とするfork choice上の効果は、元の保護条件をその効果に維持する。新しいG14認証を利用するDAG効果では、正規の選択枝、対象位置、事後Court終端、必要な認証後続長および依存を従来と同じ安全性の前提で検査する。アンカーの加算だけでsafe frontierを繰り上げない。DAG効果ごとの保護と発効前の収束確認が欠ける設定では新契約を有効にしない。ローカル受理とforkの不可逆確定は別の判定とする。

### 11.2 原資の拘束と成熟

受賞時に実coinbase原資を特定し、予算と出力の所有を拘束レコードに結合する。ブロック受理時のUTXO差分にも拘束を反映する。未成熟原資はモデル・epoch・全体の未決予算に算入し、同じ上限を予約・受賞で二重に使わない。元出力の再支出、同じ原資を使う別受賞、通常coinbase maturity経由の解放、成熟前の市場reserveへの合算・POSITION発行・役務支払・EVM/native exportを拒否する。手数料など原資外の残額は個別に保存する。実際に支出可能な残高は決済まで増やさない。[RFC-0016 §10](0016-position-market-and-rewards.md#10-会計と移行の検証)

経済成熟の基準は対象受賞の包含位置とする。safe/settled frontierが同じ選択系列上の対象位置を覆うことを確認する。参照不能、別枝、対象位置の一つ手前は条件を満たさない。後続アンカーはその位置の**厳密な後**の選択枝上にあり、[RFC-0011 §3](0011-gate-c-and-consensus-credit.md#3-合意決済保存)の有効条件を満たす。受賞、heartbeat、同じ仕事の再掲、深度設定の欠落、DAAだけの進行で後続件数を補わない。設定深度は契約版の正の整数とし、30は初期の検証用値として経済側で評価する。公開の採用値には、認証品質、偏り、partition、reorg、実際のFinal頻度に基づく根拠が必要となる。

対象Claimに未決義務・適格な係争がある間は成熟を止める。後発反証で無効になった拘束原資は元契約の失権会計に一回移す。受賞済みTicketは選択枝上で消費済みのままにする。責任lotの個別slashと拘束報酬の処分を別に計上する。通常責任の終了後も経済成熟前の拘束は残る。release/reorg処理は区別し、別枝では受賞、消費、原資、アンカー、成熟、支払いの差分を選択枝の順序で再計算する。

### 11.3 発効前の照合

資源に余剰がある隔離4ノードで、事後Court期間の重なる実SmolLM2 Claimを通常経路で連続受賞させる。各ブロックのhash、元Final、Ticket一回消費、原資、拘束出力、UTXO commitmentとPALW rootを4ノードで照合する。0件でも正常受賞し、成熟深度未満・対象位置未到達・適格係争中の支出は拒否され、正規成熟後に一回だけ決済されることを確認する。失効直前と同境界、重複、同ブロックの申立優先、後発有罪と正当な最遅反証、並行容量の超過、別枝での競合、restart・reorg・archival/pruned IBDも対象とする。
