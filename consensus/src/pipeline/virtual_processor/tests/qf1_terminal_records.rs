use kaspa_consensus_core::palw_qf1::{
    TreeRoot,
    readout_chunks::{CHUNK_BYTES, encoded_len, record_count},
    terminal::{END_BYTES, LAST_CHUNK_BYTES},
};

/// Canonical terminal records for a one-token prompt, one-token answer and no tile records.
pub(super) fn single_token_end(roots: [&TreeRoot; 3], readout: &[u8; 64]) -> (Vec<u8>, Vec<u8>) {
    let chunks = record_count(1).unwrap();
    let bytes = encoded_len(1).unwrap();
    let trace_count = u64::from(chunks) + 4;
    let mut chunk = vec![4];
    chunk.extend_from_slice(&((LAST_CHUNK_BYTES - 5) as u32).to_le_bytes());
    chunk.extend_from_slice(&(chunks - 1).to_le_bytes());
    chunk.extend_from_slice(&u64::from(bytes).to_le_bytes());
    chunk.extend_from_slice(&((bytes - (chunks - 1) * CHUNK_BYTES as u32) as u16).to_le_bytes());
    chunk.push(1);
    chunk.extend_from_slice(readout);
    let mut end = vec![5];
    end.extend_from_slice(&((END_BYTES - 5) as u32).to_le_bytes());
    for root in roots {
        end.extend_from_slice(root.digest.as_slice());
    }
    let prompt_len = u32::try_from(roots[0].count()).unwrap();
    for field in [prompt_len, 1, prompt_len] {
        end.extend_from_slice(&field.to_le_bytes());
    }
    end.extend_from_slice(&0u64.to_le_bytes());
    end.extend_from_slice(&1u32.to_le_bytes());
    end.extend_from_slice(&chunks.to_le_bytes());
    end.extend_from_slice(&trace_count.to_le_bytes());
    end.extend_from_slice(readout);
    (chunk, end)
}
