//! Each call's tool version as its runner stored it, in few bytes.
//!
//! A card is shown only by the tool version that the runner stored for its call, never
//! by one that a write or an app names (`tool-display/v1` §6). An app asks for records by
//! call key alone, often for a chat it cached before this process started. So the pin is
//! kept here when a page carrying the call is built from the runner's read, with the
//! session the call belongs to.
//!
//! Two thousand chats and two hundred tool versions stood in two million rows and
//! their indexes, so they are numbered here. Whoever reads does so through a view that
//! has the columns of the table before it.

use rusqlite::{params, Connection};

pub(crate) const TABLES: &str = "
CREATE TABLE pin_names (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
CREATE TABLE pins (
  id INTEGER PRIMARY KEY, call_key TEXT NOT NULL, runner INTEGER NOT NULL,
  session INTEGER NOT NULL, pin INTEGER NOT NULL, seen_at_ms INTEGER NOT NULL,
  UNIQUE (call_key, runner));
CREATE INDEX pins_session ON pins (session);
CREATE INDEX pins_age ON pins (seen_at_ms);
CREATE VIEW display_call_pins AS
  SELECT r.name AS runner, p.call_key AS call_key, s.name AS session, v.name AS pin,
         p.seen_at_ms AS seen_at_ms
  FROM pins p JOIN pin_names r ON r.id = p.runner JOIN pin_names s ON s.id = p.session
       JOIN pin_names v ON v.id = p.pin;";

/// A call with its pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pinned {
    /// The module that runs the chat program and minted the call's key.
    pub runner: String,
    pub call_key: String,
    pub session: String,
    pub pin: String,
    pub seen_at_ms: i64,
}

fn number(conn: &Connection, name: &str) -> rusqlite::Result<i64> {
    conn.prepare_cached("INSERT OR IGNORE INTO pin_names (name) VALUES (?1)")?
        .execute([name])?;
    conn.prepare_cached("SELECT id FROM pin_names WHERE name = ?1")?
        .query_row([name], |row| row.get(0))
}

/// Keeps a call. One seen in another session than before has moved with its history, and
/// with `follows` it is filed there. Its pin is the runner's and never changes. Returns
/// whether anything was.
pub(crate) fn keep(conn: &Connection, call: &Pinned, follows: bool) -> rusqlite::Result<bool> {
    let insert = match follows {
        true => {
            "INSERT INTO pins (call_key, runner, session, pin, seen_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (call_key, runner) DO UPDATE SET session = excluded.session
             WHERE session != excluded.session"
        }
        false => {
            "INSERT OR IGNORE INTO pins (call_key, runner, session, pin, seen_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)"
        }
    };
    let changed = conn.prepare_cached(insert)?.execute(params![
        call.call_key,
        number(conn, &call.runner)?,
        number(conn, &call.session)?,
        number(conn, &call.pin)?,
        call.seen_at_ms
    ])?;
    Ok(changed > 0)
}

/// Whether the call is kept here.
pub(crate) fn has(conn: &Connection, runner: &str, call_key: &str) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM pins p JOIN pin_names r ON r.id = p.runner
                        WHERE p.call_key = ?1 AND r.name = ?2)",
    )?
    .query_row([call_key, runner], |row| row.get(0))
}

/// Deletes the call if it was seen at or before `cutoff_ms` and belongs to one of the
/// sessions in the JSON list.
pub(crate) fn delete(
    conn: &Connection,
    runner: &str,
    call_key: &str,
    sessions: &str,
    cutoff_ms: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(
        "DELETE FROM pins WHERE call_key = ?1 AND seen_at_ms <= ?4
           AND runner = (SELECT id FROM pin_names WHERE name = ?2)
           AND session IN (SELECT id FROM pin_names
                           WHERE name IN (SELECT value FROM json_each(?3)))",
    )?
    .execute(params![call_key, runner, sessions, cutoff_ms])
}

/// Forgets the names of these sessions that no call has any more.
pub(crate) fn forget_sessions(conn: &Connection, sessions: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM pin_names WHERE name IN (SELECT value FROM json_each(?1))
           AND NOT EXISTS (SELECT 1 FROM pins WHERE session = pin_names.id)",
        [sessions],
    )
}

/// Deletes at most `limit` calls seen before `cutoff_ms`.
pub(crate) fn prune(conn: &Connection, cutoff_ms: i64, limit: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM pins WHERE id IN (
           SELECT id FROM pins WHERE seen_at_ms < ?1 ORDER BY seen_at_ms LIMIT ?2)",
        [cutoff_ms, limit],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(TABLES).unwrap();
        conn
    }

    fn call(key: &str, session: &str, at: i64) -> Pinned {
        Pinned {
            runner: "broca".into(),
            call_key: key.into(),
            session: session.into(),
            pin: "tp2:bash".into(),
            seen_at_ms: at,
        }
    }

    fn of(conn: &Connection, session: &str) -> Vec<String> {
        let sql = "SELECT call_key FROM display_call_pins WHERE session = ?1 ORDER BY 1";
        let mut keys = conn.prepare(sql).unwrap();
        let keys = keys.query_map([session], |row| row.get(0)).unwrap();
        keys.collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn a_call_follows_its_session_only_when_told() {
        let conn = file();
        assert!(keep(&conn, &call("c1", "a", 1), false).unwrap());
        assert!(!keep(&conn, &call("c1", "b", 2), false).unwrap());
        assert_eq!(of(&conn, "a"), ["c1"]);
        assert!(keep(&conn, &call("c1", "b", 2), true).unwrap());
        assert!(!keep(&conn, &call("c1", "b", 3), true).unwrap());
        assert!(of(&conn, "a").is_empty());
        assert_eq!(of(&conn, "b"), ["c1"]);
        assert!(has(&conn, "broca", "c1").unwrap());
        assert!(!has(&conn, "thalamus-harness", "c1").unwrap());
    }

    #[test]
    fn calls_go_with_their_session_or_their_age() {
        let conn = file();
        for (key, session, at) in [("c1", "a", 1), ("c2", "a", 5), ("c3", "b", 2)] {
            keep(&conn, &call(key, session, at), false).unwrap();
        }
        assert_eq!(delete(&conn, "broca", "c3", r#"["a"]"#, 9).unwrap(), 0);
        assert_eq!(delete(&conn, "broca", "c1", r#"["a"]"#, 0).unwrap(), 0);
        assert_eq!(delete(&conn, "broca", "c1", r#"["a"]"#, 1).unwrap(), 1);
        assert_eq!(forget_sessions(&conn, r#"["a","b"]"#).unwrap(), 0);
        assert_eq!(prune(&conn, 5, 9).unwrap(), 1);
        assert_eq!(forget_sessions(&conn, r#"["a","b"]"#).unwrap(), 1);
        assert_eq!(of(&conn, "a"), ["c2"]);
    }

    /// A chat's calls and one call are found through an index, also through the view.
    #[test]
    fn a_look_through_the_view_scans_nothing() {
        let conn = file();
        for which in [
            "runner = 'broca' AND call_key = 'c1'",
            "session = 'a' AND call_key = 'c1'",
            "session = 'a'",
            "session IN (SELECT value FROM json_each('[\"a\"]'))",
        ] {
            let sql = format!("EXPLAIN QUERY PLAN SELECT pin FROM display_call_pins WHERE {which}");
            let mut plan = conn.prepare(&sql).unwrap();
            let plan = plan.query_map([], |row| row.get::<_, String>(3)).unwrap();
            let plan: Vec<String> = plan.collect::<rusqlite::Result<_>>().unwrap();
            let scans = |step: &&String| step.starts_with("SCAN") && !step.contains("json_each");
            assert_eq!(plan.iter().find(scans), None, "{which}: {plan:?}");
        }
    }
}
