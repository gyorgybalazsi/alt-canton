//! The ACS commitments design's store half (ACS-2, S1 and S2): a domain's
//! digests, its periods, the commitments owed and not yet sent, every received
//! commitment, and the two reads of active contracts.
//!
//! **Written in a script of its own, after the apply that changed it**, not in
//! the apply's script as the design's A2 first said. Before an apply that
//! changes a digest, [`mark_pending`] writes the sequence as `pending_seq`, and
//! the save after it clears the mark. A mark found at start is the crash
//! window between the two writes, and only there are the digests rebuilt
//! from the active contracts (`altcanton-participant::commitment`). That keeps
//! the commitment check out of every apply path's script, which is the
//! coupling the original request asked to keep small, at the cost of one
//! small write before each such apply.
//!
//! Periods and owed sends are stored as compact byte strings, one per peer and
//! one per send, because nothing queries inside them.

use crate::store::ParticipantStore;
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_store::reads::latest_move;
use altcanton_store::script::{self, bytes, int, rows, string, Row, Script};
use altcanton_store::SurrealStore;
use altcanton_validation::commitment::{AcsCommitment, ActiveContract, LtHash, Period,
    PeriodState, Tracked};
use altcanton_validation::hash::Hash;
use altcanton_validation::StoreError;
use std::collections::{BTreeMap, BTreeSet};

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// A commitment this participant owes a peer and has not yet had ordered: the
/// send watermark of A2, one row per send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingSend {
    pub peer: String,
    pub from_exclusive: i64,
    pub to_inclusive: i64,
    pub digest: Hash,
}

/// What [`load_commitments`] reads for one domain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredCommitments {
    /// The last sequence the stored state covers, `None` when nothing is stored.
    pub through_seq: Option<u64>,
    /// A sequence whose apply was about to change the digests, and whose
    /// digests were not yet saved: the crash window.
    pub pending_seq: Option<u64>,
    /// The last checkpoint closed, `E_prev`.
    pub e_prev: Option<i64>,
    pub parties: BTreeMap<PartyId, Tracked>,
    pub participants: BTreeMap<String, Tracked>,
    pub periods: BTreeMap<String, Vec<Period>>,
    pub pending: Vec<PendingSend>,
}

/// One write of a domain's commitment state. Each digest key listed is written
/// as given, and `None` deletes it. Each peer listed in `periods` has its
/// periods replaced. `settles` clears the mark [`mark_pending`] wrote.
#[derive(Default)]
pub struct CommitmentWrite<'a> {
    pub through_seq: u64,
    pub settles: bool,
    pub e_prev: Option<i64>,
    pub parties: Vec<(PartyId, Option<&'a Tracked>)>,
    pub participants: Vec<(String, Option<&'a Tracked>)>,
    pub periods: Vec<(String, &'a [Period])>,
    pub add_pending: Vec<PendingSend>,
}

const PERIOD_BYTES: usize = 8 + 8 + 32 + 1;

fn state_byte(s: PeriodState) -> u8 {
    match s { PeriodState::Outstanding => 1, PeriodState::Matched => 2, PeriodState::Mismatched => 3 }
}

/// A peer's periods as the bytes the store keeps.
pub fn encode_periods(ps: &[Period]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ps.len() * PERIOD_BYTES);
    for p in ps {
        out.extend_from_slice(&p.from_exclusive.to_be_bytes());
        out.extend_from_slice(&p.to_inclusive.to_be_bytes());
        out.extend_from_slice(&p.digest.0);
        out.push(state_byte(p.state));
    }
    out
}

/// The inverse of [`encode_periods`]; a length or a state byte it does not
/// know is a store error, never a silently dropped period.
pub fn decode_periods(b: &[u8]) -> Result<Vec<Period>, StoreError> {
    if !b.len().is_multiple_of(PERIOD_BYTES) {
        return Err(backend(format!("stored periods are {} bytes, not a multiple of {PERIOD_BYTES}", b.len())));
    }
    b.as_chunks::<PERIOD_BYTES>().0.iter().map(|c| {
        let state = match c[48] {
            1 => PeriodState::Outstanding,
            2 => PeriodState::Matched,
            3 => PeriodState::Mismatched,
            n => return Err(backend(format!("a stored period has state {n}"))),
        };
        Ok(Period {
            from_exclusive: i64::from_be_bytes(c[0..8].try_into().expect("8 bytes")),
            to_inclusive: i64::from_be_bytes(c[8..16].try_into().expect("8 bytes")),
            digest: Hash(c[16..48].try_into().expect("32 bytes")),
            state,
        })
    }).collect()
}

fn digest_of(r: &Row<'_>) -> Result<Tracked, StoreError> {
    let digest = LtHash::from_bytes(&r.bytes("digest")?)
        .ok_or_else(|| backend("a stored ACS digest is not 2048 bytes"))?;
    Ok(Tracked { digest, changed_at: r.i64("changed_at")? })
}

fn hash_of(b: &[u8]) -> Result<Hash, StoreError> {
    Ok(Hash(b.try_into().map_err(|_| backend("a stored commitment digest is not 32 bytes"))?))
}

/// Everything stored for `domain`'s commitments.
pub async fn load_commitments(store: &SurrealStore, domain: &DomainId)
    -> Result<StoredCommitments, StoreError>
{
    let mut s = Script::new();
    let d = s.bind(string(domain.as_str()));
    let st = s.stmt(format!("RETURN (SELECT through_seq, pending_seq, e_prev FROM type::record('acs_state', [{d}]))[0]"));
    let pa = s.stmt(format!("SELECT party, digest, changed_at FROM acs_party_digest WHERE domain = {d}"));
    let pp = s.stmt(format!("SELECT participant, digest, changed_at FROM acs_participant_digest WHERE domain = {d}"));
    let pe = s.stmt(format!("SELECT peer, periods FROM acs_period WHERE domain = {d}"));
    let pn = s.stmt(format!(
        "SELECT peer, from_exclusive, to_inclusive, digest FROM acs_pending WHERE domain = {d} \
         ORDER BY to_inclusive, peer"));
    let mut response = store.run(s).await?;
    let mut out = StoredCommitments::default();
    let state = script::take(&mut response, st)?;
    if !matches!(state, surrealdb::types::Value::None | surrealdb::types::Value::Null) {
        let r = Row::of(&state)?;
        out.through_seq = r.opt_i64("through_seq")?.map(u64::try_from).transpose().map_err(backend)?;
        out.pending_seq = r.opt_i64("pending_seq")?.map(u64::try_from).transpose().map_err(backend)?;
        out.e_prev = r.opt_i64("e_prev")?;
    }
    let v = script::take(&mut response, pa)?;
    for r in rows(&v)? {
        out.parties.insert(PartyId(r.str("party")?), digest_of(&r)?);
    }
    let v = script::take(&mut response, pp)?;
    for r in rows(&v)? {
        out.participants.insert(r.str("participant")?, digest_of(&r)?);
    }
    let v = script::take(&mut response, pe)?;
    for r in rows(&v)? {
        out.periods.insert(r.str("peer")?, decode_periods(&r.bytes("periods")?)?);
    }
    let v = script::take(&mut response, pn)?;
    for r in rows(&v)? {
        out.pending.push(PendingSend { peer: r.str("peer")?, from_exclusive: r.i64("from_exclusive")?,
            to_inclusive: r.i64("to_inclusive")?, digest: hash_of(&r.bytes("digest")?)? });
    }
    Ok(out)
}

/// One write of `domain`'s commitment state, as one script.
pub async fn save_commitments(store: &SurrealStore, domain: &DomainId, w: &CommitmentWrite<'_>)
    -> Result<(), StoreError>
{
    let mut s = Script::transaction();
    let d = s.bind(string(domain.as_str()));
    let through = s.bind(int(i64::try_from(w.through_seq).map_err(backend)?));
    let e_prev = s.bind(script::opt(w.e_prev.map(int)));
    let settle = if w.settles { ", pending_seq = NONE" } else { "" };
    s.stmt(format!("UPSERT type::record('acs_state', [{d}]) SET domain = {d}, \
        through_seq = {through}, e_prev = {e_prev}{settle} RETURN NONE"));
    for (party, t) in &w.parties {
        let p = s.bind(string(party.0.clone()));
        match t {
            Some(t) => {
                let dg = s.bind(bytes(t.digest.to_bytes()));
                let at = s.bind(int(t.changed_at));
                s.stmt(format!("UPSERT type::record('acs_party_digest', [{d}, {p}]) SET domain = {d}, \
                    party = {p}, digest = {dg}, changed_at = {at} RETURN NONE"));
            }
            None => { s.stmt(format!("DELETE type::record('acs_party_digest', [{d}, {p}]) RETURN NONE")); }
        }
    }
    for (peer, t) in &w.participants {
        let q = s.bind(string(peer.clone()));
        match t {
            Some(t) => {
                let dg = s.bind(bytes(t.digest.to_bytes()));
                let at = s.bind(int(t.changed_at));
                s.stmt(format!("UPSERT type::record('acs_participant_digest', [{d}, {q}]) SET domain = {d}, \
                    participant = {q}, digest = {dg}, changed_at = {at} RETURN NONE"));
            }
            None => { s.stmt(format!("DELETE type::record('acs_participant_digest', [{d}, {q}]) RETURN NONE")); }
        }
    }
    for (peer, ps) in &w.periods {
        let q = s.bind(string(peer.clone()));
        let b = s.bind(bytes(encode_periods(ps)));
        s.stmt(format!("UPSERT type::record('acs_period', [{d}, {q}]) SET domain = {d}, peer = {q}, \
            periods = {b} RETURN NONE"));
    }
    for p in &w.add_pending {
        let q = s.bind(string(p.peer.clone()));
        let f = s.bind(int(p.from_exclusive));
        let t = s.bind(int(p.to_inclusive));
        let dg = s.bind(bytes(p.digest.0.to_vec()));
        s.stmt(format!("UPSERT type::record('acs_pending', [{d}, {q}, {t}]) SET domain = {d}, peer = {q}, \
            from_exclusive = {f}, to_inclusive = {t}, digest = {dg} RETURN NONE"));
    }
    store.run(s).await?;
    Ok(())
}

/// Mark `seq` as an apply about to change `domain`'s digests, before its
/// write. The save after the apply clears it.
pub async fn mark_pending(store: &SurrealStore, domain: &DomainId, seq: u64) -> Result<(), StoreError> {
    let mut s = Script::transaction();
    let d = s.bind(string(domain.as_str()));
    let q = s.bind(int(i64::try_from(seq).map_err(backend)?));
    s.stmt(format!("UPSERT type::record('acs_state', [{d}]) SET domain = {d}, pending_seq = {q} RETURN NONE"));
    store.run(s).await?;
    Ok(())
}

/// The send watermark moves: the commitments named have been ordered.
pub async fn sent(store: &SurrealStore, domain: &DomainId, sends: &[PendingSend]) -> Result<(), StoreError> {
    let mut s = Script::transaction();
    let d = s.bind(string(domain.as_str()));
    for p in sends {
        let q = s.bind(string(p.peer.clone()));
        let t = s.bind(int(p.to_inclusive));
        s.stmt(format!("DELETE type::record('acs_pending', [{d}, {q}, {t}]) RETURN NONE"));
    }
    store.run(s).await?;
    Ok(())
}

/// Keep a received commitment that passed its checks, the non-repudiation
/// evidence of item 6. Keyed by sender, period and digest, so a commitment
/// resent after the sender's restart is kept once, and a second, different
/// digest for one period is kept beside the first rather than over it.
pub async fn record_received(store: &SurrealStore, seq: u64, c: &AcsCommitment) -> Result<(), StoreError> {
    let mut s = Script::transaction();
    let d = s.bind(string(c.domain.as_str()));
    let q = s.bind(string(c.sender.clone()));
    let f = s.bind(int(c.from_exclusive));
    let t = s.bind(int(c.to_inclusive));
    let dg = s.bind(bytes(c.digest.0.to_vec()));
    let sig = s.bind(bytes(c.signature.canonical()));
    let at = s.bind(int(i64::try_from(seq).map_err(backend)?));
    s.stmt(format!("UPSERT type::record('acs_received', [{d}, {q}, {f}, {t}, {dg}]) SET domain = {d}, \
        sender = {q}, from_exclusive = {f}, to_inclusive = {t}, digest = {dg}, signature = {sig}, \
        received_seq = {at} RETURN NONE"));
    store.run(s).await?;
    Ok(())
}

/// The received commitments kept for `domain`, oldest period first.
pub async fn received(store: &SurrealStore, domain: &DomainId) -> Result<Vec<(String, i64, i64, Hash)>, StoreError> {
    let mut s = Script::new();
    let d = s.bind(string(domain.as_str()));
    let i = s.stmt(format!("SELECT sender, from_exclusive, to_inclusive, digest FROM acs_received \
        WHERE domain = {d} ORDER BY to_inclusive, sender"));
    let mut response = store.run(s).await?;
    let v = script::take(&mut response, i)?;
    rows(&v)?.iter().map(|r| Ok((r.str("sender")?, r.i64("from_exclusive")?, r.i64("to_inclusive")?,
        hash_of(&r.bytes("digest")?)?))).collect()
}

/// The contracts active on `domain`: created or assigned there, not archived,
/// and not in transit. With `party`, only those it is a stakeholder of (H4's
/// local case); without, all of them (S2).
pub async fn active_contracts(store: &ParticipantStore, domain: &DomainId, party: Option<&PartyId>)
    -> Result<Vec<ActiveContract>, StoreError>
{
    // One transaction, so the two parts below read one state of the store.
    let mut s = Script::transaction();
    let d = s.bind(string(domain.as_str()));
    let filter = match party {
        Some(p) => {
            let p = s.bind(string(p.0.clone()));
            format!(" AND ({p} IN ->signatory->party.party_id OR {p} IN ->observer->party.party_id)")
        }
        None => String::new(),
    };
    // Issue #401: where a contract sits is read off its reassignment halves, never off
    // `created`, which no reassignment changes. Two disjoint parts:
    // - **never moved**: no half is linked, so it sits where it entered this store,
    //   `created.domain`. Two edge counts per contract are all this part adds;
    // - **moved**: only a deciding assignment to `d` places it on `d`, so the candidates
    //   are the contracts some assignment to `d` names, and `latest_move` decides each.
    //   This part costs the store's assignments, not its contracts.
    let fields = "contract_id, array::distinct(->signatory->party.party_id) AS sigs, \
        array::distinct(->observer->party.party_id) AS obs";
    let unmoved = s.stmt(format!(
        "SELECT {fields}, 0 AS counter FROM created WHERE domain = {d} AND array::len(<-consumes) = 0 \
         AND array::len(<-unassigns) = 0 AND array::len(<-assigns) = 0{filter}"));
    let to_d = s.let_var(format!("array::distinct((SELECT VALUE out FROM assigns WHERE in.target = {d}))"));
    let moved = s.stmt(format!(
        "SELECT contract_id, sigs, obs, mv.counter AS counter \
         FROM (SELECT {fields}, {mv} AS mv FROM {to_d} WHERE array::len(<-consumes) = 0{filter}) \
         WHERE mv.kind = 'assign' AND mv.target = {d}", mv = latest_move("id")));
    let mut response = store.inner.run(s).await?;
    let (unmoved, moved) = (script::take(&mut response, unmoved)?, script::take(&mut response, moved)?);
    let (unmoved, moved) = (rows(&unmoved)?, rows(&moved)?);
    // Sorted by contract id, as one `ORDER BY contract_id` answered before.
    let mut out = unmoved.iter().chain(moved.iter()).map(|r| {
        let stakeholders: BTreeSet<PartyId> = r.strs("sigs")?.into_iter().chain(r.strs("obs")?)
            .map(PartyId).collect();
        Ok(ActiveContract { contract: ContractId(r.str("contract_id")?),
            counter: u64::try_from(r.i64("counter")?).map_err(backend)?, stakeholders })
    }).collect::<Result<Vec<_>, StoreError>>()?;
    out.sort_by(|a, b| a.contract.0.cmp(&b.contract.0));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every state and every field differs between the two periods, so a
    /// dropped or swapped field fails the round trip.
    #[test]
    fn periods_round_trip_through_their_bytes() {
        let ps = vec![
            Period { from_exclusive: -3, to_inclusive: 60_000_000, digest: Hash([7; 32]), state: PeriodState::Outstanding },
            Period { from_exclusive: 60_000_000, to_inclusive: 120_000_000, digest: Hash([9; 32]), state: PeriodState::Matched },
            Period { from_exclusive: 120_000_000, to_inclusive: 180_000_000, digest: Hash([4; 32]), state: PeriodState::Mismatched },
        ];
        assert_eq!(decode_periods(&encode_periods(&ps)).unwrap(), ps);
        assert!(decode_periods(&[0; 48]).is_err());
        let mut bad = encode_periods(&ps[..1]);
        bad[48] = 0;
        assert!(decode_periods(&bad).is_err());
    }
}
