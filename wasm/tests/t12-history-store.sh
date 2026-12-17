#!/usr/bin/env bash
# Use the dependency artifacts of a pinned wasm32-sdk release, before changing the build tree.
set -euo pipefail
target=$(cd "${1:?Cargo target directory}" && pwd)
d=$(mktemp -d "${TMPDIR:-/tmp}/wallet-history.XXXXXXXX")
here=$(cd "$(dirname "$0")" && pwd)
t="$target/wasm32-unknown-unknown/release/deps"
single() {
    local files=("$t"/lib"$1"-*.rlib)
    [[ ${#files[@]} == 1 && -f "${files[0]}" ]] || exit 1
    printf '%s' "${files[0]}"
}
echo "Isolated wallet test directory $d"
CARGO_MANIFEST_DIR="$d" CARGO_PKG_NAME=probe CARGO_PKG_VERSION=0.0.1 rustc \
    --edition 2021 --crate-name probe --crate-type cdylib --target wasm32-unknown-unknown \
    -Ctarget-cpu=mvp -Copt-level=1 -L dependency="$t" -L dependency="$target/release/deps" \
    --extern borsh="$(single borsh)" --extern kaspa_wallet_core="$t/libkaspa_wallet_core.rlib" \
    --extern wasm_bindgen="$(single wasm_bindgen)" --extern wasm_bindgen_futures="$(single wasm_bindgen_futures)" \
    "$here/t12-history-store.rs" -o "$d/probe.wasm"
for h in nodejs web; do
    wasm-bindgen --weak-refs --target "$h" --out-name kaspa --out-dir "$d/$h" "$d/probe.wasm"
done
(
    cd "$d"
    HOME="$PWD" node -e 'require("./nodejs/kaspa.js").probe_history(true,false).then(v=>{
        console.log("Node",v);process.exit(v==="pass"?0:1)
    }).catch(e=>{console.error(e);process.exit(1)})'
)
"${PYTHON:-python3}" -B "$here/t12-history-store.py" "$d/web"
