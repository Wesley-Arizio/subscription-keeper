# subscription-keeper

An open-source Rust keeper and dunning engine for recurring stablecoin payments on Solana.

## What it is

Solana's official [Subscriptions & Allowances program](https://github.com/solana-program/subscriptions) authorizes recurring pulls but never triggers them, and Solana has no native scheduler. Someone has to submit every charge, every cycle, then handle what happens when a charge fails. Today every integrator rebuilds that operational layer in their own closed stack.

`subscription-keeper` is that layer, built once and in the open. It watches on-chain subscriptions, decides what is due, submits each charge against the official program, and runs the retry, grace, and dunning logic that turns a raw "pull" primitive into something a merchant can actually bill on.

## Principles

- **The chain owns authorization; the engine owns operation.** It never duplicates the program's caps or cadence, only the timing, failure handling, and recovery the program leaves to you.
- **Non-custodial by construction.** The merchant publishes a plan and the subscriber signs a capped approval once; after that, funds move directly from subscriber to merchant and the engine is never in the money path.
- **One codebase, two deployments.** Self-host (you supply the puller key) is the primary, open-source path. A hosted instance is the same engine with a different signer backend.

## Getting started

### Prerequisites

- [Rust](https://rustup.rs)
- [Docker](https://docs.docker.com/get-docker/) with Compose, for Postgres
- The [Solana CLI](https://solana.com/docs/intro/installation), to create a keypair
- A plan on the Subscriptions program with at least one subscription to charge

### Setup

```sh
git clone https://github.com/Wesley-Arizio/subscription-keeper.git
cd subscription-keeper

# Configuration is read from the environment, or from a .env file.
cp .env.example .env

# Start Postgres and create the schema.
docker compose up -d
cargo run -p keepercli -- migrate

# Create the key the keeper signs charges with.
solana-keygen new -o keys/keeper-puller-devnet.json
```

The keeper's key must be allowed to charge the plan: either the plan owner, or one of the plan's `pullers`. It also pays transaction fees, so it needs some SOL (on devnet, use [faucet.solana.com](https://faucet.solana.com)).

Verify that the keeper reaches both the RPC endpoint and the database:

```sh
cargo run -p keepercli -- check
```

### Usage

```sh
# Decode any account owned by the Subscriptions program.
cargo run -p keepercli -- inspect <ADDRESS>

# Charge the current billing period of one subscription. Running it again in
# the same period sends nothing: the period is already collected.
cargo run -p keepercli -- pull <SUBSCRIPTION_ADDRESS>
```

### Tests

```sh
cargo test
```

The unit tests need neither the database nor a network connection.

## Design

Full architecture, data model, failure handling, and open trade-offs live in [`design.md`](./design.md).

## License

TBD (will be OSI-approved open source).