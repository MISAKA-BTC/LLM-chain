//! Ordinary v3 header identity, deterministic acceptance, and SecurityParent
//! binding. Acquisition results and execution-authorized links are distinct.
use super::{
    SecurityAnchorOrder,
    credit::{CertifiedCreditIndex, history::HistoryError},
    order::{EffectiveAcceptanceOrder, OrderError},
    profile::Gc2Profile,
};
use crate::{
    Hash64,
    acceptance_data::MergesetBlockAcceptanceData,
    hashing::header::{committed_palw_parent_root, hash, pre_pow_hash_64},
    header::{GC2_HEADER_VERSION, Gc2HeaderExtension, Header},
};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;

#[derive(Debug, Eq, PartialEq)]
pub enum HeaderBindingError {
    Shape,
    Version,
    Profile,
    BeforeActivation,
    Parent,
    UncommittedParentState,
    WrongBlockId,
    WrongFoldState,
    WrongFoldOrder,
    WrongRecord,
    Acceptance(OrderError<Infallible>),
}

/// The normal execution owner supplies the one plan it actually executed.
/// Merely copying the header's declared parent/state does not produce a fold.
pub struct SecurityParentFold<'a> {
    pub order: &'a EffectiveAcceptanceOrder,
    pub parent_palw_commitment: Hash64,
    pub utxo_commitment: Hash64,
    pub acceptance: &'a [MergesetBlockAcceptanceData],
}

fn check_profile(profile: Gc2Profile, header: &Header) -> Result<(), HeaderBindingError> {
    if header.version != GC2_HEADER_VERSION {
        return Err(HeaderBindingError::Version);
    }
    header.check_gc2_extension_shape().map_err(|_| HeaderBindingError::Shape)?;
    if !profile.active_at(header.daa_score) {
        return Err(HeaderBindingError::BeforeActivation);
    }
    if header.gc2_extension.contract_id != profile.id() {
        return Err(HeaderBindingError::Profile);
    }
    if !header.direct_parents().contains(&header.gc2_extension.security_parent) {
        return Err(HeaderBindingError::Parent);
    }
    if header.pow_algo_id == crate::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1 {
        if !profile.exec_annex_at(header.daa_score) || header.direct_parents().len() != 1 {
            return Err(HeaderBindingError::Profile);
        }
        let envelope = crate::palw_exec_v2::PalwExecV2Envelope::decode(&header.palw_commitment)
            .map_err(|_| HeaderBindingError::Shape)?;
        if envelope.validate_shape().is_err() || envelope.tx_permit.is_none() || envelope.work_slice.is_some()
            || envelope.anchor != header.gc2_extension.security_parent || envelope.network_domain != profile.manifest().network
            || envelope.expected_payload_root(header.hash_merkle_root) != Some(envelope.payload_root) {
            return Err(HeaderBindingError::Shape);
        }
    }
    if committed_palw_parent_root(header).is_none() {
        return Err(HeaderBindingError::UncommittedParentState);
    }
    Ok(())
}

/// Finalize a template only after its UTXO/PALW/EVM owner fixed this strict
/// parent/order. Fee reselection must rebuild the plan, commitments and PoW.
pub fn finalize_template(profile: Gc2Profile, header: &mut Header, fold: &SecurityParentFold<'_>) -> Result<(), HeaderBindingError> {
    if header.version != GC2_HEADER_VERSION {
        return Err(HeaderBindingError::Version);
    }
    if fold.order.profile() != profile.id() {
        return Err(HeaderBindingError::Profile);
    }
    if header.direct_parents() != fold.order.raw_parents() {
        return Err(HeaderBindingError::Parent);
    }
    if committed_palw_parent_root(header) != Some(fold.parent_palw_commitment) || header.utxo_commitment != fold.utxo_commitment {
        return Err(HeaderBindingError::WrongFoldState);
    }
    let extension = Gc2HeaderExtension {
        contract_id: profile.id(),
        security_parent: fold.order.security_parent(),
        ordered_acceptance_root: fold.order.commitment(profile, header.daa_score, fold.acceptance).map_err(HeaderBindingError::Acceptance)?,
    };
    let previous = header.gc2_extension;
    header.gc2_extension = extension;
    if let Err(error) = check_profile(profile, header) {
        header.gc2_extension = previous;
        return Err(error);
    }
    header.try_finalize().map_err(|_| HeaderBindingError::Shape)?;
    Ok(())
}

/// This type validates profile, fixed extension and identity only. It is not
/// a receipt for PoW, body, UTXO/PALW/EVM execution, or safe-head selection.
pub struct PinnedGc2Header<'a> {
    profile: Gc2Profile,
    header: &'a Header,
}
impl<'a> PinnedGc2Header<'a> {
    pub fn read(profile: Gc2Profile, header: &'a Header, expected_block: Hash64) -> Result<Self, HeaderBindingError> {
        check_profile(profile, header)?;
        if header.hash != expected_block || hash(header) != expected_block {
            return Err(HeaderBindingError::WrongBlockId);
        }
        Ok(Self { profile, header })
    }
    pub fn block(&self) -> Hash64 {
        self.header.hash
    }
    pub fn declared_security_parent(&self) -> Hash64 {
        self.header.gc2_extension.security_parent
    }
    pub fn effective_order(&self) -> Hash64 {
        self.header.gc2_extension.ordered_acceptance_root
    }
    pub fn pre_pow_hash(&self) -> Hash64 {
        pre_pow_hash_64(self.header)
    }

    /// Publication belongs after every ordinary consensus check and the
    /// atomic execution delta. This compares real fold results, not declarations.
    pub fn bind_accepted_fold(&self, fold: &SecurityParentFold<'_>) -> Result<Gc2AcceptedLink, HeaderBindingError> {
        // An EXEC header carries a check-only fold. It cannot become a ledger parent.
        if self.header.pow_algo_id == crate::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1 {
            return Err(HeaderBindingError::Parent);
        }
        if fold.order.profile() != self.profile.id() {
            return Err(HeaderBindingError::Profile);
        }
        if fold.order.security_parent() != self.declared_security_parent() || fold.order.raw_parents() != self.header.direct_parents()
        {
            return Err(HeaderBindingError::Parent);
        }
        if committed_palw_parent_root(self.header) != Some(fold.parent_palw_commitment)
            || self.header.utxo_commitment != fold.utxo_commitment
        {
            return Err(HeaderBindingError::WrongFoldState);
        }
        if fold.order.commitment(self.profile, self.header.daa_score, fold.acceptance).map_err(HeaderBindingError::Acceptance)? != self.effective_order() {
            return Err(HeaderBindingError::WrongFoldOrder);
        }
        Ok(Gc2AcceptedLink {
            record: Gc2LinkRecord {
                version: 1,
                profile: self.profile.id(),
                block: self.block(),
                parent: self.declared_security_parent(),
                parent_palw_commitment: fold.parent_palw_commitment,
                utxo_commitment: fold.utxo_commitment,
                ordered_acceptance_root: self.effective_order(),
            },
        })
    }

    /// A raw DB row is data, not authority. Restore rechecks the same fold
    /// and exact record before exposing the opaque accepted link.
    pub fn restore_link(&self, record: &Gc2LinkRecord, fold: &SecurityParentFold<'_>) -> Result<Gc2AcceptedLink, HeaderBindingError> {
        let verified = self.bind_accepted_fold(fold)?;
        if &verified.record != record {
            return Err(HeaderBindingError::WrongRecord);
        }
        Ok(verified)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, Serialize, Deserialize)]
pub struct Gc2LinkRecord {
    pub version: u16,
    pub profile: Hash64,
    pub block: Hash64,
    pub parent: Hash64,
    pub parent_palw_commitment: Hash64,
    pub utxo_commitment: Hash64,
    pub ordered_acceptance_root: Hash64,
}
/// No Deserialize implementation: bytes cannot manufacture an accepted link.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Gc2AcceptedLink {
    record: Gc2LinkRecord,
}
impl Gc2AcceptedLink {
    pub fn record(&self) -> Gc2LinkRecord {
        self.record
    }
    pub fn profile(&self) -> Hash64 {
        self.record.profile
    }
    pub fn block(&self) -> Hash64 {
        self.record.block
    }
    pub fn parent(&self) -> Hash64 {
        self.record.parent
    }
    pub fn parent_palw_commitment(&self) -> Hash64 {
        self.record.parent_palw_commitment
    }
    pub fn effective_order(&self) -> Hash64 {
        self.record.ordered_acceptance_root
    }
}

/// Portable only in-process: the child and anchor can be attached to the tip
/// solely by consuming consecutive native accepted links of this profile.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Gc2AcceptedAncestryV1{tip:Hash64,anchor:Gc2AcceptedLink,child:Gc2AcceptedLink}
impl Gc2AcceptedAncestryV1{
    pub fn tip(&self)->Hash64{self.tip}
    pub fn anchor(&self)->Gc2AcceptedLink{self.anchor}
    pub fn child(&self)->Gc2AcceptedLink{self.child}
}
#[derive(Clone,Copy,Debug)]
pub struct Gc2AcceptedWalkV1{profile:Hash64,tip:Hash64,cursor:Hash64,last:Option<Gc2AcceptedLink>}
impl Gc2AcceptedWalkV1{
    pub fn new(profile:Gc2Profile,tip:Hash64)->Self{Self{profile:profile.id(),tip,cursor:tip,last:None}}
    pub fn push(&mut self,link:Gc2AcceptedLink)->bool{
        if link.profile()!=self.profile||link.block()!=self.cursor||link.parent()==self.cursor{return false}
        self.cursor=link.parent();self.last=Some(link);true
    }
    /// Append a nonempty, contiguous accepted segment after independently
    /// walking from a newer tip to its exact start. No endpoint verdict yet.
    pub fn append_segment(&mut self, segment: Self, endpoint: Hash64) -> bool {
        if self.profile != segment.profile || self.cursor != segment.tip
            || segment.cursor != endpoint || segment.last.is_none()
            || segment.cursor == self.tip || segment.cursor == segment.tip {
            return false;
        }
        self.cursor = segment.cursor;
        self.last = segment.last;
        true
    }

    pub fn finish(&self,anchor:Gc2AcceptedLink)->Option<Gc2AcceptedAncestryV1>{
        let child=self.last?;
        (anchor.profile()==self.profile && anchor.block()==self.cursor && child.parent()==anchor.block())
            .then_some(Gc2AcceptedAncestryV1{tip:self.tip,anchor,child})
    }
    pub fn join(&self,tail:Gc2AcceptedAncestryV1)->Option<Gc2AcceptedAncestryV1>{
        (tail.tip==self.cursor && tail.anchor.profile()==self.profile)
            .then_some(Gc2AcceptedAncestryV1{tip:self.tip,..tail})
    }
}

crate::palw_native_resource_v1::native_struct!(Gc2LinkRecord; version, profile, block, parent, parent_palw_commitment, utxo_commitment, ordered_acceptance_root);
crate::palw_native_resource_v1::native_struct!(Gc2AcceptedLink; record);

#[derive(Debug, Eq, PartialEq)]
pub enum LinkReadError<E> {
    Store(E),
    Scope,
}

pub fn select_certified_head<E>(
    profile: Gc2Profile,
    credit: &CertifiedCreditIndex,
    mut read: impl FnMut(Hash64) -> Result<Option<Gc2AcceptedLink>, E>,
) -> Result<SecurityAnchorOrder, HistoryError<LinkReadError<E>>> {
    credit.secure_head(profile.manifest().bootstrap.block, profile.manifest().history.max_parent_reads as usize, |block| {
        let Some(link) = read(block).map_err(LinkReadError::Store)? else {
            return Ok(None);
        };
        if link.profile() != profile.id() || link.block() != block {
            return Err(LinkReadError::Scope);
        }
        Ok(Some(link.parent()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        acceptance_data::AcceptedTxEntry,
        palw_gc2::{order::effective_acceptance_order, profile::fixture_profile},
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn gc2_ancestry_proof_requires_contiguous_accepted_links_of_the_original_tip_and_profile() {
        let profile=fixture_profile(h(1));
        let link=|id,u|Gc2AcceptedLink{record:Gc2LinkRecord{version:1,profile:profile.id(),block:h(id),parent:h(u),
            parent_palw_commitment:h(10),utxo_commitment:h(11),ordered_acceptance_root:h(12)}};
        let mut tail=Gc2AcceptedWalkV1::new(profile,h(3));
        assert!(tail.finish(link(2,1)).is_none());
        assert!(!tail.push(link(4,2)));
        assert!(tail.push(link(3,2)));
        let verified=tail.finish(link(2,1)).unwrap();
        assert_eq!((verified.tip(),verified.child().block(),verified.anchor().block()),(h(3),h(3),h(2)));
        let mut prefix=Gc2AcceptedWalkV1::new(profile,h(5));
        assert!(prefix.join(verified).is_none());
        let mut foreign=link(5,4);foreign.record.profile=h(99);
        assert!(!prefix.push(foreign));
        assert!(prefix.push(link(5,4)));
        assert!(prefix.join(verified).is_none());
        assert!(prefix.push(link(4,3)));
        let mut resumed = prefix;
        assert!(!resumed.append_segment(tail, h(99)));
        assert!(resumed.append_segment(tail, h(2)));
        assert!(!resumed.append_segment(tail, h(2)));
        let continued = resumed.finish(link(2,1)).unwrap();
        assert_eq!((continued.tip(),continued.child().block()),(h(5),h(3)));
        let joined=prefix.join(verified).unwrap();
        assert_eq!((joined.tip(),joined.child(),joined.anchor()),(h(5),link(3,2),link(2,1)));
        assert!(prefix.finish(link(2,1)).is_none());
    }

    #[test]
    fn gc2_exec_annex_header_can_never_publish_an_accepted_link() {
        check_lane_header(crate::palw_gc2::profile::fixture_exec_annex_profile());
        check_lane_header(crate::palw_gc2::mainnet_contract_tests::market_exec_profile());
    }

    fn check_lane_header(p: Gc2Profile) {
        use crate::{palw_exec_v2::*, palw_execution_lane_v1::{PALW_EXEC_MLDSA87_PUBKEY_LEN, PALW_EXEC_MLDSA87_SIGNATURE_LEN}};
        let parent = h(42);
        let daa = p.exec_annex_activation_daa().unwrap();
        let order = effective_acceptance_order(p, parent, &[parent], |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))).unwrap();
        let groups = [MergesetBlockAcceptanceData {
            block_hash: parent, accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(43), index_within_block: 0 }],
        }];
        let fold = SecurityParentFold { order: &order, parent_palw_commitment: h(48), utxo_commitment: h(46), acceptance: &groups };
        let e = PalwExecV2Envelope {
            version: PALW_EXEC_V2_WIRE_VERSION, network_domain: p.manifest().network, anchor: parent,
            subtype: PalwExecSubtypeV2::Tx, tx_permit: Some(PalwExecTxPermitV2 { round: 42, permit_index: 0 }),
            work_slice: None, payload_root: h(44),
            executor_bond: crate::palw_state_v2::PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(8), 0)),
            pubkey: vec![5; PALW_EXEC_MLDSA87_PUBKEY_LEN], signature: vec![6; PALW_EXEC_MLDSA87_SIGNATURE_LEN],
        };
        let mut header = Header::new_finalized(GC2_HEADER_VERSION, vec![vec![parent]].try_into().unwrap(),
            h(44), h(45), h(46), 100, 0x207fffff, 17, crate::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1,
            daa, 0u64.into(), 20, h(47)).with_palw_state_root(h(48)).with_palw_commitment(e.encode());
        finalize_template(p, &mut header, &fold).unwrap();
        let mut early = header.clone();
        early.daa_score = daa - 1;
        assert!(finalize_template(p, &mut early, &fold).is_err());
        if p.public_activation_id().is_some() {
            assert!(PinnedGc2Header::read(p.without_public_minimal_activation(), &header, header.hash).is_err());
        }
        let pinned = PinnedGc2Header::read(p, &header, header.hash).unwrap();
        assert_eq!(pinned.bind_accepted_fold(&fold), Err(HeaderBindingError::Parent));
        header.palw_state_root = Hash64::default();
        header.finalize();
        assert!(PinnedGc2Header::read(p, &header, header.hash).is_err());
        header.palw_state_root = h(48);
        header.parents_by_level.set_direct_parents(vec![parent, h(99)]);
        header.finalize();
        assert!(PinnedGc2Header::read(p, &header, header.hash).is_err());
    }

    #[test]
    fn gc2_v3_header_requires_the_real_parent_order_and_state_fold() {
        let parent = h(42);
        let profile = fixture_profile(parent);
        let raw_parents = [parent];
        let order = effective_acceptance_order(profile, parent, &raw_parents, |_| Ok::<_, ()>(None), |_, _| Ok(Some(false))).unwrap();
        let acceptance = [MergesetBlockAcceptanceData {
            block_hash: parent,
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(43), index_within_block: 0 }],
        }];
        let mut header = Header::new_finalized(
            GC2_HEADER_VERSION,
            vec![raw_parents.to_vec()].try_into().unwrap(),
            h(44),
            h(45),
            h(46),
            100,
            0x207fffff,
            17,
            crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID,
            20,
            0u64.into(),
            20,
            h(47),
        )
        .with_palw_state_root(h(48));
        let fold =
            SecurityParentFold { order: &order, parent_palw_commitment: h(48), utxo_commitment: h(46), acceptance: &acceptance };
        assert!(PinnedGc2Header::read(profile, &header, header.hash).is_err());
        finalize_template(profile, &mut header, &fold).unwrap();
        let pinned = PinnedGc2Header::read(profile, &header, header.hash).unwrap();
        let link = pinned.bind_accepted_fold(&fold).unwrap();
        assert_eq!((link.parent(), link.block(), link.profile()), (parent, header.hash, profile.id()));
        let bytes = borsh::to_vec(&link.record()).unwrap();
        let restored: Gc2LinkRecord = borsh::from_slice(&bytes).unwrap();
        assert_eq!(pinned.restore_link(&restored, &fold).unwrap(), link);
        let bad_state = SecurityParentFold { parent_palw_commitment: h(49), ..fold };
        assert_eq!(pinned.bind_accepted_fold(&bad_state), Err(HeaderBindingError::WrongFoldState));
        let bad_utxo = SecurityParentFold { utxo_commitment: h(49), ..fold };
        assert_eq!(pinned.bind_accepted_fold(&bad_utxo), Err(HeaderBindingError::WrongFoldState));
        let mut wrong_record = restored;
        wrong_record.parent = h(99);
        assert_eq!(pinned.restore_link(&wrong_record, &fold), Err(HeaderBindingError::WrongRecord));
        let mut wrong_id = header.clone();
        wrong_id.gc2_extension.security_parent = h(99);
        assert!(PinnedGc2Header::read(profile, &wrong_id, header.hash).is_err());
        let changed = [MergesetBlockAcceptanceData {
            block_hash: parent,
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(44), index_within_block: 0 }],
        }];
        let bad_order = SecurityParentFold { acceptance: &changed, ..fold };
        assert_eq!(pinned.bind_accepted_fold(&bad_order), Err(HeaderBindingError::WrongFoldOrder));
    }
}
