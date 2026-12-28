//! Local progress only. No packet, reservation, fee approval, retry, or
//! branch evidence can be recovered from this cursor. Protected close and
//! ROLE checks run before the ordinary rotation on every poll.
use super::{Hash64, Path, bounded_packet, invalid, io};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::palw_state_v2::minimal_review_fee::FeeScanPosition;
use std::{fs, io::Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, BorshSerialize, BorshDeserialize)]
pub(super) enum Lane {
    #[default]
    Lease,
    Group,
    Payment,
    Review,
    Cycle,
    Job,
    Named,
}

/// A shortfall may advance the ordinary Job visit after an idle Group
/// turn. It never increases the number of attempts or changes the cursor.
#[derive(Default)]
pub(super) struct JobTurn(bool);
impl JobTurn {
    pub(super) fn take(&mut self, eligible: bool) -> bool {
        eligible && !std::mem::replace(&mut self.0, true)
    }
}

impl Lane {
    fn next(self) -> Self {
        match self {
            Self::Lease => Self::Group,
            Self::Group => Self::Payment,
            Self::Payment => Self::Review,
            Self::Review => Self::Cycle,
            Self::Cycle => Self::Job,
            Self::Job => Self::Named,
            Self::Named => Self::Lease,
        }
    }

    /// At most one visit per class. An error ends this poll, even if a
    /// reservation may already have been written. Next poll reopens every
    /// financial guard, starting with a different class.
    pub(super) fn run<T>(&mut self, mut visit: impl FnMut(Self) -> io::Result<Option<T>>) -> io::Result<Option<T>> {
        let first = *self;
        loop {
            let current = *self;
            *self = current.next();
            if let Some(tx) = visit(current)? {
                return Ok(Some(tx));
            }
            if *self == first {
                return Ok(None);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Position {
    pub(super) lane: Lane,
    pub(super) payment: Option<FeeScanPosition>,
    named: u32,
}

pub(super) struct Progress {
    plan: Hash64,
    saved: Position,
    pub(super) position: Position,
}

fn path(root: &Path, plan: Hash64) -> std::path::PathBuf {
    root.join(format!("resident-funding-turns-{plan}.cursor"))
}

impl Progress {
    pub(super) fn open(root: &Path, plan: Hash64, rows: usize) -> io::Result<Self> {
        let mut position = Position::default();
        let location = path(root, plan);
        if let Some(raw) = bounded_packet(&location, 256)?
            && let Ok((1u8, id, prior)) = borsh::from_slice::<(u8, Hash64, Position)>(&raw)
            && id == plan
            && (prior.named as usize) < rows.max(1)
        {
            position = prior;
        }
        Ok(Self { plan, saved: position, position })
    }

    pub(super) fn named(&self) -> usize {
        self.position.named as usize
    }

    pub(super) fn save(&mut self, root: &Path, next: usize) -> io::Result<()> {
        self.position.named = u32::try_from(next).map_err(|_| invalid("fee cursor exceeds the local index"))?;
        if self.position == self.saved {
            return Ok(());
        }
        let location = path(root, self.plan);
        match fs::symlink_metadata(&location) {
            Ok(m) if !m.is_file() => return Err(invalid("invalid funding cursor path")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        let raw = borsh::to_vec(&(1u8, self.plan, self.position))?;
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(&raw)?;
        file.as_file().sync_all()?;
        file.persist(location).map_err(|e| e.error)?;
        fs::File::open(root)?.sync_all()?;
        self.saved = self.position;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_lease_payment_and_cycle_do_not_starve_follow_on_job_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let plan = Hash64::from_u64_word(10);
        let mut visited = vec![];
        for turn in 0..6 {
            let mut p = Progress::open(dir.path(), plan, 3).unwrap();
            assert_eq!(p.named(), turn % 3);
            let mut groups = 0;
            let tx = p
                .position
                .lane
                .run(|lane| {
                    if lane == Lane::Group {
                        groups += 1;
                        return Ok(None);
                    }
                    Ok(Some(lane))
                })
                .unwrap()
                .unwrap();
            assert!(groups <= 1);
            visited.push(tx);
            p.save(dir.path(), (turn + 1) % 3).unwrap();
        }
        assert_eq!(visited, [Lane::Lease, Lane::Payment, Lane::Review, Lane::Cycle, Lane::Job, Lane::Named]);
    }

    #[test]
    fn failure_preserves_the_original_error_and_ends_the_current_poll() {
        let mut first = Lane::Review;
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData] {
            let start = first;
            let e = first
                .run::<()>(|lane| {
                    assert_eq!(lane, start);
                    Err(kind.into())
                })
                .unwrap_err();
            assert_eq!(e.kind(), kind);
            assert_eq!(first, start.next());
        }
        let mut pass = vec![];
        assert_eq!(
            first
                .run::<()>(|lane| {
                    pass.push(lane);
                    Ok(None)
                })
                .unwrap(),
            None
        );
        assert_eq!(pass, [Lane::Job, Lane::Named, Lane::Lease, Lane::Group, Lane::Payment, Lane::Review, Lane::Cycle]);
        assert_eq!(first, Lane::Job);
    }

    #[test]
    fn a_saved_error_turn_survives_restart_and_cannot_replace_a_signed_journal() {
        let dir = tempfile::tempdir().unwrap();
        let plan = Hash64::from_u64_word(17);
        let mut first = Progress::open(dir.path(), plan, 1).unwrap();
        let failure = first.position.lane.run::<()>(|_| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(failure.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        first.save(dir.path(), 0).unwrap();
        let mut next = Progress::open(dir.path(), plan, 1).unwrap();
        assert_eq!(next.position.lane, Lane::Group);
        let journal = dir.path().join("original");
        fs::write(&journal, b"reserved").unwrap();
        let cursor = path(dir.path(), plan);
        fs::remove_file(&cursor).unwrap();
        std::os::unix::fs::symlink(&journal, &cursor).unwrap();
        next.position.lane = Lane::Review;
        assert!(next.save(dir.path(), 0).is_err());
        assert!(Progress::open(dir.path(), plan, 1).is_err());
        assert_eq!(fs::read(journal).unwrap(), b"reserved");
    }

    #[test]
    fn stale_or_corrupt_hint_cannot_invent_a_valid_position() {
        let dir = tempfile::tempdir().unwrap();
        let plan = Hash64::from_u64_word(11);
        let cursor = path(dir.path(), plan);
        let mut p = Progress::open(dir.path(), plan, 4).unwrap();
        p.position.lane = Lane::Job;
        p.save(dir.path(), 3).unwrap();
        assert_eq!(Progress::open(dir.path(), plan, 2).unwrap().position, Position::default());
        let other = Hash64::from_u64_word(13);
        fs::copy(&cursor, path(dir.path(), other)).unwrap();
        assert_eq!(Progress::open(dir.path(), other, 4).unwrap().position, Position::default());
        fs::write(&cursor, [1, 2]).unwrap();
        assert_eq!(Progress::open(dir.path(), plan, 4).unwrap().position, Position::default());
    }
}

#[test]
fn idle_group_can_advance_but_never_repeat_or_starve_a_funded_job_turn() {
    for start in [Lane::Lease, Lane::Group, Lane::Payment, Lane::Review, Lane::Cycle, Lane::Job, Lane::Named] {
        for request in [true, false] {
            let mut lane = start;
            let mut visit = JobTurn::default();
            let mut calls = Vec::new();
            lane.run::<()>(|at| {
                if (at == Lane::Group && visit.take(request)) || (at == Lane::Job && visit.take(true)) {
                    calls.push(at);
                }
                Ok(None)
            }).unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(lane, start);
            if !request { assert_eq!(calls, [Lane::Job]); }
        }
    }
    let mut lane = Lane::Group;
    let mut visit = JobTurn::default();
    assert_eq!(lane.run(|at| Ok((at == Lane::Group && visit.take(true)).then_some(at))).unwrap(), Some(Lane::Group));
    assert_eq!(lane, Lane::Payment);
}
