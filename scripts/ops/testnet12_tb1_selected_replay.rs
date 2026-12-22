//! Stateless reader for the unsigned selected-edge comparison. The caller
//! supplies one verified selected chain and a batch of positions on it.
//! No signature, state mutation, RPC or network activation is available.
#[path = "../../consensus/core/src/palw_tb1/common_role/handover/generation/selected_edges.rs"]
mod selected_edges;
use selected_edges::{Clock, Header, Lane, Status};
use std::collections::HashSet;
use std::io::{self, BufRead, Write};

type Result<T> = std::result::Result<T, &'static str>;

fn hash(value: &str) -> Result<[u8; 64]> {
    if value.len() != 128 || !value.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) {
        return Err("invalid selected hash");
    }
    let mut id = [0; 64];
    for (i, x) in id.iter_mut().enumerate() {
        *x = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| "hash")?;
    }
    Ok(id)
}

fn read_headers(lines: &mut impl Iterator<Item = io::Result<String>>) -> Result<Vec<(Header, bool)>> {
    let mut headers: Vec<(Header, bool)> = Vec::new();
    let mut seen = HashSet::new();
    for line in lines {
        let line = line.map_err(|_| "input")?;
        if line == "--" && !headers.is_empty() {
            return Ok(headers);
        }
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let [block, parent, blue, daa, busy] = fields.as_slice() else {
            return Err("header fields");
        };
        let h = Header {
            block: hash(block)?,
            parent: hash(parent)?,
            blue: blue.parse().map_err(|_| "blue")?,
            daa: daa.parse().map_err(|_| "daa")?,
        };
        if headers.is_empty() {
            seen.insert(h.parent);
        }
        if headers.len() >= 100_000
            || !seen.insert(h.block)
            || headers.last().is_some_and(|(p, _)| h.parent != p.block || h.blue <= p.blue || h.daa < p.daa)
        {
            return Err("bad selected chain");
        }
        headers.push((
            h,
            match *busy {
                "0" => false,
                "1" => true,
                _ => return Err("occupied"),
            },
        ));
    }
    Err("missing terminator")
}

fn run() -> Result<()> {
    let mut lines = io::stdin().lock().lines();
    let headers = read_headers(&mut lines)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    for (i, line) in lines.enumerate() {
        let line = line.map_err(|_| "request")?;
        let (id, fields) = line.split_once(' ').ok_or("missing receipt")?;
        let f = fields.split_ascii_whitespace().map(|s| s.parse::<u64>().map_err(|_| "number")).collect::<Result<Vec<_>>>()?;
        let [idx, begin, from, release, end, max, a, b, c, d] = f[..] else {
            return Err("query fields");
        };
        if i >= 100_000 || max > 800 {
            return Err("comparison bound");
        }
        let idx = usize::try_from(idx).map_err(|_| "index")?;
        let anchor = headers.get(idx).ok_or("anchor")?.0;
        let lane = Lane {
            start_edges: begin,
            phase_edges: [48, 16, 16, 16],
            min_blue: [0; 6],
            freeze_from_daa: from,
            release_daa: release,
            end_daa: end,
            max_edges: max,
        };
        let mut clock = Clock::new(hash(id)?, anchor, lane, [a, b, c, d]).map_err(|_| "invalid anchor or lane")?;
        // An older trace has no extra signed wait after Ready. Bind
        // the minimum permitted floor before observing the first edge.
        if clock.status() == Status::Pending {
            let first = lane.phase_edges.iter().try_fold(lane.start_edges, |s, n| s.checked_add(*n))
                .and_then(|s| s.checked_add(1)).ok_or("floor overflow")?;
            clock.bind_floor(first).map_err(|_| "invalid freeze floor")?;
        }
        for &(h, occupied) in headers[idx + 1..].iter().take(max as usize) {
            if clock.status() != Status::Pending {
                break;
            }
            clock.advance(h, occupied).map_err(|_| "invalid edge")?;
        }
        // Reapply the last real selected edge after undo. A terminal or
        // occupied freeze must produce the very same result on the same path.
        if clock.edges() > 0 {
            let pos = idx + clock.edges() as usize;
            let expected = (clock.status(), clock.edges());
            clock.rewind(headers[pos - 1].0).map_err(|_| "rewind")?;
            clock.advance(headers[pos].0, headers[pos].1).map_err(|_| "redo")?;
            if (clock.status(), clock.edges()) != expected {
                return Err("redo changed edge");
            }
        }
        writeln!(out, "{} {:?} {}", i, clock.status(), clock.edges()).map_err(|_| "output")?;
    }
    out.flush().map_err(|_| "output")
}
fn main() {
    if let Err(reason) = run() {
        eprintln!("{reason}");
        std::process::exit(2);
    }
}
