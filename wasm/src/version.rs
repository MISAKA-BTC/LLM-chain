use wasm_bindgen::prelude::*;

/// Returns the version of the Rusty Kaspa framework.
/// @category General
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Full source revision when built from a Git checkout, or undefined for
/// builds without Git metadata. This is independent of the package version.
/// @category General
#[wasm_bindgen(js_name = sourceCommit)]
pub fn source_commit() -> Option<String> {
    kaspa_utils::git::hash_str().map(str::to_owned)
}
