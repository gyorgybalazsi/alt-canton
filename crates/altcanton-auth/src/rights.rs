//! Users' rights and the one pure check every call runs (issue #317's design, D5, D6 and D8).
//!
//! **Derived from Canton**, read 2026-12-09 at `digital-asset/canton` `3694e3f`:
//! `community/base/src/main/scala/com/digitalasset/canton/auth/Claims.scala` (`canActAs`,
//! `canReadAs`, `canExecuteAs`, `canReadAsAnyParty`, `isAdmin`, `notExpired`) and
//! `UserBasedClaimResolver.scala` (an unknown or deactivated user is `UNAUTHENTICATED`).
//!
//! The containments are Canton's, read off those methods:
//!
//! | Need | Met by |
//! |---|---|
//! | act as `p` | `CanActAs(p)`, `CanActAsAnyParty` |
//! | read as `p` | `CanReadAs(p)`, `CanActAs(p)`, `CanReadAsAnyParty`, `CanActAsAnyParty` |
//! | execute as `p` | `CanExecuteAs(p)`, `CanActAs(p)`, `CanExecuteAsAnyParty`, `CanActAsAnyParty` |
//! | read as any party | `CanReadAsAnyParty`, `CanActAsAnyParty` |
//! | administer | `ParticipantAdmin` |
//!
//! **`ParticipantAdmin` contains no party right**, as in Canton: an administrator who wants to
//! submit grants itself `CanActAs`. And `CanExecuteAs(p)` does not contain `CanReadAs(p)`,
//! because Canton's `canReadAs` does not list `ClaimExecuteAsParty`.

use std::collections::BTreeSet;
use tonic::Status;

/// The user every participant creates at startup with `ParticipantAdmin` (Canton's
/// `UserManagementStore.DefaultParticipantAdminUserId`).
pub const PARTICIPANT_ADMIN: &str = "participant_admin";

/// The most rights one user holds (Canton's `UserManagementServiceConfig.maxRightsPerUser`).
pub const MAX_RIGHTS_PER_USER: usize = 1000;

/// The longest user id (Canton's `Ref.UserId`, 128 characters).
pub const MAX_USER_ID_LEN: usize = 128;

/// Whether `id` is a user id Canton accepts: 1 to 128 characters, each a letter, a digit or one
/// of `@^$.!`-#+'~_|:()`. A Keycloak UUID, an Auth0 `auth0|<id>` and a machine client's
/// `<client id>@clients` all fit as they are (D13).
pub fn check_user_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("a user id is empty".into());
    }
    if id.chars().count() > MAX_USER_ID_LEN {
        return Err(format!("user id {id:?} is longer than {MAX_USER_ID_LEN} characters"));
    }
    if let Some(c) = id.chars().find(|c| !(c.is_ascii_alphanumeric() || "@^$.!`-#+'~_|:()".contains(*c))) {
        return Err(format!("user id {id:?} holds {c:?}, which a user id may not"));
    }
    Ok(())
}

/// One right a user holds (D5): Canton's, less identity providers and traffic (Q3).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Right {
    ParticipantAdmin,
    CanActAs(String),
    CanReadAs(String),
    CanExecuteAs(String),
    CanReadAsAnyParty,
    CanExecuteAsAnyParty,
    CanActAsAnyParty,
}

impl Right {
    /// The right's kind, as the store keeps it.
    pub fn kind(&self) -> &'static str {
        match self {
            Right::ParticipantAdmin => "participant_admin",
            Right::CanActAs(_) => "can_act_as",
            Right::CanReadAs(_) => "can_read_as",
            Right::CanExecuteAs(_) => "can_execute_as",
            Right::CanReadAsAnyParty => "can_read_as_any_party",
            Right::CanExecuteAsAnyParty => "can_execute_as_any_party",
            Right::CanActAsAnyParty => "can_act_as_any_party",
        }
    }

    /// The party a right names, or the empty string for one that names none.
    pub fn party(&self) -> &str {
        match self {
            Right::CanActAs(p) | Right::CanReadAs(p) | Right::CanExecuteAs(p) => p,
            _ => "",
        }
    }

    /// A right read back from its kind and party. A per-party right needs a party, and a right
    /// that names none refuses one, so a stored row has exactly one reading.
    pub fn from_parts(kind: &str, party: &str) -> Result<Right, String> {
        let named = |r: fn(String) -> Right| {
            if party.is_empty() { Err(format!("a {kind} right names no party")) } else { Ok(r(party.to_string())) }
        };
        let bare = |r: Right| {
            if party.is_empty() { Ok(r) } else { Err(format!("a {kind} right names party {party}, and takes none")) }
        };
        match kind {
            "participant_admin" => bare(Right::ParticipantAdmin),
            "can_act_as" => named(Right::CanActAs),
            "can_read_as" => named(Right::CanReadAs),
            "can_execute_as" => named(Right::CanExecuteAs),
            "can_read_as_any_party" => bare(Right::CanReadAsAnyParty),
            "can_execute_as_any_party" => bare(Right::CanExecuteAsAnyParty),
            "can_act_as_any_party" => bare(Right::CanActAsAnyParty),
            other => Err(format!("unknown right kind {other:?}")),
        }
    }
}

/// Who is calling, once the token is verified and the user's rights are read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    /// `--auth none`, Canton's `Wildcard`: every call holds every right, and no user is named.
    Wildcard,
    /// A verified token's user, active, with the rights the participant's store holds for it.
    User {
        id: String,
        rights: BTreeSet<Right>,
        /// The token's `exp`, seconds since the epoch, when it has one.
        expires: Option<i64>,
    },
}

impl Caller {
    /// The user id a request runs under (D7, Canton's `MatchUserId`): the token's user, with an
    /// empty `requested` filled in from it and another user's id refused. **Under `--auth none`
    /// the client's `user_id` is ignored** and the empty string is used, so every existing client
    /// keeps one change space.
    pub fn user_for(&self, requested: &str) -> Result<String, Status> {
        match self {
            Caller::Wildcard => Ok(String::new()),
            Caller::User { id, .. } if requested.is_empty() || requested == id => Ok(id.clone()),
            Caller::User { id, .. } => Err(Status::permission_denied(format!(
                "user_id {requested:?} names another user than the token's {id:?}"))),
        }
    }

    /// The caller's user id, or the empty string under `--auth none`.
    pub fn user_id(&self) -> &str {
        match self {
            Caller::Wildcard => "",
            Caller::User { id, .. } => id,
        }
    }

    /// Whether the caller holds `need` (the table in this module's documentation).
    pub fn holds(&self, need: &Need) -> bool {
        let rights = match self {
            Caller::Wildcard => return true,
            Caller::User { rights, .. } => rights,
        };
        let has = |r: Right| rights.contains(&r);
        let any_act = has(Right::CanActAsAnyParty);
        match need {
            Need::Authenticated => true,
            Need::Admin => has(Right::ParticipantAdmin),
            Need::ActAs(p) => any_act || has(Right::CanActAs(p.clone())),
            Need::ReadAs(p) => any_act || has(Right::CanReadAsAnyParty)
                || has(Right::CanActAs(p.clone())) || has(Right::CanReadAs(p.clone())),
            Need::ExecuteAs(p) => any_act || has(Right::CanExecuteAsAnyParty)
                || has(Right::CanActAs(p.clone())) || has(Right::CanExecuteAs(p.clone())),
            Need::ReadAsAnyParty => any_act || has(Right::CanReadAsAnyParty),
        }
    }
}

/// What one call requires (D6). A call states a list; every entry must hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Need {
    /// Only an authenticated, active user (`GetLedgerEnd`).
    Authenticated,
    /// `ParticipantAdmin`.
    Admin,
    ActAs(String),
    ReadAs(String),
    ExecuteAs(String),
    ReadAsAnyParty,
}

impl std::fmt::Display for Need {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Need::Authenticated => write!(f, "an authenticated user"),
            Need::Admin => write!(f, "ParticipantAdmin"),
            Need::ActAs(p) => write!(f, "CanActAs({p})"),
            Need::ReadAs(p) => write!(f, "CanReadAs({p})"),
            Need::ExecuteAs(p) => write!(f, "CanExecuteAs({p})"),
            Need::ReadAsAnyParty => write!(f, "CanReadAsAnyParty"),
        }
    }
}

/// D8's pure function: `PERMISSION_DENIED` naming the first need the caller lacks, else `Ok`.
pub fn authorize(caller: &Caller, needs: &[Need]) -> Result<(), Status> {
    match needs.iter().find(|n| !caller.holds(n)) {
        None => Ok(()),
        Some(n) => Err(Status::permission_denied(format!(
            "user {:?} lacks {n}", caller.user_id()))),
    }
}

/// Canton's `notExpired`: a token is expired once `now - leeway` is not before its `exp`, so a
/// token whose `exp` is exactly `now` is expired without leeway. All in seconds since the epoch.
pub fn expired(exp: Option<i64>, now: i64, leeway: i64) -> bool {
    exp.is_some_and(|e| now.saturating_sub(leeway) >= e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(rights: &[Right]) -> Caller {
        Caller::User { id: "u".into(), rights: rights.iter().cloned().collect(), expires: None }
    }

    #[test]
    fn a_user_id_follows_cantons_syntax_and_length() {
        for ok in ["participant_admin", "auth0|abc", "abc@clients", "6f1c-4e2a", "a.b!c$d^e`f#g+h'i~j(k)l:m"] {
            assert_eq!(check_user_id(ok), Ok(()), "{ok}");
        }
        assert!(check_user_id("").is_err());
        assert!(check_user_id("a b").is_err());
        assert!(check_user_id("a/b").is_err());
        assert!(check_user_id("é").is_err());
        assert_eq!(check_user_id(&"a".repeat(128)), Ok(()));
        assert!(check_user_id(&"a".repeat(129)).is_err());
    }

    #[test]
    fn a_right_round_trips_through_its_kind_and_party_and_nothing_else_reads() {
        for r in [Right::ParticipantAdmin, Right::CanActAs("a::1".into()), Right::CanReadAs("a::1".into()),
            Right::CanExecuteAs("a::1".into()), Right::CanReadAsAnyParty, Right::CanExecuteAsAnyParty,
            Right::CanActAsAnyParty]
        {
            assert_eq!(Right::from_parts(r.kind(), r.party()), Ok(r.clone()));
        }
        assert!(Right::from_parts("can_act_as", "").is_err());
        assert!(Right::from_parts("participant_admin", "a").is_err());
        assert!(Right::from_parts("identity_provider_admin", "").is_err());
    }

    #[test]
    fn the_containments_are_cantons() {
        let p = || "alice::1".to_string();
        let act = user(&[Right::CanActAs(p())]);
        assert!(act.holds(&Need::ActAs(p())) && act.holds(&Need::ReadAs(p())) && act.holds(&Need::ExecuteAs(p())));
        assert!(!act.holds(&Need::ActAs("bob::1".into())));
        assert!(!act.holds(&Need::ReadAsAnyParty));
        let read = user(&[Right::CanReadAs(p())]);
        assert!(read.holds(&Need::ReadAs(p())));
        assert!(!read.holds(&Need::ActAs(p())) && !read.holds(&Need::ExecuteAs(p())));
        let exec = user(&[Right::CanExecuteAs(p())]);
        assert!(exec.holds(&Need::ExecuteAs(p())));
        assert!(!exec.holds(&Need::ActAs(p())) && !exec.holds(&Need::ReadAs(p())));
        let any_act = user(&[Right::CanActAsAnyParty]);
        for n in [Need::ActAs(p()), Need::ReadAs(p()), Need::ExecuteAs(p()), Need::ReadAsAnyParty] {
            assert!(any_act.holds(&n), "{n}");
        }
        assert!(!any_act.holds(&Need::Admin));
        let any_read = user(&[Right::CanReadAsAnyParty]);
        assert!(any_read.holds(&Need::ReadAs(p())) && any_read.holds(&Need::ReadAsAnyParty));
        assert!(!any_read.holds(&Need::ActAs(p())) && !any_read.holds(&Need::ExecuteAs(p())));
        let any_exec = user(&[Right::CanExecuteAsAnyParty]);
        assert!(any_exec.holds(&Need::ExecuteAs(p())));
        assert!(!any_exec.holds(&Need::ActAs(p())) && !any_exec.holds(&Need::ReadAs(p())));
    }

    #[test]
    fn participant_admin_alone_can_neither_submit_nor_read() {
        let admin = user(&[Right::ParticipantAdmin]);
        assert!(admin.holds(&Need::Admin));
        let denied = authorize(&admin, &[Need::ActAs("alice::1".into())]).unwrap_err();
        assert_eq!(denied.code(), tonic::Code::PermissionDenied);
        assert!(denied.message().contains("CanActAs(alice::1)"), "{}", denied.message());
        assert!(!admin.holds(&Need::ReadAs("alice::1".into())));
    }

    #[test]
    fn authorize_needs_every_entry_and_names_the_first_missing() {
        let c = user(&[Right::CanActAs("a::1".into())]);
        assert!(authorize(&c, &[]).is_ok());
        assert!(authorize(&c, &[Need::ActAs("a::1".into()), Need::ReadAs("a::1".into())]).is_ok());
        let e = authorize(&c, &[Need::ActAs("a::1".into()), Need::ReadAs("b::1".into())]).unwrap_err();
        assert!(e.message().contains("CanReadAs(b::1)"));
        assert!(authorize(&Caller::Wildcard, &[Need::Admin, Need::ActAs("x".into())]).is_ok());
        assert!(authorize(&user(&[]), &[Need::Authenticated]).is_ok());
    }

    #[test]
    fn a_user_id_is_filled_from_the_token_and_another_is_refused() {
        let c = user(&[]);
        assert_eq!(c.user_for("").unwrap(), "u");
        assert_eq!(c.user_for("u").unwrap(), "u");
        assert_eq!(c.user_for("v").unwrap_err().code(), tonic::Code::PermissionDenied);
        assert_eq!(Caller::Wildcard.user_for("v").unwrap(), "", "auth none ignores the client's user id");
    }

    #[test]
    fn expiry_is_cantons_not_before_boundary() {
        assert!(!expired(None, 100, 0));
        assert!(!expired(Some(101), 100, 0));
        assert!(expired(Some(100), 100, 0), "exp exactly now is expired without leeway");
        assert!(!expired(Some(100), 100, 1), "and valid with a second of leeway");
        assert!(expired(Some(99), 100, 1));
    }
}
