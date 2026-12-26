//! Which page a call gets: the crate's own, its module's, or its plain fields.

use serde::Serialize;
use serde_json::Value;

use crate::{
    Call, ModulePage, ShellRow, Text, board, code, commands, delegated,
    fields::output,
    files, hiring, letters, memory,
    object::Object,
    other, pictures, questions, search,
    tool_name::{is_bash, is_shell_task_tool, unqualified, view_key},
    view::{Fact, Fold, Format, Part, View},
    words::{laid_out, line_count},
};

/// What an app shows for a call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "show", rename_all = "lowercase")]
pub enum Shown {
    #[serde(rename = "view")]
    Built {
        view: View,
    },
    /// The page that the tool's module wrote.
    Page,
    /// The tool has a builder here, but the app holds only part of the call
    /// while it still reads the whole one; or the module's page may yet be
    /// drawn, and its reads haven't all answered. A view built now would be
    /// drawn and then replaced by the one built after, so nothing is built
    /// until what decides the view is held.
    Reading,
    Nothing,
}

type Builder = fn(&Call<'_>) -> Option<View>;

/// The tools with a page of their own here, by the names their builders know
/// ([`view_key`]).
pub(crate) const BUILDERS: &[(&str, Builder)] = &[
    ("bash", commands::command),
    ("bash_status", commands::status),
    ("bash_watch", commands::watch),
    ("bash_kill", commands::kill),
    ("bash_write", commands::write_input),
    ("read", files::read),
    ("grep", search::grep),
    ("aft_search", search::ranked_search),
    ("ast_grep_search", search::ast_search),
    ("glob", search::glob),
    ("aft_outline", files::outline),
    ("aft_zoom", files::zoom),
    ("aft_callgraph", code::callgraph),
    ("aft_inspect", code::inspect),
    ("aft_conflicts", code::conflicts),
    ("aft_import", code::import),
    ("aft_safety", code::safety),
    ("aft_delete", code::delete),
    ("aft_move", code::move_file),
    ("ast_grep_replace", code::replace),
    ("board", board::board),
    ("work", delegated::work),
    ("submit_result", delegated::submitted),
    ("sidekick", delegated::sidekick),
    ("ask", questions::ask),
    ("notify", letters::notify),
    ("say", letters::say),
    ("hire", hiring::hire),
    ("athena", delegated::athena),
    ("athena_view", delegated::athena_view),
    ("review", questions::review),
    ("peer_send", letters::peer_send),
    ("peer_inbox", letters::peer_inbox),
    ("peer_list", letters::peer_list),
    ("inbox", letters::inbox),
    ("room", letters::room),
    ("room_wait", letters::room_wait),
    ("knowhow", letters::knowhow),
    ("ctx_search", memory::search),
    ("ctx_expand", memory::expand),
    ("ctx_memory", memory::memory),
    ("ctx_note", memory::note),
    ("ctx_reduce", memory::reduce),
    ("codemode", other::codemode),
    ("flow", other::flow),
    ("web_search", other::web_search),
    ("code_search", other::code_search),
    ("browser_use", other::browser),
    ("computer_use", other::computer),
];

/// Every tool with a page of its own here.
pub fn tools() -> impl Iterator<Item = &'static str> {
    BUILDERS.iter().map(|(tool, _)| *tool)
}

/// The tools whose own page here goes before their module's in an app that sets
/// [`Call::builder_first`]. Their modules wrote pages after people had got
/// used to these, so an app keeps what it showed until somebody compares the
/// two. A tool leaves the list when its module's page is the better one, and
/// none is added.
pub const BUILDER_FIRST: &[&str] = &[
    "bash",
    "bash_status",
    "bash_watch",
    "bash_kill",
    "read",
    "grep",
    "aft_search",
    "glob",
    "aft_outline",
    "aft_zoom",
    "ask",
    "peer_send",
    "ctx_search",
    "ctx_expand",
    "ctx_memory",
    "ctx_note",
    "ctx_reduce",
    "codemode",
    "flow",
    "web_search",
    "code_search",
    "browser_use",
    "computer_use",
];

/// What to show for `call`.
///
/// A module's drawable page goes first, but for the two cases of
/// [`goes_before_the_page`]. Then comes the tool's builder, and the plain
/// fields for a tool that has none or whose call its builder can't read.
/// Nothing is chosen while what decides it is still being read.
pub fn choose(call: &Call<'_>) -> Shown {
    let name = view_key(unqualified(call.tool));
    let builder = BUILDERS
        .iter()
        .find_map(|(key, build)| (*key == name).then_some(build));
    let page = call.page == ModulePage::Drawable;
    if page && !(builder.is_some() && goes_before_the_page(call, name)) {
        return Shown::Page;
    }
    // A builder given a shortened input, or no result, gives up or builds a
    // lesser view, and the call's plain fields would stand in until the whole
    // call arrived and the builder's view replaced them. Waiting keeps the
    // first view drawn the one that stays.
    let waits = call.reading_whole && partial(call);
    if call.page == ModulePage::Reading || builder.is_some() && waits {
        return Shown::Reading;
    }
    if let Some(mut view) = builder.and_then(|build| build(call)) {
        if let Some(shell) = call
            .shell
            .and_then(ShellRow::held)
            .filter(|_| is_shell_task_tool(call.tool))
        {
            commands::show_task_output(call, shell, &mut view);
        }
        view.readable_parts();
        pictures::add_missing(call, &mut view);
        return Shown::Built { view };
    }
    if page {
        return Shown::Page;
    }
    if waits {
        return Shown::Reading;
    }
    let mut view = plain(call);
    pictures::add_missing(call, &mut view);
    if view.parts.is_empty() {
        return Shown::Nothing;
    }
    Shown::Built { view }
}

/// Whether the crate's own page is shown although the module's can be drawn.
fn goes_before_the_page(call: &Call<'_>, name: &str) -> bool {
    // Only the shell module has the lines a command prints while it runs. A
    // command moved to the background goes on after its call has ended.
    let prints = is_bash(call.tool)
        && call
            .shell
            .is_some_and(|shell| call.runs || shell.held().is_some_and(|shell| shell.row.running));
    prints
        || call.builder_first
            && BUILDER_FIRST.contains(&name)
            && !other::declined_control(name, call)
}

/// Whether the app holds less than the whole call: its input was shortened or
/// is missing, or the call has ended and its result is missing or cut short. A
/// running call has no result yet to be missing, and a result can be pictures
/// alone.
fn partial(call: &Call<'_>) -> bool {
    let result_missing = match call.output.text {
        None => call.media.is_empty(),
        Some(_) => call.output.cut_short(),
    };
    call.input.text.is_none() || call.input.shortened || !call.runs && result_missing
}

fn plain(call: &Call<'_>) -> View {
    let mut parts = Vec::new();
    if let Some(input) = &call.input.text {
        if let Some(fields) = Object::read(input) {
            plain_fields(&mut parts, fields.into_members());
        }
        if parts.is_empty() {
            output(
                &mut parts,
                "INPUT".into(),
                input.clone(),
                Format::Json,
                Fold::OUTPUT,
                Vec::new(),
            );
        }
    }
    if let Some(result) = &call.output.text {
        output(
            &mut parts,
            "OUTPUT".into(),
            result.clone(),
            Format::Json,
            Fold::OUTPUT,
            // The card shows JSON laid out, and its count is of those lines.
            vec![laid_out(result).map_or_else(|| line_count(result), |text| line_count(&text))],
        );
    }
    View {
        head: None,
        action: None,
        parts,
    }
}

/// Fields as they are, each with its value and the value's own text.
pub(crate) fn plain_fields<'a>(
    parts: &mut Vec<Part>,
    fields: impl IntoIterator<Item = (String, Value, &'a str)>,
) {
    let mut facts = Vec::new();
    let mut cards = Vec::new();
    for (label, value, written) in fields {
        let format = if value.is_array() || value.is_object() {
            Format::Json
        } else {
            Format::Literal
        };
        let text = match value {
            Value::String(text) => text,
            _ => written.to_owned(),
        };
        // Only scalar values that fit on a short, single line are facts.
        // Objects and arrays need their own card even when compact.
        if format == Format::Literal && short_fact(&label, &text) {
            facts.push(Fact {
                icon: None,
                label: Some(label),
                text,
                copies: None,
            });
        } else {
            let text = Text::from(text);
            output(&mut cards, label, text, format, Fold::OUTPUT, Vec::new());
        }
    }
    if !facts.is_empty() {
        parts.push(Part::Facts(facts));
    }
    parts.extend(cards);
}

fn short_fact(label: &str, text: &str) -> bool {
    !label.contains(['\r', '\n'])
        && !text.contains(['\r', '\n'])
        && label.chars().count() + text.chars().count() <= 48
}
