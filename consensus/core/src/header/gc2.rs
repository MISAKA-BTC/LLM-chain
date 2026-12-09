//! Versioned GC2 extension. The three fixed commitments are self-contained:
//! hashing and decoding never need an ambient Params/profile resolver.
use super::{GC2_HEADER_EXTENSION_BYTES, GC2_HEADER_VERSION, Gc2HeaderExtension, Header};
use crate::Hash64;
use std::io;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl Gc2HeaderExtension {
    pub const ENCODED_LEN: usize = GC2_HEADER_EXTENSION_BYTES;

    pub fn encoded_len_for_version(version: u16) -> io::Result<usize> {
        match version {
            0..=2 => Ok(0),
            GC2_HEADER_VERSION => Ok(Self::ENCODED_LEN),
            _ => Err(invalid("unsupported block header version")),
        }
    }

    /// Legacy headers must not carry hash-invisible extension data.
    /// The empty-order digest is an actual nonzero digest, never a zero sentinel.
    pub fn check_for_version(&self, version: u16) -> io::Result<()> {
        match version {
            0..=2 if *self == Self::default() => Ok(()),
            0..=2 => Err(invalid("legacy header carries a GC2 extension")),
            GC2_HEADER_VERSION
                if self.contract_id != Hash64::default()
                    && self.security_parent != Hash64::default()
                    && self.ordered_acceptance_root != Hash64::default() =>
            {
                Ok(())
            }
            GC2_HEADER_VERSION => Err(invalid("GC2 header extension contains a zero commitment")),
            _ => Err(invalid("unsupported block header version")),
        }
    }

    /// Canonical fixed-width order; no length or Option discriminator is added.
    pub fn to_bytes(&self) -> [u8; Self::ENCODED_LEN] {
        let mut out = [0; Self::ENCODED_LEN];
        out[..64].copy_from_slice(self.contract_id.as_byte_slice());
        out[64..128].copy_from_slice(self.security_parent.as_byte_slice());
        out[128..].copy_from_slice(self.ordered_acceptance_root.as_byte_slice());
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        let bytes: &[u8; Self::ENCODED_LEN] =
            bytes.try_into().map_err(|_| invalid("GC2 header extension must contain exactly 192 bytes"))?;
        let extension = Self::from_fixed_bytes(bytes);
        extension.check_for_version(GC2_HEADER_VERSION)?;
        Ok(extension)
    }

    fn from_fixed_bytes(bytes: &[u8; Self::ENCODED_LEN]) -> Self {
        let mut contract = [0; 64];
        let mut parent = [0; 64];
        let mut order = [0; 64];
        contract.copy_from_slice(&bytes[..64]);
        parent.copy_from_slice(&bytes[64..128]);
        order.copy_from_slice(&bytes[128..]);
        Self {
            contract_id: Hash64::from_bytes(contract),
            security_parent: Hash64::from_bytes(parent),
            ordered_acceptance_root: Hash64::from_bytes(order),
        }
    }

    pub fn decode_for_version(version: u16, bytes: &[u8]) -> io::Result<Self> {
        match Self::encoded_len_for_version(version)? {
            0 if bytes.is_empty() => Ok(Self::default()),
            0 => Err(invalid("legacy header wire carries a GC2 extension")),
            _ => Self::from_bytes(bytes),
        }
    }

    pub fn encode_for_version(&self, version: u16) -> io::Result<Vec<u8>> {
        self.check_for_version(version)?;
        if Self::encoded_len_for_version(version)? == 0 { Ok(Vec::new()) } else { Ok(self.to_bytes().to_vec()) }
    }
}

impl Header {
    pub fn check_gc2_extension_shape(&self) -> io::Result<()> {
        self.gc2_extension.check_for_version(self.version)
    }

    /// Ingress uses this after restoring every field. Shape validation is not
    /// activation/profile validation, nor proof of an accepted SecurityParent fold.
    pub fn try_finalize(&mut self) -> io::Result<()> {
        self.check_gc2_extension_shape()?;
        self.finalize();
        Ok(())
    }

    pub fn with_gc2_extension(mut self, extension: Gc2HeaderExtension) -> io::Result<Self> {
        self.gc2_extension = extension;
        self.try_finalize()?;
        Ok(self)
    }
}

impl serde::Serialize for Gc2HeaderExtension {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeStruct, SerializeTuple};
        if serializer.is_human_readable() {
            let mut state = serializer.serialize_struct("Gc2HeaderExtension", 3)?;
            state.serialize_field("contractId", &self.contract_id)?;
            state.serialize_field("securityParent", &self.security_parent)?;
            state.serialize_field("orderedAcceptanceRoot", &self.ordered_acceptance_root)?;
            state.end()
        } else {
            // Hash64's ordinary binary serde is length-prefixed. The GC2 suffix
            // instead has exactly 192 raw bytes, including inside bincode rows.
            let mut tuple = serializer.serialize_tuple(Self::ENCODED_LEN)?;
            for byte in self.to_bytes() {
                tuple.serialize_element(&byte)?;
            }
            tuple.end()
        }
    }
}

impl<'de> serde::Deserialize<'de> for Gc2HeaderExtension {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Fields {
                contract_id: Hash64,
                security_parent: Hash64,
                ordered_acceptance_root: Hash64,
            }
            let fields = <Fields as serde::Deserialize>::deserialize(deserializer)?;
            Ok(Self {
                contract_id: fields.contract_id,
                security_parent: fields.security_parent,
                ordered_acceptance_root: fields.ordered_acceptance_root,
            })
        } else {
            struct FixedBytes;
            impl<'de> serde::de::Visitor<'de> for FixedBytes {
                type Value = Gc2HeaderExtension;
                fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                    formatter.write_str("exactly 192 GC2 extension bytes")
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                    let mut bytes = [0; Gc2HeaderExtension::ENCODED_LEN];
                    for (i, byte) in bytes.iter_mut().enumerate() {
                        *byte = seq.next_element()?.ok_or_else(|| serde::de::Error::invalid_length(i, &self))?;
                    }
                    Ok(Gc2HeaderExtension::from_fixed_bytes(&bytes))
                }
            }
            deserializer.deserialize_tuple(Self::ENCODED_LEN, FixedBytes)
        }
    }
}
