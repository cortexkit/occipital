# phone-reader-reply-method-broca-v1

How Chat Views serves Model Runner's recorded reply methods (runner contract 0.10.38 §9.28). The runner bodies are Model Runner's `reply-method-v1` recordings, copied byte for byte into `crates/occipital-module/tests/data/broca-reply-method-v1/` and fed through Chat Views' real handlers. In the recording a chat starts with its plan naming `say`. The owner switches the plan to `text` while the first tool call is held, then drops the method. Each change applies between two model steps.

- `01-newest-page`: the newest page, asking for `turnEnds` and `turnSaid`. The run's three replies carry `replyMethod` `say` (`…8`), `text` (`…21`) and none (`…35`). The system, person and tool rows carry none. `turnEnds` names the run's last reply (`…35`), and `turnSaid` names it `false`, since its method is unknown and the run sent no `say` message.
- `02-watch-*`: a display watch opened before the run. Each step's live words carry the method in force when that step began. "Plain-text answer under the second plan." carries `text`, and "Answer with an unknown method." carries none. The first step streamed no words in this recording, so no live word carries `say`. Its call frames appear as `tool` frames.

## Files

- `01-newest-page.json` and its `.request.json`.
- `02-watch-01-session.display_watch.request.json`, then one file per notice the watch sent, `02-watch-02-notice.json` to `02-watch-11-notice.json`.

Each `.json` response is the body as sent. `SHA256SUMS` covers every file but this README.
