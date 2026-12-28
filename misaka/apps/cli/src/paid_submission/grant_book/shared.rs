use crate::{
    CliResult,
    paid_submission::{error, falcon, grant_inventory},
};
use kaspa_consensus_core::Hash64;
use misaka_input_reservations::shared::{enroll_with_wallets, initialize};
use std::{io, path::PathBuf};

#[derive(clap::Subcommand, Debug)]
pub(crate) enum Command {
    /// Provision a new private directory once. Record the returned book ID on all devices.
    Initialize {
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        homes: u8,
    },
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
    },
}

pub(crate) fn run(command: Command) -> CliResult {
    let doc = match command {
        Command::Initialize { directory, homes } => {
            let header = initialize(&directory, homes).map_err(error)?;
            serde_json::json!({"book":header.book,"homes":header.homes,"ready":false})
        }
        Command::RepairLinks => {
            let report = misaka_input_reservations::repair_links(&grant_inventory::root()?).map_err(error)?;
            serde_json::json!({"repair":report,"newSignatures":0,"resendAuthorized":false})
        }
        Command::Join { directory, book, slot, wallet_directories } => {
            let ready = enroll_with_wallets(&grant_inventory::root()?, &directory, book, slot, &wallet_directories, |home| {
                falcon::account_slots(home).map_err(|e| io::Error::other(e.msg))
            })
            .map_err(error)?;
            serde_json::json!({"book":book,"slot":slot,"ready":ready,"newSignatures":0})
        }
    };
    println!("{doc}");
    Ok(())
}
