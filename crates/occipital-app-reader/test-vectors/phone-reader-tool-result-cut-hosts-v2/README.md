# phone-reader-tool-result-cut-hosts-v2

How Chat Views serves tool results that Third-Party Harnesses cut at intake, on OpenCode 2.5.1, Pi 1.10.0, Claude Code 2.1.353 and Antigravity 1.5.29. The runner bodies are Third-Party Harnesses' `thalamus-read-cut-v2` recordings (`session.read` with display facts, runner contract 0.10.43), copied byte for byte into `crates/occipital-module/tests/data/` and fed through Chat Views' real handlers.

**What changed from v1:** the runner's note now starts its own line (a `\n` comes before it when the kept text doesn't end a line), and it says `1 byte` and `1 more line ... was` for one. Claude Code and Antigravity are new. Pi has no restart recordings, and its pages start at ordinal 1. Apps must not read counts or wording from the note. They show the call's `content` as it comes.

As with Model Runner (`phone-reader-tool-result-cut-v1`), the cut counts never reach the apps. Each call's `content` is the text the model was given, ending with the runner's note, `[The runner cut this result: <L> more lines (<B> bytes) were left out.]`.

- **Cut by bytes** or **by lines:** the call succeeded (`isError: false`).
- **A cut error:** the call stays failed (`isError: true`) and keeps the note.
- **Claude Code:** every case is a failed result (`isError: true`), cut to Claude Code's own limit for failed results (11,024 UTF-16 units). `failed-11025` and `failed-20000` are failed replies of that many characters. In `refusal`, a provider refusal reaches the model as the JSON Claude Code received, so the note sits inside that JSON. In `fallback`, the refusal's detail alone is past the limit, so the message becomes `The tool's error message was too long to show.` followed by the note.

Pi is recorded in two sessions, `pi-idle` and `pi-busy`, the way v1 recorded its two restart forms; here each has first reads only. OpenCode 2 and Claude Code were also recorded after the host restarted, and Chat Views serves those the same (checked in the tests, not kept here). A page row carries no `content`. An app reads it with an exact read of the message holding the call (`messageOrdinal`).

## Files

For each case, `NN-<case>-page` is the newest page, and `NN+1-<case>-exact` is the exact read of the message holding the call:

- OpenCode 2: `01`/`02` bytes, `03`/`04` lines, `05`/`06` error
- Pi, idle: `07`/`08` bytes, `09`/`10` lines, `11`/`12` error
- Pi, in flight: `13`/`14` bytes, `15`/`16` lines, `17`/`18` error
- Claude Code: `19`/`20` failed-11025, `21`/`22` failed-20000, `23`/`24` refusal, `25`/`26` fallback
- Antigravity: `27`/`28` bytes, `29`/`30` error

Each `.json` file is the response body, `{"result": …}`, and each `.request.json` file is the request. `SHA256SUMS` covers every file but this README.
