//! A second name for the same sealed inbound record in the same custody
//! directory. No additional plaintext, network format, or independent key.
//! Covers loss of one directory entry, never corruption or loss of the volume.
use super::*;
use std::fs;

fn retained(record: &Delivery) -> Delivery {
    Delivery {
        path: record.path.with_extension("received"),
        aad: record.aad.clone(),
    }
}

pub(super) fn read<const N: usize>(
    record: &Delivery,
    storage: &[u8; 32],
) -> io::Result<[Tb1Field; N]> {
    let original = record.read::<N>(storage);
    let pin = retained(record);
    match original {
        Err(e) if e.kind() == io::ErrorKind::NotFound => pin.read::<N>(storage),
        Err(e) => Err(e),
        Ok(value) => {
            // Accept a legacy single record. A filesystem restore may also
            // have materialized the two names as separate authenticated files.
            match fs::symlink_metadata(&pin.path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
                Ok(meta) => {
                    let primary = fs::symlink_metadata(&record.path)?;
                    if (meta.dev(), meta.ino()) != (primary.dev(), primary.ino())
                        && pin.read::<N>(storage)? != value
                    {
                        return Err(invalid("conflicting retained common duty receipt"));
                    }
                }
            }
            Ok(value)
        }
    }
}

// Only called while holding the custody directory lock. Both names must
// be durable before the transport may acknowledge the logical delivery.
pub(super) fn link(record: &Delivery) -> io::Result<()> {
    let pin = retained(record);
    match fs::hard_link(&record.path, &pin.path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::hard_link(&pin.path, &record.path),
        Err(e) => Err(e),
    }
}

/// The independent exchange already authenticated its own wire scope.
/// Keep the original associated data and seal. No common assignment or
/// publication right is inferred from an acknowledgement.
pub(super) fn retain_inbound(record: &Delivery, storage: &[u8; 32], body: &[u8], cross: bool) -> io::Result<()> {
    if cross {
        save_inner(record, storage, body, decode_fields::<2>(body)?, SaveMode::IndependentInbound)
    } else {
        save_inner(record, storage, body, decode_fields::<4>(body)?, SaveMode::IndependentInbound)
    }
}

/// The channel authenticates the complete incoming record before this
/// callback and only acknowledges a successful return. Losing the selected
/// view during sync must never erase the original or acknowledge it early.
pub(super) fn accept(
    record: &Delivery,
    storage: &[u8; 32],
    body: &[u8],
    cross: bool,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    current()?;
    if cross {
        save_inner(record, storage, body, decode_fields::<2>(body)?, SaveMode::CommonInbound(&current))?;
    } else {
        save_inner(record, storage, body, decode_fields::<4>(body)?, SaveMode::CommonInbound(&current))?;
    }
    current()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_inbound_confirmation_requires_the_same_encrypted_row_or_cross() {
        let dir = tempfile::tempdir().unwrap();
        let key = [23; 32];
        for (name, cross, len) in [("row", false, 264), ("cross", true, 132)] {
            let record = Delivery { path: dir.path().join(name), aad: name.as_bytes().to_vec() };
            let pin = retained(&record);
            let mut body = vec![0; len];
            retain_inbound(&record, &key, &body, cross).unwrap();
            let original = fs::read(&record.path).unwrap();
            assert_eq!(fs::metadata(&record.path).unwrap().ino(), fs::metadata(&pin.path).unwrap().ino());
            for lost in [&record.path, &pin.path] {
                fs::remove_file(lost).unwrap();
                body[0] = 1;
                assert!(retain_inbound(&record, &key, &body, cross).is_err());
                assert!(!lost.exists());
                body[0] = 0;
                retain_inbound(&record, &key, &body, cross).unwrap();
                assert_eq!(fs::read(lost).unwrap(), original);
            }
            let foreign = Delivery { path: record.path.clone(), aad: b"another-round".to_vec() };
            assert!(retain_inbound(&foreign, &key, &body, cross).is_err());
        }
    }

    #[test]
    fn authenticated_retry_after_view_change_requires_the_same_durable_body() {
        use libcrux_ml_dsa::ml_dsa_87::generate_key_pair;
        use misaka_palw_tb1_channel::{Phase, Record};
        use std::{cell::Cell, os::unix::net::UnixStream, time::Duration};
        let sender = generate_key_pair([31; 32]);
        let receiver = generate_key_pair([32; 32]);
        let dir = tempfile::tempdir().unwrap();
        let row = Delivery {
            path: dir.path().join("row"),
            aad: vec![4; 64],
        };
        let key = [17; 32];
        let attempt = |body: &[u8], fail_at: usize| {
            let (mut a, mut b) = UnixStream::pair().unwrap();
            for socket in [&a, &b] {
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
            }
            let wire = Record::new([7; 64], 0, 0, 1, Phase::Dealer, 0, 1).unwrap();
            std::thread::scope(|scope| {
                let send = scope
                    .spawn(|| wire.send_common(&mut a, &sender, &receiver.verification_key, body));
                let count = Cell::new(0);
                let result =
                    wire.receive_common(&mut b, &receiver, &sender.verification_key, |data| {
                        accept(&row, &key, data, false, || {
                            count.set(count.get() + 1);
                            if count.get() == fail_at {
                                return Err(io::ErrorKind::WouldBlock.into());
                            }
                            Ok(())
                        })
                    });
                drop(b);
                (result.is_ok(), send.join().unwrap().is_ok())
            })
        };
        let body = [0; 264];
        assert_eq!(attempt(&body, 1), (false, false));
        assert!(!row.path.exists());
        assert_eq!(attempt(&body, 2), (false, false));
        assert!(!row.path.with_extension("pending").exists());
        assert!(!row.path.exists());
        assert!(!retained(&row).path.exists());
        assert_eq!(attempt(&body, 3), (false, false));
        assert!(read::<4>(&row, &key).is_ok());
        let original = fs::read(&row.path).unwrap();
        let mut other = body;
        other[20] = 1;
        assert_eq!(attempt(&other, 0), (false, false));
        assert_eq!(attempt(&body, 0), (true, true));
        assert_eq!(fs::read(&row.path).unwrap(), original);
    }

    #[test]
    fn stale_synced_cross_is_not_visible_and_an_existing_original_survives_a_stale_ack() {
        let dir = tempfile::tempdir().unwrap();
        let record = Delivery {
            path: dir.path().join("cross"),
            aad: vec![9; 64],
        };
        let pending = record.path.with_extension("pending");
        let pin = retained(&record);
        let key = [13; 32];
        let body = [0; 132];
        let error = accept(&record, &key, &body, true, || {
            assert!(!record.path.exists() && !pin.path.exists());
            if pending.exists() {
                assert_eq!(fs::metadata(&pending)?.len(), 32 + 132 + 16);
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(!pending.exists() && !record.path.exists() && !pin.path.exists());
        assert_eq!(read::<2>(&record, &key).unwrap_err().kind(), io::ErrorKind::NotFound);

        accept(&record, &key, &body, true, || Ok(())).unwrap();
        let original = fs::read(&record.path).unwrap();
        let checked = std::cell::Cell::new(false);
        let error = accept(&record, &key, &body, true, || {
            assert!(!pending.exists());
            if checked.replace(true) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(fs::read(&record.path).unwrap(), original);
        assert_eq!(fs::read(&pin.path).unwrap(), original);
    }

    #[test]
    fn lost_name_cannot_authorize_different_input_and_retries_repair_either_name() {
        let tmp = tempfile::tempdir().unwrap();
        let record = Delivery {
            path: tmp.path().join("inbound"),
            aad: vec![1, 2, 3],
        };
        let key = [7; 32];
        let body = [0; 132];
        let mut other = body;
        other[0] = 1;
        let save_received = |bytes: &[u8]| accept(&record, &key, bytes, true, || Ok(()));
        let pin = retained(&record);
        assert_eq!(
            read::<2>(&record, &key).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        save(&record, &key, &body, decode_fields::<2>(&body).unwrap()).unwrap();
        assert!(!pin.path.exists());
        assert!(read::<2>(&record, &key).is_ok());
        save_received(&body).unwrap();
        for path in [&record.path, &pin.path] {
            fs::remove_file(path).unwrap();
            assert!(read::<2>(&record, &key).is_ok());
            assert!(read::<2>(&record, &[8; 32]).is_err());
            assert!(save_received(&other).is_err());
            assert!(!path.exists());
            save_received(&body).unwrap();
            assert_eq!(
                fs::metadata(&pin.path).unwrap().ino(),
                fs::metadata(&record.path).unwrap().ino()
            );
        }
        fs::remove_file(&pin.path).unwrap();
        save(&pin, &key, &other, decode_fields::<2>(&other).unwrap()).unwrap();
        assert!(read::<2>(&record, &key).is_err());
        assert!(save_received(&body).is_err());
        fs::remove_file(&pin.path).unwrap();
        std::os::unix::fs::symlink(&record.path, &pin.path).unwrap();
        assert!(read::<2>(&record, &key).is_err());
        assert!(save_received(&body).is_err());
    }
}
