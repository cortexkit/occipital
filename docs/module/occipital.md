# Chat Views

Chat Views is how your Fonsos' chats reach the CortexKit phone and desktop apps. A Fonso is a long-lived AI partner you work with. The module id is `occipital`. It reads each chat from the runner that hosts it, shows the reply as the model writes it, passes on the messages and files you send from the apps, and keeps the cards tools and modules write for what they did, so the apps can draw them.

## What it does

- **Shows your chats.** It reads every chat from its runner (Model Runner, and Third-Party Harnesses for Claude Code, Antigravity, OpenCode and Pi) and serves it to the apps in one shape, page by page, with the words of a reply live while the model writes them.
- **Sends for you.** It passes the messages you write in the apps to the Fonso's runner: queued for the next turn, as a steer into the running turn, or as an interrupt, as the Fonso's settings allow. "Send now" moves a queued message into the running turn. Stop ends the running turn, and Stop everything also stops the work the Fonso started.
- **Keeps a message that can't go out yet.** When the runner is restarting, Chat Views holds your message and sends it again by itself, for up to 10 minutes. It sends each message once: a message the runner already took is never run twice. While a Fonso is moving to another computer or to another harness, the app keeps your message and sends it once the move is done.
- **Takes files and photos.** A file goes into the model's prompt when the model accepts its type and it is at most 32 MiB; otherwise Chat Views saves it in the Fonso's project folder and the message names its path.
- **Shows video tiles.** For a video in a chat it reports the video's length, size and codec, and makes a still from its first frame: H.264 and HEVC on macOS, H.264 on Windows and Linux. It reads only the video's header and that one frame, never the whole file.
- **Draws tool and notice cards.** Tools write a record of each call (an edit's diff, a command's exit code), and modules write a record for their notices. Chat Views keeps them and serves them with the chat, so the apps can show a card in place of raw text.
- **Passes on module commands.** When a module offers commands for you to run from the apps, such as clearing a Fonso's context, Chat Views lists them and passes your choice to that module.
- **Teaches Fonsos the reply tags.** It writes the part of a Fonso's instructions that explains the display tags (callouts, badges, charts) the apps draw.
- **Moves chats with their Fonso.** When a Fonso moves to another computer or is archived, its cards and notices go with it, and so do messages it hasn't received yet.

Agent Coordination writes the records for a Fonso's messages to you, and for the notes that wake a Fonso with news (a worker finished, you answered a question), so the apps can show each as a card. Fonsos and Projects tells Chat Views which runner hosts each chat. Connected Devices carries the phone's requests to it. Model Catalog and AI Model Routing give the names of models.

## How to use it

Chat Views runs as part of the CortexKit stack and needs nothing from you. Open a chat in the phone or desktop app, and the app reads it through Chat Views.

- **Check that it is running:** `ck health occipital` shows its state in one line, and `ck --verbose health occipital` adds its counts.
- **Use the desktop app on this computer:** it can read and send once the CortexKit service recognizes it. A released Alfonso needs nothing for that; on Windows and Linux, open it from the menu or with `ck app open alfonso-desktop`, not by starting its program file. A development build must first be trusted with `ck app trust`.
- **Use the phone, or a desktop app on another computer:** pair it with this computer through Connected Devices. Its requests reach Chat Views through that pairing.

## Features

Chat Views does the same on Windows, Linux and macOS, and on Windows it needs no separate Visual C++ runtime. File placement, free-space checks and file names work alike on all three, and on Linux and macOS the folders and files it creates for uploads are readable only by you.

## Security

- **Who it answers:** the paired phone, a paired desktop app on another computer, and the desktop app on this computer once the CortexKit service recognizes it. A tool or module may write its own records, and CortexKit names the writer, so no module can write records in another's name. Only Fonsos and Projects may ask it to move a Fonso's chats.
- **What it can reach:** the runners that host your chats, and only the chats whose settings name Chat Views as a reader or a sender. It reads a chat; it never changes what the Fonso stored. It sends nothing you didn't send.
- **Video frames:** a video's frame is decoded in a separate short-lived copy of Chat Views, which reads one frame and writes one picture. It is stopped after 10 seconds, so a damaged or hostile video can't harm the process that serves your chats.
- **What it stores:** everything sits in its data folder (`cortexkit/occipital` in your data home):
  - `store.db`: the receipts of your sends, the messages that wait to be delivered, and uploads in progress;
  - `cards.db`: tool records and card layouts. Those from before version 0.1.14 stand in `display.db`, which goes after they were copied;
  - `details.db`: the full details of tool calls, which may hold file contents, kept for 14 days. Details from before version 0.1.13 stay in `display-details.db` until they are as old;
  - `notices.db`: notices modules sent your Fonsos, and the records the apps draw them from;
  - `upload-blobs/`: files still being uploaded;
  - `moves/`: the state of a Fonso's move in progress.

  Backup and Restore backs up `store.db`, `cards.db` and `notices.db`, and `display.db` until it was copied.
- **Files it saves in your projects:** an upload it saves goes to `.cortexkit/uploads/<date>/` in the Fonso's project folder, beside a `.gitignore` that keeps it out of git. If the file is unchanged 30 days later, Chat Views deletes it. An upload not finished within 24 hours is dropped.
- **Disk space:** it refuses an upload larger than 2 GiB, and one that would leave less than 2 GiB free on either disk it writes to.
- **Logs:** they never hold the text of a message or the name of a file.
- **Approvals:** Chat Views asks you for none. A command it passes on is confirmed by the module that runs it.
- **Known limits:** a computer holds at most 128 open chat views at once, and one app connection at most 24. Video tiles cover MP4, MOV and M4V files; other videos show as files.

## Settings

Chat Views has no settings.

## Commands

Chat Views has no `ck` commands of its own.

## Troubleshooting

`ck doctor` checks that its program is installed and that it runs healthy. For its health report, run `ck --verbose health occipital`.

- **`ck doctor` says that one of its files is damaged:** your chats are safe, since the services that run your Fonsos keep them. `ck doctor` names the file and what a new start loses. Run `ck module stop occipital`, move the file out of the data folder together with the files whose names begin with it, if there are any, then run `ck module start occipital`.
- **The desktop app says that CortexKit doesn't recognize it:** on Windows and Linux, close it and open it from the menu or with `ck app open alfonso-desktop`. For a development build, run `ck app trust` with its path, then open the app again. `ck doctor` says if something on the computer prevents it.
- **A chat says it can't be shown in the app:** the chat's settings don't let the apps read it. Nothing retries it.
- **A message shows as waiting:** the Fonso's runner is restarting, or the Fonso is moving. The message goes out by itself. If it can't go out within 10 minutes, the app shows it as not sent and keeps your words. A message waits longer, for as long as it takes, while you have the Fonso asleep, while the chat still comes back from the backup, while the Fonso's last reply is paused, and while the Credential Vault is locked.
- **A chat says its Fonso lives on another computer, or is archived:** open the Fonso where it lives now, or bring it back from the archive.
- **A file went into the project folder instead of the prompt:** the model can't take that type of file, or the file is over 32 MiB. The message names the saved file, so the Fonso can still read it.
- **An upload is refused for space:** free some space on the disk that holds your data or the project, so that 2 GiB stays free after the upload.
