//! What a Simple-view page costs the runner. A busy chat holds a few Simple
//! rows in hundreds of messages, and each `session.read` costs a round trip
//! on top of its messages, so the scan asks for whole windows in one read
//! each, all read from one head.

use super::*;

/// A chat of `count` messages, the person's every `person_every`th and the
/// agent's text otherwise, served as a runner that takes up to 500 messages a
/// read.
struct BusyChat {
    count: u64,
    person_every: u64,
    calls: Mutex<Vec<(String, Value)>>,
}

impl BusyChat {
    fn calls(&self, method: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(called, _)| called == method)
            .map(|(_, params)| params.clone())
            .collect()
    }
}

#[async_trait]
impl BrocaRoute for BusyChat {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        self.calls
            .lock()
            .unwrap()
            .push((op.method().to_owned(), params.clone()));
        match op {
            ReadOp::Head => Ok(json!({"first_ordinal":1, "last_ordinal":self.count,
                "history_version":7, "incarnation":"inc-a", "updated_at":1_780_001_350_000_u64,
                "last_run_state":{"run_id":"run-1", "state":"finished"}})),
            ReadOp::Describe => Ok(describe_with(&["history_display", "read_display_facts"])),
            ReadOp::Read => {
                let from = params["from_ordinal"].as_u64().unwrap();
                let limit = params["limit"].as_u64().unwrap().min(500);
                let end = (from + limit).min(self.count + 1);
                let messages: Vec<Value> = (from..end)
                    .map(|ordinal| {
                        let message = if ordinal % self.person_every == 0 {
                            json!({"role":"user", "content":[{"type":"text", "text":"Where are we?"}]})
                        } else {
                            json!({"role":"assistant", "content":[{"type":"text", "text":"Working."}]})
                        };
                        json!({"mid":format!("m{ordinal}"), "ordinal":ordinal,
                            "written_at":1_780_000_000_000_u64 + ordinal, "message":message})
                    })
                    .collect();
                Ok(
                    json!({"messages":messages, "incarnation":"inc-a", "history_version":7,
                    "next_from_ordinal":(end <= self.count).then_some(end)}),
                )
            }
            _ => panic!("unexpected read: {op:?}"),
        }
    }

    async fn subscribe(
        &self,
        _opt_ins: super::LiveOptIns,
    ) -> Result<Box<dyn EventStream>, ReadError> {
        panic!("a page read subscribed")
    }
}

struct BusyRoutes(Arc<BusyChat>);

#[async_trait]
impl BrocaRoutes for BusyRoutes {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

/// A chat opened in the Simple view with nothing kept reads one window of
/// its newest messages in one runner read and one head after it, and says
/// where it stopped, so the app pages back for more while its screen isn't
/// full. It never scans back further for rows. The one turn that started
/// before the window and ends in it, here history with no run ids from the
/// person's message at 4,000 to the reply before 5,000, is read back to its
/// start, so the view knows it sent no `say` message and shows its answer.
#[tokio::test]
async fn a_cold_simple_page_reads_one_window_in_one_runner_read() {
    let chat = Arc::new(BusyChat {
        count: 5_000,
        person_every: 1_000,
        calls: Mutex::new(Vec::new()),
    });
    let sources = Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(Lookup))),
        Arc::new(BusyRoutes(chat.clone())),
    ));
    let app = Arc::new(crate::app_reader::AppReader::new(sources));
    let request = json!({"session":"alfonso:s1", "harness":"broca", "limit":20, "view":"simple"});
    let newest = app
        .read(crate::app_reader::TRANSCRIPT_PAGE, request.clone())
        .await
        .unwrap();
    let ids = |page: &Value| -> Vec<Value> {
        page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["messageId"].clone())
            .collect()
    };
    assert_eq!(ids(&newest), [json!("m4999"), json!("m5000")]);
    assert_eq!(newest["nextBeforeOrdinal"], 4_601);
    let reads = chat.calls("session.read");
    assert_eq!(reads[0]["from_ordinal"], 4_601, "{reads:?}");
    let back: Vec<u64> = reads[1..]
        .iter()
        .map(|read| read["from_ordinal"].as_u64().unwrap())
        .collect();
    assert_eq!(back, [4_501, 4_001, 3_501], "{reads:?}");
    let heads = chat.calls("session.head").len();
    chat.calls.lock().unwrap().clear();

    // The app pages back: three windows, read from one head, and the turn
    // that ends before 4,000 read back to its start at 3,000 in three reads
    // (from 3,701, 3,201 and 2,701).
    let mut older = request;
    older["beforeOrdinal"] = json!(4_601);
    let older = app
        .read(crate::app_reader::TRANSCRIPT_PAGE, older)
        .await
        .unwrap();
    assert_eq!(ids(&older), [json!("m3999"), json!("m4000")]);
    assert_eq!(older["nextBeforeOrdinal"], 3_401);
    assert_eq!(chat.calls("session.read").len(), 6);
    assert_eq!(
        chat.calls("session.head").len(),
        heads + 2,
        "one head after each window besides the page's own"
    );
}

/// A turn longer than the read-back bound stays undecided, and the runner is
/// asked for it once: the next read of the same page is one runner read.
#[tokio::test]
async fn a_turn_too_long_to_read_back_costs_its_page_one_read_after_the_first() {
    let chat = Arc::new(BusyChat {
        count: 6_050,
        person_every: 3_000,
        calls: Mutex::new(Vec::new()),
    });
    let sources = Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(Lookup))),
        Arc::new(BusyRoutes(chat.clone())),
    ));
    let app = Arc::new(crate::app_reader::AppReader::new(sources));
    // The page holds 5,951 to 6,050, and the turn from 3,000 ends in it.
    let request = json!({"session":"alfonso:s1", "harness":"broca", "limit":100,
        "acceptTurnSaid":true});
    let mut pages = Vec::new();
    for reads in [6, 1] {
        chat.calls.lock().unwrap().clear();
        let page = app
            .read(crate::app_reader::TRANSCRIPT_PAGE, request.clone())
            .await
            .unwrap();
        assert!(page["turnSaid"].get("m5999").is_none(), "{page}");
        let calls = chat.calls("session.read");
        assert_eq!(calls.len(), reads, "{calls:?}");
        pages.push(page);
    }
    assert_eq!(pages[0], pages[1]);
}
