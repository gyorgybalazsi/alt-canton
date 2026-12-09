//! Canton's `UserManagementService` on the participant (issue #317's design, D4, D5 and section 5).
//!
//! **Derived from Canton**, read 2026-12-09 at `digital-asset/canton` `3694e3f`:
//! `ledger-api-core/.../platform/apiserver/services/admin/ApiUserManagementService.scala`. Every
//! call needs `ParticipantAdmin`, except that a user may read itself and its own rights. The
//! three self-protection guards are Canton's, with its code, `INVALID_ARGUMENT`: a user cannot
//! deactivate itself, delete itself, or revoke its own `ParticipantAdmin`, so the last
//! administrator cannot lock everyone out by accident. `ListUsers` takes a page size of 0 as the
//! maximum, 1000, and refuses a negative one, as Canton's does; its page token is the last id of
//! the page before, where Canton's is that id in base64.
//!
//! **Departure:** a grant does not check that a party exists or is hosted here, as in Canton's
//! default; the hosting check at submission still runs (D5). Nor does it check a party id's
//! syntax, which Canton's `requireParty` does: a malformed party matches no request, so the
//! right is inert.
//!
//! **Departure:** the service is served only under `--auth`, where Canton serves it under its
//! wildcard too: with no tokens, users mean nothing, and an open service would let anyone grant
//! themselves rights before authentication is turned on.

use crate::auth::Guard;
use altcanton_auth::rights::{check_user_id, Caller, Need, Right, MAX_RIGHTS_PER_USER};
use altcanton_proto::user_management as pb;
use altcanton_proto::user_management::user_management_service_server::UserManagementService;
use altcanton_store::SurrealStore;
use altcanton_view::users::{self, User, UserError};
use std::sync::Arc;
use tonic::{Request, Response, Status};

/// The largest `ListUsers` page (Canton's `maxUsersPageSize` default).
pub const MAX_PAGE: usize = 1000;

/// The service, over this participant's store.
pub struct UserManagement {
    store: SurrealStore,
    guard: Arc<Guard>,
}

impl UserManagement {
    pub fn new(store: SurrealStore, guard: Arc<Guard>) -> UserManagement { UserManagement { store, guard } }
}

fn status(e: UserError) -> Status {
    match e {
        UserError::AlreadyExists(u) => Status::already_exists(format!("user {u:?} already exists")),
        UserError::NotFound(u) => Status::not_found(format!("user {u:?} does not exist")),
        UserError::TooManyRights { user, would_hold } => Status::failed_precondition(format!(
            "user {user:?} would hold {would_hold} rights, more than the {MAX_RIGHTS_PER_USER} allowed")),
        UserError::Store(m) => Status::unavailable(format!("the participant's user store failed: {m}")),
    }
}

fn store_status(e: altcanton_validation::StoreError) -> Status {
    Status::unavailable(format!("the participant's user store failed: {e:?}"))
}

fn user_id(raw: &str) -> Result<String, Status> {
    check_user_id(raw).map_err(Status::invalid_argument)?;
    Ok(raw.to_string())
}

/// A right off the wire. A per-party right needs a party.
pub fn right_of(r: &pb::Right) -> Result<Right, Status> {
    use pb::right::Kind;
    let party = |p: &str| {
        if p.is_empty() { Err(Status::invalid_argument("a right names an empty party")) } else { Ok(p.to_string()) }
    };
    Ok(match r.kind.as_ref().ok_or_else(|| Status::invalid_argument("a right has no kind"))? {
        Kind::ParticipantAdmin(_) => Right::ParticipantAdmin,
        Kind::CanActAs(x) => Right::CanActAs(party(&x.party)?),
        Kind::CanReadAs(x) => Right::CanReadAs(party(&x.party)?),
        Kind::CanExecuteAs(x) => Right::CanExecuteAs(party(&x.party)?),
        Kind::CanReadAsAnyParty(_) => Right::CanReadAsAnyParty,
        Kind::CanExecuteAsAnyParty(_) => Right::CanExecuteAsAnyParty,
        Kind::CanActAsAnyParty(_) => Right::CanActAsAnyParty,
    })
}

/// A right onto the wire.
pub fn right_to(r: &Right) -> pb::Right {
    use pb::right::{self as w, Kind};
    pb::Right { kind: Some(match r {
        Right::ParticipantAdmin => Kind::ParticipantAdmin(w::ParticipantAdmin {}),
        Right::CanActAs(p) => Kind::CanActAs(w::CanActAs { party: p.clone() }),
        Right::CanReadAs(p) => Kind::CanReadAs(w::CanReadAs { party: p.clone() }),
        Right::CanExecuteAs(p) => Kind::CanExecuteAs(w::CanExecuteAs { party: p.clone() }),
        Right::CanReadAsAnyParty => Kind::CanReadAsAnyParty(w::CanReadAsAnyParty {}),
        Right::CanExecuteAsAnyParty => Kind::CanExecuteAsAnyParty(w::CanExecuteAsAnyParty {}),
        Right::CanActAsAnyParty => Kind::CanActAsAnyParty(w::CanActAsAnyParty {}),
    }) }
}

fn rows_of(rights: &[pb::Right]) -> Result<Vec<(String, String)>, Status> {
    if rights.len() > MAX_RIGHTS_PER_USER {
        return Err(Status::invalid_argument(format!(
            "{} rights in one request, more than the {MAX_RIGHTS_PER_USER} a user may hold", rights.len())));
    }
    rights.iter().map(|r| right_of(r).map(|r| (r.kind().to_string(), r.party().to_string()))).collect()
}

fn wire_rights(rows: &[(String, String)]) -> Result<Vec<pb::Right>, Status> {
    rows.iter().map(|(k, p)| Right::from_parts(k, p).map(|r| right_to(&r)).map_err(Status::internal)).collect()
}

fn user_to(u: &User) -> pb::User {
    pb::User { id: u.id.clone(), primary_party: u.primary_party.clone(), is_deactivated: u.is_deactivated }
}

impl UserManagement {
    async fn admin(&self, request_ext: &tonic::Extensions) -> Result<Caller, Status> {
        self.guard.authorize(request_ext, &[Need::Admin]).await
    }

    /// The user a read names: the caller for an empty id, and only an administrator may read
    /// another (Canton's `MatchUserIdForUserRead`).
    async fn readable(&self, ext: &tonic::Extensions, requested: &str) -> Result<String, Status> {
        let caller = self.guard.caller(ext).await?;
        let id = if requested.is_empty() {
            match &caller {
                Caller::User { id, .. } => id.clone(),
                Caller::Wildcard => return Err(Status::invalid_argument("user_id is empty, and no token names a user")),
            }
        } else {
            user_id(requested)?
        };
        if caller.user_id() != id {
            altcanton_auth::rights::authorize(&caller, &[Need::Admin])?;
        }
        Ok(id)
    }
}

#[tonic::async_trait]
impl UserManagementService for UserManagement {
    async fn create_user(&self, request: Request<pb::CreateUserRequest>)
        -> Result<Response<pb::CreateUserResponse>, Status>
    {
        self.admin(request.extensions()).await?;
        let r = request.into_inner();
        let u = r.user.ok_or_else(|| Status::invalid_argument("user is not set"))?;
        let user = User { id: user_id(&u.id)?, primary_party: u.primary_party, is_deactivated: u.is_deactivated };
        users::create(&self.store, &user, &rows_of(&r.rights)?).await.map_err(status)?;
        tracing::info!(user = %user.id, rights = r.rights.len(), "user created");
        Ok(Response::new(pb::CreateUserResponse { user: Some(user_to(&user)) }))
    }

    async fn get_user(&self, request: Request<pb::GetUserRequest>) -> Result<Response<pb::GetUserResponse>, Status> {
        let id = self.readable(request.extensions(), &request.get_ref().user_id).await?;
        let u = users::get(&self.store, &id).await.map_err(store_status)?
            .ok_or_else(|| status(UserError::NotFound(id)))?;
        Ok(Response::new(pb::GetUserResponse { user: Some(user_to(&u)) }))
    }

    async fn update_user(&self, request: Request<pb::UpdateUserRequest>)
        -> Result<Response<pb::UpdateUserResponse>, Status>
    {
        let caller = self.admin(request.extensions()).await?;
        let r = request.into_inner();
        let u = r.user.ok_or_else(|| Status::invalid_argument("user is not set"))?;
        let id = user_id(&u.id)?;
        let (mut party, mut deactivate) = (None, None);
        for path in r.update_mask.map(|m| m.paths).unwrap_or_default() {
            match path.as_str() {
                "primary_party" => party = Some(u.primary_party.clone()),
                "is_deactivated" => deactivate = Some(u.is_deactivated),
                other => return Err(Status::invalid_argument(format!(
                    "update_mask names {other:?}; only primary_party and is_deactivated may change"))),
            }
        }
        if deactivate == Some(true) && caller.user_id() == id {
            return Err(Status::invalid_argument("Requesting user cannot self-deactivate"));
        }
        let updated = users::update(&self.store, &id, party.as_deref(), deactivate).await.map_err(status)?;
        self.guard.forget(&id);
        tracing::info!(user = %id, deactivated = updated.is_deactivated, "user updated");
        Ok(Response::new(pb::UpdateUserResponse { user: Some(user_to(&updated)) }))
    }

    async fn delete_user(&self, request: Request<pb::DeleteUserRequest>)
        -> Result<Response<pb::DeleteUserResponse>, Status>
    {
        let caller = self.admin(request.extensions()).await?;
        let id = user_id(&request.get_ref().user_id)?;
        if caller.user_id() == id {
            return Err(Status::invalid_argument("Requesting user cannot delete itself"));
        }
        users::delete(&self.store, &id).await.map_err(status)?;
        self.guard.forget(&id);
        tracing::info!(user = %id, "user deleted");
        Ok(Response::new(pb::DeleteUserResponse {}))
    }

    async fn list_users(&self, request: Request<pb::ListUsersRequest>)
        -> Result<Response<pb::ListUsersResponse>, Status>
    {
        self.admin(request.extensions()).await?;
        let r = request.into_inner();
        if r.page_size < 0 {
            return Err(Status::invalid_argument("page_size is negative"));
        }
        let size = if r.page_size == 0 { MAX_PAGE } else { (r.page_size as usize).min(MAX_PAGE) };
        let after = (!r.page_token.is_empty()).then_some(r.page_token.as_str());
        let page = users::list(&self.store, after, size).await.map_err(store_status)?;
        let next = if page.len() < size { String::new() } else { page.last().map(|u| u.id.clone()).unwrap_or_default() };
        Ok(Response::new(pb::ListUsersResponse { users: page.iter().map(user_to).collect(), next_page_token: next }))
    }

    async fn grant_user_rights(&self, request: Request<pb::GrantUserRightsRequest>)
        -> Result<Response<pb::GrantUserRightsResponse>, Status>
    {
        self.admin(request.extensions()).await?;
        let r = request.into_inner();
        let id = user_id(&r.user_id)?;
        let new = users::grant(&self.store, &id, &rows_of(&r.rights)?).await.map_err(status)?;
        self.guard.forget(&id);
        tracing::info!(user = %id, granted = new.len(), "rights granted");
        Ok(Response::new(pb::GrantUserRightsResponse { newly_granted_rights: wire_rights(&new)? }))
    }

    async fn revoke_user_rights(&self, request: Request<pb::RevokeUserRightsRequest>)
        -> Result<Response<pb::RevokeUserRightsResponse>, Status>
    {
        let caller = self.admin(request.extensions()).await?;
        let r = request.into_inner();
        let id = user_id(&r.user_id)?;
        let rows = rows_of(&r.rights)?;
        if caller.user_id() == id && rows.iter().any(|(k, _)| k == Right::ParticipantAdmin.kind()) {
            return Err(Status::invalid_argument("Requesting user cannot remove own admin rights"));
        }
        let gone = users::revoke(&self.store, &id, &rows).await.map_err(status)?;
        self.guard.forget(&id);
        tracing::info!(user = %id, revoked = gone.len(), "rights revoked");
        Ok(Response::new(pb::RevokeUserRightsResponse { newly_revoked_rights: wire_rights(&gone)? }))
    }

    async fn list_user_rights(&self, request: Request<pb::ListUserRightsRequest>)
        -> Result<Response<pb::ListUserRightsResponse>, Status>
    {
        let id = self.readable(request.extensions(), &request.get_ref().user_id).await?;
        let (_, rows) = users::get_with_rights(&self.store, &id).await.map_err(store_status)?
            .ok_or_else(|| status(UserError::NotFound(id)))?;
        Ok(Response::new(pb::ListUserRightsResponse { rights: wire_rights(&rows)? }))
    }
}
