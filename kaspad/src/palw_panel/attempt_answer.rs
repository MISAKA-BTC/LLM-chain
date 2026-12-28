//! Inputs for an attempt seat's committed output-ID check.
use std::path::PathBuf;

pub(super) fn find_ids(
    pooled: &[Vec<u8>],
    [own_capture, own_answer, foreign_capture, foreign_answer, replay]: [PathBuf; 5],
    mut verify: impl FnMut(&[u8]) -> Option<Vec<u32>>,
) -> Option<Vec<u32>> {
    if let Some(ids) = pooled.iter().find_map(|bytes| verify(bytes)) {
        return Some(ids);
    }
    // A verified answer suffices. Open larger captures only if the compact
    // envelopes are absent, unreadable, or fail the signed output check.
    [own_answer, foreign_answer, own_capture, foreign_capture, replay]
        .into_iter()
        .filter_map(|path| crate::palw_retention::read_retained(path).ok())
        .find_map(|bytes| verify(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_answer_precedes_capture_and_invalid_answers_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["own.material", "own.answer", "foreign.material", "foreign.answer", "foreign.replay"]
            .map(|name| dir.path().join(name));
        std::fs::write(&paths[0], b"capture").unwrap();
        std::fs::write(&paths[1], b"bad").unwrap();
        std::fs::write(&paths[3], b"answer").unwrap();
        for expected in [b"answer".as_slice(), b"capture".as_slice()] {
            let mut attempted = Vec::new();
            let ids = find_ids(&[], paths.clone(), |bytes| {
                attempted.push(bytes.to_vec());
                (bytes == expected).then(|| vec![7])
            });
            assert_eq!(ids, Some(vec![7]));
            let mut order = vec![b"bad".to_vec(), b"answer".to_vec()];
            if expected == b"capture" {
                order.push(b"capture".to_vec());
            }
            assert_eq!(attempted, order);
        }
    }
}
