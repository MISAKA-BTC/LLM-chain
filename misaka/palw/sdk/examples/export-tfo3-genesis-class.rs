//! Export the deterministic model inputs for an isolated TFO3 genesis from its Studio artifact.
use kaspa_consensus_core::palw_class_semantics_v1::PalwClassSemanticsDeclarationV1;
use misaka_palw_sdk::lineages::tir::TirLineageV1;
use std::{error::Error, fs, io::Write, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [artifact, semantics, output] = args.as_slice() else {
        return Err("expected Studio model.palwtir class-semantics.borsh NEW-OUTPUT.borsh".into());
    };
    let entry = TirLineageV1::open_entry(Path::new(artifact))?;
    let declaration: PalwClassSemanticsDeclarationV1 = borsh::from_slice(&fs::read(semantics)?)?;
    declaration.check()?;
    if declaration.class_id != entry.class_id()
        || declaration.artifact_root != entry.artifact_root
        || declaration.tokenizer_id != entry.class.tokenizer_id
    {
        return Err("genesis execution class, weight inventory or tokenizer differs from the Studio declaration".into());
    }
    let context = entry.canonical_context_v2(entry.class.program.len())?;
    let card = borsh::to_vec(&(entry.artifact_root, entry.class.as_ref(), context))?;
    fs::File::create_new(output)?.write_all(&card)?;
    println!("{} {} bytes, class {}", entry.model_id, card.len(), entry.class_id());
    Ok(())
}
