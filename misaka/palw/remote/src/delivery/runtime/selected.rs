//! The local transport budget follows the signed offer, never the current
//! tip or the most recent model using the same artifact. Only a native
//! selected producer can advance an offer to a usable delivery receipt.
use super::*;
use crate::tb1_exposure::resident_authority::ResidentJobTrialV1;
use crate::tb1_exposure::successor_dealer::common::retain_once;
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{Hash64, palw_fast_final600::offer::JobOfferV1, palw_fast_worker_v1::producer::ProducerWorkV1};
use kaspa_consensus_core::{config::params::Params, palw_gc2::CertificationSubject, palw_minimal_review_v1::MinimalAllocationV1};
use std::os::unix::fs::MetadataExt;

mod projection;

const PLAN: &str = "resident-job-delivery-v1.json";
const PIN: &str = "resident-delivery-owner-v1";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "delivery owner, offer or selected execution differs")
}
fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Original {
    owner: [u8; 32],
    offer: Hash64,
    genesis: Hash64,
    network: Hash64,
    class: Hash64,
    model: Hash64,
    template: Hash64,
    ordinal: u64,
    span: u32,
}
impl Original {
    fn new(run: &DeliveryRun, genesis: Hash64, offer: &JobOfferV1, template: Hash64, ordinal: u64, span: u32) -> io::Result<Self> {
        Ok(Self {
            owner: run.owner()?,
            offer: offer.id(),
            genesis,
            network: offer.network,
            class: offer.job.class_id,
            model: offer.job.model_root,
            template,
            ordinal,
            span,
        })
    }
    // Known from the finite Job template before the snapshot, parent and
    // quote can be frozen. This identifies a budget row, not a payer grant.
    fn job(&self) -> String {
        format!("{}/{}", self.template, self.ordinal)
    }
    fn bytes(&self) -> io::Result<Vec<u8>> {
        let mut data = borsh::to_vec(self)?;
        data.extend_from_slice(&digest(&data));
        Ok(data)
    }
    fn name(&self) -> String {
        format!("resident-delivery-offer-{}", self.offer)
    }
}

#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Selected {
    original: Original,
    execution: [u8; 32],
    child: Hash64,
}
impl Selected {
    fn execution(
        accepted: Hash64,
        reservation: Hash64,
        context: &kaspa_consensus_core::palw_gc2::WorkContext,
        key: Hash64,
    ) -> io::Result<[u8; 32]> {
        Ok(digest(&borsh::to_vec(&(accepted, reservation, context, key))?))
    }
    fn name(offer: Hash64) -> String {
        format!("selected-{offer}")
    }
    fn bytes(&self) -> io::Result<Vec<u8>> {
        let mut bytes = borsh::to_vec(self)?;
        bytes.extend_from_slice(&digest(&bytes));
        Ok(bytes)
    }
    fn binding(&self) -> [u8; 32] {
        digest(&borsh::to_vec(self).expect("fixed selection"))
    }
    pub(super) fn validate(&self, run: &DeliveryRun, job: &str, binding: [u8; 32]) -> io::Result<()> {
        if self.original.job() != job
            || self.binding() != binding
            || self.original.span == 0
            || self.original.span > 64
            || run.owner()? != self.original.owner
            || bounded_file(&run.directory().join(self.original.name()))? != self.original.bytes()?
            || bounded_file(&run.directory().join(Self::name(self.original.offer)))? != self.bytes()?
        {
            return Err(invalid());
        }
        if let Some(common) = &run.0.common {
            common.check_asset(job, self.original.network, self.original.class, self.original.model)?;
        }
        if run.0.lane != booking::PRODUCER {
            run.check_reader(run.0.lane)?;
        }
        Ok(())
    }
}

fn reader_bytes(binding: [u8; 32], lane: u32, subject: &CertificationSubject, role: Option<Hash64>) -> io::Result<Vec<u8>> {
    let mut bytes = borsh::to_vec(&(binding, lane, subject, role))?;
    bytes.extend_from_slice(&digest(&bytes));
    Ok(bytes)
}
impl DeliveryRun {
    fn owner(&self) -> io::Result<[u8; 32]> {
        let meta = fs::symlink_metadata(self.directory().join("spent"))?;
        if !meta.is_file() {
            return Err(invalid());
        }
        Ok(digest(&borsh::to_vec(&(
            b"resident-delivery-v1",
            self.0.hash,
            self.0.plan.as_os_str().as_encoded_bytes(),
            meta.dev(),
            meta.ino(),
        ))?))
    }
    fn configured(holder: &Path) -> io::Result<bool> {
        if exists(&holder.join(PIN))? {
            return Ok(true);
        }
        let path = holder.join(PLAN);
        if !exists(&path)? {
            return Ok(exists(&booking::schedule(&path))?);
        }
        exists(&booking::schedule(&path.canonicalize()?))
    }
    fn resident(holder: &Path, initialize: bool) -> io::Result<Option<Self>> {
        let path = holder.join(PLAN);
        let pinned = exists(&holder.join(PIN))?;
        if !Self::configured(holder)? {
            return Ok(None);
        }
        if !initialize && !pinned {
            return Err(invalid());
        }
        let run = Self::open(&path, false, initialize && !pinned, true)?.1.ok_or(io::ErrorKind::WouldBlock)?;
        let owner = run.owner()?;
        if pinned {
            if bounded_file(&holder.join(PIN))? != owner {
                return Err(invalid());
            }
        }
        Ok(Some(run))
    }
    fn check_slot(&self, original: &Original, fresh: bool) -> io::Result<()> {
        let (_lock, data, at) = self.read_spent(now)?;
        let job = original.job();
        if let Some(common) = &self.0.common {
            // Review before signing and again on send/reopen, under the
            // actual debit lock. The external booking is not a native slot.
            common.site.review(&self.0.plan)?;
            common.check_asset(&job, original.network, original.class, original.model)?;
        }
        let until = if fresh { Some(self.remaining_until(&data, at, Some(&job), None)?) } else { None };
        let mut found = false;
        for (index, row) in self.0.transfers.iter().enumerate().filter(|(_, row)| row.job == job) {
            found = true;
            let off = PREFIX + index * SLOT;
            let used = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
            if used > row.attempts || (used != 0 && self.0.selected.as_ref().is_some_and(|s| data[off + 4..off + SLOT] != s.binding()))
            {
                return Err(invalid());
            }
            if fresh && (used != 0 || at >= row.deadline_ms - row.tail_ms) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        if !found {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some(last) = until && !(at..=last).contains(&now()?) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
    /// The holder calls this with the selected, priced and funded trial,
    /// before committing the irreversible signing turn. No bytes are spent.
    fn priced(holder: &Path, params: &Params, trial: &ResidentJobTrialV1) -> io::Result<Option<Original>> {
        let offer = &trial.offer;
        let genesis = params.genesis.hash;
        if offer.review.is_none() {
            return Ok(None);
        }
        if !Self::configured(holder)? {
            return Ok(None);
        }
        let job = format!("{}/{}", trial.template, trial.ordinal);
        let (span, expected) = booking::validate(
            &holder.join(PLAN).canonicalize()?,
            &job,
            genesis,
            &params.palw_fast_final600.ok_or_else(invalid)?,
            offer,
        )?;
        let run = Self::resident(holder, true)?.ok_or_else(invalid)?;
        if run.0.hash != expected {
            return Err(invalid());
        }
        let original = Original::new(&run, genesis, offer, trial.template, trial.ordinal, span)?;
        run.check_slot(&original, true)?;
        Ok(Some(original))
    }
    pub fn preview_resident_job(holder: &Path, params: &Params, trial: &ResidentJobTrialV1) -> io::Result<()> {
        if let Some(original) = Self::priced(holder, params, trial)? {
            // A disappearing clock or plan cannot downgrade this candidate
            // to an unmetered signing action during commit or restart.
            retain_once(holder, PIN, &original.owner)?;
        }
        Ok(())
    }
    pub fn bind_resident_job(holder: &Path, params: &Params, trial: &ResidentJobTrialV1) -> io::Result<()> {
        let Some(original) = Self::priced(holder, params, trial)? else { return Ok(()) };
        retain_once(holder, PIN, &original.owner)?;
        retain_once(holder, &original.name(), &original.bytes()?)
    }
    fn original(holder: &Path, genesis: Hash64, offer: &JobOfferV1) -> io::Result<Option<(Self, Original)>> {
        if offer.review.is_none() {
            return Ok(None);
        }
        let Some(run) = Self::resident(holder, false)? else {
            if exists(&holder.join(format!("resident-delivery-offer-{}", offer.id())))? {
                return Err(invalid());
            }
            return Ok(None);
        };
        let data = bounded_file(&holder.join(format!("resident-delivery-offer-{}", offer.id())))?;
        let original: Original = borsh::from_slice(&data[..data.len().checked_sub(32).ok_or_else(invalid)?])?;
        if data != original.bytes()? {
            return Err(invalid());
        }
        if original != Original::new(&run, genesis, offer, original.template, original.ordinal, original.span)? {
            return Err(invalid());
        }
        Ok(Some((run, original)))
    }
    pub fn recheck_resident_job(holder: &Path, genesis: Hash64, trial: &ResidentJobTrialV1) -> io::Result<()> {
        if let Some((run, original)) = Self::original(holder, genesis, &trial.offer)? {
            if original.template != trial.template || original.ordinal != trial.ordinal {
                return Err(invalid());
            }
            run.check_slot(&original, false)?;
        }
        Ok(())
    }
    // Called while holding the checked native producer view. Keep the
    // accepted Job, EXEC close, its child, reservation and registration.
    // Successive descendant tips and process epochs are not new allowances.
    pub(crate) fn selected_producer(holder: &Path, work: &ProducerWorkV1) -> io::Result<Option<Self>> {
        let p = &work.proposal;
        let Some((run, original)) = Self::original(holder, p.genesis, &work.offer.offer)? else { return Ok(None) };
        let execution = Selected::execution(
            work.offer.accepted.block,
            p.reservation,
            &p.context().map_err(|_| invalid())?,
            work.input.work_key(),
        )?;
        let selected = Selected { original, execution, child: p.accepted_child };
        run.check_slot(&selected.original, false)?;
        run.seal(&selected)?;
        Self::resume_selected(&run.0.plan, selected.original.offer).map(Some)
    }
    fn seal(&self, selected: &Selected) -> io::Result<()> {
        // Both files are retained before the first possible transfer.
        // A restart can finish this write only from the same native source.
        retain_once(self.directory(), &selected.original.name(), &selected.original.bytes()?)?;
        retain_once(self.directory(), &Selected::name(selected.original.offer), &selected.bytes()?)
    }
    pub(crate) fn selected_replay(
        holder: &Path,
        native: &dyn kaspa_consensus_core::api::ConsensusApi,
        tip: Hash64,
        epoch: u64,
        context: &kaspa_consensus_core::palw_gc2::WorkContext,
        subject: &kaspa_consensus_core::palw_gc2::CertificationSubject,
        block: Hash64,
        allocation: Option<&MinimalAllocationV1>,
    ) -> io::Result<Option<Self>> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_observation;
        let path = holder.join(PLAN);
        if !Self::configured(holder)? {
            return Ok(None);
        }
        let mut checked = None;
        crate::tb1_exposure::minimal_review_vote::read_replay_state(native, tip, epoch, &mut |state| {
            let original = original_observation(state, subject.original_id)?.ok_or(io::ErrorKind::WouldBlock)?;
            let offer = state.minimal_review_original_offer(subject.original_id)?.ok_or(io::ErrorKind::WouldBlock)?;
            if let Some(a) = allocation
                && state.minimal_review_allocation(subject.original_id, a.role)?.as_ref() != Some(a)
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if checked.is_some()
                || state.last_point().is_none_or(|p| p.block != tip)
                || original.execution_anchor() != context.execution_anchor
                || original.exec_slot() != context.exec_slot
                || original.work_key() != subject.work_key
                || original.original_block() != block
            {
                return Err(invalid());
            }
            checked =
                Some((offer.id(), Selected::execution(offer.accepted.block, original.reservation(), context, subject.work_key)?));
            Ok(())
        })?;
        let (id, execution) = checked.ok_or(io::ErrorKind::WouldBlock)?;
        let mut run = Self::resume_selected(&path, id)?;
        let saved = run.0.selected.as_ref().ok_or_else(invalid)?;
        if saved.execution != execution || saved.original.genesis != context.genesis_hash {
            return Err(invalid());
        }
        run.subject(subject, false)?;
        let lane = match allocation {
            None => booking::OWNER,
            Some(a) if a.claim == subject.original_id && u32::from(a.position) < saved.original.span => {
                a.role.index() as u32 * saved.original.span + u32::from(a.position)
            }
            _ => return Err(invalid()),
        };
        retain_once(holder, PIN, &saved.original.owner)?;
        let role = allocation.map(|a| a.id());
        let key = run.lane_name(lane)?;
        retain_once(run.directory(), &key, &reader_bytes(saved.binding(), lane, subject, role)?)?;
        Arc::get_mut(&mut run.0).ok_or_else(invalid)?.lane = lane;
        Ok(Some(run))
    }
    pub(crate) fn subject(&self, subject: &CertificationSubject, store: bool) -> io::Result<()> {
        let selected = self.0.selected.as_ref().ok_or_else(invalid)?;
        let key = format!("original-{}", selected.original.offer);
        let proof = digest(&borsh::to_vec(&(selected.binding(), subject))?);
        if store {
            retain_once(self.directory(), &key, &proof)?;
        }
        if bounded_file(&self.directory().join(key))? != proof {
            return Err(invalid());
        }
        Ok(())
    }
    fn lane_name(&self, lane: u32) -> io::Result<String> {
        let s = self.0.selected.as_ref().ok_or_else(invalid)?;
        Ok(format!("reader-{}-{lane}", s.original.offer))
    }
    fn check_reader(&self, lane: u32) -> io::Result<()> {
        self.reader_record(lane).map(|_| ())
    }
    fn reader_record(&self, lane: u32) -> io::Result<(CertificationSubject, Option<Hash64>)> {
        if lane == booking::PRODUCER {
            return Err(invalid());
        }
        let proof = bounded_file(&self.directory().join(self.lane_name(lane)?))?;
        let (binding, n, subject, role): ([u8; 32], u32, CertificationSubject, Option<Hash64>) =
            borsh::from_slice(&proof[..proof.len().checked_sub(32).ok_or_else(invalid)?])?;
        if lane != n || proof != reader_bytes(binding, n, &subject, role)? {
            return Err(invalid());
        }
        let s = self.0.selected.as_ref().ok_or_else(invalid)?;
        if binding != s.binding()
            || (lane == booking::OWNER) != role.is_none()
            || (lane != booking::OWNER && lane >= s.original.span * 2)
        {
            return Err(invalid());
        }
        self.subject(&subject, false)?;
        Ok((subject, role))
    }

    // Join key for independently authenticated payment/supply records.
    // An observed download neither proves allocation nor creates a receipt.
    pub(super) fn source_duty(&self, lane: u32) -> io::Result<serde_json::Value> {
        let s = self.0.selected.as_ref().ok_or_else(invalid)?;
        let subject = if lane == booking::PRODUCER {
            None
        } else {
            let (subject, role) = self.reader_record(lane)?;
            Some(serde_json::json!({"allocation":role,"original":subject.original_id,"work_key":subject.work_key,
                "roots":subject.roots,"counts":subject.counts}))
        };
        Ok(serde_json::json!({"genesis":s.original.genesis,"offer":s.original.offer,
            "child":s.child,"lane":lane,"span":s.original.span,"job":s.original.job(),"subject":subject,"payment_confirmed":null}))
    }
    pub(super) fn read_selection(&self) -> io::Result<Option<(String, String)>> {
        let Some(s) = &self.0.selected else { return Ok(None) };
        let job = s.original.job();
        s.validate(self, &job, s.binding())?;
        Ok(Some((job, s.original.offer.to_string())))
    }
    pub(super) fn check_observed_lane(&self, index: usize, binding: [u8; 32]) -> io::Result<()> {
        let s = self.0.selected.as_ref().ok_or_else(invalid)?;
        if s.binding() != binding {
            return Err(invalid());
        }
        let lane = *self.0.lanes.get(index).ok_or_else(invalid)?;
        if lane != booking::PRODUCER {
            self.check_reader(lane)?;
        }
        Ok(())
    }
    pub fn resume_reader(mut self, lane: u32) -> io::Result<Self> {
        self.check_reader(lane)?;
        Arc::get_mut(&mut self.0).ok_or_else(invalid)?.lane = lane;
        Ok(self)
    }
    /// Reopen only. A missing usage file or selection is never fresh credit.
    pub fn resume_selected(path: &Path, offer: Hash64) -> io::Result<Self> {
        let mut run = Self::open(path, false, false, true)?.1.ok_or(io::ErrorKind::WouldBlock)?;
        let bytes = bounded_file(&run.directory().join(Selected::name(offer)))?;
        let (row, sum) = bytes.split_at_checked(bytes.len().checked_sub(32).ok_or_else(invalid)?).ok_or_else(invalid)?;
        if digest(row) != sum {
            return Err(invalid());
        }
        let selected: Selected = borsh::from_slice(row)?;
        if selected.original.offer != offer || selected.original.owner != run.owner()? {
            return Err(invalid());
        }
        selected.validate(&run, &selected.original.job(), selected.binding())?;
        let original = selected.original.clone();
        Arc::get_mut(&mut run.0).ok_or_else(invalid)?.selected = Some(selected);
        run.check_slot(&original, false)?;
        Ok(run)
    }
    /// Only join local acquisition to an independently checked Job at
    /// the child which committed the original execution close. The caller
    /// rechecks the selected header, offer, lease and import over RPC.
    pub fn inspect_selected_job(
        path: &Path, genesis: Hash64, offer: &JobOfferV1, child: Hash64, reader: Option<u32>, kernel: Option<Hash64>,
    ) -> io::Result<DeliveryUsage> {
        let mut run = Self::resume_selected(path, offer.id())?;
        if let Some(lane) = reader {
            run = run.resume_reader(lane)?;
        }
        run.check_observed_child(genesis, child)?;
        run.observe_usage(DeliveryTarget::Artifact(offer.network, offer.job.class_id, offer.job.model_root, kernel))
    }
    fn check_observed_child(&self, genesis: Hash64, child: Hash64) -> io::Result<()> {
        let s = self.0.selected.as_ref().ok_or_else(invalid)?;
        if s.original.genesis != genesis || s.child != child || child == Hash64::default() {
            return Err(invalid());
        }
        Ok(())
    }
    pub(crate) fn hook(&self, cmd: &mut std::process::Command) -> io::Result<()> {
        let selected = self.0.selected.as_ref().ok_or_else(invalid)?;
        selected.validate(self, &selected.original.job(), selected.binding())?;
        if self.0.lane != booking::PRODUCER {
            cmd.arg("--delivery-reader").arg(self.0.lane.to_string());
        }
        cmd.arg("--delivery-plan").arg(&self.0.plan).arg("--delivery-job").arg(selected.original.offer.to_string());
        Ok(())
    }
    pub fn check_asset(&self, network: Hash64, class: Hash64, root: Hash64) -> io::Result<()> {
        if let Some(site) = &self.0.site {
            let (material, binding) = site.container(&root.to_string())?;
            if material != root.to_string() || binding != digest(&borsh::to_vec(&(1u8, network, class, root, None::<Hash64>))?) {
                return Err(invalid());
            }
            return Ok(());
        }
        let s = self.0.selected.as_ref().ok_or_else(invalid)?;
        let o = &s.original;
        if (o.network, o.class, o.model) != (network, class, root) {
            return Err(invalid());
        }
        s.validate(self, &o.job(), s.binding())
    }
    pub(super) fn asset_slot(&self, network: Hash64, class: Hash64, root: Hash64) -> io::Result<Option<(String, [u8; 32])>> {
        let Some(s) = self.0.selected.as_ref() else { return Ok(None) };
        self.check_asset(network, class, root)?;
        Ok(Some((s.original.job(), s.binding())))
    }
    pub(crate) fn container_for<T>(
        &self,
        asset: [Hash64; 3],
        peer: &str,
        upload: bool,
        (offset, size): (u64, u64),
        op: impl FnOnce(&mut Measurement) -> Result<T, Box<dyn std::error::Error>>,
    ) -> Result<T, Box<dyn std::error::Error>> {
        let [network, class, root] = asset;
        self.check_asset(network, class, root)?;
        if let Some(site) = &self.0.site {
            let (material, binding) = site.container(&root.to_string())?;
            let grant = self.reserve_range_at(material, binding, peer, upload, (Some(offset), size), now)?;
            return Self::measured_container(grant, op);
        }
        if self.0.common.is_some() {
            let s = self.0.selected.as_ref().ok_or_else(invalid)?;
            let grant = self.reserve_range_at(&s.original.job(), s.binding(), peer, upload, (Some(offset), size), now)?;
            return Self::measured_container(grant, op);
        }
        self.container(peer, upload, size, op)
    }

    fn container<T>(
        &self,
        peer: &str,
        upload: bool,
        size: u64,
        op: impl FnOnce(&mut Measurement) -> Result<T, Box<dyn std::error::Error>>,
    ) -> Result<T, Box<dyn std::error::Error>> {
        let s = self.0.selected.as_ref().ok_or_else(invalid)?;
        let grant = self.reserve_at(&s.original.job(), s.binding(), peer, upload, size, now)?;
        Self::measured_container(grant, op)
    }

    fn measured_container<T>(
        grant: Grant,
        op: impl FnOnce(&mut Measurement) -> Result<T, Box<dyn std::error::Error>>,
    ) -> Result<T, Box<dyn std::error::Error>> {
        let mut m = Measurement::default();
        let value = op(&mut m);
        grant.finish(m, value.is_ok(), now()?)?;
        value
    }
}

mod sources;

#[cfg(test)]
mod tests;
