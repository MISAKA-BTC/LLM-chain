//! Read-only paid Devnet Final options. The public profile and signing
//! commands never parse this option list.
use kaspa_consensus_core::config::params::Params;
use std::path::Path;

type Pin<'a> = (&'a Path, &'a str);

fn take_pin<'a>(args: &mut &'a [String], flag: &str) -> Result<Option<Pin<'a>>, &'static str> {
    if !args.first().is_some_and(|s| s == flag) {
        return Ok(None);
    }
    let [_, path, pin, rest @ ..] = *args else { return Err("missing isolated Final descriptor or digest") };
    if path.is_empty() || path.starts_with("--") || pin.len() != 64 || !pin.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid isolated Final descriptor or digest");
    }
    *args = rest;
    Ok(Some((Path::new(path), pin.as_str())))
}

fn options<'a>(args: &mut &'a [String]) -> Result<(bool, Option<Pin<'a>>, Option<Pin<'a>>), &'static str> {
    let ordinary = args.first().is_some_and(|s| s == "--ordinary-paid-final");
    if ordinary {
        *args = &(*args)[1..];
    }
    let role = take_pin(args, "--common-role-release-v2")?;
    let generation = take_pin(args, "--tb1-generation-rules")?;
    if args.first().is_none_or(|s| s.starts_with("--")) {
        return Err("missing Final commitment or unsupported, duplicate or unordered isolated option");
    }
    Ok((ordinary, role, generation))
}

pub(super) fn install(params: &mut Params, args: &mut &[String]) -> Result<bool, String> {
    let (ordinary, role, generation) = options(args)?;
    if let Some((path, pin)) = role {
        params.install_isolated_role_release_v2_file(path, pin)?;
    }
    if let Some((path, pin)) = generation {
        params.install_isolated_tb1_generation_file(path, pin)?;
    }
    Ok(ordinary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_precedes_generation_and_does_not_imply_emergency_start() {
        let pin = "a".repeat(64);
        let args = [
            "--ordinary-paid-final".to_owned(),
            "--common-role-release-v2".to_owned(),
            "release".to_owned(),
            pin.clone(),
            "--tb1-generation-rules".to_owned(),
            "generation".to_owned(),
            pin.clone(),
            "commitment".to_owned(),
        ];
        let mut rest = args.as_slice();
        assert_eq!(options(&mut rest), Ok((true, Some((Path::new("release"), pin.as_str())), Some((Path::new("generation"), pin.as_str())))));
        assert_eq!(rest, &args[7..]);
        let mut legacy = &args[4..];
        assert_eq!(options(&mut legacy), Ok((false, None, Some((Path::new("generation"), pin.as_str())))));
        let mut only_commitment = &args[7..];
        assert_eq!(options(&mut only_commitment), Ok((false, None, None)));
        for bad in [
            [&args[4..7], &args[1..4], &args[7..]].concat(),
            [&args[1..4], &args[1..]].concat(),
            [&args[..1], &args[..]].concat(),
            args[1..3].to_vec(),
            args[..7].to_vec(),
        ] {
            let mut invalid = bad.as_slice();
            assert!(options(&mut invalid).is_err());
        }
    }
}
