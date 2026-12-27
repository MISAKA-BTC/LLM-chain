//! GC2 state rows share the native Court table. Both snapshot import and the
//! resource preflight use this typed reader before accepting retained state.
use super::{gc2_dealer_economic as economic, gc2_dealer_fold as fold, gc2_dealer_funding as funding,
    gc2_dealer_lifecycle as lifecycle, gc2_dealer_reader as dealer, gc2_shared_calendar as calendar};
use crate::{Hash64, palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1}};
use std::io::{self, Read};

use crate::{
    palw_native_carriage_v22::NativeCarrierEnvelopeV22, palw_native_resource_v1::wire::wire_struct,
    palw_state_v2::PalwBondKeyV2, palw_tb1::{publication::gc2::GateCRound, winner_capacity::gc2_budget::ReservedStage},
    tx::TransactionOutpoint,
};

use crate::palw_gc2::{CertificationSubject, WorkContext};
use super::gc2_original_receipt::{OriginalOpening, PREFIX as ORIGINAL_PREFIX};
use super::gc2_certification::{self, SelectedCertificationReceipt};

use crate::palw_gc2::profile::{BootstrapCommitments, HistoryLimits, CertificationRules, MaturityRules, ForfeitureRules, IsolatedGc2Manifest};
wire_struct!(BootstrapCommitments; Hash64, u64, u64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, kaspa_hashes::Hash, kaspa_hashes::Hash);
wire_struct!(HistoryLimits; u32, u32, u32, u32);
wire_struct!(CertificationRules; u16, u16, u32, u16, u64, u64, u32, u16, u32);
wire_struct!(MaturityRules; u64, u64, u64, u64);
wire_struct!(ForfeitureRules; u16, u64);
wire_struct!(fold::IsolatedDealerDescriptor; u64, u64, u16, u32, Hash64);
wire_struct!(crate::palw_gc2::profile::ExecAnnexV1; u16, u64, Hash64, Hash64);
impl NativeWireScanV1 for IsolatedGc2Manifest {
    fn scan_native_wire_v1<R: Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        frame.step()?;
        frame.step()?; // the original u16 scan
        let version = frame.short()?;
        if !matches!(version, 1..=3) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown isolated GC2 manifest"));
        }
        let mut sum = NativeWireShapeV1::default();
        macro_rules! fields {
            ($($ty:ty),*) => { $(sum = sum.merge(<$ty>::scan_native_wire_v1(frame)?)?;)* };
        }
        fields!(Hash64, Hash64, u16, u64, BootstrapCommitments, HistoryLimits, CertificationRules,
            fold::IsolatedDealerDescriptor, [u8; 64], u32, Option<MaturityRules>, Option<ForfeitureRules>);
        if version == 3 {
            fields!(crate::palw_gc2::profile::ExecAnnexV1);
        }
        Ok(sum)
    }
}
wire_struct!(super::gc2_protocol_profile::ProtocolProfileRow; u16, IsolatedGc2Manifest);
use crate::palw_gc2::public_activation::{PublicActivationV1, PublicServiceRulesV1};
wire_struct!(PublicServiceRulesV1; u16, Hash64, Hash64, u64, u64,
    crate::palw_tb1::winner_clock::Policy, calendar::SharedSupply);
use crate::palw_gc2::public_activation::{PublicAdoptionV2, PublicCalendarV2, VERSION, VERSION_V2, MAINNET_VERSION, MAINNET_MDC_VERSION};
wire_struct!(PublicCalendarV2; u64, u64, u8, u32, u32, u16);
wire_struct!(PublicAdoptionV2; PublicCalendarV2, kaspa_hashes::Hash, CapacityAnchorV1, Hash64);
impl NativeWireScanV1 for PublicActivationV1 {
    fn scan_native_wire_v1<R: Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        frame.step()?;
        let version = frame.short()?;
        if !matches!(version, VERSION | VERSION_V2 | MAINNET_VERSION | MAINNET_MDC_VERSION) { return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown public activation row")); }
        let shape = IsolatedGc2Manifest::scan_native_wire_v1(frame)?.merge(PublicServiceRulesV1::scan_native_wire_v1(frame)?)?;
        if version != VERSION { shape.merge(PublicAdoptionV2::scan_native_wire_v1(frame)?) } else { Ok(shape) }
    }
}
use crate::palw_gc2::capacity_v1::{CapacityAnchorV1, IsolatedCapacityV1};
wire_struct!(CapacityAnchorV1; Hash64, u64, u64, Hash64);
wire_struct!(IsolatedCapacityV1; u16, Hash64, Hash64, Hash64, u64, CapacityAnchorV1,
    kaspa_hashes::Hash, kaspa_hashes::Hash, PublicServiceRulesV1, u8, u64, Hash64);
use crate::palw_gc2::public_court_activation_v1::{self, PublicCourtActivationV1};
// Read the discriminator explicitly so an unknown Court layout never inherits
// V1's shape or accounting. Native rows contain the unframed Borsh body.
impl NativeWireScanV1 for crate::palw_tb1::mad2_first::FirstEnrollmentV1 {
    fn scan_native_wire_v1<R: Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        frame.step()?;
        frame.step()?;
        if frame.short()? != 1 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown MAD2 first enrollment row"));
        }
        <(Hash64, Hash64, u64)>::scan_native_wire_v1(frame)?
            .merge(CapacityAnchorV1::scan_native_wire_v1(frame)?)?
            .merge(<(kaspa_hashes::Hash, kaspa_hashes::Hash, kaspa_hashes::Hash)>::scan_native_wire_v1(frame)?)?
            .merge(Hash64::scan_native_wire_v1(frame)?)
    }
}

impl NativeWireScanV1 for PublicCourtActivationV1 {
    fn scan_native_wire_v1<R: Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        frame.step()?;
        frame.step()?; // u16 version
        let version = frame.short()?;
        if !matches!(version, public_court_activation_v1::VERSION | public_court_activation_v1::MAINNET_VERSION | public_court_activation_v1::MAINNET_MARKET_VERSION | public_court_activation_v1::MAINNET_MDC_VERSION) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown public Court activation row"));
        }
        let mut shape = NativeWireShapeV1::default();
        macro_rules! fields {
            ($($ty:ty),*) => { $(shape = shape.merge(<$ty>::scan_native_wire_v1(frame)?)?;)* };
        }
        if version != public_court_activation_v1::VERSION {
            let mut network = [0u8; 64];
            let mut genesis = [0u8; 64];
            frame.step()?;
            frame.read_exact(&mut network)?;
            frame.step()?;
            frame.read_exact(&mut genesis)?;
            if !crate::palw_gc2::public_activation::mainnet_scope(Hash64::from_bytes(network), Hash64::from_bytes(genesis)) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid Mainnet Court domain"));
            }
        } else {
            fields!(Hash64, Hash64);
        }
        fields!(u64, CapacityAnchorV1, kaspa_hashes::Hash, kaspa_hashes::Hash, kaspa_hashes::Hash, kaspa_hashes::Hash,
            crate::palw_tb1::winner_clock::Policy, calendar::SharedSupply, crate::palw_fast_final600::FastFinalProfileV1, SchedulePolicy);
        if matches!(version, public_court_activation_v1::MAINNET_MARKET_VERSION | public_court_activation_v1::MAINNET_MDC_VERSION) {
            fields!(crate::palw_gc2::mainnet_market::MarketV1);
            if version == public_court_activation_v1::MAINNET_MDC_VERSION {
                fields!(Hash64);
            }
        }
        Ok(shape)
    }
}
use crate::palw_gc2::minimal_activation_v1::IsolatedMinimalActivationV1;
use crate::palw_gc2::public_minimal_activation_v1::PublicMinimalActivationV1;
wire_struct!(PublicMinimalActivationV1; IsolatedMinimalActivationV1, Hash64);
use crate::palw_unified_carrier_and_eligibility_v1::schedule::{SchedulePolicy, NativeRateClockPolicy, meter::CarrierMeter};
use crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1;
wire_struct!(Cad1FlowVectorV1; u64,u64,u64,u64,u64,u64,u64,u64,u64,u64);
wire_struct!(CarrierMeter; Cad1FlowVectorV1,Cad1FlowVectorV1,Cad1FlowVectorV1,Cad1FlowVectorV1,Cad1FlowVectorV1);
impl NativeWireScanV1 for NativeRateClockPolicy {
    fn scan_native_wire_v1<R: Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        frame.step()?;
        if frame.byte()? > 1 { return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown native rate clock policy")); }
        u64::scan_native_wire_v1(frame)
    }
}
wire_struct!(SchedulePolicy; CarrierMeter,NativeRateClockPolicy,u32,u32,u64,u64,Hash64,Hash64,Hash64,u32,
    [u64;6],u64,u64,u64,u64,u64,u32,[u8;32],Cad1FlowVectorV1);
wire_struct!(IsolatedMinimalActivationV1; u16,Hash64,Hash64,Hash64,u64,CapacityAnchorV1,
    kaspa_hashes::Hash,kaspa_hashes::Hash,kaspa_hashes::Hash,crate::palw_fast_final600::FastFinalProfileV1,SchedulePolicy);


wire_struct!(gc2_certification::DatedReceipt; u16, Hash64, Hash64, Hash64, Hash64, u64);
wire_struct!(SelectedCertificationReceipt; Hash64, Hash64, Hash64, Hash64, Hash64, [u8; 64]);
wire_struct!(super::gc2_fault_receipt::Gc2FaultReceipt; u16, Hash64, Hash64, Hash64,
    SelectedCertificationReceipt, Hash64, Hash64, u64, crate::palw_tb1::qf1_terminal_carrier::Qf1RefutationReceipt);

wire_struct!(WorkContext; Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64,
    Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, u64, Hash64, [u8; 33], Hash64, Hash64);
wire_struct!(CertificationSubject; Hash64, Hash64, Hash64, [Hash64; 4], [u64; 4], [u8; 32]);
wire_struct!(OriginalOpening; WorkContext, CertificationSubject, Hash64, Hash64, Hash64);
wire_struct!(crate::palw_gc2::CanonicalComputation; Hash64, Hash64, Hash64, Hash64);
wire_struct!(crate::palw_gc2::registration::AcceptedForfeitureTerms; Hash64, Hash64, u64);
wire_struct!(super::gc2_original_receipt::OriginalSource; u16, WorkContext, crate::palw_gc2::CanonicalComputation,
    Hash64, CertificationSubject, Hash64, u64, u64, Hash64, Hash64, Option<crate::palw_gc2::registration::AcceptedForfeitureTerms>);


wire_struct!(GateCRound; Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, u64, u64, u64);
wire_struct!(dealer::DealerProfile; Hash64, Hash64, Hash64, u64, u16);
wire_struct!(dealer::DealerGrant; GateCRound, Hash64, Hash64, u64, u64, [[u8; 2592]; 4], [[u8; 2592]; 4]);
wire_struct!(fold::DealerCapacityReservation; Hash64, Hash64, Hash64, Hash64, u64);
wire_struct!(economic::OriginalLots; Hash64, [(PalwBondKeyV2, u64, Hash64); 4], u64, u64);
wire_struct!(funding::StageWindow; u64, u64);
wire_struct!(funding::StagePolicy; NativeCarrierEnvelopeV22, u16, u64, u64, u64, u64);
wire_struct!(funding::FundingTerms; Hash64, Hash64, Hash64, Hash64, Hash64, [PalwBondKeyV2; 4], u64, [funding::StageWindow; 7]);
wire_struct!(ReservedStage; Vec<u64>, Vec<[u64; 2]>, [u64; 6], u64, u64);
wire_struct!(funding::FundingRecord; Hash64, funding::FundingTerms, Vec<ReservedStage>, u64, u64);
wire_struct!(calendar::SharedSupply; u16, [u64; 6], [u64; 6], u64, u64, u64);
wire_struct!(funding::FundingPolicy; u64, u64, u64, u64, u64, NativeCarrierEnvelopeV22, calendar::SharedSupply, [funding::StagePolicy; 7]);
wire_struct!(calendar::PendingFunding; dealer::DealerGrant, funding::FundingPolicy, Hash64, u64, Vec<TransactionOutpoint>);
wire_struct!(lifecycle::DealerPlan; calendar::PendingFunding, funding::FundingTerms, [u8; 2592]);

pub(super) fn scan<R: Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if let Some(result) = lifecycle::selected_slots::scan(key, frame) { return result; }
    if let Some(result) = super::gc2_panel_v2::scan(key, frame) { return result; }
    if let Some(result) = super::gc2_dealer_publication::scan(key, frame) { return result; }
    let has_suffix = |prefix: &[u8], len| key.strip_prefix(prefix).is_some_and(|suffix| suffix.len() == len);
    if has_suffix(super::gc2_original_receipt::CONSUMED_ATTEMPT, 64) { return <(Hash64, Hash64)>::scan_native_wire_v1(frame); }
    if has_suffix(super::gc2_original_receipt::FINAL_ATTEMPT, 64) { return <(Hash64, Hash64)>::scan_native_wire_v1(frame); }
    if has_suffix(ORIGINAL_PREFIX, 64) { return OriginalOpening::scan_native_wire_v1(frame); }
    if has_suffix(super::gc2_original_receipt::SOURCE_PREFIX, 64) {
        return super::gc2_original_receipt::OriginalSource::scan_native_wire_v1(frame);
    }
    if has_suffix(gc2_certification::WORK, 64) {
        return if frame.remaining() == crate::palw_gc2::registration::DATED_CERTIFICATE_BYTES as u64 {
            gc2_certification::DatedReceipt::scan_native_wire_v1(frame)
        } else {
            SelectedCertificationReceipt::scan_native_wire_v1(frame)
        };
    }
    if has_suffix(gc2_certification::ATTEMPT, 64) { return Hash64::scan_native_wire_v1(frame); }
    if has_suffix(super::gc2_fault_receipt::PREFIX, 64) {
        return super::gc2_fault_receipt::Gc2FaultReceipt::scan_native_wire_v1(frame);
    }
    if key == super::gc2_protocol_profile::PROFILE_KEY { return super::gc2_protocol_profile::ProtocolProfileRow::scan_native_wire_v1(frame); }
    if key == super::gc2_protocol_profile::PUBLIC_COURT_KEY {
        if frame.remaining() > (public_court_activation_v1::MAX_BYTES - public_court_activation_v1::MAGIC.len()) as u64 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "oversized public Court activation row"));
        }
        return PublicCourtActivationV1::scan_native_wire_v1(frame);
    }
    if key == super::gc2_protocol_profile::PUBLIC_ACTIVATION_KEY { return PublicActivationV1::scan_native_wire_v1(frame); }
    if key == super::gc2_protocol_profile::CAPACITY_KEY { return IsolatedCapacityV1::scan_native_wire_v1(frame); }
    if key == super::gc2_protocol_profile::PUBLIC_MINIMAL_KEY { return PublicMinimalActivationV1::scan_native_wire_v1(frame); }
    if key == super::gc2_protocol_profile::MINIMAL_ACTIVATION_KEY { return IsolatedMinimalActivationV1::scan_native_wire_v1(frame); }
    if key == dealer::PROFILE_KEY { return dealer::DealerProfile::scan_native_wire_v1(frame); }
    if key == fold::TRIALS_KEY || key == lifecycle::PLAN_COUNT { return u32::scan_native_wire_v1(frame); }
    if has_suffix(dealer::ACTIVE_SLOT_PREFIX, 64) { return dealer::DealerGrant::scan_native_wire_v1(frame); }
    if has_suffix(fold::CAPACITY_RESERVATION_PREFIX, 64) { return fold::DealerCapacityReservation::scan_native_wire_v1(frame); }
    if has_suffix(economic::ORIGINAL_LOTS, 64) { return economic::OriginalLots::scan_native_wire_v1(frame); }
    if has_suffix(funding::FUNDING_KEY, 64) { return funding::FundingRecord::scan_native_wire_v1(frame); }
    if has_suffix(funding::consent::AUTHORIZATION_KEY, 64) { return funding::FreezeFundingAuthorization::scan_native_wire_v1(frame); }
    if has_suffix(calendar::PENDING_FUNDING, 64) { return calendar::PendingFunding::scan_native_wire_v1(frame); }
    if has_suffix(lifecycle::shared_units::PREFIX, 64) {
        return lifecycle::shared_units::BookedUnits::scan_native_wire_v1(frame);
    }
    if has_suffix(lifecycle::conditional::PREFIX, 64) {
        return lifecycle::conditional::ConditionalBooking::scan_native_wire_v1(frame);
    }
    if has_suffix(lifecycle::plan2::AUTHORIZATION_KEY, 64) {
        return lifecycle::plan2::PlanAuthorizationV2::scan_native_wire_v1(frame);
    }
    if has_suffix(lifecycle::TERMINAL_RECEIPT, 64) { return <(u64, u64, Hash64)>::scan_native_wire_v1(frame); }
    if [fold::USED_SLOT_PREFIX, fold::USED_RESERVATION_PREFIX, funding::FUNDING_USE, lifecycle::SLOT_USE, lifecycle::plan2::SLOT_USE_V2]
        .into_iter().any(|prefix| has_suffix(prefix, 64))
        || has_suffix(calendar::SERVICE_FEE_LOCK, 68) || has_suffix(lifecycle::UNACTIVATED_DUE, 72)
    {
        return Hash64::scan_native_wire_v1(frame);
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "unallocated GC2 state row"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::qf1_terminal_court::scan_row;

    fn accepts(key: &[u8], raw: &[u8]) -> bool {
        let mut frame = NativeWireReaderV1::new(raw, raw.len() as u64);
        scan_row(key, &mut frame).is_ok() && frame.remaining() == 0
    }

    #[test]
    fn restored_gc2_dealer_state_accepts_only_allocated_native_shapes() {
        let h = Hash64::from_u64_word(1);
        let profile = dealer::DealerProfile { genesis: h, network: h, id: h, from_daa: 7, max_active_slots: 4 };
        let raw = borsh::to_vec(&profile).unwrap();
        assert!(accepts(dealer::PROFILE_KEY, &raw));
        assert!(!accepts(dealer::PROFILE_KEY, &raw[1..]));
        assert!(accepts(fold::TRIALS_KEY, &7u32.to_le_bytes()));
        let fee = [calendar::SERVICE_FEE_LOCK, &[0; 68]].concat();
        assert!(accepts(&fee, h.as_byte_slice()));
        assert!(!accepts(&fee[..fee.len()-1], h.as_byte_slice()));
        assert!(!accepts(&fee, &[0; 65]));
        assert!(!accepts(b"gc2/unassigned/v1", &raw));
        let legacy = [b"gc2/".as_slice(), &[0; 61]].concat();
        assert!(accepts(&legacy, h.as_byte_slice()));
    }

    #[test]
    fn public_court_row_requires_its_exact_key_version_and_native_body() {
        let key = super::super::gc2_protocol_profile::PUBLIC_COURT_KEY;
        assert_eq!(key, b"gc2/public-court-cycle/v1");
        let (_, value) = public_court_activation_v1::fixture();
        let raw = borsh::to_vec(&value).unwrap();
        assert!(accepts(key, &raw));
        assert_eq!(PublicCourtActivationV1::from_native_bytes(&raw).unwrap(), value);
        assert!(!accepts(b"gc2/public-court-cycle/v2", &raw));
        assert!(!accepts(b"gc2/public-court-cycle/v1/", &raw));
        assert!(!accepts(super::super::gc2_protocol_profile::PUBLIC_ACTIVATION_KEY, &raw));
        let mut changed = raw.clone();
        changed[0] += 1;
        for bad in [changed, raw[..raw.len() - 1].to_vec(), [raw.as_slice(), &[0]].concat(), value.to_bytes().unwrap()] {
            assert!(!accepts(key, &bad));
            assert!(PublicCourtActivationV1::from_native_bytes(&bad).is_err());
        }
        let mut invalid = value;
        invalid.shared.total[0] += 1;
        assert!(PublicCourtActivationV1::from_native_bytes(&borsh::to_vec(&invalid).unwrap()).is_err());
    }

    #[test]
    fn public_activation_row_has_one_exact_bounded_native_shape() {
        use crate::palw_gc2::public_activation::{fixture, fixture_v2};
        let key = super::super::gc2_protocol_profile::PUBLIC_ACTIVATION_KEY;
        for activation in [fixture().1, fixture_v2().1] {
            let raw = borsh::to_vec(&activation).unwrap();
            assert!(raw.len() <= crate::palw_gc2::public_activation::MAX_BYTES);
            assert!(accepts(key, &raw));
            assert!(!accepts(key, &raw[..raw.len() - 1]));
            let mut trailing = raw.clone();
            trailing.push(0);
            assert!(!accepts(key, &trailing));
            assert!(!accepts(b"gc2/public-activation/v2", &raw));
        }
    }

    #[test]
    fn prospective_capacity_row_has_one_exact_bounded_native_shape() {
        let (_, capacity) = crate::palw_gc2::capacity_v1::fixture();
        let key = super::super::gc2_protocol_profile::CAPACITY_KEY;
        let raw = borsh::to_vec(&capacity).unwrap();
        assert!(raw.len() <= crate::palw_gc2::capacity_v1::MAX_BYTES);
        assert!(accepts(key, &raw));
        assert!(!accepts(key, &raw[..raw.len() - 1]));
        let mut trailing = raw.clone(); trailing.push(0);
        assert!(!accepts(key, &trailing));
        assert!(!accepts(b"gc2/isolated-capacity/v2", &raw));
    }

}
