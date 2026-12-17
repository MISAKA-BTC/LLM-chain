# 隔離 GC2 v3 での EXEC_TX 取込み

**2026-12-13 隔離実装と回帰を採択。未発効。** 新規の隔離有償 P2 で最小検証 GC2 を初回導入する場合に限り、既存の EXEC_TX を通常の選択履歴へ取り込む規則を提案する。新しいブロック種別は設けない。公開網・既存台帳・旧契約を変更しない。採択、個別 manifest と発効点の決定、genesis 作成、署名・資金操作、公開有効化・配備はそれぞれ別判断とする。

## 解決する欠落

[RFC-0014](../0014-exec-schedule-and-capacity.md#palw-exec-tx-expansion) の有限な生成権だけでは、EXEC_TX の取引は選択枝に入らない。[通常の round 生成](../../../kaspad/src/palw_round_producer.rs) は [テンプレート変換](../../../consensus/src/pipeline/virtual_processor/processor/evm.rs) で algo 10 の旧版ヘッダーを作る。[ヘッダー検査](../../../consensus/src/pipeline/header_processor/pre_ghostdag_validation.rs) は GC2 発効後に版3を要求し、通常ブロックの親に EXEC を許さない。[現行の実効順序](../0015-dag-blocks-and-settlement.md#gc2-securityparent起点の実効順序v1) は raw parents に基づき、[virtual processor](../../../consensus/src/pipeline/virtual_processor/processor.rs) は GC2 で PXA2 の生成を外し、受理時にも拒否する。

## 採択した隔離規則

1. **契約の識別**　新しい版の GC2 全体 manifest に本規則の版、対象 network・genesis、発効 DAA、TX profile ID、SCHEDULE、有限な資源上限を固定する。全体の正規 bytes から別の contract ID を導出し、対象ノードで一致を要求する。旧 manifest、旧ヘッダー、既存の実効順序 v1 の解釈は保存する。不明版、部分指定、発効境界の不一致、発効済み台帳への後付けを拒否する。
2. **生成**　初版は既存 algo 10 の PXE2・EXEC_TX に限定する。直接親は認証済みの通常ブロック1個だけとし、これを SecurityParent、署名対象の anchor、割当の template anchor に共通に使う。レーン親と入れ子の PXA2 は許さない。既存 GC2 v3 の192 bytes を維持し、この単一親について実効順序 v1 の実行結果、UTXO commitment と親 PALW root を再計算する。この計算は検査用であり、当該 EXEC の取引実行権や正規の accepted link を生じない。
3. **ヘッダーの認証**　現行の [親 root のハッシュ条件](../../../consensus/core/src/hashing/header.rs) は algo 10 を含まず、ヘッダー検査も非零 root を拒否する。本案では版3・algo 10 の非零親 PALW root を既存の親 root 位置で block ID と全 pre-PoW に含め、この組合せを新契約でのみ受理する。ハッシュ入力の選択はヘッダー bytes から一意に決める。従来有効な入力のハッシュを変えない。親・取引・手数料等を再選定した場合は署名前に全 commitment と PoW を再作成する。PXE2 の署名、元 Bond、支払先、SCHEDULE の割当 marker、取引 Merkle root と元の検証条件を維持する。algo 9 の実試行や SLICE に TX 権を付与しない。
4. **取込み**　通常の実 PALW ブロックが coinbase に既存 [PXA2](../../../consensus/core/src/palw_exec_v2_anchor.rs) を付ける。取込み元の取引 Merkle root と pre-PoW に trailer 全体を含める。対象は相異なる直接参照1〜8件で、既存のより小さい上限を優先する。heads は hash 昇順、全件が未取込みの適格な EXEC_TX であり、閉包の集合は heads と一致する。取込み側の SecurityParent までの正規系列に各 anchor が存在すること、元の span・包含期限・profile・署名・権限を検査する。既存の閉包順（round、permit index、block hash）で count と root を再計算する。欠けた本文・履歴は VerificationPending とし、重複・不適格・不一致を含む宣言は拒否する。producer は未確認の候補を外して通常処理を続けられる。
5. **実効順序**　取込み側の raw parents から v1 と同じ group 列を先に導出し、その末尾に検証済みの閉包順で全 EXEC group を付ける。raw parents と GHOSTDAG は変更しない。取込みブロック自身の通常取引や、別枝の PXA2 を再帰的に追加しない。受理取引0件の group も残し、先頭 SecurityParent 以外の coinbase を含めない。group 内の元 index 昇順と全体の受理 TxID 一意性を維持する。PXA2 があるときだけ、次の SHA3-512 を取込み側の ordered_acceptance_root とする。各 group の bytes は RFC-0015 の v1 と同じとし、件数を検査してから連結する。PXA2 がない場合は従来の v1 を使う。

~~~text
"MISAKA/PALW/GC2/isolated-exec-annex/v1"
| contract_id[64] | SecurityParent[64]
| raw_group_count:u32LE | raw_groups
| PXA2.count:u32LE | PXA2.root[64] | exec_groups
~~~

## 隔離実装の正規入力

GC2全体の識別子は `MSKGC203` に続く Borsh 本文（先頭 u16LE は3）を `MISAKA/PALW/GC2/isolated-protocol-profile/v3` ドメインで確定する。本文の先頭版以外は既存 P2 と同順の各項目に続け、取込み規則版1（u16LE）、Minimal初回発効DAA（u64LE）、TX profile IDとSCHEDULEのcarrier policy ID（各64 bytes）を格納する。P2の役務条件と旧契約・旧ヘッダーの意味は変えない。旧形式は末尾項目を持たない。外側タグと本文の版を照合し、履歴・証明書の上限は元の全体manifestに含める。新規ネットワークのgenesis・発効値・運転は別判断とする。

## 一回性、時計、容量

- 同一の選択親から生成側と受理側が同じ順序を導出する。署名・本文取得と独立な検査は並列化できる。完了順で採否を決めず、競合する原資・nonce・注文・割当は実効順に再照合する。UTXO、手数料、PALW、[MOE3](../0016-position-market-and-rewards.md#provisional-market-replay)、有効な EVM を同じ plan で実行し、実結果と宣言を照合する。取込み済み ID、予算消費、実約定と会計差分を同じ native journal に確定してから通常ブロックの accepted link を公開する。
- 元 WorkKey、Final、唯一 Ticket、予算の子番号、ScheduleId、producer、slot、親と payload を照合する。署名直前と取込み時に元契約上の資格、停止・取消、残枠、期限を検査する。正規に取り込んだ EXEC_TX は受理取引0件でも1枠消費する。同じ予算の同じ子番号を一度しか消費できない。再編では元の差分を undo/redo し、署名 journal を保持する。
- 既存の選択履歴上の RateClock、未来割当、生成・包含・close の各境界、global 1000 ms slot 当たり最大1本を維持する。各 EXEC と取込み元をそれぞれ元の別 slot に計上し、添付件数で時計を進めない。EXEC の件数・署名・手数料から Own、確認 Work/depth、DAA、難易度、報酬、次の権利を増やさない。反証6時間、成熟、決済済み prefix、外部履行条件を維持する。
- [ADR-0014](../../adr/0014-exec-capacity-and-consensus-clock.md) の共有枠で TB1、ROLE、GC2、Court と通常処理の予約を先に守る。raw と添付の合計で group、親読取・辺、取引、Mass、署名、RAM、I/O、保存・再生量を検査する。未取得候補と peer ごとの要求も制限する。上限不足時は新規添付を抑制し、既存の義務を維持する。[RFC-0018](../0018-storage-pruning-and-ibd.md#bounded-provisional-market-storage) に従い、閉包の再検査に必要な本文・順序・割当・消費と差分を保全する。

## 採択範囲の制約と試験

この案は通常の実 PALW ブロックによる取込みに限る。次の適格な取込みまでに10秒を超える区間があれば、その区間の冒頭に送った注文をこの経路で10秒以内に約定できない。EXEC_TX を頻繁に生成しても、選択枝での実行は取込みを待つ。既存の通常運転で取込みの機会が不足する場合、取込み主体や実行時点を変える判断が別途必要になる。Heartbeat・BASE の増発、空ブロック、強制当選、ローカル先行約定で補わない。

採択対象は上記の隔離規則に限る。実装前に manifest の正規形式・各上限、対象 carrier の coinbase 容量と元の許可条件を照合する。実装後は旧版の hash 不変、欠落・競合・再編、再起動、Pruned/Archival IBD を検証する。[TX-01〜09](../0020-devnet-release-and-migration.md#palw-exec-tx-market-acceptance) では元の slot、生成、取込み、消費と4台の全 root を対応付ける。正常窓全体で生成間隔と、初回送信から最も遅いノードの購入・売却反映までを別々に計測する。隔離用の受領証や実出金の条件は本案の対象外であり、600秒以内の出金を達成したとは扱わない。
