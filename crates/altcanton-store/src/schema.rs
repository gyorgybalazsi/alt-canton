/// Idempotent DDL run at startup. Node uniqueness constraints only — these work
/// in Neo4j Community Edition. Relationship-uniqueness constraints would require
/// Enterprise and, on read-committed isolation, would not by themselves close the
/// snapshot-to-commit window. Single-archival (§9) is instead enforced in `commit`
/// (Task 10) by locking the target and guarding on the absence of a CONSUMES edge.
pub const CONSTRAINTS: &[&str] = &[
    "CREATE CONSTRAINT contract_id_unique IF NOT EXISTS \
     FOR (c:Created) REQUIRE c.contract_id IS UNIQUE",
    "CREATE CONSTRAINT tx_offset_unique IF NOT EXISTS \
     FOR (t:Transaction) REQUIRE t.offset IS UNIQUE",
    "CREATE CONSTRAINT party_id_unique IF NOT EXISTS \
     FOR (p:Party) REQUIRE p.party_id IS UNIQUE",
];
