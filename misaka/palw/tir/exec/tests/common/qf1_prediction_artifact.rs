//! Small stateful QF1 test program shared by the executor and the native schedule fixtures.
use kaspa_consensus_core::{
    palw_qf1::{self, ROLES, VOCAB, WIDTH},
    palw_step_refute::tiled_logits_scheme_id_v1,
    palw_tir_class_v1::{PALW_TIR_LAYOUT_VERSION_V1, PalwTirLayoutV1},
};
use misaka_palw_tir::{DType, Ref, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};
use std::path::Path;
pub fn increment(t: u32) -> i16 {
    if t == 7 { -10000 } else { (1 + t % 7) as i16 }
}

pub fn write(path: &Path, project_logits: bool, history: bool, tokenizer: [u8; 64]) -> u16 {
    write_schedule(path, project_logits, history, tokenizer, true)
}

pub fn write_schedule(path: &Path, project_logits: bool, history: bool, tokenizer: [u8; 64], fixed: bool) -> u16 {
    let mut p = ProgramBuilder::new(VOCAB, HISTORY_BOUND_V1_SMALL);
    let table = p.param("token_increment", DType::I16, &[VOCAB], false);
    let signs = p.param("logit_sign", DType::I8, &[VOCAB], false);
    let projection = project_logits.then(|| p.param("selection_rows", DType::I8, &[8, WIDTH as u32], false));
    let lanes = p.konst(DType::I8, &[WIDTH as u32], &(0..WIDTH).map(|i| (i % 7) as i128 - 3).collect::<Vec<_>>());
    let acc = fixed.then(|| p.fixed_state("prefix_sum", DType::I16, &[], -32767, 32767, false));
    let kv = history.then(|| p.hist_state("fixture_kv", DType::I16, &[4], 2, true));
    let one = p.scalar(DType::I16, 1);
    let five = p.scalar(DType::I16, 5);
    let mut pre = p.block("prefill", vec![]);
    let delta = pre.gather(table, Ref::Input(0), 0, 0);
    let state = if let Some(acc) = acc {
        let sum = pre.add(Ref::State(acc), delta, DType::I32);
        pre.state_write(acc, sum)
    } else {
        delta
    };
    let x = pre.add(state, lanes, DType::I32);
    let x = pre.clamp(x, -32767, 32767, DType::I16);
    let carry = vec![pre.ty(x)];
    let pre_id = pre.finish(&[x]);
    let mut body = p.block("layer", carry.clone());
    let s = body.add(Ref::CarryIn(0), one, DType::I32);
    let residual = body.clamp(s, -32767, 32767, DType::I16);
    if let Some(kv) = kv {
        let row = body.slice(residual, 0, 0, 4);
        let h = body.hist_append(kv, row);
        body.commit(h);
    }
    let layer = body.finish(&[residual]);
    let mut post = p.block("prediction", carry);
    let s = post.add(Ref::CarryIn(0), five, DType::I32);
    let n = post.clamp(s, -32767, 32767, DType::I16);
    let Ref::Node(norm) = post.commit(n) else { unreachable!() };
    // Eight one-hot rows select the first eight lanes, which include the
    // maximum of this fixture's period-seven lane offsets.
    let sign = if let Some(weights) = projection {
        let x = post.reshape_fixed(n, &[WIDTH as u32, 1]);
        let rows = post.matmul(weights, x, DType::I64);
        let rows = post.clamp(rows, -32767, 32767, DType::I16);
        let rows = post.reshape_fixed(rows, &[8]);
        post.reduce_max(rows, 0)
    } else {
        post.reduce_max(n, 0)
    };
    let scores = post.mul(sign, signs, DType::I32);
    let Ref::Node(head) = post.commit(scores) else { unreachable!() };
    post.topk(scores, 0, 1);
    let post_id = post.finish(&[]);
    let mut prog = p.finish(pre_id, vec![layer; ROLES - 1], post_id, head);
    prog.logits_scheme_id = tiled_logits_scheme_id_v1().as_bytes();
    let layout = PalwTirLayoutV1 {
        version: PALW_TIR_LAYOUT_VERSION_V1,
        max_context: palw_qf1::CONTEXT,
        checkpoint_interval: 2,
        h_tile: 2,
        commit_tiles: prog.blocks.iter().flat_map(|b| &b.nodes).filter(|n| n.commit).map(|_| 64).collect(),
        state_tiles: vec![4; prog.states.len()],
    };

    misaka_palw_tir_artifact::write_container_v1(
        path,
        &prog,
        borsh::to_vec(&layout).unwrap(),
        tokenizer,
        "stateful synthetic schedule fixture".into(),
        &mut |param, _| {
            Ok(match param {
                0 => (0..VOCAB).flat_map(|id| increment(id).to_le_bytes()).collect(),
                1 => (0..VOCAB)
                    .map(|id| match id {
                        7 | 11 => 1,
                        151643 | 151645 => 255,
                        _ => 0,
                    })
                    .collect(),
                2 if project_logits => (0..8 * WIDTH).map(|i| u8::from(i / WIDTH == i % WIDTH)).collect(),
                _ => unreachable!(),
            })
        },
    )
    .unwrap();
    norm
}
