# T13 新規Genesisの直接取得と公開要求

採択版 [RFC-0010](../rfc/0010-materials-and-funded-delivery.md#court-p2p) と [RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md#court-p2p)。公開発効なし。

## 通常入口

供給側の `palw trace-cache --genesis … --claim … serve-openings` は `--listen`、既存の `--material-dir`、採択済み供給者の `--provider-seed` を使う。再生成する場合の `--model` は登録済みRootを確認できる既存資材。選択された公開窓、実供給の記録、元ブロック、四Root、供給者鍵を照合する。開示元は従来のjournalで、期限切れや選択変更時は新しい署名を出さない。旧版の完全アーカイブのServe・Verify・Collectは旧保持契約に限定する。

取得側は通常の `mining paid-hex64` の `operation.stage=material_request` で公開要求と同じ正規座標・2費用入力を指定し、`operation.direct` に既存の供給者の接続先一覧 `providers`、直接通信限度 `max_bytes`、期限 `timeout_ms`、公開手続に残す `public_reserve_ms` を設定する。隔離環境はloopback限定。CLIは公開手続用の2入力を財布と未確定取引、選択台帳で照合する。通常取得の対価は追加請求しない。問い合わせ署名は一時鍵で、資金の支出権を持たない。

既存の範囲符号化で正規順にまとめ、親の開示を共用する。要求IDは公開窓、元Claim、四Root、当事者、座標列とnonceに結び付く。供給者の署名は要求IDと欠落を含む順序付き全応答を拘束する。直接通信の受信者は全件のRoot経路を検査する。確認済みの本文は呼出元のローカル出力 `direct.verified` に返す。全件取得した場合の結果は `direct_verified` で、送信packetを作らない。CLI標準出力は私的資料として扱い、全体中継や公開ログに転記しない。

未解決分は親・選択時刻を再検査して既存の `retained_request` へ渡す。親開示が先に必要な場合や収録可能な先頭部分だけを有償化する場合がある。供給を既に争う場合は `public_dispute=true` で直接通信を待たずに申立可能。署名不一致、切断、無応答だけで処罰・判決・支払を生成しない。公開申立は従来の署名・送信・受理が必要。TirLaneの直接提出と分割提出は既存checkerを使い、GC2 Firstの準備も同じ規範計算で反証成立を照合する。notice・追完と合意受理の規則は維持する。

## 受入と残件

[全46項目](../devnet/verification-46.md)の同じ会期に6モデル×7条件の原本を要求する。署名・取引を含む送信、各Nodeの総受信、証拠本文の合算方法を区別する。単体試験の署名・通信は合成入力。初回Finalの即時観測をこの台帳で遅らせない。

既存のPANEL供給者以外の役務鍵による供給、常駐監査workerの直接取得、私的取得後の自動局所化、原資と収録容量の排他予約、個別の有償履行をまとめる条件付きUTXOの支払・復元、全Node受信量の実測は未完。直接読出しの署名や有償申立の手数料を有償資料の支払receiptに読み替えない。
