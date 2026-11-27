//! Stream the QF1 JSON token array before opening model weights.
use kaspa_consensus_core::palw_qf1::{VOCAB, check_capacity};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

pub(super) fn open(path: &Path, limit: u32) -> io::Result<Vec<u32>> {
    read_ids(File::open(path)?, limit)
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn read_ids(mut input: impl Read, limit: u32) -> io::Result<Vec<u32>> {
    check_capacity(1, limit).map_err(invalid)?;
    let mut ids = Vec::new();
    // Between chunks, retain the decoded IDs and the current decimal prefix.
    #[derive(Clone, Copy)]
    enum State {
        Start,
        Token,
        Digits(u32),
        Delimiter,
        End,
    }
    use State::*;
    let mut state = Start;
    let mut buf = [0; 4096];
    loop {
        let count = match input.read(&mut buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            other => other?,
        };
        if count == 0 {
            break;
        }
        for &b in &buf[..count] {
            if let Digits(value) = state {
                if b.is_ascii_digit() {
                    if value == 0 {
                        return Err(invalid("leading zero in QF1 token ID"));
                    }
                    // The previous prefix is less than VOCAB.
                    let next = value * 10 + u32::from(b - b'0');
                    if next >= VOCAB {
                        return Err(invalid("QF1 token ID outside vocabulary"));
                    }
                    state = Digits(next);
                    continue;
                }
                ids.push(value);
                state = Delimiter;
            }
            if matches!(b, b' ' | b'\n' | b'\r' | b'\t') {
                continue;
            }
            state = match (state, b) {
                (Start, b'[') => Token,
                (Token, b'0'..=b'9') => {
                    check_capacity(ids.len() as u32 + 1, limit).map_err(invalid)?;
                    Digits(u32::from(b - b'0'))
                }
                (Delimiter, b',') => Token,
                (Delimiter, b']') => End,
                _ => return Err(invalid("expected a nonempty JSON array of QF1 token IDs")),
            };
        }
    }
    if !matches!(state, End) {
        return Err(invalid("incomplete JSON array of QF1 token IDs"));
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_qf1::CONTEXT;
    use std::io::Cursor;

    #[test]
    fn accepts_full_context_and_stops_on_first_excess_id() {
        for limit in [1, 1024] {
            let max = (CONTEXT - limit + 1) as usize;
            let ids = vec![VOCAB - 1; max];
            let json = serde_json::to_vec(&ids).unwrap();
            assert_eq!(read_ids(json.as_slice(), limit).unwrap(), ids);
            let mut excess = json[..json.len() - 1].to_vec();
            excess.extend_from_slice(b",1");
            excess.extend(std::iter::repeat_n(b' ', 65536));
            let mut reader = Cursor::new(&excess);
            assert!(read_ids(&mut reader, limit).unwrap_err().to_string().contains("context"));
            assert!(reader.position() < excess.len() as u64);
        }
    }

    #[test]
    fn execution_commands_check_prompt_before_opening_artifact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("input.json");
        let missing = dir.path().join("missing-model");
        std::fs::write(&path, b"[151936]").unwrap();
        for trace in [false, true] {
            let err = super::super::replay(&missing, &path, 1, 1, None, trace, Default::default()).unwrap_err();
            assert!(err.to_string().contains("outside vocabulary"));
        }
        let err = super::super::tiles(missing.to_str().unwrap(), "missing-section", Some((path.to_str().unwrap(), 1))).unwrap_err();
        assert!(err.to_string().contains("outside vocabulary"));
    }

    #[test]
    fn matches_json_u32_arrays_for_short_inputs() {
        // Include delimiters, leading zeros and separated digits at every position.
        let alphabet = b"[]01, ";
        for len in 1..=6 {
            for mut index in 0..alphabet.len().pow(len) {
                let mut sample = [0; 6];
                let sample = &mut sample[..len as usize];
                for b in sample.iter_mut() {
                    *b = alphabet[index % alphabet.len()];
                    index /= alphabet.len();
                }
                let expected = serde_json::from_slice::<Vec<u32>>(sample).ok().filter(|ids| !ids.is_empty());
                assert_eq!(read_ids(&sample[..], 1).ok(), expected, "{sample:?}");
            }
        }
    }

    #[test]
    fn checks_json_syntax_vocabulary_and_generation_limit() {
        let mut json = vec![b' '; 4094];
        json.extend_from_slice(b"[151935,\r\n0,\t151643]  ");
        assert_eq!(read_ids(json.as_slice(), 1).unwrap(), [151935, 0, 151643]);
        for bad in ["", "[]", "[1", "[1,]", "[-0]", "[01]", "[1.0]", "[1e0]", "[true]", "[151936]", "[1 2]", "[0][]", "[1]\u{b}"] {
            assert!(read_ids(bad.as_bytes(), 1).is_err(), "{bad:?}");
        }
        for limit in [0, 1025] {
            assert!(read_ids(&b"[1]"[..], limit).is_err());
        }
    }
}
