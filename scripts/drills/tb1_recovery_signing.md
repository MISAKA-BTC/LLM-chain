# testnet-12 TB1 復旧v1の席別署名（履歴資料）

本手順は既存のv1署名資料を識別・再検証するために保存する。新規の署名依頼・後継計画にはML-DSA-87の共通役務経路を使う。[設計原則](../../docs/PRINCIPLES.md)・[RFC-0006](../../docs/rfc/0006-tb1-randomness-and-release.md)。

保存済みの v1 資料は `tb1_recovery_request.py` で照合する。元の manifest・計画・roster・ruleset・anchor・期間を指定し、`--holder-proofs` に当時の4席分の署名を供給する。元席の認可を確認する場合は `--signature SEAT=FILE` を署名ごとに追加する。検証済みの元席番号は `verifiedOriginalSeats` に出力される。旧 lease の原資・期間・予約は `tb1_holder_lease.py` で確認できる。

現行の初回署名資料は `tb1_common_recovery_request.py` の TB1HCR01 経路で作成する。後継4席の公開鍵を固定し、旧4席のうち3席以上が同一計画を認証する。[初回復旧手順](../../docs/rfc/0006-tb1-randomness-and-release.md)

### 現行CLIでの前任3席の認可

各前任署名者は、後継4席の公開鍵、容量policy、発効境界、期間を独立に照合して確定したassignment digestと、同じ案の `--review-out` ファイルを使用する。各席の鍵がある端末で、ローカルのtestnet-12ノードのJSON wRPCポートを指定する。

```bash
misaka --network testnet-12 mining authorize-tb1-recovery \
  --local-rpc-port "$JSON_RPC_PORT" --custody "$OLD_SEAT_CUSTODY" --seat "$OLD_SLOT" \
  --review-packet "$REVIEW_PACKET" --approved-assignment "$APPROVED_ASSIGNMENT" \
  --output-signature "$DETACHED_OUT"
```

CLIはローカルノードのgenesis、合意パラメータ、選択sinkでの復旧previewを照合し、従来と同じ永続journalへ署名対象を固定する。生成物は当該1席のML-DSA-87署名。組立者は異なる旧席の署名を同じassignmentに対して照合し、公開用certificateを作る。署名依頼側に秘密鍵を渡す工程はない。

### 署名済み初回certificateの搬送

組立済みの `TB1RCV03` と、TB1復旧用として支出が認められた手数料入力を使う。FUNDINGは鍵登録と同じJSON形式。ローカルJSON wRPCと通常CLIのwRPCは同じ選択sinkを参照する。最初のコマンドは既存の前任署名を検証して手数料入力を署名し、提出用packetを保存する。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining fund-tb1-recovery \
  --local-rpc-port "$JSON_RPC_PORT" --pinned-block "$SINK" \
  --approved-assignment "$APPROVED_ASSIGNMENT" --certificate "$CERTIFICATE" \
  --funding "$FUNDING" --output-packet "$PACKET"
```

取引ID・使用入力・実費を確認した送信者は `misaka --network testnet-12 --rpc "$WRPC" mining submit-lifecycle-packet --packet "$PACKET"` で提出する。収録後は同じassignmentが選択台帳に記録されたことを確認して鍵登録へ進む。

### 現行CLIでの後継公開鍵準備・4席の登録

各後継者が自分の端末で `misaka mining prepare-tb1-keys --custody "$CUSTODY"` を実行し、標準出力の公開鍵JSONを初回計画の対応する席に渡す。鍵とstorage.keyは指定した既存ディレクトリ内に保存される。再実行では同じ公開鍵を返す。

初回計画が台帳に受理された後、各席が最新sinkを指定し、自分のBond所有鍵と共通役務用の手数料UTXOを使って次の取引を作成する。FUNDINGはpoint、output、accepting_daa、payer_seed、fee_capを持つ既存の有償carrier用JSON。各席の費用には別々の使用可能な入力を用意する。SmolLM2認可5取引の予算は別用途である。

```bash
misaka --network testnet-12 --rpc "$WRPC" mining bind-tb1-keys \
  --pinned-block "$SINK" --assignment "$ASSIGNMENT" --seat "$SEAT" \
  --owner-seed "$OWNER_SEED" --custody "$CUSTODY" --funding "$FUNDING" --output-packet "$PACKET"
misaka --network testnet-12 --rpc "$WRPC" mining submit-lifecycle-packet --packet "$PACKET"
```

最初のコマンドで取引ID・手数料と保存結果を確認し、送信権限のある担当者が2番目を実行する。4席について、各登録の選択枝での受理を確認してからVSSの準備状況を判定する。
