//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.

use anchor_lang::prelude::*;
use solana_instruction::{syscalls::get_stack_height, TRANSACTION_LEVEL_STACK_HEIGHT};
use solana_instructions_sysvar::{get_instruction_relative, load_current_index_checked,
    load_instruction_at_checked};

declare_id!("3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3");

/// The byte layout Agave's ed25519 precompile reads: a `u8` count, one padding byte, then one
/// 14-byte offsets record per signature.
const OFFSETS_START: usize = 2;
const OFFSETS_LEN: usize = 14;
/// The precompile's marker for "resolve this offset inside the ed25519 instruction itself".
const INLINE: u16 = u16::MAX;
/// `root ‖ submitter`, the exact message a relay signs.
const RECEIPT_LEN: usize = 64;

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

    pub fn order(ctx: Context<Order>, batch_root: [u8; 32]) -> Result<u64> {
        // Rule 3: at the transaction level, never through CPI.
        require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, OrderingError::CalledThroughCpi);

        let sysvar = ctx.accounts.instructions.to_account_info();

        // Rule 4: nothing follows `order`. Only the out-of-bounds error means that.
        match get_instruction_relative(1, &sysvar) {
            Err(ProgramError::InvalidArgument) => {}
            Ok(_) => return err!(OrderingError::InstructionFollowsOrder),
            Err(e) => return Err(e.into()),
        }

        // Rules 1 and 2: the submitter signed (the accounts struct), and the relay's receipt for
        // this root and this submitter sits in an earlier instruction.
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(OrderingError::MissingReceipt)?;
        check_receipt(&receipt.data, &ctx.accounts.counter.relay, &batch_root,
            &ctx.accounts.submitter.key())?;

        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence.checked_add(1).ok_or(OrderingError::CounterExhausted)?;
        Ok(sequence)
    }
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let bytes = data.get(at..at + 2).ok_or(OrderingError::MalformedReceipt)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// Every pin the design lists. The index pins are what stop a receipt pointing its offsets at
/// another instruction's key and message.
fn check_receipt(data: &[u8], relay: &Pubkey, root: &[u8; 32], submitter: &Pubkey) -> Result<()> {
    require!(data.len() >= OFFSETS_START + OFFSETS_LEN, OrderingError::MalformedReceipt);
    require!(data[0] == 1, OrderingError::WrongSignatureCount);
    let o = OFFSETS_START;
    let public_key_offset = u16_at(data, o + 4)? as usize;
    let message_offset = u16_at(data, o + 8)? as usize;
    let message_len = u16_at(data, o + 10)? as usize;
    require!(u16_at(data, o + 2)? == INLINE && u16_at(data, o + 6)? == INLINE
        && u16_at(data, o + 12)? == INLINE, OrderingError::ReceiptNotInline);
    require!(message_len == RECEIPT_LEN, OrderingError::WrongReceiptLength);
    let key = data.get(public_key_offset..public_key_offset + 32).ok_or(OrderingError::MalformedReceipt)?;
    require!(key == relay.as_ref(), OrderingError::WrongRelay);
    let message = data.get(message_offset..message_offset + RECEIPT_LEN)
        .ok_or(OrderingError::MalformedReceipt)?;
    require!(&message[..32] == root, OrderingError::WrongRoot);
    require!(&message[32..] == submitter.as_ref(), OrderingError::WrongSubmitter);
    Ok(())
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
    /// CHECK: the address pin is the whole check; rule 4 reads it through the sysvar crate.
    #[account(address = solana_instructions_sysvar::ID)]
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
