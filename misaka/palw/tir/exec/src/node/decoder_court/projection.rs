//! Check a post-block activation from the final carry or a logit from that activation.
//! Both stages read authenticated vectors and the parameter pieces reached by the pinned TIR graph.
use super::{Params, Reader, missing, prepare_parameters, with_parameters};
use crate::node::{TirArtifactV1, decoder_spec::DecoderSpec, decoder_work::greedy::DecisionLogits};
use misaka_palw_tir::{
    Dim, TirProgramV1,
    demand::{DemandContext, DemandLimits, DemandRequest, DemandTarget, carry_in_node_v1, eval_demanded},
};

pub const MAX_INPUT_TILES: usize = 64;

pub struct ProjectionRequest {
    pub spec: [u8; 64],
    pub attempt: [u8; 32],
    pub ticket: [u8; 32],
    pub position: u32,
    /// Output lane (a vocabulary ID for output projection).
    pub token: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    OutputProjection,
    FinalActivation,
}

impl Stage {
    fn tag(self) -> &'static [u8; 8] {
        match self {
            Self::OutputProjection => b"PALWPRJ1",
            Self::FinalActivation => b"PALWACT1",
        }
    }
}

struct Layout {
    info: misaka_palw_tir::validate::ProgramInfo,
    input: DecisionLogits,
    output: DecisionLogits,
    input_ctx: DemandContext,
    output_ctx: DemandContext,
    input_node: u16,
    output_node: u16,
    width: u32,
}

impl Layout {
    fn resolve(p: &TirProgramV1, spec: &[u8; 64], position: u32, stage: Stage) -> Result<Self, String> {
        let info = misaka_palw_tir::validate::validate(p).map_err(|e| e.to_string())?;

        let body = &p.blocks[p.schedule.post as usize];
        let (activation, _) = body.nodes[..p.logits as usize]
            .iter()
            .enumerate()
            .rev()
            .find(|(_, n)| n.commit)
            .ok_or("projection has no preceding committed activation")?;
        let post = DemandContext {
            pos: position,
            occurrence: u16::try_from(p.schedule.layers.len() + 1).map_err(|_| "post occurrence overflow")?,
        };
        let (input_ctx, input_node, output_node, input_block) = match stage {
            Stage::OutputProjection => (post, activation as u16, p.logits, p.schedule.post),
            Stage::FinalActivation => {
                let (ctx, carry) = carry_in_node_v1(p, post, 0).ok_or("missing final carry")?;
                (ctx, carry, activation as u16, p.schedule.layers.last().copied().unwrap_or(p.schedule.pre))
            }
        };
        let op = &p.blocks[input_block as usize].nodes[input_node as usize];
        let output = DecisionLogits::for_node(spec, position, p, &info, post.occurrence as usize, output_node)?;
        let [Dim::Fixed(width)] = op.out.shape.as_slice() else {
            return Err("projection input must be a fixed vector".into());
        };
        if *width == 0 || width.div_ceil(64) as usize > MAX_INPUT_TILES {
            return Err("projection activation exceeds Court budget".into());
        }
        let input = DecisionLogits::for_node(spec, position, p, &info, input_ctx.occurrence as usize, input_node)?;
        Ok(Self { info, input, output, input_ctx, output_ctx: post, input_node, output_node, width: *width })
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
        let mut source = Params {
            input: None,
            read,
            node_value: |c, n, i: usize| {
                if c != self.input_ctx || n != self.input_node {
                    return Err(missing());
                }
                activation.get(i).copied().ok_or_else(missing)
            },
        };
        let lane = [q.token as usize];
        let request = DemandRequest { target: DemandTarget::Node { ctx: self.output_ctx, node: self.output_node }, elements: &lane };
        let (result, _) = eval_demanded(p, &self.info, &request, &mut source, &DemandLimits { max_elements: 65536, max_terms: 16384 })
            .map_err(|e| e.to_string())?;
        Ok(result[0])
    }
}

impl Stage {
    /// Ordered activation indices followed by the one output tile.
    pub fn indices(self, program: &[u8], spec: &[u8; 64], position: u32, token: u32) -> Result<Vec<u32>, String> {
        let p = DecisionLogits::program(spec, program)?;
        let layout = Layout::resolve(&p, spec, position, self)?;
        let mut indices = (0..layout.width).step_by(64).map(|lane| layout.input.index(lane)).collect::<Result<Vec<_>, _>>()?;
        indices.push(layout.output.index(token)?);
        Ok(indices)
    }

    pub fn prepare(
        self,
        model: &TirArtifactV1,
        limit: u32,
        eos: Option<u32>,
        frame: &[u8],
        q: &ProjectionRequest,
        inputs: &[Vec<u8>],
    ) -> Result<Vec<u8>, String> {
        let base = DecoderSpec::from_artifact(model, limit, eos)?;
        DecoderSpec::from_hex64_preimages(&q.spec, &base.encode(), frame)?;
        prepare_parameters(model, limit, eos, frame, self.tag(), |p, read| {
            Layout::resolve(p, &q.spec, q.position, self)?.evaluate(p, q, inputs, read).map(|_| ())
        })
    }

    pub fn check(self, params: &[u8], q: &ProjectionRequest, inputs: &[Vec<u8>], output: &[u8]) -> Result<(i128, i128), String> {
        with_parameters(&q.spec, params, self.tag(), |p, read| {
            let layout = Layout::resolve(p, &q.spec, q.position, self)?;
            let computed = layout.evaluate(p, q, inputs, read)?;
            let values = layout.output.values(&q.attempt, &q.ticket, q.token, output)?;
            Ok((computed, values[(q.token % 64) as usize]))
        })
    }
}
pub fn indices(program: &[u8], spec: &[u8; 64], position: u32, token: u32) -> Result<Vec<u32>, String> {
    Stage::OutputProjection.indices(program, spec, position, token)
}
pub fn prepare(
    model: &TirArtifactV1,
    limit: u32,
    eos: Option<u32>,
    frame: &[u8],
    q: &ProjectionRequest,
    inputs: &[Vec<u8>],
) -> Result<Vec<u8>, String> {
    Stage::OutputProjection.prepare(model, limit, eos, frame, q, inputs)
}
pub fn check(params: &[u8], q: &ProjectionRequest, inputs: &[Vec<u8>], output: &[u8]) -> Result<(i128, i128), String> {
    Stage::OutputProjection.check(params, q, inputs, output)
}
