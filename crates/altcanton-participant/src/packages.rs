//! Issue #315, stage P3: a participant takes packages while it runs (the runtime party allocation
//! design, R9 to R12).
//!
//! **A package is checked, stored, loaded and then vetted, in that order.** `UploadPackage` runs
//! every check the participant can run on the bytes alone, through the same
//! [`ComponentRegistry::with_component`] a start runs: admission, the `module()`, `version()` and
//! `schema()` exports, the module's lineage (#332 U3) and each instance against its interface
//! (#264 I9). It then writes the bytes to the store's `package` table
//! (`altcanton_view::packages`), swaps the extended registry in for every later request, and only
//! then orders the vetting, so this participant never vets what it cannot run (R10). Canton's
//! `uploadDar` likewise stores a DAR before it vets it.
//!
//! **The source bundle is rebuilt by the client** (Q4): `just packages upload` rebuilds it with
//! `altcanton_bundle::rebuild`, under the recipe `just topology vet` rebuilds with, and sends the bytes it rebuilt with
//! the bundle's id, which the participant stores and its vetting carries.
//!
//! **A vetting is ordered as a hosting is** (R11), through [`PartyAdmin`]'s dispatcher: signed
//! with this node's member key, under the mapping key's lock (R5), answered once this node's own
//! apply loop has folded it.
//!
//! **Under `--auth`, every call needs `ParticipantAdmin`** (issue #415), checked through
//! [`PartyAdmin`]'s guard before the request is read, so both admin services take one rule.
//!
//! Canton read 2026-12-10 at `digital-asset/canton` `3694e3f`:
//! `community/ledger-api-proto/.../admin/package_management_service.proto`.

use crate::admin::{AdminError, PartyAdmin};
use altcanton_execution::host::{ComponentRegistry, Packages};
use altcanton_model::topology::{Mapping, MappingKey, Op};
use altcanton_model::{DomainId, PackageId, SourceId, Topology};
use altcanton_proto::admin::{self as wire, package_management_service_server::PackageManagementService};
use altcanton_store::SurrealStore;
use altcanton_view::packages::{self as stored, StoredPackage};
use std::sync::Arc;
use tonic::{Request, Response, Status};

/// What a component says it is, once it passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validated {
    pub package: PackageId,
    pub module: String,
    pub version: String,
}

/// What an upload did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uploaded {
    pub package: StoredPackage,
    /// Whether this call stored the package, which was not known before.
    pub stored: bool,
    /// The sequence the vetting was ordered at, when one was.
    pub vetting_sequence: Option<u64>,
}

/// What a removal left behind (issue #443): the vettings and the active contracts a `force`d
/// removal ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub vetted_on: Vec<DomainId>,
    pub in_use: bool,
}

/// One package's vetting after an [`PackageAdmin::update_vetted`] change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VettingResult {
    pub package: PackageId,
    pub vetted: bool,
    /// The sequence the change was ordered at, or `None` when the state already said so.
    pub sequence: Option<u64>,
}

/// One known package and the domains this participant vets it on now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPackage {
    pub package: StoredPackage,
    pub vetted_on: Vec<DomainId>,
}

/// The package management service (R9 to R12).
#[derive(Clone)]
pub struct PackageAdmin {
    parties: PartyAdmin,
    store: SurrealStore,
    packages: Packages,
    /// Held from the check to the swap, so two uploads never build from one registry and lose
    /// one of the two packages.
    loading: Arc<tokio::sync::Mutex<()>>,
}

fn now_micros() -> i64 { altcanton_view::dedup::now_micros() }

/// The source an upload names: 32 bytes, not all zero, which the fold refuses on a vetting (O-Q5).
fn source_of(raw: &[u8]) -> Result<SourceId, AdminError> {
    let bytes: [u8; 32] = raw.try_into().map_err(|_| AdminError::Invalid(format!(
        "source: {} bytes; the id of a source bundle is 32", raw.len())))?;
    if bytes == [0; 32] {
        return Err(AdminError::Invalid("source: all zeros names no bundle".into()));
    }
    Ok(SourceId(bytes))
}

fn store_error(e: impl std::fmt::Debug) -> AdminError { AdminError::Unavailable(format!("the package store: {e:?}")) }

impl PackageAdmin {
    /// The service over this node's store and shared registry. `parties` orders the vettings, and
    /// its guard (`PartyAdmin::with_guard`, applied before it is passed in) checks every call
    /// (issue #415); without one, every caller passes.
    pub fn new(parties: PartyAdmin, store: SurrealStore, packages: Packages) -> PackageAdmin {
        PackageAdmin { parties, store, packages, loading: Arc::new(tokio::sync::Mutex::new(())) }
    }

    /// Run every check an upload runs and keep nothing in the store or the registry (R9,
    /// `ValidatePackage`). A package already loaded passes, as it did when it was loaded. A named
    /// domain must be one this node is on; the checks themselves read no domain, because the
    /// lineage is checked against every build loaded here, not against a domain's vettings.
    ///
    /// **Not free of state**: the compiled component joins wasmtime's on-disk cache, and its
    /// identity the process's identity cache, as any component this process loads does.
    pub async fn validate(&self, component: Vec<u8>, domain: &str) -> Result<Validated, AdminError> {
        if !domain.is_empty() { self.parties.resolve_domain(domain)?; }
        let current = self.packages.current();
        let package = PackageId::of_bytes(&component);
        let identity = if current.component(&package).is_some() {
            altcanton_execution::interp::identity_of(&current, package)
                .map_err(|e| AdminError::Refused(format!("package {package}: {e:#}")))?
        } else {
            extend(current, component).await?.2
        };
        Ok(Validated { package, module: identity.module, version: identity.version.to_string() })
    }

    /// Check, store, load and, when `vet`, vet a component (R9 to R11).
    pub async fn upload(&self, component: Vec<u8>, source: &[u8], vet: bool, domain: &str)
        -> Result<Uploaded, AdminError>
    {
        let source = source_of(source)?;
        // A domain that cannot be named fails the call before anything is stored.
        let domain = if vet { Some(self.parties.resolve_domain(domain)?) } else { None };
        let package = PackageId::of_bytes(&component);
        let size = component.len() as u64;
        let (meta, stored_now) = {
            let _held = self.loading.lock().await;
            let current = self.packages.current();
            if current.component(&package).is_some() {
                // Known: nothing is stored again. A source given now fills in one a `--component`
                // import left unknown, and a different one than the row holds is refused.
                match stored::set_source(&self.store, &package, &source).await.map_err(store_error)? {
                    Some(held) if held != source => return Err(AdminError::Invalid(format!(
                        "package {package} is known with source {}, not {}", held.to_hex(), source.to_hex()))),
                    Some(_) => {}
                    None => return Err(AdminError::Unavailable(format!(
                        "package {package} is loaded but not in the package store"))),
                }
                let meta = stored::get(&self.store, &package).await.map_err(store_error)?
                    .ok_or_else(|| AdminError::Unavailable(format!("package {package} left the package store")))?;
                (meta, false)
            } else {
                let (next, _, identity) = extend(current, component.clone()).await?;
                let meta = StoredPackage { package, module: identity.module, version: identity.version.to_string(),
                    source: Some(source), size, known_since: now_micros() };
                let inserted = stored::insert(&self.store, &meta, &component).await.map_err(store_error)?;
                // Stored before it is loaded, so a package a request can run is one a restart
                // loads again, and a store that fails leaves the registry as it was.
                self.packages.replace(next);
                tracing::info!(node = %self.parties.participant_id(), %package, module = %meta.module,
                    version = %meta.version, size, stored = inserted, "loaded a package");
                if inserted {
                    (meta, true)
                } else {
                    // A row this node did not load: an earlier call whose store write committed
                    // but answered an error. The row is what a restart loads, so it decides.
                    let held = stored::get(&self.store, &package).await.map_err(store_error)?
                        .ok_or_else(|| AdminError::Unavailable(format!("package {package} left the package store")))?;
                    if held.source.is_some_and(|h| h != source) {
                        return Err(AdminError::Invalid(format!("package {package} is known with source {}, not {}",
                            held.source.map(|h| h.to_hex()).unwrap_or_default(), source.to_hex())));
                    }
                    (held, false)
                }
            }
        };
        let vetting_sequence = match domain {
            Some(domain) => {
                // A removal waits for the vetting, and a package removed since is not vetted.
                let _held = self.loading.lock().await;
                self.require_loaded(&meta.package)?;
                self.vet(&domain, &meta).await?
            }
            None => None,
        };
        Ok(Uploaded { package: meta, stored: stored_now, vetting_sequence })
    }

    /// Vet or unvet each package on `domain`, one topology transaction each, in the order given.
    /// Every package must be known here; one that is not fails the call before anything is ordered.
    pub async fn update_vetted(&self, changes: Vec<(PackageId, bool)>, domain: &str)
        -> Result<Vec<VettingResult>, AdminError>
    {
        if changes.is_empty() {
            return Err(AdminError::Invalid("changes: name at least one package to vet or unvet".into()));
        }
        let domain = self.parties.resolve_domain(domain)?;
        let mut metas = Vec::with_capacity(changes.len());
        for (package, vet) in changes {
            let meta = stored::get(&self.store, &package).await.map_err(store_error)?
                .ok_or_else(|| AdminError::Invalid(format!("package {package} is not known to this participant")))?;
            metas.push((meta, vet));
        }
        let mut results = Vec::with_capacity(metas.len());
        // Held across the orders, so a removal cannot slip between the check and the vetting.
        let _held = self.loading.lock().await;
        for (meta, vet) in metas {
            if vet { self.require_loaded(&meta.package)?; }
            let sequence = if vet { self.vet(&domain, &meta).await? } else { self.unvet(&domain, &meta.package).await? };
            results.push(VettingResult { package: meta.package, vetted: vet, sequence });
        }
        Ok(results)
    }

    /// Remove a package (issue #443). Without `force` it is refused while this node vets it on
    /// any domain, or while a contract created under it is active here (Canton's `checkPackageUnused`); with `force` it goes
    /// regardless, and the answer says what was left behind. **Order**: the registry without the
    /// package is built first (its checks can refuse, and nothing has changed yet), then the row
    /// is deleted, then the registry is swapped, so a failing store leaves both as they were and
    /// the running registry never holds a package a restart would not load. The vetting is not
    /// unvetted here: Canton's `RemovePackage` leaves it, and `UpdateVettedPackages` ends it.
    pub async fn remove(&self, package: PackageId, force: bool) -> Result<Removed, AdminError> {
        let _held = self.loading.lock().await;
        let meta = stored::get(&self.store, &package).await.map_err(store_error)?;
        let loaded = self.packages.current().component(&package).is_some();
        if meta.is_none() && !loaded {
            return Err(AdminError::Invalid(format!("package {package} is not known to this participant")));
        }
        let vetted_on = self.vetted_on(&package);
        let in_use = stored::in_use(&self.store, &package).await.map_err(store_error)?;
        if !force {
            if !vetted_on.is_empty() {
                return Err(AdminError::Refused(format!("package {package} is vetted on {}; unvet it first, or force",
                    vetted_on.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", "))));
            }
            if in_use {
                return Err(AdminError::Refused(format!(
                    "package {package} is used by a contract that is active here; archive it first, or force")));
            }
        }
        let current = self.packages.current();
        let next = tokio::task::spawn_blocking(move || current.without_package(&package)).await
            .map_err(|e| AdminError::Unavailable(format!("checking the registry stopped: {e}")))?
            .map_err(|e| AdminError::Refused(format!("package {package} cannot be removed: {e:#}")))?;
        stored::remove(&self.store, &package).await.map_err(store_error)?;
        if let Some(next) = next { self.packages.replace(next); }
        tracing::info!(node = %self.parties.participant_id(), %package, force, in_use,
            vetted = vetted_on.len(), "removed a package");
        Ok(Removed { vetted_on, in_use })
    }

    /// Every stored package, in the order it became known, with the domains it is vetted on now.
    pub async fn list(&self) -> Result<Vec<KnownPackage>, AdminError> {
        let all = stored::list(&self.store).await.map_err(store_error)?;
        Ok(all.into_iter().map(|package| {
            let vetted_on = self.vetted_on(&package.package);
            KnownPackage { package, vetted_on }
        }).collect())
    }

    /// The domains this node vets `package` on now, in id order.
    pub fn vetted_on(&self, package: &PackageId) -> Vec<DomainId> {
        let key = MappingKey::VettedPackage(self.parties.participant_id().to_string(), *package);
        self.parties.topologies().read().iter().filter(|(_, t)| active(t, &key).is_some())
            .map(|(d, _)| d.clone()).collect()
    }

    /// A package to vet must still be loaded: a removal may have run since the caller read it.
    fn require_loaded(&self, package: &PackageId) -> Result<(), AdminError> {
        if self.packages.current().component(package).is_some() { return Ok(()); }
        Err(AdminError::Invalid(format!("package {package} is not known to this participant")))
    }

    /// Order this node's vetting of `meta`'s package on `domain`, unless it vets it there already
    /// under the same source.
    async fn vet(&self, domain: &DomainId, meta: &StoredPackage) -> Result<Option<u64>, AdminError> {
        let source = meta.source.ok_or_else(|| AdminError::Refused(format!(
            "package {} came from a --component file and its source bundle is unknown; upload it with its \
             bundle's source to vet it", meta.package)))?;
        let version = altcanton_model::schema::Version::parse(&meta.version)
            .map_err(|e| AdminError::Unavailable(format!("package {}: its stored version {}: {e}", meta.package, meta.version)))?;
        let mapping = Mapping::VettedPackage { participant: self.parties.participant_id().to_string(),
            module: meta.module.clone(), package: meta.package, version, source };
        let key = mapping.key();
        let sequence = self.parties.order_own(domain.as_str(), key.clone(), move |t| {
            Ok((active(t, &key) != Some(&mapping)).then_some((Op::Replace, mapping)))
        }).await?;
        if let Some(seq) = sequence {
            tracing::info!(node = %self.parties.participant_id(), %domain, package = %meta.package, seq, "vetted a package");
        }
        Ok(sequence)
    }

    /// Order the removal of this node's vetting of `package` on `domain`, unless it vets it not.
    async fn unvet(&self, domain: &DomainId, package: &PackageId) -> Result<Option<u64>, AdminError> {
        let key = MappingKey::VettedPackage(self.parties.participant_id().to_string(), *package);
        let sequence = self.parties.order_own(domain.as_str(), key.clone(), move |t| {
            Ok(active(t, &key).map(|m| (Op::Remove, m.clone())))
        }).await?;
        if let Some(seq) = sequence {
            tracing::info!(node = %self.parties.participant_id(), %domain, %package, seq, "unvetted a package");
        }
        Ok(sequence)
    }
}

/// The mapping `key` holds now, when it is active.
fn active<'a>(t: &'a Topology, key: &MappingKey) -> Option<&'a Mapping> {
    t.last_entry(key).filter(|(_, tx)| tx.op == Op::Replace).map(|(_, tx)| &tx.mapping)
}

/// `current` with `component` loaded beside it, or the registry's refusal as the call's. Compiling
/// and calling the component's exports is blocking work, so it runs off the async workers that the
/// apply loop and the requests share.
async fn extend(current: Arc<ComponentRegistry>, component: Vec<u8>)
    -> Result<(ComponentRegistry, PackageId, altcanton_execution::interp::Identity), AdminError>
{
    tokio::task::spawn_blocking(move || current.with_component(None, component)).await
        .map_err(|e| AdminError::Unavailable(format!("checking the component stopped: {e}")))?
        .map_err(|e| AdminError::Invalid(format!("the component is refused: {e:#}")))
}

/// Load a store-backed participant's packages (R10): every package its `package` table holds,
/// then each `--component` file not already there, checked as an upload is and imported into the
/// table with no source. **The table is the one source**: a file already stored is a no-op, as a
/// second upload is, and a file whose bytes are stored under another module is refused.
pub async fn load_at_start(node: &str, store: &SurrealStore, components: &[(String, std::path::PathBuf)])
    -> Result<Packages, String>
{
    let held = stored::load_all(store).await.map_err(|e| format!("reading the package store: {e:?}"))?;
    let count = held.len();
    let mut registry = ComponentRegistry::from_bytes(held.into_iter().map(|(m, b)| (m.module, b)).collect())
        .map_err(|e| format!("the package store holds a package this node refuses: {e:#}"))?;
    for (module, path) in components {
        let bytes = std::fs::read(path).map_err(|e| format!("module {module}: cannot read {}: {e}", path.display()))?;
        let package = PackageId::of_bytes(&bytes);
        if registry.component(&package).is_some() {
            match registry.module_of(&package) {
                Some(m) if m == module => continue,
                other => return Err(format!("{} is configured as module {module}, but the package store holds it \
                    as module {}", path.display(), other.unwrap_or("(none)"))),
            }
        }
        let size = bytes.len() as u64;
        let (next, _, identity) = registry.with_component(Some(module), bytes.clone())
            .map_err(|e| format!("{}: {e:#}", path.display()))?;
        let meta = StoredPackage { package, module: identity.module, version: identity.version.to_string(),
            source: None, size, known_since: now_micros() };
        stored::insert(store, &meta, &bytes).await.map_err(|e| format!("storing {}: {e:?}", path.display()))?;
        tracing::info!(node, %package, module = %meta.module, path = %path.display(),
            "imported a --component file into the package store");
        registry = next;
    }
    tracing::info!(node, stored = count, configured = components.len(), "packages loaded");
    Ok(Packages::new(registry))
}

fn details(k: KnownPackage) -> wire::PackageDetails {
    let p = k.package;
    wire::PackageDetails { package_id: p.package.to_hex(), package_size: p.size, name: p.module, version: p.version,
        known_since_micros: p.known_since, source: p.source.map(|s| s.0.to_vec()).unwrap_or_default(),
        vetted_on: k.vetted_on.into_iter().map(|d| d.as_str().to_string()).collect() }
}

fn package_id(raw: &str) -> Result<PackageId, AdminError> {
    PackageId::from_hex(raw).ok_or_else(|| AdminError::Invalid(format!("package_id {raw:?}: not 64 hex digits")))
}

#[tonic::async_trait]
impl PackageManagementService for PackageAdmin {
    async fn list_known_packages(&self, request: Request<wire::ListKnownPackagesRequest>)
        -> Result<Response<wire::ListKnownPackagesResponse>, Status>
    {
        self.parties.admin_only(&request).await?;
        Ok(Response::new(wire::ListKnownPackagesResponse {
            package_details: self.list().await?.into_iter().map(details).collect() }))
    }

    async fn upload_package(&self, request: Request<wire::UploadPackageRequest>)
        -> Result<Response<wire::UploadPackageResponse>, Status>
    {
        self.parties.admin_only(&request).await?;
        use wire::upload_package_request::VettingChange;
        let r = request.into_inner();
        let vet = match VettingChange::try_from(r.vetting_change) {
            Ok(VettingChange::Unspecified | VettingChange::VetAllPackages) => true,
            Ok(VettingChange::DontVetAnyPackages) => false,
            Err(_) => return Err(Status::invalid_argument(format!("vetting_change: {} is no value", r.vetting_change))),
        };
        let up = self.upload(r.component, &r.source, vet, &r.domain).await?;
        let vetted_on = self.vetted_on(&up.package.package);
        Ok(Response::new(wire::UploadPackageResponse {
            package_details: Some(details(KnownPackage { package: up.package, vetted_on })),
            stored: up.stored, vetting_sequence: up.vetting_sequence }))
    }

    async fn validate_package(&self, request: Request<wire::ValidatePackageRequest>)
        -> Result<Response<wire::ValidatePackageResponse>, Status>
    {
        self.parties.admin_only(&request).await?;
        let r = request.into_inner();
        let v = self.validate(r.component, &r.domain).await?;
        Ok(Response::new(wire::ValidatePackageResponse { package_id: v.package.to_hex(), name: v.module,
            version: v.version }))
    }

    async fn remove_package(&self, request: Request<wire::RemovePackageRequest>)
        -> Result<Response<wire::RemovePackageResponse>, Status>
    {
        self.parties.admin_only(&request).await?;
        let r = request.into_inner();
        let removed = self.remove(package_id(&r.package_id)?, r.force).await?;
        Ok(Response::new(wire::RemovePackageResponse {
            vetted_on: removed.vetted_on.into_iter().map(|d| d.as_str().to_string()).collect(), in_use: removed.in_use }))
    }

    async fn update_vetted_packages(&self, request: Request<wire::UpdateVettedPackagesRequest>)
        -> Result<Response<wire::UpdateVettedPackagesResponse>, Status>
    {
        self.parties.admin_only(&request).await?;
        use wire::vetted_packages_change::Operation;
        let r = request.into_inner();
        let mut changes = Vec::new();
        for change in r.changes {
            let (refs, vet) = match change.operation {
                Some(Operation::Vet(v)) => (v.packages, true),
                Some(Operation::Unvet(u)) => (u.packages, false),
                None => return Err(Status::invalid_argument("a change names neither vet nor unvet")),
            };
            for p in refs { changes.push((package_id(&p.package_id)?, vet)); }
        }
        let results = self.update_vetted(changes, &r.domain).await?;
        Ok(Response::new(wire::UpdateVettedPackagesResponse { results: results.into_iter().map(|v| wire::VettingResult {
            package_id: v.package.to_hex(), vetted: v.vetted, sequence: v.sequence }).collect() }))
    }
}
