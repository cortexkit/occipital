//! Messages between Fonsos, rooms, notices to the person, and how-to skills.

use serde_json::Value;

use crate::{
    Call,
    fields::field,
    held::{Held, caption, fact, row, state, words},
    outcome::Tone,
    request::filename,
    view::{Icon, Part, Party, Row, StateKind, View},
    words::{count, is_id, word},
};

pub(crate) fn peer_send(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let text = held.word("message")?;
    let queued = held
        .known_reply()
        .and_then(|s| s.strip_prefix("queued pmid="))
        .filter(|s| is_id(s, "pm_"));
    let by_id = held.word("agent_id");
    let recorded = held.record("toAgent");
    // A call can name its recipient by id. The parties row, the title and the
    // note all say the name the app shows for it.
    let mut to = held
        .word("agent")
        .or(by_id)
        .or(recorded)
        .map(|to| held.party(to));
    if let Some(to) = to.as_mut().filter(|to| to.agent.is_none()) {
        // Prefrontal's record has the id of a recipient that the call names by
        // name.
        to.agent = by_id
            .map(str::to_owned)
            .or_else(|| recorded.and_then(|id| held.party(id).agent));
    }
    let from = sender(call);
    let title = to
        .as_ref()
        .map_or_else(|| "Send a message".into(), |to| format!("To {}", to.name));
    let mut view = held.begin(
        Icon::Message,
        held.title(&title),
        None,
        queued.map(|_| "Sent".into()),
    );
    let urgency = held.word("urgency");
    let note = match (urgency, &to, queued) {
        (Some("low"), Some(to), Some(_)) => {
            Some(format!("Low urgency: waits until {} is free", to.name))
        }
        (Some(level), _, _) => Some(format!("Urgency: {level}")),
        _ => None,
    };
    if let (Some(from), Some(to)) = (from, &to) {
        view.parts.push(Part::Parties {
            from,
            to: vec![to.clone()],
            note,
        });
    } else {
        let facts = [
            to.map(|to| fact(None, Some("To"), to.name)),
            note.map(|note| fact(None, None, note)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        if !facts.is_empty() {
            view.parts.push(Part::Facts(facts));
        }
    }
    held.extra(
        &mut view.parts,
        &["agent", "agent_id", "urgency", "message"],
        &[
            ("external", "External recipient"),
            ("reply_to_pmid", "In reply to"),
        ],
    );
    view.parts.push(Part::words(text));
    if queued.is_none() {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

/// The Fonso whose call it is, when the app knows its name.
fn sender(call: &Call<'_>) -> Option<Party> {
    let name = call.author.filter(|name| !name.trim().is_empty())?;
    Some(Party {
        name: name.into(),
        agent: call.author_id.map(str::to_owned),
    })
}

pub(crate) fn peer_inbox(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let action = held.word("action")?;
    let title = match action {
        "list" => "Read the message inbox",
        "read" => {
            held.word("pmid")?;
            "Read a message"
        }
        _ => return None,
    };
    let mut view = held.begin(Icon::Message, held.title(title), None, None);
    held.extra(
        &mut view.parts,
        &["action"],
        &[("limit", "Limit"), ("state", "State")],
    );
    match (action, held.known_reply()) {
        ("list", Some(text)) => {
            if let Some((header, rows, footer)) = inbox_rows(&held, text) {
                view.parts.push(caption(header, Vec::new(), None));
                if rows.is_empty() {
                    view.parts.push(state(StateKind::Info, "Inbox empty."));
                } else {
                    view.parts.push(Part::Rows(rows));
                }
                view.parts.push(Part::words(held.shared(footer)));
            } else {
                held.unparsed(&mut view.parts);
            }
        }
        ("read", Some(text)) => {
            if let Some(message) = inbox_message(text, held.word("pmid")?) {
                let facts = vec![
                    fact(None, Some("Urgency"), message.urgency),
                    fact(None, Some("Sent"), message.age),
                ];
                let from = held.party(message.from);
                if let Some(to) = sender(call) {
                    view.parts.push(Part::Parties {
                        from,
                        to: vec![to],
                        note: None,
                    });
                } else {
                    view.parts
                        .push(Part::Facts(vec![fact(None, Some("From"), from.name)]));
                }
                view.parts.push(Part::Facts(facts));
                let body = held.shared(message.body);
                words(&mut view.parts, "Message", Vec::new(), body);
            } else {
                held.unparsed(&mut view.parts);
            }
        }
        _ => held.unparsed(&mut view.parts),
    }
    Some(view)
}

fn inbox_rows<'a>(held: &Held<'_>, text: &'a str) -> Option<(&'a str, Vec<Row>, &'a str)> {
    // An inbox list puts its exact column headings before the tab-separated rows.
    let (header, rest) = text.split_once('\n')?;
    if !matches!(header.split(" · ").next()?, "Inbox unread" | "Inbox read") {
        return None;
    }
    let (body, footer) = rest.rsplit_once('\n')?;
    footer.strip_prefix("Authoritative for peer messages accepted after ")?;
    if body == "Inbox empty." {
        return Some((header, Vec::new(), footer));
    }
    let body = body.strip_prefix("PMID\tFROM\tURGENCY\tAGE\tSTATE\tMSG\n")?;
    let rows = body
        .lines()
        .map(|line| {
            let mut cols = line.splitn(6, '\t');
            let (pmid, from, urgency, age, status, message) = (
                cols.next()?,
                cols.next()?,
                cols.next()?,
                cols.next()?,
                cols.next()?,
                cols.next()?,
            );
            if !is_id(pmid, "pm_") || from.is_empty() || !matches!(status, "read" | "unread") {
                return None;
            }
            let from = held.party(from);
            let detail = format!(
                "{message}\n{} urgency · {}",
                urgency_word(urgency)?,
                age_words(age).unwrap_or_else(|| age.into())
            );
            let status = if status == "read" { "Read" } else { "Unread" };
            Some(Row {
                agent: from.agent,
                ..row(
                    from.name,
                    Some(detail.into()),
                    Some((Tone::Muted, status.into())),
                )
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((header, rows, footer))
}

struct InboxMessage<'a> {
    from: &'a str,
    urgency: &'static str,
    age: String,
    body: &'a str,
}

fn inbox_message<'a>(text: &'a str, requested: &str) -> Option<InboxMessage<'a>> {
    let (header, message) = text.split_once("\n\n")?;
    let (pmid, rest) = header.strip_prefix("pmid=")?.split_once(" from=")?;
    let (sender, rest) = rest.split_once(" urgency=")?;
    let (urgency, rest) = rest.split_once(" sent=")?;
    let (age, status) = rest.rsplit_once(" state=")?;
    let from = sender.split_once(" · ").map_or(sender, |(name, _)| name);
    (pmid == requested
        && is_id(pmid, "pm_")
        && !from.is_empty()
        && !age.is_empty()
        && status == "already-read"
        && !message.is_empty())
    .then_some(InboxMessage {
        from,
        urgency: urgency_word(urgency)?,
        age: age_words(age).unwrap_or_else(|| age.into()),
        body: message,
    })
}

fn urgency_word(level: &str) -> Option<&'static str> {
    Some(match level {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "urgent" => "Urgent",
        _ => return None,
    })
}

fn age_words(age: &str) -> Option<String> {
    let age = age.strip_suffix(" ago")?;
    let value: u64 = age.get(..age.len().checked_sub(1)?)?.parse().ok()?;
    let (one, many) = match age.as_bytes().last()? {
        b's' => ("second", "seconds"),
        b'm' => ("minute", "minutes"),
        b'h' => ("hour", "hours"),
        b'd' => ("day", "days"),
        b'w' => ("week", "weeks"),
        _ => return None,
    };
    Some(format!("{} ago", count(value, one, many)))
}

pub(crate) fn peer_list(call: &Call<'_>) -> Option<View> {
    input_and_answer(
        call,
        Icon::Message,
        "Find agents",
        &[("query", "Search"), ("scope", "Scope"), ("limit", "Limit")],
    )
}

pub(crate) fn inbox(call: &Call<'_>) -> Option<View> {
    input_and_answer(
        call,
        Icon::Message,
        "Read the inbox",
        &[("action", "Action"), ("state", "State"), ("limit", "Limit")],
    )
}

pub(crate) fn room(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let action = held.word("action")?;
    if action == "post" {
        return post(&held, call.author_id);
    }
    let title = match action {
        "create" => "Create a room",
        "invite" => "Invite someone to a room",
        "join" => "Join a room",
        "leave" => "Leave a room",
        "mute" => "Mute a room",
        "list" => "List rooms",
        _ => return None,
    };
    Some(read_room(&held, title, &["action"]))
}

pub(crate) fn room_wait(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let room = held.word("room_id")?;
    let transcript = held
        .known_reply()
        .and_then(|text| room_transcript(&held, text, room));
    let Some((title, posts)) = transcript else {
        let mut view = held.begin(Icon::Room, held.title("Wait for room posts"), None, None);
        view.table(vec![field("Room", room)]);
        held.unparsed(&mut view.parts);
        return Some(view);
    };
    let mut view = held.begin(Icon::Room, title, None, None);
    if posts.is_empty() {
        view.parts
            .push(state(StateKind::Info, "No posts returned."));
    } else {
        view.parts.push(caption("Room posts", Vec::new(), None));
        view.parts.push(Part::Rows(posts));
    }
    Some(view)
}

const ROOM_FIELDS: &[(&str, &str)] = &[
    ("room_id", "Room"),
    ("title", "Name"),
    ("name", "Name"),
    ("agent", "Invitee"),
    ("role", "Role"),
];

fn read_room(held: &Held<'_>, title: &str, shown: &[&str]) -> View {
    let mut view = held.begin(Icon::Room, held.title(title), None, None);
    held.extra(&mut view.parts, shown, ROOM_FIELDS);
    held.unparsed(&mut view.parts);
    view
}

fn post(held: &Held<'_>, author_id: Option<&str>) -> Option<View> {
    let room = held.word("room_id")?;
    let text = held.word("text")?;
    let receipt = held.known_reply().and_then(|text| posted(text, room));
    let name = receipt.map(|(room, _, _)| room);
    let seq = held.number("seq").or(receipt.map(|(_, _, seq)| seq));
    let mut view = held.begin(
        Icon::Room,
        held.title(name.unwrap_or("Post in a room")),
        seq.map(|seq| format!("post #{seq}")),
        receipt.map(|_| "Posted".into()),
    );
    let reply = held
        .input
        .get("reply_to_seq")
        .and_then(Value::as_u64)
        .map(|seq| format!("answers #{seq}"));
    if let Some((room, member, _)) = receipt {
        view.parts.push(Part::Parties {
            // The receipt's member is the one who posted, so this call's own
            // Fonso.
            from: Party {
                name: member.into(),
                agent: author_id.map(str::to_owned),
            },
            to: vec![Party {
                name: room.into(),
                agent: None,
            }],
            note: reply,
        });
        held.extra(
            &mut view.parts,
            &["action", "text", "reply_to_seq", "room_id"],
            ROOM_FIELDS,
        );
    } else {
        held.extra(
            &mut view.parts,
            &["action", "text"],
            &[("room_id", "Room"), ("reply_to_seq", "In reply to")],
        );
    }
    view.parts.push(Part::words(text));
    if receipt.is_none() {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

fn room_header<'a>(line: &'a str, requested: &str) -> Option<&'a str> {
    // Room replies start with "room <id> · <name> · channel · active".
    let (room, rest) = line.strip_prefix("room ")?.split_once(" · ")?;
    let name = rest.strip_suffix(" · channel · active")?;
    (room == requested && !name.trim().is_empty()).then_some(name)
}

fn posted<'a>(text: &'a str, room: &str) -> Option<(&'a str, &'a str, u64)> {
    let mut lines = text.lines();
    let name = room_header(lines.next()?, room)?;
    let (member, rest) = lines
        .next()?
        .strip_prefix("you: ")?
        .split_once(" · role=")?;
    if member.is_empty()
        || !rest.contains(" · ack_cursor=")
        || !rest.contains(" · signal_watermark=")
    {
        return None;
    }
    let seq = lines.next()?.strip_prefix("posted seq ")?.parse().ok()?;
    // Check the entire receipt before lifting its delivery facts into the view.
    if lines.next()? != format!("ack next: room_wait(room_id=\"{room}\", ack_through={seq})")
        || lines.next()? != format!("ack folded through: {seq} when that wait runs")
        || lines.next()? != "mechanics: see room tool help"
        || lines.next().is_some()
    {
        return None;
    }
    Some((name, member, seq))
}

fn room_transcript<'a>(held: &Held<'_>, text: &'a str, room: &str) -> Option<(&'a str, Vec<Row>)> {
    let mut lines = text.lines();
    let title = room_header(lines.next()?, room)?;
    lines.next()?.strip_prefix("you: ")?;
    let served = lines
        .next()?
        .strip_prefix("served_seq: ")?
        .parse::<u64>()
        .ok()?;
    if lines.next()? != "transcript:" {
        return None;
    }
    let posts = lines
        .map(|line| {
            let (seq, post) = line.strip_prefix('[')?.split_once("] ")?;
            let seq: u64 = seq.parse().ok()?;
            let (author, text) = post.split_once(": ")?;
            (seq <= served && !author.is_empty() && !text.is_empty()).then(|| {
                let label = format!("{author} · post #{seq}");
                row(label, Some(held.shared(text)), None)
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((title, posts))
}

pub(crate) fn notify(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let action = held.word("action")?;
    if action == "resolve" {
        held.word("key")?;
        return Some(show_input(
            &held,
            Icon::Message,
            "Withdraw a notice",
            &[("key", "Notice")],
            &["action"],
        ));
    }
    if action != "send" {
        return None;
    }
    let title = held.word("title")?;
    let body = held.word("body");
    let severity = held.word("severity");
    let sent = held
        .known_reply()
        .is_some_and(|text| notice_sent(text, severity));
    let mut view = held.begin(Icon::Message, title, None, sent.then(|| "Sent".into()));
    let mut facts = vec![fact(None, None, "For you")];
    if let Some(severity) = severity {
        let reach = match severity {
            "attention" => "Attention: reaches your devices",
            "urgent" => "Urgent",
            "info" => "Information",
            text => text,
        };
        facts.push(fact(None, None, reach));
    }
    if let Some(key) = held.word("key") {
        facts.push(fact(None, None, key));
    }
    view.parts.push(Part::Facts(facts));
    let text = body.map_or_else(|| title.to_owned(), |body| format!("{title}\n\n{body}"));
    words(&mut view.parts, "The notice", Vec::new(), text);
    if !sent {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

/// A message of a Fonso to the person. The chat draws it as words, so this
/// page is for how it was sent.
pub(crate) fn say(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let text = held.word("text")?;
    let sent = held.known_reply() == Some("sent");
    let mut view = held.begin(
        Icon::Message,
        held.title("Write to you"),
        None,
        sent.then(|| "Sent".into()),
    );
    let reach = match held.word("level") {
        Some("info") => Some("Listed in your notices"),
        Some("attention") => Some("Attention: reaches your devices"),
        Some("urgent") => Some("Urgent"),
        _ => None,
    };
    let done = held.input.get("done").and_then(Value::as_bool) == Some(true);
    let facts: Vec<_> = reach
        .into_iter()
        .chain(done.then_some("It has cleared"))
        .map(|text| fact(None, None, text))
        .collect();
    if !facts.is_empty() {
        view.parts.push(Part::Facts(facts));
    }
    if let Some(quote) = held.word("quote") {
        words(&mut view.parts, "Answers", Vec::new(), quote);
    }
    words(&mut view.parts, "The message", Vec::new(), text);
    let files: Vec<Row> = held
        .input
        .get("media")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(attached)
        .collect();
    if !files.is_empty() {
        let number = count(files.len() as u64, "file", "files");
        view.parts.push(caption("Attached", vec![number], None));
        view.parts.push(Part::Rows(files));
    }
    if !sent {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

fn attached(file: &Value) -> Option<Row> {
    let text = |key| file.get(key).and_then(word);
    let place = ["path", "url", "artifact_id", "repo"]
        .into_iter()
        .find_map(text)?;
    let name = text("name").or_else(|| text("title"));
    Some(row(
        name.unwrap_or_else(|| filename(place)),
        Some(place.into()),
        None,
    ))
}

fn notice_sent(text: &str, severity: Option<&str>) -> bool {
    let Some((number, level)) = text
        .strip_prefix("Notice ")
        .and_then(|s| s.split_once(" sent as "))
    else {
        return false;
    };
    number.parse::<u64>().is_ok()
        && level
            .strip_suffix('.')
            .zip(severity)
            .is_some_and(|(left, right)| left == right)
}

fn input_and_answer(
    call: &Call<'_>,
    icon: Icon,
    title: &str,
    labels: &[(&str, &str)],
) -> Option<View> {
    let held = Held::new(call)?;
    Some(show_input(&held, icon, title, labels, &[]))
}

fn show_input(
    held: &Held<'_>,
    icon: Icon,
    title: &str,
    labels: &[(&str, &str)],
    shown: &[&str],
) -> View {
    let mut view = held.begin(icon, held.title(title), None, None);
    held.extra(&mut view.parts, shown, labels);
    held.unparsed(&mut view.parts);
    view
}

pub(crate) fn knowhow(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let (title, label) = match (held.word("query"), held.word("id")) {
        (Some(query), None) => (query, "Searched for"),
        (None, Some(id)) => (id, "Skill"),
        _ => return None,
    };
    let mut view = held.begin(
        Icon::Search,
        held.title(title),
        Some("how-to skills".into()),
        None,
    );
    view.parts
        .push(caption(label, Vec::new(), Some(title.into())));
    view.parts.push(Part::Facts(vec![fact(None, None, title)]));
    // The provider describes searching and fetching, but does not promise a result layout.
    held.unparsed(&mut view.parts);
    Some(view)
}
