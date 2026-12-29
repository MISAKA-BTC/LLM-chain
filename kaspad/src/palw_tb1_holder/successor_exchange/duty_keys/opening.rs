//! Read-only source for proactive retention by the local selected worker.
//! The caller checks the selected registration block before and after this
//! read. No peer request, payment, owner request or key store is used here.
use super::super::channel_recovery::Query;
use super::*;
use kaspa_consensus_core::palw_tb1::common_keys::BindingConsent;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};

impl Worker {
    pub(in crate::palw_tb1_holder::successor_exchange) fn retained_channel(&self, query: Query) -> io::Result<Option<[u8; 2592]>> {
        let mut slots = self.intents.iter().enumerate().filter(|(_, i)| i.assignment == query.assignment);
        let Some((slot, intent)) = slots.next() else { return Ok(None) };
        if slots.next().is_some() {
            return Err(invalid("ambiguous retained duty assignment"));
        }
        if intent.seat != query.seat {
            return Ok(None);
        }
        self.check_shape(intent)?;
        let packet_path = self.journal.join(self.name(slot, "packet"));
        let intent_path = self.journal.join(self.name(slot, "intent"));
        let Some(packet) = intent.retained_packet(&packet_path, &intent_path)? else { return Ok(None) };
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            self.params.net.to_string().as_bytes(),
            Some(self.params.genesis.hash),
        );
        intent.open_channel(&packet, query, network, &self.keys, &self.terms.channels).map(Some)
    }
}

impl Intent {
    fn retained_packet(&self, packet_path: &Path, intent_path: &Path) -> io::Result<Option<Vec<u8>>> {
        // A reservation may precede signing. A packet without the precise
        // reservation, however, cannot be attributed to this slot.
        let Some(packet) = bounded_packet(packet_path, self.wire_format().1)? else { return Ok(None) };
        if bounded_packet(intent_path, 2048)? != Some(borsh::to_vec(self)?) {
            return Err(invalid("missing or changed retained duty intent"));
        }
        Ok(Some(packet))
    }

    fn open_channel(
        &self,
        packet: &[u8],
        query: Query,
        network: Hash64,
        keys: &[[u8; 2592]; 2],
        channels: &[Hash64; 3],
    ) -> io::Result<[u8; 2592]> {
        let (tag, len) = self.wire_format();
        let malformed = || invalid("invalid retained duty registration");
        if packet.len() != len
            || self.assignment != query.assignment
            || self.seat != query.seat
            || channels.get(usize::from(query.purpose)) != Some(&query.commitment)
        {
            return Err(malformed());
        }
        let (body, rest) =
            packet.strip_prefix(tag).and_then(|p| p.split_first_chunk::<{ common_keys::BODY_LEN }>()).ok_or_else(malformed)?;
        let rest = rest.strip_prefix(self.proposal.as_slice()).ok_or_else(malformed)?;
        let (possession, rest) = rest.split_first_chunk::<4627>().ok_or_else(malformed)?;
        let (owner, rows) = rest.split_first_chunk::<4627>().ok_or_else(malformed)?;
        let consent = if self.proposal.is_empty() { BindingConsent::Original } else { BindingConsent::Schedule(self.terms) };
        let binding = CommonDutyKeyBinding::verify_possessions_for(body, possession, rows, consent).map_err(invalid)?;
        if binding.network != network
            || binding.signing_key != keys[1]
            || &binding.channels != channels
            || kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(
                &MLDSA87VerificationKey::new(keys[0]),
                &consent.message(body),
                consent.owner_domain(),
                &MLDSA87Signature::new(*owner),
            )
            .is_err()
        {
            return Err(malformed());
        }
        let purpose = *RecoveryPurpose::ORDERED.get(usize::from(query.purpose)).ok_or_else(malformed)?;
        CommonDutyKeyBinding::open_selected_channel(packet, query.assignment, query.seat, purpose, query.commitment)
            .filter(|key| query.matches(key))
            .ok_or_else(malformed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    use libcrux_ml_dsa::ml_dsa_87;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn intent() -> Intent {
        Intent {
            parent_assignment: h(1),
            parent_authority: h(2),
            generation: 1,
            assignment: h(3),
            seat: 1,
            terms: Hash64::default(),
            proposal: Vec::new(),
        }
    }

    #[test]
    fn original_packet_requires_its_own_exact_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let packet = dir.path().join("0.packet");
        let journal = dir.path().join("0.intent");
        let i = intent();
        let read = || i.retained_packet(&packet, &journal);
        std::fs::write(dir.path().join("0.request"), i.quote_packet()).unwrap();
        assert!(read().unwrap().is_none());
        std::fs::write(&packet, i.quote_packet()).unwrap();
        assert!(read().is_err());
        std::fs::write(&journal, borsh::to_vec(&Intent { generation: 2, ..i.clone() }).unwrap()).unwrap();
        assert!(read().is_err());
        std::fs::write(&journal, borsh::to_vec(&i).unwrap()).unwrap();
        assert_eq!(read().unwrap(), Some(i.quote_packet()));
        std::fs::write(&packet, vec![0; common_keys::PAYLOAD_LEN + 1]).unwrap();
        assert!(read().is_err());
    }

    #[test]
    fn only_the_bound_public_row_opens_in_either_registration_format() {
        let [owner, worker, exec, panel, role] = [1, 2, 3, 4, 5].map(|n| ml_dsa_87::generate_key_pair([n; 32]));
        let keys: [[u8; 2592]; 2] = [*owner.verification_key.as_ref(), *worker.verification_key.as_ref()];
        let rows = [exec, panel, role];
        let channels = rows.each_ref().map(|r| common_keys::channel_commitment(r.verification_key.as_ref()));
        let mut i = intent();
        let network = h(5);
        let binding = CommonDutyKeyBinding {
            network,
            assignment: i.assignment,
            seat: i.seat,
            operator: h(6),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(7), 0)),
            signing_key: keys[1],
            channels,
        };
        let body: [u8; common_keys::BODY_LEN] = borsh::to_vec(&binding).unwrap().try_into().unwrap();
        for consent in [BindingConsent::Original, BindingConsent::Schedule(h(8))] {
            if let BindingConsent::Schedule(terms) = consent {
                i.terms = terms;
                i.proposal = vec![9; default_schedule::PROPOSAL_BYTES];
            }
            let message = consent.message(&body);
            let mut packet = [consent.tag().as_slice(), body.as_slice(), &i.proposal].concat();
            for (pair, domain) in [(&worker, consent.worker_domain()), (&owner, consent.owner_domain())] {
                packet.extend_from_slice(ml_dsa_87::sign(&pair.signing_key, &message, domain, [0; 32]).unwrap().as_slice());
            }
            for (pair, domain) in rows.iter().zip(common_keys::CHANNEL_DOMAINS) {
                packet.extend_from_slice(pair.verification_key.as_slice());
                packet.extend_from_slice(ml_dsa_87::sign(&pair.signing_key, &body, domain, [0; 32]).unwrap().as_slice());
            }
            let open = |bytes: &[u8], q| i.open_channel(bytes, q, network, &keys, &channels);
            let q = Query { assignment: i.assignment, seat: i.seat, purpose: 0, commitment: channels[0], block: h(11) };
            for (p, row) in rows.iter().enumerate() {
                let key = open(&packet, Query { purpose: p as u8, commitment: channels[p], ..q }).unwrap();
                assert_eq!(&key[..], row.verification_key.as_slice());
            }
            for wrong in [
                Query { seat: 0, ..q },
                Query { assignment: h(12), ..q },
                Query { purpose: 1, ..q },
                Query { purpose: u8::MAX, ..q },
                Query { commitment: channels[2], ..q },
            ] {
                assert!(open(&packet, wrong).is_err());
            }
            assert!(open(&packet[..packet.len() - 1], q).is_err());
            for offset in [
                0,
                8 + common_keys::BODY_LEN,
                8 + common_keys::BODY_LEN + i.proposal.len() + 4627,
                packet.len() - common_keys::CHANNEL_ROW,
            ] {
                packet[offset] ^= 1;
                assert!(open(&packet, q).is_err());
                packet[offset] ^= 1;
            }
        }
    }
}
