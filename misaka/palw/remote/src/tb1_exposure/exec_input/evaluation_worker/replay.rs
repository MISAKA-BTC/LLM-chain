//! Split the two short selected-state reads from the long child execution.
//! Only the immutable replay body may survive an extension of the selected
//! chain. It is local scratch, never an approval or filing authority.
use super::*;
use kaspa_consensus_core::palw_tb1::panel_reply_carrier::PanelReplayDuty;
use std::{process::Command, sync::Mutex};

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    epoch: u64,
    draw: PanelReplayDuty,
    original: LocalOriginalBody,
    close: Hash64,
    certificate: Hash64,
    slot: u64,
    context: Hash64,
    registration: [u8; 64],
    attempt: [u8; 32],
    tokens: Hash64,
    paths: [PathBuf; 3],
}

struct Request {
    binding: Binding,
    parent: Hash64,
    command: Command,
    _tokens: tempfile::NamedTempFile,
    deadline: Instant,
}

struct Complete {
    binding: Binding,
    parent: Hash64,
    body: LocalOriginalBody,
}

impl Complete {
    fn reusable(&self, binding: &Binding, tip: Hash64, ancestor: impl FnOnce(Hash64, Hash64) -> io::Result<bool>) -> io::Result<bool> {
        Ok(&self.binding == binding && (tip == self.parent || ancestor(self.parent, tip)?))
    }
}

#[derive(Default)]
enum Stage {
    #[default]
    Empty,
    Pending(Box<Request>),
    Complete(Box<Complete>),
}

/// A single holder owns this slot. No ledger snapshot, session or secret
/// key enters the child. On restart the holder reruns an unfinished replay.
#[derive(Default)]
pub struct ResidentReplay {
    stage: Mutex<Stage>,
    pub(super) roster: registration::RosterCache,
}

impl ResidentReplay {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::tb1_exposure::exec_input) fn request(
        &self,
        native: &dyn ConsensusApi,
        input: &DerivedExecInput<'_>,
        tip: Hash64,
        epoch: u64,
        draw: &PanelReplayDuty,
        original: &LocalOriginalBody,
        paths: &Qf1WorkerPaths<'_>,
        deadline: Instant,
    ) -> io::Result<LocalOriginalBody> {
        let binding = Binding {
            epoch,
            draw: draw.clone(),
            original: original.clone(),
            close: input.close,
            certificate: input.certificate,
            slot: input.slot,
            context: input.context_digest,
            registration: input.registration_key,
            attempt: input.attempt,
            tokens: prompt_token_ids_root_v1(input.tokens()).map_err(|_| invalid("invalid evaluation input tokens"))?,
            paths: [paths.executable.to_owned(), paths.model.to_owned(), paths.runtime_config.to_owned()],
        };
        let mut stage = self.stage.try_lock().map_err(|_| io::ErrorKind::WouldBlock)?;
        if let Stage::Complete(saved) = &*stage
            && saved.reusable(&binding, tip, |a, b| native.is_chain_ancestor_of(a, b).map_err(terminal_case::history))?
        {
            return Ok(saved.body.clone());
        }
        *stage = Stage::Empty;
        let mut tokens = tempfile::NamedTempFile::new()?;
        serde_json::to_writer(tokens.as_file_mut(), input.tokens())?;
        let mut command = input.qf1_worker_command(native, paths, tokens.path())?;
        command.arg("--worker-evaluation-body");
        check_audit_view(native, tip, epoch)?;
        *stage = Stage::Pending(Box::new(Request { binding, parent: tip, command, _tokens: tokens, deadline }));
        Err(io::ErrorKind::WouldBlock.into())
    }

    /// Call outside the consensus session, then poll the selected assignment
    /// again. Failures and partial output are never cached.
    pub fn run_pending(&self, cancelled: impl Fn() -> bool) -> io::Result<bool> {
        let mut stage = self.stage.try_lock().map_err(|_| io::ErrorKind::WouldBlock)?;
        if !matches!(*stage, Stage::Pending(_)) {
            return Ok(false);
        }
        let Stage::Pending(request) = std::mem::take(&mut *stage) else { unreachable!() };
        let Request { binding, parent, command, _tokens, deadline } = *request;
        let body = worker::run_until(command, deadline, Some(&cancelled))?;
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        *stage = Stage::Complete(Box::new(Complete { binding, parent, body }));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn complete() -> Complete {
        let body = LocalOriginalBody { counts: [1; 4], roots: [h(2); 4], ticket: [3; 32] };
        let draw = PanelReplayDuty {
            chain: [1; 64],
            original: h(4),
            original_block: h(5),
            certificate: h(6),
            deadline: 21,
            duty: [7; 64],
            selected: vec![h(8)],
        };
        Complete {
            binding: Binding {
                epoch: 1,
                draw,
                original: body.clone(),
                close: h(9),
                certificate: h(10),
                slot: 11,
                context: h(12),
                registration: [13; 64],
                attempt: [14; 32],
                tokens: h(15),
                paths: Default::default(),
            },
            parent: h(16),
            body,
        }
    }

    #[test]
    fn only_extensions_of_the_replay_parent_can_reuse_computation() {
        let c = complete();
        assert!(c.reusable(&c.binding, h(16), |_, _| panic!()).unwrap());
        assert!(c.reusable(&c.binding, h(17), |a, b| Ok((a, b) == (h(16), h(17)))).unwrap());
        assert!(!c.reusable(&c.binding, h(18), |_, _| Ok(false)).unwrap());
        assert!(c.reusable(&c.binding, h(19), |_, _| Err(io::ErrorKind::WouldBlock.into())).is_err());
    }
    #[test]
    fn equal_tip_does_not_override_epoch_or_original_or_seat() {
        let c = complete();
        for id in 0..7 {
            let mut b = c.binding.clone();
            match id {
                0 => b.epoch += 1,
                1 => b.draw.original_block = h(99),
                2 => b.draw.selected[0] = h(99),
                3 => b.draw.deadline += 1,
                4 => b.original.ticket[0] ^= 1,
                5 => b.tokens = h(99),
                _ => b.attempt[0] ^= 1,
            }
            assert!(!c.reusable(&b, c.parent, |_, _| panic!()).unwrap());
        }
    }
    #[test]
    fn cancellation_before_spawn_drops_the_request_and_never_supplies_a_body() {
        let c = complete();
        let request = Request {
            binding: c.binding,
            parent: c.parent,
            command: Command::new("unused-evaluation-child"),
            _tokens: tempfile::NamedTempFile::new().unwrap(),
            deadline: Instant::now() + std::time::Duration::from_secs(10),
        };
        let slot = ResidentReplay { stage: Mutex::new(Stage::Pending(Box::new(request))), ..Default::default() };
        assert_eq!(slot.run_pending(|| true).unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(!slot.run_pending(|| false).unwrap());
    }
}
