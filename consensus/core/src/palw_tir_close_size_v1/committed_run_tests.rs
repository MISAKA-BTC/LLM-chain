use super::*;

#[test]
fn committed_runs_match_individual_lane_opens_and_cap_edges() {
    let (_, mut class, job): (Hash64, PalwTirClassV1, PalwJobContextV2) =
        borsh::from_slice(include_bytes!("../config/tfo3-smollm2-genesis-class.borsh")).unwrap();
    let original = PalwTirStepSpaceV1::new(&class).unwrap();
    // Set one ordinary commit to a legal tile size with a partial final leaf.
    let (occ, node, tile_entry, lanes, tile) = original
        .occurrences()
        .iter()
        .enumerate()
        .find_map(|(occ, &(block, _))| {
            let h = history_length_v1(&original.info, block, 0)?;
            let before = original.program.blocks[..block as usize].iter().flat_map(|b| &b.nodes).filter(|n| n.commit).count();
            original.program.blocks[block as usize].nodes.iter().enumerate().filter(|(_, n)| n.commit).enumerate().find_map(
                |(offset, (index, n))| {
                    if block == original.program.schedule.post && index == original.program.logits as usize {
                        return None;
                    }
                    let lanes = element_count(&n.out.resolve(h));
                    let tile = [5, 7, 11, 13].into_iter().find(|t| lanes > 3 * t && lanes % t != 0)?;
                    Some((occ as u16, index as u16, before + offset, lanes, tile))
                },
            )
        })
        .expect("genesis card has non-scalar commits");
    class.layout.commit_tiles[tile_entry] = tile as u32;
    let model = PalwTirStepSpaceV1::new(&class).unwrap();
    let space = CloseGeometry::from_v1(&model);
    let inventory = PalwTirInventoryIndexV1::new(&model.program).unwrap();
    let key = DemandContext { pos: 0, occurrence: occ };
    let evaluate = |optimized, supplied, start, stride, count, cap| {
        let mut twin = Twin {
            gen_stage: None,
            space,
            job_ctx: &job,
            job: space.job_shape(&job).unwrap(),
            inventory: &inventory,
            target: key,
            target_node: u16::MAX,
            supplied: if supplied { BTreeSet::from([node]) } else { BTreeSet::new() },
            range: None,
            both: false,
            ctxs: BTreeMap::new(),
            reads: Default::default(),
            hist: Default::default(),
            in_hist: false,
            placed: HashSet::new(),
            runs: HashSet::new(),
            last_piece: None,
            hist_only: false,
            reaches_hist: Vec::new(),
            hist_nodes: HashMap::new(),
            pattern: None,
            leaf_cost: leaf_cost_of_geometry(space),
            work: 0,
            cap,
        };
        let r = Ref::Node(node);
        // Pre-open the first lane, as happens for overlapping reductions.
        twin.want(key, r, start)?;
        if optimized {
            twin.want_run(key, r, start, stride, count)?;
        } else {
            for i in 0..count {
                twin.want(key, r, start + i * stride)?;
            }
        }
        Ok::<_, String>((twin.reads, twin.hist, twin.work))
    };
    for supplied in [false, true] {
        for (start, stride, count) in
            [(tile - 1, 0, 9), (tile - 1, 1, tile + 2), (tile, tile, 2), (lanes - tile - 1, 1, tile + 1), (lanes - 1, 0, 0)]
        {
            let expected = evaluate(false, supplied, start, stride, count, u64::MAX).unwrap();
            assert_eq!(evaluate(true, supplied, start, stride, count, u64::MAX).unwrap(), expected);
            for cap in [expected.2 - 1, expected.2, expected.2 + 1] {
                let reference = evaluate(false, supplied, start, stride, count, cap);
                assert_eq!(reference.is_ok(), cap >= expected.2);
                assert_eq!(evaluate(true, supplied, start, stride, count, cap), reference);
            }
        }
    }
}
