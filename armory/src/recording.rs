//! A manifest's recorded tests, run with no network: each exchange is the
//! request the engine must make and the answer to give it, and each test
//! says what the action must answer. A recorded body lists the fields
//! that matter; a request without one is not checked for a body. They run
//! wherever a manifest is written, imported or saved.

use std::sync::Mutex;

use serde_json::{Map, Value};

use crate::engine::{Call, Engine, Reply, Transport};
use crate::manifest::{Exchange, Manifest, Provider, Recording};

/// The key every test is run with; a recording never holds a real one.
const TEST_KEY: &str = "recorded-key";

/// Replays one test's exchanges in order, refusing any request that is not
/// the next one recorded.
struct Replay<'a> {
    exchanges: &'a [Exchange],
    next: Mutex<usize>,
}

impl Transport for Replay<'_> {
    async fn send(&self, call: Call<'_>) -> Result<Reply, String> {
        let at = {
            let mut next = self.next.lock().expect("the replay's place");
            *next += 1;
            *next - 1
        };
        let e = self.exchanges.get(at).ok_or_else(|| {
            format!(
                "request {} was not recorded: {} {}",
                at + 1,
                call.method.as_str(),
                call.url
            )
        })?;
        let sent = (call.method, call.url.as_str(), call.json.as_ref());
        let recorded = (e.method, e.url.as_str(), e.json.as_ref());
        let body_fits = match (sent.2, recorded.2) {
            (_, None) => true,
            (Some(s), Some(r)) => fits(s, r),
            (None, Some(_)) => false,
        };
        if sent.0 != recorded.0 || sent.1 != recorded.1 || !body_fits {
            return Err(format!(
                "request {} was {} {} {}, recorded as {} {} {}",
                at + 1,
                sent.0.as_str(),
                sent.1,
                shown(sent.2),
                recorded.0.as_str(),
                recorded.1,
                shown(recorded.2)
            ));
        }
        Ok(Reply {
            status: e.status,
            body: e.answer.clone(),
        })
    }
}

/// Whether `sent` has every field `recorded` lists, with the same values:
/// a recording names the fields that matter, not a long query's text.
fn fits(sent: &Value, recorded: &Value) -> bool {
    match (sent, recorded) {
        (Value::Object(s), Value::Object(r)) => r
            .iter()
            .all(|(k, rv)| s.get(k).is_some_and(|sv| fits(sv, rv))),
        _ => sent == recorded,
    }
}

fn shown(body: Option<&Value>) -> String {
    body.map_or_else(String::new, Value::to_string)
}

/// Runs every test of `m`; each failure says which and why.
pub async fn run(m: &Manifest, provider: &Provider) -> Vec<String> {
    let mut failures = Vec::new();
    for (n, t) in m.tests.iter().enumerate() {
        if let Err(why) = one(m, provider, t).await {
            failures.push(format!(
                "{} test {} ({}): {why}",
                m.connector.name,
                n + 1,
                t.action
            ));
        }
    }
    failures
}

async fn one(m: &Manifest, provider: &Provider, t: &Recording) -> Result<(), String> {
    let engine = Engine::new(Replay {
        exchanges: &t.exchanges,
        next: Mutex::new(0),
    });
    let settings: Map<String, Value> = t
        .settings
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    let got = engine
        .perform(m, provider, &t.action, &t.input, &settings, TEST_KEY)
        .await;
    let expected_error = t.expect.get("error").and_then(Value::as_str);
    match (got, expected_error) {
        (Ok(answer), None) if answer == t.expect => Ok(()),
        (Ok(answer), None) => Err(format!("answered {answer}, expected {}", t.expect)),
        (Err(e), Some(words)) if e.contains(words) => Ok(()),
        (Err(e), _) => Err(format!("failed: {e}")),
        (Ok(answer), Some(words)) => Err(format!(
            "answered {answer}, expected an error with {words:?}"
        )),
    }
}
