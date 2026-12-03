# phone-reader-send-runner-moving-v1

A message sent while the chat's runner holds the session for a move: the agent
is moving to another computer, or to another harness (for example from
OpenCode to Claude Code). The runner refuses the send `session_moving`, and
the app gets Occipital's own `session_moving`, the same code it gets when
Occipital's move holds the send. So one rule covers both: keep the words, show
that the agent is moving, and send them again once the move is done, to the
agent's new chat if there is one.

Read only `code`. The runner's own words follow "the runner answered" in
`message`; never show them. The runner's `detail` names its move, and
Occipital leaves it out.

Each `NN-*.request.json` is the app's request and `NN-*.json` the error frame
it receives, `{code, message}`, served through Occipital's real handlers. The
runner's refusal is Thalamus's, recorded during a harness switch, once before
and once after the new host started; both recordings are the same bytes. The test
`app_reader::broca::tests::send_runner_moving_samples` in `occipital-module`
serves every request again and fails if a reply's bytes change.

| Files | Case |
|---|---|
| `01-send-runner-moving` | The send before the new harness's host started. |
| `02-send-runner-moving-host-started` | The same send after it started: the session still takes no sends until the move is done. |
