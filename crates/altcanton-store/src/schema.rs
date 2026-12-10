//! Every table, relation and index, defined at startup. Each statement is idempotent.
//!
//! **A natural key is a record id**, so the uniqueness Neo4j held as a constraint is the
//! id itself, and a second `CREATE` of it fails:
//!
//! | Table | Record id |
//! |---|---|
//! | `created` | the contract id |
//! | `transaction` | `[domain, offset]`: an offset is unique within one ordering authority, not across them, since every authority numbers from 0 |
//! | `exercised`, `fetched` | `[domain, offset, preorder index]` |
//! | `party` | the party id |
//! | `counter` | `[name]` for Layer 1's offset counter, a participant's offset (`ledger_offset`, #260) and its pruning marks (`pruned_up_to`, #254), `[name, domain]` for a participant's watermark |
//! | `topology_transaction` | `[domain, offset, position]`: piece 3's place of a topology transaction, which is the order a restarted participant folds them in |
//! | `reassignment` | `[domain, offset]` |
//! | `dedup` | `[user id, command id, sorted act-as parties]` (the user id since #317's A2, D7, empty under `--auth none`): a participant's command deduplication record, a document outside the event graph (`altcanton_view::dedup`) |
//! | `acs_state` | `[domain]`: the ACS commitment state's covered sequence, last checkpoint and crash-window mark (`altcanton_view::commitment`) |
//! | `acs_party_digest`, `acs_participant_digest` | `[domain, party]` and `[domain, participant]`: the current digests |
//! | `acs_period` | `[domain, peer]`: that peer's periods, as bytes |
//! | `acs_pending` | `[domain, peer, period end]`: a commitment owed and not yet ordered |
//! | `acs_received` | `[domain, sender, period start, period end, digest]`: a received commitment, kept as evidence |
//! | `acs_no_wait` | `[domain, participant]`: a counter-participant whose commitments the pruning gate does not wait for (#254, `altcanton_view::prune`) |
//! | `active` | `[contract id, domain, activation offset]`: an activation still open at the ledger end, the ACS's head (#338, `altcanton_view::acs_facts`) |
//! | `ledger_user` | the user id: one of the participant's users (#317's D4, `altcanton_view::users`) |
//! | `user_right` | `[user id, kind, party]`: one right a user holds, `party` empty for a right that names none |
//! | `package` | the package id, in hex: a package the participant has taken, its bytes beside it (#315's R10, `altcanton_view::packages`) |
//! | `deactivation` | `[deactivation offset, contract id, domain, activation offset]`: a closed activation, keyed so that the ones closed after an offset are one key range |
//!
//! **An edge's id is `[in, out]`**, with a unique index on `in, out`, so writing an edge
//! twice is idempotent the way Neo4j's `MERGE` was.
//!
//! **`consumes` is unique on `out` alone**, so the schema itself refuses a second
//! archival of one contract. Neo4j Community Edition has no relationship constraint, and
//! single archival rested on a lock and a guarded write in `commit`; those remain, and
//! this index stands behind them. **Never write `consumes` with `INSERT … IGNORE`**:
//! IGNORE swallows a unique-index violation as well as a duplicate id, measured against
//! SurrealDB 4.0.1 and again against 4.1.0 (2026-12-10), so the second archival would vanish
//! rather than fail.
pub const SCHEMA: &str = "
DEFINE TABLE IF NOT EXISTS transaction TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS created TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS exercised TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS fetched TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS party TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS counter TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS topology_transaction TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS reassignment TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS dedup TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acs_state TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acs_party_digest TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acs_participant_digest TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acs_period TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acs_pending TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acs_received TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acs_no_wait TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS active TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS deactivation TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS ledger_user TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS user_right TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS package TYPE NORMAL SCHEMALESS;
DEFINE TABLE IF NOT EXISTS action TYPE RELATION IN transaction OUT created | exercised | fetched SCHEMALESS;
DEFINE TABLE IF NOT EXISTS consequence TYPE RELATION IN exercised OUT created | exercised | fetched SCHEMALESS;
DEFINE TABLE IF NOT EXISTS target TYPE RELATION IN exercised | fetched OUT created SCHEMALESS;
DEFINE TABLE IF NOT EXISTS consumes TYPE RELATION IN exercised OUT created SCHEMALESS;
DEFINE TABLE IF NOT EXISTS signatory TYPE RELATION IN created OUT party SCHEMALESS;
DEFINE TABLE IF NOT EXISTS observer TYPE RELATION IN created OUT party SCHEMALESS;
DEFINE TABLE IF NOT EXISTS acted TYPE RELATION IN exercised | fetched OUT party SCHEMALESS;
DEFINE TABLE IF NOT EXISTS choice_observer TYPE RELATION IN exercised OUT party SCHEMALESS;
DEFINE TABLE IF NOT EXISTS requested TYPE RELATION IN party OUT transaction | reassignment SCHEMALESS;
DEFINE TABLE IF NOT EXISTS hosts TYPE RELATION IN topology_transaction OUT party SCHEMALESS;
DEFINE TABLE IF NOT EXISTS keys TYPE RELATION IN topology_transaction OUT party SCHEMALESS;
DEFINE TABLE IF NOT EXISTS unassigns TYPE RELATION IN reassignment OUT created SCHEMALESS;
DEFINE TABLE IF NOT EXISTS assigns TYPE RELATION IN reassignment OUT created SCHEMALESS;
DEFINE INDEX IF NOT EXISTS action_in_out ON action FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS consequence_in_out ON consequence FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS target_in_out ON target FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS consumes_out ON consumes FIELDS out UNIQUE;
DEFINE INDEX IF NOT EXISTS signatory_in_out ON signatory FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS observer_in_out ON observer FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS acted_in_out ON acted FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS choice_observer_in_out ON choice_observer FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS requested_in_out ON requested FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS hosts_in_out ON hosts FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS keys_in_out ON keys FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS unassigns_in_out ON unassigns FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS assigns_in_out ON assigns FIELDS in, out UNIQUE;
DEFINE INDEX IF NOT EXISTS topology_domain ON topology_transaction FIELDS domain;
DEFINE INDEX IF NOT EXISTS dedup_root ON dedup FIELDS domain, root_hash;
DEFINE INDEX IF NOT EXISTS dedup_at ON dedup FIELDS at;
DEFINE INDEX IF NOT EXISTS transaction_ledger_offset ON transaction FIELDS ledger_offset;
DEFINE INDEX IF NOT EXISTS reassignment_ledger_offset ON reassignment FIELDS ledger_offset;
DEFINE INDEX IF NOT EXISTS transaction_domain_record_time ON transaction FIELDS domain, record_time;
DEFINE INDEX IF NOT EXISTS reassignment_domain_record_time ON reassignment FIELDS domain, record_time;
DEFINE INDEX IF NOT EXISTS reassignment_contract ON reassignment FIELDS contract_id;
DEFINE INDEX IF NOT EXISTS created_ledger_offset ON created FIELDS ledger_offset;
DEFINE INDEX IF NOT EXISTS created_contract ON created FIELDS contract_id;
DEFINE INDEX IF NOT EXISTS exercised_ledger_offset ON exercised FIELDS ledger_offset;
DEFINE INDEX IF NOT EXISTS exercised_contract ON exercised FIELDS contract_id;
DEFINE INDEX IF NOT EXISTS fetched_ledger_offset ON fetched FIELDS ledger_offset;
DEFINE INDEX IF NOT EXISTS active_contract ON active FIELDS contract_id;
DEFINE INDEX IF NOT EXISTS user_right_user ON user_right FIELDS user;
";
