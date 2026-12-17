# Capacity の読み取り再試行と履歴型の接続

この版は、実行済みの native edge を再実行せず、指定された一時的な getBlock 読み取り失敗だけを有限に再試行する処理を capacity 経路へ接続する。保存済み v6/v1 の execution owner と、現在の v2 reader を区別して検証する。

Capacity 系16ファイルの97項目は作者・独立担当の双方で合格した。wrapper の先行56項目の結果も元の証跡に保存されている。実際の capacity 採用・再起動・KEY06・GC2 の成立は、このソース検証から推定しない。

future / GC2 のブロック提案照合はこの版では旧方式を維持する。Gen5 v9 の成功をこの経路へ転用せず、別の native producer policy 修正と独立レビューを終えてから後続実行で使う版を固定する。既存の descriptor、署名済み契約、期限、4台の native acceptance、同一 Claim の選択・決済条件は引き続き必要である。

原本・転送後 SHA・独立レビュー・当時の未成立事項は CAPACITY_RETRY_LINEAGE_REPOSITORY_PROVENANCE_20261210.json と同梱 manifest に記録した。稼働中の P2 や通常 fee 処理をこの保存操作で変更していない。
