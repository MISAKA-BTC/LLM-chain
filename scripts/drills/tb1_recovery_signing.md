# testnet-12 TB1 復旧v1の席別署名（履歴資料）

本手順は既存のv1署名資料を識別・再検証するために保存する。新規の署名依頼・後継計画にはML-DSA-87の共通役務経路を使う。[設計原則](../../docs/PRINCIPLES.md)・[RFC-0006](../../docs/rfc/0006-tb1-randomness-and-release.md)。

以下は旧版バイナリの操作記録。現行の署名ツールは `common-authorize` で後継公開鍵を固定した v3 のみ署名する。

旧方式v1は採択済み後継計画と登録済み4 leaseを使う。各保有者は公開計画、元の4鍵のmanifest、ruleset、安定anchor、期限を独立に確認する。`tb1_recovery_request.py` に同じ入力と `--lease-rpc-port PORT` を渡し、選択親・旧準備の不成立・世代未使用・lease担保を確認する。JSON の `sha3_512` は376バイトの署名本文の指紋である。元の席の保有者はこの値を承認してから署名する。

1. 同じ引数に `--signing-packet-out holder.packet` を加え、公開資料を出力する。各保有者は自分のtestnet-12ノードのloopback wRPC-JSONポートを指定する。署名時に元の観測blockが選択チェーン上にあることを確認し、現在の先端で安定anchor・世代未使用・4 leaseと担保UTXO・残り期限を再照合する。
2. 後継4席は各自の custody directory で次を実行する。署名出力は新規ファイルに限定される。再試行時は同じ計画を用いる。

   ```sh
   tb1-ready-fixture --t12-sign-recovery LOCAL_WRPC_JSON_PORT holder SLOT CUSTODY holder.packet APPROVED_SHA3_512 SLOT.sig
   ```

3. 後継席の署名を0、1、2、3の順に連結し、`--holder-proofs holders.bin --signing-packet-out authorize.packet` で再度依頼を作る。検証にはML-DSA対応OpenSSLを用い、必要に応じて `--openssl PATH` を指定する。後継計画の採択済み指紋を各保有者が照合する。
4. 元計画の4席中3席以上が、上のコマンドの `holder` を `authorize`、入力を `authorize.packet` に替えて自席で署名する。各保有者は世代1の予約記録を custody directory とともに永続保管する。異なる本文を再署名する指示は拒否される。
5. 同じ公開計画で `--holder-proofs holders.bin --signature SEAT=FILE` （席ごとに指定）と `--carrier-out recovery.bin` を渡す。各署名は対応する公開鍵と専用contextで照合する。出力は署名済みlifecycle本文。台帳への包含には別途、既存のfundingとnative受付の条件が適用される。
