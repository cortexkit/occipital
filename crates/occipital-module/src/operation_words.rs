//! What each app operation is called on the pages where a person decides what a
//! phone or a paired computer may do. Callosum shows an operation's title, with
//! its description below, in its group; without them the page shows wire names.
//!
//! The words follow the daemon's rules for titles (docs/module-surface.md in
//! the subconscious repository): sentence case, a verb first, at most 40
//! characters, and what the person gets, not how it works.

/// One group of the page: its id, its title and description, and each
/// operation in it as `(name, title, description)`.
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub operations: &'static [(&'static str, &'static str, &'static str)],
}

pub const GROUPS: &[Group] = &[
    Group {
        id: "read_chats",
        title: "Read chats",
        description: "See the chats on this computer, with their tool cards and pictures.",
        operations: &[
            (
                "session.transcript_page",
                "Read a chat",
                "Loads a chat's messages, the newest first.",
            ),
            (
                "session.chat_watch",
                "Follow a chat as one list",
                "Shows a chat's messages, replies and tools as they come and change.",
            ),
            (
                "session.chat_read",
                "Read more of a chat's list",
                "Shows older messages of a chat, or those around one of them.",
            ),
            (
                "session.transcript_watch",
                "Follow a chat",
                "Shows new messages while the chat is open.",
            ),
            (
                "session.display_read",
                "Read a reply being written",
                "Shows what has been written so far of a reply that isn't finished.",
            ),
            (
                "session.display_watch",
                "Follow a reply as it is written",
                "Shows a reply word by word, and tools as they start and end.",
            ),
            (
                "session.details",
                "See a chat's details",
                "Shows the model a chat uses, whether it is working, and what it takes as files.",
            ),
            (
                "session.media",
                "See pictures and videos",
                "Loads the pictures and videos in a chat.",
            ),
            (
                "session.request_context",
                "See what a model is given",
                "Shows the instructions and tools that a chat's model works with.",
            ),
            (
                "session.tool_records",
                "See tool cards",
                "Loads what the tools in a chat did, for their cards.",
            ),
            (
                "session.tool_records_watch",
                "Follow tool cards",
                "Updates the cards while tools work.",
            ),
            (
                "session.tool_detail",
                "Open a tool card",
                "Shows everything a tool did, such as a command's whole output.",
            ),
            (
                "session.view_read",
                "See the latest state on a tool's page",
                "Loads what an open tool page shows right now, such as a running command's output.",
            ),
            (
                "session.notices",
                "See notices in a chat",
                "Shows reminders and status messages that a Fonso received beside its tools.",
            ),
            (
                "session.notices_watch",
                "Follow notices in a chat",
                "Shows such notices as they arrive.",
            ),
            (
                "session.wake_records",
                "See what woke a Fonso",
                "Shows what a Fonso was told when it started to work again by itself.",
            ),
            (
                "display.views",
                "Load how tool cards look",
                "Loads the design of the cards. It holds nothing from your chats.",
            ),
            (
                "display.template",
                "Load one tool card's design",
                "Loads the design of one card. It holds nothing from your chats.",
            ),
            (
                "display.model_names",
                "See the names of models",
                "Shows a model's name, such as Claude Opus, instead of its technical id.",
            ),
        ],
    },
    Group {
        id: "write_in_chats",
        title: "Write in chats",
        description: "Send messages to your Fonsos and stop their work.",
        operations: &[
            (
                "session.enqueue_user_message",
                "Send a message",
                "Sends your message to a Fonso, with its pictures and files.",
            ),
            (
                "session.promote_send",
                "Send a waiting message now",
                "Gives a Fonso a message that waits for its turn to end while it still works.",
            ),
            (
                "session.chat_take_back",
                "Take back a message",
                "Removes your message that a Fonso hasn't read yet, such as one that waits.",
            ),
            (
                "session.stop",
                "Stop a reply",
                "Stops what a Fonso is doing right now.",
            ),
            (
                "session.stop_all",
                "Stop everything a Fonso started",
                "Stops a Fonso's reply and the work it gave to others.",
            ),
        ],
    },
    Group {
        id: "send_files",
        title: "Send files",
        description: "Add pictures and files to a message, or put them into a project's folder.",
        operations: &[
            (
                "upload.begin",
                "Start sending a file",
                "Checks whether the file fits and where it goes.",
            ),
            (
                "upload.chunk",
                "Send a part of a file",
                "Carries the file over, one part after the other.",
            ),
            (
                "upload.status",
                "See how far a file got",
                "Lets a file that was interrupted go on where it stopped.",
            ),
            (
                "upload.finish",
                "Finish sending a file",
                "Checks that the file arrived whole.",
            ),
            (
                "upload.place",
                "Put a file into the project",
                "Saves a file in the project's folder when the model can't take it.",
            ),
            (
                "upload.abort",
                "Cancel sending a file",
                "Throws away what has arrived of a file.",
            ),
        ],
    },
    Group {
        id: "commands",
        title: "Use commands in chats",
        description:
            "Use the commands that parts of CortexKit offer for a chat, such as Magic Context's.",
        operations: &[
            (
                "commands.list",
                "See the commands of a chat",
                "Lists the commands that a chat offers.",
            ),
            (
                "commands.preview",
                "See what a command would do",
                "Shows what a command would change, without running it.",
            ),
            (
                "commands.run",
                "Run a command",
                "Runs a command that you chose.",
            ),
        ],
    },
    Group {
        id: "remove_projects",
        title: "Clean up after a removed project",
        description: "Used when you remove a project and delete its chats.",
        operations: &[
            (
                "chats.removal_preview",
                "See what a removal would delete",
                "Counts the tool cards and message lists of the chats you selected.",
            ),
            (
                "chats.removal_status",
                "See what a removal deleted",
                "Shows how far the deletion is and what was kept.",
            ),
            (
                "chats.forget",
                "Forget a deleted chat",
                "Deletes the tool cards and message lists of a chat that is deleted.",
            ),
        ],
    },
];
