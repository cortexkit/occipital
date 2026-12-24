# chat-list-stopped-v1

The unfinished part of an answer that the person stopped, as the watches of the chat list tell it. Synthetic; written by `app_reader/broca/tests/chat_list_cases.rs` from the module's own answers. Versions are counted from 1 and every `atMs` is the same.

`stopped.json` holds the answers on two watches of one chat, in the order they came:

| Member | What happened |
| --- | --- |
| `opened` | The first device opens the chat. |
| `written` | A run writes and stores its first message (`m4`), and begins its second (`m5-cut`). |
| `stopped` | The person stops the run. The entry of `m5-cut` stays where it is, now with `state: "stopped"`. |
| `secondDeviceOpened` | Another device opens the chat and gets the same entry. |
| `goesOn` | The person's next message is stored and a new run writes. The entry of `m5-cut` comes once more as `withdrawn`, without content. |
| `goesOnOnTheSecondDevice` | The same on the second device. |

## The rule

- `stopped` is a state of a passage, a thought or a `say` that was still being written, or stood finished in the same unstored message. No model ever gets it, and nothing stores it.
- It stands below everything stored, and above a message that will not be delivered.
- It goes with the next message or run, a minute after the last app closed the chat, or when Chat Views restarts. An app keeps no copy: like any entry it goes when an answer says so.
- A tool call in that message never ran and isn't shown.
- It's only told where the runner promises that no model gets it (`stopped_reply`). For another runner the entry is `gone` when the run ends, as before.
- An app that doesn't know the state reads it as `other` and draws the words as written.
