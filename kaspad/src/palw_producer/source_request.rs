//! Operator-selected subsidy source for one job at one selected parent.
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award::{SourceContract, source_template_reference},
};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::{Arc, Mutex},
};

// A scheduling hint only. Dropping the producer future or entering the next
// readiness pass revokes the hint. The actual draw verifies the request again.
type Opportunity = (Hash64, Hash64, u64);
struct Published {
    key: Opportunity,
    room: Box<dyn Fn() -> bool + Send + Sync>,
}
static READY: Mutex<Option<Arc<Published>>> = Mutex::new(None);
pub(super) struct Waiting(Arc<Published>);
impl Waiting {
    pub(super) fn advertise(
        genesis: Hash64, tip: Hash64, daa: u64, room: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        let offer = Arc::new(Published { key: (genesis, tip, daa), room: Box::new(room) });
        if let Ok(mut ready) = READY.lock() {
            *ready = Some(offer.clone());
        }
        Self(offer)
    }
}
impl Drop for Waiting {
    fn drop(&mut self) {
        if let Ok(mut ready) = READY.lock() && ready.as_ref().is_some_and(|r| Arc::ptr_eq(r, &self.0)) {
            *ready = None;
        }
    }
}
pub(crate) fn resident_queue_ready(genesis: Hash64, tip: Hash64, daa: u64) -> bool {
    let Some(offer) = READY.lock().ok().and_then(|r| r.clone()) else { return false };
    // Never run filesystem I/O under READY. A later pass may have revoked
    // this hint while checking space, even on the same selected parent.
    offer.key == (genesis, tip, daa)
        && (offer.room)()
        && READY.lock().is_ok_and(|r| r.as_ref().is_some_and(|current| Arc::ptr_eq(current, &offer)))
}

pub(super) type Source = (Moe2AwardReference, SourceContract);

/// A queue pin is not an exemption from any admission or verification hold.
/// Only the historical private contract has a separate non-claim carrier.
#[derive(Clone, Copy)]
pub(super) enum Required {
    Normal(Source),
    #[cfg(feature = "private-integration-config")]
    PrivateCarrier(Source),
}

impl Required {
    pub(super) fn source(self) -> Source {
        match self {
            Self::Normal(v) => v,
            #[cfg(feature = "private-integration-config")]
            Self::PrivateCarrier(v) => v,
        }
    }

    pub(super) fn private_parent(self, _parent: Hash64) -> Option<Hash64> {
        match self {
            Self::Normal(_) => None,
            #[cfg(feature = "private-integration-config")]
            Self::PrivateCarrier(_) => Some(_parent),
        }
    }
}

/// This switch only narrows the work the operator is willing to perform.
/// Missing or conflicting configuration must never become an ordinary draw.
pub(super) fn only_mode(enabled: bool, legacy: bool, queue: bool, riders: bool, drill: bool)
    -> Result<bool, &'static str>
{
    if enabled && (legacy || !queue || riders || drill) {
        return Err("--palw-moe3-source-only requires a source queue and no riders or private overrides");
    }
    Ok(enabled)
}

pub(super) fn check_marker(extra: &[u8], expected: Option<Hash64>) -> Result<(), String> {
    let declared = kaspa_consensus_core::palw_minimal_reward_v1::source_claim_from_extra(extra)
        .map_err(|e| e.to_string())?;
    if declared != expected {
        return Err("MOE3 source marker differs from the selected issuance quote".into());
    }
    Ok(())
}

pub(super) fn require_matching(requested: Option<Source>, selected: Option<Source>) -> Result<(), String> {
    if requested.is_some() && requested != selected {
        return Err("MOE3 source request changed after producer readiness check".into());
    }
    Ok(())
}

pub(super) fn draw_phase(class_won: bool, network: Option<bool>) -> &'static str {
    match (class_won, network) {
        (false, _) => "class_lost",
        (true, None) => "network_check_error",
        (true, Some(false)) => "network_lost",
        (true, Some(true)) => "draw_won",
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request { parent: Hash64, extra_data: String }

fn decode(genesis: Hash64, parent: Hash64, bytes: &[u8]) -> io::Result<Option<Source>> {
    let request: Request = serde_json::from_slice(bytes)?;
    if request.parent != parent { return Ok(None); }
    let data = request.extra_data.as_bytes();
    let job = source_template_reference(genesis, data).map_err(io::Error::other)?;
    let contract = SourceContract::from_request(data).ok_or_else(|| io::Error::other("unknown MOE3 source contract"))?;
    Ok(Some((job, contract)))
}

pub(super) fn read(path: &Path, genesis: Hash64, parent: Hash64) -> io::Result<Option<Source>> {
    let mut bytes = Vec::new();
    let file = if path.is_dir() { File::open(path.join(format!("{parent}.json")))? } else { File::open(path)? };
    file.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 { return Err(io::Error::other("oversize MOE3 source request")); }
    decode(genesis, parent, &bytes)
}

// Only a missing child in a configured directory means "waiting for a
// request". A dangling link, a missing configuration file or the wrong
// parent must not cause the watcher to spend a publication grant.
pub(super) fn read_queue(path: &Path, genesis: Hash64, parent: Hash64) -> io::Result<Option<Source>> {
    match read(path, genesis, parent) {
        Err(e) if e.kind() == io::ErrorKind::NotFound
            && path.join(format!("{parent}.json")).symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            && path.metadata().is_ok_and(|m| m.is_dir()) => Ok(None),
        Ok(None) => Err(io::Error::new(io::ErrorKind::InvalidData, "wrong MOE3 source parent")),
        other => other,
    }
}

#[cfg(test)]
mod source_contract_tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::moe3_award::source_template_request_at;

    #[test]
    fn request_budget_waits_for_current_producer_readiness() {
        let h = Hash64::from_u64_word;
        use std::sync::atomic::{AtomicBool, Ordering};
        let available = Arc::new(AtomicBool::new(false));
        let probe = available.clone();
        let stale = Waiting::advertise(h(1), h(2), 30, || true);
        let ready = Waiting::advertise(h(1), h(2), 30, move || probe.load(Ordering::Acquire));
        drop(stale);
        assert!(!resident_queue_ready(h(1), h(2), 30));
        available.store(true, Ordering::Release);
        assert!(resident_queue_ready(h(1), h(2), 30));
        assert!(!resident_queue_ready(h(1), h(3), 30));
        assert!(!resident_queue_ready(h(1), h(2), 31));
        available.store(false, Ordering::Release);
        assert!(!resident_queue_ready(h(1), h(2), 30));
        available.store(true, Ordering::Release);
        assert!(resident_queue_ready(h(1), h(2), 30));
        drop(ready);
        assert!(!resident_queue_ready(h(1), h(2), 30));
        // The producer can re-enter readiness on the same parent while a
        // slow physical sample is pending. A stale success must not transfer.
        let replacement = Arc::new(Mutex::new(None));
        let slot = replacement.clone();
        let stale = Waiting::advertise(h(1), h(2), 30, move || {
            *slot.lock().unwrap() = Some(Waiting::advertise(h(1), h(2), 30, || true));
            true
        });
        assert!(!resident_queue_ready(h(1), h(2), 30));
        drop(stale);
        assert!(resident_queue_ready(h(1), h(2), 30));
        drop(replacement.lock().unwrap().take());
        assert!(!resident_queue_ready(h(1), h(2), 30));
    }

    #[test]
    fn a_source_cannot_turn_into_new_work_after_debt_clearance() {
        let id = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        let source = Some((job, SourceContract::Expiry));
        assert!(require_matching(source, source).is_ok());
        assert!(require_matching(source, None).is_err());
        assert!(require_matching(source, Some((job, SourceContract::Legacy))).is_err());
        assert!(require_matching(source, Some((Moe2AwardReference { claim: id(6), ..job }, SourceContract::Expiry))).is_err());
        let replacement = Moe2AwardReference { reservation: id(6), ..job };
        assert!(require_matching(source, Some((replacement, SourceContract::Expiry))).is_err());
        assert!(require_matching(None, None).is_ok());
    }

    #[test]
    fn a_network_check_error_is_not_a_losing_ticket() {
        assert_eq!(draw_phase(false, None), "class_lost");
        assert_eq!(draw_phase(true, None), "network_check_error");
        assert_eq!(draw_phase(true, Some(false)), "network_lost");
        assert_eq!(draw_phase(true, Some(true)), "draw_won");
    }

    #[test]
    fn source_only_is_restrictive_on_all_networks() {
        assert_eq!(only_mode(false, false, false, false, false), Ok(false));
        assert_eq!(only_mode(true, false, true, false, false), Ok(true));
        for (old, queue, riders, drill) in [(true,true,false,false),(false,false,false,false),
                                          (false,true,true,false),(false,true,false,true)] {
            assert!(only_mode(true, old, queue, riders, drill).is_err());
        }
        let id = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        let pin = Required::Normal((job, SourceContract::Expiry));
        assert_eq!(pin.source(), (job, SourceContract::Expiry));
        assert_eq!(pin.private_parent(id(7)), None);
    }

    #[test]
    fn minimal_source_never_falls_back_to_a_different_claim_or_an_old_marker() {
        let claim = Hash64::from_u64_word(1);
        let marker = kaspa_consensus_core::palw_minimal_reward_v1::source_marker(claim);
        assert!(check_marker(&marker, Some(claim)).is_ok());
        assert!(check_marker(&marker, None).is_err());
        assert!(check_marker(&marker, Some(Hash64::from_u64_word(2))).is_err());
        assert!(check_marker(&marker[..marker.len()-1], Some(claim)).is_err());
        assert!(check_marker(b"MDVSRC01", Some(claim)).is_err());
        assert!(check_marker(b"", None).is_ok());
    }

    #[test]
    fn only_an_empty_parent_slot_can_signal_source_wait() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        let parent = id(7);
        let file = dir.path().join(format!("{parent}.json"));
        let poll = || read_queue(dir.path(), id(6), parent);
        assert!(read_queue(&file, id(6), parent).is_err());
        assert!(poll().unwrap().is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("missing"), &file).unwrap();
            assert!(poll().is_err());
            std::fs::remove_file(&file).unwrap();
        }
        std::fs::write(&file, b"{").unwrap();
        assert!(poll().is_err());
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        let extra = String::from_utf8(source_template_request_at(id(6), job, false)).unwrap();
        let write = |point| std::fs::write(&file, serde_json::json!({"parent":point,"extraData":extra}).to_string()).unwrap();
        write(id(8));
        assert!(poll().is_err());
        write(parent);
        assert_eq!(poll().unwrap(), Some((job, SourceContract::Legacy)));
    }

    #[test]
    fn local_source_preserves_the_requested_contract_and_parent() {
        let id = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        for v2 in [false, true] {
            let extra = String::from_utf8(source_template_request_at(id(6), job, v2)).unwrap();
            let wire = serde_json::to_vec(&serde_json::json!({"parent":id(7),"extraData":extra})).unwrap();
            assert_eq!(decode(id(6), id(7), &wire).unwrap(), Some((job, if v2 { SourceContract::Expiry } else { SourceContract::Legacy })));
            assert!(decode(id(6), id(8), &wire).unwrap().is_none());
        }
    }
}
