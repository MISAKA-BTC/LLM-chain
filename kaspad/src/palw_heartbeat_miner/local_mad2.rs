//! Operator-local, selected-parent-pinned input from paid_hex64::propose.
//! Opt in on one testnet-12 heartbeat miner by setting MISAKA_T12_HEARTBEAT_MAD2_PACKET
//! to a path in an operator-owned directory. Atomically install the proposal command's
//! complete JSON at that .json path. This is permission to mine that exact signed pair
//! at the named parent. Remove it to withdraw the request. Replacing a stale request
//! requires a fresh, authorized packet. The adjacent .submitted-child file tracks the
//! mined child across restarts; its acceptance is checked against the native store.
use borsh::BorshDeserialize;
use kaspa_consensus_core::{
    BlockHash, Hash64,
    block::BlockTemplate,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    hashing::tx::hash,
    palw_tb1::mad2_admission::{AdmissionProposal, PROPOSAL_TAG, registration::HEX64_TAG},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use serde::Deserialize;
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Packet {
    selected_parent: BlockHash,
    proposal_id: Hash64,
    descriptor: Hash64,
    generation: u64,
    deadline_exclusive: u64,
    commitment: Hash64,
    transactions: [kaspa_rpc_core::RpcTransaction; 2],
}

pub(super) struct LocalMad2 {
    pub parent: BlockHash,
    pub deadline: u64,
    commitment: Hash64,
    pub transactions: [Transaction; 2],
}

impl LocalMad2 {
    pub fn read(path: &Path) -> io::Result<Option<Self>> {
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            return Err(io::Error::other("MAD2 packet must use a .json path"));
        }
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        const MAX_BYTES: u64 = 1 << 20;
        if !metadata.is_file() || metadata.len() > MAX_BYTES {
            return Err(io::Error::other("invalid local MAD2 packet file"));
        }
        let mut bytes = Vec::new();
        fs::File::open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::other("oversized local MAD2 packet"));
        }
        let packet: Packet = serde_json::from_slice(&bytes)?;
        let [first, second] = packet.transactions;
        let first = Transaction::try_from(first).map_err(|e| io::Error::other(e.to_string()))?;
        let second = Transaction::try_from(second).map_err(|e| io::Error::other(e.to_string()))?;
        let body = first.payload.strip_prefix(PROPOSAL_TAG).ok_or_else(|| io::Error::other("missing paid MAD2 proposal"))?;
        let proposal = AdmissionProposal::try_from_slice(body)?;
        if first.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || second.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || !second.payload.starts_with(HEX64_TAG)
            || first.inputs.len() != 1
            || second.inputs.len() != 1
            || first.inputs[0].previous_outpoint == second.inputs[0].previous_outpoint
            || proposal.proposal_id != packet.proposal_id
            || proposal.descriptor != packet.descriptor
            || proposal.generation != packet.generation
            || proposal.deadline_exclusive != packet.deadline_exclusive
        {
            return Err(io::Error::other("paid MAD2 packet differs from signed proposal or disclosure"));
        }
        Ok(Some(Self {
            parent: packet.selected_parent,
            deadline: packet.deadline_exclusive,
            commitment: packet.commitment,
            transactions: [first, second],
        }))
    }

    pub(super) fn overlaps(&self, body: &[Transaction]) -> bool {
        self.transactions.iter().any(|expected| body.iter().any(|tx| tx.id() == expected.id()))
    }

    fn exact_pair(&self, body: &[Transaction]) -> bool {
        body.len() == 2
            && self.transactions.iter().all(|expected| body.iter().any(|tx| tx.id() == expected.id() && hash(tx) == hash(expected)))
    }

    pub fn matches(&self, template: &BlockTemplate) -> bool {
        let Some((coinbase, body)) = template.block.transactions.split_first() else { return false };
        coinbase.is_coinbase()
            && self.matches_admission(
                template.selected_parent_hash,
                template.block.header.daa_score,
                coinbase_payload_extra_data(&coinbase.payload).and_then(palw_coinbase_marker),
                body,
            )
    }

    fn matches_admission(&self, parent: BlockHash, daa: u64, marker: Option<[u8; 64]>, body: &[Transaction]) -> bool {
        self.parent == parent && daa < self.deadline && marker == Some(self.commitment.as_bytes()) && self.exact_pair(body)
    }
}

impl super::PalwHeartbeatMinerService {
    pub(super) async fn local_mad2_candidate(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        ordinary: &BlockTemplate,
        miner_data: kaspa_consensus_core::coinbase::MinerData,
    ) -> Result<Option<(BlockTemplate, u64)>, String> {
        let Some(path) = self.local_mad2_path.as_deref() else { return Ok(None) };
        #[cfg(feature = "private-integration-clock")]
        if self.historical_permit_path.is_some() {
            return Ok(None);
        }
        // Leave already selected traffic (including time-sensitive Court duties) in place.
        let Some(packet) = LocalMad2::read(path).map_err(|e| e.to_string())? else { return Ok(None) };
        if ordinary.block.transactions.iter().skip(1).any(|tx| !packet.overlaps(std::slice::from_ref(tx))) {
            return Ok(None);
        }
        if packet.parent != ordinary.selected_parent_hash || ordinary.block.header.daa_score >= packet.deadline {
            return Ok(None);
        }
        if let Some(child) = super::submitted_child::read(path, packet.parent.as_bytes()).map_err(|e| e.to_string())?
            && session
                .async_get_block_status(BlockHash::from_bytes(child))
                .await
                .is_some_and(|status| status.is_utxo_valid_or_pending())
        {
            return Ok(None);
        }
        let candidate = self
            .mining_manager
            .clone()
            .build_local_mad2_template(session, miner_data, packet.transactions.clone())
            .await
            .map_err(|e| e.to_string())?;
        let (candidate, earliest) = session.heartbeat_adapt_block_template(candidate).map_err(|e| e.to_string())?;
        if !packet.matches(&candidate) {
            return Err("signed pair, parent, deadline or native coinbase admission marker mismatch".into());
        }
        Ok(Some((candidate, earliest)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{constants::TX_VERSION, tx::TransactionInput};

    fn carrier(tag: &[u8]) -> Transaction {
        Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, tag.to_vec())
    }

    #[test]
    fn partial_duplicate_and_changed_signed_bytes_cannot_match() {
        let mut proposal = carrier(PROPOSAL_TAG);
        proposal.inputs.push(TransactionInput::new(Default::default(), vec![1], 0, 0));
        proposal.finalize();
        let disclosure = carrier(HEX64_TAG);
        let packet = LocalMad2 {
            parent: Hash64::default(),
            deadline: 7,
            commitment: Hash64::default(),
            transactions: [proposal.clone(), disclosure.clone()],
        };
        let ordered = [disclosure.clone(), proposal.clone()];
        let marker = Some(packet.commitment.as_bytes());
        assert!(packet.matches_admission(packet.parent, 6, marker, &ordered));
        assert!(!packet.matches_admission(Hash64::from_bytes([1; 64]), 6, marker, &ordered));
        assert!(!packet.matches_admission(packet.parent, 7, marker, &ordered));
        assert!(!packet.matches_admission(packet.parent, 6, None, &ordered));
        assert!(!packet.matches_admission(packet.parent, 6, Some([1; 64]), &ordered));
        assert!(packet.overlaps(std::slice::from_ref(&proposal)));
        assert!(!packet.exact_pair(std::slice::from_ref(&proposal)));
        assert!(!packet.exact_pair(&[proposal.clone(), proposal.clone()]));
        proposal.inputs[0].signature_script[0] = 2;
        proposal.finalize();
        assert_eq!(proposal.id(), packet.transactions[0].id());
        assert!(!packet.exact_pair(&[proposal, disclosure]));
    }
}
