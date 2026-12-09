//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.
//!
//! **Piece 4 adds three rules after rule 2** (its design, section 4): a release by the mediator
//! closes a settled request's lock accounts (5), each declared nullifier takes a lock account or
//! is refused while another request holds it (6), and the sequence is assigned last (7), so a
//! refusal leaves `next` where it was. One account per held nullifier: its existence is the check.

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
/// `root ‖ submitter ‖ not_after`, the exact message a relay signs. `not_after` is an `i64`,
/// little-endian, in microseconds since the Unix epoch: the last record time at which the relay
/// still promises to hold the batch (issue #128's design, D1).
const RECEIPT_LEN: usize = 72;

#[program]
pub mod altcanton_ordering {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, relay: Pubkey, mediator: Pubkey, lock_ttl: u64)
        -> Result<()>
    {
        let counter = &mut ctx.accounts.counter;
        counter.relay = relay;
        counter.next = 0;
        counter.bump = ctx.bumps.counter;
        counter.mediator = mediator;
        counter.lock_ttl = lock_ttl;
        counter.record_time = 0;
        Ok(())
    }

    /// The remaining accounts are the release's `(lock, payer)` pairs first, then one lock
    /// account per nullifier, in the order `nullifiers` lists them.
    pub fn order<'info>(ctx: Context<'info, Order<'info>>, batch_root: [u8; 32],
        nullifiers: Vec<[u8; 32]>, release: Option<u64>, max_record_time: Option<i64>)
        -> Result<Ordered>
    {
        // Rule 3: at the transaction level, never through CPI.
        require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, OrderingError::CalledThroughCpi);

        let sysvar = ctx.accounts.instructions.to_account_info();

        // Rule 4: nothing follows `order`. Only the out-of-bounds error means that.
        match get_instruction_relative(1, &sysvar) {
            Err(ProgramError::InvalidArgument) => {}
            Ok(_) => return err!(OrderingError::InstructionFollowsOrder),
            Err(e) => return Err(e.into()),
        }

        // The ledger time design's L1: the cluster's clock in microseconds, never below the
        // counter's last stamp. **Computed before the receipt check**, which compares it with the
        // receipt's deadline.
        let now = Clock::get()?.unix_timestamp.checked_mul(1_000_000)
            .ok_or(OrderingError::ClockOutOfRange)?;
        let record_time = now.max(ctx.accounts.counter.record_time);

        // Rules 1 and 2: the submitter signed (the accounts struct), and the relay's receipt for
        // this root and this submitter sits in an earlier instruction, its deadline not passed.
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(OrderingError::MissingReceipt)?;
        check_receipt(&receipt.data, &ctx.accounts.counter.relay, &batch_root,
            &ctx.accounts.submitter.key(), record_time)?;

        // L8: a request past its `max_record_time` takes no sequence and no lock. The mediator's
        // release orders carry no ledger time, so theirs is `None`.
        if let Some(latest) = max_record_time {
            require!(record_time <= latest, OrderingError::OrderedTooLate);
        }

        let remaining = ctx.remaining_accounts;
        let taken = nullifiers.len();
        let pairs = remaining.len().checked_sub(taken).ok_or(OrderingError::WrongLockAccount)?;
        require!(pairs % 2 == 0, OrderingError::WrongLockAccount);
        let (released, to_take) = remaining.split_at(pairs);
        let next = ctx.accounts.counter.next;

        // Rule 5: release. Only the mediator, and only locks the named request still holds.
        match release {
            Some(holder) => {
                require_keys_eq!(ctx.accounts.submitter.key(), ctx.accounts.counter.mediator,
                    OrderingError::NotTheMediator);
                require!(!released.is_empty(), OrderingError::StaleRelease);
                for pair in released.chunks(2) {
                    release_lock(&pair[0], &pair[1], holder)?;
                }
            }
            None => require!(released.is_empty(), OrderingError::WrongLockAccount),
        }

        // Rule 6: take. A duplicate in the list, or a lock another request took at a record time
        // this order's is not yet strictly past by `lock_ttl` microseconds, refuses the whole
        // order (issue #310: record time, as the mediator's deadline, so no count of orders can
        // expire a live request's locks).
        let counter_key = ctx.accounts.counter.key();
        let ttl = i64::try_from(ctx.accounts.counter.lock_ttl).unwrap_or(i64::MAX);
        for (i, (nullifier, lock)) in nullifiers.iter().zip(to_take).enumerate() {
            require!(!nullifiers[..i].contains(nullifier), OrderingError::DuplicateNullifier);
            let (address, bump) =
                Pubkey::find_program_address(&[b"lock", counter_key.as_ref(), nullifier], &crate::ID);
            require_keys_eq!(lock.key(), address, OrderingError::WrongLockAccount);
            if lock.owner == &crate::ID && !lock.data_is_empty() {
                let mut held = Lock::try_deserialize(&mut &lock.try_borrow_data()?[..])?;
                require!(record_time > held.taken_at.saturating_add(ttl), OrderingError::NullifierHeld);
                // Taken over. The rent stays with the payer that put it up, which a release refunds.
                held.holder = next;
                held.taken_at = record_time;
                held.try_serialize(&mut &mut lock.try_borrow_mut_data()?[..])?;
            } else {
                let seeds: &[&[u8]] = &[b"lock", counter_key.as_ref(), nullifier, &[bump]];
                create_lock(lock, &ctx.accounts.submitter.to_account_info(),
                    &ctx.accounts.system_program.to_account_info(), seeds)?;
                let fresh = Lock { holder: next, payer: ctx.accounts.submitter.key(), bump,
                    taken_at: record_time };
                fresh.try_serialize(&mut &mut lock.try_borrow_mut_data()?[..])?;
            }
        }

        // Rule 7: the sequence, last.
        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence.checked_add(1).ok_or(OrderingError::CounterExhausted)?;
        counter.record_time = record_time;
        Ok(Ordered { sequence, record_time })
    }
}

/// Close one lock its request still holds, and refund its rent to the payer that put it up. A lock
/// another request took over, or one already closed, makes the release stale.
fn release_lock<'info>(lock: &AccountInfo<'info>, payer: &AccountInfo<'info>, holder: u64)
    -> Result<()>
{
    require!(lock.owner == &crate::ID && !lock.data_is_empty(), OrderingError::StaleRelease);
    let held = Lock::try_deserialize(&mut &lock.try_borrow_data()?[..])?;
    require!(held.holder == holder, OrderingError::StaleRelease);
    require_keys_eq!(payer.key(), held.payer, OrderingError::WrongLockAccount);
    let rent = lock.lamports();
    **payer.try_borrow_mut_lamports()? = payer.lamports().checked_add(rent)
        .ok_or(OrderingError::WrongLockAccount)?;
    **lock.try_borrow_mut_lamports()? = 0;
    lock.assign(&anchor_lang::system_program::ID);
    lock.resize(0)?;
    Ok(())
}

/// Create a lock account at its address, paid by the submitter. **An address someone has already
/// funded is not refused**: `create_account` would fail on it, which would let anyone who sends a
/// lamport to a nullifier's address block that contract for ever. It is topped up, allocated and
/// assigned instead.
fn create_lock<'info>(lock: &AccountInfo<'info>, payer: &AccountInfo<'info>,
    system_program: &AccountInfo<'info>, seeds: &[&[u8]]) -> Result<()>
{
    use anchor_lang::system_program::{allocate, assign, create_account, transfer, Allocate, Assign,
        CreateAccount, Transfer};
    let space = 8 + Lock::INIT_SPACE;
    let needed = Rent::get()?.minimum_balance(space);
    let signer: &[&[&[u8]]] = &[seeds];
    if lock.lamports() == 0 {
        create_account(CpiContext::new_with_signer(system_program.key(),
            CreateAccount { from: payer.clone(), to: lock.clone() }, signer),
            needed, space as u64, &crate::ID)?;
    } else {
        let short = needed.saturating_sub(lock.lamports());
        if short > 0 {
            transfer(CpiContext::new(system_program.key(),
                Transfer { from: payer.clone(), to: lock.clone() }), short)?;
        }
        allocate(CpiContext::new_with_signer(system_program.key(),
            Allocate { account_to_allocate: lock.clone() }, signer), space as u64)?;
        assign(CpiContext::new_with_signer(system_program.key(),
            Assign { account_to_assign: lock.clone() }, signer), &crate::ID)?;
    }
    Ok(())
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let bytes = data.get(at..at + 2).ok_or(OrderingError::MalformedReceipt)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// Every pin the design lists. The index pins are what stop a receipt pointing its offsets at
/// another instruction's key and message.
///
/// **The deadline is issue #128's D1**: a relay deletes a batch nobody ordered once the chain's
/// record time has passed its receipt's `not_after`, which is safe only because no order can land
/// after it. `record_time` is the stamp this order would take, so the comparison is the one
/// `max_record_time` uses.
fn check_receipt(data: &[u8], relay: &Pubkey, root: &[u8; 32], submitter: &Pubkey, record_time: i64)
    -> Result<()>
{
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
    require!(&message[32..64] == submitter.as_ref(), OrderingError::WrongSubmitter);
    let not_after = i64::from_le_bytes(message[64..72].try_into().expect("eight bytes"));
    require!(record_time <= not_after, OrderingError::ReceiptExpired);
    Ok(())
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub relay: Pubkey,
    pub next: u64,
    pub bump: u8,
    /// Piece 4. The one key that may release, the synchronizer's chain keypair under T6.
    pub mediator: Pubkey,
    /// Piece 4, N9's `D`, **in microseconds of record time** since issue #310 (it counted
    /// sequences before): a lock may be taken over by an order whose record time is strictly
    /// past the lock's `taken_at` plus this.
    pub lock_ttl: u64,
    /// The ledger time design's L1: the last record time stamped, in microseconds since the Unix
    /// epoch. The next stamp is never below it, so record time never goes backwards.
    pub record_time: i64,
}

/// What `order` returns, as its return data: the sequence it assigned and the record time it
/// stamped, sixteen Borsh bytes.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ordered {
    pub sequence: u64,
    pub record_time: i64,
}

/// One held nullifier (piece 4, N10). Its address is `[b"lock", counter, nullifier]`, so the
/// account's existence is the check and nothing scans.
#[account]
#[derive(InitSpace)]
pub struct Lock {
    /// The sequence of the request holding it.
    pub holder: u64,
    /// Who paid its rent, and gets it back at release.
    pub payer: Pubkey,
    pub bump: u8,
    /// Issue #310: the record time of the order that took it, in microseconds. Last, so the
    /// holder and payer keep their offsets.
    pub taken_at: i64,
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
    /// Writable, because it pays the rent of every lock account it creates.
    #[account(mut)]
    pub submitter: Signer<'info>,
    #[account(mut, seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump)]
    pub counter: Account<'info, Counter>,
    /// CHECK: the address pin is the whole check; rule 4 reads it through the sysvar crate.
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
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
    #[msg("the receipt's message must be exactly root, submitter and deadline")]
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
    #[msg("a request in flight holds this nullifier")]
    NullifierHeld,
    #[msg("one order declares this nullifier twice")]
    DuplicateNullifier,
    #[msg("only the counter's mediator may release locks")]
    NotTheMediator,
    #[msg("the released request no longer holds this lock")]
    StaleRelease,
    #[msg("a lock account is not at its nullifier's address, or names another payer")]
    WrongLockAccount,
    #[msg("the cluster's clock does not fit in microseconds")]
    ClockOutOfRange,
    #[msg("the request reached the counter after its max_record_time")]
    OrderedTooLate,
    /// Issue #128, D1. Last, so no earlier variant is renumbered.
    #[msg("the order reached the counter after its receipt's deadline")]
    ReceiptExpired,
}
