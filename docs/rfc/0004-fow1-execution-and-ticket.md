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

有償slotの登録者は認可済み配分・支払元・費用上限と元roundを公開前に固定する。EXEC closeで全当選可能slotの予約が一括成立した場合に限り、認証した元certificateと元targetで規定実行し、四Rootと唯一のTicketを得る。Original締切に達したslotの未使用予約は元契約で一回解放する。未受賞のTicketに受賞消費を記録しない。次の登録には独立roundの公開前固定を要する。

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

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

### GC2 WorkContext

~~~text
WorkContext {
    network_id, genesis_hash, protocol_profile,
    original_contract_hash, registration_id, registration_slot_key,
    execution_anchor_block, execution_anchor_state_root,
    execution_anchor_order_root,
    model_artifact_root, model_descriptor_hash,
    rule_hash, decoder_hash, runtime_semantics_hash,
    input_generator_hash, prompt_commitment,
    exec_round, exec_slot, exec_entropy_commitment,
    ticket_target, resource_envelope, expiry_policy_hash
}
~~~

ExecutionAnchorは、実効取引順序と状態を決定論的に再構成できる既存ブロックを参照する。ここでの再構成可能性は、経済確定済みという意味ではない。対象仕事の将来のGate C認証を使って、その仕事自身の入力anchorを成立させる循環は禁止する。

registration_slot_keyはEXEC前に確定する登録・有限slotの識別子であり、EXEC値を使って後から導出する既存QF1 attemptではない。WorkContextはこの欄を含め、表中の全項目を最初の正直EXEC share公開前に固定する。後でmodel・target・slot・anchor・runtimeを差し替えられない。解放済みEXEC値・最終AttemptContextKey・計算結果をWorkContextへ逆参照させない。

ExecutionAnchorの実効履歴は、その仕事に使う登録、登録slot、凍結した入力契約、事前の元本・役務枠を既に含むことを要する。登録本文は自分を含む将来block hashを要求せず、登録を含むanchorが存在した後に上記WorkContextを固定する。この順序で自己参照を避ける。

### GC2 計算への履歴結合

規範入力の導出に、少なくとも以下のdomain分離を含める。

~~~text
ExecutionContextID = H(Encode(WorkContext))
effective_seed = H(
    domain_GC2_EXEC,
    authenticated_EXEC_value,
    ExecutionContextID
)
canonical_input = InputGenerator(
    original_prompt, effective_seed, frozen_input_parameters
)
~~~

effective_seedとanchor由来の文脈は、規範入力・初期状態と、計算結果へ至る実際のdata flowへ結合しなければならない。外側の署名、使われないmetadata、表示用promptにだけanchorを追加する方法では本条件を満たさない。contextを取り込む入力写像は全bitを正規入力/初期状態へ保持し、短い値への切詰めで多数の文脈を同じ計算へ落とさない。

この条件は、異なるseedが全ての入力で必ず異なる最終回答・Readoutを作ることや、同じ物理計算費用を必ず要求することの証明ではない。計算上の同一性は次のComputationalWorkKeyでも検査する。

InputGeneratorの具体的な演算、byte順、seed消費、token/数値への写像はモデルprofileの規範入力とする。既存の実行規則を変える場合は新ruleとして扱い、旧Claimには適用しない。

### GC2 仕事・認証・搬送を別IDにする

~~~text
AttemptContextKey = H(
    domain_GC2_ATTEMPT, ExecutionContextID, effective_seed
)

ComputationalWorkKey = H(
    domain_GC2_COMPUTATION,
    canonical_numerical_program_and_artifact,
    actual_canonical_input_and_initial_state,
    canonical_prefix_origin_and_positions,
    generation_stop_and_readout_semantics
)

WorkKey = ComputationalWorkKey

SubjectID = H(
    domain_GC2_SUBJECT, AttemptContextKey, WorkKey, OriginalID,
    four_roots_with_counts, canonical_ticket
)

CertificateID = H(
    domain_GC2_CERT, SubjectID, frozen_selection_context
)
~~~

署名の順序・有効subset・搬送取引・carrier block・申立者・再送回数は、WorkKeyや新しいcreditを作らない。AttemptContextKeyとComputationalWorkKeyの両方で一回性を検査する。計算が同じなのに外側のラベルだけが異なる別名登録から二重加点しない。

生のseed、登録ID、modelの別名、rule番号は、実際の数値計算を変えない限りComputationalWorkKeyを増やさない。乱数が計算内部で消費される場合は、そのcanonical初期状態を含める。checker/TRACE包装だけを更新した版については、仕事同一性写像を更新契約に固定する。実行結果から決まるStop・positionは、Gate C完全再実行で正しさを照合した値だけを使う。

完全に正しいprefix再利用や計算最適化を、実際の演算回数を理由としてSlashしない。共有部分があるときの仕事価値は、元profileの計量規則とG-COST評価の問題であり、署名数で解消しない。

## 最小検証GC2との接続

600秒周期の新規契約でも、登録、正規EXEC、期限、資金、有限の資源予約を検査する。登録時に元targetとsnapshotを束縛し、EXEC公開後は書き換えない。正規の推論と四Rootから元Ticketを一度だけ導出し、既存どおり unsigned 256 bitとしてtargetと比較する。Ticketがtarget未満の場合だけ当選候補Originalを提出でき、一致も落選とする。周期に当選0件や複数件があり得る。周期を埋めるためのClaim選出・再抽選・強制当選を行わない。

Nodeは元登録、固定済みsnapshot、四Root、Ticket、資金・期限を通常入口で再検証する。受理した各Claimに対するG14・独立Gate Cと暫定承認は[RFC-0011](0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)に従う。将来の登録に使うtargetは[RFC-0014](0014-exec-schedule-and-capacity.md#最小検証gc2の自然当選と難易度調整)に従い更新し、既受理契約の元Ticket・target・期限は受付時の規則で維持する。

### モデル別targetのsnapshot

[RFC-0013 §10](0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬)を有効にした新規契約では、当該モデルの認可済み基準CCUとグローバルsnapshotから `theta_m` を導出して登録時に固定する。個別JobのCCUを当選条件に掛けず、正規の1試行1Ticketと `Ticket < theta_m` を維持する。

## 同時当選した独立仕事の取扱い（2026-12-13）

同じ600秒の観測区間に適格なTicketが0件でも複数件でもよい。最初の1件を理由に同じExecutionAnchorの別の適格な試行を捨てない。各試行について元の登録、モデル、実行入力、四Root、唯一のTicket、割当時Target、期限と支払元を照合する。再包装、別carrierへの再掲、別の署名部分集合、到着順で同じ仕事を増やせない。

候補ごとに原契約のWorkKeyとAttemptContextKeyを照合する。独立に実行できる検査は並行してよい。競合取引は [RFC-0015](0015-dag-blocks-and-settlement.md) の実効順序で排除する。同一認証の再観測は冪等、同一仕事・試行に矛盾する検証済み認証があれば当該集合からの選択を停止する。観測順で一方を採用しない。実行・検査の並列度は合意入力に含めない。
