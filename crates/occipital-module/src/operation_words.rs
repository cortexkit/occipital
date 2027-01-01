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
                "Read one message in full",
                "Loads everything in one message, such as what a tool was given and answered.",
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
                "session.kept_parts",
                "See what was kept aside from a chat",
                "Lists earlier messages that couldn't be joined with a chat again.",
            ),
            (
                "session.kept_part_file",
                "Prepare kept messages as a file",
                "Makes one readable file of earlier messages that were kept aside.",
            ),
            (
                "session.kept_part_read",
                "Save kept messages",
                "Loads the file made of earlier messages that were kept aside.",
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
                "session.retry_unsent",
                "Retry an unsent message",
                "Retries a message stopped by an account limit on the model you chose.",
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
                "session.kept_part_drop",
                "Delete kept messages",
                "Deletes earlier messages that were kept aside. Nothing brings them back.",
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
        id: "restore",
        title: "Restore a backup",
        description: "Used before restoring this computer from its own backup.",
        operations: &[(
            "restore.here_since",
            "Review newer chat data",
            "Counts chats and tool records that the backup may not contain.",
        )],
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
