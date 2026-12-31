//! Explicit first-roster plan for the isolated MOE2 ruleset.
use super::{
    Tb1Field,
    freeze::{Tb1MiningPurpose, Tb1MiningRound},
    qualification::{PreparedExecPanelCandidate, QualifiedExecPanel, Tb1PublishedReadyWindow, Tb1Qualification, Tb1Roster},
    vss_public::{VssPublicWindow, resolve_vss_end},
};
use crate::{Hash64, api::ConsensusApi, block::Block, header::Header, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::io;

pub(super) const CARRIER: &[u8; 8] = b"TB1PRE01";
const MAX_SPAN: u64 = 32;
const MAX_READY: usize = 32;

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Tb1BootstrapPlan {
    pub isolation: Hash64,
    pub holder_keys: [[u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN]; 4],
    pub exchange_blue: u64,
    pub complaint_blue: u64,
    pub reveal_blue: u64,
    pub consistent_blue: u64,
    pub ready_blue: u64,
    /// EXEC then PANEL. Each row is close blue score, release start DAA,
    /// and exclusive release deadline DAA.
    pub rounds: [[u64; 3]; 2],
}

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Holder-side pins. An isolated chain may inherit public activation parameters in its
/// test configuration, but custody must always use the plan committed by its own genesis.
pub fn holder_plan_at(params: &crate::config::params::Params, daa: u64) -> Option<Hash64> {
    if uses_activated_holder_terms(params) { params.palw_tb1_bootstrap_plan_at(daa) } else { params.private_tb1_bootstrap_plan() }
}

pub fn holder_panel_policy_at(params: &crate::config::params::Params, daa: u64) -> Option<Hash64> {
    if uses_activated_holder_terms(params) { params.palw_tb1_panel_policy_at(daa) } else { params.private_tb1_panel_policy() }
}

pub fn holder_public_material_at(params: &crate::config::params::Params, daa: u64) -> bool {
    if uses_activated_holder_terms(params) {
        params.palw_qf1_public_material_active_at(daa)
    } else {
        params.private_qf1_public_material()
    }
}

/// A new shared End request must also be admissible to the block validator
/// at this DAA. Isolated custody keeps its own genesis material settings.
pub fn holder_public_end_request_at(params: &crate::config::params::Params, daa: u64) -> bool {
    holder_public_material_at(params, daa) && params.palw_final_material_validation_at(daa)
}

fn uses_activated_holder_terms(params: &crate::config::params::Params) -> bool {
    use crate::network::{NetworkId, NetworkType};
    params.is_paid_devnet()
        || params.net.network_type() == NetworkType::Mainnet
        || (params.net == NetworkId::with_suffix(NetworkType::Testnet, 12)
            && params.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash)
}

impl Tb1BootstrapPlan {
    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/private/TB1/isolated-bootstrap/v1")
                .chain_update(borsh::to_vec(self).expect("fixed TB1 plan"))
                .finalize()
                .into(),
        )
    }

    pub fn coordinates() -> [Tb1Field; 4] {
        std::array::from_fn(|slot| {
            let mut bytes = [0; 66];
            bytes[65] = slot as u8 + 1;
            Tb1Field::from_bytes(&bytes).unwrap()
        })
    }

    pub fn rounds(&self, chain: [u8; 64]) -> io::Result<[Tb1MiningRound; 2]> {
        let [exec, panel] = self.rounds;
        let order = [self.exchange_blue, self.complaint_blue, self.reveal_blue, self.consistent_blue, self.ready_blue];
        let preparation = self.ready_blue.checked_add(1).ok_or_else(|| invalid("overflow in TB1 preparation position"))?;
        if self.isolation == Hash64::default()
            || !order.windows(2).all(|pair| pair[0] < pair[1])
            || self.ready_blue - self.exchange_blue > MAX_SPAN
            || !(preparation < exec[0] && exec[0] < panel[0])
            || exec[1] >= panel[1]
            || exec[1] >= exec[2]
            || panel[1] >= panel[2]
        {
            return Err(invalid("invalid isolated TB1 round schedule"));
        }
        let keys = self.holder_keys.map(MLDSA87VerificationKey::new);
        let coords = Self::coordinates();
        let roster = Tb1Roster { coordinates: &coords, holder_keys: &keys, f: 1 };
        let roster_root = roster.root().map_err(|_| invalid("invalid isolated TB1 roster"))?;
        let schedule_id = self.id().as_bytes();
        Ok(std::array::from_fn(|slot| {
            let [close_blue_score, release_from_daa, deadline_exclusive_daa] = self.rounds[slot];
            Tb1MiningRound {
                chain_id: chain,
                roster_root,
                role_epoch: 0,
                logical_round: slot as u64,
                purpose: [Tb1MiningPurpose::Exec, Tb1MiningPurpose::Panel][slot],
                schedule_id,
                close_blue_score,
                release_from_daa,
                deadline_exclusive_daa,
            }
        }))
    }

    pub fn carrier(&self, dealers: [u8; 2]) -> Vec<u8> {
        [CARRIER.as_slice(), &dealers, &borsh::to_vec(self).expect("fixed TB1 bootstrap encoding")].concat()
    }
}

pub fn verify_bootstrap_preparation(
    native: &dyn ConsensusApi,
    plan_id: Hash64,
    chain: [u8; 64],
    parent: Hash64,
    candidate: &Block,
) -> io::Result<Option<PreparedExecPanelCandidate>> {
    with_published_qualifications(native, plan_id, chain, parent, &candidate.header, &candidate.transactions, |exec, eq, panel, pq| {
        PreparedExecPanelCandidate::verify(chain, parent, candidate, exec, eq, panel, pq)
    })
}

/// Derive the miner's preparation commitment from the same pinned transcript
/// and selected Ready bodies used when the resulting block is accepted.
pub fn bootstrap_template_commitment(
    native: &dyn ConsensusApi,
    plan_id: Hash64,
    chain: [u8; 64],
    parent: Hash64,
    header: &Header,
    transactions: &[Transaction],
) -> io::Result<Option<[u8; 64]>> {
    with_published_qualifications(native, plan_id, chain, parent, header, transactions, |exec, eq, panel, pq| {
        QualifiedExecPanel::new(exec, eq, panel, pq).map(|rounds| rounds.commitment())
    })
}

fn with_published_qualifications<T>(
    native: &dyn ConsensusApi,
    plan_id: Hash64,
    chain: [u8; 64],
    parent: Hash64,
    header: &Header,
    transactions: &[Transaction],
    finish: impl FnOnce(Tb1MiningRound, &Tb1Qualification<'_>, Tb1MiningRound, &Tb1Qualification<'_>) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let mut carriers = transactions.iter().filter_map(|tx| {
        (tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).then_some(())?;
        tx.payload.strip_prefix(CARRIER)
    });
    let Some(bytes) = carriers.next() else { return Ok(None) };
    let (dealer_bits, plan_bytes) = bytes.split_first_chunk::<2>().ok_or_else(|| invalid("short TB1 bootstrap carrier"))?;
    if carriers.next().is_some() || dealer_bits.iter().any(|bits| bits & !15 != 0) {
        return Err(invalid("invalid TB1 bootstrap carrier"));
    }
    let plan: Tb1BootstrapPlan = borsh::from_slice(plan_bytes).map_err(|_| invalid("invalid TB1 bootstrap plan encoding"))?;
    if plan.id() != plan_id {
        return Err(invalid("TB1 bootstrap plan differs from genesis"));
    }
    let [exec, panel] = plan.rounds(chain)?;
    if header.blue_score != plan.ready_blue + 1
        || header.daa_score >= exec.release_from_daa
        || !header.direct_parents().contains(&parent)
    {
        return Err(invalid("candidate is outside the fixed TB1 preparation position"));
    }
    with_plan_qualifications(native, &plan, parent, *dealer_bits, [exec, panel], finish).map(Some)
}

/// Check the proposed dealer sets at the pinned Ready cut before an operator
/// spends a fee on a preparation transaction.
pub fn qualified_preparation_marker(
    native: &dyn ConsensusApi,
    plan: &Tb1BootstrapPlan,
    chain: [u8; 64],
    parent: Hash64,
    dealer_bits: [u8; 2],
) -> io::Result<[u8; 64]> {
    if dealer_bits.iter().any(|bits| bits & !15 != 0) {
        return Err(invalid("invalid TB1 preparation dealer set"));
    }
    with_plan_qualifications(native, plan, parent, dealer_bits, plan.rounds(chain)?, |exec, eq, panel, pq| {
        QualifiedExecPanel::new(exec, eq, panel, pq).map(|rounds| rounds.commitment())
    })
}

fn with_plan_qualifications<T>(
    native: &dyn ConsensusApi,
    plan: &Tb1BootstrapPlan,
    parent: Hash64,
    dealer_bits: [u8; 2],
    [exec, panel]: [Tb1MiningRound; 2],
    finish: impl FnOnce(Tb1MiningRound, &Tb1Qualification<'_>, Tb1MiningRound, &Tb1Qualification<'_>) -> io::Result<T>,
) -> io::Result<T> {
    let plan_id = plan.id();
    let mut header = native.get_header(parent).map_err(io::Error::other)?;
    if header.blue_score != plan.ready_blue {
        return Err(invalid("TB1 selected parent is outside the fixed Ready position"));
    }
    while header.blue_score > plan.exchange_blue {
        let predecessor = native.get_ghostdag_data(header.hash).map_err(io::Error::other)?.selected_parent;
        let prior = native.get_header(predecessor).map_err(io::Error::other)?;
        if prior.blue_score >= header.blue_score {
            return Err(invalid("nondecreasing TB1 preparation history"));
        }
        header = prior;
    }
    if header.blue_score != plan.exchange_blue {
        return Err(invalid("TB1 exchange cut absent from the selected branch"));
    }
    let window = VssPublicWindow {
        exchange_end: header.hash,
        complaints_end: plan.complaint_blue,
        reveals_end: plan.reveal_blue,
        consistent_end: plan.consistent_blue,
    };
    let keys = plan.holder_keys.map(MLDSA87VerificationKey::new);
    let coords = Tb1BootstrapPlan::coordinates();
    let roster = Tb1Roster { coordinates: &coords, holder_keys: &keys, f: 1 };
    let dealers = dealer_bits.map(|bits| (0..4).filter(|slot| bits & (1 << slot) != 0).collect::<Vec<_>>());
    let ends = |round| {
        let mut ends = [None; 4];
        for (dealer, end) in ends.iter_mut().enumerate() {
            *end = resolve_vss_end(native, parent, roster, round, dealer, window, MAX_SPAN)?;
        }
        Ok::<_, io::Error>(ends)
    };
    let exec_id = exec.id();
    let panel_id = panel.id();
    let exec_ends = ends(&exec_id)?;
    let panel_ends = ends(&panel_id)?;
    let ready_window = |dealer_ends| Tb1PublishedReadyWindow {
        after_blue_score: plan.consistent_blue,
        deadline_blue_score: plan.ready_blue,
        dealer_ends,
    };
    let exec_q = Tb1Qualification::resolve_published(
        native,
        parent,
        roster,
        &exec_id,
        plan_id.as_bytes(),
        &dealers[0],
        ready_window(&exec_ends),
        MAX_READY,
        MAX_SPAN,
    )?;
    let panel_q = Tb1Qualification::resolve_published(
        native,
        parent,
        roster,
        &panel_id,
        plan_id.as_bytes(),
        &dealers[1],
        ready_window(&panel_ends),
        MAX_READY,
        MAX_SPAN,
    )?;
    finish(exec, &exec_q, panel, &panel_q)
}
