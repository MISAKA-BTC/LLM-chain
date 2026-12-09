//! Signed registration transport to the selected node's configured EXEC producer.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubmitPaidExecDraftRequest {
    pub genesis: RpcHash,
    pub pinned_block: RpcHash,
    pub source_parent: RpcHash,
    pub candidate_daa: u64,
    pub close: RpcTransaction,
    pub program: RpcTransaction,
}

impl Serializer for SubmitPaidExecDraftRequest {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        store!(u16, &1, writer)?;
        store!(RpcHash, &self.genesis, writer)?;
        store!(RpcHash, &self.pinned_block, writer)?;
        store!(RpcHash, &self.source_parent, writer)?;
        store!(u64, &self.candidate_daa, writer)?;
        serialize!(RpcTransaction, &self.close, writer)?;
        serialize!(RpcTransaction, &self.program, writer)?;
        Ok(())
    }
}

impl Deserializer for SubmitPaidExecDraftRequest {
    fn deserialize<R: std::io::Read>(reader: &mut R) -> std::io::Result<Self> {
        if load!(u16, reader)? != 1 {
            return Err(std::io::Error::other("unsupported paid EXEC draft request version"));
        }
        Ok(Self {
            genesis: load!(RpcHash, reader)?,
            pinned_block: load!(RpcHash, reader)?,
            source_parent: load!(RpcHash, reader)?,
            candidate_daa: load!(u64, reader)?,
            close: deserialize!(RpcTransaction, reader)?,
            program: deserialize!(RpcTransaction, reader)?,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitPaidExecDraftResponse {
    pub registration_key: RpcHash,
    pub slot: u64,
}

impl Serializer for SubmitPaidExecDraftResponse {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        store!(u16, &1, writer)?;
        store!(RpcHash, &self.registration_key, writer)?;
        store!(u64, &self.slot, writer)?;
        Ok(())
    }
}

impl Deserializer for SubmitPaidExecDraftResponse {
    fn deserialize<R: std::io::Read>(reader: &mut R) -> std::io::Result<Self> {
        if load!(u16, reader)? != 1 {
            return Err(std::io::Error::other("unsupported paid EXEC draft response version"));
        }
        Ok(Self { registration_key: load!(RpcHash, reader)?, slot: load!(u64, reader)? })
    }
}

