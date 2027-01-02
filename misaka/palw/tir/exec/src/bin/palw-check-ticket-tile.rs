//! Open a single position and numerical tile against the local work ticket supplied by the caller.
use misaka_palw_tir_exec::node::decoder_court::history;
use misaka_palw_tir_exec::node::decoder_court::projection::{self, ProjectionRequest};
use misaka_palw_tir_exec::node::decoder_court::{
    CourtWeightFile, MAX_COURT_BYTES, PreCarryOutcome, PreCarryRequest, check_pre_carry, prepare_pre_carry,
};
use misaka_palw_tir_exec::node::decoder_work::{MAX_TICKET_TILE_BYTES, open_ticket_tile};
use std::{
    io::{Read, Write},
    path::Path,
};

fn hex<const N: usize>(s: &str) -> Result<[u8; N], String> {
    if s.len() != 2 * N || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("incorrect hexadecimal argument".into());
    }
    let mut out = [0; N];
    for (chunk, byte) in s.as_bytes().chunks_exact(2).zip(&mut out) {
        *byte = u8::from_str_radix(std::str::from_utf8(chunk).expect("ascii"), 16).expect("hex");
    }
    Ok(out)
}

fn read(path: &str, max: usize) -> Result<Vec<u8>, String> {
    read_bounded(std::fs::File::open(path).map_err(|e| e.to_string())?, max)
}

fn read_bounded(file: std::fs::File, max: usize) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() > max {
        return Err("opening exceeds byte budget".into());
    }
    Ok(data)
}
fn request(pos: &str, token: &str, lane: &str) -> Result<PreCarryRequest, String> {
    Ok(PreCarryRequest {
        position: pos.parse().map_err(|_| "position")?,
        token: token.parse().map_err(|_| "token")?,
        first_lane: lane.parse().map_err(|_| "lane")?,
    })
}

fn write_material(out: &str, data: &[u8]) -> Result<(), String> {
    let path = Path::new(out);
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut f = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    f.write_all(data).map_err(|e| e.to_string())?;
    f.persist_noclobber(path).map_err(|e| e.to_string())?;
    Ok(())
}
fn projection_request(spec: &str, attempt: &str, ticket: &str, pos: &str, token: &str) -> Result<ProjectionRequest, String> {
    Ok(ProjectionRequest {
        spec: hex(spec)?,
        attempt: hex(attempt)?,
        ticket: hex(ticket)?,
        position: pos.parse().map_err(|_| "position")?,
        token: token.parse().map_err(|_| "token")?,
    })
}
fn input_tiles(paths: &[String]) -> Result<Vec<Vec<u8>>, String> {
    if paths.is_empty() || paths.len() > projection::MAX_INPUT_TILES {
        return Err("invalid number of input tiles".into());
    }
    paths.iter().map(|p| read(p, MAX_TICKET_TILE_BYTES)).collect()
}

fn history_request(spec: &str, pos: &str, layer: &str, node: &str, lane: &str) -> Result<history::Request, String> {
    Ok(history::Request {
        spec: hex(spec)?,
        attempt: [0; 32],
        ticket: [0; 32],
        position: pos.parse().map_err(|_| "position")?,
        layer: layer.parse().map_err(|_| "layer")?,
        node: node.parse().map_err(|_| "node")?,
        lane: lane.parse().map_err(|_| "lane")?,
    })
}
fn tile_loader(path: &str) -> Result<impl FnMut(u32, u32) -> Result<Option<Vec<u8>>, String> + '_, String> {
    let mut packed = std::collections::BTreeMap::new();
    let directory = Path::new(path).is_dir();
    let data = if directory { Vec::new() } else { read(path, 12 + 513 * (10 + MAX_TICKET_TILE_BYTES))? };
    if !directory {
        let mut input = data.as_slice();
        let header = input.split_off(..12).ok_or("truncated history set")?;
        let count = u32::from_le_bytes(header[8..].try_into().expect("count"));
        if &header[..8] != b"PALWHSET" || !(1..=513).contains(&count) {
            return Err("incorrect history set header".into());
        }
        let mut previous = None;
        for _ in 0..count {
            let key = input.split_off(..10).ok_or("truncated history set entry")?;
            let coord =
                (u32::from_le_bytes(key[..4].try_into().expect("pos")), u32::from_le_bytes(key[4..8].try_into().expect("index")));
            let bytes = u16::from_le_bytes(key[8..].try_into().expect("size")) as usize;
            if bytes > MAX_TICKET_TILE_BYTES || previous.is_some_and(|prev| prev >= coord) {
                return Err("invalid history set entry".into());
            }
            let start = data.len() - input.len();
            input.split_off(..bytes).ok_or("truncated history opening")?;
            packed.insert(coord, start..start + bytes);
            previous = Some(coord);
        }
        if !input.is_empty() {
            return Err("trailing history set bytes".into());
        }
    }
    Ok(move |pos, index| {
        if directory {
            let name = format!("{pos}-{index}.bin");
            match std::fs::File::open(Path::new(path).join(&name)) {
                Ok(file) => read_bounded(file, MAX_TICKET_TILE_BYTES).map(Some).map_err(|e| format!("{name}: {e}")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("{name}: {e}")),
            }
        } else {
            Ok(packed.get(&(pos, index)).map(|range| data[range.clone()].to_vec()))
        }
    })
}

fn run() -> Result<std::process::ExitCode, String> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    let stage = match args.first().map(String::as_str) {
        Some("layer-indices" | "prepare-layer" | "check-layer") => {
            let [layer, input, output] = args.get(1..4).ok_or("expected LAYER INPUT_NODE OUTPUT_NODE")? else { unreachable!() };
            let stage = projection::Stage::LayerVector {
                layer: layer.parse().map_err(|_| "layer")?,
                input: input.parse().map_err(|_| "input node")?,
                output: output.parse().map_err(|_| "output node")?,
            };
            args.drain(1..4);
            stage
        }
        Some("activation-indices" | "prepare-activation" | "check-activation") => projection::Stage::FinalActivation,
        _ => projection::Stage::OutputProjection,
    };
    match args.as_slice() {
        [mode, program, spec, layer, rest @ ..] if mode == "layer-tensors" && rest.len() <= 1 => {
            let position = rest.first().map(|arg| arg.parse()).transpose().map_err(|_| "position")?;
            for (node, shape) in history::tensor_targets_at(
                &read(program, MAX_COURT_BYTES)?,
                &hex(spec)?,
                layer.parse().map_err(|_| "layer")?,
                position,
            )? {
                println!("{node} {shape:?}");
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, program, spec, layer] if mode == "history-targets" => {
            for (node, width) in history::targets(&read(program, MAX_COURT_BYTES)?, &hex(spec)?, layer.parse().map_err(|_| "layer")?)?
            {
                println!("{node} {width}");
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, program, spec, pos, layer, node, lane] if mode == "history-indices" => {
            let q = history_request(spec, pos, layer, node, lane)?;
            for (pos, index) in history::preview(&read(program, MAX_COURT_BYTES)?, &q)? {
                println!("{pos} {index}");
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, model, limit, eos, frame, spec, attempt, ticket, pos, layer, node, lane, dir, out]
            if mode == "prepare-history" || mode == "prepare-history-used" =>
        {
            let mut q = history_request(spec, pos, layer, node, lane)?;
            q.attempt = hex(attempt)?;
            q.ticket = hex(ticket)?;
            let mut load = tile_loader(dir)?;
            let mut used = std::collections::BTreeSet::new();
            let mut missing = None;
            let data = history::prepare(
                &CourtWeightFile::open(Path::new(model))?,
                limit.parse().map_err(|_| "limit")?,
                if eos == "none" { None } else { Some(eos.parse().map_err(|_| "eos")?) },
                &read(frame, MAX_COURT_BYTES)?,
                &q,
                &mut |p, i| {
                    let data = load(p, i)?.ok_or_else(|| {
                        missing = Some((p, i));
                        format!("missing {p}-{i}.bin")
                    })?;
                    used.insert((p, i));
                    Ok(data)
                },
            );
            if mode == "prepare-history-used"
                && let Some((p, i)) = missing
            {
                println!("{p} {i}");
                return Ok(std::process::ExitCode::from(3));
            }
            write_material(out, &data?)?;
            if mode == "prepare-history-used" {
                for (p, i) in used {
                    println!("{p} {i}");
                }
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, params, spec, attempt, ticket, pos, layer, node, lane, dir, out] if mode == "file-history" => {
            let mut q = history_request(spec, pos, layer, node, lane)?;
            q.attempt = hex(attempt)?;
            q.ticket = hex(ticket)?;
            let mut load = tile_loader(dir)?;
            let filing = history::filing(&read(params, MAX_COURT_BYTES)?, &q, &mut |p, i| {
                load(p, i)?.ok_or_else(|| format!("missing {p}-{i}.bin"))
            })?
            .ok_or("committed lane agrees with replay")?;
            write_material(out, &filing)?;
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, params, spec, attempt, ticket, pos, layer, node, lane, dir] if mode == "check-history" => {
            let mut q = history_request(spec, pos, layer, node, lane)?;
            q.attempt = hex(attempt)?;
            q.ticket = hex(ticket)?;
            let mut load = tile_loader(dir)?;
            let (computed, recorded) = history::check(&read(params, MAX_COURT_BYTES)?, &q, &mut |p, i| {
                load(p, i)?.ok_or_else(|| format!("missing {p}-{i}.bin"))
            })?;
            println!("lane {lane} computed {computed} recorded {recorded}");
            return Ok(std::process::ExitCode::from(if computed == recorded { 0 } else { 2 }));
        }
        [mode, program, spec, layer] if mode == "layer-vectors" => {
            for (input, output, width) in
                projection::layer_vectors(&read(program, MAX_COURT_BYTES)?, &hex(spec)?, layer.parse().map_err(|_| "layer")?)?
            {
                println!("{input} {output} {width}");
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, program, spec, pos, token]
            if matches!(mode.as_str(), "projection-indices" | "activation-indices" | "layer-indices") =>
        {
            for index in stage.indices(
                &read(program, MAX_COURT_BYTES)?,
                &hex(spec)?,
                pos.parse().map_err(|_| "position")?,
                token.parse().map_err(|_| "token")?,
            )? {
                println!("{index}");
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, model, limit, eos, frame, spec, attempt, ticket, pos, token, out, inputs @ ..]
            if matches!(mode.as_str(), "prepare-projection" | "prepare-activation" | "prepare-layer") =>
        {
            let q = projection_request(spec, attempt, ticket, pos, token)?;
            let data = stage.prepare(
                &CourtWeightFile::open(Path::new(model))?,
                limit.parse().map_err(|_| "limit")?,
                if eos == "none" { None } else { Some(eos.parse().map_err(|_| "eos")?) },
                &read(frame, MAX_COURT_BYTES)?,
                &q,
                &input_tiles(inputs)?,
            )?;
            write_material(out, &data)?;
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, params, spec, attempt, ticket, pos, token, output, inputs @ ..]
            if matches!(mode.as_str(), "check-projection" | "check-activation" | "check-layer") =>
        {
            let q = projection_request(spec, attempt, ticket, pos, token)?;
            let (computed, recorded) =
                stage.check(&read(params, MAX_COURT_BYTES)?, &q, &input_tiles(inputs)?, &read(output, MAX_TICKET_TILE_BYTES)?)?;
            let unit = if stage == projection::Stage::OutputProjection { "token" } else { "lane" };
            println!("{unit} {token} computed {computed} recorded {recorded}");
            return Ok(std::process::ExitCode::from(if computed == recorded { 0 } else { 2 }));
        }
        [mode, program, tile, spec, attempt, ticket, pos, layer, node, lane] if mode == "check-layer-geometry" => {
            let mut q = history_request(spec, pos, layer, node, lane)?;
            q.attempt = hex(attempt)?;
            q.ticket = hex(ticket)?;
            let finding = history::check_geometry(&read(program, MAX_COURT_BYTES)?, &q, &read(tile, MAX_TICKET_TILE_BYTES)?)?;
            if let Some(reason) = finding {
                eprintln!("authenticated layer tile contradicts its execution specification: {reason}");
                return Ok(std::process::ExitCode::from(2));
            }
            println!("layer tile geometry matches");
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, program, spec, pos, token] if mode == "logit-index" => {
            let logits = misaka_palw_tir_exec::node::decoder_work::greedy::DecisionLogits::resolve(
                &hex(spec)?,
                pos.parse().map_err(|_| "position")?,
                &read(program, MAX_COURT_BYTES)?,
            )?;
            println!("{}", logits.index(token.parse().map_err(|_| "token")?)?);
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, program, selected_tile, candidate_tile, answer, spec, attempt, ticket, pos, selected, candidate]
            if mode == "check-decision" =>
        {
            let spec = hex(spec)?;
            let logits = misaka_palw_tir_exec::node::decoder_work::greedy::DecisionLogits::resolve(
                &spec,
                pos.parse().map_err(|_| "position")?,
                &read(program, MAX_COURT_BYTES)?,
            )?;
            let compared = logits.compare(
                &hex(attempt)?,
                &hex(ticket)?,
                selected.parse().map_err(|_| "selected token")?,
                candidate.parse().map_err(|_| "candidate token")?,
                &read(selected_tile, MAX_TICKET_TILE_BYTES)?,
                &read(candidate_tile, MAX_TICKET_TILE_BYTES)?,
                &read(answer, 32 * 64)?,
            )?;
            if compared.contradicted {
                eprintln!(
                    "greedy decision contradicted: selected {selected} logit {}, challenger {candidate} logit {}",
                    compared.selected_logit, compared.candidate_logit
                );
                return Ok(std::process::ExitCode::from(2));
            }
            println!("challenger does not beat selected token: {} {}", compared.selected_logit, compared.candidate_logit);
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, file, spec, attempt, ticket] if mode == "check-interior-eos" => {
            use misaka_palw_tir_exec::node::decoder_work::{MAX_READOUT_OPENING_BYTES, check_ticket_interior_eos};
            if check_ticket_interior_eos(&hex(spec)?, &hex(attempt)?, &hex(ticket)?, &read(file, MAX_READOUT_OPENING_BYTES)?)? {
                eprintln!("authenticated generation after EOS");
                return Ok(std::process::ExitCode::from(2));
            }
            println!("interior token permits continuation");
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, file, spec, attempt, ticket] if mode == "check-end" => {
            use misaka_palw_tir_exec::node::decoder_work::{MAX_READOUT_OPENING_BYTES, TerminalOutcome, check_ticket_end};
            match check_ticket_end(&hex(spec)?, &hex(attempt)?, &hex(ticket)?, &read(file, MAX_READOUT_OPENING_BYTES)?)? {
                TerminalOutcome::Matches { eos, answer_len, last } => {
                    println!("{} {answer_len} {last}", if eos { "EOS" } else { "LIMIT" })
                }
                TerminalOutcome::Mismatch(field) => {
                    eprintln!("authenticated terminal mismatch: {field}");
                    return Ok(std::process::ExitCode::from(2));
                }
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, tile, row, spec, attempt, ticket, pos, lane] if mode == "check-readout" => {
            use misaka_palw_tir_exec::node::decoder_work::{MAX_READOUT_OPENING_BYTES, check_ticket_readout};
            if let Some(d) = check_ticket_readout(
                &hex(spec)?,
                &hex(attempt)?,
                &hex(ticket)?,
                pos.parse().map_err(|_| "position")?,
                lane.parse().map_err(|_| "lane")?,
                &read(tile, MAX_TICKET_TILE_BYTES)?,
                &read(row, MAX_READOUT_OPENING_BYTES)?,
            )? {
                eprintln!("authenticated Readout mismatch at lane {}: trace {}, Readout {}", d.lane, d.trace, d.readout);
                return Ok(std::process::ExitCode::from(2));
            }
            println!("Readout matches committed final carry");
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, model, limit, eos, frame, pos, token, lane, out] if mode == "prepare-pre" => {
            let frame = read(frame, MAX_COURT_BYTES)?;
            let q = request(pos, token, lane)?;
            let model = CourtWeightFile::open(Path::new(model))?;
            let data = prepare_pre_carry(
                &model,
                limit.parse().map_err(|_| "limit")?,
                if eos == "none" { None } else { Some(eos.parse().map_err(|_| "eos")?) },
                &frame,
                &q,
            )?;
            write_material(out, &data)?;
            return Ok(std::process::ExitCode::SUCCESS);
        }
        [mode, path, params, token_path, spec, attempt, ticket, pos, token, lane] if mode == "check-pre" => {
            let matched = check_pre_carry(
                &hex(spec)?,
                &hex(attempt)?,
                &hex(ticket)?,
                &request(pos, token, lane)?,
                &read(path, MAX_TICKET_TILE_BYTES)?,
                &read(token_path, 32 * 64)?,
                &read(params, MAX_COURT_BYTES)?,
            )?;
            if let PreCarryOutcome::Mismatch { lane, computed, recorded } = matched {
                eprintln!("authenticated numerical mismatch in pre-carry at lane {lane}: computed {computed}, recorded {recorded}");
                return Ok(std::process::ExitCode::from(2));
            }
            println!("pre-carry matches");
            return Ok(std::process::ExitCode::SUCCESS);
        }
        _ => {}
    }
    let [path, spec, attempt, ticket, pos, index] = args.as_slice() else {
        return Err(concat!(
            "usage: palw-check-ticket-tile OPENING DIGEST ATTEMPT TICKET POSITION INDEX\n",
            "  layer-tensors PROGRAM DIGEST LAYER [POSITION] (include history-shaped tensors at POSITION)\n",
            "  check-layer-geometry PROGRAM TILE DIGEST ATTEMPT TICKET POSITION LAYER NODE LANE\n",
            "  history-targets PROGRAM DIGEST LAYER (target node and vector width)\n",
            "  history-indices PROGRAM DIGEST POSITION LAYER NODE LANE (preview, output last)\n",
            "  prepare-history MODEL LIMIT EOS|none FRAME DIGEST ATTEMPT TICKET POSITION LAYER NODE LANE TILES PARAMS\n",
            "  prepare-history-used takes the same arguments and lists the input tiles actually read. Exit 3 reports the missing position and index on stdout.\n",
            "  check-history PARAMS DIGEST ATTEMPT TICKET POSITION LAYER NODE LANE TILES\n",
            "  layer-vectors PROGRAM DIGEST LAYER lists INPUT_NODE OUTPUT_NODE OUTPUT_WIDTH candidates.\n",
            "  layer-indices, prepare-layer, check-layer take LAYER INPUT_NODE OUTPUT_NODE before the corresponding projection arguments. Targets use zero-based lanes.\n",
            "  activation-indices, prepare-activation, check-activation take the same arguments as the projection commands, with a final activation lane in place of TOKEN.\n",
            "  projection-indices PROGRAM DIGEST POSITION TOKEN (input tiles in order, then output)\n",
            "  prepare-projection MODEL LIMIT EOS|none FRAME DIGEST ATTEMPT TICKET POSITION TOKEN PARAMS INPUT_TILES...\n",
            "  check-projection PARAMS DIGEST ATTEMPT TICKET POSITION TOKEN OUTPUT_TILE INPUT_TILES...\n",
            "  logit-index PROGRAM DIGEST POSITION TOKEN\n",
            "  check-decision PROGRAM SELECTED_TILE CANDIDATE_TILE ANSWER_PATH DIGEST ATTEMPT TICKET POSITION SELECTED CANDIDATE\n",
            "  check-interior-eos ANSWER_OPENING DIGEST ATTEMPT TICKET\n",
            "  check-end END_OPENING DIGEST ATTEMPT TICKET\n",
            "  check-readout OPENING READOUT_PATH DIGEST ATTEMPT TICKET POSITION FIRST_LANE\n",
            "  prepare-pre MODEL LIMIT EOS|none FRAME_BYTES POSITION TOKEN FIRST_LANE OUTPUT\n",
            "  check-pre OPENING SOURCES TOKEN_PATH DIGEST ATTEMPT TICKET POSITION TOKEN FIRST_LANE"
        )
        .into());
    };
    let data = read(path, MAX_TICKET_TILE_BYTES)?;
    let tile = open_ticket_tile(
        &hex(spec)?,
        &hex(attempt)?,
        &hex(ticket)?,
        pos.parse().map_err(|_| "position")?,
        index.parse().map_err(|_| "index")?,
        &data,
    )?;
    for byte in tile {
        print!("{byte:02x}");
    }
    println!();
    Ok(std::process::ExitCode::SUCCESS)
}

fn main() -> std::process::ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::ExitCode::FAILURE
    })
}
