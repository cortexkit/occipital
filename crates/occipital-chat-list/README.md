# cortexkit-occipital-chat-list

Keep one ordered chat on screen as pages and live updates arrive, even when they arrive twice or out of order.

```sh
cargo add cortexkit-occipital-chat-list
```

In Rust, import `occipital_chat_list`. Each `Answer` contains entries and the ranges it covers. `Held::take` keeps the newest revision of each entry and removes entries missing from a covered range. `Drawn::next` reports which rows changed. Use `follow::Follow` to decide when to read more.

The app handles the connection and draws the rows. See the [chat list protocol](https://github.com/cortexkit/occipital/blob/main/docs/chat-list.md) for the requests and replies.
