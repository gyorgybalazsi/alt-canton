//! The read API's interface filters and views (#264, I11), over the builds this participant
//! loaded. `altcanton_execution::views` computes a view; this module says which builds the
//! participant vets, and puts the answer in the wire's shape.

use crate::topology::{Topologies, LATEST};
use altcanton_execution::views::InterfaceViews;
use altcanton_model::{CodeRef, DomainId, PackageId};
use altcanton_proto::ledger as pb;
use altcanton_proto::transaction as tx;
use altcanton_view::reads;
use std::collections::BTreeSet;
use tonic::Status;

/// What serves interface filters and views on one participant.
pub struct ServedViews {
    views: InterfaceViews,
    /// The participant's member name, whose vettings pick a view's build.
    participant: String,
    /// Every domain's topology. `None` vets nothing, so every view runs in its creation build.
    topologies: Option<Topologies>,
}

impl ServedViews {
    /// Loads `components` into a registry of its own, as the submission service and the apply
    /// loop do.
    pub fn new(components: Vec<(String, std::path::PathBuf)>, participant: &str, topologies: Option<Topologies>)
        -> Result<ServedViews, String>
    {
        Ok(ServedViews { views: InterfaceViews::new(components).map_err(|e| format!("{e:#}"))?, participant: participant.to_string(), topologies })
    }

    /// Every `(package, template)` that implements `interface` among the loaded builds. An
    /// interface no loaded build declares is refused `NOT_FOUND`, as Canton refuses a filter
    /// naming an unknown interface (`TEMPLATES_OR_INTERFACES_NOT_FOUND`).
    pub fn implementers(&self, interface: &CodeRef) -> Result<BTreeSet<(PackageId, CodeRef)>, Status> {
        use altcanton_execution::views::Implementers;
        self.views.implementers(interface).map_err(|e| match e {
            Implementers::Unknown(m) =>
                crate::ledger_api::coded_status_as(tonic::Code::NotFound, "TEMPLATES_OR_INTERFACES_NOT_FOUND", m, &[]),
            Implementers::Internal(m) => Status::internal(m),
        })
    }

    /// `c`'s view as `interface`, for a contract active on `domain`. A failure is the view's
    /// own `view_status`, as Canton's, so it never fails the read.
    pub async fn view(&self, c: &reads::CreatedEvent, domain: &DomainId, interface: &CodeRef) -> pb::InterfaceView {
        // Read before the view runs, so no lock is held across it.
        let vetted: BTreeSet<PackageId> = match &self.topologies {
            None => BTreeSet::new(),
            Some(t) => match t.read().get(domain) {
                None => BTreeSet::new(),
                Some(t) => self.views.builds_of(&c.template.module).into_iter()
                    .filter(|p| t.vets(&self.participant, &c.template.module, p, LATEST)).collect(),
            },
        };
        let vetted = |p: &PackageId| vetted.contains(p);
        let served = self.views.view(&c.contract_id, c.package, &c.template, &c.create_arguments, interface, &vetted).await;
        // As Canton's: the build is named only when the view was computed.
        let (view_status, view_value, implementation_package) = match served.view {
            Ok(v) => (pb::ViewStatus { code: 0, message: String::new() }, Some(altcanton_proto::codec::value_to_proto(&v)),
                served.package.map(|p| p.0.to_vec()).unwrap_or_default()),
            Err(e) => {
                let s = crate::submission::status_of(e);
                (pb::ViewStatus { code: s.code() as i32, message: s.message().to_string() }, None, Vec::new())
            }
        };
        pb::InterfaceView {
            interface_id: Some(tx::CodeRef { module: interface.module.clone(), name: interface.name.clone() }),
            view_status: Some(view_status),
            view_value,
            implementation_package,
        }
    }
}
