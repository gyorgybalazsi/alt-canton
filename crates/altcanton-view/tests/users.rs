//! Issue #317's design, D4: the participant's users and rights in its own store.

use altcanton_store::testing::TestServer;
use altcanton_view::users::{self, User, UserError, MAX_RIGHTS};

fn user(id: &str) -> User { User { id: id.into(), primary_party: String::new(), is_deactivated: false } }
fn act(p: &str) -> (String, String) { ("can_act_as".into(), p.into()) }
fn admin() -> (String, String) { ("participant_admin".into(), String::new()) }

#[tokio::test]
async fn a_user_is_created_read_updated_listed_and_deleted() {
    let server = TestServer::start().await;
    let store = server.store("p1").await;
    let alice = User { id: "alice".into(), primary_party: "alice::1".into(), is_deactivated: false };
    users::create(&store, &alice, &[act("alice::1")]).await.unwrap();
    assert_eq!(users::create(&store, &alice, &[]).await, Err(UserError::AlreadyExists("alice".into())));
    assert_eq!(users::get_with_rights(&store, "alice").await.unwrap(), Some((alice.clone(), vec![act("alice::1")])));
    assert_eq!(users::get(&store, "nobody").await.unwrap(), None);

    let updated = users::update(&store, "alice", None, Some(true)).await.unwrap();
    assert_eq!(updated, User { is_deactivated: true, ..alice.clone() });
    let updated = users::update(&store, "alice", Some(""), None).await.unwrap();
    assert_eq!(updated.primary_party, "");
    assert_eq!(users::update(&store, "nobody", None, Some(true)).await, Err(UserError::NotFound("nobody".into())));

    for id in ["bob", "carol", "auth0|x", "6f1c-uuid"] {
        users::create(&store, &user(id), &[]).await.unwrap();
    }
    let page = users::list(&store, None, 3).await.unwrap();
    let ids: Vec<_> = page.iter().map(|u| u.id.as_str()).collect();
    assert_eq!(ids, ["6f1c-uuid", "alice", "auth0|x"]);
    let rest = users::list(&store, Some("auth0|x"), 3).await.unwrap();
    assert_eq!(rest.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), ["bob", "carol"]);

    users::delete(&store, "alice").await.unwrap();
    assert_eq!(users::get(&store, "alice").await.unwrap(), None);
    assert_eq!(users::delete(&store, "alice").await, Err(UserError::NotFound("alice".into())));
    // Its rights went with it: a new alice starts with none.
    users::create(&store, &user("alice"), &[]).await.unwrap();
    assert_eq!(users::get_with_rights(&store, "alice").await.unwrap().unwrap().1, vec![]);
}

#[tokio::test]
async fn grant_and_revoke_answer_only_what_changed() {
    let server = TestServer::start().await;
    let store = server.store("p1").await;
    users::create(&store, &user("u"), &[act("a::1")]).await.unwrap();
    let new = users::grant(&store, "u", &[act("a::1"), act("b::1"), act("b::1"), admin()]).await.unwrap();
    assert_eq!(new, vec![act("b::1"), admin()]);
    let gone = users::revoke(&store, "u", &[act("a::1"), act("zz::1")]).await.unwrap();
    assert_eq!(gone, vec![act("a::1")]);
    let (_, rights) = users::get_with_rights(&store, "u").await.unwrap().unwrap();
    assert_eq!(rights, vec![act("b::1"), admin()]);
    assert_eq!(users::grant(&store, "nobody", &[admin()]).await, Err(UserError::NotFound("nobody".into())));
    assert_eq!(users::revoke(&store, "nobody", &[admin()]).await, Err(UserError::NotFound("nobody".into())));
}

#[tokio::test]
async fn a_user_holds_at_most_a_thousand_rights_and_a_refused_grant_lands_nothing() {
    let server = TestServer::start().await;
    let store = server.store("p1").await;
    users::create(&store, &user("u"), &[]).await.unwrap();
    let many: Vec<_> = (0..MAX_RIGHTS - 1).map(|i| act(&format!("p{i}::1"))).collect();
    users::grant(&store, "u", &many).await.unwrap();
    // Exactly the maximum is allowed.
    assert_eq!(users::grant(&store, "u", &[admin()]).await.unwrap().len(), 1);
    // One more is refused, and the whole grant rolls back.
    let refused = users::grant(&store, "u", &[act("x::1"), act("y::1")]).await;
    assert_eq!(refused, Err(UserError::TooManyRights { user: "u".into(), would_hold: MAX_RIGHTS + 2 }));
    let (_, rights) = users::get_with_rights(&store, "u").await.unwrap().unwrap();
    assert_eq!(rights.len(), MAX_RIGHTS);
    assert!(!rights.contains(&act("x::1")));
    // Re-granting a right already held does not count twice.
    assert_eq!(users::grant(&store, "u", &[admin()]).await.unwrap(), vec![]);
    // And a create past the bound is refused whole.
    let too_many: Vec<_> = (0..=MAX_RIGHTS).map(|i| act(&format!("q{i}::1"))).collect();
    assert!(matches!(users::create(&store, &user("v"), &too_many).await, Err(UserError::TooManyRights { .. })));
    assert_eq!(users::get(&store, "v").await.unwrap(), None);
}

#[tokio::test]
async fn ensure_admin_creates_once_and_leaves_an_existing_user_as_it_is() {
    let server = TestServer::start().await;
    let store = server.store("p1").await;
    assert!(users::ensure_admin(&store, "participant_admin").await.unwrap());
    assert_eq!(users::get_with_rights(&store, "participant_admin").await.unwrap().unwrap().1, vec![admin()]);
    // An operator revoked the admin right and deactivated it: a restart must not undo that.
    users::revoke(&store, "participant_admin", &[admin()]).await.unwrap();
    users::update(&store, "participant_admin", None, Some(true)).await.unwrap();
    assert!(!users::ensure_admin(&store, "participant_admin").await.unwrap());
    let (u, rights) = users::get_with_rights(&store, "participant_admin").await.unwrap().unwrap();
    assert!(u.is_deactivated);
    assert_eq!(rights, vec![]);
}

#[tokio::test]
async fn a_user_id_is_a_bound_value_not_query_text() {
    let server = TestServer::start().await;
    let store = server.store("p1").await;
    let odd = "a'); DELETE ledger_user; --";
    users::create(&store, &user("keep"), &[]).await.unwrap();
    users::create(&store, &user(odd), &[act("x::1")]).await.unwrap();
    assert!(users::get(&store, "keep").await.unwrap().is_some());
    assert_eq!(users::get_with_rights(&store, odd).await.unwrap().unwrap().1, vec![act("x::1")]);
}
