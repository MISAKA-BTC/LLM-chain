//! The normal single-miner path used to keep a fully signed registration in
//! memory while waiting for the payees. Reserve after unsigned admission and
//! retain the packet before starting any payee. Never retry an ambiguous intent.
use super::{
    error,
    signing_journal::{self, Journal, Pending, Step, digest},
};
use crate::{CliError, CliResult};
use kaspa_consensus_core::Hash64;
use serde_json::{Value, json};
use std::path::Path;

const LIMIT: usize = 8 << 20;
const NAME: &str = "miner-registration";
pub(super) struct Registration {
    journal: Journal,
    pending: Option<Pending>,
}

impl Registration {
    pub(super) fn retained_parent(path: &Path) -> Result<Option<Hash64>, CliError> {
        let Some(request) = signing_journal::read::<Value>(&path.with_extension("reserved"), 4096)? else {
            return Ok(None);
        };
        let binding = serde_json::from_value(request["binding"].clone()).map_err(error)?;
        let parent = serde_json::from_value(request["pin"]["parent"].clone()).map_err(error)?;
        let journal = Journal::resume(&path.with_extension("stages"), binding)?;
        if journal.inspect::<Value>(NAME, &request, LIMIT)?.is_none() {
            return Err(error("protected stop: miner reservation lost its signed result"));
        }
        Ok(Some(parent))
    }

    /// Bind the payer grants before taking the signing reservation. A legacy
    /// marker without these digests remains readable only via the saved step.
    pub(super) fn bind_panel(path: &Path, pin: &mut Value, grants: &[Hash64], replay: bool) -> CliResult {
        if replay {
            let saved = signing_journal::read::<Value>(&path.with_extension("reserved"), 4096)?
                .ok_or_else(|| error("missing protected miner reservation"))?;
            let Some(prior) = saved["pin"].get("panelFunding") else { return Ok(()) };
            if *prior != json!(grants) {
                return Err(error("PANEL payer authorization changed after miner reservation"));
            }
        }
        if !grants.is_empty() {
            pin["panelFunding"] = json!(grants);
        }
        Ok(())
    }

    // The full report is retained separately. A compact pin also commits
    // the unused fee ceilings, supplier response stock and schedule, so a
    // replay cannot manufacture a replacement hold after a lost grant book.
    pub(super) fn bind_inventory(
        path: &Path, pin: &mut Value, inventory: Hash64, replay: bool,
    ) -> Result<super::grant_book::Mode, CliError> {
        use super::grant_book::Mode;
        if replay {
            let saved = signing_journal::read::<Value>(&path.with_extension("reserved"), 4096)?
                .ok_or_else(|| error("missing protected miner reservation"))?;
            let Some(prior) = saved["pin"].get("paymentInventoryV1") else {
                return Ok(Mode::LegacyReplay);
            };
            if *prior != json!(inventory) {
                return Err(error("paid registration payment inventory or fee authorization changed"));
            }
        }
        pin["paymentInventoryV1"] = json!(inventory);
        Ok(if replay { Mode::Held } else { Mode::Fresh })
    }

    pub(super) fn reserve(path: &Path, pin: &Value, report: &Value) -> Result<(Self, Option<Value>), CliError> {
        // The existing journal's filename already commits to genesis, assignment,
        // route, working directory, authorization files and signer list.
        let binding = digest(&json!({"grant":path.file_name().and_then(|s| s.to_str()).ok_or_else(||error("missing grant id"))?,
            "candidate":pin,"admission":digest(report)?}))?;
        let dir = path.with_extension("stages");
        let marker = path.with_extension("reserved");
        let request = json!({"binding":binding,"pin":pin});
        let reserved = signing_journal::read::<Value>(&marker, 4096)?;
        let journal = if let Some(prior) = reserved {
            if prior != request {
                return Err(error("miner reservation belongs to another parent, clock or authorization"));
            }
            let j = Journal::resume(&dir, binding)?;
            if j.inspect::<Value>(NAME, &request, LIMIT)?.is_none() {
                return Err(error("protected stop: miner reservation lost its signed result"));
            }
            j
        } else {
            Journal::open(&dir, binding)?
        };
        let (pending, saved) = match journal.begin::<Value>(NAME, &request, LIMIT)? {
            Step::Saved(packet) => (None, Some(packet)),
            Step::Fresh(pending) => (Some(pending), None),
        };
        signing_journal::retain(&marker, &request, 4096)?;
        Ok((Self { journal, pending }, saved))
    }

    pub(super) fn complete(self, packet: &Value) -> Result<Journal, CliError> {
        if let Some(pending) = self.pending {
            pending.complete(packet)?;
        }
        Ok(self.journal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miner_inventory_requires_its_original_hold_but_preserves_old_packets() {
        use super::super::grant_book::Mode;
        let tmp = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let base = json!({"parent":h(1),"slot":1});
        let path = tmp.path().join("miner.json");
        let inventory = |cap| digest(&("payment",h(3),cap)).unwrap();
        let mut pin = base.clone();
        assert!(Registration::bind_inventory(&path,&mut pin,inventory(10),false).unwrap()==Mode::Fresh);
        Registration::reserve(&path,&pin,&base).unwrap().0.complete(&json!({"signed":true})).unwrap();
        let mut replay = base.clone();
        assert!(Registration::bind_inventory(&path,&mut replay,inventory(11),true).is_err());
        assert!(Registration::bind_inventory(&path,&mut replay,inventory(10),true).unwrap()==Mode::Held);
        assert_eq!(replay,pin);
        let old = tmp.path().join("legacy.json");
        Registration::reserve(&old,&base,&base).unwrap().0.complete(&json!({"signed":true})).unwrap();
        let mut legacy = base.clone();
        assert!(Registration::bind_inventory(&old,&mut legacy,inventory(10),true).unwrap()==Mode::LegacyReplay);
        assert_eq!(legacy,base);
        assert_eq!(Registration::reserve(&old,&legacy,&base).unwrap().1,Some(json!({"signed":true})));
    }

    #[test]
    fn fresh_panel_pins_survive_restart_and_reject_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("grant.json");
        let base = json!({"parent":Hash64::from_u64_word(1)});
        let grant = Hash64::from_u64_word(2);
        let mut pin = base.clone();
        Registration::bind_panel(&path, &mut pin, &[grant], false).unwrap();
        let (fresh, _) = Registration::reserve(&path, &pin, &base).unwrap();
        fresh.complete(&json!({"transactions":[]})).unwrap();
        let mut replay = base.clone();
        assert!(Registration::bind_panel(&path, &mut replay, &[], true).is_err());
        assert!(Registration::bind_panel(&path, &mut replay, &[Hash64::default()], true).is_err());
        Registration::bind_panel(&path, &mut replay, &[grant], true).unwrap();
        assert_eq!(replay, pin);
        let legacy = tmp.path().join("legacy.json");
        Registration::reserve(&legacy, &base, &base).unwrap().0.complete(&json!({})).unwrap();
        let mut old = base.clone();
        Registration::bind_panel(&legacy, &mut old, &[grant], true).unwrap();
        assert_eq!(old, base);
    }

    #[test]
    fn miner_packet_survives_payee_failure_only_for_that_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("grant.json");
        let pin = json!({"parent":"a","blue":2962,"daa":1475});
        let report = json!({"registrationKey":"r","feeQuotes":[1,2]});
        let (fresh, empty) = Registration::reserve(&path, &pin, &report).unwrap();
        assert!(empty.is_none());
        let packet = json!({"transactions":[{"signatureScript":"aabbcc"}]});
        let journal = fresh.complete(&packet).unwrap();
        drop(journal.begin::<Vec<u8>>("payee-0-reply", &pin, 1024).unwrap());
        let (stage, saved) = Registration::reserve(&path, &pin, &report).unwrap();
        assert_eq!(saved.unwrap(), packet);
        assert!(stage.complete(&packet).unwrap().check("payee-0-reply", &pin, 1024).is_err());
        assert!(Registration::reserve(&path, &json!({"parent":"b"}), &report).is_err());
        assert!(Registration::reserve(&path, &pin, &json!({"feeQuotes":[2,3]})).is_err());
    }

    #[test]
    fn ambiguous_or_missing_miner_records_do_not_authorize_signing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("grant.json");
        let pin = json!({"slot":1});
        drop(Registration::reserve(&path, &pin, &pin).unwrap());
        assert!(Registration::reserve(&path, &pin, &pin).is_err());
        std::fs::remove_dir_all(path.with_extension("stages")).unwrap();
        assert!(Registration::reserve(&path, &pin, &pin).is_err());
    }

    #[test]
    fn completed_reservation_identifies_its_original_parent_on_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("grant.json");
        let parent = Hash64::from_u64_word(7);
        let pin = json!({"parent":parent,"blue":2962,"daa":1475});
        assert_eq!(Registration::retained_parent(&path).unwrap(), None);
        let (reservation, _) = Registration::reserve(&path, &pin, &pin).unwrap();
        assert!(Registration::retained_parent(&path).is_err());
        reservation.complete(&json!({"transactions":[{"signatureScript":"aabbcc"}]})).unwrap();
        assert_eq!(Registration::retained_parent(&path).unwrap(), Some(parent));
        assert!(Registration::reserve(&path, &json!({"parent":Hash64::default()}), &pin).is_err());
    }
}
