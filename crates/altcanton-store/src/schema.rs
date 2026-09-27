/// Idempotent DDL run at startup. Node uniqueness constraints only — these work
/// in Neo4j Community Edition. Relationship-uniqueness constraints would require
/// Enterprise and, on read-committed isolation, would not by themselves close the
/// snapshot-to-commit window. Single-archival (§9) is instead enforced in `commit`
/// (Task 10) by locking the target and guarding on the absence of a CONSUMES edge.
pub const CONSTRAINTS: &[&str] = &[
    "CREATE CONSTRAINT contract_id_unique IF NOT EXISTS \
     FOR (c:Created) REQUIRE c.contract_id IS UNIQUE",
    // An offset is unique within one ordering authority, not across them: every
    // authority numbers its sequences from 0, so two domains meet on the same
    // integer at their first transaction. `bootstrap` drops the single-property
    // `tx_offset_unique` this replaced, which a store bootstrapped before piece 2a
    // still carries.
    "CREATE CONSTRAINT tx_domain_offset_unique IF NOT EXISTS \
     FOR (t:Transaction) REQUIRE (t.domain, t.offset) IS UNIQUE",
    "CREATE CONSTRAINT party_id_unique IF NOT EXISTS \
     FOR (p:Party) REQUIRE p.party_id IS UNIQUE",
    // Piece 3. A topology transaction is placed by its domain, the sequence that
    // ordered it, and its position among the topology transactions of that
    // sequence, which is the order a restarted participant folds them in.
    "CREATE CONSTRAINT topology_domain_offset_position_unique IF NOT EXISTS \
     FOR (t:TopologyTransaction) REQUIRE (t.domain, t.offset, t.position) IS UNIQUE",
];
