//! A test-only program that attacks `altcanton_ordering`, the way `adversarial-guests/` attacks
//! the host. It is never deployed outside a test.
//!
//! - `call_order` reaches `order` through CPI, which `order`'s third rule forbids.
//! - `order_unpinned` is `order`'s receipt check without the offset pins. The forgery test sends
//!   one transaction to it and to `order`. This one must accept, which proves the transaction
//!   really is a forgery that the pins, and nothing else, reject.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::invoke;
use anchor_lang::solana_program::instruction::Instruction;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

declare_id!("6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV");

/// `sha256("global:order")[..8]`, as the ordering program's IDL records it.
const ORDER_DISCRIMINATOR: [u8; 8] = [26, 124, 48, 51, 126, 66, 100, 15];

#[program]
pub mod altcanton_ordering_probe {
    use super::*;

    pub fn call_order(ctx: Context<CallOrder>, batch_root: [u8; 32]) -> Result<()> {
        // Piece 4's arguments follow the root: no nullifiers (a `u32` length of zero) and no
        // release (`None`'s tag), so the call reaches rule 3 and nothing else refuses it first.
        let mut data = ORDER_DISCRIMINATOR.to_vec();
        data.extend_from_slice(&batch_root);
        data.extend_from_slice(&0u32.to_le_bytes());
        // No release, and no `max_record_time`.
        data.push(0);
        data.push(0);
        let ix = Instruction {
            program_id: ctx.accounts.ordering.key(),
            accounts: vec![
                AccountMeta::new(ctx.accounts.submitter.key(), true),
                AccountMeta::new(ctx.accounts.counter.key(), false),
                AccountMeta::new_readonly(ctx.accounts.instructions.key(), false),
                AccountMeta::new_readonly(ctx.accounts.system_program.key(), false),
            ],
            data,
        };
        invoke(&ix, &[
            ctx.accounts.submitter.to_account_info(),
            ctx.accounts.counter.to_account_info(),
            ctx.accounts.instructions.to_account_info(),
            ctx.accounts.system_program.to_account_info(),
            ctx.accounts.ordering.to_account_info(),
        ])?;
        Ok(())
    }

    /// Reads the receipt's key and message at its offsets, and never asks which instruction those
    /// offsets resolve against.
    pub fn order_unpinned(ctx: Context<OrderUnpinned>, relay: Pubkey, batch_root: [u8; 32]) -> Result<()> {
        let sysvar = ctx.accounts.instructions.to_account_info();
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(ProbeError::Rejected)?;
        let d = &receipt.data;
        let at = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]) as usize;
        let (key_at, msg_at, msg_len) = (at(6), at(10), at(12));
        // The receipt's length since issue #128: root, submitter and deadline. The deadline itself is
        // not this probe's concern.
        require!(d[0] == 1 && msg_len == 72, ProbeError::Rejected);
        require!(&d[key_at..key_at + 32] == relay.as_ref(), ProbeError::Rejected);
        require!(&d[msg_at..msg_at + 32] == batch_root.as_slice(), ProbeError::Rejected);
        require!(&d[msg_at + 32..msg_at + 64] == ctx.accounts.submitter.key().as_ref(), ProbeError::Rejected);
        Ok(())
    }
}

#[derive(Accounts)]
pub struct CallOrder<'info> {
    /// Writable, because `order` takes its submitter writable to pay for lock accounts.
    #[account(mut)]
    pub submitter: Signer<'info>,
    /// CHECK: passed through to the ordering program, which checks it.
    #[account(mut)]
    pub counter: UncheckedAccount<'info>,
    /// CHECK: passed through to the ordering program, which checks it.
    pub instructions: UncheckedAccount<'info>,
    /// CHECK: the program this probe calls.
    pub ordering: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct OrderUnpinned<'info> {
    pub submitter: Signer<'info>,
    /// CHECK: the address pin is the whole check.
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions: UncheckedAccount<'info>,
}

#[error_code]
pub enum ProbeError {
    #[msg("the unpinned check rejected the receipt")]
    Rejected,
}
