# PALWの仕事・bond・配分

実行、G14、Court、受賞の順序は[構成表](overview.md)で確認する。診断時はモデル採用、モデル別配分、用途別bond、Court予約、Panel割当を独立に読み、元claim・選択親・期限を保存する。[RPC診断](../rfc/0019-clients-rpc-and-diagnostics.md)

全モデルに共通の係数1.0を用いる。モデル固有の実行profile、資産の準備金、配分枠、Ticket当選、保有POSITIONは個別に照合する。通常coinbaseではPanel・BFTのMISAKA役務に各5%、永久LPに20%、LP用POSITION購入に20%、Miner等のPOSITION購入に50%と規定の端数を配る。通常の購入・売却には別の手数料規則がある。[市場](../rfc/0016-position-market-and-rewards.md)

既受理claimの責任と未決済権利は受付時の契約に従う。障害復旧の際は元期限、モデル資料、署名journalと資産状態を同じDAG点で照合する。[保存・IBD](../rfc/0018-storage-pruning-and-ibd.md)
