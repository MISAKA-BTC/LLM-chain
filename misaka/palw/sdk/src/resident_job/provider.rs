//! Detached provider consent for the existing GC2CRT03 announcement.
//! No new signing, fee or submission authority. Renew the read when
//! the tip, import or connection changes during approval collection.
use super::*;
use kaspa_consensus_core::{
    palw_gc2::court_v3::{
        TAG,
        accepted::{Announcement, Lease},
        upload::Approval,
    },
    palw_state_v2::PalwChainStateV2,
};
use kaspa_wrpc_client::client::ReadSession;

pub struct Proposal {
    tip: Hash64,
    view: PositionPublication,
    session: ReadSession,
    reservation: Hash64,
    announcement: Announcement,
    message: Hash64,
    deadline_ms: u64,
}

fn stale() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "renew the selected Court supply observation")
}

async fn read<T>(
    client: &KaspaRpcClient,
    params: &Params,
    tip: Hash64,
    session: &ReadSession,
    expected: Option<&PositionPublication>,
    project: impl FnOnce(&PalwChainStateV2) -> io::Result<T>,
) -> io::Result<(PositionPublication, T)> {
    let epoch = checked_import(client, params).await?;
    let before = current_job_cut(client, params, tip, epoch).await?.ok_or_else(stale)?;
    if !client.same_read_session(session) || expected.is_some_and(|pin| pin != &before) {
        return Err(stale());
    }
    let state = crate::state_carriage_rpc::fetch_state_carriage_v1(client, params, tip).await.map_err(io::Error::other)?;
    let result = project(&state.state)?;
    let header = selected_header(client, tip).await?;
    if state.committed_root != header.palw_state_root
        || before.selected_daa().is_some_and(|daa| daa != header.daa_score)
        || current_job_cut(client, params, tip, epoch).await?.as_ref() != Some(&before)
        || checked_import(client, params).await? != epoch
        || !client.same_read_session(session)
    {
        return Err(stale());
    }
    Ok((before, result))
}

impl Proposal {
    /// Choose G14 supply or economic publication explicitly. C1 alone
    /// does not supply the first selected position for the latter.
    pub async fn prepare(
        client: &KaspaRpcClient,
        params: &Params,
        tip: Hash64,
        claim: Hash64,
        reservation: Hash64,
        lease: &Lease,
        economic: bool,
    ) -> io::Result<Self> {
        let session = client.begin_observation(&format!("court-supply/{claim}")).ok_or_else(stale)?;
        let (view, (announcement, message, deadline_ms)) =
            read(client, params, tip, &session, None, |state| state.gc2_publication_statement_v3(claim, reservation, lease, economic))
                .await?;
        Ok(Self { tip, view, session, reservation, announcement, message, deadline_ms })
    }

    pub fn statement(&self) -> &Announcement {
        &self.announcement
    }
    pub fn message_and_context(&self) -> (Hash64, &'static [u8]) {
        (self.message, TAG)
    }
    pub fn inclusive_deadline_ms(&self) -> u64 {
        self.deadline_ms
    }

    /// The returned bytes still require the ordinary native fee, selected
    /// acceptance, publication order and original clock checks.
    pub async fn payload(self, client: &KaspaRpcClient, params: &Params, signatures: Vec<Approval>) -> io::Result<Vec<u8>> {
        let (_, payload) = read(client, params, self.tip, &self.session, Some(&self.view), |state| {
            state.gc2_publication_payload_v3(self.reservation, &self.announcement, signatures)
        })
        .await?;
        Ok(payload)
    }
}

use kaspa_consensus_core::palw_gc2::court_v3::{accepted::FilingInputs, upload::Start};

/// A review of the exact whole witness. The deposit and ordinary coin
/// are prospective inputs; acceptance must populate both from live UTXOs.
pub struct Filing<'a> {
    tip: Hash64,
    view: PositionPublication,
    session: ReadSession,
    reservation: Hash64,
    start: &'a Start,
    witness: &'a [u8],
    inputs: FilingInputs<'a>,
    message: Hash64,
    deadline_ms: u64,
}

impl<'a> Filing<'a> {
    pub async fn prepare(
        client: &KaspaRpcClient,
        params: &Params,
        tip: Hash64,
        reservation: Hash64,
        start: &'a Start,
        witness: &'a [u8],
        inputs: FilingInputs<'a>,
    ) -> io::Result<Self> {
        let session = filing_session(client, start)?;
        let (view, (message, deadline_ms)) = read(client, params, tip, &session, None, |state| {
            let statement = state.gc2_filing_statement_v3(reservation, start, witness, inputs)?;
            if params.palw_tb1_carriage.as_ref().is_some_and(|r| r.reserved_control()) {
                state.gc2_confirm_local_filing_v3(reservation, start, witness)?;
            }
            Ok(statement)
        })
        .await?;
        Ok(Self { tip, view, session, reservation, start, witness, inputs, message, deadline_ms })
    }
    pub fn message_and_context(&self) -> (Hash64, &'static [u8]) {
        (self.message, TAG)
    }
    pub fn inclusive_deadline_ms(&self) -> u64 {
        self.deadline_ms
    }
    pub async fn payload(self, client: &KaspaRpcClient, params: &Params, approvals: Vec<Approval>) -> io::Result<Vec<u8>> {
        let (_, payload) = read(client, params, self.tip, &self.session, Some(&self.view), |state| {
            state.gc2_filing_payload_v3(self.reservation, self.start, self.witness, self.inputs, approvals)
        })
        .await?;
        Ok(payload)
    }
}

fn filing_session(client: &KaspaRpcClient, start: &Start) -> io::Result<ReadSession> {
    client.begin_observation(&format!("court-filing/{}/{}", start.case.violation.claim, start.case.digest)).ok_or_else(stale)
}

/// Call again after each accepted part, including after restart or
/// detach. No local cursor, re-signing of Start or second deposit.
pub async fn continuation(
    client: &KaspaRpcClient,
    params: &Params,
    tip: Hash64,
    reservation: Hash64,
    start: &Start,
    witness: &[u8],
    inputs: FilingInputs<'_>,
) -> io::Result<(Vec<u8>, u64)> {
    let session = filing_session(client, start)?;
    let (_, next) =
        read(client, params, tip, &session, None, |state| state.gc2_continuation_payload_v3(reservation, start, witness, inputs))
            .await?;
    Ok(next)
}
