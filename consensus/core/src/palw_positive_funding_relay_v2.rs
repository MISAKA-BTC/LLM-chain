//! Fixed RFC-0046 body14 allocation owner. This is transport DATA, not native
//! R admission. The actual intake must select its separate fired fence BEFORE
//! invoking this scanner, then resolve lineage, bond/key, fee and custody.
use crate::palw_native_resource_v1::{
    NativeCoverageV1, NativeDemandLeaseV1, TirNativeRequestsV1, reserve_native_pending_requests_v1,
    wire::{NativeWireReaderV1, NativeWireScanV1},
};
use misaka_palw_positive_contract::{
    ContractError,
    assignment::funding_relay::{FUNDING_RELAY_MAX_BODY_BYTES_V2, FundingRelayRegistrationBodyV2},
    identity::{PUBKEY_BYTES, SIGNATURE_BYTES},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FundingRelayBodyQuoteV2 {
    pub encoded_bytes: u64,
    pub scan_steps: u64,
    pub decoded_inline_bytes: u64,
    pub logical_decode_requests: u64,
    /// Purpose consent and ordinary relay transaction signature. Outer Full
    /// carrier signatures are independent and never included by assertion.
    pub signatures: u32,
}
#[derive(Debug)]
pub enum FundingRelayBodyErrorV2 {
    Contract(ContractError),
    Native(NativeCoverageV1),
}
impl From<NativeCoverageV1> for FundingRelayBodyErrorV2 {
    fn from(error: NativeCoverageV1) -> Self {
        Self::Native(error)
    }
}
fn malformed() -> FundingRelayBodyErrorV2 {
    FundingRelayBodyErrorV2::Contract(ContractError::NonCanonical)
}
fn budget() -> FundingRelayBodyErrorV2 {
    FundingRelayBodyErrorV2::Contract(ContractError::Budget)
}

/// Allocation-free structural scan over exact literal bytes, with finite enums
/// and fixed signatures only. A peer-supplied quote is never consumed here.
pub fn quote_funding_relay_body_v2(raw: &[u8], maximum_frame: u64) -> Result<FundingRelayBodyQuoteV2, FundingRelayBodyErrorV2> {
    if maximum_frame == 0
        || maximum_frame == u64::MAX
        || raw.len() as u64 > maximum_frame
        || raw.len() > FUNDING_RELAY_MAX_BODY_BYTES_V2
    {
        return Err(budget());
    }
    if raw.get(..5) != Some(&[2, 0, 1, 0, 14]) {
        return Err(malformed());
    }
    let mut reader = NativeWireReaderV1::new(raw, raw.len() as u64);
    let shape = FundingRelayRegistrationBodyV2::scan_native_wire_v1(&mut reader).map_err(|_| malformed())?;
    if reader.remaining() != 0 || shape.heap != 0 || shape.collection_entries != 0 {
        return Err(malformed());
    }
    let mut q = TirNativeRequestsV1::new();
    // Borsh construction/move scratch and retained literal body are distinct
    // fixed inline owners. No arbitrary byte-count multiplier prices them.
    q.exact_v1::<FundingRelayRegistrationBodyV2>(2)?;
    q.exact_v1::<FundingRelayBodyQuoteV2>(1)?;
    q.exact_v1::<NativeDemandLeaseV1>(1)?;
    Ok(FundingRelayBodyQuoteV2 {
        encoded_bytes: raw.len() as u64,
        scan_steps: reader.observed_steps_v1(),
        decoded_inline_bytes: std::mem::size_of::<FundingRelayRegistrationBodyV2>() as u64,
        logical_decode_requests: q.bytes_v1(),
        signatures: 2,
    })
}

/// Retains the real typed reservation. A detached Body or a caller-rebuilt
/// quote is still DATA; no accepted origin or saved signature-success is kept.
pub struct ReservedFundingRelayBodyV2 {
    body: FundingRelayRegistrationBodyV2,
    quote: FundingRelayBodyQuoteV2,
    _lease: NativeDemandLeaseV1,
}
impl ReservedFundingRelayBodyV2 {
    pub fn decode(raw: &[u8], maximum_frame: u64, maximum_decode_requests: u64) -> Result<Self, FundingRelayBodyErrorV2> {
        let quote = quote_funding_relay_body_v2(raw, maximum_frame)?;
        if maximum_decode_requests == 0
            || maximum_decode_requests == u64::MAX
            || quote.logical_decode_requests > maximum_decode_requests
        {
            return Err(budget());
        }
        let lease = reserve_native_pending_requests_v1(quote.logical_decode_requests)?.ok_or_else(|| {
            FundingRelayBodyErrorV2::Native(NativeCoverageV1::unsupported::<Self>(
                "relay body14 decoder",
                "actual native request owner is not armed",
            ))
        })?;
        let body = FundingRelayRegistrationBodyV2::decode(raw, maximum_frame).map_err(FundingRelayBodyErrorV2::Contract)?;
        lease.materialized_v1();
        Ok(Self { body, quote, _lease: lease })
    }
    pub fn body(&self) -> &FundingRelayRegistrationBodyV2 {
        &self.body
    }
    pub fn quote(&self) -> FundingRelayBodyQuoteV2 {
        self.quote
    }
}

// Fixed typed allocations for one template, one input, its literal
// payload, P2PKH script Vec and ScriptVec copy. No body clone on restore.
const SIGNATURE_WORKSPACE: usize = size_of::<crate::palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2>()
    + size_of::<crate::tx::TransactionInput>()
    + crate::palw_positive_relay_signature_v2::ASSIGNMENT_RELAY_PAYLOAD_BYTES_V2
    + 2 * 69;

fn verify_pair(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    payer_key: &[u8; PUBKEY_BYTES],
    purpose: &[u8; SIGNATURE_BYTES],
    relay: &[u8; SIGNATURE_BYTES],
    materialized: impl FnOnce(),
) -> Result<(), ContractError> {
    use crate::{palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2, tx::TransactionOutpoint};
    if terms.refund_payload.0 != kaspa_hashes::blake2b_512_address_payload(payer_key).as_bytes() {
        return Err(ContractError::Identity);
    }
    terms.authenticate_purpose(payer_key, purpose)?;
    let point = terms.funding_outpoint;
    FundingRelaySignatureTemplateV2::new(
        terms.assignment,
        TransactionOutpoint::new(crate::Hash64::from_bytes(point.transaction.0), point.index),
        terms.expected_amount,
        *payer_key,
    )
    .and_then(|template| {
        materialized();
        template.verify(relay)
    })
    .map_err(|_| ContractError::Signature)
}

/// Authenticate the purpose and the standard settlement template from the
/// same literal registration. The key must be resolved by the caller's
/// native state/lineage checks. This grants no admission or custody.
pub fn verify_funding_relay_package_signatures_v2(
    body: &FundingRelayRegistrationBodyV2,
    payer_key: &[u8; PUBKEY_BYTES],
    maximum_requests: u64,
) -> Result<(), FundingRelayBodyErrorV2> {
    let lease = funding_relay_signature_workspace_v2(maximum_requests)?;
    verify_pair(&body.terms, payer_key, &body.purpose_signature, &body.relay_signature, || lease.materialized_v1())
        .map_err(FundingRelayBodyErrorV2::Contract)
}

/// One raw Open, BindResult or Poster payment owns one live pair. Never
/// populated from replay data, shared across transactions or persisted.
/// Neither the archived pair nor current custody checks are replaced.
#[derive(Default)]
pub(crate) struct LiveRelaySignaturesV2(std::sync::OnceLock<Result<misaka_palw_positive_contract::identity::Digest, ContractError>>);

impl LiveRelaySignaturesV2 {
    pub(crate) fn verify(
        &self,
        body: &FundingRelayRegistrationBodyV2,
        payer_key: &[u8; PUBKEY_BYTES],
        maximum_requests: u64,
    ) -> Result<(), FundingRelayBodyErrorV2> {
        use misaka_palw_positive_contract::{assignment::funding_relay::RelayFundingPurposeV2, identity::principal};

        // Even a second fold must own the original workspace. Resource
        // failures are retryable and never initialize the signature job.
        let lease = funding_relay_signature_workspace_v2(maximum_requests)?;
        if !matches!(body.terms.funding_purpose, RelayFundingPurposeV2::PosterA | RelayFundingPurposeV2::CaseC)
            || principal(payer_key) != body.terms.payer
        {
            return Err(FundingRelayBodyErrorV2::Contract(ContractError::Identity));
        }
        // material_id covers both signatures and all terms, including the
        // payer identity, predecessor, spending transaction and output.
        let id = body.material_id();
        let checked = self.0.get_or_init(|| {
            verify_pair(&body.terms, payer_key, &body.purpose_signature, &body.relay_signature, || lease.materialized_v1())?;
            Ok(id)
        });
        if (*checked).map_err(FundingRelayBodyErrorV2::Contract)? != id {
            return Err(FundingRelayBodyErrorV2::Contract(ContractError::Identity));
        }
        Ok(())
    }
}

pub(crate) fn funding_relay_signature_workspace_v2(maximum_requests: u64) -> Result<NativeDemandLeaseV1, FundingRelayBodyErrorV2> {
    use crate::palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2;
    if maximum_requests == u64::MAX || SIGNATURE_WORKSPACE as u64 > maximum_requests {
        return Err(budget());
    }
    reserve_native_pending_requests_v1(SIGNATURE_WORKSPACE as u64)?.ok_or_else(|| {
        FundingRelayBodyErrorV2::Native(NativeCoverageV1::unsupported::<FundingRelaySignatureTemplateV2>(
            "relay signature template",
            "native owner is not armed",
        ))
    })
}

/// The aux151 reader has finished decoding both rows. Its already charged
/// per-row wire scratch is free for this single fixed template. Never arm
/// a new process owner while rebuilding a snapshot or a public reader.
pub(crate) fn verify_restored_funding_relay_v2(
    auth: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    custody: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
) -> Result<(), ContractError> {
    const _: () = assert!(SIGNATURE_WORKSPACE <= misaka_palw_positive_contract::rows::MAX_NATIVE_ROW_BYTES);
    custody.check_pair(auth)?;
    if auth.quote.usage.heap_bytes < SIGNATURE_WORKSPACE as u64 {
        return Err(ContractError::Budget);
    }
    verify_pair(&auth.terms, &auth.payer_key, &auth.purpose_signature, &custody.relay_signature, || {})
}

/// Match canonical carrier framing and every signed byte without allocating a
/// second body buffer while the historical replay lease is held.
pub fn funding_relay_carrier_matches_v2(body: &FundingRelayRegistrationBodyV2, payload: &[u8]) -> bool {
    payload.strip_prefix(&[1, 0, 176]).is_some_and(|encoded| canonical_equal(body, encoded))
}

/// Workspace held across selected-parent archive and payer replay.
pub fn pending_funding_relay_archive_workspace_v2() -> u64 {
    use misaka_palw_positive_contract::rows::NativeRowValue;
    (4 * size_of::<NativeRowValue>() + 2 * size_of::<FundingRelayRegistrationBodyV2>() + 2 * 1024 + 2 * 74) as u64
}

/// Scratch for the bounded payer projection and its purpose-specific row.
pub fn pending_funding_relay_payer_scratch_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
) -> u64 {
    use misaka_palw_positive_contract::{
        assignment::{
            funding_relay::{RelayFundingPurposeV2, RelayTargetV2},
            rows::{AssignmentNonceRow, AssignmentRow},
        },
        rows::{MAX_NATIVE_KEY_BYTES, MAX_NATIVE_ROW_BYTES, NativeRowValue},
    };
    let common = 4 * MAX_NATIVE_KEY_BYTES + 3 * size_of::<AssignmentNonceRow>();
    let case = MAX_NATIVE_ROW_BYTES + 4 * size_of::<AssignmentRow>();
    // A first J, like C, replays the original Assignment at R's
    // historical prefix. Its payer is the joining bond, not the poster.
    let case = if matches!(terms.funding_purpose, RelayFundingPurposeV2::CaseC | RelayFundingPurposeV2::ProverJoin)
        || matches!(terms.target, RelayTargetV2::Continuation { .. })
    {
        case
    } else {
        0
    };
    // The current account and both rows of its R coexist while walking
    // backwards. Leave the bounded delta reader a disjoint memory lease.
    let continuation = if matches!(terms.target, RelayTargetV2::Continuation { .. }) {
        let extra = usize::from(terms.funding_purpose != RelayFundingPurposeV2::PosterA);
        (2 + extra) * (MAX_NATIVE_ROW_BYTES + MAX_NATIVE_KEY_BYTES) + (4 + extra) * size_of::<NativeRowValue>()
    } else {
        0
    };
    (common + case + continuation) as u64
}

// Original archive lookup uses two rows, two ancestry checks, header,
// parent, acceptance index and two retained material keys.
pub const RELAY_ARCHIVE_LOOKUP_READS_V2: u64 = 9;
pub const CASE_RELAY_OPEN_LOOKUP_READS_V2: u64 = 4;
// Original carrier, acceptance, UTXO diff, payer/contract and one delta.
const MIN_RELAY_CARRIER_REPLAY_READS_V2: u64 = 8;

pub struct CaseRelayOpenReplayQuoteV2 {
    pub record_bytes: u64,
    pub work: u64,
}
impl CaseRelayOpenReplayQuoteV2 {
    pub fn for_payload(payload_bytes: u32) -> Result<Self, ContractError> {
        use misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2;
        if payload_bytes == 0 {
            return Err(ContractError::Budget);
        }
        let record_bytes = u64::from(payload_bytes) + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        Ok(Self { record_bytes, work: 8 * record_bytes })
    }
    pub fn scratch_bytes() -> u64 {
        use crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2;
        use misaka_palw_positive_contract::rows::{MAX_NATIVE_KEY_BYTES, NativeRowValue};
        (4 * size_of::<NativeRowValue>() + 2 * size_of::<AssignmentAdmissionMaterialV2>() + 2 * MAX_NATIVE_KEY_BYTES) as u64
    }
}

/// Check the minimum future Open and carrier replay before charging C. The
/// actual carrier, inputs, ancestry and intervening deltas are metered again
/// on replay. These bounds include two full literal comparisons for C binding.
pub fn check_case_relay_minimum_replay_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    physical: &misaka_palw_positive_contract::assignment::funding_relay_policy::FundingRelayPhysicalProfileV2,
    open_payload_bytes: u32,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::{
        funding_relay_policy::FundingRelayStorageExtentV2, funding_relay_rows::FUNDING_RELAY_CHARGE_BYTES_V2,
    };
    let open = CaseRelayOpenReplayQuoteV2::for_payload(open_payload_bytes)?;
    let storage = FundingRelayStorageExtentV2::for_terms(terms)?;
    let payload = storage.body_bytes.checked_add(3).ok_or(ContractError::Budget)?;
    let aux = storage.retained_bytes.checked_sub(payload + FUNDING_RELAY_CHARGE_BYTES_V2 as u64).ok_or(ContractError::Budget)?;
    let minimum_heap = pending_funding_relay_archive_workspace_v2()
        .checked_add(CaseRelayOpenReplayQuoteV2::scratch_bytes())
        .and_then(|n| n.checked_add(open.record_bytes))
        .ok_or(ContractError::Budget)?;
    let minimum_work = open
        .work
        .checked_add(storage.retained_bytes)
        .and_then(|n| n.checked_add(2 * payload))
        .and_then(|n| n.checked_add(6 * aux))
        .ok_or(ContractError::Budget)?;
    // Assignment, predecessor authorization and custody, plus the Case or personal role.
    use misaka_palw_positive_contract::assignment::funding_relay::{RelayFundingPurposeV2, RelayTargetV2};
    let continuation_reads = if matches!(terms.target, RelayTargetV2::Continuation { .. }) {
        3 + u64::from(terms.funding_purpose != RelayFundingPurposeV2::PosterA)
    } else {
        0
    };
    let minimum_reads =
        RELAY_ARCHIVE_LOOKUP_READS_V2 + CASE_RELAY_OPEN_LOOKUP_READS_V2 + MIN_RELAY_CARRIER_REPLAY_READS_V2 + continuation_reads;
    if physical.max_heap_bytes < minimum_heap || physical.max_replay_reads < minimum_reads || physical.max_replay_work <= minimum_work
    {
        return Err(ContractError::Budget);
    }
    Ok(())
}

/// Minimum for the two new R rows and mandatory final point. Every actual
/// delta, which may contain other entries, still requires its own preflight.
pub(crate) fn minimum_pending_funding_relay_replay_heap_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
) -> Result<u64, ContractError> {
    use crate::palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2};
    use misaka_palw_positive_contract::assignment::{
        funding_relay_policy::FundingRelayStorageExtentV2, funding_relay_rows::FUNDING_RELAY_CHARGE_BYTES_V2,
    };
    let extent = FundingRelayStorageExtentV2::for_terms(terms)?;
    let aux = extent
        .retained_bytes
        .checked_sub(extent.body_bytes)
        .and_then(|n| n.checked_sub((3 + FUNDING_RELAY_CHARGE_BYTES_V2) as u64))
        .ok_or(ContractError::Budget)?;
    // Native wire preflight charges twice the count for both the encoded
    // row/key Vecs and the three PalwDeltaEntryV2 entries.
    let delta = aux
        .checked_mul(2)
        .and_then(|n| n.checked_add((size_of::<PalwStateDeltaV2>() + 6 * size_of::<PalwDeltaEntryV2>()) as u64))
        .ok_or(ContractError::Budget)?;
    pending_funding_relay_archive_workspace_v2()
        .checked_add(pending_funding_relay_payer_scratch_v2(terms))
        .and_then(|n| n.checked_add(delta))
        .ok_or(ContractError::Budget)
}

/// Match the registered row bodies against a historical pending pair without
/// allocating or decoding another copy of either fixed-size signature row.
pub fn pending_funding_relay_row_images_match_v2(
    authorization: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    custody: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
    authorization_bytes: &[u8],
    custody_bytes: &[u8],
) -> bool {
    custody.binding.is_none()
        && authorization_bytes.strip_prefix(&[2, 0, 1, 0, 19]).is_some_and(|raw| canonical_equal(authorization, raw))
        && custody_bytes.strip_prefix(&[2, 0, 1, 0, 20]).is_some_and(|raw| canonical_equal(custody, raw))
}

/// Full canonical byte comparison without an additional body/transaction Vec.
pub(crate) fn canonical_equal<T: borsh::BorshSerialize>(value: &T, expected: &[u8]) -> bool {
    struct Compare<'a> {
        expected: &'a [u8],
        at: usize,
    }
    impl std::io::Write for Compare<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let end = self.at.checked_add(bytes.len()).ok_or(std::io::ErrorKind::InvalidData)?;
            if self.expected.get(self.at..end) != Some(bytes) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            self.at = end;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut compare = Compare { expected, at: 0 };
    borsh::to_writer(&mut compare, value).is_ok() && compare.at == expected.len()
}
