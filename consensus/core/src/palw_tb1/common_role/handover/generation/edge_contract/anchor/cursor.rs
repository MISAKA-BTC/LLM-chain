//! Reconstruct the common reservation axis, independently of stored slot
//! offsets. Each carrier's first selected child is one edge after it, so
//! carrier-to-carrier and accepting-child-to-accepting-child distances agree.
use std::io;

type Id = [u8; 64];

pub(super) struct Prior {
    pub carrier: Id,
    pub child: Option<Id>,
    pub base: u64,
}

pub(super) struct Step {
    pub parent: Id,
    pub blue: u64,
    pub daa: u64,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 booking ancestry")
}

/// Walk just one generation. The reader authenticates header identity and
/// selected parent. Strictly decreasing Blue prevents cycles, but never
/// determines distance. Missing history must not reset the ordinal.
pub(super) fn advance(
    prior: Prior,
    current: Id,
    mut read: impl FnMut(Id) -> io::Result<Step>,
) -> io::Result<u64> {
    if prior.carrier == [0; 64] || current == prior.carrier || current == [0; 64]
        || prior.child.is_none() && prior.base != 0
        || prior.child.is_some_and(|id| id == [0; 64] || id == prior.carrier)
    {
        return Err(invalid());
    }
    let mut at = current;
    let mut high = None;
    let mut base = prior.base;
    loop {
        let step = read(at)?;
        if high.is_some_and(|(blue, daa)| step.blue >= blue || step.daa > daa) {
            return Err(invalid());
        }
        if at == prior.carrier {
            return Ok(base);
        }
        if step.parent == at || step.parent == [0; 64] {
            return Err(invalid());
        }
        if step.parent == prior.carrier && prior.child.is_some_and(|child| child != at) {
            return Err(invalid());
        }
        base = base.checked_add(1).ok_or_else(invalid)?;
        high = Some((step.blue, step.daa));
        at = step.parent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: Id) -> io::Result<Step> {
        let (blue, daa) = match id[0] {
            1 => (50, 7),
            2 => (73, 7),
            3 => (74, 9),
            4 => (100, 9),
            _ => return Err(io::ErrorKind::NotFound.into()),
        };
        Ok(Step { parent: [id[0] - 1; 64], blue, daa })
    }

    fn prior() -> Prior {
        Prior { carrier: [1; 64], child: Some([2; 64]), base: 500 }
    }

    #[test]
    fn blue_jumps_and_flat_daa_do_not_move_or_compress_slots() {
        let initial = Prior { child: None, base: 0, ..prior() };
        assert_eq!(advance(initial, [4; 64], step).unwrap(), 3);
        assert_eq!(advance(prior(), [4; 64], step).unwrap(), 503);
        assert!(advance(Prior { child: None, ..prior() }, [4; 64], step).is_err());
        assert!(advance(Prior { base: u64::MAX - 2, ..prior() }, [4; 64], step).is_err());
    }

    #[test]
    fn stale_child_missing_history_or_unordered_path_cannot_restore_a_booking() {
        assert!(advance(Prior { child: Some([9; 64]), ..prior() }, [4; 64], step).is_err());
        assert!(advance(prior(), [1; 64], step).is_err());
        assert_eq!(advance(prior(), [5; 64], step).unwrap_err().kind(), io::ErrorKind::NotFound);
        for fault in 0..3 {
            assert!(advance(prior(), [4; 64], |id| {
                let mut s = step(id)?;
                if id == [3; 64] {
                    match fault {
                        0 => s.parent = [4; 64],
                        1 => s.blue = 100,
                        _ => s.daa = 10,
                    }
                }
                Ok(s)
            }).is_err());
        }
    }
}
