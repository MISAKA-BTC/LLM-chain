# S3 TFO3受賞Ticketの難易度

保存時点はDAA 6445。停止中の3ピアのRocksDBを読み取り専用で開き、ブロックヘッダー、ジャーナル、carriageから復元したstate rootを照合した。全Ticket、当落、beaconと使用期限は、先行claimについて3ピアが実際に返した `s3-terminal-draw.json` に基づく。現在のclaimはDAA 4002で受付、DAA 4324でReceiptLicensed。DAA 7122までの通知期間が残っている。

両claimの計算量は56,924,364、quantum数は21、切り捨て後の1枚あたりの計算量は2,710,684。ネットワーク基準は2,707,216。WとW₀はともに355,649,611,200。DAA 3293と6445でpooled targetは経済的上限に一致した。隔離S3の倍率16,384を含む実効targetは42,492,857,642,785,034,246,503,491,573,461,008,384で、先行claimのネイティブ抽選結果に一致する。

128 bit Ticketが一様で各indexが独立という仮定で、1枚の当選確率は `p = (target + 1) / 2^128`。同じtargetで21枚抽選できる新規claimの当選確率は `1 − (1 − p)^21`。1枚で12.4875%、1 claimで93.9261%、期待1.0647 claim。先行claimは21枚全落選で、最小Ticketも使用期間内の最大targetを超えた。2件目の値は現時点の価格での事前確率であり、実際の抽選にはFinal、独立Gate Cとbeaconが必要になる。

先行claimの受賞候補時点の支払必要額は320,084,650,080 sompi、export capは405,180,000,000 sompi。1件支払った後の上限差額は85,095,349,920 sompi。2件目のDAA 6445での金額も同一で、残余reward予算は6,721,777,651,680 sompi。実際の支払いには受賞時点の予算判定が必要になる。先行S2は4枚が当選し、export cap 25,323 sompiで候補を拒否した。

## Epoch境界での調整

| 境界DAA | 閉じたepochのAttempt | 受賞 | pooled targetの結果 |
|---:|---:|---:|---|
| 1000 | 4 | 0 | 128 bit最大値まで緩和。同じブロックの後段で初回のWを設定 |
| 2000 | 0 | 0 | 空の集計で早期終了。最大値を据え置き |
| 3000 | 2 | 0 | Wに基づく経済的上限まで引き下げ |
| 4000 | 1 | 0 | 経済的上限を維持 |
| 5000 | 6 | 0 | 経済的上限を維持 |
| 6000 | 2 | 0 | 経済的上限を維持 |

空epochの早期終了はS3でも発生した。DAA 1000でpooled targetを更新した時点ではWが未設定で、Wを初期化した後に上限を再適用する処理がない。DAA 2000でもその高い値を持ち越した。DAA 3000で再び集計対象が生じてから上限が適用された。これは初期の抽選を易しくしうる挙動で、先行claimのFinal（3395）とbeacon（3821）は上限適用後にある。今回の診断で既存S3の合意パラメータを変更する必要はない。

短時間のネイティブ状態遷移試験は終了コード0、試験本体0.01秒。Wを2倍にした場合、Attemptあり・受賞なしの境界で新しい上限までtargetを下げることも確認した。保存台帳のジャーナル全件を逆順に読む試作は300秒で打ち切った。確定した選択親とmergesetを使い、既にseed済みの同一epochで自ブロックとmergesetがすべてheartbeatの場合に対象行の読み出しを省くと、3ピア照合と6境界の採取を含む診断全体が47.34秒で完了した。

## 再現

T12 worktreeのルートで実行する。引数は保存したdevnetのホーム。スクリプトがそのスナップショットから同じgenesis設定、各ピアのデータディレクトリ、使用するsaltを特定する。

```sh
export CARGO_TARGET_DIR=target/protected-core-tests CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 RUST_MIN_STACK=67108864
cargo +1.93.0 test --locked --offline -p kaspa-consensus-core --lib the_pooled_target_walks_on_the_lanes_output_and_never_past_the_price_ceiling
cargo +1.93.0 build --locked --offline -p kaspad --features private-integration-clock --example tfo3-consumed-receipt
python3 docs/evidence/palw/tfo3-genesis-award-2026-11-24/read-s3-difficulty.py \
  target/protected-core-tests/debug/examples/tfo3-consumed-receipt \
  "$HOME/.local/share/misaka-tfo3-award/network-s3"
```

## S2の署名付き受賞直前fixture

停止したS2の選択親を読み、実行者の隔離鍵で21個のPFS3 envelopeを作る。署名位置はfixtureの入力で、ブロック提出は行わない。選択親からGHOSTDAGを遡ってbeaconを導出し、現行の署名・Gate C・期限・Ticketの合意判定を通す。候補DAAの補助金と担保予算を別に照合する。DAA 3741で index 5、8、11、19 がTicket判定を通過し、4枚とも期限翌日の判定で OutsideUseWindow になった。実際の受賞に必要な320,084,650,080 sompiをこのclaimは支払えない。[署名付き照合結果](s2-signed-admission.json)

S2を停止した状態で、上のコマンドでビルドしたreaderを使用する。

```sh
s2="$HOME/.local/share/misaka-tfo3-award/network-s2"
db="$s2/run-1795500358368189000/peer-0/misaka-testnet-12/datadir/consensus/consensus-001"
claim=$(jq -r .claim docs/evidence/palw/tfo3-genesis-award-2026-11-24/s2-native-spend-preflight.json)
target/protected-core-tests/debug/examples/tfo3-consumed-receipt --cold-signed-draw "$db" \
  "$s2/bootstrap/protected-policy.json" "$(jq -r .registration.salt "$s2/run.json")" "$claim" "$s2/bootstrap/bond-0.seed"
```

## 担保を予約した現行Gate Cの短時間fixture

`kaspad/tests/tfo3_funded_receipt.rs` は固定した経済設定と合成の実行記録から、1席Panelの署名、Final、独立Gate Cの75抽選・41席閾値、固定beaconでのTicket判定を通す。未認証の支出を拒否し、当選quantumから作った署名付きPFS3を処理する。claimの予約から62 sompiと1ブロック分を消費し、二重消費を拒否する。残額では同額の2回目を賄えない。受理したbondの支払先でcoinbaseを組み立てて照合し、受理DAA 198のworker UTXOを得る。後続attemptがFinalを経てDAA 291で独立認証されると、決済frontierは198に達する。受賞と決済の差分について巻き戻し・再適用と保存形式からの復元を照合する。

この試験の入力は合成ヘッダー・mergeset・実行記録。実LLM、通常submitBlock、P2P初回伝播はS3実走の記録で判定する。2026-11-24の実行は1件成功、終了コード0、試験本体0.91秒。T12 worktreeでの再現コマンドは以下のとおり。

```sh
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR=target/protected-core-tests RUST_MIN_STACK=67108864
cargo +1.93.0 test --locked --offline -p kaspad --features private-integration-clock \
  --test tfo3_funded_receipt -- --nocapture
```
