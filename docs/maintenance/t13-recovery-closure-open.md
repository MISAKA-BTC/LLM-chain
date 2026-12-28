# T13　未解消要件と対象外
[全件台帳](t13-recovery-closure-matrix.md)の抽出。各行の対象契約、原本、入口、判定方法と回帰名は各RFCの同じIDにある。採択分の未解消を先に記載し、対象外は末尾に分離した。

## 実装残

| 元要件 | 担当 | 未達理由・再開に必要な判断又は接続 | 対象入力 |
|---|---|---|---|
| [0010/9.7.2/終了](t13-recovery-closure-0010.md) | ②・①③ | U　全役務・残責任の[終了原本と残余の帰属](t13-recovery-closure-0010-terminal.md)をRFC-0010 §11に従い実装し、現在Rと全出力をop12で照合 | 全役務とfraud・P・資本終了 |
| [0010/9.7.2/全額](t13-recovery-closure-0010.md) | ②・①③ | U　全役務・残責任の[終了原本と残余の帰属](t13-recovery-closure-0010-terminal.md)をRFC-0010 §11に従い実装し、現在Rと全出力をop12で照合 | 適格worker・provider・burn・返金・foreign fee |
| [0001/11.7.1/資源](t13-recovery-closure-0001.md) | ②・統合① | [§11.7.2](../rfc/0001-principles-and-governance.md#t13-auth-budget)　全認可入口で回数・バイト・作業量を合算 | 鍵・署名・作業量・AND・txとblock総量、内部失敗も計上 |
| [0001/11.7.1/先取り](t13-recovery-closure-0001.md) | ②・統合① | [§11.7.2](../rfc/0001-principles-and-governance.md#t13-auth-budget)　失敗・キャッシュ・再生時にも同じ上限を適用 | 静的分は割当前、動的分は実行前、料金とcacheで緩和しない |
| [0001/11.8/信頼起点](t13-recovery-closure-0001.md) | ②・統合① | [§11.8.1](../rfc/0001-principles-and-governance.md#t13-trust-anchor)　配布・更新・異議停止と復元時の再照合 | 破綻前commitment・取得・更新・異議停止 |
| [0009/GC2/進行中](t13-recovery-closure-0009.md) | ②・統合① | [§15.2](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　事件と世代の固定、次の連続partだけを受理 | 有償upload、申立途中 |
| [0009/GC2/放棄](t13-recovery-closure-0009.md) | ②・統合① | [§15.2](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　放棄記録と未使用額の一回返還 | upload・進捗期限 |
| [0009/GC2/再利用](t13-recovery-closure-0009.md) | ②・統合① | [§15.4](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　世代別の再割当と旧原本の保全 | 現active・bytes・検証量・総枠 |
| [0009/GC2/全費用](t13-recovery-closure-0009.md) | ②・統合① | [§15.3](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　見積と受取先の照合、終端で差額精算 | 先頭占有、全part、裁定、保存 |
| [0009/GC2/費用分離](t13-recovery-closure-0009.md) | ②・統合① | [§15.3](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　費目・受取先別の残高と一回支出 | 占有料・実費・返金・没収 |
| [0009/GC2/告知起点](t13-recovery-closure-0009.md) | ②・統合① | [§15.1](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　公開原本の照合と再編時の起点再導出 | 初回PublicationReceipt・lease、notice＋upload＋judge＋包含≦resolve＜lock |
| [0009/GC2/進捗期限](t13-recovery-closure-0009.md) | ②・統合① | [§15.1–2](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　原期限での受付・期限掃引の順序を固定 | upload=min(受付＋幅,resolve−judge)、次=min(有効part＋幅,upload) |
| [0009/GC2/不確定終端](t13-recovery-closure-0009.md) | ②・統合① | [§15.5](../rfc/0009-court-and-claim-final.md#t13-gc2-close)　適時事件と供給障害の判定・終端原本 | lockまで不可、未成熟・履行済み・未決・通常送金 |
| [0009/GC2/不成功plan](t13-recovery-closure-0009.md) | ②・統合① | [§15.5](../rfc/0009-court-and-claim-final.md#t13-gc2-close)　原資別の返還・支払・失効を照合 | NOT_CERTIFIED・CERTIFIED_UNSETTLED・INCONCLUSIVE、user・役務・未発行 |
| [0009/GC2/通知](t13-recovery-closure-0009.md) | ②・統合① | [§15.6](../rfc/0009-court-and-claim-final.md#t13-gc2-notice)　通知の送受信と起点・分岐・証拠の再検査 | 自己完結certificate・文脈・反証・信頼起点・旧鍵 |
| [0009/GC2/ローカル停止](t13-recovery-closure-0009.md) | ②・統合① | [§15.6](../rfc/0009-court-and-claim-final.md#t13-gc2-notice)　停止の永続化と署名・外部履行の抑止 | 確定表示・署名・外部送信 |
| [0009/GC2/復帰](t13-recovery-closure-0009.md) | ②・統合① | [§15.7](../rfc/0009-court-and-claim-final.md#t13-gc2-notice)　復旧起点と解除権限を再検査 | 原因修正・profile・anchor |
| [0009/搬送/残工程](t13-recovery-closure-0009.md) | ②・統合① | [§15.4](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　将来の収録・履歴上限の同時判定 | 前区間の未完・未決・再利用後の流入 |
| [0009/ADR/経済評価](t13-recovery-closure-0009.md) | ②・統合① | [§15.8](../rfc/0009-court-and-claim-final.md#t13-gc2-court)　RFC-0012§12.2に沿う集計と不足時の保留 | 相関席同一集計、実損失とp、最大利益 |
| [0010/8.4/交代](t13-recovery-closure-0010.md) | ②・統合① | [§11.2](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)　既得債権を維持したまま担当を切替 | 新purpose・実bond・本人資本 |
| [0010/8.6/返金](t13-recovery-closure-0010.md) | ②・統合① | [§11.3–5](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)　終了原本・所有者別の返還照合 | 実提供分と未提供分・資本期限 |
| [0010/8.8/料金](t13-recovery-closure-0010.md) | ②・統合① | [§11.3–5](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)　実提供原本に基づく未払額の導出 | P未完でも実receipt・適格due・floor |
| [0010/8.9/受入](t13-recovery-closure-0010.md) | ②・統合① | [§11.6](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)　受付・支払・再編を通す回帰と観測 | 全branch・復元・全consumer・負荷 |
| [0010/9.6/初期追加](t13-recovery-closure-0010.md) | ②・統合① | [§11.1–2](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)　本人の原資・先行R・担当開始を一括照合 | join本人と期待原資 |
| [0010/9.12/受入](t13-recovery-closure-0010.md) | ②・統合① | [§11.6](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)　旧契約互換・最大負荷・復元を含む回帰 | 必須試験1〜10・旧互換・最大負荷 |
| [0012/GC2/立証不能](t13-recovery-closure-0012.md) | ②・統合① | [§12.1](../rfc/0012-bonds-budgets-and-slashing.md#t13-gc2-release)　GC2CRT03の終端と担保の対応付け | 元のresolve・lock、適時未了 |
| [0018/市場/実測上限](t13-recovery-closure-0018.md) | ②・統合① | [§11.1–11.1.1](../rfc/0018-storage-pruning-and-ibd.md#t13-market-envelope)　上限の同時検査と4台の測定結果による公開判定 | 最大同時資源と長期suffix |

## 接続待ち

| 元要件 | 担当 | 未達理由・再開に必要な判断又は接続 | 対象入力 |
|---|---|---|---|
| [0001/3/Miner](t13-recovery-closure-0001.md) | ②・①③④ | ③のCLI送出を①で確認。Studioから独立席まで同一版で照合 | 固定入力・署名・資料と責任 |
| [0001/3/選外監視](t13-recovery-closure-0001.md) | ②・①③④ | ③選外の監視・再実行・反証の全操作未照合 | 独立再実行・個別反証 |
| [0001/3/観測単位](t13-recovery-closure-0001.md) | ②・①③④ | ③統合済み。読取先数と実監視者数・Node数・定足数の対応は未照合 | 選出席・実監視者数・Node数・定足数 |
| [0001/3.1/運転継続](t13-recovery-closure-0001.md) | ②・①③④ | ①の提出と決済まで全席停止で同一候補を照合 | 管理停止でも保存した認可と独立worker |
| [0001/6/原資](t13-recovery-closure-0001.md) | ②・①③④ | 0010のJ/A/Uの一般供給・返金と①決済を統合 | 市場・役務・bond・未発行・実回収・既発行 |
| [0001/9.1/移動](t13-recovery-closure-0001.md) | ②・①③④ | ③財布表示 | 旧財布から独立乱数の新財布への通常送金 |
| [0001/9.3/幅](t13-recovery-closure-0001.md) | ②・①③④ | ②と通常・optional gRPCを照合。③各SDKの変換・表示を確認 | block・tx・MerkleはHash64、UTXO専用64B、EVM内部値別 |
| [0001/9.4/配布](t13-recovery-closure-0001.md) | ②・①③④ | ④配布設定と①worker | 同じOS・CPU・ABIで3網共通実行物 |
| [0001/10.2/日常](t13-recovery-closure-0001.md) | ②・①③④ | ①④各役務の旧契約 | native通常と各日常署名はML-DSA-87 |
| [0001/10.3/用途nonce](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 申請、支払、取引nonce |
| [0001/10.4/鍵](t13-recovery-closure-0001.md) | ②・①③④ | ③は公開鍵のみ。独立した秘密保管・復旧資格の再開を照合 | 新規元乱数256bit以上、ML・SLH独立生成と保管 |
| [0001/10.4/資格](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本と③wallet・SDK登録、backup。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 標準wallet・SDKで登録、backup、世代照会 |
| [0001/10.4/復旧](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 元資格・世代・後継・所持・nonce |
| [0001/10.5/利用案内](t13-recovery-closure-0001.md) | ②・①③④ | ③利用者向け導線 | ABI互換と要PQ wallet署名を区別 |
| [0001/10.5.1/発効前](t13-recovery-closure-0001.md) | ②・①③④ | ③端末、④資源と①独立監査 | 乱数・秘密保護・自己検査・外部一致・負荷・復旧 |
| [0001/10.5.2/表示](t13-recovery-closure-0001.md) | ②・①③④ | ③統合済み。利用可否・要移行・移行不能の表示を照合。T12移行は範囲外 | 利用可能・移行必要・移行不能を区別 |
| [0001/11.5/停止](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 事前独立資格・固定rosterのq |
| [0001/11.5/後継](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 別domain・停止ID・plan・前世代・後継・発効DAA |
| [0001/11.5/所有者](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | ACTIVE後に本人の事前許可と所持 |
| [0001/11.5/再開](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 後継世代・鍵、旧停止維持 |
| [0001/11.5.1/同意](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | Terms::enrollの独立資格・取消・後継・正の待機・最大寿命 |
| [0001/11.5.1/申請](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | chain・owner・元世代・停止ID・policy・nonce・期限・所持 |
| [0001/11.5.1/時計](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 受理DAA+待機・最大寿命・重複 |
| [0001/11.5.1/競合](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 申請nonce消費、通常支出と競合交換を停止 |
| [0001/11.5.1/通知](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元と③への同一選択点の通知。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | OwnerHistory::take_notices、原位置と期限 |
| [0001/11.5.1/確定](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | earliest以上・期限以下・未消費・元世代・健全性・所持 |
| [0001/11.5.1/取消](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 事前独立取消資格と申請ID |
| [0001/11.5.1/失効](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 元期限超過と既消費nonce |
| [0001/11.5.1/再編](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 同DAAでも受理順、受理位置・待機・世代・nonceを一括撤回 |
| [0001/11.5.1/権限](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 事前資格・共通依存・支払者・後継状態を分離 |
| [0001/11.6/支払者](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 障害前登録済み独立資格と正規資金 |
| [0001/11.6/入力](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 未拘束UTXO限定、bond・reserve・他人・旧方式混在不可 |
| [0001/11.6/出力](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 同owner釣銭と規定feeのみ |
| [0001/11.6/署名](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 網・genesis・操作・payload・世代・鍵・全入出力・fee上限・nonce・期限 |
| [0001/11.6/許可](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 固定plan列挙操作と費用資格、owner又はq証明 |
| [0001/11.6/原子性](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | UTXO・支払nonce・状態・手数料を一括反映 |
| [0001/11.6/予約](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 標準byte・Mass・検証上限、復旧予約 |
| [0001/11.6/冪等](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 同一payload・決議と再送 |
| [0001/11.6/釣銭](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 後継資格でのみ未拘束釣銭を使用 |
| [0001/11.6/事前資金](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元と③原資準備、①4台確認。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | wallet・委員の通常原資と各段階の搬送見積 |
| [0001/11.6/票V2](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 保留票と搬送費を同時確定 |
| [0001/11.6/適用V2](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 選択枝上のq席・予約・適用費と決議 |
| [0001/11.6/撤回V2](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 元収録逆順に費用・予約・票・適用を復元 |
| [0001/11.7/測定](t13-recovery-closure-0001.md) | ②・①③④ | ①④公開資源表と実測 | q席全署名、時間・鍵・DB・IBD・message・gas・Mass |
| [0001/11.7/分割](t13-recovery-closure-0001.md) | ②・①③④ | 隔離原本の供給元。専用writerに認証済みの隔離選択ログ・元の資金走査・独立資格と予約を供給し、同一親での読戻しまで確認 | 全署名取得後に一決定 |
| [0001/11.8/署名履歴](t13-recovery-closure-0001.md) | ②・①③④ | ①の交代票。③を含む全writerの原本管理を統合 | 署名・曝露・二重署名lockは可逆台帳から分離 |
| [0001/並列/独立](t13-recovery-closure-0001.md) | ②・①③④ | ①統合済み。④の選択順と同じ候補で照合 | 選択親・世代・契約・権限・共有予算・期限・市場順 |
| [0001/並列/実行](t13-recovery-closure-0001.md) | ②・①③④ | ①統合済み。③端末の再送と同じ予約を確認 | 通信別期限・再試行・共有ロック外計算・送信前再照合 |
| [0001/並列/負荷](t13-recovery-closure-0001.md) | ②・①③④ | ①の取込競合のみ。④と同一機器・逐次基準での負荷計測が必要 | CPU・メモリ・通信・DB・接続・queue、処理別上限と優先枠 |
| [0009/9/受入行列](t13-recovery-closure-0009.md) | ②・① | ①の最大許可profileの全条件の同一回帰入口と照合。実行待ちは別 | 偽weight・readout・秘匿・共謀・第三者・最遅・再掲 |
| [0009/搬送/完了境界](t13-recovery-closure-0009.md) | ②・① | 最大仕事・供給停止・復帰・冷温cache・両IBD・最遅競合を①の単一profileで覆う回帰の接続 | 最大分割・圧縮不能・過大展開・cold/warm・再送・最遅競合 |
| [0010/12-10/並列](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | 相手・Job・host接続とin-flight・再試行 |
| [0010/12-10/最悪](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | cold最大Job・異素材・全交代 |
| [0010/12-10/転送量](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | 提供者out・取得者in・共有回線e |
| [0010/12-10/必要帯域](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | Bcap・各wire量・L |
| [0010/12-10/実効](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | Bobs・損失・停止・分位・最大 |
| [0010/12-10/依存](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | 取得→認証→再実行→組立→受理→裁定 |
| [0010/12-10/RAM](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | in-flight・組立・同時IO・再開索引 |
| [0010/12-10/受入](t13-recovery-closure-0010.md) | ②・①③ | D　共用配置の常駐Jobを接続。①③で独立拠点、全資料種別、外部Jobの計画と実消費、実送信量と残容量を突合。[計測条件](t13-material-retention-handoff.md) | 同一Job・四Root・両役務・反証・会計・再起動・両IBD |
| [0012/2/共用見積](t13-recovery-closure-0012.md) | ②・①③ | ③Gatewayの旧見積は確認。Studioと新Job同一見積の受渡しを未確認 | 同じnative入力・上限 |
| [0012/3.5/測定点](t13-recovery-closure-0012.md) | ②・①③ | ①③で準備観測前の欠測、通常枠先行と全経路の最初のPを照合 | A・P・Jのblockと順序、用意済みなら追加0 DAA |
| [0018/共有/ホスト横断](t13-recovery-closure-0018.md) | ②・① | 全ホスト配置と最大流入の実入力D | 単独・兼任・複製・temp・展開・compaction・復旧 |
| [0018/共有/期限と転送](t13-recovery-closure-0018.md) | ②・① | 0010のDと同じ独立拠点・実送信量と全種別の照合 | 送受信・cold・共有回線・再送 |

## 仕様決定待ち

0件。[統合85の仕様決定](t13-spec-decisions-85.md)により25件を実装残へ移した。

## 対象外

| 元要件 | 担当 | 根拠と範囲 | 対象入力 |
|---|---|---|---|
| [0001/7/延期](t13-recovery-closure-0001.md) | ② | 明示延期、別の採択が必要 | 画像・動画採掘と改善 |
| [0001/10.1/専用境界](t13-recovery-closure-0001.md) | ② | T12移行を除外 | 12月14日T12 PQ-I01〜07・PQ01〜17、旧履歴・署名権限 |
| [0001/10.2/重要決議](t13-recovery-closure-0001.md) | ② | 専用決議 | T12の重要BFTは同席の両署名 |
| [0001/10.3/次版](t13-recovery-closure-0001.md) | ② | T12汎用方式更新 | 可変suite集合・AND・資格・後継・状態・nonce |
| [0001/10.4/policy更新](t13-recovery-closure-0001.md) | ② | T12方式更新 | ACTIVE suite集合と現在の両署名 |
| [0001/10.5/旧注文切替](t13-recovery-closure-0001.md) | ② | T12切替条件、T13残余は10.6 | 境界前の注文精算と移行前凍結 |
| [0001/10.5/完全長台帳](t13-recovery-closure-0001.md) | ② | T12の許可台帳。F初期は任意codeの承認なし | 正規bytecode全体・長さ・domainからの完全長値 |
| [0001/10.5.2/直接出力](t13-recovery-closure-0001.md) | ② | 新規Genesisで移行可能な旧直接鍵出力の設定なし | 旧明示鍵の出力は元scriptのまま、破綻後の権利追加不可 |
| [0001/10.5.2/移行](t13-recovery-closure-0001.md) | ② | 旧直接指定出力がない。T12移行除外 | 健全時の同owner移行のみ、元拘束・署名fee上限・入出力一括撤回 |
| [0001/10.6/旧目録](t13-recovery-closure-0001.md) | ② | T12の親目録作成を除外 | 旧EOA・預出金・reserve・注文・LP・POSITION・NFT・token・管理・session・nonce・未払 |
| [0001/10.6/同意](t13-recovery-closure-0001.md) | ② | 隔離T12 Precut V1限定 | 健全旧方式と新鍵所持、chain・原資ID・受取人・nonce・期限 |
| [0001/11.1/権限](t13-recovery-closure-0001.md) | ② | T12専用管理 | MAD2共通基盤と独立用途、票の転用禁止 |
| [0001/11.1/配布](t13-recovery-closure-0001.md) | ② | T12専用管理 | 実装・codec・費用・vector・失敗条件を先行固定 |
| [0001/11.1/SuiteDescriptor](t13-recovery-closure-0001.md) | ② | T12専用管理 | 不変ID・用途・算法・長さ・domain・prehash・上限・依存・vector |
| [0001/11.1/CryptoPolicy](t13-recovery-closure-0001.md) | ② | T12専用管理 | 世代・許可集合・AND・状態・境界・旧hash・証明・plan |
| [0001/11.1/AccountPolicy](t13-recovery-closure-0001.md) | ② | T12汎用方式 | owner・世代・通常と復旧資格・nonce |
| [0001/11.1/CryptoDecision](t13-recovery-closure-0001.md) | ② | T12専用管理 | chain・操作・世代・proposal・hash・roster・親・期間・発効・結果 |
| [0001/11.1/SignatureJournal](t13-recovery-closure-0001.md) | ② | T12専用管理 | 網・操作・世代・競合scope・票bytes・送信・lock |
| [0001/11.1/循環禁止](t13-recovery-closure-0001.md) | ② | T12専用管理 | 決定証明と署名前payloadを分離 |
| [0001/11.2/全用途](t13-recovery-closure-0001.md) | ② | T12全用途更新専用 | 登録・生成・受付・保存・cache・復元とPALW全役務・通信 |
| [0001/11.3/roster](t13-recovery-closure-0001.md) | ② | T12通常両署名 | n=3f+1、f≥1、q=2f+1、事前固定、投票中変更不可 |
| [0001/11.3/票](t13-recovery-closure-0001.md) | ② | T12通常両署名 | 同一席の全署名・同一本文、世代・用途・網・矛盾を照合 |
| [0001/11.3/交代](t13-recovery-closure-0001.md) | ② | T12通常両署名 | operator・席・独立鍵所持、競合scopeを世代固定 |
| [0001/11.3/決定](t13-recovery-closure-0001.md) | ② | T12方式決議 | 証明・descriptor・契約・資源・DAAを一件化 |
| [0001/11.4/REGISTERED](t13-recovery-closure-0001.md) | ② | T12汎用状態 | 試験と元履歴だけ |
| [0001/11.4/ACTIVE](t13-recovery-closure-0001.md) | ② | T12汎用状態 | 登録・通常・移行・履歴 |
| [0001/11.4/DEPRECATED](t13-recovery-closure-0001.md) | ② | T12汎用状態 | 既存の指定用途と後継移行 |
| [0001/11.4/MIGRATION](t13-recovery-closure-0001.md) | ② | T12汎用状態 | spend_untilと固定窓を照合 |
| [0001/11.4/FROZEN](t13-recovery-closure-0001.md) | ② | T12汎用状態、Fは10.5.1 | 独立した事前資格と認証済み起点のみ |
| [0001/11.4/RETIRED](t13-recovery-closure-0001.md) | ② | T12汎用状態 | 旧方式の新認可禁止、独立復旧は別規則 |
| [0001/11.4/順序](t13-recovery-closure-0001.md) | ② | T12汎用状態 | 配布・登録・専用決定・発効・非推奨・廃止 |
| [0001/11.4/告知](t13-recovery-closure-0001.md) | ② | T12方式決議 | 最小告知、移行・支出・取消期限 |
| [0001/11.5/plan](t13-recovery-closure-0001.md) | ② | T12 EmergencyFallbackPlan | 対象・用途・後継・事前roster・操作・上限・猶予・資格 |
| [0001/11.5/非常時](t13-recovery-closure-0001.md) | ② | 公開fallback未採択 | 単署名限定、次の資格・費用・用途・監査済み復帰 |
| [0001/11.5/役務](t13-recovery-closure-0001.md) | ② | T12限定搬送 | 通信・TB1・Miner・G14・GC2・blockの事前独立資格 |
| [0001/11.5/公開搬送](t13-recovery-closure-0001.md) | ② | 公開費・搬送方式未採択 | 事前独立鍵・健全依存・参加者・有限枠・正規会計 |
| [0001/11.5.1/後継Falcon](t13-recovery-closure-0001.md) | ② | 公開再登録契約未採択 | 確定後のFalcon再登録権限 |
| [0001/11.6/費用V1](t13-recovery-closure-0001.md) | ② | T12隔離V1をV2へ転用しない | 第1入力32488B、以降空、通常16384B維持 |
| [0001/11.6/分割V1](t13-recovery-closure-0001.md) | ② | T12隔離V1維持 | 停止通常、後継は操作A、全票・費用・予約同一block |
| [0001/11.8/独立原本](t13-recovery-closure-0001.md) | ② | 独立復旧原本の公開配布未採択 | 隔離原本を無認証peerで補わない |
| [0009/11/直列時計案](t13-recovery-closure-0009.md) | ② | 提案 | clock v2 |
| [0009/事後/候補値](t13-recovery-closure-0009.md) | ② | 未採択 | 3783 DAA、10分は目標 |
| [0009/GC2/短縮案](t13-recovery-closure-0009.md) | ② | 比較候補 | 1時間 |
| [0010/8.7/番号](t13-recovery-closure-0010.md) | ② | 提案等 | op8〜13・aux151の10〜17とdomain候補 |
| [0010/8.7/op-1](t13-recovery-closure-0010.md) | ② | 提案等 | 8三役付きAccept |
| [0010/8.7/op-2](t13-recovery-closure-0010.md) | ② | 提案等 | 9Result・body0 |
| [0010/8.7/op-3](t13-recovery-closure-0010.md) | ② | 提案等 | 10取消署名 |
| [0010/8.7/op-4](t13-recovery-closure-0010.md) | ② | 提案等 | 11実clock失効 |
| [0010/8.7/op-5](t13-recovery-closure-0010.md) | ② | 提案等 | 12receiptによる精算 |
| [0010/8.7/op-6](t13-recovery-closure-0010.md) | ② | 提案等 | 13新役割と本人資金 |
| [0010/8.7/kind-1](t13-recovery-closure-0010.md) | ② | 提案等 | 10固定termsとorigin |
| [0010/8.7/kind-2](t13-recovery-closure-0010.md) | ② | 提案等 | 11永久poster nonce |
| [0010/8.7/kind-3](t13-recovery-closure-0010.md) | ② | 提案等 | 12消費済Use |
| [0010/8.7/kind-4](t13-recovery-closure-0010.md) | ② | 提案等 | 13用途別資金 |
| [0010/8.7/kind-5](t13-recovery-closure-0010.md) | ② | 提案等 | 14支払leg・party・ordinal |
| [0010/8.7/kind-6](t13-recovery-closure-0010.md) | ② | 提案等 | 15role別署名・lease |
| [0010/8.7/kind-7](t13-recovery-closure-0010.md) | ② | 提案等 | 16headと保持時計 |
| [0010/8.7/kind-8](t13-recovery-closure-0010.md) | ② | 提案等 | 17frameと原本 |
| [0010/8.2/具体値](t13-recovery-closure-0010.md) | ② | 提案等 | policy数値・version・mode番号 |
| [0010/8.2/追加委任](t13-recovery-closure-0010.md) | ② | 提案等 | 別payer・別provider |
| [0010/8.4/追加役務](t13-recovery-closure-0010.md) | ② | 提案等 | Aで実データ・証拠を課金するbridge |
| [0010/8.4/join案](t13-recovery-closure-0010.md) | ② | 提案等 | bounded join方式そのもの |
| [0010/9.4/方式](t13-recovery-closure-0010.md) | ② | 提案等 | NativeOp12NoCaseNoReceiptsV1の採用 |
| [0010/9.4/Template-1](t13-recovery-closure-0010.md) | ② | 提案等 | tx v0 |
| [0010/9.4/Template-2](t13-recovery-closure-0010.md) | ② | 提案等 | input 0の実outpoint |
| [0010/9.4/Template-3](t13-recovery-closure-0010.md) | ② | 提案等 | expected amountとpayer P2PKH |
| [0010/9.4/Template-4](t13-recovery-closure-0010.md) | ② | 提案等 | sequence 0・sigop 1 |
| [0010/9.4/Template-5](t13-recovery-closure-0010.md) | ② | 提案等 | lock time・gas=0 |
| [0010/9.4/Template-6](t13-recovery-closure-0010.md) | ② | 提案等 | lifecycle subnet |
| [0010/9.4/Template-7](t13-recovery-closure-0010.md) | ② | 提案等 | object176・2/1・op12 None・空receipt・77bytes |
| [0010/9.4/Template-8](t13-recovery-closure-0010.md) | ② | 提案等 | sighash 0x82 |
| [0010/9.4/Template-9](t13-recovery-closure-0010.md) | ② | 提案等 | 既存transaction context |
| [0010/9.5/登録](t13-recovery-closure-0010.md) | ② | 提案等 | op14とpurpose tag・署名domain |
| [0010/9.5/Terms-1](t13-recovery-closure-0010.md) | ② | 提案等 | version・revision |
| [0010/9.5/Terms-2](t13-recovery-closure-0010.md) | ② | 提案等 | contract network・ruleset・Assignment・anchor |
| [0010/9.5/Terms-3](t13-recovery-closure-0010.md) | ② | 提案等 | relay ruleset・policy |
| [0010/9.5/Terms-4](t13-recovery-closure-0010.md) | ② | 提案等 | payer bond・principal・refund |
| [0010/9.5/Terms-5](t13-recovery-closure-0010.md) | ② | 提案等 | purposeとtargetの対応 |
| [0010/9.5/Terms-6](t13-recovery-closure-0010.md) | ② | 提案等 | outpoint・期待額・template |
| [0010/9.5/Terms-7](t13-recovery-closure-0010.md) | ② | 提案等 | 登録・受付・保管DAA |
| [0010/9.5/Terms-8](t13-recovery-closure-0010.md) | ② | 提案等 | metadata費・physical・上限 |
| [0010/9.9.1/行](t13-recovery-closure-0010.md) | ② | 提案等 | aux151の19/20・長さ74と16384候補 |
| [0010/9.9.2/DB](t13-recovery-closure-0010.md) | ② | 提案等 | 既存49/4a/4bを維持、4cは候補 |
| [0010/9.9.3/新規移行](t13-recovery-closure-0010.md) | ② | 提案等 | 既存account opt-in |
| [0010/12-07/公開条件](t13-recovery-closure-0010.md) | ② | 提案等 | 公開値と発効境界 |
| [0010/12-10/専用役務](t13-recovery-closure-0010.md) | ② | 提案等 | Seeder・新報酬・新保証 |
| [0012/3.4/T12移行](t13-recovery-closure-0012.md) | ② | T12第21期候補 | 履歴移行 |
| [0012/3.5/旧市場](t13-recovery-closure-0012.md) | ② | T12候補v3・v4限定 | 33520以後の4台共通履歴 |
| [0012/9/最低額](t13-recovery-closure-0012.md) | ② | 提案 | 100000 BILIと残余合計、未採用 |
| [0018/1/新規モデル更新](t13-recovery-closure-0018.md) | ② | 採択後に新旧写像を再照合 | 更新mappingと旧新仕事 |
| [0018/3/認証付き行アクセス](t13-recovery-closure-0018.md) | ② | 新root未採択 | root変更・範囲の完全性 |
| [0018/7/更新投票](t13-recovery-closure-0018.md) | ② | 将来候補 | MODEL_RULE_UPDATE |
| [0018/GC2/完全再実行](t13-recovery-closure-0018.md) | ② | 公開方式の採択なし | 全履歴・仕事・TB1・資本・一回性 |
| [0018/T12/専用境界](t13-recovery-closure-0018.md) | ② | 別網 | 境界親・署名・既存資産と移行 |
