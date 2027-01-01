# Codebase Structure

A Cargo workspace of Rust crates, plus the Swift package the phone links. This file is a map; to find a specific symbol or file, search the code rather than this document. `ARCHITECTURE.md` explains how the parts work together.

## Workspace

```text
crates/
  occipital-module/      the ck-occipital daemon module: app reader, sends, uploads, tool display, notices, reply teaching
  occipital-app-reader/  the transcript engine: stored messages as rows, and rows and live events as the chat list (no daemon code)
  occipital-lang/        the interface language: parser, checker, evaluator, layout, fact wording, a chat's levels of detail (cortexkit-occipital-lang)
  occipital-ffi/         the C interface apps embed, with its round-trip vectors
  occipital-registry/    the tool template contract and the occipital-check command (cortexkit-occipital-registry)
  occipital-refs/        issue, pull request and @agent mentions for links and chips, no dependencies (cortexkit-occipital-refs)
  occipital-blocks/      Markdown of replies and documents as blocks of styled text, also while a reply grows (cortexkit-occipital-blocks)
  occipital-chat-list/   a chat as one list: its form on the wire and the rule an app keeps it by (cortexkit-occipital-chat-list)
  occipital-call-view/   what the page of a tool call shows, as parts each app draws, no dependency on another crate here (cortexkit-occipital-call-view)
  occipital-files/       no-replace move, file identity and free space, for placing uploads
  occipital-video/       a video's header facts and its first key frame, decoded (VideoToolbox on macOS, OpenH264 elsewhere)
ports/swift/             OccipitalCore.xcframework (built, committed) and the OccipitalKit sources
docs/chat-list.md        what the chat list serves and the rule an app keeps it by
docs/module/occipital.md the module's page for the documentation site, attached to each release
Package.swift            the OccipitalKit Swift package
.cargo/config.toml       Windows builds link the C runtime statically
scripts/                 check.sh, build-xcframework.sh, xcframework-source-hash.sh, release-build.sh
  release/               assets.py (packs and verifies release files, adds the docs page), build_paths.py
  tests/                 the release file tests
licenses/                components.json, the parts of a release binary whose license texts the shared notices step can't find by itself (none today)
.github/workflows/       ci.yml (tests on every target), release.yml (the signed release)
```

`.cortexkit/` is git-ignored: internal design notes, scratch and saved answers never reach the repository.

## `crates/occipital-module/src`

- `main.rs`, `startup.rs`: the command line (`--manifest`, `--version`, `--subc`, `doctor`), the proof that the daemon started the process, logging and exit codes.
- `doctor.rs`: `ck-occipital doctor`, Chat Views' read-only checks of its data on disk for `ck doctor` (`doctor/v1`), with its log-template list in `doctor-manifest.json`.
- `serve.rs`: the module handler on `subc-client-rs`: opening the stores at HELLO_ACK, routing requests, watch pools, health, and the tool-provider route.
- `manifest.rs`: the module manifest, capabilities and catalog.
- `app_reader.rs`: the app operations' names, admission and dispatch.
- `app_reader/broca.rs`: reading any runner through the llm-runner contract (heads, windows of messages, live events, display facts). Despite the name it serves every runner. `broca/outline.rs` reads only what the Simple view shows of older history, `broca/turns.rs` reads a turn back to decide whether it sent a message `broca/calls.rs` files every call of a chat under it for a move, and `broca/kept_parts.rs` lists, saves and deletes earlier messages that are kept aside.
- `app_reader/resolve.rs`: Entorhinal lookups and which harnesses each runner hosts.
- `app_reader/switches.rs`: the sessions a chat went on from when its agent changed its harness.
- `app_reader/route.rs`: each app request's path back to the app (the `Exchange`), and reads and watches run over it.
- `app_reader/observe.rs`: read deadlines, request logging and the slow-request warning.
- `app_reader/chat_list.rs`: the chat list's one reader per chat, and its two calls. `app_reader/broca/list.rs` is what it takes from the session's source; `send_words.rs` keeps the words of messages that wait.
- `app_reader/ready.rs`: keeps every agent's chat ready in memory, from Entorhinal's list of them.
- `app_reader/send.rs`, `send/`: sends, Stop and Stop everything. `send_store.rs` keeps the receipts that answer a repeated send; `send_queue.rs` the sends a runner accepted but hasn't stored, or didn't deliver; `send_retry.rs` the sends kept for a runner that couldn't take them, which `send/resend.rs` sends again.
- `app_reader/uploads.rs`, `uploads/`: uploads, their store, and placing files in a project.
- `display.rs`, `display/`: `display.write` and the records pulled after a provider's bus event (`display/pull.rs`), the display stores (`display/store.rs`, and `display/cards.rs` for the compact form of cards), view fetching, call pins, the apps' tool reads, model names, and `display/daemon.rs`, the connection those view fetches and name lookups call other modules on (the app reader connects on its own to call runners and Entorhinal, in `app_reader/broca.rs`).
- `notices.rs`: riding notices and their store.
- `notices/wakes.rs`: wake records in the same file: the `display.write` wake kind, and the sends page reads name.
- `notices/notice_records.rs`: notice records in the same file: the `display.write` notice kind, and which record a message or a riding notice gets.
- `media.rs`: image reads and thumbnails. `media/video.rs`: video tiles, and the decode-only process (`--decode-frame`) that decodes a key frame.
- `request_context.rs`: the plan's system text and tools, from the runner's `session.plan_view`.
- `chat_calls.rs`: learning every tool call of whole chats before a move or a removal, by reading them.
- `moves.rs`, `moves/`: Occipital's part in moving an agent to another computer, the agent-data participant: the rows a move carries (`rows.rs`), the stream they travel as (`payload.rs`), the calls to Entorhinal and Engram's session door (`remote.rs`), and each cut's step and the sends it holds (`state.rs`).
- `removal.rs`, `removal/`: Occipital's part when the person removes a project: the preview and status operations, the reviews kept in `store.db`, counting and deleting a chat's rows by group (`rows.rs`), and the calls to Agents and Projects and Agent Coordination (`remote.rs`).
- `commands.rs`: the person's commands: listing the modules that declare `user-commands/v1`, and relaying previews and runs with the caller's verified facts.
- `bus.rs`: the durable this module reads on the local message bus, and what each event wakes.
- `catalog_generation.rs`: when to read the daemon's `catalog.list` again: it follows the daemon's `catalog.watch` push, for runner builds, command modules and view providers. `catalog_drains.rs`: a module restarting, as those readers take it: its last `running` entry.
- `store.rs`, `backup.rs`: `store.db` and the Engram backup catalog.
- `operation_words.rs`: what each app operation is called, and its group, on the page where a person decides what a phone or paired computer may do.
- `settings.rs`: the empty settings schema the module declares to the daemon, since it has no settings.
- `system_text.rs`: the reply teaching. `show_ui.rs` and `native.rs` exist only with the `show-ui` feature.

## `crates/occipital-app-reader/src`

- `broca_entries.rs`: stored messages to app rows, for every harness. `tool_input.rs` and `tool_times.rs` shape tool parts.
- `say.rs`, `say_text.rs`, `reply_method.rs`, `turns.rs`, `turn_end.rs`: `say` calls as messages, their text while it streams, each reply's recorded reply method, where turns end and whether they sent a `say` message, and replies' closing lines.
- `chat_list.rs`, `chat_list/`: a chat as one list: stored messages (`stored.rs`) and live events (`live.rs`) as entries, and what changed between two states.
- `simple.rs`: marks on a row by which the chat list tells what the Simple view shows.
- `page.rs`, `source.rs`, `details.rs`: one whole message, what a session is read from, and its facts.
- `watches.rs`: how many watches each route and the whole module may hold.
- `send.rs`: the send request and its codes, which the module's send path uses.

## Tests and sample data

- **Unit tests** sit beside the code: a `tests.rs` or `tests/` next to the module they cover. Each crate's `tests/` holds its integration tests (`phone_reader_samples.rs` checks that no published sample set changed).
- **App sample sets** live in `crates/occipital-app-reader/test-vectors/<name>/`, each with a README and SHA256SUMS; a set the apps pin is tagged with its folder's name. The apps pin the tags, so a set is never edited once tagged; a change ships as the next version (`-v2`, `-v3`).
- **Runner recordings** live in `crates/occipital-module/tests/data/<recording>/`, copied byte for byte from the runner that recorded them, and are served through Occipital's real handlers in tests.
- **Generated vectors:** `crates/occipital-ffi/vectors/ffi/`, `crates/occipital-refs/vectors/text-references-v1/`, `crates/occipital-call-view/tests/calls/` (a call and its page for each tool) and `crates/occipital-module/test-vectors/agent-data-v5/` (Occipital's answers in an agent move) are regenerated by their tests with `OCCIPITAL_BLESS_VECTORS=1`; without it a test fails when a regeneration would change a byte.

## Where to add new code

- **An app operation:** its name in one of `app_reader.rs`'s method lists, which `operations()` publishes as a query or a mutation and `admit` checks, its title, description and group in `operation_words.rs`, its handler in the feature's own module, a sample set, and a line in the module guide's operation table. The phone needs a Callosum grant for it.
- **A new runner or harness:** the runner's hosted harnesses in `app_reader/resolve.rs`, the row shape in `broca_entries.rs` (through the runner contract's display projection when one exists), and tests on the runner's own recorded pages.
- **A new field on app rows or session facts:** `broca_entries.rs` or `source.rs`, and a new tagged sample set.
- **A store table or column:** a new migration on that store's chain. Then an older build refuses the store, so rolling back needs the store files copied aside before the new build first starts; the request to place the build must say so. Raise the database's number in `crates/occipital-module/release-stores.json`; a test names the right one.
- **A C entry point:** a module in `crates/occipital-ffi/src/` through `boundary.rs`, its text in `include/occipital.h`, a Swift wrapper in `ports/swift/Sources/OccipitalKit/`, an FFI vector, and a rebuilt phone library.
- **A catalog component:** the catalog JSON in `crates/occipital-lang/catalog/`, layout and checks in the library, and the digest re-pinned in `catalog.rs`. No alias is kept for the old digest until the apps' first release.
- **A kind of mention:** a rule in `crates/occipital-refs/src/lib.rs`, its spec in that crate's README, `RULES_VERSION` raised, and a new vector set.

## Conventions

- **Builds:** on the Rust toolchain `rust-toolchain.toml` pins. Push CI (`.github/workflows/ci.yml`) runs format, lint and `scripts/check.sh`, and the whole test suite natively on each of the six release targets: macOS x64 and arm64, Linux x64 and arm64, Windows x64 and arm64. Day to day, Rust builds and tests also run on the maintainers' Linux build server, and development builds for the maintainers' own computers are built on a macOS build machine from a tree with no modified tracked files.
- **Releases:** `.github/workflows/release.yml`, started by hand, makes the packages that get tested; a tag `v<occipital-module version>` on the same commit builds nothing and publishes the files of that one run. A run builds `ck-occipital` with `scripts/release-build.sh` on native runners except for the Intel Mac build on Apple silicon, the Linux ones with `cargo zigbuild` against glibc 2.28 (core's floor), refusing a Linux binary that needs a newer glibc or loads a C++ library (`assets.py check-linux`), links the C runtime into the Windows ones (`.cargo/config.toml`) and refuses a Windows binary that loads the Visual C++ runtime, directly or delay-loaded (`assets.py check-windows`), keeps the build computer's folder names out of every binary (`build_paths.py`, in `release-build.sh`), puts the license texts of everything in the binary beside it in each ZIP (`THIRD-PARTY-NOTICES.md`, written and checked by the shared `third-party-notices` step, which finds the crates, the C code known crates compile and what the build tools link in; name anything else in `licenses/components.json`), makes the macOS file an app that says "CortexKit" when macOS asks the person for access, signed and notarized (the shared `macos-module-app` step), and starts the finished app on macOS 15.
  A tag publishes only after that commit's push CI passed its tests on all six targets, the files fit the commit (`assets.py check-release`), and every uploaded one matches.
  The run writes `release-manifest.json`, which names the core floor (`OCCIPITAL_REQUIRES_CORE`) and each database with its format number (`crates/occipital-module/release-stores.json`), so `ck upgrade` copies a database before an update that changes it. The release's title and text come from the shared `release-text` step: the docs page's name and first sentence, and for every version after the first public one `.cortexkit/release-notes/v<version>.md`. Started by hand with `rehearse_publishing`, the workflow does what a tag does and deletes the draft instead of publishing it.
- **No panics in shipped code:** the language library, the C interface, the registry and the module deny `unwrap`, `expect` and `panic!` outside tests. A broken assumption becomes a status or an error code.
- **Logging:** through `cortexkit-log` only. Never log message text, file names or credentials.
- **Public wording:** the repository is public. Prose calls the phone and desktop apps "the apps"; module names are fine.
