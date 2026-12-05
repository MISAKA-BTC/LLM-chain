# RFC-0004 — FOW1実行・Readout・Ticket・仕事の一回性

- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0004](../adr/0004-execution-bound-ticket-and-work-identity.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 実行と採掘値

固定model/profileについて、`CoreExec(M,P,x)=(y,z,tau)`、`z=Readout_P(規定された推論状態)`とする。yは有用出力、zは同じ推論から取り出す採掘値、tauは規範実行記録である。補助receiptや試行IDをzへ置き換えない。

Readoutの対象層・position・演算後の値・順序・長さ・codec・停止関係を不変descriptorに含める。後から作るRoot/Ticket/receiptを先行実行へ戻す循環を作らない。異なる実装でも同じ試行の正しいy,z,tauは同じになる。

## 2. descriptorとモデル採用

artifact/root、program、tokenizer、入力adapter、数値profile、kernel、Init/Step/Readout/End、全checker、資源上界、TB1の参照規則、Ticket codec、仕事キー、停止・移行規則を一つの不変descriptorへ結合する。

新しいモデル採用はBFTだけで行う。技術互換と正規YESを必要とし、全consumerが同じadmission generation・停止状態を読む。自動解析合格、同名モデル、市場の存在、receiptだけから採用資格を作らない。G-EXECの全局所関係を検証できる条件はBFTでも免除しない。

## 3. 実行からPanelまで

新規採掘登録の受付policyを `TicketQualifiedPanelV1` とする。network別有効化境界以降の登録に適用する。切替の単位はEXEC公開前の署名済み登録である。

1. owner・beneficiary、有限のslot・nonce集合、model・descriptor・入力生成規則、target、期限、資金、受付policy、EXEC/PANEL RoundRefを束縛する。モデル別ルール更新を適用する新profileでは、正規に選択したrule hash/世代と実行descriptorを同じcontext Cへ束縛する。全slotが当選しても元期限を守れる処理量を登録時に確保する。
2. EXECの登録集合を選択枝で固定し、安定化後にshareを公開する。正規certificateのsigma_Eから32 byteの `s=H_FOW1-attempt(Enc(C,sigma_E))` を導き、実入力frameへ含める。
3. Minerは規範推論とReadoutから四Rootと§4のTicketを作る。固定targetを満たす結果だけを採掘Originalとして提出する。未提出slotは元契約の期限・精算に従う。落選だけを理由にslashしない。
4. Nodeは共通の検証器でcanonical形と上限、選択枝の登録・EXEC証明、期限、モデル認可、署名、資金、仕事の一回性を検査する。四Rootと登録から再計算したTicketが提出値に一致し、かつ `T < theta` であることを正式受付前に要求する。同一AttemptKeyの同一Originalは冪等、競合Originalは拒否する。受付と登録予約から個別Claimへの付替えを原子的に行う。
5. 受理済み候補集合、pool、重み、抽選policy、義務を独立PANELの最初の正直share公開前に固定する。落選試行にはPanel割当・再実行・個別Court予約を作らない。
6. producerを除く選出1席が完全再実行し、一致時は承認、不一致時は直接反証、資料不足時は資料caseへ進む。候補受付は計算の正当性を認証しない。成功Finalには公開Courtと資料条件を要求する。成熟・予算等の受賞条件を満たした後に、元のTicketを一回だけ消費する。

PANELはEXECの公開値を再hashした未来乱数ではない。未来乱数の境界はcertificate完成ではなく最初の正直share公開である。公開済みseedを別候補へ付け替えない。

## 4. canonical四Rootと唯一のTicket

R_x、R_y、R_z、R_tauは別domainのcanonical commitmentであり、R_zの全bytesとtraceのReadout/Endを結合する。木形、leaf順、位置、長さ、空値、padding、整数順序を固定する。

```text
T = H_FOW1-ticket(Enc_P(s, R_x, R_y, R_z, R_tau))
Win = (T < theta)
0 <= theta <= 2^256
```

Tは32byteを規定順で読む256bit unsigned integerである。thetaの上端は257bit相当を必要とする。target snapshotは試行前に固定し、当選を見て変更しない。旧Dを写す場合の式は`floor((2^256-1)/D)+1`であり、profileが明示する場合だけ使用する。

署名乱数、carrier、Panel seed、Court nonce、説明文、任意salt、別Merkle形、receiptをTicketの自由fieldへ含めない。仕事量の複数unitを複数Ticketへ変換しない。Final後の再抽選を追加しない。

## 5. 一回性と原子的な会計

同じ実行の再送・再署名・Panel再実行は追加Ticketを作らない。ComputationalWorkKeyはmodel名やaliasだけの変更で新仕事にならず、prefix originと正規位置を含めて照合する。

claim受付時の仕事キー所有、成功後の用途別credit発行、受賞時の権利消費は別段階のrecordにする。各段階では対応する状態・予算・依存・出力を同じ原子遷移で変更する。受付時に全受賞権が消費されたとみなしたり、受賞時に仕事キーを再所有したりしない。

再送、import、restart、reorg、旧新familyのalias、別資金txから同じ仕事の報酬を二重発行しない。旧claimの署名意味を変更しない。

## 6. 正当性・衝突・費用の区別

G-EXECは全規範関係と有界局所反証の接続である。Panelの完全再実行、能動的な正直者、資料、期限内包含、Court処理、native gateに依存する。局所一致又はMerkle opening一つで全体を承認しない。

G-COLLは異なる試行のコアzの衝突特性、G-COSTは正しいTicket入力を安く予測・生成・共有できる経路の評価、G-USEは実用性の評価である。BFTの採否にこれらの証明提出を必須としないが、評価結果・UNKNOWN・既知の反例を消さない。BFT YESを費用下界の定理として表示しない。

費用比較を実施する場合は、descriptor、入力予定、基準実装、機材、費用単位、回数、予算、閾値を先に固定する。前処理、cache、batch、共通prefix、別Jobへの償却、破棄候補を含め、失敗経路を平均で打ち消さない。PASSはその実験範囲の結果であり、全アルゴリズムへの下界ではない。

正しい高速化は算術詐欺ではない。安価な正しい計算の発見は、BFTの採用見直し・停止理由になり得る。高額な証明生成やslashの存在から通常LLM費用を強制したと結論しない。

計算省略経路へのモデル別対策は[RFC-0007](0007-bft-model-admission.md)の専用更新決議で行う。追加のReadout・traceが計算費用の根拠になると主張する場合は、初回Ticket照会前の正しい入力生成へ結合する。当選後だけの追加計算や署名を、落選試行の仕事を強制する対策として扱わない。

## 7. 条件付きの確率

決定的実行とcanonical encodingから、一試行の正しいTicket入力は一つになる。古典Ticketランダムオラクル、事前固定target、返値を見る前に正しい入力であることが定まる相異なる初回照会が高々k件という条件なら、当選確率は`1-(1-theta/2^256)^k`で評価できる。

この式は、任意の予算でk件を生成する費用を証明しない。Qwenへの入力challenge追加、zの長さ、実験で衝突しなかったこと、TB1の予測不能性だけからその下界を導かない。

## 8. 成功効果と移行

モデル採用、元のTB1文脈、選出Panelの完全再実行、公開異議期間、資料義務とCourtを経た成功Final、唯一Ticketの当選、成熟、停止・依存・予算、権利の一回消費を各効果の入口で確認する。

testnet-12の登録済みHEX64では、owner署名対象のEXEC文脈domainの末尾を `registered-hex64/paid/v2` とし、新policyを束縛する。正式な登録境界は、資金付き登録を受理するEXEC closeブロックのDAAとする。Minerの事前生成と包含が境界をまたぎ、署名済み版が合わなければ受付を拒否する。有効化境界 `palw_ticket_qualified_panel_v1` を network の consensus schedule と fork ID に反映する。公開有効化DAAは未設定。

testnet-12 の新規有償登録には、初回設計値として難易度 D=2 と target=2^255 を採択した。Ticket を符号なし256 bitのビッグエンディアン整数として比較し、target 未満を当選候補とする。一致は落選とする。初回 snapshot ID は [固定したJSON](../evidence/palw/testnet12-initial-ticket-difficulty-candidate.json) の全バイト（末尾LFを含む）の SHA3-512 `743d8c130582c901da91b9ce0bccf5542c626b7232dde7287b748bb7b0fa12933df70b0623181a26eae6b41502db0823d3c0a0330441112a9bb0d5ccb576fa93` とする。適用開始は別途確定する公開境界に従う。

旧登録は受付時のDAAにかかわらず登録時の署名・target・期限・予約規則で完結する。既受理Claim、未決Court、既存報酬の意味を保存し、restart・reorg・IBDでは登録policy、受付、予約付替え、一回消費を同じ選択枝から復元する。

切替後の新規入口はFOW1を使い、旧TFO3/AN1/MOR1/旧quantum抽選へfallbackしない。既受理旧claimは元規則で有限にdrainする。旧reader、wire、enumを保つことと、新規旧方式の採掘を許すことを分ける。

## 9. 受入条件

実入力の差替え、偽R_z、Readout位置違い、偽weight index、Stop不一致、Rootの別codec、再署名による抽選増幅、別ownerによる仕事コピー、無認証Final、二重消費を拒否する。正常claimは直接反証の任意対話を実装しなくても完全再実行・承認へ進める。

## 10. 署名済みprefix exportと依存

新規の非genesis prefix再利用を有効化するprofileでは、生成元は受理前にnetwork、work namespace、nonce、自己参照しないbase claim commitment、完全なprefix descriptor、有限の責任・材料期限を署名する。生成元の受理時にconsensusが実claim IDと受理点へ結合し、消費側はその受理済みidentityを署名対象とする。未来の受理blockを先取り署名させない。

exportのcommitmentと生成元の正しい実行を別に検査する。生成元不在や資料Unavailableを、独立入力又は正常なprefixへ変換しない。消費側のhardと材料保持は推移的な全sourceの元署名期限・予約内に収め、新たな消費でsourceの責任を延長しない。

生成元が失効・conviction・未検証終了になった場合は、依存scopeに従い消費側の成功効果を扱う。新しい署名exportは旧claimへ後付けせず、新envelopeと元fenceを記録する。正規系統のreorg、pruning、IBDでexport・消費・原責任の対応を復元する。この依存設計は採択済みであり、有効化は別工程である。

## 11. モデル別ルール更新と一回性

新profileの試行contextは、model登録参照、rule hash/世代、実行descriptor、native選択根拠をEXEC公開前に固定する。同じ試行を旧新契約の両方で採掘しない。契約更新、実装更新、別pack、Panel再実行又は四Rootの再包装だけでは追加の有用仕事としない。

新規受付で、仕事キーの既存所有・prefix origin・正規位置と新旧契約間のaliasを照合する。未知の仕事同一性写像を「新しい仕事」と推定せず、その更新を有効化しない。同じ入力→出力関数の追加Readout・traceだけで新しい採掘機会を作らず、更新後の新規試行には新たな正規登録とEXEC challengeを必要とする。実際に必要となる検証処理の費用は有用推論量と別に計上する。

旧freeze集合・旧claimの有限drainと新規cutはRFC-0007に従う。新ruleで署名し直した旧結果を、新しい受付又は停止解除へ使わない。旧codecへ新fieldを暗黙追加せず、元の署名・hash・readerを保持した明示的な新profileで適用する。

RFC-0009の事後Court契約では、G14の肯定承認と未解決異議等の検査を経たFinalを元Ticketに結び、受付版の成熟・予算・未消費条件で受賞する。2026-12-05採択版の受賞と決済の条件は[RFC-0015 §11](0015-dag-blocks-and-settlement.md#11-事後court付き有償g14の受賞と経済成熟2026-12-05-採択公開未有効化)に従う。後日の反証で当選済みTicketを再生成・再利用しない。

## 12. 新規有償契約のTicket終端（2026-12-05 採択、公開未有効化）

署名済み登録は受付版、元予算予約、受賞可能期間の外側期限と導出式を固定する。元Ticketの一回キーは実行後に導出し、OriginalとFinalで元登録・予約に結合する。正常Final後の受賞期限は[RFC-0015 §11.1](0015-dag-blocks-and-settlement.md#111-受賞の境界とdag安全性)で導出する。未Finalの外側期限は、同じ契約で有効な最終Finalと受賞を保証できる区間から導出し、遅くともquote期限で閉じる。無効な構成を受付時に拒否する。

正規受賞でのみTicketを `Consumed` とする。最終包含DAAの次の選択点で、未受賞の権利は `Expired` に一度移り、元報酬予約の未使用額を正規の会計窓へ返す。期限を飛び越す選択ブロックでも同じ順序で処理する。そのブロックでは失効が受賞検査に先行する。失効はTicket消費・受賞・burnのいずれのreceiptも作らない。失効根拠と元予約への参照を保持し、同じ権利の再提出と予約の再解放を拒否する。親状態に戻るreorgでは期限索引と予約を共に戻す。

失効で反証権、資料義務、回収、元Miner・Panel lotの期限を変更しない。旧契約にはこの状態を遡及適用しない。
