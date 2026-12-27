# A message waiting for an account

Each file is an independent `session.chat_read` result. Do not apply them as successive updates: the test assigns revisions from 1 in each answer. The chat is invented. The runner's send and status answers come from [these recordings](../../../occipital-module/tests/data/thalamus-wait-for-account-v1/cases.json).

Look for `c-1`. In `limit.json` it waits for an account. Use the runner's clock at 1,000,000 ms to test the countdown to 2,000,000 ms, not the example chat's separate clock. In `sign-in.json` the message waits for the person to sign in and has no countdown. In `delivered.json` the stored message `m4` has the same id, with no waiting copy.
