use super::*;
use libcrux_ml_dsa::ml_dsa_87;
use crate::{
    acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
    config::genesis::PALW_T12_GENESIS,
    errors::consensus::{ConsensusError, ConsensusResult},
    header::Header,
    palw_gc2::profile::fixture_profile,
    palw_state_v2::{PalwBondKeyV2, gc2_dealer_funding::StageWindow},
    palw_tb1::{bootstrap::Tb1BootstrapPlan, publication::gc2::GateCRound, qualification::Tb1Roster},
    tx::{Transaction, TransactionInput, TransactionOutpoint},
};
use std::sync::Arc;

struct History {
    accepting: Arc<Header>,
    parent: Hash64,
    selected: Hash64,
    missing: bool,
    source: Option<(Hash64, Hash64)>,
    same_branch: bool,
}
impl ConsensusApi for History {
    fn get_header(&self, hash: Hash64) -> ConsensusResult<Arc<Header>> {
        if self.missing || hash != self.accepting.hash {
            return Err(ConsensusError::MissingData(hash));
        }
        Ok(self.accepting.clone())
    }
    fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
        Ok(self.same_branch && self.source.is_some_and(|(_, p)| p == low) && high == self.parent)
    }
    fn get_selected_parent_hash(&self, hash: Hash64) -> ConsensusResult<Hash64> {
        if let Some((src, parent)) = self.source
            && !self.missing
            && src == hash
        {
            return Ok(parent);
        }

        if self.missing || hash != self.accepting.hash {
            return Err(ConsensusError::MissingData(hash));
        }
        Ok(self.parent)
    }
    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        if self.missing {
            return Err(ConsensusError::MissingData(low));
        }
        Ok(low == self.accepting.hash && high == self.selected)
    }
}
struct Fixture {
    profile: Gc2Profile,
    grant: DealerGrant,
    terms: FundingTerms,
    authorization: FreezeFundingAuthorization,
    acceptance: AcceptanceData,
    source: Block,
    native: History,
    owners: [MLDSA87VerificationKey; 4],
}
impl Fixture {
    fn verify(&self) -> io::Result<VerifiedDealerFunding> {
        authenticate(
            &self.native,
            false,
            self.profile,
            self.native.selected,
            &self.grant,
            &self.terms,
            &self.authorization,
            &self.acceptance,
            &self.source,
            &self.owners,
        )
    }
    // Recommit a changed source and opening, so signature rejection cannot
    // accidentally be satisfied by an earlier body or packet digest mismatch.
    fn replace_packet(&mut self, packet: Vec<u8>) {
        let mut transactions = self.source.transactions.as_ref().clone();
        transactions[1].payload = packet;
        transactions[1].finalize();
        self.authorization.transaction = transactions[1].id();
        self.authorization.packet_commitment = packet_commitment(&transactions[1].payload).unwrap();
        self.source = block(transactions, self.source.header.daa_score, self.source.header.blue_score, self.terms.parent);
        self.acceptance[0].block_hash = self.source.hash();
        self.acceptance[0].accepted_transactions[0].transaction_id = self.authorization.transaction;
    }
}
fn block(transactions: Vec<Transaction>, daa: u64, blue: u64, parent: Hash64) -> Block {
    let base = Block::from(&PALW_T12_GENESIS);
    let mut header = (*base.header).clone();
    header.daa_score = daa;
    header.blue_score = blue;
    header.timestamp = daa;
    header.parents_by_level = vec![vec![parent]].try_into().unwrap();
    header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(transactions.iter());
    header.finalize();
    Block::new(header, transactions)
}
fn fixture() -> Fixture {
    let h = Hash64::from_u64_word;
    let profile = fixture_profile(h(100));
    let parent = h(101);
    let dealer_pairs = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
    let owner_pairs = [5, 6, 7, 8].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
    let keys = std::array::from_fn(|i| dealer_pairs[i].verification_key.as_slice().try_into().unwrap());
    let dealers = keys.map(MLDSA87VerificationKey::new);
    let owners = std::array::from_fn(|i| MLDSA87VerificationKey::new(owner_pairs[i].verification_key.as_slice().try_into().unwrap()));
    let coordinates = Tb1BootstrapPlan::coordinates();
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &dealers, f: 1 };
    let mut grant = DealerGrant {
        round: GateCRound {
            network: profile.manifest().network,
            genesis: profile.manifest().genesis,
            profile: profile.dealer_id(),
            authorization: Hash64::default(),
            slot: h(102),
            roster_root: Hash64::from_bytes(roster.root().unwrap()),
            close_blue_score: 40,
            release_from_daa: 50,
            deadline_exclusive_daa: 60,
        },
        authority_anchor: h(103),
        reserved_capacity: Hash64::default(),
        exchange_from_blue: 30,
        exchange_until_blue: 35,
        holder_keys: keys,
        channel_keys: std::array::from_fn(|i| owners[i].as_slice().try_into().unwrap()),
    };
    let mut terms = FundingTerms {
        parent,
        grant: Hash64::default(),
        reservation: Hash64::default(),
        capacity_policy: profile.manifest().dealer.capacity_policy,
        payment_budget: h(104),
        bonds: std::array::from_fn(|seat| PalwBondKeyV2(TransactionOutpoint::new(h(105), seat as u32))),
        until_daa: 70,
        stages: [StageWindow { earliest_daa: 25, deadline_daa: 29 }; 7],
    };
    terms.reservation = terms.reservation_id(grant.round.genesis, grant.round.slot).unwrap();
    grant.reserved_capacity = terms.reservation;
    grant.round.authorization = grant.authorization_id().unwrap();
    terms.grant = grant.round.authorization;
    let signatures: [MLDSA87Signature; 8] = std::array::from_fn(|index| {
        let seat = index / 2;
        let message = terms.consent_message_v2(profile.id(), seat, &dealers[seat], &owners[seat]).unwrap();
        let pair = if index % 2 == 0 { &dealer_pairs[seat] } else { &owner_pairs[seat] };
        ml_dsa_87::sign(&pair.signing_key, message.as_byte_slice(), CONSENT_DOMAIN_V2, [index as u8; 32]).unwrap()
    });
    let packet = terms.encode_funding_v2(profile.id(), std::array::from_fn(|i| signatures[i].as_slice().try_into().unwrap())).unwrap();
    let base = Block::from(&PALW_T12_GENESIS);
    let mut transaction = base.transactions[0].clone();
    transaction.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
    transaction.inputs.push(TransactionInput::new(TransactionOutpoint::new(h(106), 0), vec![], 0, 0));
    transaction.payload = packet;
    transaction.finalize();
    let transaction_id = transaction.id();
    let packet_hash = packet_commitment(&transaction.payload).unwrap();
    // The source is a merged sibling, not the accepting block or its semantic parent.
    let source = block(vec![base.transactions[0].clone(), transaction], 21, 21, parent);
    let accepting = block(base.transactions.as_ref().clone(), 22, 22, parent);
    let authorization = FreezeFundingAuthorization {
        version: FREEZE_CONSENT_VERSION,
        protocol_profile: profile.id(),
        reservation: terms.reservation,
        grant: terms.grant,
        transaction: transaction_id,
        accepted_block: accepting.hash(),
        accepted_daa: 22,
        packet_commitment: packet_hash,
    };
    let acceptance = vec![MergesetBlockAcceptanceData {
        block_hash: source.hash(),
        accepted_transactions: vec![AcceptedTxEntry { transaction_id, index_within_block: 1 }],
    }];
    Fixture {
        profile,
        grant,
        terms,
        authorization,
        acceptance,
        source,
        native: History { accepting: accepting.header, parent, selected: h(107), missing: false, source: None, same_branch: true },
        owners,
    }
}

#[test]
fn gc2_funding_origin_uses_actual_acceptance_and_merged_source() {
    let fixture = fixture();
    let verified = fixture.verify().unwrap();
    assert_eq!(verified.authorization(), &fixture.authorization);
    assert_eq!(verified.original_parent(), fixture.terms.parent);
    assert_eq!(verified.source(), FundingSource { source_block: fixture.source.hash(), transaction_index: 1 });
    assert_ne!(verified.source().source_block, verified.authorization().accepted_block);
    assert_ne!(fixture.source.header.daa_score, fixture.authorization.accepted_daa);
    // No current selected-tip header is provided: arrival time cannot change
    // a historically accepted consent or its original signing window.
    let raw = &fixture.source.transactions[1].payload;
    let expected =
        Hash64::from_bytes(Sha3_512::new().chain_update(PACKET_DOMAIN).chain_update(borsh::to_vec(raw).unwrap()).finalize().into());
    assert_eq!(packet_commitment(raw).unwrap(), expected);
}

#[test]
fn gc2_funding_origin_rejects_missing_duplicate_and_wrong_acceptance_index() {
    let mut fixture = fixture();
    let saved = fixture.acceptance[0].accepted_transactions.clone();
    fixture.acceptance[0].accepted_transactions.clear();
    assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData);
    fixture.acceptance[0].accepted_transactions = vec![saved[0].clone(), saved[0].clone()];
    assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData);
    for index in [0, 2] {
        fixture.acceptance[0].accepted_transactions = saved.clone();
        fixture.acceptance[0].accepted_transactions[0].index_within_block = index;
        assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}

#[test]
fn gc2_funding_origin_keeps_missing_history_and_limits_retryable() {
    let mut fixture = fixture();
    fixture.native.missing = true;
    assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    fixture.native.missing = false;
    let mut limits = fixture.profile.manifest().history;
    limits.max_merge_groups = 0;
    assert_eq!(
        locate_source(&fixture.acceptance, fixture.authorization.transaction, limits).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    limits.max_merge_groups = 1;
    limits.max_accepted_transactions = 0;
    assert_eq!(
        locate_source(&fixture.acceptance, fixture.authorization.transaction, limits).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn gc2_funding_origin_rejects_changed_accepting_point_and_semantic_parent() {
    let mut fixture = fixture();
    fixture.authorization.accepted_daa += 1;
    assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData);
    fixture.authorization.accepted_daa -= 1;
    fixture.native.parent = Hash64::from_u64_word(999);
    assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData);
    fixture.native.parent = fixture.terms.parent;
    assert_eq!(
        authenticate(
            &fixture.native,
            false,
            fixture.profile,
            Hash64::from_u64_word(998),
            &fixture.grant,
            &fixture.terms,
            &fixture.authorization,
            &fixture.acceptance,
            &fixture.source,
            &fixture.owners
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn gc2_funding_origin_rejects_uncommitted_body_and_every_corrupted_consent() {
    let mut fixture = fixture();
    let original = fixture.source.transactions[1].payload.clone();
    let mut transactions = fixture.source.transactions.as_ref().clone();
    transactions[1].payload[100] ^= 1;
    transactions[1].finalize();
    let source = Block::new((*fixture.source.header).clone(), transactions);
    assert_eq!(
        authenticate(
            &fixture.native,
            false,
            fixture.profile,
            fixture.native.selected,
            &fixture.grant,
            &fixture.terms,
            &fixture.authorization,
            &fixture.acceptance,
            &source,
            &fixture.owners
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::InvalidData
    );
    for index in 0..8 {
        let mut changed = original.clone();
        changed[74 + FUNDING_TERMS_BYTES + index * MLDSA87_SIGNATURE_LEN] ^= 1;
        fixture.replace_packet(changed);
        assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData, "signature {index}");
    }
}

#[test]
fn gc2_funding_origin_rejects_old_format_and_wrong_original_owner() {
    let mut fixture = fixture();
    let original = fixture.source.transactions[1].payload.clone();
    let replacement = ml_dsa_87::generate_key_pair([99; 32]);
    fixture.owners[0] = MLDSA87VerificationKey::new(replacement.verification_key.as_slice().try_into().unwrap());
    assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData);
    let mut old = b"GC2DEAL1".to_vec();
    old.extend_from_slice(&original[74..]);
    fixture.replace_packet(old);
    assert_eq!(fixture.verify().unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn gc2_deal2_signed_source_parent_allows_linear_and_delayed_acceptance_only_on_its_selected_branch() {
    let mut f = fixture();
    let verify = |f: &Fixture, conditional| {
        authenticate(
            &f.native,
            conditional,
            f.profile,
            f.native.selected,
            &f.grant,
            &f.terms,
            &f.authorization,
            &f.acceptance,
            &f.source,
            &f.owners,
        )
    };
    f.native.source = Some((f.source.hash(), f.terms.parent));
    f.native.parent = f.source.hash();
    assert_eq!(verify(&f, true).unwrap().original_parent(), f.terms.parent);
    assert!(verify(&f, false).is_err());
    f.native.parent = Hash64::from_u64_word(150);
    assert!(verify(&f, true).is_ok());
    f.native.same_branch = false;
    assert!(verify(&f, true).is_err());
    f.native.same_branch = true;
    f.native.source = Some((f.source.hash(), Hash64::from_u64_word(151)));
    assert!(verify(&f, true).is_err());
    f.native.missing = true;
    assert_eq!(verify(&f, true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
}
