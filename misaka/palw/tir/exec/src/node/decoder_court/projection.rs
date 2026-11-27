//! Recompute one vocabulary logit from a committed post-block activation and the
//! authenticated parameter pieces reached by that output's TIR dependency graph.
use super::{Params, Reader, missing, prepare_parameters, with_parameters};
use crate::node::{TirArtifactV1, decoder_spec::DecoderSpec, decoder_work::greedy::DecisionLogits};
use misaka_palw_tir::{
    Dim, TirProgramV1,
    demand::{DemandContext, DemandLimits, DemandRequest, DemandTarget, eval_demanded},
};

pub const MAX_INPUT_TILES: usize = 64;

pub struct ProjectionRequest {
    pub spec: [u8; 64],
    pub attempt: [u8; 32],
    pub ticket: [u8; 32],
    pub position: u32,
    pub token: u32,
}

struct Layout {
    info: misaka_palw_tir::validate::ProgramInfo,
    input: DecisionLogits,
    output: DecisionLogits,
    node: u16,
    width: u32,
}

impl Layout {
    fn resolve(p: &TirProgramV1, spec: &[u8; 64], position: u32) -> Result<Self, String> {
        let info = misaka_palw_tir::validate::validate(p).map_err(|e| e.to_string())?;
        let output = DecisionLogits::for_node(spec, position, p, &info, p.logits)?;
        let body = &p.blocks[p.schedule.post as usize];
        let (node, op) = body.nodes[..p.logits as usize]
            .iter()
            .enumerate()
            .rev()
            .find(|(_, n)| n.commit)
            .ok_or("projection has no preceding committed activation")?;
        let [Dim::Fixed(width)] = op.out.shape.as_slice() else {
            return Err("projection input must be a fixed vector".into());
        };
        if *width == 0 || width.div_ceil(64) as usize > MAX_INPUT_TILES {
            return Err("projection activation exceeds Court budget".into());
        }
        let input = DecisionLogits::for_node(spec, position, p, &info, node as u16)?;
        Ok(Self { info, input, output, node: node as u16, width: *width })
    }

    fn evaluate(&self, p: &TirProgramV1, q: &ProjectionRequest, inputs: &[Vec<u8>], read: &mut Reader<'_>) -> Result<i128, String> {
        self.output.index(q.token)?;
        if inputs.len() != self.width.div_ceil(64) as usize {
            return Err("incorrect number of projection activation openings".into());
        }
        let mut activation = Vec::with_capacity(self.width as usize);
        for (i, evidence) in inputs.iter().enumerate() {
            activation.extend(self.input.values(&q.attempt, &q.ticket, i as u32 * 64, evidence)?);
        }
        let ctx = DemandContext {
            pos: q.position,
            occurrence: u16::try_from(p.schedule.layers.len() + 1).map_err(|_| "post occurrence overflow")?,
        };
        let mut source = Params {
            input: None,
            read,
            node_value: |c, n, i: usize| {
                if c != ctx || n != self.node {
                    return Err(missing());
                }
                activation.get(i).copied().ok_or_else(missing)
            },
        };
        let lane = [q.token as usize];
        let request = DemandRequest { target: DemandTarget::Node { ctx, node: p.logits }, elements: &lane };
        let (result, _) = eval_demanded(p, &self.info, &request, &mut source, &DemandLimits { max_elements: 65536, max_terms: 16384 })
            .map_err(|e| e.to_string())?;
        Ok(result[0])
    }
}

/// Ordered activation indices followed by the one output tile.
pub fn indices(program: &[u8], spec: &[u8; 64], position: u32, token: u32) -> Result<Vec<u32>, String> {
    let p = DecisionLogits::program(spec, program)?;
    let layout = Layout::resolve(&p, spec, position)?;
    let mut indices = (0..layout.width).step_by(64).map(|lane| layout.input.index(lane)).collect::<Result<Vec<_>, _>>()?;
    indices.push(layout.output.index(token)?);
    Ok(indices)
}

pub fn prepare(
    model: &TirArtifactV1,
    limit: u32,
    eos: Option<u32>,
    frame: &[u8],
    q: &ProjectionRequest,
    inputs: &[Vec<u8>],
) -> Result<Vec<u8>, String> {
    let base = DecoderSpec::from_artifact(model, limit, eos)?;
    DecoderSpec::from_hex64_preimages(&q.spec, &base.encode(), frame)?;
    prepare_parameters(model, limit, eos, frame, b"PALWPRJ1", |p, read| {
        Layout::resolve(p, &q.spec, q.position)?.evaluate(p, q, inputs, read).map(|_| ())
    })
}

pub fn check(params: &[u8], q: &ProjectionRequest, inputs: &[Vec<u8>], output: &[u8]) -> Result<(i128, i128), String> {
    with_parameters(&q.spec, params, b"PALWPRJ1", |p, read| {
        let layout = Layout::resolve(p, &q.spec, q.position)?;
        let computed = layout.evaluate(p, q, inputs, read)?;
        let values = layout.output.values(&q.attempt, &q.ticket, q.token, output)?;
        Ok((computed, values[(q.token % 64) as usize]))
    })
}
