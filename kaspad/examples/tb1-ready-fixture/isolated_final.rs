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

// The four source stores are audited by kaspad. The offline reader only
// installs the three immutable descriptors in their consensus order.
fn direct_options<'a>(args: &mut &'a [String]) -> Result<[Pin<'a>; 3], &'static str> {
    if !args.first().is_some_and(|s| s == "--ordinary-paid-final") {
        return Err("direct Genesis requires the ordinary Final reader");
    }
    *args = &(*args)[1..];
    let pins = [
        take_pin(args, "--gc2-isolated-profile")?.ok_or("missing direct P2 profile")?,
        take_pin(args, "--minimal-gc2-activation")?.ok_or("missing direct Minimal activation")?,
        take_pin(args, "--tb1-generation-rules")?.ok_or("missing direct generation")?,
    ];
    if pins.iter().any(|(path, digest)| !path.is_absolute() || digest.bytes().any(|b| b.is_ascii_uppercase()))
        || args.first().is_none_or(|s| s.starts_with("--"))
    {
        return Err("invalid direct Final descriptor, duplicate option or missing commitment");
    }
    Ok(pins)
}

pub(super) fn install(params: &mut Params, args: &mut &[String]) -> Result<bool, String> {
    if params.palw_tb1_direct.is_some() {
        let [(p2, digest), (minimal, policy), (generation, rules)] = direct_options(args)?;
        let manifest = kaspa_consensus_core::config::gc2_isolated::load_pinned(p2, digest)?;
        if manifest.exec_annex.is_none() {
            return Err("direct Genesis requires a P2 EXEC annex".into());
        }
        params.install_isolated_gc2_profile(manifest)?;
        params.validate_palw_v2().map_err(|e| e.to_string())?;
        params.install_isolated_policy_file(minimal, policy)?;
        params.validate_palw_v2().map_err(|e| e.to_string())?;
        // Installs the generation only after verifying the direct successor
        // terms, predecessor and consensus parameters.
        params.install_isolated_tb1_generation_file(generation, rules)?;
        params.check_isolated_exec_annex_binding()?;
        return Ok(true);
    }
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
    fn direct_requires_all_three_in_order_and_excludes_node_only_inventory() {
        let pin = "a".repeat(64);
        let args = [
            "--ordinary-paid-final",
            "--gc2-isolated-profile",
            "/p2",
            &pin,
            "--minimal-gc2-activation",
            "/minimal",
            &pin,
            "--tb1-generation-rules",
            "/generation",
            &pin,
            "commitment",
        ]
        .map(str::to_owned);
        let mut rest = args.as_slice();
        let pins = direct_options(&mut rest).unwrap();
        assert_eq!(pins.map(|(path, _)| path), [Path::new("/p2"), Path::new("/minimal"), Path::new("/generation")]);
        assert_eq!(rest, &args[10..]);
        assert!(options(&mut args.as_slice()).is_err());
        for bad in [
            args[1..].to_vec(),
            [&args[..1], &args[4..]].concat(),
            [&args[..4], &args[7..]].concat(),
            [&args[..7], &args[10..]].concat(),
            [&args[..1], &args[4..7], &args[1..4], &args[7..]].concat(),
            [&args[..4], &args[1..]].concat(),
            [&args[..10], &["--gc2-bootstrap-sources".to_owned()], &args[2..4], &args[10..]].concat(),
            args[..10].to_vec(),
        ] {
            assert!(direct_options(&mut bad.as_slice()).is_err());
        }
    }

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
        assert_eq!(
            options(&mut rest),
            Ok((true, Some((Path::new("release"), pin.as_str())), Some((Path::new("generation"), pin.as_str()))))
        );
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
