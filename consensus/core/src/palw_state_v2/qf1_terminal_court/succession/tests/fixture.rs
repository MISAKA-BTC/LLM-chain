//! Snapshot fixture starts after admission. Encode the persisted receipt layout
//! independently, pass through the real Roster decoder and bind both cuts.
//! Publication then uses the ordinary signed release and election path.
use super::*;
use crate::{
    config::params::DEVNET_PARAMS,
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::{
        Tb1Field,
        bootstrap::Tb1BootstrapPlan,
        common_role::{
            handover::restart::succession::{
                Calendar,
                election::{Lane as ElectionLane, Publication},
            },
            intent::succession::{Application, Fee, Mandate, Scope},
            promotion::Window,
        },
        publication::PublicationLimits,
        qualification::{Tb1DealerEnd, Tb1PreparationCut, Tb1Qualification, Tb1Ready, Tb1Roster, Tb1VssEnd},
        releases::{Tb1HolderRelease, Tb1ReleaseContext, Tb1ReleaseCut, Tb1SignedRelease},
        signatures,
    },
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::collections::BTreeMap;

pub(super) fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
pub(super) fn at(n: u64) -> Position {
    Position { daa: n, blue: n * 2, edge: n }
}
fn w(a: u64, b: u64) -> Window {
    Window { open: at(a), close: at(b) }
}
pub(super) fn cut(n: u64) -> Cut {
    Cut { at: at(n), block: id(10_000 + n) }
}
pub(super) fn edge(n: u64) -> Edge {
    let stable = cut(n - 1);
    Edge { parent: stable.block, child: cut(n), stable }
}

type Receipt = (Application, Position, u64, Hash64, Hash64, Option<(Position, Hash64)>);

fn populate(c: &mut Contract, stable: Cut) -> Population {
    let root = id(9000);
    let scopes = [Purpose::Ordinary, Purpose::Independent].map(|purpose| {
        let recovery = purpose == Purpose::Independent;
        Some(Scope {
            network: c.transition.network,
            genesis: c.transition.genesis,
            rules: c.rules,
            predecessor: c.transition.predecessor,
            generation: c.transition.generation,
            authority: c.authority,
            round: purpose.round(c.transition, c.rules, c.authority),
            recovery,
            policy: c.policy_id(),
            terms: CommonRoleTerms {
                next_suite: id(17),
                next_schedule: id(18),
                service_from_daa: if recovery { 90 } else { 40 },
                service_until_exclusive: if recovery { 150 } else { 180 },
                evidence_until_exclusive: 200,
                exposure_sompi: 100,
                max_candidates: c.max_candidates,
            },
            window: w(2, 20),
        })
    });
    let rows: [Vec<Receipt>; 2] = std::array::from_fn(|lane| {
        let scope = scopes[lane].as_ref().unwrap();
        let mut rows: Vec<Receipt> = (0..8)
            .map(|i| {
                let n = lane as u64 * 8 + i;
                let app = Application {
                    scope: scope.id(),
                    participant: CommonRoleSeat {
                        operator: id(100 + n),
                        bond: PalwBondKeyV2(TransactionOutpoint::new(id(200 + n), 0)),
                    },
                    keys: std::array::from_fn(|j| id(300 + 4 * n + j as u64)),
                    mandate: Mandate {
                        payer: id(400 + n),
                        join: Fee { input: TransactionOutpoint::new(id(500 + n), 0), cap: 10 },
                        registration: Fee { input: TransactionOutpoint::new(id(600 + n), 0), cap: 20 },
                        total_cap: 30,
                        until_exclusive_daa: scope.terms.service_from_daa,
                    },
                };
                (app, at(2 + n), 9, id(700 + n), id(800 + n), None)
            })
            .collect();
        rows.sort_by_key(|row| row.0.participant.operator);
        rows
    });
    let history = borsh::to_vec(&(&scopes, &rows)).unwrap();
    let roster: Roster = borsh::from_slice(&history).unwrap();
    assert_eq!(borsh::to_vec(&roster).unwrap(), history);
    let candidates = rows.each_ref().map(|rs| rs.iter().map(|row| row.0.participant).collect::<Vec<_>>());
    for (lane, target) in [&mut c.ordinary, &mut c.independent].into_iter().enumerate() {
        let keys = rows[lane].iter().map(|row| row.0.keys).collect::<Vec<_>>();
        let data = borsh::to_vec(&(&scopes, &rows, stable.block, root, stable.at, lane == 1, &candidates[lane], keys)).unwrap();
        target.candidates =
            Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/intent/frozen/v2").chain_update(data).finalize().into());
    }
    Population { roster, candidates, root, cut: stable }
}

fn holders() -> Vec<MLDSA87VerificationKey> {
    (1..=4u8)
        .map(|slot| {
            let pair = ml_dsa_87::generate_key_pair([slot; 32]);
            MLDSA87VerificationKey::new(pair.verification_key.as_slice().try_into().unwrap())
        })
        .collect()
}

fn qualify<'a>(roster: Tb1Roster<'a>, round: &'a Hash64, closed: u64, vss: Hash64) -> Tb1Qualification<'a> {
    let round_ref = round.as_byte_slice();
    let dealers = &[0, 1, 3];
    let mut ends = [None; 4];
    let mut rows = Vec::new();
    let mut signed = Vec::new();
    for &dealer_slot in dealers {
        let end = Tb1VssEnd { transcript_root: id(5000 + dealer_slot as u64).as_bytes(), end_anchor: vss.as_bytes() };
        ends[dealer_slot] = Some(Tb1DealerEnd { end, position: closed - 2 });
        for holder_slot in 0..3 {
            let row = Tb1Ready { round_ref, dealer_slot, holder_slot, signature: &[], position: closed - 1, end };
            let msg = signatures::ready_message(&row, 1024).unwrap();
            let pair = ml_dsa_87::generate_key_pair([holder_slot as u8 + 1; 32]);
            signed.push(ml_dsa_87::sign(&pair.signing_key, &msg, signatures::READY_CONTEXT, [0; 32]).unwrap());
            rows.push(row);
        }
    }
    for (row, signature) in rows.iter_mut().zip(&signed) {
        row.signature = signature.as_slice();
    }
    let cut = Tb1PreparationCut { round_ref, deadline_position: closed, observed_through: closed, dealer_ends: &ends, ready: &rows };
    Tb1Qualification::resolve(roster, round_ref, vss.as_bytes(), dealers, &cut, rows.len(), 1024).unwrap()
}

pub(super) fn origin() -> Origin {
    static PAIRED: std::sync::LazyLock<Origin> = std::sync::LazyLock::new(make_origin);
    (*PAIRED).clone()
}

fn make_origin() -> Origin {
    let coordinates = Tb1BootstrapPlan::coordinates();
    let holders = holders();
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &holders, f: 1 };
    let transition = Transition {
        network: Transition::network_id(DEVNET_PARAMS.net),
        genesis: DEVNET_PARAMS.genesis.hash,
        predecessor: id(3),
        generation: 4,
    };
    let rules = id(5);
    let budget = Budget { demand: Resources([100_000, 260_000, 128, 1_000_000, 1_000_000, 900_000]), opportunities: [1, 1, 1] };
    let mut contract = Contract {
        transition,
        rules,
        authority: id(6),
        reservations: budget.id(transition, rules),
        holder_root: Hash64::from_bytes(roster.root().unwrap()),
        closed: 21,
        max_candidates: 8,
        calendar: Calendar {
            incumbent_until: at(40),
            certification: w(28, 32),
            ordinary: w(40, 50),
            replay: w(52, 55),
            same_successor: w(60, 70),
            recovery_registration: w(70, 90),
            recovery_start: w(90, 100),
            recovery_term: w(90, 150),
        },
        ordinary: ElectionLane {
            candidates: Hash64::default(),
            vss: id(10),
            qualification: Hash64::default(),
            release_from: 23,
            release_until: 28,
            registrations: vec![w(32, 35), w(35, 39)],
        },
        independent: ElectionLane {
            candidates: Hash64::default(),
            vss: id(12),
            qualification: Hash64::default(),
            release_from: 23,
            release_until: 28,
            registrations: vec![w(70, 80), w(80, 90)],
        },
    };
    for (lane, purpose) in [(&mut contract.ordinary, Purpose::Ordinary), (&mut contract.independent, Purpose::Independent)] {
        let round = purpose.round(transition, rules, contract.authority);
        lane.qualification = Hash64::from_bytes(qualify(roster, &round, contract.closed, lane.vss).root());
    }
    let edge = edge(contract.closed);
    let population = populate(&mut contract, edge.stable);
    Origin { edge, contract, population, budget }
}

pub(super) fn publication(origin: &Origin, purpose: Purpose, certificate_at: u64) -> Event {
    let c = &origin.contract;
    let (lane, index) = match purpose {
        Purpose::Ordinary => (&c.ordinary, 0),
        Purpose::Independent => (&c.independent, 1),
        Purpose::Return => unreachable!(),
    };
    let pool = &origin.population;
    let frozen =
        pool.roster.reopen_frozen(index, &pool.candidates[index], pool.cut.block, pool.root, pool.cut.at, lane.candidates).unwrap();
    let round = purpose.round(c.transition, c.rules, c.authority);
    let freeze = c.freeze(purpose).unwrap();
    let context =
        Tb1ReleaseContext { round_ref: round.as_byte_slice(), freeze_id: freeze.as_bytes(), qual_root: lane.qualification.as_bytes() };
    let cut = Tb1ReleaseCut {
        context,
        closed_at: c.closed,
        stable_at: c.closed + 1,
        release_from: lane.release_from,
        deadline_exclusive: lane.release_until,
        certificate_at,
    };
    let coordinates = Tb1BootstrapPlan::coordinates();
    let holders = holders();
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &holders, f: 1 };
    let q = qualify(roster, &round, c.closed, lane.vss);
    assert_eq!(q.root(), context.qual_root);
    let shares: Vec<Vec<_>> = (0..4)
        .map(|i| {
            q.dealers()
                .iter()
                .map(|&dealer| {
                    let mut b = [0; 66];
                    b[65] = (dealer * 5 + i + 7 + index * 42) as u8;
                    (dealer, Tb1Field::from_bytes(&b).unwrap())
                })
                .collect()
        })
        .collect();
    let rows: Vec<_> =
        shares.iter().enumerate().map(|(holder_slot, shares)| Tb1HolderRelease { context, holder_slot, shares }).collect();
    let limits = PublicationLimits::for_native_batch(100_000, &q).unwrap();
    let signatures: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(slot, row)| {
            let msg = signatures::release_message(row, limits.message_bytes).unwrap();
            let pair = ml_dsa_87::generate_key_pair([slot as u8 + 1; 32]);
            ml_dsa_87::sign(&pair.signing_key, &msg, purpose.domain(), [0; 32]).unwrap()
        })
        .collect();
    let signed: BTreeMap<_, _> = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| (i, Tb1SignedRelease { row, accepted_position: lane.release_from, signature: signatures[i].as_slice() }))
        .collect();
    let proof = c
        .elect_stored(
            purpose,
            Publication { candidates: &frozen, batch: id(4_000 + index as u64), cut, qualification: &q, rows: &signed, limits },
        )
        .unwrap();
    Event { edge: edge(certificate_at), action: Action::Publish(Box::new(proof)) }
}

/// Rebind all downstream commitments as well, so malformed budgets are
/// rejected on their own merits rather than by a stale hash.
pub(super) fn rebind(o: &mut Origin) {
    o.contract.reservations = o.budget.id(o.contract.transition, o.contract.rules);
    o.population = populate(&mut o.contract, o.edge.stable);
}
