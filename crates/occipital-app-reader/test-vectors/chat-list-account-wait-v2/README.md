# chat-list-account-wait-v2

These are the [chat-list-account-wait-v1](../chat-list-account-wait-v1/) cases with a new list log. The apps reload older copies once because notices attached to different calls now have distinct entry IDs even when the sender repeats a send ID. Treat both the log and the entry IDs as opaque strings.
