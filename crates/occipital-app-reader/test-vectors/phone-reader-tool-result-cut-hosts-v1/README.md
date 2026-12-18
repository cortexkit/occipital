# phone-reader-tool-result-cut-hosts-v1

How Chat Views serves tool results that Third-Party Harnesses cut at intake, on Pi 1.10.0 and OpenCode 2.5.1. The runner bodies are Third-Party Harnesses' `thalamus-read-cut-v1` recordings (`session.read` with display facts), copied byte for byte into `crates/occipital-module/tests/data/` and fed through Chat Views' real handlers.

**Wording:** these recordings use runner contract 0.10.40's notice, which says `1 more lines`. Contract 0.10.42 corrects the singular before the cut is switched on, so the notice text here will change. Apps must not read counts or wording from the notice. They show the call's `content` as it comes.

As with Model Runner (`phone-reader-tool-result-cut-v1`), the cut counts never reach the apps. Each call's `content` is the text the model was given, ending with the runner's notice, `[The runner cut this result: <L> more lines (<B> bytes) were left out.]`.

- **Cut by bytes:** the call succeeded (`isError: false`).
- **Cut by lines:** the call succeeded (`isError: false`).
- **A cut error:** the call stays failed (`isError: true`) and keeps the notice.

Pi is recorded twice: while idle and while a turn was in flight. Its recordings start at ordinal 2. Each case was also recorded after the host restarted, and Chat Views serves those the same (checked in the tests, not kept here). A page row carries no `content`. An app reads it with an exact read of the message holding the call (`messageOrdinal`).

## Files

For each case, `NN-<case>-page` is the newest page, and `NN+1-<case>-exact` is the exact read of the message holding the call:

- OpenCode 2: `01`/`02` bytes, `03`/`04` lines, `05`/`06` error
- Pi, idle: `07`/`08` bytes, `09`/`10` lines, `11`/`12` error
- Pi, in flight: `13`/`14` bytes, `15`/`16` lines, `17`/`18` error

Each `.json` file is the response body, `{"result": …}`, and each `.request.json` file is the request. `SHA256SUMS` covers every file but this README.
