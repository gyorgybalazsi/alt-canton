use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

macro_rules! string_id {
    ($name:ident) => {
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
    };
}

string_id!(PartyId);
string_id!(ContractId);

/// Names one template: the package that defines it, and its name in that
/// package. Two fields rather than one `#`-joined string, so `derive_contract_id`
/// commits to where the parts divide and no layer has to parse.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct CodeRef { pub module: String, pub name: String }

impl CodeRef {
    /// Module first, then name. `CodeRef::new("iou", "Iou")` names template `Iou`
    /// in package `iou`.
    pub fn new(module: impl Into<String>, name: impl Into<String>) -> Self {
        Self { module: module.into(), name: name.into() }
    }
}

/// Renders `module#name`, for messages and log lines. One-way: nothing parses it
/// back, and there is deliberately no `FromStr`.
impl std::fmt::Display for CodeRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}#{}", self.module, self.name)
    }
}

/// The code a contract runs: the SHA-256 of its component's bytes (code-identity
/// design C1, 2026-12-01). The fixtures build byte for byte the same on every host,
/// so the hash is a stable name for one build. A `CodeRef` names a template inside
/// a package; the package id says which build of that package.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PackageId(pub [u8; 32]);

impl PackageId {
    /// The package id of a component's bytes.
    pub fn of_bytes(bytes: &[u8]) -> Self { PackageId(Sha256::digest(bytes).into()) }

    /// Lowercase hex, 64 characters.
    pub fn to_hex(&self) -> String { hex(&self.0) }

    /// The inverse of [`PackageId::to_hex`]. `None` unless exactly 64 hex characters.
    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 64 { return None; }
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(PackageId(out))
    }
}

/// The first 12 hex characters, for messages. The full id is `to_hex`.
impl std::fmt::Display for PackageId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.to_hex()[..12])
    }
}
impl std::fmt::Debug for PackageId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PackageId({})", self.to_hex())
    }
}

pub const SOURCE_DS: &[u8] = b"altcanton-source-bundle-v1";

/// The source a package was built from: the hash of its source bundle (the overflow guarantee
/// design, O2). An operator vets a package after rebuilding it from that bundle, and the vetting
/// names the bundle, so a second operator can check the same source.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SourceId(pub [u8; 32]);

impl SourceId {
    /// `SHA-256(DS ‖ n ‖ (path ‖ contents)…)` over a bundle's files, each part length-prefixed and
    /// the files in byte order of their paths, so neither the order the files were read in nor a
    /// boundary between a path and its contents can change the hash. A path is relative, with `/`
    /// between its parts, whatever the host's separator.
    pub fn of_files(files: &[(String, Vec<u8>)]) -> Self {
        let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
        sorted.sort_unstable_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let mut h = Sha256::new();
        h.update(SOURCE_DS);
        h.update((sorted.len() as u32).to_be_bytes());
        for (path, contents) in sorted {
            put_lp(&mut h, path.as_bytes());
            put_lp(&mut h, contents);
        }
        SourceId(h.finalize().into())
    }

    /// Lowercase hex, 64 characters.
    pub fn to_hex(&self) -> String { hex(&self.0) }

    /// The inverse of [`SourceId::to_hex`]. `None` unless exactly 64 hex characters.
    pub fn from_hex(s: &str) -> Option<Self> { PackageId::from_hex(s).map(|p| SourceId(p.0)) }
}

impl std::fmt::Display for SourceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.to_hex()[..12])
    }
}
impl std::fmt::Debug for SourceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SourceId({})", self.to_hex())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Offset(pub i64);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Seed(pub [u8; 32]);

impl Seed { pub const ZERO: Seed = Seed([0u8; 32]); }

/// A contract's salt (the ledger time design, L4): `SHA-256(SALT_DS ‖ node_seed)`.
/// An input contract carries it, so a participant that never saw the create can
/// recompute the contract's id, and it reveals nothing of the seed it came from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Salt(pub [u8; 32]);

pub const SALT_DS: &[u8] = b"altcanton-contract-salt-v1";

/// The salt of the create whose node seed is `node_seed`.
///
/// Canton authenticates a contract the same way, with a salt the id commits to and
/// the contract carries (`ContractAuthenticationData`, `UnicumGenerator.recomputeUnicum`,
/// read 2026-12-03 at `3694e3f`). Canton's salt is an HMAC keyed by the view's salt
/// (`ContractSalt.createV1`). The node seed already binds the transaction and the
/// create's position (§6.4), so one hash of it gives the same two properties: unique
/// per create, and unlinkable to any other node's secret.
pub fn derive_salt(node_seed: &Seed) -> Salt {
    let mut h = Sha256::new();
    h.update(SALT_DS);
    h.update(node_seed.0);
    Salt(h.finalize().into())
}

pub const CID_DS: &[u8] = b"altcanton-cid-v3";

/// Authenticated, content-addressed contract id (§4.1, and the ledger time design, L4):
/// `SHA-256(DS ‖ salt ‖ created_at ‖ package ‖ module ‖ name ‖ args_canonical ‖ sigs ‖ obs)`,
/// hex-rendered. Party sets are sorted (they are sets). All variable-length
/// fields are length-prefixed, so the module/name split is committed to: the pair
/// `("a", "b#c")` and the pair `("a#b", "c")` give different ids.
///
/// The salt derives from the node seed, which carries the create's position in the
/// transaction tree (§6.4), so a participant holding one subtree can re-derive every
/// id inside it from that subtree's top seed. Every input in it is checked from the
/// salt alone. `created_at` is the ledger time of the creating transaction, in
/// microseconds since the epoch.
pub fn derive_contract_id(
    salt: &Salt, created_at: i64, package: &PackageId, code_ref: &CodeRef, args_canonical: &[u8],
    signatories: &[PartyId], observers: &[PartyId],
) -> ContractId {
    let mut h = Sha256::new();
    h.update(CID_DS);
    // The salt, the time and the package are fixed-width, so they need no length
    // prefix: the next field's prefix still starts at a fixed offset.
    h.update(salt.0);
    h.update(created_at.to_be_bytes());
    h.update(package.0);
    put_lp(&mut h, code_ref.module.as_bytes());
    put_lp(&mut h, code_ref.name.as_bytes());
    put_lp(&mut h, args_canonical);
    put_parties(&mut h, signatories);
    put_parties(&mut h, observers);
    let digest = h.finalize();
    ContractId(hex(digest.as_slice()))
}

pub const SEED_DS: &[u8] = b"altcanton-node-seed-v1";

/// A node's seed, from its parent's seed and its position among that parent's
/// consequences (§6.4): `SHA-256(DS ‖ parent ‖ position)`. The transaction's own
/// seed stands as the parent of every root action, so a create's id depends on the
/// whole path down to it and on no transaction-wide counter.
///
/// Its own domain separator keeps a node seed from colliding with a contract id
/// computed over the same bytes, the way `CID_DS` does for ids.
pub fn derive_node_seed(parent: &Seed, position: u32) -> Seed {
    let mut h = Sha256::new();
    h.update(SEED_DS);
    h.update(parent.0);
    h.update(position.to_be_bytes());
    let out: [u8; 32] = h.finalize().into();
    Seed(out)
}

/// Domain separator of [`derive_transaction_seed`].
pub const TX_SEED_DS: &[u8] = b"altcanton-tx-seed-v1";

/// The transaction's seed, which stands as the parent of every root action:
/// `SHA-256(DS ‖ entropy ‖ len ‖ participant ‖ client)`.
///
/// The submitting participant derives it, so a contract id is fresh and blinded
/// whatever seed the client sent. `entropy` is the participant's own 32 random
/// bytes, drawn per request; `participant` is its id; `client` is the request's
/// seed. A client that reuses a seed, or picks a guessable one, then still gets
/// fresh ids, and a non-witness cannot test a guessed contract against one.
///
/// Derived from Canton, read 2026-11-30 at commit 3694e3f: the participant draws
/// the submission seed itself (`SubmissionSeed.generate`, ledger-api-core's
/// `platform/apiserver/SubmissionSeed.scala`), and
/// `Hash.deriveTransactionSeed` (daml-lf `crypto/Hash.scala`) keys it with the
/// participant id and the preparation time. alt-canton has no preparation time,
/// so the participant's fresh entropy alone carries the freshness. Canton's
/// client sends no seed; alt-canton's still does, and it is mixed in rather than
/// trusted, so the wire stays as it is.
pub fn derive_transaction_seed(client: &Seed, participant: &str, entropy: &[u8; 32]) -> Seed {
    let mut h = Sha256::new();
    h.update(TX_SEED_DS);
    h.update(entropy);
    put_lp(&mut h, participant.as_bytes());
    h.update(client.0);
    Seed(h.finalize().into())
}

pub use crate::crypto::FINGERPRINT_DS;

/// A key's fingerprint (piece 5, K12), hex-rendered, 64 characters. A party
/// id's second half is one. Since #285 A2 it binds the key's scheme:
/// [`crate::crypto::Fingerprint`] says how.
pub fn fingerprint(key: &crate::crypto::PublicKey) -> String { key.fingerprint().to_hex() }

impl PartyId {
    /// `name::fingerprint`, the shape of every party a topology hosts (K12).
    pub fn with_fingerprint(name: &str, key: &crate::crypto::PublicKey) -> PartyId {
        PartyId(format!("{name}::{}", fingerprint(key)))
    }

    /// The name and the fingerprint, split on the last `::`. `None` unless the
    /// name is non-empty and holds no `::`, and the fingerprint is 64 lowercase
    /// hex characters, which is every shape [`fingerprint`] renders.
    pub fn split(&self) -> Option<(&str, &str)> {
        let (name, fp) = self.0.rsplit_once("::")?;
        let hex_ok = fp.len() == 64 && fp.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        (!name.is_empty() && !name.contains("::") && hex_ok).then_some((name, fp))
    }

    /// The name alone, or the whole id when it is not `name::fingerprint`.
    /// For narration and log lines; nothing authorizes by it.
    pub fn name(&self) -> &str { self.split().map_or(self.0.as_str(), |(n, _)| n) }
}

fn put_lp(h: &mut Sha256, b: &[u8]) { h.update((b.len() as u32).to_be_bytes()); h.update(b); }

fn put_parties(h: &mut Sha256, parties: &[PartyId]) {
    let mut names: Vec<&str> = parties.iter().map(|p| p.0.as_str()).collect();
    names.sort_unstable();
    h.update((names.len() as u32).to_be_bytes());
    for n in names { put_lp(h, n.as_bytes()); }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes { s.push_str(&format!("{b:02x}")); }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fieldmap::{canonical_bytes, FieldMap};
    use crate::fm;

    fn canon(fm: FieldMap) -> Vec<u8> { canonical_bytes(&fm) }

    /// O2: a bundle's hash ignores the order its files were read in, and moves when a path, a
    /// file's contents, or the split between the two moves.
    #[test]
    fn a_source_id_hashes_paths_and_contents_in_path_order() {
        let f = |p: &str, c: &[u8]| (p.to_string(), c.to_vec());
        let base = SourceId::of_files(&[f("a/x.rs", b"one"), f("b.toml", b"two")]);
        assert_eq!(base, SourceId::of_files(&[f("b.toml", b"two"), f("a/x.rs", b"one")]));
        assert_ne!(base, SourceId::of_files(&[f("a/y.rs", b"one"), f("b.toml", b"two")]));
        assert_ne!(base, SourceId::of_files(&[f("a/x.rs", b"One"), f("b.toml", b"two")]));
        assert_ne!(base, SourceId::of_files(&[f("a/x.rs", b"one"), f("b.toml", b"two"), f("c", b"")]));
        assert_ne!(SourceId::of_files(&[f("ab", b"c")]), SourceId::of_files(&[f("a", b"bc")]));
        assert_eq!(SourceId::from_hex(&base.to_hex()), Some(base));
        assert_eq!(hex(&SourceId::of_files(&[]).0),
            hex(&Sha256::digest([SOURCE_DS, &0u32.to_be_bytes()[..]].concat())));
    }

    /// K12: the id splits back into the name and the key's fingerprint, and
    /// every malformed shape is refused.
    #[test]
    fn a_party_id_splits_into_its_name_and_its_keys_fingerprint() {
        let k = |b: u8| crate::crypto::PublicKey::ed25519([b; 32]);
        let p = PartyId::with_fingerprint("alice", &k(1));
        assert_eq!(p.split(), Some(("alice", fingerprint(&k(1)).as_str())));
        assert_eq!(p.name(), "alice");
        assert_ne!(fingerprint(&k(1)), fingerprint(&k(2)));
        let fp = fingerprint(&k(1));
        for bad in ["alice".to_string(), format!("::{fp}"), format!("a::b::{fp}"),
            format!("alice::{}", &fp[..63]), format!("alice::{}", fp.to_uppercase()),
            format!("alice::{fp}0")]
        {
            assert_eq!(PartyId(bad.clone()).split(), None, "{bad}");
        }
    }

    #[test]
    fn ids_roundtrip_through_json() {
        let p = PartyId("alice".into());
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(json, "\"alice\"");
        assert_eq!(serde_json::from_str::<PartyId>(&json).unwrap(), p);
    }

    #[test]
    fn contract_id_is_hashable_key() {
        let mut set = std::collections::HashSet::new();
        set.insert(ContractId("7#0".into()));
        assert!(set.contains(&ContractId("7#0".into())));
    }

    #[test]
    fn derive_is_deterministic() {
        let seed = Seed([7u8; 32]);
        let cr = CodeRef::new("m", "Iou");
        let a = canon(fm!{"amount" => 5i64});
        let id1 = derive_contract_id(&derive_salt(&seed), 0, &crate::PackageId([7; 32]), &cr, &a, &[PartyId("alice".into())], &[]);
        let id2 = derive_contract_id(&derive_salt(&seed), 0, &crate::PackageId([7; 32]), &cr, &a, &[PartyId("alice".into())], &[]);
        assert_eq!(id1, id2);
    }

    #[test]
    fn identical_creates_differ_by_node_seed() {
        let cr = CodeRef::new("m", "Iou");
        let a = canon(fm!{"amount" => 5i64});
        let tx = Seed([7u8; 32]);
        let id0 = derive_contract_id(&derive_salt(&derive_node_seed(&tx, 0)), 0, &crate::PackageId([7; 32]), &cr, &a, &[PartyId("alice".into())], &[]);
        let id1 = derive_contract_id(&derive_salt(&derive_node_seed(&tx, 1)), 0, &crate::PackageId([7; 32]), &cr, &a, &[PartyId("alice".into())], &[]);
        assert_ne!(id0, id1);
    }

    #[test]
    fn differ_by_seed_and_by_contents_and_by_parties() {
        let cr = CodeRef::new("m", "Iou");
        let a = canon(fm!{"amount" => 5i64});
        let base = derive_contract_id(&derive_salt(&Seed([1u8;32])), 0, &crate::PackageId([7; 32]), &cr, &a, &[PartyId("alice".into())], &[]);
        assert_ne!(base, derive_contract_id(&derive_salt(&Seed([2u8;32])), 0, &crate::PackageId([7; 32]), &cr, &a, &[PartyId("alice".into())], &[]));
        assert_ne!(base, derive_contract_id(&derive_salt(&Seed([1u8;32])), 0, &crate::PackageId([7; 32]), &cr, &canon(fm!{"amount" => 6i64}), &[PartyId("alice".into())], &[]));
        assert_ne!(base, derive_contract_id(&derive_salt(&Seed([1u8;32])), 0, &crate::PackageId([7; 32]), &cr, &a, &[PartyId("bob".into())], &[]));
    }

    /// Two builds of one template mint different ids from the same create, so a
    /// contract id names the code that created it (code identity, C2).
    #[test]
    fn differ_by_package() {
        let cr = CodeRef::new("m", "Iou");
        let a = canon(fm!{"amount" => 5i64});
        let sigs = [PartyId("alice".into())];
        assert_ne!(
            derive_contract_id(&derive_salt(&Seed([1u8;32])), 0, &crate::PackageId([7; 32]), &cr, &a, &sigs, &[]),
            derive_contract_id(&derive_salt(&Seed([1u8;32])), 0, &crate::PackageId([8; 32]), &cr, &a, &sigs, &[]),
        );
    }

    #[test]
    fn package_id_hex_round_trips_and_refuses_bad_lengths() {
        let p = crate::PackageId::of_bytes(b"component");
        assert_eq!(crate::PackageId::from_hex(&p.to_hex()), Some(p));
        assert_eq!(crate::PackageId::from_hex(&p.to_hex()[..62]), None);
        assert_eq!(crate::PackageId::from_hex(&format!("{}zz", &p.to_hex()[..62])), None);
        assert_eq!(p.to_string().len(), 12);
    }

    #[test]
    fn party_set_order_does_not_matter() {
        let cr = CodeRef::new("m", "Iou");
        let a = canon(fm!{"amount" => 5i64});
        let s1 = vec![PartyId("alice".into()), PartyId("bob".into())];
        let s2 = vec![PartyId("bob".into()), PartyId("alice".into())];
        assert_eq!(
            derive_contract_id(&derive_salt(&Seed([1u8;32])), 0, &crate::PackageId([7; 32]), &cr, &a, &s1, &[]),
            derive_contract_id(&derive_salt(&Seed([1u8;32])), 0, &crate::PackageId([7; 32]), &cr, &a, &s2, &[]),
        );
    }

    #[test]
    fn code_ref_new_and_display() {
        let cr = CodeRef::new("iou", "Iou");
        assert_eq!(cr.module, "iou");
        assert_eq!(cr.name, "Iou");
        assert_eq!(cr.to_string(), "iou#Iou");
    }

    #[test]
    fn code_ref_serializes_as_two_fields() {
        let cr = CodeRef::new("m", "T");
        let json = serde_json::to_string(&cr).unwrap();
        assert_eq!(json, r#"{"module":"m","name":"T"}"#);
        assert_eq!(serde_json::from_str::<CodeRef>(&json).unwrap(), cr);
    }

    /// The joined string could not tell these two apart, because `put_lp` saw one
    /// value. Two length-prefixed fields can.
    #[test]
    fn split_position_changes_the_id() {
        let seed = Seed([7u8; 32]);
        let a = canon(fm!{"amount" => 5i64});
        let sigs = [PartyId("alice".into())];
        assert_ne!(
            derive_contract_id(&derive_salt(&seed), 0, &crate::PackageId([7; 32]), &CodeRef::new("a", "b#c"), &a, &sigs, &[]),
            derive_contract_id(&derive_salt(&seed), 0, &crate::PackageId([7; 32]), &CodeRef::new("a#b", "c"), &a, &sigs, &[]),
        );
    }

    #[test]
    fn module_alone_and_name_alone_each_change_the_id() {
        let seed = Seed([7u8; 32]);
        let a = canon(fm!{"amount" => 5i64});
        let sigs = [PartyId("alice".into())];
        let base = derive_contract_id(&derive_salt(&seed), 0, &crate::PackageId([7; 32]), &CodeRef::new("m", "T"), &a, &sigs, &[]);
        assert_ne!(base, derive_contract_id(&derive_salt(&seed), 0, &crate::PackageId([7; 32]), &CodeRef::new("n", "T"), &a, &sigs, &[]));
        assert_ne!(base, derive_contract_id(&derive_salt(&seed), 0, &crate::PackageId([7; 32]), &CodeRef::new("m", "U"), &a, &sigs, &[]));
    }

    /// Pins the byte format (L4) against a hand-built preimage, field by field, so a
    /// reordered or dropped field fails here rather than only moving a literal.
    #[test]
    fn derive_contract_id_byte_format_is_pinned() {
        let seed = derive_node_seed(&Seed([7u8; 32]), 0);
        let salt = derive_salt(&seed);
        let t: i64 = 1_767_225_600_000_000;
        let args = canon(fm!{"amount" => 5i64});
        let id = derive_contract_id(&salt, t, &crate::PackageId([7; 32]), &CodeRef::new("m", "Iou"),
            &args, &[PartyId("bob".into()), PartyId("alice".into())], &[PartyId("carol".into())]);
        let mut pre = Vec::new();
        pre.extend_from_slice(b"altcanton-cid-v3");
        pre.extend_from_slice(&Sha256::digest([b"altcanton-contract-salt-v1".as_slice(), &seed.0].concat()));
        pre.extend_from_slice(&t.to_be_bytes());
        pre.extend_from_slice(&[7; 32]);
        for b in [b"m".as_slice(), b"Iou"] { pre.extend_from_slice(&(b.len() as u32).to_be_bytes()); pre.extend_from_slice(b); }
        pre.extend_from_slice(&(args.len() as u32).to_be_bytes());
        pre.extend_from_slice(&args);
        pre.extend_from_slice(&2u32.to_be_bytes());
        for p in [b"alice".as_slice(), b"bob"] { pre.extend_from_slice(&(p.len() as u32).to_be_bytes()); pre.extend_from_slice(p); }
        pre.extend_from_slice(&1u32.to_be_bytes());
        pre.extend_from_slice(&5u32.to_be_bytes());
        pre.extend_from_slice(b"carol");
        assert_eq!(id.0, hex(&Sha256::digest(&pre)));
    }

    /// L3: two creates that differ only in their creation time get different ids, so
    /// an input's `created_at` cannot be changed without changing its id.
    #[test]
    fn the_creation_time_changes_the_id() {
        let salt = derive_salt(&Seed([1u8; 32]));
        let a = canon(fm!{"amount" => 5i64});
        let sigs = [PartyId("alice".into())];
        let at = |t| derive_contract_id(&salt, t, &crate::PackageId([7; 32]), &CodeRef::new("m", "T"), &a, &sigs, &[]);
        assert_ne!(at(0), at(1));
        assert_ne!(at(i64::MIN), at(i64::MAX));
    }

    /// L4: the salt is neither the seed nor a node seed derived from it.
    #[test]
    fn the_salt_is_not_the_seed() {
        let seed = Seed([1u8; 32]);
        assert_ne!(derive_salt(&seed).0, seed.0);
        assert_ne!(derive_salt(&seed).0, derive_node_seed(&seed, 0).0);
        assert_ne!(derive_salt(&seed), derive_salt(&Seed([2u8; 32])));
    }

    #[test]
    fn seed_roundtrips_through_json() {
        let seed = Seed([9u8; 32]);
        let j = serde_json::to_string(&seed).unwrap();
        assert_eq!(serde_json::from_str::<Seed>(&j).unwrap(), seed);
    }

    #[test]
    fn node_seed_is_deterministic() {
        let parent = Seed([7u8; 32]);
        assert_eq!(derive_node_seed(&parent, 3), derive_node_seed(&parent, 3));
    }

    #[test]
    fn node_seed_changes_with_position() {
        let parent = Seed([7u8; 32]);
        assert_ne!(derive_node_seed(&parent, 0), derive_node_seed(&parent, 1));
    }

    #[test]
    fn node_seed_changes_with_parent() {
        assert_ne!(derive_node_seed(&Seed([1u8; 32]), 0), derive_node_seed(&Seed([2u8; 32]), 0));
    }

    #[test]
    fn transaction_seed_changes_with_each_input() {
        let (c, e) = (Seed([1u8; 32]), [2u8; 32]);
        let base = derive_transaction_seed(&c, "p1", &e);
        assert_eq!(base, derive_transaction_seed(&c, "p1", &e));
        assert_ne!(base, derive_transaction_seed(&Seed([3u8; 32]), "p1", &e), "client seed");
        assert_ne!(base, derive_transaction_seed(&c, "p2", &e), "participant");
        assert_ne!(base, derive_transaction_seed(&c, "p1", &[4u8; 32]), "entropy");
        assert_ne!(base, c, "the client's seed is not passed through");
    }

    #[test]
    fn transaction_seed_byte_format_is_pinned() {
        let mut h = Sha256::new();
        h.update(b"altcanton-tx-seed-v1");
        h.update([2u8; 32]);
        h.update(2u32.to_be_bytes());
        h.update(b"p1");
        h.update([1u8; 32]);
        let want: [u8; 32] = h.finalize().into();
        assert_eq!(derive_transaction_seed(&Seed([1u8; 32]), "p1", &[2u8; 32]), Seed(want));
    }

    /// Pins the byte format, the way `derive_contract_id_byte_format_is_pinned` does.
    /// The literals cannot prove the field order is right, only that no later edit
    /// changes it.
    #[test]
    fn node_seed_byte_format_is_pinned() {
        let parent = Seed([7u8; 32]);
        assert_eq!(hex(&derive_node_seed(&parent, 0).0),
            "ca6ef55be9de326ef13f9fbd7cea750d2f96999e166f0bcc042a0866573ff0f8");
        assert_eq!(hex(&derive_node_seed(&parent, 1).0),
            "bae1b9f2cab5bf036e5c01b3eacd6e11116b5b7e697f256480e01e881bd074c9");
    }
}
