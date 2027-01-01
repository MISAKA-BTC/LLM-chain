# RFC-0015 — DAG・PALWブロック・台帳決済

- 文書日付：2026-11-26（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0015](../adr/0015-dag-awards-and-settlement.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

<a id="gc2-72h"></a>

## 72時間版の先行集計と後続Work（2027-01-01 正式採択・未発効）

[72時間版](0011-gate-c-and-consensus-credit.md#gc2-72h)では確定待ちをJob単位で直列化しない。既存のSecurityParent、ExecutionAnchor、認証済み後続探索、一意索引、差分journalを使う。次の二つの集合を同じ仕事キーに対する排他的な状態として保持する。第二の正規チェーンを作らない。

1. **暫定集合。** 正規Finalと実供給開始のそろった未確定仕事を、元のExecutionAnchor・Work・Attempt、元targetによる整数重み、供給起点、満了点、依存、選択根拠に結ぶ。候補の後続Work量・異なるanchor深度を逐次集計し、既存の検証済み暫定拡張で独立原資の次Jobを進める。暫定量は確定Own・Score、正規の枝比較や同点解消、safe/settled、難易度、pruning、貨幣、外部履行に直接にも間接にも使わない。既存の取消可能なEXEC搬送権は元規則のみで処理する。
2. **確定集合。** 満了索引と未決事件の解消通知から対象を取り出す。既存の認証仕事集合、元の選択根拠・全依存・裁定結果と終端receiptを再検査し、暫定から除く差分と元anchorの確定Ownへの一回加算を同一更新で保存する。旧6時間版の確認を合成しない。同時満了時は元の正規処理順と一意キー順を固定し、上限超過分は未加点のまま次の有界処理へ回す。未決の一件で無関係な満了処理を塞がない。
3. **後続確認。** 元Finalを実際に含む選択履歴で、その後の適格な異なるanchor、当該系列の正の確定Workだけを使う。自己Work・再掲・別枝を重ねない。元仕事の確定前から後続候補を追い、確定済みの後続分は元仕事の解禁時に再照合して利用する。元仕事の満了から探索や72時間をやり直さず、後続仕事自身の経済成熟を求めない。実発行には元の必要Work、深度、原資、frontier等を全て要求する。
4. **撤回。** 適格な係争・供給未履行で対象とその依存を集計から外す。棄却・履行時は元時計で再判定する。反証成立・失効・孤立では寄与を取り消す。再編では影響する集計・終端・anchor・資金差分を一緒に戻し、採用履歴から再構築する。再開・両IBDでは不足原本を取得するまで保留する。

例としてAの供給開始10分後に、AのFinalを含む適格な後続Bの供給が始まれば、阻却事由がない場合の最早満了はAが72時間後、Bが72時間10分後である。二件で144時間待たない。各件の処理・確認深度・経済成熟は別に必要となる。新規Genesisの最初の72合意時間はこの版から確定Workが出ない。既存のbootstrapと検証済み暫定拡張で継続し、安全な根拠が不足する確定は停止する。架空Workで補わない。

## 1. 合意の権限

PALWの正規仕事・権利・合意規則に基づいてDAGを選択する。BFTのモデル採用/停止は対象モデルの認可であり、DNS validator、別BFT ledger finality、reorg vetoを復活させない。

T12の既存profileで有効だったconfirmed anchorの検査、PALW比較との評価順、退役を判定する枝とDAAは履歴再生で保全する。T13では独立DNS/BFT投票・新anchor・reorg vetoの新規生成と受付を撤去し、必要最小の旧readerだけを履歴に限定する。共用のcoinbase決済判定を抽出し、peer discoveryのDNSを巻き添えにしない。MAD2のモデル採否票・暗号更新票にDAG選択権限を付与しない。[RFC-0020 §11](0020-devnet-release-and-migration.md#legacy-paths)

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

### 9.1 旧Ethereumアドレス方式の廃止（ローンチ設計、未発効）

T12 PQ境界後の全口座・資産・管理権限、汎用suite、独立復旧、code許可台帳の正本は[RFC-0001 §10・§11](0001-principles-and-governance.md)。以下のLMC-EVM1とF003は添付実装のv1契約を定義し、境界後の次版がsuite/policy世代を追加する場合もbytes/domainを上書きしない。T12 PQ境界後の未審査コードは合意上の永続実行を拒否し、非永続simulationだけを別扱いにする。自動fee/tip、market返金、旧EOA資産もT12 PQ境界後の認可・移行検査へ含める。

T12 PQ境界以後、正のtipが発生し最終受取先がPQ未登録で審査済み固定コードの受取資格もない場合、当該候補を含むブロック全体を拒否する。別枝の取込み、受取先が受理ブロックと同じ場合、実行がrevertしてもtipが残る場合に同じ規則を適用する。候補だけの除外、没収、別宛先への振替を行わない。tipが0の場合も、他の非ゼロ入金と認可をそれぞれ検査する。旧注文の精算と凍結はRFC-0020 §12.7に従う。


発効後はsecp256k1公開鍵から導出したEOAを送信元・所有資格・新規入金先として受け付けない。EVMの20-byte値はアカウントとコントラクトを識別する内部番号として維持する。外部利用者の所有資格はRFC-0001 §10の完全長native所有者IDとpolicy世代で検証する。台帳上の対応表に一意制約を設け、既存EOA、既存・予約済みcontract、precompile、他所有者との重複を拒否する。単なる160-bit切詰め、一番乗り登録、旧ECDSAによる自己申告では所有権を得られない。CREATE／CREATE2にも同じ占有検査を適用する。

新規取引は版付きPQ envelopeにchain ID、所有者・policy世代、内部送信元、宛先またはcreate、nonce、value、calldata、gas上限・手数料、期限を結合する。Nodeが共通検証器で認可した送信元だけをEVMに渡す。native入金、出金、EVM内LMC移転、POSITION・allowance、代理実行、bridge、バンドル・relayにも同じ境界を適用する。入出金は元の原資・reserve・一回消費を照合する。旧Ethereum署名取引はRPC・mempool・P2P・ブロック受理の全入口で拒否する。RPCの照会、ABI、Solidity、bytecode、通常のopcode・gasおよびERC-20/721のインターフェースは適用可能な範囲で維持する。署名・送信にはPQ対応wallet・SDKを要する。

実装候補の envelope v1 は次の一意の順序を使う。整数はすべて unsigned big-endian とする。

```text
"LMC-EVM1" | genesis[64] | chain_id:u64 | native_owner[64] | generation:u64
| sender[20] | nonce:u64 | expires_daa:u64 | destination | value[32]
| gas_limit:u64 | max_fee:u128 | priority_fee:u128 | calldata_len:u32 | calldata
| ML-DSA-87公開鍵 | SLH-DSA-SHAKE-256s公開鍵 | policy指定の署名
```

destination は生成時に 0 の1バイト、呼出時に 1 の1バイトと20バイト宛先を使う。期限当日は有効とする。取引全体に既存payload上限を適用し、末尾余剰、未知の宛先tag、priority_feeがmax_feeを超える取引を拒否する。署名はcalldata末尾までの本文と現在の所有者・鍵世代・鍵commitment・両署名要否を認証する。内部送信元とnative所有者の結合、鍵世代、方式の有効性は検証ノードが選択枝から取得する。実行時はnonceとgasも検査する。

初期実装の内部番号候補は、domain `MISAKA/evm/account-index/v1` の keyed BLAKE2b-512 にnetwork domainと完全長native所有者を順に入力した先頭20バイトとする。認証済み行には完全長の所有者、世代、鍵commitment、両署名要否を保存する。登録時に現存口座・旧債務・予約済み番号との競合を検査する。衝突時は既存行を保持し、新規登録を拒否する。鍵の交換は同じ所有者の世代を1だけ進める。復元時にも行の所有者と内部番号を再照合する。

旧ECRECOVERの認可、ECDSA permit・meta-transaction、楕円曲線署名・pairingを用いる旧bridge等を保護資産の認可経路から除く。ローンチprofileは該当precompileを無効化または保護資産から隔離し、版付きML-DSA・SLH-DSA検証precompileの入出力、失敗時の挙動、gasと最大入力を固定する。任意bytecodeは旧検証を自前で実装できるため、precompile停止のみで全アプリの耐量子性を保証できない。初回ローンチで正規LMC・POSITIONを保有・操作できる契約は、管理者、実装code hash、許可する委任先とその実装を事前に審査・固定したものに限る。未登録契約、未固定proxy、実行時に任意の委任先へ渡せる契約は対象外とする。登録時だけでなく直接・内部呼出し、delegatecall、契約生成、強制的な残高移動、bridge、allowanceの各経路で固定条件を検査する。境界を実証できない経路は有効化しない。

初回の固定コード実装では、管理者・実装先をruntime bytecode内に固定して審査した契約を対象とする。審査記録はアドレス、実コードhash、許可する委任先を結合し、実行中にも委任先のコードhashを照合する。新規入金と値付きCALLは選択枝のPQ所有者または審査済みコードを受取先とする。初期profileではSELFDESTRUCTによる強制移転と残高付きCREATEを閉じる。残高・登録済み所有者・予約済み役務アドレスに重なるCREATEも拒否する。旧profileで許す非経済実行と、T12 PQ境界後の未審査コード拒否を分ける。T12 PQ境界後では経済的意味を推測して未知コードの永続実行を許可しない。

PQ実行profileではF003の版3でSLH-DSA-SHAKE-256sを検証する。入力は版1バイト、公開鍵64バイト、メッセージdigest 64バイト、署名29,792バイトの順とし、署名domainは `MISAKA/evm/F003/slh-shake-256s/v1` とする。返り値はABI boolで、形式不備にも所定の検証gasを先に課す。旧profileでは版3は未知の版として扱う。公開時のgas単価は別途固定し、F003の既存検証単価を下限とする。

既存EOAの残高・未決入出金・allowance・注文は切替直前の選択枝で棚卸しする。事前に正規のPQ結合を立証できない資産は保全・凍結し、再割当や自動burnを禁止する。旧blockの再生には当時の規則を使用する。切替境界前後で所有者、供給量、reserve、nonce、commitmentの一致をreorg・restart・IBDで確認する。内部番号の割当、旧資産移行、PQ envelope、precompileの詳細と発効DAAは未確定である。

<a id="evm-falcon-envelope"></a>
### 9.2 通常口座のFalcon-512取引（設計決定・実装候補あり・未発効）

[RFC-0001 §10.5.1](0001-principles-and-governance.md#evm-falcon-512)の対象口座に次の形式を割り当てる。整数は符号なしbig-endian。ownerの口座世代とEVM署名鍵の世代を独立に照合する。

```text
"LMC-EVM2" | genesis[64] | chain_id:u64 | crypto_policy_generation:u64
| suite_id:u32 | native_owner[64] | account_generation:u64 | evm_key_generation:u64
| sender[20] | nonce:u64 | expires_daa:u64 | destination | value[32]
| gas_limit:u64 | max_fee:u128 | priority_fee:u128 | calldata_len:u32 | calldata
| falcon_padded_512_public_key[897] | falcon_padded_512_signature[666]
```

宛先tagと期限は§9.1を継承する。初期対象は通常の送金・呼出しに限り、未許可のCREATEを拒否する。先頭から公開鍵末尾までを、鍵文字列 `MISAKA/evm/spend/falcon-padded-512/v2` のkeyed BLAKE2b-512で処理し、出力64 BをそのままFalcon-padded-512で署名する。数値suite IDの割当はRFC-0001 §11に従う。既存の署名domain、precompile番号、ABIを転用しない。

| 適用条件 | 受付 |
|---|---|
| 切替前・過去ブロックの再生 | その位置の元規則を使用し、登録準備中もV2支出を認めない。 |
| 切替後の通常口座 | 現世代に登録されたV2のみ。未登録・失効・鍵不一致・旧V1を拒否する。 |
| 高保護口座 | 既存の両署名必須形式のみ。通常口座用V2を拒否する。 |

RPC、mempool、提案ブロック、受理、実行で同じ発効条件を使用する。payload上限、形式、長さ、余剰bytes、非正規padding、期限、手数料を検査し、選択枝で所有者・世代・鍵・停止状態・nonceを再照合してからcallerを確定する。取引の署名bytesが異なっても同一送信元・同一nonceを二重に消費させない。境界をまたぐ未収録取引は再審査し、旧署名の自動変換や無断再署名を行わない。成立済み注文・未決済の権利は元契約を保つ。

受入試験では、鍵差替え、世代違い、別chain、改変注文、重複nonce、失効と再編、境界前後のrestart・IBDを含める。旧版と同じ売買入力で取引全体のbytes、署名・検証時間、gas、Mass、ブロック内件数、決済時間を別々に測り、所有者・残高・予約・nonceの一致を確認する。署名縮小だけを根拠に検証料金や資源上限を変更しない。

## 10. 係争と不可逆な支払い

同じ選択親・受付世代で異議期間、同batchの申立・失効・依存取消を評価してから当選権利の使用、受賞支払い、safe・settled frontierの進行を判定する。反証が勝ったclaimの寄与を追跡し、不可逆な出力・外部確定が一度も発生していないことを履歴で検査する。

## 11. 事後Court付き有償G14の受賞と経済成熟（2026-12-05 採択、公開未有効化）

通常網で事後Court付きFinalを受け付ける場合、RFC-0020の新規有償契約境界に属する元assignmentと、Originalで受理された事後Court契約の両方を照合する。後から日程profileを切り替えたことだけでは既存slotの受付条件を変更できない。Finalの共通判定は元G14 dutyと承認、Miner/Panel双方の存続lot、未解決の係争、署名済み最終期限を再検査する。

受賞builderは選択枝の成功Finalから元Ticket、Miner/Panelの元責任lot、Court状態、予算と支出可能な原資を再照合する。原資不足は同じ契約で有効期限内に再照合する。受賞受付で一回消費・receipt・原資拘束・予算消費を一括し、reorgで同じ組を取り消す。経済成熟と成熟後の支出/exportは別に追跡する。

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

### 11.2.1 有界成熟選定と探索継続（2026-12-07 隔離実装規範）

本項は独立G05 terms（from_daa、max_original_depth、max_custody_bytes、max_progress_bytes）を隔離profileへ明示して固定する。GC2の発効とG05の発効は別条件であり、旧params identityと旧bootstrap rootを再解釈しない。terms無し又はfrom_daa未満ではcursor・探索・成熟・debitを一切書かず旧byte列を再生する。事前と復元時に未受賞Originalを含む全元契約の深度、全Lと関連行のbyte上限を照合し、上限不足の設定を採用しない。本項は新しいブロック処理の有効化境界と資源profileをネットワーク設定へ固定して導入する。元assignment、原資発行版、署名済み期限、責任lot、配分と経済深度を変更しない。既存4 DBの継承点と有効化DAAは、旧義務の棚卸しと同一候補の境界試験後に固定する。公開発効を兼ねない。

対象集合は親状態の既存MOE3拘束原資行（key `MOE3L || Claim ID`）とする。認証cursor直後のClaim IDをbyte昇順に一件だけ選び、末尾に達したときだけ先頭へ戻る。初回は先頭から始める。空集合では何も選ばない。成熟済み、係争中、価格不成立、探索未完了の場合もcursorを選んだClaimへ進める。候補ブロック内の新受賞をこの選定へ割り込ませない。別の未移行indexを前提にせず、元の拘束行を保持したまま履歴再生できる。

元契約の経済深度dは正値で、当該元policyについて認証された最大値以下を要する。一回の選定で検査するアンカー候補行は最大 `2d+1`。最終成熟gateの再検査d件を予約し、既存候補の再検査を先に行い、その残りで新しい行を読む。最終gateを含めて2d+1を超えない。不適格行、重複行、Court保留行も読取数に数える。積・加算・usize変換はcheckedとし、元policyの上限、serialized byte上限、独立した有界system-work枠とtyped keepメモリ予約を満たせない設定は有効化しない。このsystem-work枠は既存transaction Massや架空のblock-wide work meterへ換算しない。1回の選定・2d+1のanchor照合・親/候補各9個以下のcustody record・親/候補各1個のprogress読取を上限とし、課金callbackはこの専用枠の上限と一回性を照合する。native RAMはallocation-free codec走査、nested原資plan、typed Anchor Vec/BTree identity set/receipt/source解決workspaceから事前予約し、state/deltaのretained ownerまでleaseを保持する。経済深度30を公開の安全値として採択する規則ではない。

Claimごとの探索行は版1、元award、元policy、元深度、次に読むexclusive ordinal、走査終端フラグ、最大d件の候補を保存する。ordinal 0は新しい走査の開始を表し、有効アンカーには用いない。各候補はordinal:u64、Claim:64 B、Final subject:64 B、Final block:64 B、DAA:u64、blue:u64の216 B。整数はBorshのlittle-endianとし、検索行は固定150 Bと候補数×216 Bの厳密長を検査してから復元する。未検査Vec長による割当を行わない。

走査は親状態のordinal indexを新しい方から古い方へ進め、次位置と得られた候補を同じPALW journalへ保存する。新アンカーの到着だけで途中の走査を先頭へ戻さない。元award以前へ到達した走査は終端し、不足していれば次回の選定で現在の最新位置から新しい一巡を開始する。途中で見つかった適格候補は失わずに保持する。候補は支払い前だけでなく各再開時にも、親とCourt適用後状態の同一ordinal・元Final・Claim・選択系列・厳密な後続位置・元期限・未決義務に照合する。失格候補を除き、別の候補を探す。探索途中を「成熟した」「適格アンカーが存在しない」のどちらにも読み替えない。

cursorと探索行は既存MOE3のkernel table 212の `MOE3/v5/maturity-cursor` と `MOE3/v5/maturity-search/ || Claim ID` に保存する。これは選択状態の一部であり、ローカルファイル、gossip到着順、wall clock、RPCの候補指定を入力にしない。undo/redoとpruned復元は元award/policyへの結合、件数・bytes、ordinal順序、重複を再検査する。

### 11.2.2 成熟証跡と原子的な原資処理

最初に成熟条件が成立した候補で、版1のMaturityReceiptを `MOE3/v5/maturity/ || Claim ID` に一度だけ記録する。元Claim・WorkKey・award・Final subject・policy、元EXEC close/slot/reservation、元funding outpoint/額/source DAA/原資版、実UTXOのblock DAA、成熟block/DAA、選択親で既に確定したsafe frontierのblue/hashと厳密にd件の適格アンカーを結合する。候補自身のown-work/nonceで進んだfrontierは当該候補の成熟には使わない。一方、同候補Courtの反証・保留・停止はClaimと元アンカーの資格再検査へ反映する。保存形式は固定506 B（Vec長を含む）とd×216 Bである。receipt自身を含むpost-state rootを内部へ置かず、外側のPALW rootで認証する。

役務支払、市場reserve振替、v2期限後burnは別の用途で一回ずつ記録する。用途別debit receiptは元MaturityReceipt、前入力outpointと額、実UTXO属性、今回の支出額、残余outpointと額、処理blockを結合する。役務を先に、その後に市場成立又は許可された期限処理を適用する。同じClaimの市場成立と期限後burnは排他的である。支払queueへ入れた額と実原資から引いた額、市場reserveの増加と市場debit、burn累計と実減少を別々に一致させる。原資版ごとの残額保全はRFC-0016 §10の規則に従う。

通常processor、template、受理・再生はいずれも、選択親の候補選定、同batchのCourt・取消・回収、親frontierによる成熟再検査、原資計画、PALW更新とUTXO/MuHash更新、commitment検査の順を使う。PALW journalだけ、UTXO差分だけ、multisetだけを先に公開しない。composed UTXO viewで入力を再照合し、残余outpointの重複も確認する。エラー時は候補全体を破棄する。同じ有効profileの通常受理・template投影・再生で適用順を一致させる。G05未発効の旧処理順は保持する。残余outpointは元入力outpointとClaimからのみ導出し、candidate block/hashを用いない。

元LockedAwardは初期契約と受取planの証跡として保持する。終端復元では、元の初期AwardReceiptへ戻した開き、MaturityReceipt、用途別debitの連鎖、最終AwardReceipt、市場・POSITION・役務queue・burn累計、残余UTXOの全対応を検査する。未成熟専用assertionを緩めるだけで終端snapshotを受理しない。原資UTXOのblock DAAとIssuedFunding.source_daaは異なる時計なので等号を要求しない。前者は残余UTXOへ保持し、後者は元原資版・役務policyの照合に使う。

2026-12-07に別途承認された新GC2登録専用worker購入予算Dの失権は、元契約への明示承諾markerを必要とする別の処理とする（T12_REWARD_FORFEITURE_PROPOSAL.md、RFC-0016新GC2節）。本項の成熟処理だけで旧Lへ報酬没収・別人への配分を追加しない。係争又は不正の成立で未実行の成熟・支出を停止し、元Ticket消費、拘束原資、未決責任、成立済み役務権を保持する。

### 11.3 発効前の照合

資源に余剰がある隔離4ノードで、事後Court期間の重なる実SmolLM2 Claimを通常経路で連続受賞させる。各ブロックのhash、元Final、Ticket一回消費、原資、拘束出力、UTXO commitmentとPALW rootを4ノードで照合する。0件でも正常受賞し、成熟深度未満・対象位置未到達・適格係争中の支出は拒否され、正規成熟後に一回だけ決済されることを確認する。失効直前と同境界、重複、同ブロックの申立優先、後発有罪と正当な最遅反証、並行容量の超過、別枝での競合、restart・reorg・archival/pruned IBDも対象とする。

## GC2新規契約

この節の選出・受付・期限・会計の規則は、従来のGC2契約に適用する。採択後の版付き新規契約は[最小検証GC2の規則](#最小検証gc2の暫定受賞と決済)に従う。

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

### GC2 隔離v3のヘッダーとcodec

独立した隔離GC2 manifestを採択したnetwork/genesisだけで、発効DAA以後のheader versionを3とする。旧v0/v1/v2は従来のbyte列・hash・PoW前画像を保持する。v3は既存フィールド列の後ろに、次の固定192 bytesをこの順で持つ。

~~~text
contract_id[64] | SecurityParent[64] | ordered_acceptance_root[64]
~~~

contract_idはRFC-0020の全体raw manifestのIDであり、dealerだけのprofile IDではない。三つの値は全て非零とする。空の実効取引列でも正規domain付きdigestを用い、零値を代用しない。旧版に付加拡張、新版の欠落・長さ違反・零値、未知版を拒否する。in-memoryの旧版は全零の固定型を持つが、旧版のBorsh・DB・wireにOption tagや追加長を置かない。

Block IDと各pre-PoW入口は、既存の各前画像末尾へ同じ192 bytesを加える。既存PALW post-PoW commitmentの除外規則は維持する。parents cache経由も同じwriterを使い、不完全なv3を旧hashへfallbackしない。受信全fieldを復元し、形状を検査してからhashを確定する。v3の導入はEVMの発効を意味しない。EVM fieldの許可と実行は元のEVM発効条件で独立に判定する。

HeaderのBorshとserde/bincodeはversionを読んで、旧19fieldのみ、または旧19fieldと固定拡張1fieldを読む。DBのHeaderWithBlockLevelや連続Headerでは、旧版の次のfieldを拡張として読まない。EOF fallbackは禁止する。Hash64の通常binary serdeに付く長さprefixは既存fieldで維持し、新拡張自身は192個のu8 tupleとして固定幅保存する。JSONの新拡張はcontractId、securityParent、orderedAcceptanceRootを持つgc2Extension objectとする。

P2P BlockHeaderのfield21とgRPC RpcBlockHeaderのfield22はbytes gc2Extensionとする。WRPCは旧headerのserializer版6と旧bytesを保持し、新headerだけ版7で固定拡張を末尾に置く。各decoderは未知serializer版、版と拡張の不一致を拒否する。template、submit、block/header relay、IBD、JS/WASM、DBからの再構築で同じ192 bytesを保持する。

### GC2 SecurityParent起点の実効順序v1

正規実行の取り込みblock集合を次で定める。Pastは検証済みDAGの原parentsによる厳密祖先集合であり、SecurityParentを後から旧GHOSTDAG選択親へ置換しない。

~~~text
{SecurityParent} ∪ (PastInclusive(raw parents) − PastInclusive(SecurityParent))
~~~

SecurityParent自身を先頭に置く。残るblockは原parentsの先行制約によるtopological順とし、同時に実行可能な候補間はcanonical hash bytesの昇順で一意に決める。raw parentsの列順、blue work、受信・並列完了順をこの比較に用いない。SecurityParentはraw parents内に存在しなければならない。原parentsの重複、cycle、identity不一致、profile不一致を拒否する。

集合の計算には採択済みmax_merge_groups、max_parent_reads、max_parent_edgesを適用する。headerやreachabilityの不足はVerificationPendingであり、空parents、空merge-set、旧選択親による成功に置換しない。同じplanのblock列をUTXO・PALW・有効なEVM laneへ渡す。宣言したrootを実際のfold結果として再入力してはならない。

実効順序rootの前画像は、SHA3-512へ以下をこの順で入力したものとする。

~~~text
"MISAKA/PALW/GC2/effective-acceptance-order/v1"
| contract_id[64] | SecurityParent[64] | group_count:u32LE
| 各groupの (source_block[64] | accepted_count:u32LE
             | 各受理取引の (index_within_block:u32LE | transaction_id[64]))
~~~

groupは前記planの全blockを同順で含み、受理取引0件のgroupも残す。先頭SecurityParent groupは元coinbaseをindex0として先頭に含む。他groupのcoinbaseは含めない。group内indexは厳密昇順、受理transaction_idは全groupを通じて一意とし、採択済みmax_accepted_transactionsを超える列を拒否する。未受理取引をaccepted列に入れない。既存のsort済みaccepted-ID Merkle rootは別のcommitmentとして維持し、順序rootの代用にしない。

### GC2 Header取得と実fold認証の境界

Header-only取得はprofile、版、発効、hash、raw parents内のSecurityParent宣言までを認証する。通常acceptanceで同じSecurityParent起点の実UTXO commitment、親PALW post-state root、前記実効順序を照合してから、型付けされたaccepted linkを公開する。未検証候補、失敗したfee projection、Header-onlyの宣言から選択storeを更新しない。採掘時の取引再選定でplanやfoldが変わる場合は、順序root・header・pre-PoWを再作成する。

palw_state_rootはSecurityParentのpost-state rootとする。現在blockのpost-stateは自分のhashを含むため、自分のHeaderへ直接入れない。ExecutionAnchorのpost-stateは、そのanchorを実際のSecurityParentとする検証済み直接子から開く。旧native selected-parent readerによるローカルpre-share検査は、GC2 accepted linkの代用にならない。

accepted linkの保存recordにはversion1、profile、block、parent、parent PALW root、UTXO root、ordered acceptance rootを保持する。raw recordのdecodeだけではaccepted linkを作れない。再生時は同じfoldと照合し、pruned復元では当該recordを含む認証済み状態・checkpointを検証する。認証された根拠のない行は保留または拒否する。

### GC2 Gate Cを接続するだけでは不十分な箇所

現行comparatorはsafe frontierのblue score、safe weight、live total、hashの順で比較する。未認証仕事が間接的にfrontier、blue score、anticone、pruning候補へ影響するなら、weightの加算箇所だけをguardしても安全性境界が閉じない。

GC2では「全ての安全性比較は同じ認証仕事集合から導出する」を必須とする。

### GC2 初版の具体的な選択規則

本案の初版は、**明示的な親系列上の認証仕事量を比較する保守的なprofile**とする。DAGの並行搬送・参照は維持できるが、GHOSTDAGの旧安全性順序をそのまま維持する小修正ではない。この変更はRFC-0015の独立した採択事項とする。

1. 新headerはSecurityParentを明示し、生成時に固定する。raw blue workを見て後からSecurityParentを変更しない。
2. 正規ledgerの親系列とSecurityParent系列を一致させる。Node内部に二つの「正規チェーン」を作らない。
3. DAG mergeで取り込む取引集合・順序・実効state rootはheader文脈に固定する。祖先であるだけでは、UTXO消費や受賞が実効状態に残ったとみなさない。
4. Gate C認証仕事wの支持先a(w)は、EXEC前に固定したExecutionAnchorとする。
5. wをどのcarrierへ掲載してもa(w)は変わらない。

各anchor Aについて、

\[
\operatorname{Own}(A)=
\sum_{\substack{w:\ a(w)=A\\w\text{が有効・一意}}}v(w)
\]

\[
\operatorname{Score}(A)=
\sum_{X\in\operatorname{SecurityAncestors}(A)\cup\{A\}}
\operatorname{Own}(X)
\]

とする。比較候補はOwn(A)>0のanchor、およびbootstrap起点に限定する。

~~~text
compare(A, B):
    first compare Score(A), Score(B)
    if equal compare the fixed anchor hashes by canonical byte order
~~~

frontier高さ、carrier個数、raw blue score、未認証live量、未認証子のhashを上位比較keyやfallbackに使わない。

即時受賞したOwn=0のblockも、現在のsecure headの先にある検証済み暫定拡張として保持・生成でき、次のExecutionAnchorに使える。そのanchorへ正規仕事が付いた段階で初めて安全性の比較候補になる。これにより、未支持の受賞blockを次の仕事で保護する起動経路を確保する。

暫定拡張の選択は、認証されたheadを上書きする別の正規チェーンではない。資源上限内のparent-validな拡張から選択できるが、そのローカル選択、carrier数、暫定深度をsafe/settled・外部確定へ入力しない。新しいsecure headと両立しない暫定作業は通常の孤立作業として扱う。

### GC2 v(w)と仕事量

GC2の安全性比較に用いる初期の規範重みを、事前固定された共通Ticket閾値thetaについて、

\[
v(w)=\left\lfloor\frac{2^{256}}{\theta(w)}\right\rfloor,
\quad 1\le\theta(w)\le2^{256},\quad T(w)<\theta(w)
\]

とする案を採用する。全モデル係数は1であり、実測GPU秒、自己申告FLOPs、Gate C署名者数を掛けない。theta=0は新規当選試行停止とし、除算もcreditも発生させない。

これは**期待される正規Ticket試行数に対応する整数重み**であり、物理的計算量・消費電力・必須演算回数の証明ではない。model・jobごとの正しい一試行の費用差は残る。異なるtarget世代を比較する際の規範正規化として明示し、既存pwu、MOE3報酬、MWA1のCCUへ暗黙変換しない。

thetaは256bit値と上端2^256を区別できる正規表現とする。v、Own、Scoreの初版整数型はunsigned 512bit、checked加算とし、飽和加算・wraparound・浮動小数比較を禁止する。上限を超える入力は事前上界検査で拒否する。thetaは検証された元契約の値だけを読み、certificateの自己申告値で置換しない。

この新しい重み単位の採択を見送る場合、GC2の公開有効化も見送る。別の重み式を実装者が任意に補完してはならない。元profileのtarget生成・更新を使う箇所は、未認証carrierの速度から攻撃者がtargetを操作できないことを別途検証する。

正しい計算の生成能力についての安全性評価はこの単位で行う。安価な正当モデルが重み生成を支配できる場合は、モデル認可・将来profile・目標値の設計問題として評価する。署名多数やSlashで費用下界を証明したとはしない。

### GC2 搬送からの独立と一回性

Gate C証明は専用の有界gossip・取得経路でも伝播でき、現在選択中のcarrierへの包含だけをfork-choice indexへの取込条件にしない。必要な履歴、元登録、割当、元本予約、署名条件は証明の参照から検証する。未知の前提履歴はVerificationPendingとする。

加点に必要な登録権・試行slot・事前拘束枠は、ExecutionAnchorの固定済みSecurityParent履歴から導出する。将来のGate C抽選は、事前拘束済みの一意slotへ決定論的に割り当てる。anchor後の競合枝で同じ権利を別々に予約した証明を、共通anchorのOwnへ合算してはならない。そのような後付け予約は、gossip証明のcredit資格を与えない。

Own/Scoreは観測済み有効証明から再構成するfork-choice indexである。証明の到着ごとに、過去ブロックのstate rootを書き換えない。経済状態・支払い・認証receiptは、選択枝に掲載された正規取引で原子的に更新する。

同じWorkKeyを共通祖先AからB/Cの両枝へ転載しても、加点はAへの同じ一件であり、B/Cの優劣を変えない。Bを支持する新しい仕事には、Bを含む履歴に結合した新しい規範計算が必要である。

過去の署名の時刻・拘束を、署名中の自己申告時刻だけで判定しない。認証文脈と受付世代を元履歴で検証し、[RFC-0018のGC2規範](0018-storage-pruning-and-ibd.md#gc2新規契約)の古い鍵・古いsnapshotの規則を併用する。

### GC2 全consumerへの適用

以下は共通のGC2 eligibility・比較器を使う。

- virtual selected parent、候補探索、block acceptance、miner template。
- safe frontier、settled frontier、EXEC生成credit、経済成熟。
- archival/pruned IBD、pruning point、restart、reorgのundo/redo。
- RPC、EVM safe/finalized、wallet、Studio、indexer、外部払出しgate。

header-only blue workは取得順のhintに限定する。意味上未検証の候補を正規採用しない。未取得は不正とは異なり、保留・資源上限・再取得の状態として扱う。

### GC2 残る証明義務

この選択式は決定的に実装できるが、それだけでcommon-prefix、chain growth、chain qualityが証明されたとは扱わない。

LLMの正しい仕事生成過程、計算再利用、認証遅延、target更新、並行登録、公開順序、partition、mergesetの実効順序を含む安全性分析が必要である。[RFC-0020のGC2規範](0020-devnet-release-and-migration.md#gc2新規契約)の実動試験に加え、この分析が未了なら「安全な公開候補の完成」と判定しない。

### GC2 後続認証の意味

受賞receipt Rを守る後続仕事wは、以下を全て満たす。

1. a(w)の実効ledger状態に、正規のRが存在する。
2. そのanchorと入力文脈を固定した後に、wの未知EXEC値が公開された。
3. その計算のGate Cが成立している。
4. 仕事が一意であり、同じものの転載・再署名でない。
5. wの支持先が、選択された同じSecurityParent系列にある。

Rの後のcarrierに含まれただけの仕事、Rより前に計算済みの仕事、共通祖先だけを支持する仕事は、Rの後続確認へ数えない。

### GC2 確認量と成熟述語

受賞Rについて、規定の後続認証仕事重みと、独立した後続anchorの最小深度を満たすことを要求する。同じanchorに並列仕事を大量に置くだけで、必要な順序上の深度を代替しない。

~~~text
mature_eligible(R, selected_state):
    original_contract_is_valid
    AND own_work_has_valid_GateC
    AND R_is_effective_on_selected_security_history
    AND certified_descendant_work(R) >= confirmation_work
    AND certified_anchor_depth(R) >= confirmation_depth
    AND Court_state(R) == CLEAN_CLOSED
    AND no_unpaid_supply_or_established_liability_for_R
    AND original_budget_and_Ticket_receipts_are_consistent
    AND no_maturity_receipt_already_exists
    AND no_applicable_SAFETY_FAULT
~~~

confirmation_work/depthの公開値は、仕事生成・遅延・攻撃能力の分析から採択する。30という旧試験値を、そのまま安全性定理や公開値にしない。

成熟・支払い・解除の合意述語は、当該blockと選択親から決定論的に得られる認証receipt・証拠集合だけを読む。certified_descendant_work/depthもこの集合から求める。fork-choice indexのローカルgossip集合、未包含証拠、初回受信時刻、ローカルSafetyFaultフラグを台帳状態遷移へ混入させない。no_applicable_SAFETY_FAULTは合意上のFaultReceiptを参照する。

### GC2 支出と外部API

AwardLockedの全出力・派生権利は成熟receiptまで支出不可とする。元本、POSITION、EVM、bridge、内部振替を使う迂回も同じgateを使う。

通常のUTXO送金は暫定履歴上で受付・再送できる。ただし外部サービスに対する確定判定は、対象送金を含む同じ保護履歴の確認から導出する。受賞だけを保護し、通常入金の「確定」表示をlatestに置いたままにしない。

このprofileは台帳BFTによる絶対finalityを新設しない。safe/settledは採択した資源・通信仮定の下での確認状態である。外部APIが厳密な不可逆finalityを要求する場合、その根拠が未採択の間はfinalizedを提供済みと表示しない。latestへのfallbackは禁止する。

### GC2 一回決済

MaturityReceiptには元WorkKey、受賞block/位置、元source、対象出力、正規MOE3配分、解放額、前後state root、契約版を結合する。

再起動・再送・別carrier・reorgで二重mint、二重支払い、二重burnを起こさない。資料だけで成熟可と診断するRPCと、実際に支出できるUTXOの遷移を混同しない。


### GC2 観測済み認証集合の再構成

fork-choice用indexは、bounded archiveの全行をcanonical certificate ID順に読み、各行の同じ原本・共有Panel割当・元予約・独立release・完全署名を歴史ownerで再認証してから再構成する。raw行の保存済という事実は認証ではない。現在の受信DAAや署名subset、carrier hash、DB挿入順をOwn/Scoreの入力としない。同じsemantic certificateは一件であり、承認subsetが変わっても追加加点しない。

全native照合を通ったにもかかわらず同一WorkKey又はAttemptContextKeyに別のcreditが競合する場合、到着順で一方を選ばない。再構成全体をSafetyFaultとして保留し、成功したprefixから候補枝や確定表示を公開しない。これは既存block/rootの自動巻戻しや元本処分ではなく、後発の矛盾を隠して確定を続けないための停止条件である。native assignment以前の偽の元本・別履歴・後付け予約は、この段階へ来る前に元権限の検証で拒否する。

max_observed_certificatesと各frame上限を使い、indexのtyped BTree群とcanonical root writerの記憶域を事前予約し、index自身がleaseを保持する。取得容量が足りないときに証明を捨てた部分集合で勝者を出さない。経済receiptは従来どおり選択SecurityParentの同batch適用と元effect窓に従い、このglobal index更新では期限・拘束・支払いを変更しない。


### T12 GC2: 同じ観測集合の確認 frontier

選出済み secure head から厳密な SecurityParent を遡り、candidate より後の
正の Own を持つ anchor の合計 work が manifest の confirmation_work、
その異なる anchor 数が confirmation_depth の両方を満たす最も新しい anchor を
confirmed head とする。Own=0 の provisional block は深さにも work にも加えない。
同じ anchor 上の複数証明は work を加算するが anchor 数は一つである。
candidate 自身の Own はその candidate の確認量へ加えない。採択済み bootstrap
を下限とし、不足する履歴や上限超過から部分的 frontier を返さない。

secure head・confirmed head・observed-index root・ledger tip は同じ local virtual
publication に固定する。safe/settled/EVM 公開読者が別の観測集合や raw blue depth から
独自に frontier を前進させてはならない。

### GC2の資料配置と合意weight

資料をオフチェーンから供給する場合も、正規のGate C認証が成立するまで当該仕事の合意weightは0とする。正常なG14承認、暫定受賞、経過時間、資料の存在は認証を代替しない。認証後は元の一意仕事を選択履歴で再構成し、確認仕事量・深度と経済成熟はそれぞれの述語で評価する。

## 最小検証GC2の暫定受賞と決済

本節の6時間終端・版4の確認証明は当該版に限る。[72時間版](#gc2-72h)の確認に転用しない。

[RFC-0011の新規契約](0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)の有効な一致承認で、正規条件を満たす仕事を暫定承認・暫定受賞に進められる。元Ticketの一回消費と拘束原資を同じ選択枝で照合する。6時間の公開反証窓中は報酬を拘束する。元期限内の適格事件・資料義務があれば、窓満了後も解決まで拘束を維持する。経済成熟、Court終端、原資の一回性が全て成立した後に、MOE3の実支払い・市場振替・POSITION配分を確定する。

後続の認証Workによる成熟条件はこの変更で廃止・緩和しない。仕事量を算出する際は各Workの登録時に固定されたtargetと当該契約の規則を参照する。難易度更新後も受理済みWorkの重みを現在のtargetで再計算しない。2026-12-09の追加採択により、新契約の合意weightと後続確認Workへの寄与は、認証された供給開始から6時間が満了し、元期限内の適格な未決事件と未履行供給義務がなく、当該仕事が不成功でない場合に限る。この状態をCourt確認済みとし、その仕事自身の経済成熟は確認Workの条件にしない。これにより後続Work同士の成熟待ちの循環を避ける。暫定承認・暫定受賞は元Ticketの一回消費と原資拘束を記録するが、Court確認前の合意weightと確認仕事量はゼロとする。元期限内の反証で不成功となった仕事はCourt確認済みへ昇格せず、その仕事に新たなcredit・成熟効果を与えない。実払いはCourt確認に加え現行の後続確認仕事量・深度・元原資の一回性を要求する。ExecCreditは既存I17の明示発効と経済成熟時の一回発行に従い、暫定承認又は6時間満了だけで発行しない。各consumerは同じ選択枝のCourt確認receiptと元target snapshotを照合し、ローカル時計や古い観測で代用しない。過去の正規取引や第三者のPOSITION売買を、事後反証だけで巻き戻す権限は追加しない。独立して成立した正当な役務の支払権を保全し、未決分と待機期間の運転資金を別に確保する。後続の正規採掘開始を前の決済に依存させない。


### 最小検証GC2のCourt確認証明・保持版（2026-12-09追加採択の具体化）

新契約のCourt確認は、元Job・registration・CCU facts・実独立2席署名・固定候補・資料受渡し・6時間窓・適時義務をnative stateから再照合する。通常Court終端で既存WORK/ATTEMPT一意indexへ専用版4のdated receiptを一度だけ記録する。旧P2版1/3のreceiptを新契約に転用しない。仕事の論理selection IDはdomain `MISAKA/PALW/MinimalGC2/confirmed-work-selection/v1` と、元fast profile・registration集合・WorkContext・CertificationSubject・正規CCU bindingから導出する。carrier、同じ仕事の再掲載日時、同じ条件を満たす別署名集合を仕事量に加算しない。

版4の保存幅は従来のdated receiptと同じ266 B（版、Claim、Attempt、selection、受理block、DAA）とする。資格は元のP2再実行受付窓に読み替えず、認証済み公開6時間窓の完了から得る。合意profileの1block当たりcertificate上限を通常P2と共有し、上限に達した新仕事は保持義務を残して後続blockで処理する。これは適時申立ての放棄、資料の早期削除、成功扱いの代替ではない。

伝播frame `MSKGMNC1` は版1、GC2 protocol profile、Claim、元Original block、実receipt受理block、論理certificate IDを固定順に含む330 Bとする。このframeは探索用の生データであり、それ自体を認証証明とは扱わない。受信Nodeは実受理履歴とSecurityParent系列、対象blockのPALW状態を開き、同じnative Court確認を再検証してsealed capabilityを得る。前提履歴が未取得なら保留する。通常foldが成功した際は、frame・PALW差分・UTXO・accepted linkを同一DB batchへ保存し、既存の有界inventory/取得で伝播する。再起動・再構成でも毎回履歴を再検証する。旧P2 threshold証明と新しい独立2役確認は別の認証型であり、2席を旧定足数へ代入しない。


### 最小検証GC2の発行前成熟と専用source

2026-12-10に採択した固定役務料金の精算規則を使う新規Jobは、暫定Final時に元Ticket・責任・reward reservationを拘束し、実通貨のsourceはCourt確認、元manifestの確認Work・異なるEXEC anchor深度、料金の確定が揃った後にのみ作る。旧経路の貨幣AwardReceiptを架空に作って成熟探索を開始しない。探索の起点は元Claimの実native Finalであり、後続のCourt確認済みWorkを元target・同じ選択履歴で計数する。当該確認Work自身の経済成熟は必要としない。

確認証明は元Final、選択親、元Job/Work/Attempt、実確認receipt、元manifestと有界な探索位置に結合し、source作成時と直後のAward消費時にそれぞれ最新の選択状態で再検証する。再起動・巻戻し・IBDでもnative accepted linkとstate rootを用い、raw blue深度、現在target、ローカル成功ログから成熟を再構成しない。

<a id="t13-source-clock"></a>

T13で[時計を分離](0014-exec-schedule-and-capacity.md#t13-clock-separation)しても、Heartbeatの受理、DAA前進、EXEC搬送だけでは正の後続Workを追加しない。発行審査は元契約の確認深度、Court、実払いと未消費予約を再検査する。停止を挟んだ再処理でも、同じsourceから二度発行しない。

新しいcoinbase extra-dataは `MNRISS02 || claim[64]` と任意の既存EXEC trailerを使う。payload subsidyは元CCUから認証する名目額Cであり、通常block scheduleの報酬額ではない。名目C、実払いF、精算R、未発行Uの計算は[RFC-0016](0016-position-market-and-rewards.md)に従う。直後の正規AwardだけがC−Uの実出力を消費でき、sourceが未消費又は非選択枝にある場合はCを全額withholdする。新sourceのCへ旧block subsidyの分配・inclusion bounty・validator配分を重ねず、通常取引feeと旧sourceの配分規則は維持する。加算とwithholdには桁あふれしない演算を使い、未認証の申告額が別の枝の支払いを増やさないようにする。

元source、reservation、精算payer、確認証明、未発行額を専用版の会計sidecarで結合し、通常のUTXO・市場・I17の一回処理へ渡す。既存T12/P2のsource marker、貨幣Award、成熟証跡、配分・残余識別子は変更しない。新しい発行額が0になる場合に名目額を切り上げたり、架空の非ゼロsourceを作ったりしない。


<a id="palw-safe-recovery-acceptance"></a>

## PALW障害時の合意・送金・回復

対象profileごとに、ブロック受理・DAG選択・safe/settled frontier・通常MISAKA送金の受理と確定・新規PALW仕事・市場決済の依存を列挙する。個別job・役務・市場の障害は影響範囲に閉じ込め、必要な合意条件を満たす通常送金と健全なPALW経路は進行させる。送金のmempool受付、ブロック包含、支出可能な確定を個別に観測する。

同じ合意規則で十分な仕事・認証を確保できない場合、依存する確定を最後の安全な位置で保全停止し、元の資格・定足数・認証条件を満たす回復後に通常経路を再開する。別採掘への自動切替、閾値低下、認証のない加点や確定を禁止する。回復規則と成立条件が未定義のprofileは試験保留とする。回復試験では、経済的抑止と独立に、競合する支払いが二重に確定しないことを照合する。[RFC-0020のG15試験](0020-devnet-release-and-migration.md#mev-and-palw-recovery-acceptance)に判定を定める。


<a id="low-activity-settlement"></a>
### 低活動時の報酬成熟と拘束資金の回復（Mainnet初回必須・未発効）

通常workerは受賞・拘束ごとに元契約版、原資、受賞位置、期限、必要な時計と深度、最後に検査した選択親、進行を妨げる条件を記録する。旧二時計の対象は旧アンカー投影を使い、§11の対象は§11.2の探索を継続する。新規Finalを旧契約の時計に足さない。

| 観測条件 | 通常経路での処理 |
|---|---|
| 探索中、資料欠落、同期不足 | 既存の有界探索・資料復元を再開する。未確認行を不足件数に算入しない。 |
| 後続認証不足 | 同じ契約で数えられる後続仕事と進行中のJobを照合し、下記の独立原資で不足分の処理を開始する。 |
| frontier未到達、係争、未決義務 | 該当する合意・Court・資料処理を継続し、対象原資を保持する。 |
| 元条件成立 | 正規の成熟処理、支払キュー、実出力、予約の解放を各段階で照合する。失権時は元契約の処分に従う。 |

<a id="job-pipeline"></a>
#### 独立Jobの並行進行（P0・Mainnet初回必須・未発効）

各Jobで Job → Claim → 検証 → Final → 成熟 → 決済 の依存関係を元契約に従って管理する。次は独立した4件の進行例であり、同時数の固定値や各段階の所要時間を示さない。

| Job | 観測点1 | 観測点2 | 観測点3 | 観測点4 | 観測点5 | 観測点6 |
|---|---|---|---|---|---|---|
| 1 | 開始 | Claim | 検証 | Final | 成熟 | 決済 |
| 2 | — | 開始 | Claim | 検証 | Final | 成熟 |
| 3 | — | — | 開始 | Claim | 検証 | Final |
| 4 | — | — | — | 開始 | Claim | 検証 |

**報酬成熟・資金拘束。** 独立した後続Jobは前件のFinal、成熟、入金を一律の開始条件にしない。以下の原資条件を通常運転の各開始前にも適用する。選択親で残高、手数料、担保、Ticket、役務、資料、期限と将来の反証対応容量を照合し、競合予約を排除する。前件の出力を実際に消費する場合はその支出条件を待つ。後続Jobの開始によって前件の未決報酬を支出可能にしない。

**Claim上限。** 元契約の件数上限に加え、モデル・支払元・共有役務ごとの予約、検証計算量、搬送量、保管量、同一期限のCourt処理枠を別々に計上する。上限に達した資源を必要とする新規要求だけを保留する。通常workerは未決案件を原期限と正規順序で再検査し、資料復元、検証、反証対応、Final、失効処理を成立条件に応じて再開する。枠ごとに規定の終端を確認して一度だけ解放する。上限到達を理由とした強制Final、予約破棄、別名義への付替えは禁止する。

**低活動時の進行。** 新規Claimの到着に依存せず、起動・定期走査・選択枝更新・役務復帰で未決処理と後続Jobの可否を再検査する。走査量を制限し、継続位置を保存する。必要な時計、正規認証、定足数、資金が不足すれば、対象、最後の進行点、不足量、再開条件を返す。壁時計の経過を合意進行や承認に代用しない。復帰時は署名原本・予約・選択枝を照合して再開する。

<a id="stage-resources"></a>
**工程別の資源解放（P0・Mainnet初回必須・未発効）。** Claim単位の絶対件数上限と資源単位の予約を同時に検査する。各予約を元契約、Claim、用途、所有者、量、解放条件に結合する。再実行完了の受理で残存義務のない演算枠、搬送受理で消費済みの一時転送枠、資料保持満了かつ未決義務解消で保管枠を解放する。再実行や再送の義務が残る場合は必要量を維持する。Court・資金・担保・報酬は各原契約の終端を待つ。未決着件数は規定の終端でのみ減らす。

解放と状態遷移は一回の台帳更新で行い、再編時は同じ単位で復元する。満杯でも既存案件の検証、資料、反証、失効、精算に必要な処理枠を残す。通常workerは新規流入ゼロでも未決案件を再走査し、資源解放後に独立要求を再評価する。ローカル処理完了を合意上の解放に流用しない。

**最後のJobへの備え**　自律運転の開始前に、対象報酬の支払いを待たずに実行可能な後続Jobの原資、手数料、独立した役務、資料保管枠を確認する。対象報酬・拘束中の担保・将来の受賞を原資に含めない。所有者が用途・総額・件数・期限を指定して許可した通常の実需Jobに限る。対象版で有効な場合は、新たな発行債務を伴わない利用者負担の仕事を優先する。再帰的に次の未決報酬を作るだけの計画を終端可能と判定しない。

**再開判定**　選択枝の更新・役務復帰・再起動時に、通常の予約台帳と署名済み取引を照合する。同じ後続Jobを複数の拘束に対して重複発注しない。進行中の分は発注見積りにだけ反映し、適格な後続認証が実際に成立してから元規則で数える。発注ごとに[配賦と原資](0012-bonds-budgets-and-slashing.md#initial-allocation)を再検査し、上限・原期限到達時に追加支出を止める。

**回復不能時の境界**　適格な仕事・資金・検証者がない場合は不足条件を公開し、条件回復時に再試行する。旧版の適格アンカーを新たに生成できない場合は移行審査待ちと明示し、無効な発注を反復しない。旧債務の支払先・残高・責任・取消条件を保存する。代替認証には別途、同等の安全性と一回決済を検証した版付き移行規則とFenceを要する。本規則は時間経過、Heartbeat、他版の認証による解除を認めない。無活動時の決済期限は保証しない。

報酬原資、役務担保、予約ごとに依存する義務を追跡する。独立に解除条件を満たした分は元規則の範囲で解放する。同じ担保に残る引出制限を分割で迂回しない。再編・復元後も成熟証跡、支払い、失権、解放の重複を拒否する。

<a id="palw-exec-tx-settlement"></a>

## EXEC_TX高速化と外部決済の安全境界（2026-12-12 採択・未発効）

[RFC-0014の搬送拡張](0014-exec-schedule-and-capacity.md#palw-exec-tx-expansion)は既存carrierの増枠であり、新たな安全性の単位ではない。EXEC_TX、Heartbeat/BASEの数・raw blue/DAA・暫定hash・署名者数・手数料を独立Own/Score、確認Work/depth、pruning、safe/settled、難易度、報酬、次の推論権へ加算しない。元WorkKeyとExecutionAnchorに結合した新しい正規認証仕事のみ計上する。古いFinal A/B由来の枠を交互に使っても枝の長さを安全性比較の上位key又はfallbackにしない。同じsecure head以下の暫定候補選択は有界な決定論的規則に従い、暫定hash grindingで安全性上の勝者を変えない。

### 暫定状態と外部支出

新規隔離有償 P2 の TX-07 では [隔離用の外部履行要求と原資拘束 V1](proposals/RFC-Isolated-Market-External-Lock.ja.md) を採択した。専用出力の全額と独立した手数料入力を使い、受領証の記録までを対象とする。公開プロファイルと既存 F002 の規則は維持する。

同じcanonical SecurityParent系列のlatest、safe、settledを区別する。市場用settled prefixは全先行状態依存が保護される連続prefixとし、個別資産の追加holdも適用する。別chainや管理者finalityを作らず、latestとsettledのrootを同じpublicationに束縛する。保護済みprefixに未決の拘束recordが存在すること自体は許容し、全Claimの報酬成熟をprefix前進の前提にしない。拘束原資を支出可能にする個別条件は維持し、未成熟Workを成熟判定へ先取りしない。

| 動作 | 暫定履歴 | 決済・外部履行 |
| --- | --- | --- |
| POSITION売買・市場内再取引 | 正規署名、nonce、UTXO、実reserveを検査して暫定実行 | 全先行状態と対象取引が保護された連続prefixに入るまで決済済みとしない |
| 通常LMC送金・市場外振替 | 暫定市場資産からの送金は拒否。既決済原資の要求は元規則で受付・保留可能 | 対象送金自身が正規保護履歴の確認条件を満たすまで確定・外部利用不可 |
| EVM/bridge出金、外部払出し、不可逆なAPI・モデル配布 | 要求拘束のみ。暫定receiptで履行しない | 元原資、要求自身、確認Work/depth、元Court/責任条件、一回消費を照合 |

外部決済は要求・原資拘束と履行を分離。要求IDはnetwork/genesis、owner、資産、額、宛先、nonce、元source、policyに結合。同一IDの再送、別carrier、alias、内部callで重複支払いしない。settled snapshotの残高だけで支出を許さず、latestの先行消費、予約、全holdも控除する。要求自体が保護prefixへ入る前に外部履行しない。relayerは永続idempotency keyと外部受領証を持ち、結果不明時の再送前に履行を照合する。

外部履行済みprefixと矛盾する深いreorg、GC2 SafetyFault、履歴・認証集合の不一致時は出金と確定表示を保全停止し、既払いjournalを消さない。正規復旧と会計照合が未定義なら再開しない。GC2の条件付き安全性を絶対finalityと宣言せず、外部流出後の損失を一般に自動回収できるとは主張しない。

元暫定FinalのCourt不成功は未使用TX枠失効、元仕事のweight・報酬拒否、元責任で処理する。後発反証だけで過去の有効carrier・独立した正規取引を選択的に消す権限は追加しない。既に失効したpermitの新規使用を拒否し、元認可の消失等による実際のcanonical reorgでは[RFC-0016](0016-position-market-and-rewards.md#provisional-market-replay)と[RFC-0018](0018-storage-pruning-and-ibd.md#bounded-provisional-market-storage)の全suffix再生を使用する。

## 複数FinalのDAG合流と支持履歴（2026-12-13）

1. 独立したOriginal・Finalを並行検査する。共通の親を持つ枝でも、取引、正規の役務遷移、認証仕事、受賞・生成権を別に照合する。新たなblock種別や共通祖先への票の付替えを導入しない。
2. 親集合の確定前に、実効順序と共有容量を守れる兄弟を選べる。宣言後はSecurityParent先頭・依存順・同順位のhash bytes昇順の全groupを検査する。競合UTXOは従来のfoldで排除し、受理0件のgroupも順序rootに残す。欠落・上限超過時に宣言済みの枝を間引かない。
3. 別枝の有効なFinalを生かす場合、正規履歴で元のOriginal・承認・予約・期限・支払がすべて有効なまま正規の遷移を行う。現在のmarker契約では別候補への再搬送が必要な場合がある。単なる親参照や支払取引のみの受理からFinalや受賞を合成しない。再搬送時も既存の署名、権限、二重使用防止規則を満たす。
4. 全観測集合で確認した仕事は、その仕事が固定したExecutionAnchorのOwnに一度だけ入る。共通Anchorに独立な重み2と3があればOwnは5。別の競合するAnchorにそれぞれ2と3があれば、共通履歴に加える値は各系列で2と3。片方に5を与えない。後続深度はその系列の厳密な後続にある正の仕事を持つ異なるAnchorだけを数える。別のFinal、取引数、署名数やraw parent数で増加させない。
5. reorg時は旧枝の経済差分を戻し、新枝で元契約に沿って再計算する。全観測の認証仕事と選択枝での経済効果を区別する。欠落履歴や矛盾を含む部分集合で勝者を決めない。再起動・IBD後も同一の完全な入力から同一結果を得る。

## T13の条件付きUTXOとの接続（2026-12-29 設計採択・未発効）

[共通精算規則](0012-bonds-budgets-and-slashing.md#t13-conditional-utxo)を適用する。同じ原資・履行単位の支払に唯一の実支出を割り当てる。既払coinbase、専用支払、条件付き出力を二重に加算しない。未発行枠の復帰で出力を生成せず、発行済みの未成熟額だけを元の成熟・失権条件に拘束する。

## T13の市場とEVMの境界（2026-12-29 設計採択・未発効）

[RFC-0016 §11.9](0016-position-market-and-rewards.md#t13-native-market)を適用する。通常の市場売買はnative注文、予約、清算、払出しで完結する。市場内の暫定再取引に外部支出権を与えない。EVMやbridgeに関する§9の条件は該当する操作・履歴に適用し、nativeのみの注文にEVM入金、Gas、MarketSettleを要求しない。既受理の外部債務を消去せず、同じ金額をnative側から重ねて支払わない。ブロックに含まれるEVM処理の検証義務は維持する。

## T13の受賞とWallet記帳の境界（2026-12-29 設計採択・未発効）

[RFC-0016 §5.1](0016-position-market-and-rewards.md#t13-wallet-award)の対象では、受賞時に元の受取先を固定し、経済成熟、必要な責任解除と内部購入成立後にMiner分をその宛先のWalletへ一度だけ記帳する。元の拘束原資と市場legの消費を維持する。Miner分のPOSITIONに対応する同額のLMC出力や中間移転を追加しない。元の受理版と受取先が再現できない場合は決済を保留する。
