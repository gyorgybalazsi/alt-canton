//! A test-only program that attacks `altcanton_ordering`, the way `adversarial-guests/` attacks
//! the host. It is never deployed outside a test.
//!
//! - `order_unpinned` is `order`'s receipt check without the offset pins. The forgery test sends
//!   one transaction to it and to `order`. This one must accept, which proves the transaction
//!   really is a forgery that the pins, and nothing else, reject.

use anchor_lang::prelude::*;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

declare_id!("6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV");

#[program]
pub mod altcanton_ordering_probe {
    use super::*;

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
        require!(d[0] == 1 && msg_len == 64, ProbeError::Rejected);
        require!(&d[key_at..key_at + 32] == relay.as_ref(), ProbeError::Rejected);
        require!(&d[msg_at..msg_at + 32] == batch_root.as_slice(), ProbeError::Rejected);
        require!(&d[msg_at + 32..msg_at + 64] == ctx.accounts.submitter.key().as_ref(), ProbeError::Rejected);
        Ok(())
    }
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
