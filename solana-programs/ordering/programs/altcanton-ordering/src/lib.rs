//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.

use anchor_lang::prelude::*;

declare_id!("3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3");

#[program]
pub mod altcanton_ordering {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, relay: Pubkey) -> Result<()> {
        let counter = &mut ctx.accounts.counter;
        counter.relay = relay;
        counter.next = 0;
        counter.bump = ctx.bumps.counter;
        Ok(())
    }

    pub fn order(ctx: Context<Order>, _batch_root: [u8; 32]) -> Result<u64> {
        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence + 1;
        Ok(sequence)
    }
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub relay: Pubkey,
    pub next: u64,
    pub bump: u8,
}

#[derive(Accounts)]
#[instruction(relay: Pubkey)]
pub struct Initialize<'info> {
    #[account(mut, address = relay @ OrderingError::InitializerIsNotTheRelay)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = 8 + Counter::INIT_SPACE,
        seeds = [b"counter", relay.as_ref()], bump)]
    pub counter: Account<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Order<'info> {
    pub submitter: Signer<'info>,
    #[account(mut, seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump)]
    pub counter: Account<'info, Counter>,
    /// CHECK: nothing reads this account yet. The receipt check reads it through the sysvar crate.
    pub instructions: UncheckedAccount<'info>,
}

/// **Declared whole, in the order the tests pin.** Anchor numbers a program's errors from 6000 in
/// declaration order, so a variant added later in the middle would renumber every one after it.
#[error_code]
pub enum OrderingError {
    #[msg("order must be called at the transaction level, not through CPI")]
    CalledThroughCpi,
    #[msg("an instruction follows order, which could overwrite its return data")]
    InstructionFollowsOrder,
    #[msg("no ed25519 receipt precedes order")]
    MissingReceipt,
    #[msg("the receipt instruction is too short to hold its offsets")]
    MalformedReceipt,
    #[msg("the receipt must carry exactly one signature")]
    WrongSignatureCount,
    #[msg("the receipt's offsets must all point into its own instruction")]
    ReceiptNotInline,
    #[msg("the receipt's message must be exactly root and submitter")]
    WrongReceiptLength,
    #[msg("the receipt is not signed by this counter's relay")]
    WrongRelay,
    #[msg("the receipt covers another batch root")]
    WrongRoot,
    #[msg("the receipt names another submitter")]
    WrongSubmitter,
    #[msg("the counter has assigned every u64")]
    CounterExhausted,
    #[msg("only the relay may create its counter")]
    InitializerIsNotTheRelay,
}
