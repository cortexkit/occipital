# Retry a message after a quota refusal

Each numbered pair is an app request and the answer from Chat Views. Cases 01 to 07 use a paired phone, case 08 a trusted desktop. The runner is a test double. Reordered pictures, a missing upload, an invalid choice and a stale original do not claim the refusal. Case 05 replaces a file-only message. In case 06, a different replacement message ID cannot claim the same refusal again. Case 07 repeats 05 after a lost answer and returns the same runner send ID (`effectId`).
