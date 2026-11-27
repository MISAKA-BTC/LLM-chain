//! Open a single position and numerical tile against the local work ticket supplied by the caller.
use misaka_palw_tir_exec::node::decoder_work::{MAX_TICKET_TILE_BYTES, open_ticket_tile};
use std::io::Read;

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

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [path, spec, attempt, ticket, pos, index] = args.as_slice() else {
        return Err("usage: palw-check-ticket-tile OPENING DECODER_DIGEST ATTEMPT TICKET POSITION INDEX".into());
    };
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_TICKET_TILE_BYTES as u64 + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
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
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
