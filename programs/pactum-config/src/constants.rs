use anchor_lang::prelude::*;

#[constant]
pub const GLOBAL_CONFIG_SEED: &str = "global_config";

#[constant]
pub const PLATFORM_VAULT_SEED: &str = "platform_vault";

#[constant]
pub const PLATFORM_VAULT_CONFIG_SEED: &str = "platform_vault_token";

/// Seed used by treasury/escrow/disputes to derive their CPI authority PDA.
#[constant]
pub const CPI_AUTHORITY_SEED: &str = "cpi_authority";

#[constant]
pub const MAX_PROTOCOL_FEE_BPS: u16 = 10_000;

/// Compiled Pactum program IDs persisted on `GlobalConfig` at init.
/// Must match each crate's `declare_id!` and `Anchor.toml` `[programs.devnet]`.
pub const CORE_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("9g8fxn9YCSq4C4czHpCwn5PNpYmwEXCDN9h8qBehpQrW");
pub const ESCROW_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("D3iJUBsdPpBAfVcXEXyZVXuGaCsdsAQ3rLUMhMQfGrPw");
pub const DISPUTES_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("4W4YXjnDxL3XThzPSimX629hrp2BLDpGH2DcFqRhrfne");
pub const TREASURY_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("GCwpuc9nmJBCFPcVadRwcUMYSnBVZkbBfz1jhSAn1nov");
