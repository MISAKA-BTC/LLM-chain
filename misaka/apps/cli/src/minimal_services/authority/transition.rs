//! The original documents are public inputs. Each key remains on its own host.
use super::*;
use kaspa_consensus_core::network::{NetworkId, NetworkType};
use misaka_palw_remote::tb1_exposure::resident_authority::{
    duty_keys::SignedDutyKeyPolicyV1,
    g14_transition::{Checkpoint, DOMAINS, Part, Request, Supplement},
    legacy::SignedAutonomousOperationPolicyV1,
};

#[derive(clap::Args, Debug)]
pub(super) struct Args {
    #[arg(long)]
    duty: PathBuf,
    #[arg(long)]
    operation: PathBuf,
    #[arg(long)]
    checkpoint: PathBuf,
    #[arg(long)]
    json: bool,
    #[command(subcommand)]
    step: Step,
}
#[derive(clap::Subcommand, Debug)]
enum Step {
    /// Inspect the exact source, finite authorization IDs, checkpoint and destination.
    Review,
    /// Sign only the reviewed transition, using one local key.
    Sign {
        #[arg(long)]
        expected: Hash64,
        #[arg(long, value_enum)]
        role: Role,
        #[arg(long)]
        key_file: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify the three signatures and write one public supplement.
    Combine {
        #[arg(long)]
        expected: Hash64,
        #[arg(long)]
        owner: PathBuf,
        #[arg(long)]
        worker: PathBuf,
        #[arg(long)]
        payer: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}
#[derive(clap::ValueEnum, Debug, Copy, Clone)]
enum Role {
    Owner,
    Worker,
    Payer,
}
fn load<T: DeserializeOwned>(path: &Path, max: usize) -> Result<T, CliError> {
    serde_json::from_slice(&crate::natural_target::read_bounded(path, max)?).map_err(fail)
}
fn write<T: Serialize>(mut file: std::fs::File, path: &Path, part: &T) -> Result<(), CliError> {
    serde_json::to_writer_pretty(&mut file, part).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    #[cfg(unix)]
    std::fs::File::open(path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))
        .and_then(|d| d.sync_all())
        .map_err(fail)?;
    Ok(())
}
pub(super) fn run(ctx: &Ctx, args: Args) -> CliResult {
    if ctx.network != "testnet-12"
        || ctx.override_params_file.is_none()
        || ctx.paid_devnet.is_some()
        || ctx.palw_drill_genesis_salt.is_some()
    {
        return Err(fail("G14 transition requires an explicit public Testnet12 profile"));
    }
    let (params, _) = crate::wallet::chain_params(ctx, NetworkId::with_suffix(NetworkType::Testnet, 12))?;
    let duty: SignedDutyKeyPolicyV1 = load(&args.duty, 65536)?;
    let operation: SignedAutonomousOperationPolicyV1 = load(&args.operation, 1 << 20)?;
    let checkpoint: Checkpoint = load(&args.checkpoint, 4096)?;
    let req = Request::new(&params, &duty, &operation, checkpoint).map_err(fail)?;
    let id = req.id().map_err(fail)?;
    let mut report = serde_json::json!({"transition":id,"statement":req.statement(),"signedPart":null,
        "combined":false,"runtimeConfigurationInstalled":false,"nativeAdmissionConfirmed":false});
    match args.step {
        Step::Review => (),
        Step::Sign { expected, role, key_file, out } => {
            if id != expected {
                return Err(fail("reviewed transition differs"));
            }
            let index = match role {
                Role::Owner => 0,
                Role::Worker => 1,
                Role::Payer => 2,
            };
            let key = misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(&key_file)
                .map(ValidatorKey::from_seed)
                .map_err(fail)?;
            req.check_key(index, key.public_key()).map_err(fail)?;
            let message = req.message().map_err(fail)?;
            let file = create_output(&out)?;
            let signature = key.sign_with_context(&message, DOMAINS[index]);
            let part = Part { index: index as u8, transition: id, signature_hex: faster_hex::hex_string(&signature) };
            req.verify_part(index, &part).map_err(fail)?;
            write(file, &out, &part)?;
            report["signedPart"] = serde_json::json!(index);
        }
        Step::Combine { expected, owner, worker, payer, out } => {
            if id != expected {
                return Err(fail("reviewed transition differs"));
            }
            let certificate =
                Supplement { operation, checkpoint, parts: [load(&owner, 16384)?, load(&worker, 16384)?, load(&payer, 16384)?] };
            if certificate.verify(&params, &duty).map_err(fail)?.id() != id {
                return Err(fail("invalid combined transition"));
            }
            write(create_output(&out)?, &out, &certificate)?;
            report["combined"] = Value::Bool(true);
        }
    }
    emit(ctx, args.json, report, |v| serde_json::to_string_pretty(v).unwrap_or_default());
    Ok(())
}
