# RFC-0015 — DAG・PALWブロック・台帳決済

- 文書日付：2026-11-26（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0015](../adr/0015-dag-awards-and-settlement.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 合意の権限

PALWの正規仕事・権利・合意規則に基づいてDAGを選択する。BFTのモデル採用/停止は対象モデルの認可であり、DNS validator、別BFT ledger finality、reorg vetoを復活させない。

今回の旧経路整理では、既存DNS/BFTを現在の規則のまま統合する。既存profileで有効なconfirmed anchorの検査、PALW比較との評価順、退役を判定する枝とDAA、履歴再生の結果を保全する。退役済みのprofileには再適用しない。MAD2のモデル採否票にはDAG選択権限を付与しない。[RFC-0020 §11](0020-devnet-release-and-migration.md#legacy-paths)

同じ親状態、ブロック本体、適用policyから全Nodeが同じ遷移とPALW state rootを計算する。RPC応答や外部サービスの「承認済み」を合意状態の代替にしない。

## 2. 受賞ブロックの条件

受賞候補は元claim、model/profile、正規Ticket、当選権利、仕事キー、producer/beneficiary、選択親、報酬原資、署名を束縛する。validatorは親状態からFinal、公開Court条件、成熟、現在の停止/取消、期限、予算、未消費を再計算する。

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

初回の固定コード実装では、管理者・実装先をruntime bytecode内に固定して審査した契約を対象とする。審査記録はアドレス、実コードhash、許可する委任先を結合し、実行中にも委任先のコードhashを照合する。新規入金と値付きCALLは選択枝のPQ所有者または審査済みコードを受取先とする。初期profileではSELFDESTRUCTによる強制移転と残高付きCREATEを閉じる。残高・登録済み所有者・予約済み役務アドレスに重なるCREATEも拒否する。経済操作のない通常のbytecode実行は継続できる。

PQ実行profileではF003の版3でSLH-DSA-SHAKE-256sを検証する。入力は版1バイト、公開鍵64バイト、メッセージdigest 64バイト、署名29,792バイトの順とし、署名domainは `MISAKA/evm/F003/slh-shake-256s/v1` とする。返り値はABI boolで、形式不備にも所定の検証gasを先に課す。旧profileでは版3は未知の版として扱う。公開時のgas単価は別途固定し、F003の既存検証単価を下限とする。

既存EOAの残高・未決入出金・allowance・注文は切替直前の選択枝で棚卸しする。事前に正規のPQ結合を立証できない資産は保全・凍結し、再割当や自動burnを禁止する。旧blockの再生には当時の規則を使用する。切替境界前後で所有者、供給量、reserve、nonce、commitmentの一致をreorg・restart・IBDで確認する。内部番号の割当、旧資産移行、PQ envelope、precompileの詳細と発効DAAは未確定である。

## 10. 係争と不可逆な支払い

同じ選択親・受付世代で異議期間、同batchの申立・失効・依存取消を評価してから当選権利の使用、受賞支払い、safe・settled frontierの進行を判定する。反証が勝ったclaimの寄与を追跡し、不可逆な出力・外部確定が一度も発生していないことを履歴で検査する。
