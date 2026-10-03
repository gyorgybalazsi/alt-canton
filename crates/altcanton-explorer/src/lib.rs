//! The ledger explorer's bridge.
//!
//! **A browser cannot speak to a participant directly.** The participant serves plain gRPC over
//! HTTP/2 and holds no read API at all, so this process stands between: it reads the participant's
//! own store through [`altcanton_view::store_graph`], and it forwards a choice exercise to the
//! participant's `Submission` service as one `SubmitCommands` call. The participant interprets,
//! orders and confirms the exercise exactly as it would any client's, so the bridge holds no
//! ledger logic and no key.
//!
//! **The bridge reads one participant's store, so it shows one projection.** A party another
//! participant hosts appears only where this participant witnessed it.
//!
//! The routes, all JSON except the UI:
//!
//! | Route | Answers |
//! |---|---|
//! | `GET /api/info` | [`Info`] |
//! | `GET /api/graph` | [`Graph`] |
//! | `GET /api/catalog` | [`Catalog`], every entry checked against the components |
//! | `POST /api/controllers` | the controllers of one choice on one contract |
//! | `POST /api/exercise` | [`SubmitResponse`] |
//! | `POST /api/create` | [`SubmitResponse`] |
//! | anything else | a file of the built UI |

pub mod catalog;
pub mod convert;

use altcanton_execution::interp::Interpreter;
use altcanton_explorer_api::{
    ApiError, Catalog, ControllersRequest, CreateRequest, ControllersResponse, ExerciseRequest, SubmitResponse,
    Graph, Info,
};
use altcanton_model::{CodeRef, ContractId, FieldMap};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::{command, Arguments, Command, CreateCommand, ExerciseCommand, Outcome,
    SubmitCommandsRequest};
use altcanton_proto::{codec, transaction as tx};
use altcanton_view::ParticipantStore;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use tonic::transport::Channel;

/// Everything a request handler reads.
pub struct AppState {
    pub store: ParticipantStore,
    pub participant: SubmissionClient<Channel>,
    pub info: Info,
    pub catalog: Catalog,
    /// The built UI: `index.html` and what `wasm-bindgen` wrote beside it.
    pub ui: Option<PathBuf>,
    /// `None` when the bridge was started with no `--component`, and `/api/controllers` then
    /// answers that it cannot say.
    pub interp: Option<InterpHandle>,
}

/// The app, with every route.
pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/info", get(info))
        .route("/api/graph", get(graph))
        .route("/api/catalog", get(catalog_route))
        .route("/api/controllers", post(controllers))
        .route("/api/exercise", post(exercise))
        .route("/api/create", post(create))
        .fallback(get(ui))
        .with_state(state)
}

/// A JSON error at `status`, in [`ApiError`]'s shape.
fn fail(status: StatusCode, error: impl std::fmt::Display) -> Response {
    (status, Json(ApiError { error: error.to_string() })).into_response()
}

async fn info(State(s): State<Arc<AppState>>) -> Json<Info> { Json(s.info.clone()) }

async fn catalog_route(State(s): State<Arc<AppState>>) -> Json<Catalog> { Json(s.catalog.clone()) }

async fn graph(State(s): State<Arc<AppState>>) -> Response {
    match altcanton_view::store_graph(&s.store).await {
        Ok(g) => Json::<Graph>(convert::graph(g)).into_response(),
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("reading the store: {e}")),
    }
}

async fn controllers(State(s): State<Arc<AppState>>, Json(req): Json<ControllersRequest>) -> Response {
    let Some(interp) = &s.interp else {
        return fail(StatusCode::NOT_IMPLEMENTED, "the bridge was started without --component");
    };
    let row = match s.store.inner.resolve_contract(&ContractId(req.contract_id.clone())).await {
        Ok(Some(row)) => row,
        Ok(None) => return fail(StatusCode::NOT_FOUND, format!("no contract {}", req.contract_id)),
        Err(e) => return fail(StatusCode::BAD_GATEWAY, format!("reading the store: {e}")),
    };
    let arg = convert::field_map(&req.args);
    match interp.controllers(row.code_ref, row.arguments, req.choice, arg).await {
        Ok(parties) => Json(ControllersResponse { parties }).into_response(),
        Err(e) => fail(StatusCode::UNPROCESSABLE_ENTITY, e),
    }
}

/// The seeds this process has handed out, so that two submissions in one nanosecond still differ.
static SEEDS: AtomicU64 = AtomicU64::new(0);

/// A fresh 32-byte seed. **Not secret and not random**: a seed makes contract ids unique, and the
/// clock and a counter together never repeat within one process.
fn seed() -> Vec<u8> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos()).unwrap_or_default();
    let mut h = Sha256::new();
    h.update(b"altcanton-explorer seed");
    h.update(nanos.to_le_bytes());
    h.update(SEEDS.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    h.finalize().to_vec()
}

/// The `SubmitCommands` request an exercise becomes. Public for the tests.
pub fn exercise_request(req: &ExerciseRequest) -> SubmitCommandsRequest {
    SubmitCommandsRequest {
        act_as: req.act_as.clone(),
        seed: seed(),
        commands: vec![Command {
            kind: Some(command::Kind::Exercise(ExerciseCommand {
                target: req.contract_id.clone(),
                choice: req.choice.clone(),
                argument: Some(Arguments { fields: codec::args_to_proto(&convert::field_map(&req.args)) }),
                code_ref: Some(tx::CodeRef { module: req.module.clone(), name: req.template.clone() }),
            })),
        }],
        // The participant routes an exercise to the domain its target sits on.
        domain: None,
    }
}

/// The `SubmitCommands` request a create becomes. Public for the tests.
pub fn create_request(req: &CreateRequest) -> SubmitCommandsRequest {
    SubmitCommandsRequest {
        act_as: req.act_as.clone(),
        seed: seed(),
        commands: vec![Command {
            kind: Some(command::Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: req.module.clone(), name: req.template.clone() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&convert::field_map(&req.args)) }),
            })),
        }],
        domain: req.domain.clone(),
    }
}

/// Send one request to the participant and answer with what it reports.
async fn submit(s: &AppState, request: SubmitCommandsRequest) -> Response {
    if request.act_as.is_empty() {
        return fail(StatusCode::BAD_REQUEST, "act_as names no party");
    }
    let mut client = s.participant.clone();
    match client.submit_commands(request).await {
        Ok(r) => {
            let r = r.into_inner();
            let outcome = Outcome::try_from(r.outcome).unwrap_or(Outcome::Unspecified);
            tracing::info!(outcome = outcome.as_str_name(), sequence = r.sequence, domain = %r.domain,
                "the participant answered");
            Json(SubmitResponse {
                outcome: outcome.as_str_name().to_string(),
                reason: r.reason,
                domain: r.domain,
                sequence: r.sequence,
                verdict_sequence: r.verdict_sequence,
            }).into_response()
        }
        // The participant's own refusal, such as a party it does not host, or an external one.
        Err(status) => {
            tracing::info!(code = ?status.code(), message = status.message(), "the participant refused");
            fail(StatusCode::BAD_GATEWAY, format!("{:?}: {}", status.code(), status.message()))
        }
    }
}

async fn exercise(State(s): State<Arc<AppState>>, Json(req): Json<ExerciseRequest>) -> Response {
    tracing::info!(contract = %req.contract_id, choice = %req.choice, act_as = %req.act_as.join(","),
        "forwarding an exercise");
    submit(&s, exercise_request(&req)).await
}

async fn create(State(s): State<Arc<AppState>>, Json(req): Json<CreateRequest>) -> Response {
    tracing::info!(template = %format!("{}:{}", req.module, req.template), act_as = %req.act_as.join(","),
        "forwarding a create");
    submit(&s, create_request(&req)).await
}

/// The file a request path names under the UI directory, and its content type. **Only a plain
/// relative path is served**: a component that is not a normal name, such as `..`, answers `None`.
pub fn ui_file(path: &str) -> Option<(PathBuf, &'static str)> {
    let rel = path.trim_start_matches('/');
    let rel = std::path::Path::new(if rel.is_empty() { "index.html" } else { rel });
    if !rel.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    let content_type = match rel.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    };
    Some((rel.to_path_buf(), content_type))
}

async fn ui(State(s): State<Arc<AppState>>, req: Request) -> Response {
    let Some(dir) = &s.ui else {
        return (StatusCode::NOT_FOUND,
            "no UI is configured: build it with `cargo xtask build-explorer`, or pass --ui").into_response();
    };
    let Some((rel, content_type)) = ui_file(req.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(dir.join(rel)).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "no-cache")], bytes)
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// One closure the interpreter thread runs.
type Job = Box<dyn FnOnce(&Interpreter) + Send>;

/// A thread that owns an [`Interpreter`]. **A thread, because an `Interpreter` is not `Send`**: it
/// holds its component registry behind an `Rc`, and an axum handler runs on any worker.
#[derive(Clone)]
pub struct InterpHandle {
    jobs: mpsc::Sender<Job>,
}

impl InterpHandle {
    /// Start the thread over `components`. The thread ends when every handle drops.
    pub fn spawn(components: Vec<(String, PathBuf)>) -> Result<InterpHandle, String> {
        let (jobs, rx) = mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = mpsc::channel();
        std::thread::Builder::new().name("explorer-interp".into()).spawn(move || {
            let interp = match Interpreter::new(components) {
                Ok(i) => { let _ = ready_tx.send(Ok(())); i }
                Err(e) => { let _ = ready_tx.send(Err(format!("loading the components: {e}"))); return; }
            };
            for job in rx {
                job(&interp);
            }
        }).map_err(|e| e.to_string())?;
        ready_rx.recv().map_err(|e| e.to_string())??;
        Ok(InterpHandle { jobs })
    }

    /// Run `f` on the interpreter thread and wait for its answer.
    pub async fn run<T: Send + 'static>(&self, f: impl FnOnce(&Interpreter) -> T + Send + 'static)
        -> Result<T, String>
    {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.jobs.send(Box::new(move |i: &Interpreter| { let _ = reply.send(f(i)); }))
            .map_err(|_| "the interpreter thread stopped".to_string())?;
        answer.await.map_err(|_| "the interpreter thread stopped".to_string())
    }

    pub async fn controllers(&self, code_ref: CodeRef, contract_arg: FieldMap, choice: String,
        choice_arg: FieldMap) -> Result<Vec<String>, String>
    {
        self.run(move |i| i.controllers(&code_ref, &contract_arg, &choice, &choice_arg)
            .map(|ps| ps.into_iter().map(|p| p.0).collect())
            .map_err(|e| format!("{e:?}"))).await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_explorer_api::{Arg, ArgValue};

    #[test]
    fn a_path_leaving_the_ui_directory_is_refused() {
        assert_eq!(ui_file("/").unwrap(), (PathBuf::from("index.html"), "text/html; charset=utf-8"));
        assert_eq!(ui_file("/altcanton-explorer-ui_bg.wasm").unwrap().1, "application/wasm");
        assert_eq!(ui_file("/snippets/a/inline0.js").unwrap().0, PathBuf::from("snippets/a/inline0.js"));
        assert_eq!(ui_file("/../Cargo.toml"), None);
        assert_eq!(ui_file("/snippets/../../x"), None);
        assert_eq!(ui_file("//etc/passwd").map(|f| f.0), Some(PathBuf::from("etc/passwd")));
    }

    #[test]
    fn an_exercise_names_its_template_and_routes_by_its_target() {
        let req = ExerciseRequest {
            act_as: vec!["alice::aa".into()],
            contract_id: "c1".into(),
            module: "disclosure".into(),
            template: "Private".into(),
            choice: "Reveal".into(),
            args: vec![Arg { name: "to".into(), value: ArgValue::Text("bob::bb".into()) }],
        };
        let a = exercise_request(&req);
        let b = exercise_request(&req);
        assert_eq!(a.act_as, ["alice::aa"]);
        assert_eq!(a.domain, None);
        assert_eq!(a.seed.len(), 32);
        assert_ne!(a.seed, b.seed, "two submissions share a seed");
        let Some(command::Kind::Exercise(e)) = &a.commands[0].kind else { panic!("not an exercise") };
        assert_eq!((e.target.as_str(), e.choice.as_str()), ("c1", "Reveal"));
        assert_eq!(e.code_ref.as_ref().map(|c| (c.module.as_str(), c.name.as_str())), Some(("disclosure", "Private")));
        let args = codec::proto_to_args(&e.argument.as_ref().unwrap().fields).unwrap();
        assert_eq!(args.0["to"], altcanton_model::Scalar::Str("bob::bb".into()));
    }

    #[test]
    fn a_create_carries_its_domain_and_arguments() {
        let a = create_request(&CreateRequest {
            act_as: vec!["alice::aa".into()],
            module: "disclosure".into(),
            template: "Shared".into(),
            args: vec![Arg { name: "amount".into(), value: ArgValue::Int(42) }],
            domain: Some("b".into()),
        });
        assert_eq!(a.domain.as_deref(), Some("b"));
        let Some(command::Kind::Create(c)) = &a.commands[0].kind else { panic!("not a create") };
        assert_eq!(c.code_ref.as_ref().unwrap().name, "Shared");
        let args = codec::proto_to_args(&c.arguments.as_ref().unwrap().fields).unwrap();
        assert_eq!(args.0["amount"], altcanton_model::Scalar::Int(42));
    }
}
