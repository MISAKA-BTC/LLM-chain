# 隔離用の外部履行要求と原資拘束 V1

**隔離用 V1 採択・未発効**　2026-12-12。対象は [RFC-0015](../0015-dag-blocks-and-settlement.md#palw-exec-tx-settlement) の外部履行と [TX-07](../0020-devnet-release-and-migration.md#palw-exec-tx-market-acceptance) を検査する新規の隔離有償 P2 環境に限る。既存の公開網、既存の隔離台帳、旧 F002、既存の入金・返金・報酬債務は変更しない。

## 採択範囲

単一の専用テスト用 LMC 出力を全額拘束し、外部事業者に相当する隔離受領先が同じ要求を最大1回記録する。ここでの履行は隔離受領証の発行までとする。実出金、実サービスの権利付与、実鍵・実資産の使用、追加 genesis、署名・資金操作、公開発効は含まない。新たなブロック種別、合意weight、発行、手数料率、独自の確定機構を導入しない。

隔離試験では、保護後に自動で返金できない専用出力を使う。未接続の事業者を理由とした自動返金、再発行、管理者救済は実装しない。試験用資産を清算する実運用の条件は別に定める必要がある。この制約を受け入れられない環境では本版を有効化しない。

## 受付と同一性

1. 隔離用の別発効設定に network、genesis、元の TX profile ID、発効 DAA、用途、許可資産、隔離受領先の識別子、専用の拘束先スクリプト、最大額、未決件数・保持行数・bytes 上限を明記する。設定は発効前に固定し、その正規エンコードを版付きでハッシュして policy とする。未指定・ゼロ・重複・容量不整合は起動を拒否する。既存の profile ID に別の意味を割り当てない。
2. 既存の通常取引の payload に ASCII 8 bytes の `MXLOCK01` と [Request](../../../consensus/core/src/market_external_v1.rs) の固定長 Borsh を格納する。順に network、genesis、owner、asset、amount、destination、nonce、source、policy。識別子7個は各64 bytes、額は最小単位の u128、nonce は u64、整数は little endian。payload は合計480 bytes。余剰・短縮・別表現は拒否する。額は既存の正の LMC 金額範囲にも収まること。
3. source は入力0の元 txid と出力 index の正規 Borsh を、ASCII `MISAKA/market/external/source/v1` に続けて BLAKE2b-512 で識別する。owner は同入力の既存 ML-DSA 公開鍵に対応する native owner。asset と destination は policy で許可した値と一致させる。nonce は同一 owner と policy 内で再利用不可。要求 ID は既存 SDK と同一の BLAKE2b-512(`MISAKA/market/external/request/v1` に続けて Request の Borsh)。署名、carrier、再送、仲介者を ID に含めない。
4. 入力0は額と一致する本人の未使用出力1件。手数料は同一所有者の独立した決済済み入力1件から支払う。出力0は全額を設定済み専用スクリプトに拘束し、釣銭は手数料入力の残額だけを本人へ返す。両入力で既存 ML-DSA の全入力・全出力・payload を束縛する署名検証を実施する。署名の一部だけを検証するモード、任意の別出力、EVM内部呼出しによる代替を許さない。
5. 署名・元UTXO・成熟・Court・既存hold・nonce・競合消費と予約、費用、Mass、検証量を通常経路で照合する。専用拘束先は他の支払先と共用しない。拘束出力の再消費は通常送金、POSITION、bridge、EVMの各入口で拒否する。ローカルな履行結果を合意の受付条件にしない。

## 隔離実装と容量

既存の版2設定の `tx.external_lock` に [LockPolicy](../../../consensus/core/src/market_external_v1.rs) を指定する。省略時は元の ID と入力規則を維持する。元の TX ID を `tx_profile` に記録し、設定全体の Borsh を `MISAKA/market/external/policy/v1`、元の TX ID と policy ID の組を `MISAKA/market/external/profile/v1` でそれぞれドメイン分離して BLAKE2b-512 で識別する。後者を schedule の purpose_domain に束縛する。発効済み台帳への後付けは認めない。

`max_rows` は保持する要求数を数える。1件につき要求行と原資・nonceの2索引を含め 1,280 bytes、全体の設定と拘束合計に640 bytesを見込む。これは論理的な予約量であり、DB圧縮、履歴、復旧用コピー、外部journalの実使用量は別に測る。上限は市場のディスク予算以内に置き、未決上限は保持数以下とする。V1では受領後も台帳上の拘束は残る。未決上限到達時は新たな要求を保留し、受領先の記録による枠の再利用や出力の自動解放を行わない。

## 原子的な状態遷移

| 状態 | 処理と保存 |
|---|---|
| 受付前 | 既存の市場・役務枠を侵食しない範囲で容量を予約。片方しか照合できない場合は保留 |
| 暫定拘束 | 既存の native journal に原資消費、拘束出力、要求 ID、owner と nonce、選択枝での受理位置、会計差分を同時記録。拘束額を流通可能額から除き、拘束残高には一度だけ算入 |
| 未保護で reorg | 共通祖先まで全差分を undo し新枝を正規順に再生。新枝では元署名・元原資・競合・既存期限を再検証。外部への履行はゼロ |
| 保護済み | 同一の検証済み GC2 publication 上で原資と要求自身の受理、順序、連続した settled prefix、元の確認Work/depth、Court、担保、全holdと最新の先行支出を再照合。前進だけで拘束を解かない |
| 履行中・結果不明 | 外部用 journal に network、genesis、policy、保護prefix、source と要求 ID を先に永続化。受領先は要求 ID と source の両方で競合を拒否。再起動後はまず既存の受領証を照会し、照会不能なら保留 |
| 履行済み | 隔離受領先と保存記録の要求 ID と一意な受領番号が一致した時だけ表示。再送で新しい権利や残高を作らない |
| 異常 | SafetyFault、既払いprefixとの矛盾、認証集合・root・受領証の矛盾で確定表示と出金を保全停止。履行journalは reorg、IBD、snapshot復元で削除・巻戻ししない。自動再開しない |

利用可能額は SDK の Funds と同じく、元の settled 残高からその後の先行支出を差し引いた額と latest の小さい方に対し、別件予約とholdを一度だけ控除する。今回の拘束分を含む残高で評価し、自身を重複控除しない。未成熟報酬と暫定売却益を混入させない。市場内再投資の扱いは RFC-0016 に従う。

## 実装後の合格条件

通常 CLI から署名した要求を隔離4台で照合する。保護前の外部履行0件、保護後の同一要求の受領証1件、二重払い0件を必要とする。競合宛先、重複 nonce、原資消失、注文再編、署名後・送信後・受領証保存前の停止、再起動、IBD と深い reorg を含める。4台のUTXO・PALW・EVM・拘束残高・手数料と保存則を一致させ、原資、要求、保護prefix、受領証、停止記録を対応付ける。実際の外部出金や本番用サービス契約の検証はこの試験で代替しない。
