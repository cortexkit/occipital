//! Learning every tool call of a chat, before an agent moves or a project's
//! chats are deleted.
//!
//! A tool's record names its call and not the chat, and otherwise only a page
//! an app read says whose it is. So the records of what an agent did while no
//! app looked would stay behind in both.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use occipital_app_reader::source::ReadError;

use crate::app_reader::broca::{Address, NamedCalls};
use crate::app_reader::resolve::SessionRef;
use crate::display::store::DisplayStore;
use crate::moves::payload::Session;

/// How often a chat that can't be read holds the caller up. After that it goes
/// on with the records that are known to be the chat's own.
pub(crate) const READ_TRIES: u32 = 5;

/// How many chats are read at once.
const READ_AT_ONCE: usize = 4;

/// Reads a chat to learn which tool calls are its own.
#[async_trait::async_trait]
pub(crate) trait Chats: Send + Sync {
    /// File every call of `session` under it in `store`, back to the messages
    /// from when the oldest record was stored (`oldest`, in ms). `named` keeps
    /// how far that got.
    async fn name_calls(
        &self,
        session: &Session,
        oldest: i64,
        named: &mut NamedCalls,
        store: &Arc<DisplayStore>,
    ) -> Result<(), ReadError>;

    /// Put what was never delivered in the chats `session` went on from, when
    /// its agent changed its harness, onto its own list. An open chat does it
    /// by itself; this is for one that nobody opened since.
    async fn bring_undelivered(&self, session: &Session) -> Result<(), ReadError>;
}

/// The app reader reads each chat from the runner that hosts it.
#[async_trait::async_trait]
impl Chats for crate::app_reader::AppReader {
    async fn name_calls(
        &self,
        session: &Session,
        oldest: i64,
        named: &mut NamedCalls,
        store: &Arc<DisplayStore>,
    ) -> Result<(), ReadError> {
        let chat = Address {
            reference: SessionRef {
                runner: session.runner.clone(),
                session: session.session.clone(),
            },
            harness: session.harness.clone(),
        };
        self.resolver()
            .name_calls(&chat, oldest, named, store)
            .await
    }

    async fn bring_undelivered(&self, session: &Session) -> Result<(), ReadError> {
        let (chat, harness) = (&session.session, Some(session.harness.as_str()));
        if self.sends.others_wait(chat).await {
            let before = self.resolver().chats_before(chat, harness).await?;
            self.sends.bring(before, chat, harness).await;
        }
        Ok(())
    }
}

/// Why the calls of some chat aren't all known yet. Asking again helps.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotNamed {
    /// The reading takes longer than the caller waits. It goes on.
    StillReading,
    Unavailable(String),
}

impl std::fmt::Display for NotNamed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StillReading => {
                f.write_str("still reading which tool calls belong to the chats; ask again shortly")
            }
            Self::Unavailable(reason) => {
                write!(f, "a chat's tool calls can't be read now: {reason}")
            }
        }
    }
}

/// How far one chat's calls were named, and how often reading it failed.
#[derive(Default)]
struct Naming {
    named: NamedCalls,
    failed: u32,
}

pub(crate) struct ChatCalls {
    chats: Arc<dyn Chats>,
    store: Arc<DisplayStore>,
    naming: Mutex<BTreeMap<Session, Arc<tokio::sync::Mutex<Naming>>>>,
}

impl ChatCalls {
    pub(crate) fn new(chats: Arc<dyn Chats>, store: Arc<DisplayStore>) -> Arc<Self> {
        Arc::new(Self {
            chats,
            store,
            naming: Default::default(),
        })
    }

    /// Bring the undelivered messages of the chats that `sessions` went on
    /// from. One that can't be found now stays behind; it holds nothing up.
    pub(crate) async fn bring_undelivered(&self, sessions: &[Session]) {
        for session in sessions {
            if let Err(error) = self.chats.bring_undelivered(session).await {
                tracing::warn!(session = %session.session, code = error.code, message = %error.message,
                    "undelivered messages from before a harness switch stay behind");
            }
        }
    }

    /// Learn every tool call of `sessions`, and wait at most `wait` for it.
    pub(crate) async fn name(
        self: &Arc<Self>,
        sessions: &[Session],
        wait: Duration,
    ) -> Result<(), NotNamed> {
        let unavailable = |error: &dyn std::fmt::Display| NotNamed::Unavailable(error.to_string());
        let store = self.store.clone();
        let oldest = tokio::task::spawn_blocking(move || store.oldest_record_ms())
            .await
            .map_err(|error| unavailable(&error))?
            .map_err(|error| unavailable(&error))?;
        let Some(oldest) = oldest else {
            return Ok(());
        };
        let this = self.clone();
        let reads = futures_util::stream::iter(sessions.to_vec())
            .map(move |session| this.clone().name_one(session, oldest))
            .buffer_unordered(READ_AT_ONCE)
            .collect::<Vec<_>>();
        // A task of its own, so that it goes on after the caller was answered.
        // The caller's next one waits for each chat until this is done with it.
        match tokio::time::timeout(wait, tokio::spawn(reads)).await {
            Ok(read) => read
                .map_err(|error| unavailable(&error))?
                .into_iter()
                .collect(),
            Err(_) => Err(NotNamed::StillReading),
        }
    }

    async fn name_one(self: Arc<Self>, session: Session, oldest: i64) -> Result<(), NotNamed> {
        let naming = {
            let mut naming = self.naming.lock().unwrap_or_else(|held| held.into_inner());
            naming.entry(session.clone()).or_default().clone()
        };
        let mut naming = naming.lock().await;
        let read = self
            .chats
            .name_calls(&session, oldest, &mut naming.named, &self.store);
        let Err(error) = read.await else {
            naming.failed = 0;
            return Ok(());
        };
        // A chat that isn't there, or isn't this module's to read, was never
        // drawn by it either. One whose messages are gone names no calls again.
        let gone = [
            "session_unknown",
            "chat_not_readable",
            "session_not_backed_up",
            "unsupported",
        ]
        .contains(&error.code);
        naming.failed += 1;
        if !gone && naming.failed < READ_TRIES {
            return Err(NotNamed::Unavailable(error.message));
        }
        tracing::warn!(session = %session.session, code = error.code, message = %error.message,
            "a chat's tool calls can't be read, so only the records known to be its own count as such");
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A call in a history: the runner that minted its key, the key and its pin.
    pub(crate) type HeldCall = (String, String, String);

    /// Chats as their runners hold them, for tests of what reads them.
    #[derive(Default)]
    pub(crate) struct Histories {
        /// The calls of each session.
        pub calls: Mutex<HashMap<String, Vec<HeldCall>>>,
        /// How each of the next reads is refused.
        pub refuse: Mutex<Vec<&'static str>>,
        /// How long the next read takes.
        pub takes: Mutex<Duration>,
        /// The sessions whose earlier chats' undelivered messages were asked for.
        pub brought: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl Chats for Histories {
        async fn name_calls(
            &self,
            session: &Session,
            _: i64,
            _: &mut NamedCalls,
            store: &Arc<DisplayStore>,
        ) -> Result<(), ReadError> {
            let takes = std::mem::take(&mut *self.takes.lock().unwrap());
            tokio::time::sleep(takes).await;
            if let Some(code) = self.refuse.lock().unwrap().pop() {
                return Err(ReadError::new(code, "no history now"));
            }
            let calls = self.calls.lock().unwrap();
            let named: Vec<_> = calls
                .get(&session.session)
                .into_iter()
                .flatten()
                .map(|(runner, key, pin)| {
                    let (runner, key, pin) = (runner.clone(), key.clone(), pin.clone());
                    (runner, key, session.session.clone(), pin)
                })
                .collect();
            store.keep_call_pins(&named, 1).unwrap();
            Ok(())
        }

        async fn bring_undelivered(&self, session: &Session) -> Result<(), ReadError> {
            self.brought.lock().unwrap().push(session.session.clone());
            Ok(())
        }
    }
}
