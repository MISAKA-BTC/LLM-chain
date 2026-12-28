use crate::{
    CliResult,
    paid_submission::{error, falcon, grant_inventory},
};
use kaspa_consensus_core::Hash64;
use misaka_input_reservations::shared::{ResidentStatus, enroll_with_consumption_checks, initialize, resident_status};
use std::{io, path::PathBuf};

mod resident;

#[derive(clap::Subcommand, Debug)]
pub(crate) enum Command {
    /// Provision a new private directory once. Record the returned book ID on all devices.
    Initialize {
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        homes: u8,
    },
    /// Read enrollment status without enrolling, signing or releasing any input.
    Status,
    /// Restore lost links from intact reservations and finish interrupted wallet rejections.
    RepairLinks,
    /// Freeze this home, copy all holds and join a fixed zero-based slot. Repeat exactly to recover.
    Join {
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        book: Hash64,
        #[arg(long)]
        slot: u8,
        /// Include each custom native wallet storage root in addition to ~/.kaspa.
        #[arg(long = "wallet-directory", value_name = "PATH")]
        wallet_directories: Vec<PathBuf>,
        /// Include every older P2 journal in addition to automatically registered payouts.
        #[arg(long = "payout-journal", value_name = "ABSOLUTE_DIRECTORY")]
        payout_journals: Vec<PathBuf>,
        /// Include every resident payer journal root. Repeat for each holder, including empty policies.
        #[arg(long = "resident-directory", value_name = "ABSOLUTE_DIRECTORY")]
        resident_directories: Vec<PathBuf>,
    },
}

/// Under the enrollment lock, require the original market and account
/// holds before the resident inventory can freeze the home or share inputs.
pub(in crate::paid_submission) fn enrollment_holds(
    home: &std::path::Path,
    paths: &[PathBuf],
    occupied: &dyn Fn(Hash64) -> io::Result<bool>,
) -> io::Result<Vec<misaka_input_reservations::shared::RequiredHold>> {
    let mut holds = crate::market_payout::enrollment_holds(home, paths, occupied).map_err(|e| io::Error::other(e.msg))?;
    holds.extend(falcon::account_fee_holds(home).map_err(|e| io::Error::other(e.msg))?);
    Ok(holds)
}

pub(crate) fn run(command: Command) -> CliResult {
    let doc = match command {
        Command::Initialize { directory, homes } => {
            let header = initialize(&directory, homes).map_err(error)?;
            serde_json::json!({"book":header.book,"homes":header.homes,"ready":false})
        }
        Command::Status => {
            let status = resident_status(&grant_inventory::root()?);
            let name = match &status {
                Ok(ResidentStatus::Standalone) => "standalone",
                Ok(ResidentStatus::Legacy) => "legacy",
                Ok(ResidentStatus::Joining) => "joining",
                Ok(ResidentStatus::Ready) => "ready",
                Err(_) => "missing",
            };
            let doc = serde_json::json!({"status":name,"ready":name=="ready","newSignatures":0});
            if let Err(cause) = status {
                println!("{doc}");
                return Err(error(cause));
            }
            doc
        }
        Command::RepairLinks => {
            let report = misaka_input_reservations::repair_links(&grant_inventory::root()?).map_err(error)?;
            serde_json::json!({"repair":report,"newSignatures":0,"resendAuthorized":false})
        }
        Command::Join { directory, book, slot, wallet_directories, payout_journals, resident_directories } => {
            let payout_journals = payout_journals
                .into_iter()
                .map(|path| {
                    if !path.is_absolute() {
                        return Err(error("expected absolute payout journal directory"));
                    }
                    path.canonicalize().map_err(error)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let ready = enroll_with_consumption_checks(
                &grant_inventory::root()?,
                &directory,
                book,
                slot,
                &wallet_directories,
                &payout_journals,
                |home| falcon::account_slots(home).map_err(|e| io::Error::other(e.msg)),
                enrollment_holds,
                &resident_directories,
                resident::scan,
            )
            .map_err(error)?;
            serde_json::json!({"book":book,"slot":slot,"ready":ready,"status":if ready {"ready"} else {"joining"},"newSignatures":0})
        }
    };
    println!("{doc}");
    Ok(())
}
