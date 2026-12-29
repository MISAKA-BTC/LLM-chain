//! Independent local fault verification. This is not a payment carrier and
//! cannot construct a selected FaultReceipt, approval or recovery authority.
use super::*;
use crate::{
    block::Block,
    palw_gc2::{attestation::GateCAssignment, certificate::CertificateEnvelope, profile::Gc2Profile},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::qf1_terminal_carrier::Qf1TerminalRuling,
};

/// Observation only after an original local contradiction has been replayed.
/// None of these states proves that the underlying cause was corrected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recheck {
    /// Local, fixed-size receipt for comparing the anchor and the later
    /// export. This is never serialized into a notice or consensus row.
    Credited(crate::palw_state_v2::gc2_certification::SelectedCertificationReceipt),
    Admissible,
    OutsideReplayWindow,
}

pub const PREFIX: &[u8; 8] = b"G2FAULT3";
pub type Location = (Hash64, u32, u32);
// certificate; registration, qualification, key generation, draw, cutoff;
// rules, manifest; input, four roots, coordinate; contradiction, openings;
// checkpoint inclusion, ordered credit history or current admission opening.
pub const FIELDS: usize = 14;
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Bounds {
    pub fields: [u32; FIELDS],
}
impl Bounds {
    pub fn maximum(self, profile_limit: u32) -> io::Result<u32> {
        if self.fields.contains(&0) {
            return Err(invalid());
        }
        let fixed = 8 + 9 * 64 + 1 + 1 + 72 + 4 * FIELDS;
        let total = self.fields.into_iter().try_fold(fixed as u32, |n, size| n.checked_add(size)).ok_or_else(invalid)?;
        if total > profile_limit {
            return Err(invalid());
        }
        Ok(total)
    }
}
#[derive(Clone, Copy)]
pub struct Notice<'a> {
    source: &'a [u8],
    ids: [Hash64; 9],
    basis: u8,
    location: Option<Location>,
    fields: [&'a [u8]; FIELDS],
}
impl<'a> Notice<'a> {
    pub fn read(bytes: &'a [u8], rules: Activation, bounds: Bounds) -> io::Result<Self> {
        if bytes.len() > bounds.maximum(rules.max_notice_bytes)? as usize {
            return Err(invalid());
        }
        let mut input = bytes.strip_prefix(PREFIX).ok_or_else(invalid)?;
        let ids = <[Hash64; 9]>::deserialize(&mut input)?;
        let basis = u8::deserialize(&mut input)?;
        let location = Option::<Location>::deserialize(&mut input)?;
        if !nonzero(&ids)
            || ids[..3] != [rules.network, rules.genesis, rules.profile]
            || ids[4] != rules.checkpoint
            || basis > 2
            || (basis == 2) != location.is_none()
            || location.is_some_and(|p| p.0 == Hash64::default())
        {
            return Err(invalid());
        }
        let mut fields = [&[][..]; FIELDS];
        // The peer frame filter runs before the native verification permit.
        // Keep all fourteen borrowed slices on the stack.
        for (i, limit) in bounds.fields.into_iter().enumerate() {
            let len = u32::deserialize(&mut input)?;
            if len == 0 || len > limit {
                return Err(invalid());
            }
            let (part, next) = input.split_at_checked(len as usize).ok_or_else(invalid)?;
            if fields[..i].contains(&part) {
                return Err(invalid());
            }
            fields[i] = part;
            input = next;
        }
        if !input.is_empty() {
            return Err(invalid());
        }
        Ok(Self { source: bytes, ids, basis, location, fields })
    }
    pub fn certificate_bytes(&self) -> &'a [u8] {
        self.fields[0]
    }
    pub fn evidence(&self) -> &'a [u8] {
        self.fields[13]
    }
    pub fn basis(&self) -> u8 {
        self.basis
    }
    pub fn location(&self) -> Option<Location> {
        self.location
    }
    pub fn claim(&self) -> Hash64 {
        self.ids[5]
    }
    pub fn original(&self) -> Hash64 {
        self.ids[6]
    }
    pub fn work(&self) -> Hash64 {
        self.ids[7]
    }
    pub fn certificate(&self) -> Hash64 {
        self.ids[8]
    }
}

// Only local readers reconstruct these bytes. No boolean from the peer
// substitutes for historical assignment, selected credit or admission.
pub enum Basis<'a> {
    Checkpoint { included: Location, proof: &'a [u8] },
    Credited { accepted: Location, history: &'a [u8] },
    Admissible { parent: Hash64, daa: u64, opening: &'a [u8] },
}
struct Replay<'a> {
    pub profile: Gc2Profile,
    pub activation: Activation,
    pub bounds: Bounds,
    pub state: &'a PalwChainStateV2,
    pub assignment: &'a GateCAssignment<'a>,
    pub original: &'a Block,
    pub close: &'a Block,
    pub basis: Basis<'a>,
    pub qualification: &'a [u8],
    pub key_generation: &'a [u8],
    pub selection: &'a [u8],
    pub deadlines: &'a [u8],
    pub execution_rules: &'a [u8],
    pub manifest: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct VerifiedNotice<'a> {
    notice: Notice<'a>,
    cause: Hash64,
    branch: Hash64,
}
impl<'a> VerifiedNotice<'a> {
    pub fn cause_id(&self) -> Hash64 {
        self.cause
    }
    pub fn genesis(&self) -> Hash64 {
        self.notice.ids[1]
    }
    pub fn network(&self) -> Hash64 {
        self.notice.ids[0]
    }
    pub fn profile(&self) -> Hash64 {
        self.notice.ids[2]
    }
    pub fn checkpoint(&self) -> Hash64 {
        self.notice.ids[4]
    }
    pub fn certificate(&self) -> Hash64 {
        self.notice.certificate()
    }
    pub fn work(&self) -> Hash64 {
        self.notice.work()
    }
    pub fn branch(&self) -> Hash64 {
        self.branch
    }
    pub fn position(&self) -> Option<Location> {
        self.notice.location
    }
    pub fn source(&self) -> &'a [u8] {
        self.notice.source
    }
}
fn verify<'a>(bytes: &'a [u8], r: Replay<'_>) -> io::Result<VerifiedNotice<'a>> {
    let n = Notice::read(bytes, r.activation, r.bounds)?;
    let at = r.state.last_point().ok_or_else(invalid)?;
    if r.profile.id() != n.ids[2]
        || r.profile.manifest().network != n.ids[0]
        || r.profile.manifest().genesis != n.ids[1]
        || at.daa_score < r.activation.from_daa
        || r.original.hash() != n.original()
        || n.fields[2..8] != [r.qualification, r.key_generation, r.selection, r.deadlines, r.execution_rules, r.manifest]
    {
        return Err(invalid());
    }
    let frame = CertificateEnvelope::read(r.profile, n.certificate_bytes()).map_err(|_| invalid())?;
    let original = r.state.gc2_selected_original_receipt(n.claim())?.ok_or_else(invalid)?;
    let selected = r.state.gc2_selected_certification_receipt(n.work())?;
    match r.basis {
        Basis::Admissible { parent, daa, opening } => {
            if parent != at.block || daa < at.daa_score || n.basis != 2 || opening != n.evidence() || selected.is_some() {
                return Err(invalid());
            }
            if !r.state.gc2_c1_carrier_needed_v2(parent, &frame)? {
                return Err(invalid());
            }
            frame.selected_publication_v1(r.profile, r.assignment, parent, daa).map_err(|_| invalid())?;
        }
        kind => {
            let (basis, location, proof) = match kind {
                Basis::Checkpoint { included, proof } => (0, included, proof),
                Basis::Credited { accepted, history } => (1, accepted, history),
                _ => return Err(invalid()),
            };
            let paid = selected.ok_or_else(invalid)?;
            if n.basis != basis
                || n.location != Some(location)
                || proof != n.evidence()
                || paid.certificate != n.certificate()
                || paid.original != n.claim()
                || paid.selection != frame.frozen_selection()
                || paid.weight_le == [0; 64]
            {
                return Err(invalid());
            }
        }
    }
    let verified = frame.authenticate_observed(r.profile, r.assignment).map_err(|_| invalid())?;
    let subject = verified.subject();
    let work = verified.work();
    if subject.work_key != n.work()
        || subject.original_id != n.claim()
        || original.original_block != n.original()
        || verified.certificate().certificate_id() != n.certificate()
        || work.original_contract != n.ids[3]
        || work.execution_anchor != r.close.hash()
        || original.subject != subject.subject_id().map_err(|_| invalid())?
        || original.execution_context != work.execution_context_id().map_err(|_| invalid())?
        || n.fields[9] != borsh::to_vec(&subject.roots)?.as_slice()
    {
        return Err(invalid());
    }
    let [target, local, openings] = [n.fields[10], n.fields[11], n.fields[12]];
    Qf1TerminalRuling::check_notice_v3(
        r.profile,
        r.state,
        n.claim(),
        r.original,
        r.close,
        n.fields[1],
        subject,
        n.fields[8],
        target,
        local,
        openings,
    )?;
    let contradiction = hash(PREFIX, &(local, [target, openings].concat()))?;
    let cause = hash(PREFIX, &(n.ids[0], n.ids[3], n.certificate(), contradiction))?;
    Ok(VerifiedNotice { notice: n, cause, branch: at.block })
}

/// Reconstruct the paid appointment in the same selected view used for C1.
/// No caller-supplied registration, key or draw can enter this verifier.
pub fn verify_selected<'a>(
    params: &crate::config::params::Params,
    native: &dyn crate::api::ConsensusApi,
    state: &PalwChainStateV2,
    bytes: &'a [u8],
    basis: Basis<'_>,
) -> io::Result<VerifiedNotice<'a>> {
    let at = state.last_point().ok_or_else(invalid)?;
    let profile = params.isolated_gc2_profile_at(at.daa_score).ok_or_else(invalid)?;
    let release = registration::release(profile, at.daa_score)?.ok_or_else(invalid)?;
    let n = Notice::read(bytes, release.activation, release.bounds)?;
    let frame = CertificateEnvelope::read(profile, n.certificate_bytes()).map_err(|_| invalid())?;
    crate::palw_state_v2::gc2_dealer_publication::with_certificate_assignment(params, native, state, &frame, |freeze, assignment| {
        if freeze.history().original != n.original() || freeze.subject().work_key != n.work() {
            return Err(invalid());
        }
        let body = |h| {
            native.get_block(h).or_else(|_| native.palw_qf1_source_body(h)).map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))
        };
        let original = body(n.original())?;
        let close = body(freeze.work().execution_anchor)?;
        let panels = assignment.assigned_panels().collect::<Vec<_>>();
        let generations = panels.iter().map(|p| (p.panel_id, p.role_generation)).collect::<Vec<_>>();
        let draw = freeze.selection();
        let deadlines = (draw.replay_from_daa, draw.replay_until_daa_exclusive, draw.deadline_contract);
        verify(
            bytes,
            Replay {
                profile,
                activation: release.activation,
                bounds: release.bounds,
                state,
                assignment,
                original: &original,
                close: &close,
                basis,
                qualification: &borsh::to_vec(&panels)?,
                key_generation: &borsh::to_vec(&generations)?,
                selection: &borsh::to_vec(draw)?,
                deadlines: &borsh::to_vec(&deadlines)?,
                execution_rules: &borsh::to_vec(freeze.work())?,
                manifest: &profile.manifest().to_bytes()?,
            },
        )
    })
}

pub struct Incoming {
    maximum: usize,
    slots: usize,
    remaining: usize,
    pending: BTreeMap<Hash64, (usize, Vec<u8>)>,
}
impl Incoming {
    pub fn new(maximum: u32, slots: u32, available: u64) -> io::Result<Self> {
        if maximum == 0 || slots == 0 || available < u64::from(maximum) {
            return Err(invalid());
        }
        Ok(Self {
            maximum: maximum as usize,
            slots: slots as usize,
            remaining: available.try_into().map_err(|_| invalid())?,
            pending: BTreeMap::new(),
        })
    }
    pub fn discard(&mut self, peer: Hash64) {
        if let Some((len, _)) = self.pending.remove(&peer) {
            self.remaining += len;
        }
    }
    pub fn append(&mut self, peer: Hash64, total: u32, offset: u32, part: &[u8]) -> io::Result<Option<Vec<u8>>> {
        let n = total as usize;
        if part.is_empty() || n > self.maximum || (offset as usize).checked_add(part.len()).is_none_or(|e| e > n) {
            return Err(invalid());
        }
        if offset == 0 {
            if self.pending.contains_key(&peer) || self.pending.len() >= self.slots || n > self.remaining {
                return Err(invalid());
            }
            let mut raw = Vec::new();
            raw.try_reserve_exact(n).map_err(|_| io::ErrorKind::OutOfMemory)?;
            self.remaining -= n;
            self.pending.insert(peer, (n, raw));
        }
        let (expected, raw) = self.pending.get_mut(&peer).ok_or_else(invalid)?;
        if *expected != n || raw.len() != offset as usize {
            return Err(invalid());
        }
        raw.extend_from_slice(part);
        if raw.len() != n {
            return Ok(None);
        }
        let (_, body) = self.pending.remove(&peer).ok_or_else(invalid)?;
        self.remaining += n;
        Ok(Some(body))
    }
}
