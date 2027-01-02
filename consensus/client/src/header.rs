//!
//! Implementation of the Block [`Header`] struct.
//!

#![allow(non_snake_case)]

use crate::error::Error;
use js_sys::{Array, Object};
use kaspa_consensus_core::BlockHash; // PR-9.5e: block ids (pruning point, parents) are Hash64
use kaspa_consensus_core::header as native;
use kaspa_hashes::Hash64; // kaspa-pq (ADR-0004 / design §12): utxo_commitment is 64-byte BLAKE2b-512
use kaspa_utils::hex::ToHex;
use serde::{Deserialize, Serialize};
use serde_wasm_bindgen::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::prelude::{JsError, JsValue};
use workflow_wasm::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TS_HEADER: &'static str = r#"
export interface IGc2HeaderExtension {
    contractId: HexString;
    securityParent: HexString;
    orderedAcceptanceRoot: HexString;
}
/**
 * Interface defining the structure of a block header.
 *
 * @category Consensus
 */
export interface IHeader {
    hash: HexString;
    version: number;
    parentsByLevel: Array<Array<HexString>>;
    hashMerkleRoot: HexString;
    acceptedIdMerkleRoot: HexString;
    utxoCommitment: HexString;
    timestamp: bigint;
    bits: number;
    nonce: bigint;
    daaScore: bigint;
    blueWork: bigint | HexString;
    blueScore: bigint;
    pruningPoint: HexString;
    powAlgoId?: number;
    evmPayloadHash?: HexString;
    evmCommitmentRoot?: HexString;
    overlayCommitmentRoot?: HexString;
    palwStateRoot?: HexString;
    palwCommitment?: Uint8Array | number[];
    /** Required for header version 3, absent for legacy versions. */
    gc2Extension?: IGc2HeaderExtension;
}

/**
 * Interface defining the structure of a raw block header.
 *
 * This interface is explicitly used by GetBlockTemplate and SubmitBlock RPCs
 * and unlike `IHeader`, does not include a hash.
 *
 * @category Consensus
 */
export interface IRawHeader {
    version: number;
    parentsByLevel: Array<Array<HexString>>;
    hashMerkleRoot: HexString;
    acceptedIdMerkleRoot: HexString;
    utxoCommitment: HexString;
    timestamp: bigint;
    bits: number;
    nonce: bigint;
    daaScore: bigint;
    blueWork: bigint | HexString;
    blueScore: bigint;
    pruningPoint: HexString;
    powAlgoId?: number;
    evmPayloadHash?: HexString;
    evmCommitmentRoot?: HexString;
    overlayCommitmentRoot?: HexString;
    palwStateRoot?: HexString;
    palwCommitment?: Uint8Array | number[];
    /** Required for header version 3, absent for legacy versions. */
    gc2Extension?: IGc2HeaderExtension;
}
"#;

#[wasm_bindgen]
extern "C" {
    /// WASM (TypeScript) type definition for the Header-like struct: `Header | IHeader | IRawHeader`.
    ///
    /// @category Consensus
    #[wasm_bindgen(typescript_type = "Header | IHeader | IRawHeader")]
    pub type HeaderT;
}

/// Kaspa Block Header
///
/// @category Consensus
#[derive(Clone, Debug, Serialize, Deserialize, CastFromJs)]
#[serde(rename_all = "camelCase")]
#[wasm_bindgen(inspectable)]
pub struct Header {
    inner: native::Header,
}

impl Header {
    #[inline]
    pub fn inner(&self) -> &native::Header {
        &self.inner
    }

    #[inline]
    pub fn inner_mut(&mut self) -> &mut native::Header {
        &mut self.inner
    }
}

#[cfg(feature = "wasm32-sdk")]
#[wasm_bindgen]
impl Header {
    #[wasm_bindgen(constructor)]
    pub fn constructor(js_value: HeaderT) -> std::result::Result<Header, JsError> {
        Ok(js_value.try_into_owned()?)
    }

    /// Finalizes the header and recomputes (updates) the header hash
    /// @return { String } header hash
    #[wasm_bindgen(js_name = finalize)]
    pub fn finalize_js(&mut self) -> std::result::Result<String, JsError> {
        let inner = self.inner_mut();
        inner.try_finalize().map_err(|why| JsError::new(&why.to_string()))?;
        Ok(inner.hash.to_hex())
    }

    /// Obtain `JSON` representation of the header. JSON representation
    /// should be obtained using WASM, to ensure proper serialization of
    /// big integers.
    #[wasm_bindgen(js_name = asJSON)]
    pub fn as_json(&self) -> std::result::Result<String, JsError> {
        serde_json::to_string(self.inner()).map_err(|why| JsError::new(&why.to_string()))
    }

    #[wasm_bindgen(getter = version)]
    pub fn get_version(&self) -> u16 {
        self.inner().version
    }

    #[wasm_bindgen(setter = version)]
    pub fn set_version(&mut self, version: u16) -> std::result::Result<(), JsError> {
        native::Gc2HeaderExtension::encoded_len_for_version(version).map_err(|why| JsError::new(&why.to_string()))?;
        self.inner_mut().version = version;
        Ok(())
    }

    #[wasm_bindgen(getter = gc2Extension)]
    pub fn get_gc2_extension(&self) -> std::result::Result<JsValue, JsError> {
        self.inner().check_gc2_extension_shape().map_err(|why| JsError::new(&why.to_string()))?;
        if self.inner().version != native::GC2_HEADER_VERSION {
            return Ok(JsValue::UNDEFINED);
        }
        serde_wasm_bindgen::to_value(&self.inner().gc2_extension).map_err(|why| JsError::new(&why.to_string()))
    }

    #[wasm_bindgen(setter = gc2Extension)]
    pub fn set_gc2_extension(&mut self, value: JsValue) -> std::result::Result<(), JsError> {
        let extension: native::Gc2HeaderExtension = if value.is_null() || value.is_undefined() {
            Default::default()
        } else {
            serde_wasm_bindgen::from_value(value).map_err(|why| JsError::new(&why.to_string()))?
        };
        extension.check_for_version(self.inner().version).map_err(|why| JsError::new(&why.to_string()))?;
        self.inner_mut().gc2_extension = extension;
        Ok(())
    }

    #[wasm_bindgen(getter = timestamp)]
    pub fn get_timestamp(&self) -> u64 {
        self.inner().timestamp
    }

    #[wasm_bindgen(setter = timestamp)]
    pub fn set_timestamp(&mut self, timestamp: u64) {
        self.inner_mut().timestamp = timestamp
    }

    #[wasm_bindgen(getter = bits)]
    pub fn bits(&self) -> u32 {
        self.inner().bits
    }

    #[wasm_bindgen(setter = bits)]
    pub fn set_bits(&mut self, bits: u32) {
        self.inner_mut().bits = bits
    }

    #[wasm_bindgen(getter = nonce)]
    pub fn nonce(&self) -> u64 {
        self.inner().nonce
    }

    #[wasm_bindgen(setter = nonce)]
    pub fn set_nonce(&mut self, nonce: u64) {
        self.inner_mut().nonce = nonce
    }

    #[wasm_bindgen(getter = daaScore)]
    pub fn daa_score(&self) -> u64 {
        self.inner().daa_score
    }

    #[wasm_bindgen(setter = daaScore)]
    pub fn set_daa_score(&mut self, daa_score: u64) {
        self.inner_mut().daa_score = daa_score
    }

    #[wasm_bindgen(getter = blueScore)]
    pub fn blue_score(&self) -> u64 {
        self.inner().blue_score
    }

    #[wasm_bindgen(setter = blueScore)]
    pub fn set_blue_score(&mut self, blue_score: u64) {
        self.inner_mut().blue_score = blue_score
    }

    #[wasm_bindgen(getter = hash)]
    pub fn get_hash_as_hex(&self) -> String {
        self.inner().hash.to_hex()
    }

    #[wasm_bindgen(getter = hashMerkleRoot)]
    pub fn get_hash_merkle_root_as_hex(&self) -> String {
        self.inner().hash_merkle_root.to_hex()
    }

    #[wasm_bindgen(setter = hashMerkleRoot)]
    // PR-9.5c: `hash_merkle_root` widened to `Hash64`; expect a
    // 64-byte input on the JS side.
    pub fn set_hash_merkle_root_from_js_value(&mut self, js_value: JsValue) -> std::result::Result<(), JsError> {
        let value: Hash64 = js_value.try_into_owned()?;
        self.inner_mut().hash_merkle_root = value;
        Ok(())
    }

    #[wasm_bindgen(getter = acceptedIdMerkleRoot)]
    pub fn get_accepted_id_merkle_root_as_hex(&self) -> String {
        self.inner().accepted_id_merkle_root.to_hex()
    }

    #[wasm_bindgen(setter = acceptedIdMerkleRoot)]
    // PR-9.5c: `accepted_id_merkle_root` widened to `Hash64`.
    pub fn set_accepted_id_merkle_root_from_js_value(&mut self, js_value: JsValue) -> std::result::Result<(), JsError> {
        let value: Hash64 = js_value.try_into_owned()?;
        self.inner_mut().accepted_id_merkle_root = value;
        Ok(())
    }

    #[wasm_bindgen(getter = utxoCommitment)]
    pub fn get_utxo_commitment_as_hex(&self) -> String {
        self.inner().utxo_commitment.to_hex()
    }

    #[wasm_bindgen(setter = utxoCommitment)]
    pub fn set_utxo_commitment_from_js_value(&mut self, js_value: JsValue) -> std::result::Result<(), JsError> {
        let value: Hash64 = js_value.try_into_owned()?;
        self.inner_mut().utxo_commitment = value;
        Ok(())
    }

    #[wasm_bindgen(getter = pruningPoint)]
    pub fn get_pruning_point_as_hex(&self) -> String {
        self.inner().pruning_point.to_hex()
    }

    #[wasm_bindgen(setter = pruningPoint)]
    pub fn set_pruning_point_from_js_value(&mut self, js_value: JsValue) -> std::result::Result<(), JsError> {
        let value: Hash64 = js_value.try_into_owned()?;
        self.inner_mut().pruning_point = value;
        Ok(())
    }

    #[wasm_bindgen(getter = parentsByLevel)]
    pub fn get_parents_by_level_as_js_value(&self) -> JsValue {
        // Expose the documented expanded HexString[][] to JS. The native
        // run-length representation remains an internal storage format.
        let levels = self
            .inner()
            .parents_by_level
            .expanded_iter()
            .map(|level| level.iter().map(|id| id.to_hex()).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        to_value(&levels).expect("invalid parents_by_level")
    }

    #[wasm_bindgen(setter = parentsByLevel)]
    pub fn set_parents_by_level_from_js_value(&mut self, js_value: JsValue) -> std::result::Result<(), JsError> {
        let parents = checked_levels(&js_value).map_err(|why| JsError::new(&why.to_string()))?;
        self.inner_mut().parents_by_level = parents;
        Ok(())
    }

    #[wasm_bindgen(getter = blueWork)]
    pub fn blue_work(&self) -> js_sys::BigInt {
        self.inner().blue_work.try_into().unwrap_or_else(|err| panic!("invalid blue work: {err}"))
    }

    #[wasm_bindgen(js_name = getBlueWorkAsHex)]
    pub fn get_blue_work_as_hex(&self) -> String {
        self.inner().blue_work.to_hex()
    }

    #[wasm_bindgen(setter = blueWork)]
    pub fn set_blue_work_from_js_value(&mut self, js_value: JsValue) {
        self.inner_mut().blue_work = js_value.try_into().unwrap_or_else(|err| panic!("invalid blue work: {err}"));
    }
}

fn checked_levels(value: &JsValue) -> Result<native::CompressedParents, Error> {
    if !Array::is_array(value) {
        return Err(Error::convert("parentsByLevel", "expected an array of levels"));
    }
    let levels = Array::from(value)
        .iter()
        .map(|level| {
            if !Array::is_array(&level) {
                return Err(Error::convert("parentsByLevel", "expected an array of parent IDs"));
            }
            Array::from(&level)
                .iter()
                .map(|id| id.try_into_owned().map_err(|why| Error::convert("parentsByLevel", why)))
                .collect::<Result<Vec<BlockHash>, Error>>()
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(levels.try_into()?)
}

fn optional_header_hash(object: &Object, field: &'static str) -> Result<Hash64, Error> {
    object
        .try_get_value(field)?
        .map(|value| value.try_into_owned().map_err(|why| Error::convert(field, why)))
        .transpose()
        .map(|value| value.unwrap_or_default())
}

impl TryCastFromJs for Header {
    type Error = Error;
    fn try_cast_from<'a, R>(value: &'a R) -> Result<Cast<'a, Self>, Self::Error>
    where
        R: AsRef<JsValue> + 'a,
    {
        Self::resolve(value, || {
            if let Some(object) = Object::try_from(value.as_ref()) {
                let parents_by_level = checked_levels(&object.get_value("parentsByLevel")?)?;
                let version = object.get_u16("version")?;
                let gc2_extension: native::Gc2HeaderExtension = object
                    .try_get_value("gc2Extension")?
                    .map(|value| serde_wasm_bindgen::from_value(value).map_err(Error::from))
                    .transpose()?
                    .unwrap_or_default();
                gc2_extension.check_for_version(version).map_err(|why| Error::convert("gc2Extension", why))?;
                let mut header = native::Header {
                    // IRawHeader omits the cached hash. A supplied hash still has
                    // to be a complete block ID before recomputing it below.
                    hash: optional_header_hash(&object, "hash")?,
                    version,
                    parents_by_level,
                    hash_merkle_root: object
                        .get_value("hashMerkleRoot")?
                        .try_into_owned()
                        .map_err(|err| Error::convert("hashMerkleRoot", err))?,
                    accepted_id_merkle_root: object
                        .get_value("acceptedIdMerkleRoot")?
                        .try_into_owned()
                        .map_err(|err| Error::convert("acceptedIdMerkleRoot", err))?,
                    utxo_commitment: object
                        .get_value("utxoCommitment")?
                        .try_into_owned()
                        .map_err(|err| Error::convert("utxoCommitment", err))?,
                    nonce: object.get_u64("nonce")?,
                    timestamp: object.get_u64("timestamp")?,
                    // PR-9.5d: optional `powAlgoId` JS field; defaults to the
                    // Phase 1 kHeavyHash algo id when absent. The WASM Header
                    // getter/setter for this field is a Phase-2 follow-on.
                    pow_algo_id: object
                        .try_get_value("powAlgoId")?
                        .map(|value| value.try_as_u8())
                        .transpose()?
                        .unwrap_or(kaspa_consensus_core::pow_layer0::POW_ALGO_ID_KHEAVYHASH),
                    daa_score: object.get_u64("daaScore")?,
                    bits: object.get_u32("bits")?,
                    blue_work: object.get_value("blueWork")?.try_into().map_err(|err| Error::convert("blueWork", err))?,
                    blue_score: object.get_u64("blueScore")?,
                    pruning_point: object
                        .get_value("pruningPoint")?
                        .try_into_owned()
                        .map_err(|err| Error::convert("pruningPoint", err))?,
                    // Preserve every supplied hash-preimage field. Older JS callers may omit
                    // the pre-GC2 optional fields; version 3 may never omit its extension.
                    evm_payload_hash: optional_header_hash(&object, "evmPayloadHash")?,
                    evm_commitment_root: optional_header_hash(&object, "evmCommitmentRoot")?,
                    overlay_commitment_root: optional_header_hash(&object, "overlayCommitmentRoot")?,
                    palw_state_root: optional_header_hash(&object, "palwStateRoot")?,
                    palw_commitment: object
                        .try_get_value("palwCommitment")?
                        .map(|value| value.try_as_vec_u8())
                        .transpose()?
                        .unwrap_or_default(),
                    gc2_extension,
                };

                header.try_finalize().map_err(|why| Error::convert("header", why))?;
                Ok(header.into())
            } else {
                Err(Error::Custom("supplied argument must be an object".to_string()))
            }
        })
    }
}

impl From<native::Header> for Header {
    fn from(header: native::Header) -> Self {
        Self { inner: header }
    }
}
