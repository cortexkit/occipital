# chat-list-runner-away-v1

What an app hears when the program that holds a chat isn't running, first with the chat open and then when it opens the chat. Synthetic; written by `app_reader/broca/tests/chat_list_cases.rs` from the module's own answers. Versions are counted from 1 and every time is the same.

`runner-away.json` holds what came on the watches, in this order:

| Member | What happened |
| --- | --- |
| `opened` | The app opens the chat. |
| `runnerOff` | The runner is stopped. The entry `chat` comes with `trouble`; the person's message comes as `waiting`; and once the runner can't be reached again, `troubleDetail` names it. The watch stays open. |
| `openedAgain` | Later, when Chat Views doesn't hold the chat any more and the message has failed, the app opens its watch with the `log` and `after` of its own copy. It gets one answer that goes on from `after`, with only the messages that wait or weren't delivered. |
| `thenRefused` | Right after it, the same watch is refused. The app asks again later. |
| `runnerBack` | The runner runs again. The app's next opening gets the newest entries as always, without `trouble`. |

## The rule

- `detail` of a refusal and `troubleDetail` of the entry `chat` have the same content. `cause: "runner_away"` says that the runner isn't running or isn't ready yet, and `runner` is its module id. Any other cause, or none, isn't about that.
- `trouble` without `troubleDetail` only says that the chat isn't followed at the moment.
- The one answer before a refusal says nothing about the rest of the chat: it has no stretch, and no entry `chat`. An app without a copy of the chat doesn't get it.
