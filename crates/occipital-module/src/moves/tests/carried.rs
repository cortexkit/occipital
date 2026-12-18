//! Carried imports (agent-data §7.11): Occipital's rows for an agent that came
//! to a computer before Occipital ran there, taken late or on the agent's next
//! move.

use super::*;

/// A source computer that exported the agent's rows under `cut`, and the
/// descriptor a driver sends for that stream.
async fn exported_stream(fleet: &Arc<Fleet>, name: &str, cut: &str) -> (Computer, Value) {
    let source = computer(name, fleet);
    seed(&source.files(), "carried", "broca", "carried-call");
    fleet.moves(cut, &[session("carried")]);
    let prepared = source.op("agent_data.prepare", cut).await.unwrap();
    source.op("agent_data.export", cut).await.unwrap();
    let item = &prepared["items"][0];
    let stream = json!({
        "sessionRef": item["sessionRef"],
        "floor": 0,
        "end": item["endOffset"],
        "digest": item["digest"],
    });
    (source, stream)
}

fn carried(kind: &str, streams: Vec<Value>) -> Value {
    json!({"kind": kind, "agent_id": AGENT, "streams": streams})
}

fn with_carried(cut: &str, carried: &Value) -> Value {
    json!({"refs": refs(), "cutId": cut, "carried": carried})
}

/// A late import reads the waiting stream by its own name, keeps it
/// unapplied, and applies it on `activate`; a repeat of either gets its first
/// answer.
#[tokio::test]
async fn a_late_import_takes_the_waiting_rows() {
    let fleet = Arc::new(Fleet::default());
    let cut = cut_id(30);
    let (_source, stream) = exported_stream(&fleet, "carried-late-source", &cut).await;
    let late = computer("carried-late", &fleet);
    *fleet.waiting.lock().unwrap() = Ok(Some(cut.clone()));
    let carried = carried("late", vec![stream.clone()]);

    let imported = late
        .call("agent_data.import", with_carried(&cut, &carried))
        .await
        .unwrap();
    assert_eq!(imported["items"][0]["sessionRef"], stream["sessionRef"]);
    assert_eq!(imported["items"][0]["digest"], stream["digest"]);
    assert!(
        exported(&late.files(), "carried").is_empty(),
        "nothing before activate"
    );
    late.call("agent_data.activate", with_carried(&cut, &carried))
        .await
        .unwrap();
    assert_eq!(
        exported(&late.files(), "carried").len(),
        super::super::rows::TABLES.len()
    );
    assert_eq!(
        late.call("agent_data.import", with_carried(&cut, &carried))
            .await
            .unwrap(),
        imported
    );
    late.call("agent_data.activate", with_carried(&cut, &carried))
        .await
        .unwrap();
    assert_eq!(
        late.op("agent_data.status", &cut).await.unwrap()["step"],
        "activated"
    );
}

/// A late import goes on only while Entorhinal says the data waits
/// here under this cut: a cut moved on, or no answer, changes nothing.
#[tokio::test]
async fn a_late_import_needs_the_data_to_wait_here_under_its_cut() {
    let fleet = Arc::new(Fleet::default());
    let cut = cut_id(31);
    let (_source, stream) = exported_stream(&fleet, "carried-check-source", &cut).await;
    let late = computer("carried-check", &fleet);
    let request = with_carried(&cut, &carried("late", vec![stream]));
    for (waiting, code) in [
        (Ok(None), "not_waiting"),
        (Ok(Some(cut_id(99))), "not_waiting"),
        (Err("unavailable".to_owned()), "unavailable"),
    ] {
        *fleet.waiting.lock().unwrap() = waiting;
        let refused = late.call("agent_data.import", request.clone()).await;
        assert_eq!(refused.unwrap_err().0, code);
        assert_eq!(
            late.op("agent_data.status", &cut).await.unwrap()["step"],
            "none"
        );
    }
    *fleet.waiting.lock().unwrap() = Ok(Some(cut.clone()));
    late.call("agent_data.import", request.clone())
        .await
        .unwrap();
    // The data stopped waiting here before the activate: nothing goes live.
    *fleet.waiting.lock().unwrap() = Ok(None);
    let refused = late.call("agent_data.activate", request).await;
    assert_eq!(refused.unwrap_err().0, "not_waiting");
    assert!(exported(&late.files(), "carried").is_empty());
}

/// A carried import inside a move needs no waiting check, and an activate
/// must name the same carried value as its import.
#[tokio::test]
async fn a_carried_move_import_and_its_activate_name_one_carried_value() {
    let fleet = Arc::new(Fleet::default());
    let cut = cut_id(32);
    let (_source, stream) = exported_stream(&fleet, "carried-move-source", &cut).await;
    let next = computer("carried-move", &fleet);
    *fleet.waiting.lock().unwrap() = Err("unavailable".to_owned());
    let moved = carried("move", vec![stream.clone()]);
    next.call("agent_data.import", with_carried(&cut, &moved))
        .await
        .unwrap();
    let late = with_carried(&cut, &carried("late", vec![stream]));
    for changed in [late.clone(), json!({"refs": refs(), "cutId": cut})] {
        let refused = next.call("agent_data.activate", changed).await;
        assert_eq!(refused.unwrap_err().0, "carried_changed");
    }
    let reused = next.call("agent_data.import", late).await;
    assert_eq!(reused.unwrap_err().0, "id_reused");
    let plain = next.op("agent_data.import", &cut).await;
    assert_eq!(plain.unwrap_err().0, "id_reused");
    next.call("agent_data.activate", with_carried(&cut, &moved))
        .await
        .unwrap();
    assert_eq!(
        exported(&next.files(), "carried").len(),
        super::super::rows::TABLES.len()
    );
}

/// A stream that fails its check is refused, naming it and why, and nothing
/// is kept: a trimmed one, one whose bytes don't hash to its digest, one the
/// door can't read from its start, and another agent's.
#[tokio::test]
async fn a_carried_stream_that_fails_its_check_is_refused() {
    let fleet = Arc::new(Fleet::default());
    let cut = cut_id(33);
    let (_source, stream) = exported_stream(&fleet, "carried-bad-source", &cut).await;
    let next = computer("carried-bad", &fleet);
    let mut trimmed = stream.clone();
    trimmed["floor"] = json!(1);
    let refused = next
        .call(
            "agent_data.import",
            with_carried(&cut, &carried("move", vec![trimmed])),
        )
        .await;
    assert_eq!(refused.unwrap_err().0, "floor_unsupported");

    let request = with_carried(&cut, &carried("move", vec![stream.clone()]));
    let mut wrong = fleet.streams.lock().unwrap()[stream["sessionRef"].as_str().unwrap()].clone();
    let last = wrong.len() - 2;
    wrong[last] ^= 1;
    *fleet.tampered.lock().unwrap() = Some(wrong);
    let (code, detail) = next
        .call("agent_data.import", request.clone())
        .await
        .unwrap_err();
    assert_eq!(code, "carried_stream_invalid");
    assert_eq!(
        detail,
        json!({"sessionRef": stream["sessionRef"], "reason": "digest_mismatch"})
    );
    *fleet.tampered.lock().unwrap() = None;

    *fleet.refuse_unbound_read.lock().unwrap() = Some("below_floor".into());
    let (code, detail) = next
        .call("agent_data.import", request.clone())
        .await
        .unwrap_err();
    assert_eq!(code, "carried_stream_invalid");
    assert_eq!(detail["reason"], "below_floor");
    *fleet.refuse_unbound_read.lock().unwrap() = None;

    let mut other = carried("move", vec![stream]);
    other["agent_id"] = json!("agent_0000000000000999");
    let refused = next
        .call("agent_data.import", with_carried(&cut, &other))
        .await;
    assert_eq!(refused.unwrap_err().0, "invalid_request");
    assert_eq!(
        next.op("agent_data.status", &cut).await.unwrap()["step"],
        "none"
    );
    assert!(!next.cuts.stream_path(&cut).exists());
}

/// A stream holding another agent's rows under the descriptor's name is
/// refused as `wrong_agent`.
#[tokio::test]
async fn another_agent_s_stream_is_refused() {
    let fleet = Arc::new(Fleet::default());
    let cut = cut_id(34);
    let (_source, stream) = exported_stream(&fleet, "carried-agent-source", &cut).await;
    let next = computer("carried-agent", &fleet);
    let foreign = format!("{AGENT}-foreign");
    let bytes = fleet.streams.lock().unwrap()[stream["sessionRef"].as_str().unwrap()].clone();
    let text = String::from_utf8(bytes)
        .unwrap()
        .replacen(AGENT, &foreign, 1);
    let digest = payload::hex(&Sha256::digest(text.as_bytes()));
    let handle = "carried-foreign".to_owned();
    fleet
        .streams
        .lock()
        .unwrap()
        .insert(handle.clone(), text.clone().into_bytes());
    let descriptor = json!({"sessionRef": handle, "floor": 0, "end": text.len(), "digest": digest});
    let (code, detail) = next
        .call(
            "agent_data.import",
            with_carried(&cut, &carried("move", vec![descriptor])),
        )
        .await
        .unwrap_err();
    assert_eq!(code, "carried_stream_invalid");
    assert_eq!(detail["reason"], "wrong_agent");
}

/// No stream to carry (the agent had no rows) still imports and activates,
/// so the cut is recorded.
#[tokio::test]
async fn an_empty_carried_import_records_the_cut() {
    let fleet = Arc::new(Fleet::default());
    let next = computer("carried-empty", &fleet);
    let cut = cut_id(35);
    let request = with_carried(&cut, &carried("move", vec![]));
    let imported = next
        .call("agent_data.import", request.clone())
        .await
        .unwrap();
    assert_eq!(imported, json!({"items": []}));
    next.call("agent_data.activate", request).await.unwrap();
    assert_eq!(
        next.op("agent_data.status", &cut).await.unwrap()["step"],
        "activated"
    );
}

/// Rows that still wait here for their late import aren't exported: a
/// `prepare` is refused, and the participant says it imports carried streams.
#[tokio::test]
async fn waiting_rows_are_not_prepared() {
    let fleet = Arc::new(Fleet::default());
    let here = computer("carried-waiting", &fleet);
    let cut = cut_id(36);
    fleet.moves(&cut, &[session("carried")]);
    *fleet.waiting.lock().unwrap() = Ok(Some(cut_id(37)));
    let refused = here.op("agent_data.prepare", &cut).await;
    assert_eq!(refused.unwrap_err().0, "agent_data_waiting");
    // When `agent.waiting_for` can't answer, the prepare goes on.
    *fleet.waiting.lock().unwrap() = Err("unknown_method".to_owned());
    here.op("agent_data.prepare", &cut).await.unwrap();
    let described = here.call("agent_data.describe", json!({})).await.unwrap();
    assert_eq!(described["features"], json!(["carried_import"]));
}
