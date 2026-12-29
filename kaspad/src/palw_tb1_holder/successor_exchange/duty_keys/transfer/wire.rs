//! Transport checks for the two public, split-custody exchanges. No result
//! authorizes signing or spending. Both endpoints still consult native state.
use super::super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::mldsa87_key_id,
    palw_gc2::public_activation::genesis_contract_network,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION,
    palw_state_v2::palw_operator_id_v2,
    palw_tb1::common_role::intent::{self, Statement},
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use misaka_palw_remote::tb1_exposure::resident_authority::enrollment::Mandate;

const SIGNATURE: usize = 4627;
const ROW: usize = 2592 + SIGNATURE;
const MESSAGE: usize = intent::WITHDRAW_LEN - SIGNATURE;
const PREFIX: usize = 4 * 64 + 2 + 1; // four hashes, generation and seat

fn check_schedule(item: &Intent) -> io::Result<()> {
    if item.seat >= 4
        || !(1..=255).contains(&item.generation)
        || [item.parent_assignment, item.parent_authority, item.assignment, item.terms].contains(&Hash64::default())
        || item.parent_assignment == item.assignment
        || item.proposal.len() != default_schedule::PROPOSAL_BYTES
    {
        return Err(invalid("invalid KEY06 transfer intent"));
    }
    let proposal: DefaultScheduleProposal = borsh::from_slice(&item.proposal)?;
    if proposal.source_parent == Hash64::default()
        || !matches!(proposal.rules_version, default_schedule::RULES_VERSION | SCHEDULE_RULES_VERSION)
    {
        return Err(invalid("missing KEY06 source or unknown schedule version"));
    }
    let opening = &proposal.opening;
    if opening.blue_stride == 0
        || opening.daa_stride == 0
        || opening.rounds.iter().any(|round| {
            round.release_from_daa >= round.deadline_exclusive_daa || round.vss_and_freeze_blue.windows(2).any(|w| w[0] >= w[1])
        })
    {
        return Err(invalid("invalid KEY06 round order or stride"));
    }
    Ok(())
}

pub(super) fn schedule(authority: Hash64, bytes: &[u8]) -> io::Result<Intent> {
    // Reject oversized Vec counts even when the physical file is small.
    if bytes.len() != PREFIX + 4 + default_schedule::PROPOSAL_BYTES
        || bytes[PREFIX..PREFIX + 4] != (default_schedule::PROPOSAL_BYTES as u32).to_le_bytes()
    {
        return Err(invalid("wrong KEY06 schedule locator length"));
    }
    let item: Intent = borsh::from_slice(bytes)?;
    if item.parent_authority != authority || borsh::to_vec(&item)? != bytes {
        return Err(invalid("different KEY06 schedule locator"));
    }
    check_schedule(&item)?;
    Ok(item)
}

fn scope(grant: &Mandate, terms: &DutyKeyPolicyTermsV1, keys: &[[u8; 2592]; 2]) -> io::Result<Hash64> {
    grant.scope(terms)?;
    if terms.version != 6
        || terms.owner != mldsa87_key_id(&keys[0])
        || terms.worker != mldsa87_key_id(&keys[1])
        || keys.iter().any(|k| terms.channels.contains(&common_keys::channel_commitment(k)))
    {
        return Err(invalid("transfer differs from pinned KEY06 identities"));
    }
    Ok(palw_network_domain_v2_for(genesis_contract_network(terms.genesis).to_string().as_bytes(), Some(terms.genesis)))
}

fn owner(key: &[u8; 2592], message: &[u8], domain: &[u8], signature: &[u8]) -> io::Result<()> {
    let signature = MLDSA87Signature::new(signature.try_into().map_err(invalid)?);
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&MLDSA87VerificationKey::new(*key), message, domain, &signature)
        .map_err(|_| invalid("invalid transfer owner signature"))
}

pub(super) fn binding(
    item: &Intent,
    request: &[u8],
    reply: Option<&[u8]>,
    grant: &Mandate,
    terms: &DutyKeyPolicyTermsV1,
    keys: &[[u8; 2592]; 2],
) -> io::Result<()> {
    let network = scope(grant, terms, keys)?;
    check_schedule(item)?;
    if !(grant.first_successor..=grant.last_successor).contains(&item.generation)
        || (item.generation == 1
            && (item.parent_assignment, item.parent_authority) != (terms.initial_assignment, terms.initial_authority))
    {
        return Err(invalid("wrong KEY06 transfer generation"));
    }
    let parsed = item.public_request(request)?;
    let binding = CommonDutyKeyBinding::verify_possessions_for(parsed.body, parsed.possession, parsed.channels, parsed.consent)
        .map_err(invalid)?;
    if binding.network != network
        || binding.assignment != item.assignment
        || binding.seat != item.seat
        || binding.operator != grant.operator
        || binding.bond != grant.bond
        || binding.signing_key != keys[1]
        || binding.channels != terms.channels
    {
        return Err(invalid("KEY06 request changes the selected seat, bond or operational keys"));
    }
    if let Some(packet) = reply {
        if packet.len() != common_keys::SCHEDULE_PAYLOAD_LEN || !parsed.matches(packet) {
            return Err(invalid("KEY06 owner reply differs from request"));
        }
        let offset = request.len() - parsed.channels.len();
        owner(&keys[0], &parsed.consent.message(parsed.body), parsed.consent.owner_domain(), &packet[offset..offset + SIGNATURE])?;
    }
    Ok(())
}

fn check_statement(
    s: &Statement,
    network: Hash64,
    grant: &Mandate,
    terms: &DutyKeyPolicyTermsV1,
    worker: &[u8; 2592],
) -> io::Result<()> {
    let [exec, panel, role] = terms.channels;
    if s.network != network
        || s.round == Hash64::default()
        || s.participant.operator != grant.operator
        || s.participant.bond != grant.bond
        || s.keys != [common_keys::channel_commitment(worker), exec, panel, role]
        || s.terms.next_schedule != grant.rules
        || s.terms.exposure_sompi > terms.maximum_role_exposure_sompi
        || s.terms.service_until_exclusive > terms.maximum_service_until_daa
        || s.terms.evidence_until_exclusive > terms.maximum_evidence_until_daa
    {
        return Err(invalid("transfer changes enrollment participants, schedule or limits"));
    }
    Ok(())
}

// If the owner also operates the bond, the worker sends only four rows.
// The owner has the selected statement and verifies these signatures before
// signing. This first transfer can only check row shape and pinned keys.
fn detached_rows(proof: &[u8], terms: &DutyKeyPolicyTermsV1, worker: &[u8; 2592]) -> io::Result<()> {
    if proof.len() != 4 * ROW || !proof.starts_with(worker) {
        return Err(invalid("wrong detached enrollment row set"));
    }
    for (row, commitment) in proof[ROW..].chunks_exact(ROW).zip(terms.channels) {
        let (key, _) = row.split_first_chunk::<2592>().ok_or_else(|| invalid("short enrollment row"))?;
        if common_keys::channel_commitment(key) != commitment {
            return Err(invalid("wrong detached enrollment channel"));
        }
    }
    Ok(())
}

pub(super) fn enrollment(
    proof: &[u8],
    reply: Option<&[u8]>,
    grant: &Mandate,
    terms: &DutyKeyPolicyTermsV1,
    keys: &[[u8; 2592]; 2],
) -> io::Result<()> {
    let network = scope(grant, terms, keys)?;
    let detached = grant.operator == palw_operator_id_v2(&keys[0]);
    if detached {
        detached_rows(proof, terms, &keys[1])?;
    } else if reply.is_none() {
        return check_statement(&Statement::request(proof)?, network, grant, terms, &keys[1]);
    }
    let Some(packet) = reply else { return Ok(()) };
    if packet.len() != intent::JOIN_LEN || !packet.starts_with(intent::JOIN) {
        return Err(invalid("wrong enrollment reply frame"));
    }
    let (message, rest) = packet.split_at(MESSAGE);
    let (authorization, rows) = rest.split_at(SIGNATURE);
    let request = [message, rows].concat();
    if (detached && (!rows.starts_with(&keys[0]) || &rows[ROW..] != proof)) || (!detached && request != proof) {
        return Err(invalid("enrollment response changed the original proof"));
    }
    let statement = Statement::request(&request)?;
    check_statement(&statement, network, grant, terms, &keys[1])?;
    owner(&keys[0], message, intent::OWNER, authorization)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_state_v2::PalwBondKeyV2,
        palw_tb1::common_role::{CommonRoleSeat, CommonRoleTerms},
        tx::TransactionOutpoint,
    };
    use libcrux_ml_dsa::ml_dsa_87;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn item() -> Intent {
        use kaspa_consensus_core::palw_tb1::{common_role::handover::ScheduleOpening, rebootstrap::RecoveryRound};
        let opening = ScheduleOpening {
            rounds: std::array::from_fn(|i| RecoveryRound {
                vss_and_freeze_blue: [1, 2, 3, 4, 5, 6].map(|v| v + i as u64 * 10),
                release_from_daa: 10 + i as u64 * 10,
                deadline_exclusive_daa: 20 + i as u64 * 10,
                freeze_policy: h(9),
            }),
            blue_stride: 60,
            daa_stride: 60,
        };
        let proposal =
            borsh::to_vec(&DefaultScheduleProposal { source_parent: h(15), rules_version: SCHEDULE_RULES_VERSION, opening }).unwrap();
        Intent { parent_assignment: h(2), parent_authority: h(3), generation: 1, assignment: h(4), seat: 2, terms: h(5), proposal }
    }

    #[test]
    fn exact_locator_binds_authority_length_and_seat() {
        let i = item();
        let mut data = borsh::to_vec(&i).unwrap();
        assert_eq!(schedule(h(3), &data).unwrap(), i);
        assert!(schedule(h(7), &data).is_err());
        assert!(schedule(h(3), &data[..data.len() - 1]).is_err());
        data[PREFIX..PREFIX + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(schedule(h(3), &data).is_err());
        let outside = Intent { seat: 4, ..i };
        assert!(schedule(h(3), &borsh::to_vec(&outside).unwrap()).is_err());
    }

    fn public(n: u8) -> [u8; 2592] {
        *ml_dsa_87::generate_key_pair([n; 32]).verification_key.as_ref()
    }

    fn signature(n: u8, msg: &[u8], domain: &[u8]) -> Vec<u8> {
        let pair = ml_dsa_87::generate_key_pair([n; 32]);
        ml_dsa_87::sign(&pair.signing_key, msg, domain, [0; 32]).unwrap().as_slice().to_vec()
    }

    fn policy(operator: u8) -> (Mandate, DutyKeyPolicyTermsV1, [[u8; 2592]; 2]) {
        let keys = [public(1), public(2)];
        let width = common_keys::SCHEDULE_PAYLOAD_LEN as u64;
        let terms = DutyKeyPolicyTermsV1 {
            version: 6,
            genesis: h(1),
            consensus_params: kaspa_hashes::Hash::from_u64_word(1),
            consensus_schedule: kaspa_hashes::Hash::from_u64_word(2),
            profile: h(6),
            initial_assignment: h(2),
            initial_authority: h(3),
            owner: mldsa87_key_id(&keys[0]),
            worker: mldsa87_key_id(&keys[1]),
            channels: [3, 4, 5].map(|n| common_keys::channel_commitment(&public(n))),
            maximum_successor_generations: 1,
            not_before_daa: 1,
            expires_daa: 40,
            drain_until_daa: 80,
            maximum_bindings: 1,
            maximum_signed_bytes: width,
            maximum_retained_bytes: 2 * width,
            maximum_role_exposure_sompi: 10,
            maximum_service_until_daa: 100,
            maximum_evidence_until_daa: 200,
        };
        let grant = Mandate {
            duty_policy: terms.id().unwrap(),
            fee_policy: h(11),
            rules: h(12),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(13), 0)),
            owner: terms.owner,
            operator: palw_operator_id_v2(&public(operator)),
            worker: terms.worker,
            payer: h(14),
            first_successor: 1,
            last_successor: 1,
            key_inputs: vec![TransactionOutpoint::new(h(15), 0)],
            maximum_fee_per_join_sompi: 1,
            expires_daa: 39,
            relay_key_fee_cap_sompi: None,
            relay_continuation: None,
            recover_pooled_key: false,
        };
        (grant, terms, keys)
    }

    #[test]
    fn exact_key06_request_and_owner_reply_are_pinned_to_the_approved_bond() {
        let (grant, terms, keys) = policy(6);
        let i = item();
        let body: [u8; common_keys::BODY_LEN] = borsh::to_vec(&CommonDutyKeyBinding {
            network: scope(&grant, &terms, &keys).unwrap(),
            assignment: i.assignment,
            seat: i.seat,
            operator: grant.operator,
            bond: grant.bond,
            signing_key: keys[1],
            channels: terms.channels,
        })
        .unwrap()
        .try_into()
        .unwrap();
        let consent = common_keys::BindingConsent::Schedule(i.terms);
        let message = consent.message(&body);
        let mut request = [b"TB1KPF06".as_slice(), &body, &i.proposal].concat();
        request.extend(signature(2, &message, consent.worker_domain()));
        let offset = request.len();
        let mut packet = [consent.tag().as_slice(), &request[8..]].concat();
        packet.extend(signature(1, &message, consent.owner_domain()));
        for (n, domain) in [3, 4, 5].into_iter().zip(common_keys::CHANNEL_DOMAINS) {
            request.extend(public(n));
            request.extend(signature(n, &body, domain));
        }
        packet.extend_from_slice(&request[offset..]);
        binding(&i, &request, None, &grant, &terms, &keys).unwrap();
        binding(&i, &request, Some(&packet), &grant, &terms, &keys).unwrap();
        packet[offset] ^= 1;
        assert!(binding(&i, &request, Some(&packet), &grant, &terms, &keys).is_err());
        let changed = Mandate { bond: PalwBondKeyV2(TransactionOutpoint::new(h(17), 0)), ..grant };
        assert!(binding(&i, &request, None, &changed, &terms, &keys).is_err());
    }

    #[test]
    fn detached_and_full_enrollment_preserve_rows_and_require_owner_authorization_in_reply() {
        for operator in [1, 6] {
            let (grant, terms, keys) = policy(operator);
            let statement = Statement {
                network: scope(&grant, &terms, &keys).unwrap(),
                round: h(91),
                terms: CommonRoleTerms {
                    next_suite: h(92),
                    next_schedule: grant.rules,
                    service_from_daa: 20,
                    service_until_exclusive: 60,
                    evidence_until_exclusive: 120,
                    exposure_sompi: 5,
                    max_candidates: 8,
                },
                participant: CommonRoleSeat { operator: grant.operator, bond: grant.bond },
                keys: [2, 3, 4, 5].map(|n| common_keys::channel_commitment(&public(n))),
            };
            let msg = statement.message(false);
            let mut request = msg.clone();
            request.extend(public(operator));
            request.extend(signature(operator, &msg, intent::OPERATOR));
            for (n, domain) in [2, 3, 4, 5].into_iter().zip(intent::PURPOSES) {
                request.extend(public(n));
                request.extend(signature(n, &msg, domain));
            }
            let mut packet = msg.clone();
            packet.extend(signature(1, &msg, intent::OWNER));
            packet.extend_from_slice(&request[MESSAGE..]);
            let proof = if operator == 1 { &request[MESSAGE + ROW..] } else { &request[..] };
            enrollment(proof, None, &grant, &terms, &keys).unwrap();
            enrollment(proof, Some(&packet), &grant, &terms, &keys).unwrap();
            assert!(enrollment(&proof[1..], None, &grant, &terms, &keys).is_err());
            packet[MESSAGE] ^= 1;
            assert!(enrollment(proof, Some(&packet), &grant, &terms, &keys).is_err());
            packet[MESSAGE] ^= 1;
            packet[intent::JOIN_LEN - 1] ^= 1;
            assert!(enrollment(proof, Some(&packet), &grant, &terms, &keys).is_err());
        }
    }
}
