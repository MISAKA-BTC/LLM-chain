//! Model-side parameter access for Court preparation. A standalone preparation process needs
//! the program and a bounded read buffer, without binding every tensor for inference.
use crate::{
    TirPlan,
    node::{
        TirArtifactV1,
        decoder_spec::DecoderSpec,
        inventory::TirByteSourceV1,
        residency::{InstanceBytes, TirWeightFileV1, authenticate_instance},
    },
};
use kaspa_consensus_core::{Hash64, palw_artifact::PalwArtifactMerkleFrontierV1};
use misaka_palw_tir_artifact::{PALW_TIR_MAX_HEADER_BYTES_V1, PalwTirContainerV1, open_artifact_file};
use std::path::Path;

pub trait CourtModel: TirByteSourceV1 + Sync {
    fn plan(&self) -> &TirPlan;
    fn program_bytes(&self) -> &[u8];
    fn descriptor(&self, limit: u32, eos: Option<u32>) -> Result<DecoderSpec, String>;
    fn check_weights_unmodified(&self) -> Result<(), String>;
}

impl CourtModel for TirArtifactV1 {
    fn plan(&self) -> &TirPlan {
        self.plan()
    }
    fn program_bytes(&self) -> &[u8] {
        &self.header().program
    }
    fn descriptor(&self, limit: u32, eos: Option<u32>) -> Result<DecoderSpec, String> {
        if self.composite_ref().is_some() {
            return Err("expected a single weight inventory".into());
        }
        DecoderSpec::from_artifact(self, limit, eos)
    }
    fn check_weights_unmodified(&self) -> Result<(), String> {
        self.check_weights_unmodified()
    }
}

pub(super) fn scan_parameters(model: &impl CourtModel, leaf: &mut dyn FnMut(Hash64)) -> Result<(), String> {
    let mut tile = vec![0u8; 64 << 10];
    let read = |j, l, start, buf: &mut [u8]| model.read_bytes(j, l, start, buf);
    for (j, l) in model.plan().param_instances_in_order() {
        authenticate_instance(
            &model.plan().program,
            j,
            l,
            InstanceBytes::Paged { tile: &mut tile, read: &read },
            &|| Ok(()),
            leaf,
            &mut |_, _| {},
        )?;
    }
    Ok(())
}

pub struct CourtWeightFile {
    file: TirWeightFileV1,
    container: PalwTirContainerV1,
    plan: TirPlan,
}

impl CourtWeightFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = open_artifact_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let weights = TirWeightFileV1::from_file(path, file.try_clone().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let container =
            PalwTirContainerV1::read_bounded(path, file, u64::MAX, PALW_TIR_MAX_HEADER_BYTES_V1).map_err(|e| e.to_string())?;
        let plan = TirPlan::compile(&container.program).map_err(|e| e.to_string())?;
        weights.check_unmodified()?;
        Ok(Self { file: weights, container, plan })
    }
}

impl TirByteSourceV1 for CourtWeightFile {
    fn read_bytes(&self, param: u16, layer: Option<u16>, at: u64, buf: &mut [u8]) -> Result<(), String> {
        let (offset, length) = self.container.locate(param, layer).ok_or("missing weight tensor")?;
        if at.checked_add(buf.len() as u64).is_none_or(|end| end > length) {
            return Err("read outside weight tensor".into());
        }
        self.file.read_at(offset + at, buf)
    }
}

impl CourtModel for CourtWeightFile {
    fn plan(&self) -> &TirPlan {
        &self.plan
    }
    fn program_bytes(&self) -> &[u8] {
        &self.container.header.program
    }
    fn descriptor(&self, limit: u32, eos: Option<u32>) -> Result<DecoderSpec, String> {
        DecoderSpec::from_inventory(&self.plan, &self.container.header, limit, eos, || {
            let mut frontier = PalwArtifactMerkleFrontierV1::new();
            scan_parameters(self, &mut |hash| frontier.push(hash))?;
            self.check_weights_unmodified()?;
            Ok((
                frontier.root().ok_or("empty parameter inventory")?,
                u32::try_from(frontier.leaf_count()).map_err(|_| "inventory leaf count")?,
            ))
        })
    }
    fn check_weights_unmodified(&self) -> Result<(), String> {
        self.file.check_unmodified()
    }
}
