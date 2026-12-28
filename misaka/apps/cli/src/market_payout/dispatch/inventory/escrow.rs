//! A P2 lock has a stable non-coinbase transaction ID before signing.
//! Reserve its output before the signer runs. A separate witness keeps
//! legacy combined holds and post-signature handoff records unchanged.
use super::*;

pub(super) struct Source {
    path: PathBuf,
    seal: Hash64,
    pub(super) point: TransactionOutpoint,
    pub(super) hold: RequiredHold,
}

impl Source {
    pub(super) fn new(dir: &Path, genesis: Hash64, request: Hash64, binding: Hash64, id: Hash64) -> Result<Self, CliError> {
        if id == Hash64::default() {
            return Err(error("missing original escrow transaction"));
        }
        let point = TransactionOutpoint::new(id, 0);
        let hold = client_hold(genesis, dir, "market-payout-escrow", request, binding, [point])?;
        let seal = digest(&("payout-escrow-source-v1", genesis, request, binding, point, hold.owner))?;
        Ok(Self { path: Self::path(dir, request), seal, point, hold })
    }

    fn path(dir: &Path, request: Hash64) -> PathBuf {
        dir.join(format!("client-v1-{request}-escrow-source.json"))
    }

    pub(super) fn absent(dir: &Path, request: Hash64) -> CliResult {
        if read::<Hash64>(&Self::path(dir, request), 4096)?.is_some() {
            return Err(error("escrow source outlived its payout intent; restore the original"));
        }
        Ok(())
    }

    pub(super) fn recorded(&self) -> Result<bool, CliError> {
        match read::<Hash64>(&self.path, 4096)? {
            None => Ok(false),
            Some(id) if id == self.seal => Ok(true),
            _ => Err(error("escrow source differs from the original lock or payout route")),
        }
    }

    // A live signer always requires Fresh. Offline protection can only
    // complete an identical hold while the journal remains at Intent.
    pub(super) fn reserve(&self, root: &Path, offline: bool) -> Result<bool, CliError> {
        let prior = self.recorded()?;
        if prior && !offline {
            return Err(error("original escrow already reserved"));
        }
        let mode = if prior {
            Mode::Held
        } else if offline {
            Mode::LegacyReplay
        } else {
            Mode::Fresh
        };
        self.hold.prepare(root, mode).and_then(|p| p.commit()).map_err(error)?;
        if !prior {
            write_new_json(&self.path, &self.seal)?;
        }
        self.hold.verify(root).map_err(error)?;
        Ok(prior)
    }

    pub(super) fn require(&self) -> CliResult {
        if !self.recorded()? {
            return Err(error("original escrow not protected; inspect the intent and run protect-inputs"));
        }
        Ok(())
    }

    // Only the verified signed original can advance to the ordinary handoff.
    // A missing protective hold is never recreated by this transition.
    pub(super) fn attach_signed(&self, root: &Path, path: &Path, binding: Hash64) -> CliResult {
        self.require()?;
        self.hold.verify(root).map_err(error)?;
        match read::<Hash64>(path, 4096)? {
            None => write_new_json(path, &binding),
            Some(old) if old == binding => Ok(()),
            _ => Err(error("signed escrow differs from prior handoff intent")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_input_reservations::shared;

    #[test]
    fn unsigned_lock_reserves_escrow_across_homes_but_never_authorizes_handoff() {
        let tmp = tempfile::tempdir().unwrap();
        let [dir, root, other, book] = ["journal", "a", "b", "book"].map(|name| tmp.path().join(name));
        private_directory(&dir).unwrap();
        let h = Hash64::from_u64_word;
        let source = |id| Source::new(&dir, h(1), h(2), h(3), h(id)).unwrap();
        let escrow = source(4);
        let handoff = dir.join("handoff");
        assert!(escrow.attach_signed(&root, &handoff, h(7)).is_err());
        assert!(!escrow.reserve(&root, true).unwrap());
        assert!(source(4).reserve(&root, true).unwrap());
        assert!(source(4).reserve(&root, false).is_err());
        assert!(source(5).recorded().is_err());
        assert!(Source::absent(&dir, h(2)).is_err());
        assert!(!handoff.exists());
        let id = shared::initialize(&book, 2).unwrap().book;
        assert!(!shared::enroll(&root, &book, id, 0, |_| Ok(vec![])).unwrap());
        assert!(shared::enroll(&other, &book, id, 1, |_| Ok(vec![])).unwrap());
        let occupied = client_hold(h(1), &dir, "other-payment", h(8), h(9), [escrow.point]).unwrap();
        assert!(occupied.prepare(&other, Mode::Fresh).is_err());
        assert!(source(4).reserve(&other, true).is_err());
        assert!(source(4).reserve(&root, true).unwrap());
        assert!(!handoff.exists());
    }

    #[test]
    fn escrow_signature_transition_never_recreates_a_lost_source_or_overwrites_another_original() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("journal");
        let root = tmp.path().join("book");
        private_directory(&dir).unwrap();
        let h = Hash64::from_u64_word;
        let escrow = Source::new(&dir, h(1), h(2), h(3), h(4)).unwrap();
        let handoff = dir.join("handoff");
        assert!(!escrow.reserve(&root, false).unwrap());
        escrow.attach_signed(&root, &handoff, h(5)).unwrap();
        escrow.attach_signed(&root, &handoff, h(5)).unwrap();
        assert!(escrow.attach_signed(&root, &handoff, h(6)).is_err());
        std::fs::rename(&root, tmp.path().join("lost")).unwrap();
        assert!(escrow.attach_signed(&root, &handoff, h(5)).is_err());
        assert!(escrow.reserve(&root, true).is_err());
    }
}
