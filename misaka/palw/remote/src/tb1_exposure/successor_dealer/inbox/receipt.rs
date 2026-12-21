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
        Err(e) if e.kind() == io::ErrorKind::NotFound => pin.read(storage),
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
                        && pin.read(storage)? != value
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let save_received =
            |bytes: &[u8]| save_inner(&record, &key, bytes, decode_fields::<2>(bytes)?, true);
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
