//! The participant's users and their rights (issue #317's design, D4), kept in its own database
//! beside the ledger, as Canton's `UserManagementStore` keeps them in the participant's.
//!
//! Two tables, both documents outside the event graph:
//!
//! | Record | Fields |
//! |---|---|
//! | `ledger_user:⟨id⟩` | `user_id`, `primary_party` (empty for none), `is_deactivated` |
//! | `user_right:[user id, kind, party]` | `user` (the user id), `kind`, `party` (empty for a right that names none) |
//!
//! The table is `ledger_user`, not `user`, to keep clear of SurrealDB's own `USER` statement.
//! **Each write is one transaction**, so a grant of several rights lands whole, and the
//! [`MAX_RIGHTS`] bound is checked inside it. A right is a `(kind, party)` pair here; the
//! participant reads it into `altcanton_auth::rights::Right`, which this crate does not depend on.

use altcanton_store::script::{self, int, rows, string, Row, Script};
use altcanton_store::SurrealStore;
use altcanton_validation::StoreError;
use surrealdb::types::Value;

/// The most rights one user holds (Canton's `maxRightsPerUser`).
pub const MAX_RIGHTS: usize = 1000;

/// One user, as the store holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: String,
    /// The empty string when the user has none.
    pub primary_party: String,
    pub is_deactivated: bool,
}

/// A right as `(kind, party)`, `party` empty for one that names none.
pub type RightRow = (String, String);

/// Why a user write was refused. Every other failure is a [`StoreError`].
#[derive(Debug, PartialEq, Eq)]
pub enum UserError {
    AlreadyExists(String),
    NotFound(String),
    /// The grant would leave the user with more than [`MAX_RIGHTS`] rights.
    TooManyRights { user: String, would_hold: usize },
    Store(String),
}

impl From<StoreError> for UserError {
    fn from(e: StoreError) -> Self { UserError::Store(format!("{e:?}")) }
}

// The markers a `THROW` carries back, so a refusal is told apart from a store failure.
const EXISTS: &str = "altcanton-users: exists";
const MISSING: &str = "altcanton-users: missing";
const TOO_MANY: &str = "altcanton-users: too many rights";

fn refusal(e: StoreError, user: &str) -> UserError {
    let m = format!("{e:?}");
    if m.contains(EXISTS) { UserError::AlreadyExists(user.to_string()) }
    else if m.contains(MISSING) { UserError::NotFound(user.to_string()) }
    else { UserError::Store(m) }
}

fn user_record(s: &mut Script, id: &str) -> String {
    let i = s.bind(string(id));
    s.let_var(format!("type::record('ledger_user', {i})"))
}

fn insert_rights(s: &mut Script, id: &str, rights: &[RightRow]) {
    for (kind, party) in rights {
        let (u, k, p) = (s.bind(string(id)), s.bind(string(kind.clone())), s.bind(string(party.clone())));
        s.stmt(format!("INSERT IGNORE INTO user_right {{ id: type::record('user_right', [{u}, {k}, {p}]), \
            user: {u}, kind: {k}, party: {p} }} RETURN NONE"));
    }
}

fn count_check(s: &mut Script, id: &str) {
    let u = s.bind(string(id));
    let max = s.bind(int(MAX_RIGHTS as i64));
    let n = s.let_var(format!("count((SELECT id FROM user_right WHERE user = {u}))"));
    let m = s.bind(Value::String(TOO_MANY.to_string()));
    s.stmt(format!("IF {n} > {max} {{ THROW string::concat({m}, ' ', <string> {n}) }}"));
}

fn too_many(e: &StoreError) -> Option<usize> {
    let m = format!("{e:?}");
    let at = m.find(TOO_MANY)? + TOO_MANY.len() + 1;
    m[at..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
}

/// Create `user` with `rights`, refused when a user of that id exists or the rights exceed
/// [`MAX_RIGHTS`].
pub async fn create(store: &SurrealStore, user: &User, rights: &[RightRow]) -> Result<(), UserError> {
    let mut s = Script::transaction();
    let r = user_record(&mut s, &user.id);
    s.throw_if(format!("{r}.user_id != NONE"), EXISTS);
    let (i, p, d) = (s.bind(string(user.id.clone())), s.bind(string(user.primary_party.clone())),
        s.bind(Value::Bool(user.is_deactivated)));
    s.stmt(format!("CREATE {r} CONTENT {{ user_id: {i}, primary_party: {p}, is_deactivated: {d} }} RETURN NONE"));
    // A grant that raced a delete of an earlier user of this id may have left rows behind;
    // a new user starts with only the rights it is created with.
    s.stmt(format!("DELETE user_right WHERE user = {i} RETURN NONE"));
    insert_rights(&mut s, &user.id, rights);
    count_check(&mut s, &user.id);
    match store.run(s).await {
        Ok(_) => Ok(()),
        Err(e) => Err(match too_many(&e) {
            Some(n) => UserError::TooManyRights { user: user.id.clone(), would_hold: n },
            None => refusal(e, &user.id),
        }),
    }
}

/// Create `id` with `ParticipantAdmin` when it is absent, and leave an existing one exactly as
/// it is (D4: Canton's `participant_admin` at startup, and `--admin-user`). True when created.
pub async fn ensure_admin(store: &SurrealStore, id: &str) -> Result<bool, UserError> {
    let user = User { id: id.to_string(), primary_party: String::new(), is_deactivated: false };
    match create(store, &user, &[("participant_admin".into(), String::new())]).await {
        Ok(()) => Ok(true),
        Err(UserError::AlreadyExists(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

fn user_of(row: &Row) -> Result<User, StoreError> {
    Ok(User { id: row.str("user_id")?, primary_party: row.opt_str("primary_party")?.unwrap_or_default(),
        is_deactivated: row.get("is_deactivated").is_some_and(|v| matches!(v, Value::Bool(true))) })
}

fn right_rows(v: &Value) -> Result<Vec<RightRow>, StoreError> {
    rows(v)?.iter().map(|r| Ok((r.str("kind")?, r.opt_str("party")?.unwrap_or_default()))).collect()
}

/// The user and its rights, or `None` when it does not exist. One read, so the two agree.
pub async fn get_with_rights(store: &SurrealStore, id: &str) -> Result<Option<(User, Vec<RightRow>)>, StoreError> {
    let mut s = Script::new();
    let r = user_record(&mut s, id);
    let u = s.bind(string(id));
    let i = s.stmt(format!("RETURN {{ user: (SELECT user_id, primary_party, is_deactivated FROM ONLY {r}), \
        rights: (SELECT kind, party FROM user_right WHERE user = {u} ORDER BY kind, party) }}"));
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    let row = Row::of(&v)?;
    let user = match row.get("user") {
        None | Some(Value::None) | Some(Value::Null) => return Ok(None),
        Some(u) => user_of(&Row::of(u)?)?,
    };
    let rights = right_rows(row.get("rights").unwrap_or(&Value::None))?;
    Ok(Some((user, rights)))
}

/// The user alone, or `None`.
pub async fn get(store: &SurrealStore, id: &str) -> Result<Option<User>, StoreError> {
    Ok(get_with_rights(store, id).await?.map(|(u, _)| u))
}

/// Set the fields given, and answer the user as it now stands; `NotFound` when absent.
pub async fn update(store: &SurrealStore, id: &str, primary_party: Option<&str>, is_deactivated: Option<bool>)
    -> Result<User, UserError>
{
    let mut s = Script::transaction();
    let r = user_record(&mut s, id);
    s.throw_if(format!("{r}.user_id = NONE"), MISSING);
    if let Some(p) = primary_party {
        let p = s.bind(string(p));
        s.stmt(format!("UPDATE {r} SET primary_party = {p} RETURN NONE"));
    }
    if let Some(d) = is_deactivated {
        let d = s.bind(Value::Bool(d));
        s.stmt(format!("UPDATE {r} SET is_deactivated = {d} RETURN NONE"));
    }
    store.run(s).await.map_err(|e| refusal(e, id))?;
    get(store, id).await?.ok_or_else(|| UserError::NotFound(id.to_string()))
}

/// Delete the user and every right it holds; `NotFound` when absent.
pub async fn delete(store: &SurrealStore, id: &str) -> Result<(), UserError> {
    let mut s = Script::transaction();
    let r = user_record(&mut s, id);
    s.throw_if(format!("{r}.user_id = NONE"), MISSING);
    let u = s.bind(string(id));
    s.stmt(format!("DELETE user_right WHERE user = {u} RETURN NONE"));
    s.stmt(format!("DELETE {r} RETURN NONE"));
    store.run(s).await.map(|_| ()).map_err(|e| refusal(e, id))
}

/// Up to `limit` users after `after` (exclusive), in id order.
pub async fn list(store: &SurrealStore, after: Option<&str>, limit: usize) -> Result<Vec<User>, StoreError> {
    let mut s = Script::new();
    let l = s.bind(int(limit as i64));
    let i = match after {
        Some(a) => {
            let a = s.bind(string(a));
            s.stmt(format!("SELECT user_id, primary_party, is_deactivated FROM ledger_user \
                WHERE user_id > {a} ORDER BY user_id LIMIT {l}"))
        }
        None => s.stmt(format!("SELECT user_id, primary_party, is_deactivated FROM ledger_user \
            ORDER BY user_id LIMIT {l}")),
    };
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    rows(&v)?.iter().map(user_of).collect()
}

/// Grant `rights`, and answer the ones the user did not already hold, as Canton's
/// `GrantUserRights` does. `NotFound` when the user is absent; `TooManyRights` past [`MAX_RIGHTS`].
pub async fn grant(store: &SurrealStore, id: &str, rights: &[RightRow]) -> Result<Vec<RightRow>, UserError> {
    let mut s = Script::transaction();
    let r = user_record(&mut s, id);
    s.throw_if(format!("{r}.user_id = NONE"), MISSING);
    let u = s.bind(string(id));
    // Writing the user record makes two writes to one user's rights conflict, so one of them
    // fails rather than both commit: the rights bound holds, and no grant outlives a delete.
    s.stmt(format!("UPDATE {r} SET rights_version = (rights_version ?? 0) + 1 RETURN NONE"));
    let before = s.stmt(format!("SELECT kind, party FROM user_right WHERE user = {u}"));
    insert_rights(&mut s, id, rights);
    count_check(&mut s, id);
    let mut resp = match store.run(s).await {
        Ok(resp) => resp,
        Err(e) => return Err(match too_many(&e) {
            Some(n) => UserError::TooManyRights { user: id.to_string(), would_hold: n },
            None => refusal(e, id),
        }),
    };
    let before = right_rows(&script::take(&mut resp, before)?)?;
    let mut new: Vec<RightRow> = rights.iter().filter(|r| !before.contains(r)).cloned().collect();
    new.sort();
    new.dedup();
    Ok(new)
}

/// Revoke `rights`, and answer the ones the user held, as Canton's `RevokeUserRights` does.
pub async fn revoke(store: &SurrealStore, id: &str, rights: &[RightRow]) -> Result<Vec<RightRow>, UserError> {
    let mut s = Script::transaction();
    let r = user_record(&mut s, id);
    s.throw_if(format!("{r}.user_id = NONE"), MISSING);
    let u = s.bind(string(id));
    // Writing the user record makes two writes to one user's rights conflict, so one of them
    // fails rather than both commit: the rights bound holds, and no grant outlives a delete.
    s.stmt(format!("UPDATE {r} SET rights_version = (rights_version ?? 0) + 1 RETURN NONE"));
    let before = s.stmt(format!("SELECT kind, party FROM user_right WHERE user = {u}"));
    for (kind, party) in rights {
        let (k, p) = (s.bind(string(kind.clone())), s.bind(string(party.clone())));
        s.stmt(format!("DELETE type::record('user_right', [{u}, {k}, {p}]) RETURN NONE"));
    }
    let mut resp = store.run(s).await.map_err(|e| refusal(e, id))?;
    let before = right_rows(&script::take(&mut resp, before)?)?;
    let mut gone: Vec<RightRow> = rights.iter().filter(|r| before.contains(r)).cloned().collect();
    gone.sort();
    gone.dedup();
    Ok(gone)
}
