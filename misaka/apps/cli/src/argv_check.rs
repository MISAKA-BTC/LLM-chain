//! Parse the same argv as production, including typed extraction. No dispatch,
//! profile loading, RPC, key access, journal or transaction creation.
use super::Cli;
use clap::{CommandFactory, FromArgMatches};
use std::{io::Read, process::ExitCode};

const MAX_BYTES: u64 = 1024 * 1024;

fn inspect(input: &[u8]) -> Result<Vec<String>, usize> {
    if input.len() > MAX_BYTES as usize {
        return Err(0);
    }
    let rows: Vec<Vec<String>> = serde_json::from_slice(input).map_err(|_| 0usize)?;
    if !(1..=256).contains(&rows.len()) {
        return Err(0);
    }
    let mut paths = Vec::with_capacity(rows.len());
    for (index, row) in rows.into_iter().enumerate() {
        let reject = index + 1;
        if row.is_empty() || row.iter().any(|s| s.is_empty() || s.as_bytes().contains(&0)) {
            return Err(reject);
        }
        let mut matches = Cli::command().try_get_matches_from(std::iter::once("misaka".to_string()).chain(row)).map_err(|_| reject)?;
        let mut path = vec![];
        let mut cursor = &matches;
        while let Some((name, child)) = cursor.subcommand() {
            path.push(name.to_owned());
            cursor = child;
        }
        if path.is_empty() {
            return Err(reject);
        }
        // --help and even successful ArgMatches construction miss ID/type collisions.
        Cli::from_arg_matches_mut(&mut matches).map_err(|_| reject)?;
        paths.push(path.join(" "));
    }
    Ok(paths)
}

fn source_commit() -> Option<&'static str> {
    #[cfg(node_revision)]
    return Some(env!("MISAKA_NODE_FULL"));
    #[cfg(not(node_revision))]
    kaspa_utils::git::hash_str()
}

pub(super) fn run() -> ExitCode {
    let mut input = Vec::new();
    if std::env::args_os().count() != 2
        || std::io::stdin().take(MAX_BYTES + 1).read_to_end(&mut input).is_err()
        || input.len() > MAX_BYTES as usize
    {
        return ExitCode::FAILURE;
    }
    match inspect(&input) {
        Ok(paths) => {
            println!("{}", serde_json::json!({"mode":"parse-only-v1","commit":source_commit(),"paths":paths}));
            ExitCode::SUCCESS
        }
        Err(row) => {
            eprintln!("argument inspection rejected at row {row}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn reject_partial_invalid_and_nonexecuting_rows() {
        for input in [r#"[]"#, r#"[[]]"#, r#"[["--help"]]"#, r#"[["--version"]]"#, r#"[["mining","approve-tb1-enrollment"]]"#] {
            assert!(inspect(input.as_bytes()).is_err());
        }
        assert_eq!(inspect(br#"[["key","pubkey","--key-file","missing"],["--check-argv"]]"#), Err(2));
    }

    #[test]
    fn recovery_routes_use_the_full_parser_without_opening_files() {
        let fixture = include_str!("argv_check_cases.txt");
        let mut rows = Vec::new();
        let mut expected = Vec::new();
        for line in fixture.lines() {
            let (path, args) = line.split_once('|').unwrap();
            expected.push(path);
            rows.push(args.replace("@hash", &"ab".repeat(64)).split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        }
        let result = inspect(&serde_json::to_vec(&rows).unwrap());
        assert_eq!(result.unwrap(), expected);
    }

    #[test]
    fn enrollment_destinations_are_distinct_from_global_output_for_all_signers() {
        use super::super::{Command, MiningCmd, OutputFormat};
        use clap::Parser;
        for role in ["owner", "operator", "worker", "payer"] {
            for json in [false, true] {
                let hash = "ab".repeat(64);
                let mut args = vec!["misaka"];
                if json {
                    args.extend(["--output", "json"]);
                }
                args.extend([
                    "--network",
                    "testnet-13",
                    "mining",
                    "approve-tb1-enrollment",
                    "--mandate",
                    "missing",
                    "--duty-policy",
                    "missing",
                    "--approved",
                    &hash,
                    "--role",
                    role,
                    "--seed",
                    "missing",
                ]);
                for suffix in [&[][..], &["--output", "packet"], &["--approval-out", "a", "--approval-out", "b"]] {
                    assert!(Cli::try_parse_from(args.iter().chain(suffix).copied()).is_err());
                }
                let cli = Cli::try_parse_from(args.into_iter().chain(["--approval-out", "file.approval"])).unwrap();
                assert_eq!(matches!(cli.output, OutputFormat::Json), json);
                let Command::Mining(MiningCmd::ApproveTb1Enrollment { role: parsed, approval_out, .. }) = cli.command else {
                    panic!("unexpected enrollment route");
                };
                assert_eq!(parsed, role);
                assert_eq!(approval_out, std::path::Path::new("file.approval"));
            }
        }
    }
}
