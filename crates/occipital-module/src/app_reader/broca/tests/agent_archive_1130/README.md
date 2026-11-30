# session_held_elsewhere `detail.archive`, broca

Copied byte for byte from broca's `agent-archive-1130` reader samples, recorded on its
serve path. `SHA256SUMS` covers the six JSON files; this README is not in it.

- `read-refused-archive.json`, `send-refused-archive.json`: a session of an archived agent.
  The refusal keeps the moved-session code, names the archive (synthetic
  `11112222333344445555666677778888`) as `detail.archive`, and has no `holder`.
- `read-refused-holder-box.json`, `send-refused-holder-box.json`, `read-refused.json`,
  `send-refused.json`: a moved session, byte for byte the `held_elsewhere_holder_1118` samples.

The runner contract doesn't name `archive` yet, so Occipital passes these on as a moved
session with no computer named (`read_moved_samples.rs`).
