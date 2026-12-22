# Security

## Reporting a vulnerability

Report vulnerabilities privately through GitHub. On this repository's
**Security** tab, choose [Report a vulnerability](https://github.com/cortexkit/occipital/security/advisories/new).
Do not open a public issue for an unpatched vulnerability.

Include the version (`ck-occipital --version`) or the version of the library
crate, the platform, the impact and the shortest reproduction you can share
safely. Leave out chat text, file contents, keys and connection files.

## Trust boundaries

- **The local computer.** Chat Views (`ck-occipital`) trusts the CortexKit
  daemon to start it and to name the caller on every route. Its data folder
  isn't encrypted: it holds tool cards, tool details (which may contain file
  contents), notices, and messages that wait for a runner. A program that runs
  under your account can read it.
- **Who may read and send.** Two callers get the chats: the CortexKit desktop
  app, when the daemon confirms that it is that app, and a paired device that
  arrives through Connected Devices (`callosum`). Any other program is refused,
  also one on the same computer. What the caller writes about itself in a
  request is never used to decide.
- **Which chats.** The runner that hosts a chat decides, from that chat's
  settings, whether Chat Views may read it and send to it.
- **Tools and modules.** A tool writes records only in its own name, which the
  daemon attests. Card layouts are data in a closed format, checked before they
  are kept; they can't run code or load an address.
- **Text from models and tools.** Replies, records and uploaded files are
  untrusted input. The reply library (`cortexkit-occipital-lang`) parses them
  within fixed limits. A video's still frame is decoded in a separate process
  that is stopped after 10 seconds.
- **Uploads.** A file placed in a project goes to `.cortexkit/uploads/` in that
  project's folder. Links on the way there are refused, and an existing file is
  never replaced.

See [Architecture](ARCHITECTURE.md) for how each of these works.

Report a flaw in the daemon, in Connected Devices or in a runner to that
project. If Chat Views mishandles data or authority that it gets from one of
them, report that here.
