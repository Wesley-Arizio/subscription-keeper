use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use keeper_core::collect::{self, Collection};
use keeper_core::{accounts::ProgramAccount, chain::ChainClient, config::Config, db};
use solana_keypair::read_keypair_file;
use solana_pubkey::Pubkey;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "keepercli", version, about = "subscription-keeper keeper")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Verify configuration and connectivity to the RPC and database.
    Check,
    /// Fetch an on-chain account and decode it as a Subscriptions program account.
    Inspect {
        /// Base-58 address of the account to fetch.
        address: String,
    },
    /// Charge the current period of one subscription.
    Pull {
        /// Base-58 address of the subscription to charge.
        address: String,
    },
    /// Apply database migrations.
    Migrate,
    /// Run the keeper.
    Run,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let cfg = Config::from_env()?;

    match cli.command {
        Command::Check => check(&cfg).await,
        Command::Inspect { address } => inspect(&cfg, &address).await,
        Command::Pull { address } => pull(&cfg, &address).await,
        Command::Migrate => migrate(&cfg).await,
        Command::Run => anyhow::bail!("`run` is not implemented yet"),
    }
}

async fn migrate(cfg: &Config) -> Result<()> {
    let pool = db::connect(&cfg.database.url).await?;
    db::migrate(&pool).await?;
    info!("migrations applied");
    Ok(())
}

async fn pull(cfg: &Config, address: &str) -> Result<()> {
    let subscription: Pubkey = address.parse().context("invalid subscription address")?;
    let keypair = read_keypair_file(&cfg.signer.keypair_path)
        .map_err(|e| anyhow::anyhow!("reading keypair {}: {e}", cfg.signer.keypair_path))?;
    let chain = ChainClient::new(&cfg.rpc);
    let pool = db::connect(&cfg.database.url).await?;

    match collect::collect(&chain, &pool, &keypair, &subscription).await? {
        Collection::Collected {
            period_start,
            signature,
        } => info!(period_start, %signature, "charge confirmed"),
        Collection::AlreadyCollected { period_start } => {
            info!(period_start, "period already collected, nothing sent")
        }
        Collection::Halted { period_start } => {
            info!(period_start, "period previously failed, not retrying")
        }
        Collection::Failed {
            period_start,
            class,
            error,
        } => {
            error!(
                period_start,
                class = class.as_str(),
                "charge failed: {error}"
            );
            anyhow::bail!("charge failed ({})", class.as_str());
        }
    }
    Ok(())
}

async fn inspect(cfg: &Config, address: &str) -> Result<()> {
    let address: Pubkey = address.parse().context("invalid base-58 address")?;
    let chain = ChainClient::new(&cfg.rpc);

    let data = chain.get_account_data(&address).await?;
    let account = ProgramAccount::decode(&data)?;

    info!(%address, bytes = data.len(), "fetched account");
    info!("{account:#?}");
    Ok(())
}

async fn check(cfg: &Config) -> Result<()> {
    let mut ok = true;

    let chain = ChainClient::new(&cfg.rpc);
    match chain.health().await {
        Ok(h) => info!(url = %cfg.rpc.url, version = %h.version, slot = h.slot, "RPC OK"),
        Err(e) => {
            ok = false;
            error!(url = %cfg.rpc.url, "RPC check failed: {e:#}");
        }
    }

    match db::connect(&cfg.database.url).await {
        Ok(pool) => match db::ping(&pool).await {
            Ok(()) => info!("database OK"),
            Err(e) => {
                ok = false;
                error!("database ping failed: {e:#}");
            }
        },
        Err(e) => {
            ok = false;
            error!(url = %cfg.database.url, "database connect failed: {e:#}");
        }
    }

    if ok {
        info!("all checks passed");
        Ok(())
    } else {
        anyhow::bail!("one or more checks failed")
    }
}
