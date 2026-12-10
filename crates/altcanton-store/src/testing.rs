//! A throwaway SurrealDB server for tests, the way canton-event-graph-syncer's
//! integration tests run one: `surreal start ... memory` on a free port, as its own
//! process, killed when the handle drops. No data outlives it.
//!
//! **A missing `surreal` program fails the test; it is never skipped.** The syncer
//! skips, but here a skipped store test would read as a green one, and the suite's
//! counts would hide it. Set `SURREAL_BIN` to use a binary that is not on `PATH`.
//!
//! One server holds any number of databases, and [`TestServer::database`] defines one
//! with its own database user, which is what a participant signs in as. Two participants
//! in one test take two databases on one server; a test that needs a store to survive a
//! reconnect simply connects again with the same [`StoreConfig`].

use crate::{StoreConfig, SurrealStore};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use surrealdb::engine::any;
use surrealdb::opt::auth::Root;

const NS: &str = "altcanton";
const PASSWORD: &str = "test-password";

fn surreal_bin() -> String {
    std::env::var("SURREAL_BIN").unwrap_or_else(|_| "surreal".to_string())
}

/// A `surreal start ... memory` server, killed on drop.
pub struct TestServer {
    port: u16,
    child: Child,
    /// This server's own root password. Two tests can probe the same free port, and the
    /// second server then fails to bind; until it exits, its port answers with the first
    /// test's server, and a shared password let the second test sign in there and share its
    /// database (a CI run of `a_create_records_the_domain_that_ordered_it` read another
    /// test's `c0`). A password no other server holds refuses that sign-in.
    pass: String,
}

impl TestServer {
    pub async fn start() -> TestServer {
        TestServer::start_with_env(&[]).await
    }

    /// A server started with these extra environment variables, such as
    /// `SURREAL_WEBSOCKET_PING_FREQUENCY`, for a test that needs a server setting the
    /// command line does not carry.
    pub async fn start_with_env(env: &[(&str, &str)]) -> TestServer {
        let bin = surreal_bin();
        // Several tests start a server at once, and a port can be taken between the probe
        // and the bind. A server that does not come up is replaced on another port.
        for _ in 0..5 {
            let port = free_port();
            let pass = unique_pass(port);
            let child = Command::new(&bin)
                .args(["start", "--log", "warn", "--user", "root", "--pass", &pass,
                    "--bind", &format!("127.0.0.1:{port}"), "memory"])
                .envs(env.iter().copied())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap_or_else(|e| panic!(
                    "cannot start `{bin}` ({e}). The store tests need the SurrealDB 4 server \
                     program: install it, or set SURREAL_BIN to its path"));
            let mut server = TestServer { port, child, pass };
            if server.wait_ready().await {
                return server;
            }
            let _ = server.child.kill();
        }
        panic!("no `surreal` server came up after five attempts");
    }

    async fn wait_ready(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return false; // it exited, most likely on a port another test took
            }
            if TcpStream::connect(("127.0.0.1", self.port)).is_ok()
                && let Ok(db) = any::connect(self.url()).await
                && db.signin(Root { username: "root".into(), password: self.pass.clone() }).await.is_ok()
            {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    pub fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    /// The port the server listens on, for a test that speaks to it below the client.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Defines database `name` and a database user for it, as an administrator does once,
    /// and returns the configuration a node signs in with.
    pub async fn database(&self, name: &str) -> StoreConfig {
        let db = any::connect(self.url()).await.expect("root connect");
        db.signin(Root { username: "root".into(), password: self.pass.clone() })
            .await
            .expect("root signin");
        let user = format!("{name}_user");
        let mut r = db
            .query(format!(
                "DEFINE NAMESPACE IF NOT EXISTS {NS}; USE NS {NS};
                 DEFINE DATABASE IF NOT EXISTS `{name}`; USE DB `{name}`;
                 DEFINE USER IF NOT EXISTS `{user}` ON DATABASE PASSWORD '{PASSWORD}' ROLES EDITOR;"
            ))
            .await
            .expect("setup query");
        let errors = r.take_errors();
        assert!(errors.is_empty(), "test database setup failed: {errors:?}");
        StoreConfig {
            url: self.url(),
            namespace: NS.to_string(),
            database: name.to_string(),
            username: user,
            password: PASSWORD.to_string(),
        }
    }

    /// A fresh database `name`, connected and bootstrapped.
    pub async fn store(&self, name: &str) -> SurrealStore {
        let store = SurrealStore::connect(&self.database(name).await).await.expect("connect");
        store.bootstrap().await.expect("bootstrap");
        store
    }
}

impl TestServer {
    /// Kills the server, as a database that went away. A store connected to it then
    /// fails each call once its bound runs out.
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Freezes the server until the guard drops. **A paused store hangs rather than
    /// refuses**: the process stops, its kernel keeps the connection open, and a query
    /// waits. A store that refused would fail the worker, which is another path.
    pub fn pause(&self) -> Paused {
        signal("STOP", self.child.id());
        Paused(self.child.id())
    }
}

/// A frozen server, resumed on drop, so a failing test still leaves a server its own
/// drop can kill.
pub struct Paused(u32);

impl Drop for Paused {
    fn drop(&mut self) {
        signal("CONT", self.0);
    }
}

fn signal(sig: &str, pid: u32) {
    let status = Command::new("kill")
        .args([format!("-{sig}"), pid.to_string()])
        .status()
        .expect("kill");
    assert!(status.success(), "kill -{sig} {pid} failed");
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs raw SurrealQL against `store` and returns its last statement's value. Panics,
/// naming the query, on any statement's error.
pub async fn query(store: &SurrealStore, sql: &str) -> surrealdb::types::Value {
    let mut r = store.db.query(sql).await.expect("query sent");
    let errors = r.take_errors();
    assert!(errors.is_empty(), "{sql}: {errors:?}");
    let last = r.num_statements() - 1;
    r.take::<surrealdb::types::Value>(last).expect("a value")
}

/// How many rows `sql`'s last statement returns.
pub async fn count(store: &SurrealStore, sql: &str) -> usize {
    match query(store, sql).await {
        surrealdb::types::Value::Array(a) => a.len(),
        other => panic!("{sql}: expected rows, got {other:?}"),
    }
}

/// `sql`'s last statement as strings, for a `SELECT VALUE` of one string field.
pub async fn strings(store: &SurrealStore, sql: &str) -> Vec<String> {
    match query(store, sql).await {
        surrealdb::types::Value::Array(a) => a.iter().map(|v| match v {
            surrealdb::types::Value::String(s) => s.clone(),
            other => panic!("{sql}: expected strings, got {other:?}"),
        }).collect(),
        other => panic!("{sql}: expected rows, got {other:?}"),
    }
}

/// A root password no other server started by any test process holds.
fn unique_pass(port: u16) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("root-{}-{}-{port}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}
