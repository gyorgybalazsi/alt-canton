//! Piece 3's admin client (T6). It orders one topology transaction through a running
//! synchronizer's admin call and prints the sequence and serial it took:
//!
//! ```text
//! altcanton-topology <synchronizer-url> add|remove member <id> [<key>] [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove hosting <party> <host>[,<host>]... [--threshold <n>] [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove party-key <party> <key>[,<key>]... [--threshold <n>] [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <bundle-dir> [<package-hex|component.wasm>] [--lineage <dir>] [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <package-hex|component.wasm> <source-hex> <version> [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add domain-key <key> [--sign <keypair>]
//! ```
//!
//! **#306 A4a: `domain-key` rotates the domain's topology key** to `<key>`. The synchronizer
//! signs with the key in force and co-signs with the new one, so it must already hold the new
//! key's keypair file (`--next-topology-keypair`); a `--sign` with that file co-signs from here
//! instead. A topology key is never removed.
//!
//! **#306 A4b: `party-key` names an external party's key set**, and `--threshold` how many of
//! its keys must sign, every one if absent: a set of keys of two schemes at full threshold is a
//! hybrid. A rotation is signed by every new key and the current set's threshold. A `remove`
//! names the active set exactly, its threshold included, so remove a set below full threshold
//! with its `--threshold`.
//!
//! **Code identity C5: `vet` names the package a participant runs as a module.** The participant's
//! own key co-signs it.
//!
//! **The overflow guarantee design's O2: a vetting names the source it was rebuilt from.** Given a
//! source bundle (`altcanton-bundle pack`), `vet` rebuilds it under the pinned recipe, checks the
//! rebuilt component's admission and its `module()` against the module, and vets the package it
//! rebuilt to, with the bundle's source id. Given the package the operator expects as well, it
//! refuses a rebuild to any other. It orders nothing when the rebuild fails. The second
//! form, a package as 64 hex digits or a component file plus a source id, rebuilds nothing: it is
//! the bypass the design accepts, for an operator who checked the source some other way.
//!
//! **The smart contract upgrading design's U1: a vetting names the build's version.** The bundle
//! form reads it from the rebuilt component's `version()`. The bypass form loads nothing, so the
//! operator names it, and the participant still refuses to run a build whose own `version()`
//! differs.
//!
//! **U3: `add vet` from a bundle checks the participant's lineage.** It asks the synchronizer
//! which builds the participant vets for the module, loads each from the `--lineage` directory
//! (any `.wasm` file there whose hash is the package), and refuses, ordering nothing, unless the
//! new build sorts into them by version with every adjacent pair an upgrade of the one below
//! (`altcanton_model::schema::check_lineage`). A participant with no build of the module needs no
//! directory. The bypass form loads nothing and checks nothing; the participant's own check at
//! load still applies, as Canton's participant has the final say. The lineage is read by one call
//! and the vetting ordered by another, so a vetting of the module ordered in between is not
//! checked here; the participant's check at load still catches it.
//!
//! **Issue #317: `--ca <pem>` checks an `https://` synchronizer's certificate**, and
//! `--client-cert <pem>` with `--client-key <pem>` answer its `--tls-client-ca`, which the admin
//! call requires when the synchronizer sets it.
//!
//! **Issue #317, D10: `--token-file <path>` sends an admin user's bearer token**, which a
//! synchronizer started with `--auth` requires on every admin call. The file holds the token
//! alone; surrounding whitespace is ignored.
//!
//! `just topology` runs it with the same arguments. The synchronizer fills the serial and
//! signs with the domain's topology key, so this client holds no topology key of its own.
//!
//! **Piece 5: each `--sign` is a consenting key** (K7, K8), a Solana CLI keypair file for an
//! Ed25519 key or an `ml-dsa-65:<seed hex>` file for an ML-DSA-65 one (#285, stage B): the
//! member's own key for its admission and for a hosting on it, and an external party's own key
//! for its key and its hosting. The client asks the synchronizer for the serial, builds the hash
//! itself, and signs it with each file.
//!
//! **K12: a plain party name is completed** to `name::fingerprint` with the key that creates the
//! party: a `party-key`'s first key as listed, or a hosting's first `--sign` key, which is the participant's
//! for a local party. A name that already carries `::` is passed as given.
//!
//! **Piece 6: a hosting names every host at once** (H1), each `<participant>` or
//! `<participant>:observe|confirm|submit`, and `--threshold` sets how many confirming hosts must
//! agree, 1 if absent. A host without a permission submits under threshold 1 and confirms above
//! it, since no host submits above 1 (H5). One plain host is the single-host hosting of piece 3.

use altcanton_auth::layer::Bearer;
use altcanton_auth::tls::{ClientTls, TOOL_FLAGS};
use altcanton_model::topology::{Mapping, Op, Permission};
use altcanton_model::{PackageId, PartyId, SourceId};
use altcanton_model::schema::{Schema, Version};
use solana_address::Address;
use altcanton_validation::signature::SigningKey;
use altcanton_model::PublicKey;
use std::collections::BTreeMap;
use std::path::PathBuf;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: altcanton-topology <synchronizer-url> add|remove member <id> [<key>] [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove hosting <party> <host>[,<host>]... [--threshold <n>] [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove party-key <party> <key>[,<key>]... [--threshold <n>] [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <bundle-dir> [<package-hex|component.wasm>] [--lineage <dir>] [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <package-hex|component.wasm> <source-hex> <version> [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove domain-parameters <tolerance-seconds> <reconciliation-interval-seconds> [<scheme>[,<scheme>]...]\n       \
    altcanton-topology <synchronizer-url> add domain-key <key> [--sign <keypair>]\n\n\
    The schemes are the signing schemes the domain accepts, ed25519 or ml-dsa-65, ed25519 alone\n\
    when left out. A scheme taken out of the set is retired, and the domain never accepts it again.\n\
    A ledger time tolerance must cover how far a domain's record time trails the time its\n\
    participants read: on Solana a finalized block time trails the cluster by seconds, and\n\
    its record times are whole seconds, so keep it well above 10 s there. 60 s is the default.\n\n\
    Over TLS, give an https:// url and --ca <pem>, and --client-cert <pem> --client-key <pem> when\n\
    the synchronizer requires a client certificate for its admin call. --token-file <path> sends an\n\
    admin user's token, which a synchronizer started with --auth requires.";

/// A key: `<scheme>:<hex>` (#285 A1), or a Solana address, which is an
/// Ed25519 key in base58. `altcanton_participant::config::parse_public_key`
/// is its twin: neither crate may depend on the other.
fn key(s: &str, what: &str) -> Result<PublicKey, String> {
    if s.contains(':') { return PublicKey::parse(s).map_err(|e| format!("{what}: {e}")); }
    let key: Address = s.parse().map_err(|e| format!("{what}: not a public key: {e}"))?;
    Ok(PublicKey::ed25519(key.to_bytes()))
}

/// A hosting's host list: comma-separated, each a participant with an optional `:permission`.
fn hosts(list: &str, threshold: u32) -> Result<BTreeMap<String, Permission>, String> {
    let default = if threshold == 1 { Permission::Submission } else { Permission::Confirmation };
    let mut hosts = BTreeMap::new();
    for entry in list.split(',') {
        let (participant, permission) = match entry.rsplit_once(':').map(|(h, p)| (h, Permission::parse(p))) {
            Some((h, Some(p))) => (h, p),
            _ => (entry, default),
        };
        if participant.is_empty() {
            return Err(format!("an empty host in {list:?}\n{USAGE}"));
        }
        if hosts.insert(participant.to_string(), permission).is_some() {
            return Err(format!("{participant} is named twice in {list:?}"));
        }
    }
    Ok(hosts)
}

/// A package as 64 hex digits, or the SHA-256 of the `.wasm` component file at that path. Any
/// other file is refused, so a path into a bundle (`bundle/BUNDLE`) cannot fall through to the
/// bypass form and be vetted unbuilt.
fn package(s: &str) -> Result<PackageId, String> {
    if let Some(p) = PackageId::from_hex(s) { return Ok(p); }
    if !s.ends_with(".wasm") {
        return Err(format!("package: {s} is neither 64 hex digits nor a .wasm component file"));
    }
    let bytes = std::fs::read(s).map_err(|e| format!("package: {s} is neither 64 hex digits nor a readable file: {e}"))?;
    Ok(PackageId::of_bytes(&bytes))
}

/// What the command orders: a mapping as given, or a vetting whose package is rebuilt from a
/// bundle first, compared with `expect` when the operator names the package they expect.
#[derive(Debug, PartialEq)]
enum Target {
    Ready(Mapping),
    /// `lineage` is the directory holding the participant's vetted builds of the module (U3).
    Bundle { participant: String, module: String, dir: PathBuf, expect: Option<PackageId>, lineage: Option<PathBuf> },
}

/// The url, the op, the target and every `--sign` path, in the order given.
fn parse(args: &[String]) -> Result<(String, Op, Target, Vec<PathBuf>), String> {
    let mut positional = Vec::new();
    let mut signers = Vec::new();
    let mut threshold = None;
    let mut lineage = None;
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if a == "--sign" {
            signers.push(PathBuf::from(args.next().ok_or_else(|| format!("--sign needs a keypair file\n{USAGE}"))?));
        } else if a == "--threshold" {
            let n = args.next().ok_or_else(|| format!("--threshold needs a number\n{USAGE}"))?;
            threshold = Some(n.parse::<u32>().map_err(|e| format!("--threshold {n}: {e}"))?);
        } else if a == "--lineage" {
            lineage = Some(PathBuf::from(args.next().ok_or_else(|| format!("--lineage needs a directory\n{USAGE}"))?));
        } else {
            positional.push(a.as_str());
        }
    }
    let (url, op, rest) = match positional.as_slice() {
        [url, op, rest @ ..] => (url.to_string(), *op, rest),
        _ => return Err(USAGE.into()),
    };
    let op = match op {
        "add" => Op::Replace,
        "remove" => Op::Remove,
        other => return Err(format!("not add or remove: {other}\n{USAGE}")),
    };
    if threshold.is_some() && !matches!(rest.first(), Some(&"hosting") | Some(&"party-key")) {
        return Err(format!("--threshold applies to a hosting or a party key only\n{USAGE}"));
    }
    let bundle = rest.get(3).is_some_and(|d| std::path::Path::new(d).is_dir());
    if lineage.is_some() && !(rest.first() == Some(&"vet") && op == Op::Replace && bundle) {
        return Err(format!("--lineage applies to `add vet` from a bundle only\n{USAGE}"));
    }
    let mapping = match rest {
        ["member", id] => Mapping::Member { id: id.to_string(), key: None },
        ["member", id, k] => Mapping::Member { id: id.to_string(), key: Some(key(k, "member key")?) },
        ["hosting", party, list] => {
            let t = threshold.unwrap_or(1);
            Mapping::Hosting { party: PartyId(party.to_string()), threshold: t, hosts: hosts(list, t)? }
        }
        ["party-key", party, list] => {
            let mut keys = std::collections::BTreeSet::new();
            let mut first = None;
            for k in list.split(',') {
                let k = key(k, "party key")?;
                first.get_or_insert_with(|| k.clone());
                if !keys.insert(k) { return Err(format!("party-key: a key is named twice in {list}")); }
            }
            let threshold = threshold.unwrap_or(keys.len() as u32);
            // K12: a plain name takes the first key's fingerprint, the key that creates the party.
            let party = match first {
                Some(k) if !party.contains("::") => PartyId::with_fingerprint(party, &k),
                _ => PartyId(party.to_string()),
            };
            Mapping::PartyKey { party, keys: altcanton_model::topology::PartyKeys { threshold, keys } }
        }
        ["vet", participant, module, dir] if std::path::Path::new(dir).is_dir() =>
            return Ok((url, op, Target::Bundle { participant: participant.to_string(), module: module.to_string(),
                dir: PathBuf::from(dir), expect: None, lineage }, signers)),
        ["vet", participant, module, dir, p] if std::path::Path::new(dir).is_dir() =>
            return Ok((url, op, Target::Bundle { participant: participant.to_string(), module: module.to_string(),
                dir: PathBuf::from(dir), expect: Some(package(p)?), lineage }, signers)),
        ["vet", _, _, dir] =>
            return Err(format!("vet: {dir} is no bundle directory; a package or component file needs its source id\n{USAGE}")),
        ["vet", _, _, p, _] => return Err(format!(
            "vet: {p} is no bundle directory, so the vetting names its version itself: \
             vet <participant> <module> <package> <source> <version>\n{USAGE}")),
        ["vet", participant, module, p, s, v] => Mapping::VettedPackage { participant: participant.to_string(),
            module: module.to_string(), package: package(p)?,
            version: Version::parse(v).map_err(|e| format!("version: {e}"))?,
            source: SourceId::from_hex(s).ok_or_else(|| format!("source: {s} is not 64 hex digits"))? },
        // One `DomainParameters` holds every parameter and a replace sets them all, so a form naming
        // one would reset the others, and its `remove` would not match the active mapping. Only the
        // form naming both remains (the ACS commitments design, A1).
        ["ledger-time-tolerance", ..] =>
            return Err(format!("ledger-time-tolerance: use domain-parameters <tolerance-seconds> <interval-seconds>, which sets both\n{USAGE}")),
        ["domain-parameters", tol, ivl, rest @ ..] if rest.len() <= 1 => Mapping::DomainParameters {
            ledger_time_tolerance_micros: tolerance(tol)?,
            reconciliation_interval_secs: ivl.parse::<u64>().ok()
                .filter(|s| (1..=altcanton_model::topology::MAX_RECONCILIATION_INTERVAL_SECS).contains(s))
                .ok_or_else(|| format!("domain-parameters: the reconciliation interval is not a positive whole number of seconds: {ivl}"))?,
            signing_schemes: match rest.first() {
                None => altcanton_model::topology::default_signing_schemes(),
                Some(list) => {
                    let mut set = std::collections::BTreeSet::new();
                    for n in list.split(',') {
                        let s = altcanton_model::SigningScheme::parse(n)
                            .ok_or_else(|| format!("domain-parameters: {n:?} is not a signing scheme (ed25519, ml-dsa-65)"))?;
                        if !set.insert(s) { return Err(format!("domain-parameters: {n} is named twice")); }
                    }
                    set
                }
            } },
        ["domain-key", _] if op == Op::Remove =>
            return Err(format!("domain-key: a topology key rotates and is never removed\n{USAGE}")),
        ["domain-key", k] => Mapping::DomainKey { key: key(k, "topology key")? },
        _ => return Err(USAGE.into()),
    };
    Ok((url, op, Target::Ready(mapping), signers))
}

/// A ledger time tolerance in whole seconds, as microseconds.
fn tolerance(secs: &str) -> Result<i64, String> {
    secs.parse::<i64>().ok().and_then(|s| s.checked_mul(1_000_000))
        .ok_or_else(|| format!("domain-parameters: the tolerance is not a whole number of seconds: {secs}"))
}

/// O2: rebuild a bundle under the pinned recipe, check it serves `module`, and refuse a package
/// other than the one expected. U3: an `add` then checks the new build against the participant's
/// lineage, which it asks the synchronizer at `url` for. Nothing is ordered when either fails.
async fn resolve(url: &str, tls: Option<&ClientTls>, token: Option<&Bearer>, op: Op, target: Target)
    -> Result<Mapping, BoxError>
{
    let lineage = match &target {
        Target::Bundle { lineage, .. } => lineage.clone(),
        Target::Ready(_) => None,
    };
    let (mapping, schema) = resolve_with(target, |dir, module| altcanton_bundle::vetting(dir, module, &std::env::temp_dir())
        .map_err(|e| format!("vet: {e:#}")))?;
    if let (Op::Replace, Some(schema), Mapping::VettedPackage { participant, module, package, .. }) = (op, schema, &mapping) {
        let vetted = altcanton_sync::topology::lineage_remote(url, tls, token, participant, module).await?;
        let n = check_lineage(module, *package, &schema, &vetted, lineage.as_deref(), load)?;
        eprintln!("{participant}'s lineage of {module}, {n} other build(s), takes it as an upgrade");
    }
    Ok(mapping)
}

/// A component file's package and schema, loaded as `module` the way a participant loads it.
fn load(path: &std::path::Path, module: &str) -> Result<(PackageId, Schema), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let package = PackageId::of_bytes(&bytes);
    let registry = altcanton_execution::host::ComponentRegistry::new(vec![(module.to_string(), path.to_path_buf())])
        .map_err(|e| format!("vet: {}: {e:#}", path.display()))?;
    let identity = altcanton_execution::interp::identity_of(&std::sync::Arc::new(registry), package)
        .map_err(|e| format!("vet: {}: {e:#}", path.display()))?;
    Ok((package, (*identity.schema).clone()))
}

/// U3: the new build, `package` with `schema`, must sort into the participant's `vetted` builds
/// of `module` as a lineage. Each vetted build is loaded from a `.wasm` file in `dir` whose hash
/// is its package, and must report the version its vetting names. The new package itself, if
/// already vetted, is not loaded twice. Answers how many other builds it was checked against.
fn check_lineage(module: &str, package: PackageId, schema: &Schema, vetted: &[(PackageId, Version)],
    dir: Option<&std::path::Path>, load: impl Fn(&std::path::Path, &str) -> Result<(PackageId, Schema), String>)
    -> Result<usize, String>
{
    let vetted: Vec<&(PackageId, Version)> = vetted.iter().filter(|(p, _)| *p != package).collect();
    if vetted.is_empty() {
        return Ok(0);
    }
    let Some(dir) = dir else {
        return Err(format!("vet: the participant vets {} build(s) of {module} already, so the new build is \
            checked against them: name a directory holding their components with --lineage <dir>", vetted.len()));
    };
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("--lineage {}: {e}", dir.display()))? {
        let path = entry.map_err(|e| format!("--lineage {}: {e}", dir.display()))?.path();
        if path.extension().is_some_and(|x| x == "wasm") {
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            files.insert(PackageId::of_bytes(&bytes), path);
        }
    }
    let mut schemas = vec![schema.clone()];
    for (p, version) in &vetted {
        let path = files.get(p).ok_or_else(|| format!(
            "vet: --lineage {} holds no component of package {} ({module} {version}), which the participant vets",
            dir.display(), p.to_hex()))?;
        let (_, s) = load(path, module)?;
        if s.version != *version {
            return Err(format!("vet: {} reports version {}, and its vetting names {version}", path.display(), s.version));
        }
        schemas.push(s);
    }
    altcanton_model::schema::check_lineage(&schemas).map_err(|e| format!("vet: {e}"))?;
    Ok(vetted.len())
}

/// `resolve`, with the rebuild passed in, so a test reaches the expected-package check without
/// a 40 s build.
fn resolve_with(target: Target, rebuild: impl FnOnce(&std::path::Path, &str) -> Result<altcanton_bundle::Vetting, String>)
    -> Result<(Mapping, Option<Schema>), String> {
    let (participant, module, dir, expect) = match target {
        Target::Ready(mapping) => return Ok((mapping, None)),
        Target::Bundle { participant, module, dir, expect, .. } => (participant, module, dir, expect),
    };
    let v = rebuild(&dir, &module)?;
    expected(&dir, &v, expect)?;
    eprintln!("rebuilt {} (source {}) to package {}, serving module {module} at version {}",
        dir.display(), v.source.to_hex(), v.package.to_hex(), v.version);
    Ok((Mapping::VettedPackage { participant, module, package: v.package, version: v.version, source: v.source },
        Some(v.schema)))
}

/// K12: a plain party name, completed with the fingerprint of the key that creates the party.
fn complete(mapping: Mapping, first_signer: Option<PublicKey>) -> Mapping {
    let named = |party: PartyId, key: Option<&PublicKey>| match key {
        Some(k) if !party.0.contains("::") => PartyId::with_fingerprint(&party.0, k),
        _ => party,
    };
    match mapping {
        Mapping::Hosting { party, threshold, hosts } =>
            Mapping::Hosting { party: named(party, first_signer.as_ref()), threshold, hosts },
        member => member,
    }
}

/// A rebuild to a package other than the one the operator expects is refused, naming both hashes
/// and the recipe (O2's "on a mismatch it refuses").
fn expected(dir: &std::path::Path, v: &altcanton_bundle::Vetting, expect: Option<PackageId>) -> Result<(), String> {
    match expect {
        Some(expect) if expect != v.package => Err(format!(
            "vet: {} (source {}) rebuilds to package {}, not the expected {}, under recipe {}",
            dir.display(), v.source.to_hex(), v.package.to_hex(), expect.to_hex(), altcanton_bundle::RECIPE)),
        _ => Ok(()),
    }
}

/// Whether a token sent to `url` would cross the network in clear: an `http://` URL whose host is
/// not loopback.
fn in_clear(url: &str) -> bool {
    let Some(rest) = url.get(..7).filter(|s| s.eq_ignore_ascii_case("http://")).map(|_| &url[7..]) else { return false };
    let host = rest.split('/').next().unwrap_or("");
    let host = host.rsplit_once(':').filter(|(h, p)| !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        .map_or(host, |(h, _)| h);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    !(host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()))
}

/// `--token-file <path>` taken out of `args` wherever it stands (D10), and the token read, so a
/// missing or empty file fails before anything is dialed or rebuilt.
fn take_token_file(args: Vec<String>) -> Result<(Vec<String>, Option<Bearer>), String> {
    let mut rest = Vec::new();
    let mut token = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--token-file" {
            let path = it.next().ok_or("--token-file needs a value")?;
            if token.is_some() { return Err("--token-file is given twice".into()); }
            token = Some(Bearer::from_file(std::path::Path::new(&path))?);
        } else {
            rest.push(a);
        }
    }
    Ok((rest, token))
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let (args, tls) = altcanton_auth::tls::take_client_flags(std::env::args().skip(1), TOOL_FLAGS)?;
    let (args, token) = take_token_file(args)?;
    let (url, op, target, paths) = parse(&args)?;
    if token.is_some() && in_clear(&url) {
        eprintln!("warning: {url} is plaintext and not loopback: the token crosses the network in clear");
    }
    // Issue #317: TLS follows the URL's scheme, checked before anything is read or rebuilt.
    altcanton_auth::tls::endpoint(&url, tls.as_ref())?;
    // The keypair files are read before a bundle rebuilds, so a wrong path fails in a moment.
    let signers = paths.iter()
        .map(|p| SigningKey::read_key_file(p).map_err(|e| format!("--sign {e}")))
        .collect::<Result<Vec<SigningKey>, String>>()?;
    let mapping = resolve(&url, tls.as_ref(), token.as_ref(), op, target).await?;
    let mapping = complete(mapping, signers.first().map(|k| k.public_key().clone()));
    let signers: Vec<&dyn altcanton_sync::topology::CoSigner> = signers.iter().map(|k| k as _).collect();
    let (sequence, serial) = altcanton_sync::topology::order_remote(&url, tls.as_ref(), token.as_ref(), op, &mapping, &signers).await?;
    println!("{} {}: sequence {sequence}, serial {serial}", op.as_str(),
        altcanton_sync::topology::describe(&mapping));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> { s.split_whitespace().map(String::from).collect() }

    /// A schema with nothing in it but its module and version.
    fn schema_of(module: &str, version: &str) -> Schema {
        Schema { module: module.into(), version: Version::parse(version).unwrap(), types: Default::default(),
            templates: Default::default(), choices: Default::default(),
            interfaces: Default::default(), instances: Default::default() }
    }

    const COUNTER: &str = "../altcanton-execution/tests/fixtures/counter.wasm";

    /// `counter`'s bytes with each `from` replaced by `to`, of the same length, in a directory of
    /// their own: another build of the module, made without a guest crate.
    fn patched(dir: &std::path::Path, edits: &[(&[u8], &[u8])]) -> PathBuf {
        let mut bytes = std::fs::read(COUNTER).unwrap();
        for (from, to) in edits {
            let at: Vec<usize> = bytes.windows(from.len()).enumerate().filter(|(_, w)| w == from).map(|(i, _)| i).collect();
            assert!(!at.is_empty());
            for i in at { bytes[i..i + to.len()].copy_from_slice(to); }
        }
        let path = dir.join(format!("{}.wasm", PackageId::of_bytes(&bytes).to_hex()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// U3: `vet` checks the new build against the participant's lineage, loaded from `--lineage`.
    /// Against counter 1.0.0, a 1.0.1 that only says so upgrades; one that renames `count` drops
    /// a field and is refused; a lineage file that is missing, or that names another version than
    /// its vetting, is refused too; and a participant with no build needs no directory.
    #[test]
    fn a_new_build_is_checked_against_the_participants_lineage() {
        struct Removed(PathBuf);
        impl Drop for Removed { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
        let dir = std::env::temp_dir().join(format!("altcanton-vet-lineage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _removed = Removed(dir.clone());
        std::fs::copy(COUNTER, dir.join("counter.wasm")).unwrap();
        let (counter, base) = load(&dir.join("counter.wasm"), "counter").unwrap();
        let v = |s| Version::parse(s).unwrap();
        let vetted = [(counter, v("1.0.0"))];
        let scratch = dir.join("new");
        std::fs::create_dir_all(&scratch).unwrap();
        let version: (&[u8], &[u8]) = (b"counter1.0.0", b"counter1.0.1");
        let (ok, ok_schema) = load(&patched(&scratch, &[version]), "counter").unwrap();
        let (bad, bad_schema) = load(&patched(&scratch, &[version, (b"ownercount", b"ownercoint")]), "counter").unwrap();

        assert_eq!(check_lineage("counter", ok, &ok_schema, &vetted, Some(&dir), load), Ok(1));
        let err = check_lineage("counter", bad, &bad_schema, &vetted, Some(&dir), load).unwrap_err();
        assert!(err.contains("RecordFieldsMissing"), "{err}");
        // Nothing vetted, or only the new build itself: no lineage to check, and no directory.
        check_lineage("counter", bad, &bad_schema, &[], None, load).unwrap();
        assert_eq!(check_lineage("counter", counter, &base, &vetted, None, load), Ok(0));
        let err = check_lineage("counter", ok, &ok_schema, &vetted, None, load).unwrap_err();
        assert!(err.contains("--lineage"), "{err}");
        let err = check_lineage("counter", ok, &ok_schema, &vetted, Some(&scratch), load).unwrap_err();
        assert!(err.contains("holds no component") && err.contains(&counter.to_hex()), "{err}");
        let err = check_lineage("counter", ok, &ok_schema, &[(counter, v("0.9.0"))], Some(&dir), load).unwrap_err();
        assert!(err.contains("reports version 1.0.0"), "{err}");
    }

    #[test]
    fn the_lineage_flag_applies_to_adding_a_vetting_from_a_bundle_only() {
        let dir = std::env::temp_dir();
        let (_, _, target, _) = parse(&args(&format!("http://x add vet p1 token {} --lineage /l", dir.display()))).unwrap();
        assert_eq!(target, Target::Bundle { participant: "p1".into(), module: "token".into(), dir: dir.clone(),
            expect: None, lineage: Some(PathBuf::from("/l")) });
        for bad in [format!("http://x remove vet p1 token {} --lineage /l", dir.display()),
            format!("http://x add vet p1 token {} {} 1.0.0 --lineage /l", "ab".repeat(32), "cd".repeat(32)),
            "http://x add member p9 --lineage /l".to_string()] {
            assert!(parse(&args(&bad)).unwrap_err().contains("--lineage applies"), "{bad}");
        }
        assert!(parse(&args("http://x add member p9 --lineage")).unwrap_err().contains("--lineage needs"));
    }

    #[test]
    fn every_sign_flag_is_read_wherever_it_stands() {
        let k = Address::from([7; 32]).to_string();
        let (url, op, mapping, signers) =
            parse(&args(&format!("http://x --sign a.json add party-key bob {k} --sign b.json"))).unwrap();
        assert_eq!((url.as_str(), op), ("http://x", Op::Replace));
        assert_eq!(mapping, Target::Ready(Mapping::PartyKey { party: PartyId::with_fingerprint("bob", &PublicKey::ed25519([7; 32])),
            keys: altcanton_model::topology::PartyKeys::single(PublicKey::ed25519([7; 32])) }));
        assert_eq!(signers, vec![PathBuf::from("a.json"), PathBuf::from("b.json")]);
    }

    /// #285 A1: a key may name its scheme, `<scheme>:<hex>`, and reads as the same key.
    #[test]
    fn a_key_may_name_its_scheme() {
        let k = PublicKey::ed25519([7; 32]);
        let (_, _, mapping, _) = parse(&args(&format!("http://x add party-key bob {k}"))).unwrap();
        assert_eq!(mapping, Target::Ready(Mapping::PartyKey { party: PartyId::with_fingerprint("bob", &k),
            keys: altcanton_model::topology::PartyKeys::single(k) }));
        assert!(parse(&args(&format!("http://x add party-key bob nope:{}", "07".repeat(32)))).is_err());
    }

    /// D10: `--token-file` is read wherever it stands, and leaves the other arguments in order.
    #[test]
    fn the_token_file_is_read_wherever_it_stands() {
        let dir = std::env::temp_dir().join(format!("altcanton-token-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, "abc.def.ghi\n").unwrap();
        let (rest, token) = take_token_file(args(&format!("http://x --token-file {} add member p9", file.display()))).unwrap();
        assert_eq!(rest, args("http://x add member p9"));
        let mut r = tonic::Request::new(());
        token.unwrap().apply(&mut r);
        assert_eq!(r.metadata().get("authorization").unwrap(), "Bearer abc.def.ghi");
        let (rest, token) = take_token_file(args("http://x add member p9")).unwrap();
        assert_eq!((rest.len(), token.is_none()), (4, true));
        assert!(take_token_file(args("http://x add member p9 --token-file")).unwrap_err().contains("needs a value"));
        let twice = format!("http://x --token-file {0} --token-file {0}", file.display());
        assert!(take_token_file(args(&twice)).unwrap_err().contains("twice"));
        std::fs::write(&file, "  \n").unwrap();
        assert!(take_token_file(args(&format!("--token-file {}", file.display()))).unwrap_err().contains("empty"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_token_is_in_clear_only_over_plaintext_to_another_host() {
        for url in ["http://10.0.0.5:50051", "http://sync.example:1", "HTTP://example"] {
            assert!(in_clear(url), "{url}");
        }
        for url in ["https://10.0.0.5:50051", "http://127.0.0.1:50051", "http://localhost:9", "http://[::1]:50051/x"] {
            assert!(!in_clear(url), "{url}");
        }
    }

    #[test]
    fn a_sign_flag_without_a_file_is_refused() {
        assert!(parse(&args("http://x add hosting alice p1 --sign")).unwrap_err().contains("--sign needs"));
    }

    #[test]
    fn a_plain_party_name_is_completed_by_the_key_that_creates_it() {
        let hosting = |party: &str| Mapping::single_host(PartyId(party.into()), "p1");
        assert_eq!(complete(hosting("alice"), Some(PublicKey::ed25519([4; 32]))),
            Mapping::single_host(PartyId::with_fingerprint("alice", &PublicKey::ed25519([4; 32])), "p1"));
        let full = PartyId::with_fingerprint("alice", &PublicKey::ed25519([5; 32])).0;
        assert_eq!(complete(hosting(&full), Some(PublicKey::ed25519([4; 32]))), hosting(&full), "a full id is kept");
        assert_eq!(complete(hosting("alice"), None), hosting("alice"), "no signer, nothing to complete with");
    }

    /// The bypass form: a hex package or a component file, with the source id the operator vouches
    /// for. Without the source id a file is refused, because no vetting goes without one (O-Q5).
    #[test]
    fn one_plain_host_is_a_single_host_hosting() {
        let (_, _, mapping, _) = parse(&args("http://x add hosting alice p1")).unwrap();
        assert_eq!(mapping, Target::Ready(Mapping::single_host(PartyId("alice".into()), "p1")));
    }

    #[test]
    fn a_hosting_names_every_host_its_permission_and_the_threshold() {
        let (_, _, mapping, _) =
            parse(&args("http://x add hosting alice p1,p2:observe,p3:confirm --threshold 2")).unwrap();
        assert_eq!(mapping, Target::Ready(Mapping::Hosting { party: PartyId("alice".into()), threshold: 2, hosts: [
            ("p1".to_string(), Permission::Confirmation), ("p2".to_string(), Permission::Observation),
            ("p3".to_string(), Permission::Confirmation)].into() }), "a bare host confirms above threshold 1");
        let (_, _, mapping, _) = parse(&args("http://x add hosting alice p1,p2:observe")).unwrap();
        assert_eq!(mapping, Target::Ready(Mapping::Hosting { party: PartyId("alice".into()), threshold: 1, hosts: [
            ("p1".to_string(), Permission::Submission), ("p2".to_string(), Permission::Observation)].into() }),
            "and submits at threshold 1");
    }

    #[test]
    fn a_host_named_twice_or_a_stray_threshold_is_refused() {
        assert!(parse(&args("http://x add hosting alice p1,p1:observe")).unwrap_err().contains("named twice"));
        assert!(parse(&args("http://x add member p1 --threshold 2")).unwrap_err().contains("a hosting or a party key only"));
        assert!(parse(&args("http://x add hosting alice p1 --threshold")).unwrap_err().contains("needs a number"));
    }

    #[test]
    fn a_vetting_takes_a_hex_package_or_hashes_a_file_and_names_its_source() {
        let hex = PackageId([0xab; 32]).to_hex();
        let src = SourceId([0xcd; 32]).to_hex();
        let (_, op, mapping, _) = parse(&args(&format!("http://x remove vet p1 token {hex} {src} 1.2.0"))).unwrap();
        assert_eq!(op, Op::Remove);
        assert_eq!(mapping, Target::Ready(Mapping::VettedPackage { participant: "p1".into(), module: "token".into(),
            package: PackageId([0xab; 32]), version: Version::parse("1.2.0").unwrap(), source: SourceId([0xcd; 32]) }));
        let file = std::env::temp_dir().join(format!("altcanton-vet-{}.wasm", std::process::id()));
        std::fs::write(&file, b"component bytes").unwrap();
        let (_, _, mapping, _) = parse(&args(&format!("http://x add vet p1 token {} {src} 1.0.0", file.display()))).unwrap();
        // U1: the bypass form names the version, since it loads nothing to ask.
        let unversioned = parse(&args(&format!("http://x add vet p1 token {} {src}", file.display()))).unwrap_err();
        let bad = parse(&args(&format!("http://x add vet p1 token {hex} {src} 1.0."))).unwrap_err();
        let without = parse(&args(&format!("http://x add vet p1 token {}", file.display()))).unwrap_err();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(mapping, Target::Ready(Mapping::VettedPackage { participant: "p1".into(), module: "token".into(),
            package: PackageId::of_bytes(b"component bytes"), version: Version::parse("1.0.0").unwrap(),
            source: SourceId([0xcd; 32]) }));
        assert!(without.contains("needs its source id"), "{without}");
        assert!(unversioned.contains("names its version itself"), "{unversioned}");
        assert!(bad.starts_with("version: "), "{bad}");
        assert!(parse(&args(&format!("http://x add vet p1 token /no/such/file.wasm {src} 1.0.0"))).unwrap_err().contains("neither"));
        assert!(parse(&args(&format!("http://x add vet p1 token {hex} xyz 1.0.0"))).unwrap_err().contains("source: xyz"));
    }

    /// The bundle form rebuilds and checks the module before anything is ordered: a bundle
    /// directory that is no bundle fails in `resolve`, which `main` runs after reading the keypairs.
    #[tokio::test]
    async fn a_bundle_that_does_not_rebuild_orders_nothing() {
        let dir = std::env::temp_dir().join(format!("altcanton-vet-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hex = PackageId([0xab; 32]).to_hex();
        let (_, _, target, _) = parse(&args(&format!("http://x add vet p1 token {} {hex}", dir.display()))).unwrap();
        let err = resolve("http://x", None, None, Op::Replace, target).await.unwrap_err().to_string();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(err.starts_with("vet: ") && err.contains("BUNDLE"), "{err}");
    }

    /// `resolve` refuses a rebuild to a package other than the one named, and orders it otherwise.
    #[test]
    fn a_rebuild_to_another_package_than_the_one_named_is_refused() {
        let built = || Ok(altcanton_bundle::Vetting { package: PackageId([0xab; 32]),
            version: Version::parse("2.0.0").unwrap(), source: SourceId([0xcd; 32]), schema: schema_of("token", "2.0.0") });
        let target = |expect| Target::Bundle { participant: "p1".into(), module: "token".into(),
            dir: PathBuf::from("b"), expect, lineage: None };
        let vetted = Mapping::VettedPackage { participant: "p1".into(), module: "token".into(),
            package: PackageId([0xab; 32]), version: Version::parse("2.0.0").unwrap(), source: SourceId([0xcd; 32]) };
        assert_eq!(resolve_with(target(None), |_, _| built()), Ok((vetted.clone(), Some(schema_of("token", "2.0.0")))));
        assert_eq!(resolve_with(target(Some(PackageId([0xab; 32]))), |_, _| built()).map(|r| r.0), Ok(vetted));
        let err = resolve_with(target(Some(PackageId([0xac; 32]))), |_, _| built()).unwrap_err();
        assert!(err.contains("not the expected"), "{err}");
    }

    /// A path to a file that is no `.wasm`, such as a file inside a bundle, is refused rather than
    /// hashed as a component and vetted under the bypass form.
    #[test]
    fn a_file_inside_a_bundle_is_no_component() {
        let src = SourceId([0xcd; 32]).to_hex();
        let file = std::env::temp_dir().join(format!("altcanton-vet-BUNDLE-{}", std::process::id()));
        std::fs::write(&file, b"recipe").unwrap();
        let err = parse(&args(&format!("http://x add vet p1 token {} {src} 1.0.0", file.display()))).unwrap_err();
        std::fs::remove_file(&file).unwrap();
        assert!(err.contains("nor a .wasm component file"), "{err}");
    }

    /// A directory takes the bundle form, with or without the package the operator expects.
    #[test]
    fn a_bundle_directory_names_the_package_it_is_expected_to_rebuild_to() {
        let dir = std::env::temp_dir();
        let hex = PackageId([0xab; 32]).to_hex();
        let bundle = |expect| Target::Bundle { participant: "p1".into(), module: "token".into(), dir: dir.clone(), expect,
            lineage: None };
        assert_eq!(parse(&args(&format!("http://x add vet p1 token {}", dir.display()))).unwrap().2, bundle(None));
        assert_eq!(parse(&args(&format!("http://x add vet p1 token {} {hex}", dir.display()))).unwrap().2,
            bundle(Some(PackageId([0xab; 32]))));
        let built = altcanton_bundle::Vetting { package: PackageId([0xab; 32]), version: Version::parse("1.0.0").unwrap(),
            source: SourceId([0xcd; 32]), schema: schema_of("token", "1.0.0") };
        assert_eq!(expected(&dir, &built, None), Ok(()));
        assert_eq!(expected(&dir, &built, Some(PackageId([0xab; 32]))), Ok(()));
        let err = expected(&dir, &built, Some(PackageId([0xac; 32]))).unwrap_err();
        assert!(err.contains(&PackageId([0xab; 32]).to_hex()) && err.contains(&PackageId([0xac; 32]).to_hex())
            && err.contains(altcanton_bundle::RECIPE), "{err}");
    }

    #[test]
    fn the_ledger_time_tolerance_is_given_in_seconds() {
        let (_, op, _, _) = parse(&args("http://x add domain-parameters 45 60")).unwrap();
        assert_eq!(op, Op::Replace);
        assert!(parse(&args("http://x add domain-parameters 1.5 60")).unwrap_err().contains("whole number"));
        assert!(parse(&args(&format!("http://x add domain-parameters {} 60", i64::MAX))).is_err());
        // The one-parameter form is gone: it reset the interval, and its remove never matched.
        assert!(parse(&args("http://x add ledger-time-tolerance 45")).unwrap_err().contains("domain-parameters"));
    }

    #[test]
    fn domain_parameters_set_the_tolerance_and_the_reconciliation_interval() {
        let (_, _, mapping, _) = parse(&args("http://x add domain-parameters 45 5")).unwrap();
        assert_eq!(mapping, Target::Ready(Mapping::DomainParameters { ledger_time_tolerance_micros: 45_000_000,
            reconciliation_interval_secs: 5, signing_schemes: altcanton_model::topology::default_signing_schemes() }));
        assert!(parse(&args("http://x add domain-parameters 45 0")).unwrap_err().contains("positive"));
        let too_long = altcanton_model::topology::MAX_RECONCILIATION_INTERVAL_SECS + 1;
        assert!(parse(&args(&format!("http://x add domain-parameters 45 {too_long}"))).unwrap_err().contains("positive"));
    }

    /// The crypto agility design, A3: the schemes the domain accepts, Ed25519 alone when the
    /// form leaves them out.
    #[test]
    fn domain_parameters_may_name_the_signing_schemes() {
        use altcanton_model::SigningScheme::{Ed25519, MlDsa65};
        let schemes = |line: &str| match parse(&args(line)) {
            Ok((_, _, Target::Ready(Mapping::DomainParameters { signing_schemes, .. }), _)) => Ok(signing_schemes),
            Ok(_) => panic!("not a DomainParameters"),
            Err(e) => Err(e),
        };
        assert_eq!(schemes("http://x add domain-parameters 45 5 ml-dsa-65,ed25519"), Ok([Ed25519, MlDsa65].into()));
        assert_eq!(schemes("http://x add domain-parameters 45 5 ml-dsa-65"), Ok([MlDsa65].into()));
        assert!(schemes("http://x add domain-parameters 45 5 rsa").unwrap_err().contains("not a signing scheme"));
        assert!(schemes("http://x add domain-parameters 45 5 ed25519 extra").is_err());
        assert!(schemes("http://x add domain-parameters 45 5 ed25519,ed25519").unwrap_err().contains("twice"));
    }

    #[test]
    fn a_party_key_needs_its_key() {
        assert!(parse(&args("http://x add party-key bob")).is_err());
    }

    /// #306 A4b: a key set at every key by default, a hybrid, or at `--threshold`; its id
    /// names the first key listed, and a key named twice is refused.
    #[test]
    fn a_party_key_set_takes_its_threshold_and_names_its_first_key() {
        let (a, b) = (PublicKey::ed25519([7; 32]), PublicKey::ed25519([3; 32]));
        let keys = |extra: &str| match parse(&args(&format!("http://x add party-key bob {a},{b}{extra}"))) {
            Ok((_, _, Target::Ready(Mapping::PartyKey { party, keys }), _)) => (party, keys),
            other => panic!("not a party key: {other:?}"),
        };
        let (party, set) = keys("");
        assert_eq!(party, PartyId::with_fingerprint("bob", &a));
        assert_eq!((set.threshold, set.keys), (2, [a.clone(), b.clone()].into()));
        assert_eq!(keys(" --threshold 1").1.threshold, 1);
        assert!(parse(&args(&format!("http://x add party-key bob {a},{a}"))).unwrap_err().contains("twice"));
        assert!(parse(&args(&format!("http://x add member p1 {a} --threshold 1"))).is_err());
    }

    /// #306 A4a: `domain-key` names the next topology key, and a topology key is never removed.
    #[test]
    fn a_domain_key_rotates_and_is_never_removed() {
        let k = "ed25519:".to_string() + &"07".repeat(32);
        match parse(&args(&format!("http://x add domain-key {k}"))) {
            Ok((_, Op::Replace, Target::Ready(Mapping::DomainKey { key }), _)) =>
                assert_eq!(key, PublicKey::ed25519([7; 32])),
            other => panic!("not a rotation: {other:?}"),
        }
        assert!(parse(&args(&format!("http://x remove domain-key {k}"))).unwrap_err().contains("never removed"));
        assert!(parse(&args("http://x add domain-key")).is_err());
    }
}
