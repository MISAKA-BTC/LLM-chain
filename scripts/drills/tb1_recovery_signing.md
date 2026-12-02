# testnet-12 TB1 復旧v1の席別署名（履歴資料）

本手順は既存のv1署名資料を識別・再検証するために保存する。新規の署名依頼・後継計画にはML-DSA-87の共通役務経路を使う。[設計原則](../../docs/PRINCIPLES.md)・[RFC-0006](../../docs/rfc/0006-tb1-randomness-and-release.md)。

保存済みの v1 資料は `tb1_recovery_request.py` で照合する。元の manifest・計画・roster・ruleset・anchor・期間を指定し、`--holder-proofs` に当時の4席分の署名を供給する。元席の認可を確認する場合は `--signature SEAT=FILE` を署名ごとに追加する。検証済みの元席番号は `verifiedOriginalSeats` に出力される。旧 lease の原資・期間・予約は `tb1_holder_lease.py` で確認できる。

現行の初回署名資料は `tb1_common_recovery_request.py` の TB1HCR01 経路で作成する。後継4席の公開鍵を固定し、旧4席のうち3席以上が同一計画を認証する。[初回復旧手順](../../docs/rfc/0006-tb1-randomness-and-release.md)
