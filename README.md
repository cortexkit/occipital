# Occipital

> [!WARNING]
> **Alpha.** Chat Views (Occipital) is part of the CortexKit alpha, which is open to everybody. It works, but expect rough edges and changes between versions.
> Breaking changes will happen between versions, including changes to its settings,
> stored data and interfaces. Pin an exact version if you depend on it.
>
> **Install:** it comes with CortexKit. On macOS and Linux: `curl -fsSL https://cortexkit.io/install | bash`. On Windows, in PowerShell: `irm https://cortexkit.io/install/win | iex`.

Occipital is how data reaches and renders in the CortexKit phone and desktop apps. It turns what agents and tools produce into what the apps show: a chart or a callout in a reply, a tool's own view of a command it ran.

It holds:

- **The language library** (`crates/occipital-lang`). One Rust library parses, checks and evaluates the closed, declarative interface language, so an interface is checked and drawn the same way in every app and in this module. It has no panic paths, because apps embed it. Parsing builds on [`cortexkit-rich-ui-syntax`](https://crates.io/crates/cortexkit-rich-ui-syntax).
- **The app binding** (`crates/occipital-ffi`). A C interface to the library that turns any panic into an error code, packaged as a static xcframework for iOS. The Swift package in `Package.swift` wraps it as `OccipitalKit`.
- **The tool template contract** (`crates/occipital-registry`, published as `cortexkit-occipital-registry`). The `occipital.template/1` document with its canonical JSON and digest, the checks a tool provider's view must pass, and the `occipital-check` command providers run in CI. The [template guide](crates/occipital-registry/TEMPLATES.md) explains how to write one.
- **The `ck-occipital` binary** (`crates/occipital-module`). It runs on the person's computer as the reserved `occipital` module under the CortexKit daemon. It serves the apps' chat operations (the chat list, sends, Stop and uploads) and the reply teaching, the part of a head's system prompt that teaches the interface tags, which Prefrontal adds for runners that stamp replies. See the [module guide](crates/occipital-module/README.md).
- **The transcript engine** (`crates/occipital-app-reader`). Turns a session's stored messages and live events into the one list of entries the apps draw, independent of the daemon.
- **Blocks of text** (`crates/occipital-blocks`, published as `cortexkit-occipital-blocks`). Turns the Markdown of replies and documents into blocks of styled text, also while a reply is being written.
- **A tool call's page** (`crates/occipital-call-view`, published as `cortexkit-occipital-call-view`). Describes what the page of an opened tool call shows, for the 46 tools it knows and in plain fields for any other, so that every app shows the same and draws it in its own way.
- **Mentions for links** (`crates/occipital-refs`, published as `cortexkit-occipital-refs`). Finds "Issue N", "PR #N" and `owner/repo#N` in text so the apps can draw them as links, without changing the text.
- **File placement helpers** (`crates/occipital-files`). A no-replace move, a file's identity and free space, on Windows, Linux and macOS, for placing uploads.

## What the apps use it for

- **Reading:** it reads every chat through the shared runner contract, whichever harness hosts it (Model Runner, Claude Code, Antigravity, OpenCode 2 or Pi), and serves it as one list, live and stored alike. `crates/occipital-chat-list` holds its form and the rule an app keeps it by.
- **Writing:** it forwards messages, files and Stop to the runner that hosts the chat.
- **Tool views:** it keeps the display data tool providers write for each call, such as a command's exit code or an edit's diff, and the notices modules send agents. Runners keep only what the model reads and writes.

`ARCHITECTURE.md` explains how the parts work together, and `STRUCTURE.md` maps the code.

## Build

Rust runs on the Linux build server, never with cargo on the Mac that builds the apps.

```sh
cargo build --release -p occipital-module --bin ck-occipital
cargo test --workspace
cargo test -p occipital-module --features show-ui
```

## License

MIT, see [`LICENSE`](LICENSE). The licenses of the libraries inside a release are in the download, in `THIRD-PARTY-NOTICES.md`.
