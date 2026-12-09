//! A guest's `fetch` yields its thread while the store answers.
//!
//! WASI 0.3 made the host async, and the point of that, for this project, is that a
//! participant interpreting a submission does not hold a runtime worker while the store
//! answers a `fetch`. This pins it on a current-thread runtime, where the interpreter
//! and a second task share one thread. The reader parks the guest's fetch until the
//! second task releases it, and the second task can run only if the fetch gave the
//! thread back. A fetch that blocked would never be released. That hangs the runtime's
//! thread, timers included, so the watchdog is a plain thread outside it.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::{ContractReader, InMemoryContracts, ReadError, ResolvedContract};
use altcanton_model::transaction::Action;
use altcanton_model::{fm, CodeRef, ContractId, PartyId, Seed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

/// Answers from `inner`, except that a read of `gated` first reports that it is
/// waiting and then waits to be released.
struct GatedReader {
    inner: InMemoryContracts,
    gated: &'static str,
    waiting: Mutex<Option<oneshot::Sender<()>>>,
    release: Mutex<Option<oneshot::Receiver<()>>>,
}

#[async_trait::async_trait]
impl ContractReader for GatedReader {
    async fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        if id.0 == self.gated {
            let waiting = self.waiting.lock().unwrap().take().expect("the gated contract is read once");
            let release = self.release.lock().unwrap().take().expect("the gated contract is read once");
            waiting.send(()).unwrap();
            release.await.unwrap();
        }
        self.inner.resolve(id).await
    }
}

#[test]
fn a_guests_fetch_gives_the_thread_back_while_the_store_answers() {
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(run_one_thread());
        let _ = done_tx.send(());
    });
    match done_rx.recv_timeout(Duration::from_secs(30)) {
        Ok(()) => {}
        // The interpreter's thread panicked: the channel closed without a send.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the interpreter's thread panicked; see its output above"),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("the fetch held the thread, so nothing could release it"),
    }
}

async fn run_one_thread() {
    let mut inner = InMemoryContracts::new();
    inner.insert(fixture_package("iou"), "i0", CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 5i64},
                 &["alice"], &[]);
    inner.insert(fixture_package("iou"), "i1", CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 999i64},
                 &["alice"], &[]);
    let (waiting_tx, waiting_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    // `i0` is the exercise's target, which the host resolves. `i1` is what the guest's
    // `FetchAndFlag` fetches through its `fetch` import, so the gate sits on the guest's read.
    let reader = GatedReader { inner, gated: "i1",
        waiting: Mutex::new(Some(waiting_tx)), release: Mutex::new(Some(release_rx)) };
    let interp = Interpreter::new(vec![("iou".into(), "tests/fixtures/iou.wasm".into())])
        .unwrap().with_reader(Arc::new(reader));

    let commands = [Command::Exercise {
        target: "i0".into(),
        code_ref: Some(CodeRef::new("iou", "Iou")),
        choice: "FetchAndFlag".into(),
        arg: fm!{"other" => altcanton_model::Value::ContractId("i1".into())},
        interface: None,
    }];
    let run = interp.run_commands(vec![PartyId("alice".into())], Seed::ZERO, &commands);
    // Runs on the same thread, and only once the guest's fetch has handed it back.
    let release = async {
        waiting_rx.await.expect("the guest's fetch reached the reader");
        release_tx.send(()).unwrap();
    };
    let (tx, ()) = tokio::join!(run, release);

    // The control: the fetch completed and read the gated contract's fields.
    let tx = tx.unwrap();
    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected an exercise root") };
    let Action::Fetch(f) = &ex.consequences[0] else { panic!("expected a fetch first") };
    assert_eq!(f.target.0, "i1");
    let Action::Create(c) = &ex.consequences[1] else { panic!("expected a create second") };
    assert_eq!(c.arguments.0["amount"], altcanton_model::Value::Int64(999));
}
