//! Dealer exchange for the isolated, selected GC2 grants. This shares the
//! common TB1 worker and listener. No configured genesis or inactive grant
//! can provision a polynomial, read a key, or dial a peer.

use super::{Settings, TimedStream, handover_votes, read_key};
use kaspa_consensus_core::{Hash64, api::ConsensusApi, config::params::Params, palw_state_v2::gc2_dealer_reader::DealerGrant};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::successor_dealer::common::gc2::{DealerCustody, DealerPlan};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

pub(super) const TAG: &[u8; 4] = b"TGC3";
pub(super) const CROSS_TAG: &[u8; 4] = b"TGC4";
pub(super) fn handles(tag: &[u8; 4]) -> bool {
    tag == TAG || tag == CROSS_TAG || tag == quorum::TAG || tag == c1::TAG
}
const TIMEOUT: Duration = Duration::from_millis(700);
type View = (Hash64, u64);
pub(super) mod c1;
mod publication;
mod quorum;

pub(super) struct Worker {
    network: Option<(Hash64, Hash64)>,
    profile: Option<kaspa_consensus_core::palw_gc2::profile::Gc2Profile>,
    view: Option<View>,
    retry_funding: bool,
    c1_params: Option<Params>,
    c1_after: Option<Hash64>,
    c1_cycle: usize,
    c1_authority: Option<crate::palw_tb1_holder::worker_authority::Authority>,
    grants: Vec<DealerGrant>,
    completed: BTreeMap<Hash64, BTreeSet<(Option<usize>, usize, usize)>>,
    cursor: usize,
    public_cursor: usize,
    gossip_cursor: usize,
    public_done: BTreeSet<(Hash64, usize)>,
}

impl Worker {
    pub(super) fn new(params: &Params) -> Self {
        let profile = params.isolated_gc2_profile();
        let enabled = profile.is_some_and(|p| params.is_paid_devnet() || p.public_activation_id().is_some());
        Self {
            network: enabled.then(|| {
                let genesis = params.genesis.hash;
                let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                    params.net.to_string().as_bytes(),
                    Some(genesis),
                );
                (genesis, domain)
            }),
            profile,
            view: None,
            retry_funding: false,
            c1_params: (enabled && profile.is_some_and(|p| p.manifest().version == 2)).then(|| params.clone()),
            c1_after: None,
            c1_cycle: 0,
            c1_authority: None,
            grants: Vec::new(),
            completed: BTreeMap::new(),
            cursor: 0,
            public_cursor: 0,
            gossip_cursor: 0,
            public_done: BTreeSet::new(),
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.grants.is_empty()
    }

    fn read_selected(&mut self, native: &dyn ConsensusApi, view: View) -> io::Result<()> {
        let Some((genesis, network)) = self.network else { return Ok(()) };
        let Some(profile) = self.profile else { return Ok(()) };
        if self.view == Some(view) && !self.retry_funding {
            return handover_votes::current(native, view.0, view.1);
        }
        // A failed read must not publish a partial or stale grant list. Preserve
        // the last completed view for branch detection even if this read fails.
        let same_view = self.view == Some(view);
        if !same_view {
            self.public_done.clear();
        }
        let previously_verified = std::mem::take(&mut self.grants);
        self.retry_funding = true;
        if let Some(old) = self.view
            && !same_view
            && (old.1 != view.1 || !native.is_chain_ancestor_of(old.0, view.0).map_err(io::Error::other)?)
        {
            self.completed.clear();
        }
        handover_votes::current(native, view.0, view.1)?;
        let mut selected = None;
        super::timing::timed("gc2_schedule_read_us", || {
            native.palw_tb1_read_schedule_state(view.0, view.0, &mut |state| {
                state.check_gc2_protocol_profile(Some(profile))?;
                selected = Some(state.selected_gc2_worker_grants(genesis, network, view.0)?);
                Ok(())
            })
        })?;
        let grants = selected.ok_or_else(|| io::Error::other("missing GC2 selected state"))?;
        let ids = grants.iter().map(|grant| grant.round.round_ref()).collect::<io::Result<BTreeSet<_>>>()?;
        let (grants, deferred) = funded_grants(grants, |grant| {
            // At the identical selected tip and import epoch the immutable, fully
            // checked grant is reusable while another slot waits for its history.
            if same_view && previously_verified.iter().any(|old| old == grant) {
                return Ok(true);
            }
            if grant.round.profile != profile.dealer_id() {
                return Err(io::Error::other("selected GC2 dealer belongs to another installed profile"));
            }
            if !native.is_chain_ancestor_of(grant.authority_anchor, view.0).map_err(io::Error::other)? {
                return Err(io::Error::other("GC2 dealer authorization is outside the selected history"));
            }
            native.palw_gc2_verify_funding_v1(view.0, grant.round.slot)
        })?;
        handover_votes::current(native, view.0, view.1)?;
        self.completed.retain(|id, _| ids.contains(id));
        self.retry_funding = deferred.is_some();
        self.grants = grants;
        self.view = Some(view);
        if let Some(why) = deferred {
            if self.grants.is_empty() {
                return Err(why);
            }
            if !same_view {
                kaspa_core::debug!("[palw-tb1-holder] incomplete GC2 dealer funding history at {}: {why}", view.0);
            }
        }
        Ok(())
    }

    pub(super) fn poll(&mut self, native: &dyn ConsensusApi, view: View, root: &Path, settings: &Settings) -> io::Result<()> {
        let c1 = self.poll_c1(native, view, root, settings);
        self.read_selected(native, view)?;
        if self.grants.is_empty() {
            return c1;
        }
        let header = native.get_header(view.0).map_err(io::Error::other)?;
        // Local public and network exchange work have independent cursors.
        // A missing public slot cannot starve another original's private route.
        let public = self.poll_public(native, view, root, settings, header.blue_score);
        let private = self.poll_private(native, view, root, settings, header.blue_score);
        let gossip = self.poll_gossip(native, view, root, settings);
        public.and(private).and(gossip).and(c1)
    }

    fn poll_private(&mut self, native: &dyn ConsensusApi, view: View, root: &Path, settings: &Settings, blue: u64) -> io::Result<()> {
        let private = || self.grants.iter().filter(|grant| (grant.exchange_from_blue..grant.exchange_until_blue).contains(&blue));
        if private().next().is_none() {
            return Ok(());
        }
        let Some(keys) = LocalKeys::load_for(root, private(), settings)? else { return Ok(()) };
        let mut routes = Vec::new();
        for grant in private() {
            let Some((seat, peers)) = keys.route(settings, grant)? else { continue };
            let round = grant.round.round_ref()?;
            for (cross_dealer, sender, recipient, peer) in routes_for(seat) {
                if !self.completed.get(&round).is_some_and(|done| done.contains(&(cross_dealer, sender, recipient))) {
                    routes.push((grant, round, seat, peers[peer], cross_dealer, sender, recipient));
                }
            }
        }
        super::timing::sample("gc2_queued_routes", routes.len() as u128);
        if routes.is_empty() {
            return Ok(());
        }
        let (grant, round, seat, peer, cross_dealer, sender, recipient) = routes[self.cursor % routes.len()];
        self.cursor = self.cursor.wrapping_add(1);
        let mut stream = TimedStream::new(TcpStream::connect_timeout(&peer, TIMEOUT)?, TIMEOUT)?;
        stream.write_all(if cross_dealer.is_some() { CROSS_TAG } else { TAG })?;
        let profile = self.profile.ok_or_else(|| io::Error::other("GC2 profile became unavailable"))?.id();
        stream.write_all(profile.as_byte_slice())?;
        stream.write_all(round.as_byte_slice())?;
        stream.write_all(&[sender as u8, recipient as u8])?;
        if let Some(dealer) = cross_dealer {
            stream.write_all(&[dealer as u8])?;
        }
        keys.transfer(native, view, root, profile, grant, seat, cross_dealer, sender, recipient, &mut stream)?;
        self.completed.entry(round).or_default().insert((cross_dealer, sender, recipient));
        Ok(())
    }

    pub(super) fn receive(
        &mut self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        settings: &Settings,
        tag: &[u8; 4],
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        if tag == c1::TAG {
            return self.receive_c1(native, view, root, settings, stream);
        }
        self.read_selected(native, view)?;
        if self.grants.is_empty() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "GC2 dealer exchange is inactive"));
        }
        if tag == quorum::TAG {
            return self.receive_public(native, view, root, settings, stream);
        }
        let mut profile = [0; 64];
        let mut round = [0; 64];
        let mut route = [0; 2];
        stream.read_exact(&mut profile)?;
        stream.read_exact(&mut round)?;
        stream.read_exact(&mut route)?;
        let profile = Hash64::from_bytes(profile);
        if !handles(tag) || self.profile.is_none_or(|expected| expected.id() != profile) {
            return Err(io::Error::other("GC2 private exchange full profile differs"));
        }
        let cross_dealer = if tag == CROSS_TAG {
            let mut dealer = [0; 1];
            stream.read_exact(&mut dealer)?;
            if dealer[0] >= 4 {
                return Err(io::Error::other("unknown GC2 cross-check dealer"));
            }
            Some(usize::from(dealer[0]))
        } else {
            None
        };
        let round = Hash64::from_bytes(round);
        let mut selected = None;
        for grant in &self.grants {
            if grant.round.round_ref()? == round {
                selected = Some(grant);
                break;
            }
        }
        let grant = selected.ok_or_else(|| io::Error::other("unknown or expired GC2 round"))?;
        let header = native.get_header(view.0).map_err(io::Error::other)?;
        if !(grant.exchange_from_blue..grant.exchange_until_blue).contains(&header.blue_score) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "GC2 private exchange window has closed"));
        }
        let keys = LocalKeys::load_for(root, std::iter::once(grant), settings)?
            .ok_or_else(|| io::Error::other("no GC2 local dealer for selected round"))?;
        let (seat, _) = keys.route(settings, grant)?.ok_or_else(|| io::Error::other("no GC2 transport route"))?;
        let [sender, recipient] = route.map(usize::from);
        if !valid_route(sender, recipient, seat, true) {
            return Err(io::Error::other("invalid GC2 dealer route"));
        }
        keys.transfer(native, view, root, profile, grant, seat, cross_dealer, sender, recipient, stream)
    }
}

/// Keep progressing fully reauthenticated slots when another slot lacks local
/// history. Any malformed proof or unsupported verifier fails the whole read.
fn funded_grants(
    grants: Vec<DealerGrant>,
    mut verify: impl FnMut(&DealerGrant) -> io::Result<bool>,
) -> io::Result<(Vec<DealerGrant>, Option<io::Error>)> {
    let mut verified = Vec::new();
    let mut deferred = None;
    for grant in grants {
        match verify(&grant) {
            Ok(true) => verified.push(grant),
            Ok(false) => {
                // A negative answer grants no authority. Keep the original retry
                // behavior even at the same tip, since the API returns no proof.
                deferred
                    .get_or_insert_with(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 original accepted funding is unavailable"));
            }
            Err(why) if why.kind() == io::ErrorKind::WouldBlock => {
                deferred.get_or_insert(why);
            }
            Err(why) => return Err(why),
        }
    }
    Ok((verified, deferred))
}

struct LocalKeys {
    holder: ml_dsa_87::MLDSA87VerificationKey,
    channel: ml_dsa_87::MLDSA87KeyPair,
    storage: [u8; 32],
}

impl LocalKeys {
    fn load_for<'a>(root: &Path, mut grants: impl Iterator<Item = &'a DealerGrant>, settings: &Settings) -> io::Result<Option<Self>> {
        if !matches!(settings, Settings::Follow(_)) {
            return Ok(None);
        }
        let directory = root.join("common-87-keys");
        let holder = ml_dsa_87::generate_key_pair(read_key(&directory.join("common-signing-87.seed"))?).verification_key;
        if !grants.any(|grant| grant.holder_keys.iter().any(|key| key.as_slice() == holder.as_slice())) {
            return Ok(None);
        }
        let channel = ml_dsa_87::generate_key_pair(read_key(&directory.join("common-channel-GATEC-87.seed"))?);
        let storage = read_key(&directory.join("storage.key"))?;
        Ok(Some(Self { holder, channel, storage }))
    }

    fn route(&self, settings: &Settings, grant: &DealerGrant) -> io::Result<Option<(usize, [SocketAddr; 4])>> {
        let Settings::Follow(directory) = settings else { return Ok(None) };
        let Some(seat) = grant.holder_keys.iter().position(|pubkey| pubkey.as_slice() == self.holder.as_slice()) else {
            return Ok(None);
        };
        let (channel_seat, peers) = directory
            .route(&grant.channel_keys, self.channel.verification_key.as_slice())?
            .ok_or_else(|| io::Error::other("missing authorized GC2 channel key"))?;
        if channel_seat != seat {
            return Err(io::Error::other("GC2 holder and channel key seats differ"));
        }
        Ok(Some((seat, peers)))
    }

    #[allow(clippy::too_many_arguments)]
    fn transfer(
        &self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        profile: Hash64,
        grant: &DealerGrant,
        seat: usize,
        cross_dealer: Option<usize>,
        sender: usize,
        recipient: usize,
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        handover_votes::current(native, view.0, view.1)?;
        let head = native.get_header(view.0).map_err(io::Error::other)?;
        if !valid_route(sender, recipient, seat, false)
            || !(grant.exchange_from_blue..grant.exchange_until_blue).contains(&head.blue_score)
            || head.daa_score >= grant.round.release_from_daa
        {
            return Err(io::Error::other("GC2 dealer exchange is outside its selected window"));
        }
        let holder_keys = grant.holder_verification_keys();
        let plan = DealerPlan {
            protocol_profile: profile,
            round: &grant.round,
            exchange_until_blue: grant.exchange_until_blue,
            roster_keys: &holder_keys,
            channel_keys: &grant.channel_keys,
        };
        let custody = DealerCustody::prepare(root, &plan, seat, head.blue_score, &self.storage)?;
        handover_votes::current(native, view.0, view.1)?;
        if let Some(dealer) = cross_dealer {
            custody.transfer_cross_check(head.blue_score, dealer, sender, recipient, &self.channel, &self.storage, stream)
        } else {
            custody.transfer_dealer_pair(head.blue_score, sender, recipient, &self.channel, &self.storage, stream)
        }
    }
}

/// Reuse the single bounded poll. Dealer pairs and all four dealers' cross-checks
/// share its round-robin work budget; a missing pair cannot starve other routes.
fn routes_for(seat: usize) -> Vec<(Option<usize>, usize, usize, usize)> {
    if seat >= 4 {
        return Vec::new();
    }
    let mut rows = Vec::with_capacity((3 - seat) * 10);
    for phase in 0..5 {
        let dealer = if phase == 0 { None } else { Some(phase - 1) };
        for peer in seat + 1..4 {
            for (sender, recipient) in [(seat, peer), (peer, seat)] {
                rows.push((dealer, sender, recipient, peer));
            }
        }
    }
    rows
}

fn valid_route(sender: usize, recipient: usize, seat: usize, incoming: bool) -> bool {
    sender < 4
        && recipient < 4
        && sender != recipient
        && (sender == seat || recipient == seat)
        && (!incoming || sender.min(recipient) < seat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(slot: u64) -> DealerGrant {
        let h = Hash64::from_u64_word;
        DealerGrant {
            round: kaspa_consensus_core::palw_tb1::publication::gc2::GateCRound {
                network: h(1),
                genesis: h(2),
                profile: h(3),
                authorization: h(4),
                slot: h(slot),
                roster_root: h(5),
                close_blue_score: 10,
                release_from_daa: 15,
                deadline_exclusive_daa: 20,
            },
            authority_anchor: h(6),
            reserved_capacity: h(7),
            exchange_from_blue: 4,
            exchange_until_blue: 8,
            holder_keys: [[1; 2592]; 4],
            channel_keys: [[2; 2592]; 4],
        }
    }

    #[test]
    fn gc2_worker_pending_slot_does_not_starve_funded_slots_or_install_legacy_authority() {
        let h = Hash64::from_u64_word;
        let (grants, deferred) = funded_grants(vec![grant(9), grant(10), grant(11)], |grant| {
            if grant.round.slot == h(9) { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(grant.round.slot == h(10)) }
        })
        .unwrap();
        assert_eq!(deferred.unwrap().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].round.slot, h(10));
        let (unavailable, retry) = funded_grants(vec![grant(11)], |_| Ok(false)).unwrap();
        assert!(unavailable.is_empty());
        assert_eq!(retry.unwrap().kind(), io::ErrorKind::WouldBlock);
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::Unsupported] {
            let result =
                funded_grants(vec![grant(10), grant(11)], |grant| if grant.round.slot == h(11) { Err(kind.into()) } else { Ok(true) });
            assert_eq!(result.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn every_original_dealer_cross_check_uses_one_existing_lower_peer_route() {
        let rows: Vec<_> = (0..4).flat_map(routes_for).collect();
        assert_eq!(rows.len(), 60);
        let unique: BTreeSet<_> = rows.iter().map(|&(dealer, sender, recipient, _)| (dealer, sender, recipient)).collect();
        assert_eq!(unique.len(), 60);
        for dealer in [None, Some(0), Some(1), Some(2), Some(3)] {
            for sender in 0..4 {
                for recipient in 0..4 {
                    assert_eq!(unique.contains(&(dealer, sender, recipient)), sender != recipient);
                }
            }
        }
        assert!(routes_for(4).is_empty());
    }

    #[test]
    fn only_lower_peer_opens_a_local_route() {
        assert!(valid_route(0, 1, 1, true));
        assert!(valid_route(3, 1, 3, true));
        assert!(!valid_route(3, 1, 1, true));
        assert!(!valid_route(0, 2, 1, true));
        assert!(!valid_route(0, 0, 0, false));
        assert!(!valid_route(0, 4, 0, false));
    }
}
