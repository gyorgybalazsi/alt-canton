//! Interface views a participant serves on its read API (#264, I11).
//!
//! A read filter may name an interface, and ask for each matching contract's view of it. The
//! participant computes the view when it serves the event, by calling the template build's
//! `instance-view` export in `Mode::Pure`, as `agreement` is recomputed rather than stored.
//!
//! **Which build computes the view (the design's Q8, I11).** Canton computes it under "an
//! optimal package-id" that `IndexServiceImpl.InterfaceViewPackageUpgrade` picks, from the stored
//! argument, and names the build in `InterfaceView.implementation_package_id`
//! (`LfValueTranslation.toInterfaceView`, digital-asset/canton at 3694e3f, read 2026-12-08).
//! Here the build is the newest build of the template's module that this participant loaded,
//! that the caller says it vets, that still declares the instance, and whose version is above the
//! creation build's; the argument is translated to it as #332 U4 translates one. With no such
//! build, the creation build computes it.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use altcanton_model::fieldmap::FieldMap;
use altcanton_model::{CodeRef, ContractId, PackageId, Value};

use crate::host::{ComponentRegistry, Packages};
use crate::interp::{identity_of, instance_view, ExErr, HandleEntry, InterpCtx};

/// How many computed views [`InterfaceViews`] keeps before it starts again. A view is a pure
/// function of its contract, interface and build, so a dropped entry costs only a recomputation.
const CACHE_ENTRIES: usize = 10_000;

/// Why [`InterfaceViews::implementers`] answered no set.
#[derive(Debug)]
pub enum Implementers {
    /// No loaded build declares the interface.
    Unknown(String),
    /// A loaded build's identity could not be read.
    Internal(String),
}

/// One served view: the build that computed it, and the view or why it failed.
#[derive(Debug)]
pub struct ServedView {
    /// The template build the view ran in. `None` when no build could be chosen.
    pub package: Option<PackageId>,
    pub view: Result<Value, ExErr>,
}

/// The participant's interface views, over its registry. **Each call reads the registry in
/// place when it starts** ([`Packages::current`]), so a package uploaded at runtime (#315 R10)
/// serves the next read, and a read in flight finishes on the list it started with.
pub struct InterfaceViews {
    packages: Packages,
    cache: Mutex<HashMap<(ContractId, CodeRef, PackageId), Value>>,
}

impl InterfaceViews {
    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<InterfaceViews> {
        Ok(InterfaceViews::over(Packages::load(components)?))
    }

    /// Over a participant's shared registry, so a runtime upload reaches its views too.
    pub fn over(packages: Packages) -> InterfaceViews {
        InterfaceViews { packages, cache: Mutex::default() }
    }

    /// Every build of `module` this participant has loaded now.
    pub fn builds_of(&self, module: &str) -> Vec<PackageId> { self.packages.current().packages_of(module).to_vec() }

    /// Every template build this participant loaded that declares an instance of `interface`,
    /// as `(package, template)`: what an interface filter matches. Refused as
    /// [`Implementers::Unknown`] when no loaded build of the interface's module declares it, as
    /// Canton refuses a filter naming an interface no known package defines.
    pub fn implementers(&self, interface: &CodeRef) -> Result<BTreeSet<(PackageId, CodeRef)>, Implementers> {
        let registry = self.packages.current();
        let identity = |p: &PackageId| identity_of(&registry, *p).map_err(|e| Implementers::Internal(format!("{e:#}")));
        let mut declared = false;
        for p in registry.packages_of(&interface.module) {
            declared |= identity(p)?.schema.interfaces.contains_key(&interface.name);
        }
        if !declared {
            return Err(Implementers::Unknown(format!("no loaded build of module {} declares interface {}",
                interface.module, interface.name)));
        }
        let mut out = BTreeSet::new();
        for (module, packages) in registry.modules() {
            for p in packages {
                let identity = identity(p)?;
                for (tpl, m, n) in identity.schema.instances.keys() {
                    if *m == interface.module && *n == interface.name {
                        out.insert((*p, CodeRef::new(module, tpl)));
                    }
                }
            }
        }
        Ok(out)
    }

    /// The build a served view of `template`'s instance of `interface` runs in, for a contract
    /// created under `creation`: the newest loaded build of the module that `vetted` accepts,
    /// that declares the instance and whose version is above the creation build's, else the
    /// creation build.
    pub fn view_build(&self, creation: PackageId, template: &CodeRef, interface: &CodeRef,
        vetted: &(dyn Fn(&PackageId) -> bool + Sync)) -> Result<PackageId, ExErr>
    {
        view_build(&self.packages.current(), creation, template, interface, vetted)
    }

    /// The view of contract `cid`, created under `creation` as `template` with `arguments`, as
    /// `interface`, computed in the build [`InterfaceViews::view_build`] picks. Never fails the
    /// read: a failure is the view's own.
    pub async fn view(&self, cid: &ContractId, creation: PackageId, template: &CodeRef, arguments: &FieldMap,
        interface: &CodeRef, vetted: &(dyn Fn(&PackageId) -> bool + Sync)) -> ServedView
    {
        let registry = self.packages.current();
        let package = match view_build(&registry, creation, template, interface, vetted) {
            Ok(p) => p,
            Err(e) => return ServedView { package: None, view: Err(e) },
        };
        let key = (cid.clone(), interface.clone(), package);
        if let Some(v) = self.cache.lock().expect("view cache lock poisoned").get(&key) {
            return ServedView { package: Some(package), view: Ok(v.clone()) };
        }
        let view = compute(&registry, creation, package, cid, template, arguments, interface).await;
        // Only a success is kept: a failed view is computed again on every read that asks.
        if let Ok(v) = &view {
            let mut cache = self.cache.lock().expect("view cache lock poisoned");
            if cache.len() >= CACHE_ENTRIES { cache.clear(); }
            cache.insert(key, v.clone());
        }
        ServedView { package: Some(package), view }
    }
}

fn view_build(registry: &Arc<ComponentRegistry>, creation: PackageId, template: &CodeRef, interface: &CodeRef,
    vetted: &(dyn Fn(&PackageId) -> bool + Sync)) -> Result<PackageId, ExErr>
{
    if registry.component(&creation).is_none() {
        return Err(ExErr::MissingModule(format!("{} (package {creation})", template.module)));
    }
    let floor = identity_of(registry, creation).map_err(ExErr::Trap)?.version;
    let mut best: Option<(altcanton_model::schema::Version, PackageId)> = None;
    for p in registry.packages_of(&template.module) {
        if *p == creation || !vetted(p) { continue; }
        let identity = identity_of(registry, *p).map_err(ExErr::Trap)?;
        if identity.version <= floor { continue; }
        // Defence in depth: U3's lineage check already refuses a later build that drops an
        // instance (`MissingImplementation`), so no loaded build above the creation build
        // lacks one the creation build declares.
        if identity.schema.instance(&template.name, &interface.module, &interface.name).is_none() { continue; }
        if best.as_ref().is_none_or(|(v, _)| identity.version > *v) { best = Some((identity.version, *p)); }
    }
    Ok(best.map_or(creation, |(_, p)| p))
}

async fn compute(registry: &Arc<ComponentRegistry>, creation: PackageId, package: PackageId, cid: &ContractId,
    template: &CodeRef, arguments: &FieldMap, interface: &CodeRef) -> Result<Value, ExErr>
{
    let identity = identity_of(registry, package).map_err(ExErr::Trap)?;
    // A contract of a template whose creation build has no instance reaches here only when
    // a caller asks for a view no filter matched; no participant path does.
    if identity.schema.instance(&template.name, &interface.module, &interface.name).is_none() {
        return Err(ExErr::Reject(format!("{template} (package {package}) does not implement interface {interface}")));
    }
    let arguments = if package == creation { arguments.clone() } else {
        let from = identity_of(registry, creation).map_err(ExErr::Trap)?;
        crate::upgrade::translate(arguments, &template.name, &from.schema, &identity.schema)
            .map_err(ExErr::Upgrade)?
    };
    // The view runs in the template build; no interface code runs, so the interface build
    // the entry names is never called. Any loaded one serves, and none is needed.
    let iface_package = registry.packages_of(&interface.module).first().copied().unwrap_or(package);
    let builder = Arc::new(Mutex::new(crate::builder::PartialTx::new(Vec::new(), altcanton_model::Seed::ZERO)));
    let ctx = InterpCtx::new(registry.clone(), Arc::new(crate::interp::NoContracts), builder);
    let entry = HandleEntry { target: cid.clone(), code_ref: template.clone(), package, arguments,
        iface: interface.clone(), iface_package };
    instance_view(&ctx, &entry).await
}
