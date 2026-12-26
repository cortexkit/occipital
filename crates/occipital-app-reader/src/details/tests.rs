//! The details keep the send members' rules: `sender` is an object or absent,
//! never `null`, and never appears beside `senderUnknown`.

use async_trait::async_trait;
use serde_json::json;

use super::{read_with_head, DetailsRequest};
use crate::source::{
    Anchor, Head, Positioned, ReadError, Row, SendGrant, TranscriptSource, SENDER_UNKNOWN,
};

/// A chat of which only the head is read.
struct HeadOnly(Head);

#[async_trait]
impl TranscriptSource for HeadOnly {
    fn harness(&self) -> &'static str {
        "opencode2"
    }
    async fn head(&self) -> Result<Head, ReadError> {
        Ok(self.0.clone())
    }
    async fn after(&self, _: u64, _: u32) -> Result<Positioned, ReadError> {
        Err(ReadError::new("internal", "details read only the head"))
    }
    async fn exact(&self, _: &Anchor) -> Result<Option<Row>, ReadError> {
        Err(ReadError::new("internal", "details read only the head"))
    }
}

#[tokio::test]
async fn details_keep_sender_an_object_or_absent_and_never_beside_the_flag() {
    let grant = json!({"modes":["steer"], "interrupt":false, "owner":true});
    let model = json!({"provider":"p", "model":"m"});
    let request = DetailsRequest::parse(&json!({"session":"s"})).unwrap();
    for (state, sender) in [
        (
            "granted",
            SendGrant::Granted(grant.as_object().unwrap().clone()),
        ),
        ("unknown", SendGrant::Unknown),
        ("refused", SendGrant::MayNotSend),
    ] {
        for modelled in [true, false] {
            let source = HeadOnly(Head {
                model: modelled.then(|| model.clone()),
                sender: sender.clone(),
                ..Default::default()
            });
            let (reply, _) = read_with_head(Some(&source), &request).await.unwrap();
            let context = format!("{state}: {reply}");
            match &sender {
                SendGrant::Granted(_) => {
                    assert_eq!(reply["sender"], grant, "{context}");
                    assert!(reply.get(SENDER_UNKNOWN).is_none(), "{context}");
                }
                SendGrant::Unknown => {
                    assert_eq!(reply[SENDER_UNKNOWN], json!(true), "{context}");
                    assert!(reply.get("sender").is_none(), "{context}");
                }
                SendGrant::MayNotSend => {
                    assert!(reply.get("sender").is_none(), "{context}");
                    assert!(reply.get(SENDER_UNKNOWN).is_none(), "{context}");
                }
            }
            if modelled {
                assert_eq!(reply["model"], model, "{context}");
            } else {
                assert!(reply.get("model").is_none(), "{context}");
            }
        }
    }
}
