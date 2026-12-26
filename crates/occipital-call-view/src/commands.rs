//! Shell commands: the call that runs one, those that follow one in the
//! background, and a command reported in a notice.

use serde_json::Value;

use crate::{
    Call, CommandRow, Ending, LiveShell, RawValue, ShellRow, Text, Zone,
    fields::output,
    outcome::{Outcome, Tone},
    view::{CompletionMark, Fact, Fold, Format, Head, HintStyle, Icon, Part, StateKind, View},
    words::{STOPPED_BY_YOU, count, duration, limit, line_count, running_since},
};

mod tasks;
pub(crate) use tasks::{kill, status, watch, write_input};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Running,
    Done,
    Failed,
    Refused,
    Stopped,
    /// The person stopped the command from the app's Stop.
    StoppedByYou,
    TimedOut,
    Ended,
}

impl Phase {
    fn from_status(status: &str) -> Option<Self> {
        Some(match status {
            "running" | "pending" => Self::Running,
            "completed" | "success" => Self::Done,
            "failed" | "error" => Self::Failed,
            "refused" | "denied" => Self::Refused,
            "killed" | "interrupted" => Self::Stopped,
            "timed_out" => Self::TimedOut,
            _ => return None,
        })
    }

    fn tone(self) -> Tone {
        match self {
            Self::Running | Self::Done | Self::Ended | Self::StoppedByYou => Tone::Muted,
            _ => Tone::Danger,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Refused => "Refused",
            Self::Stopped => "Stopped",
            Self::StoppedByYou => STOPPED_BY_YOU,
            Self::TimedOut => "Timed out",
            Self::Ended => "Ended",
        }
    }
}

#[derive(Default)]
struct Command<'a> {
    command: Option<&'a str>,
    title: Option<&'a str>,
    folder: Option<&'a str>,
    server: Option<&'a str>,
    timeout: Option<u64>,
    task: Option<&'a str>,
    background: bool,
    phase: Option<Phase>,
    elapsed: Option<u64>,
    start: Option<u64>,
    now: u64,
    zone: Zone,
    exit: Option<i64>,
    output: Option<Text>,
    cut: bool,
    reason: Option<Text>,
    launch_note: Option<Text>,
    watch: Option<&'a str>,
    live: bool,
    /// [`Call::counted`].
    counted: bool,
}

/// The task that a call on a background command names in its input.
pub fn shell_task_id(input: &RawValue) -> Option<String> {
    if input.shortened {
        return None;
    }
    let value: Value = serde_json::from_str(input.as_deref()?).ok()?;
    value
        .get("taskId")?
        .as_str()
        .filter(|id| task_id(id))
        .map(str::to_owned)
}

impl<'a> LiveShell<'a> {
    fn command(self, now: u64) -> Option<Command<'a>> {
        let row = self.row;
        let (phase, exit) = match row.ending {
            None if row.running => (Phase::Running, None),
            None => return None,
            // The person's own stop reads as theirs, whatever ended the
            // command, as on its Shells row.
            Some(_) if row.stopped_by_person => (Phase::StoppedByYou, None),
            Some(Ending::Code(0)) => (Phase::Done, Some(0)),
            Some(Ending::Code(code)) => (Phase::Failed, Some(code)),
            Some(Ending::Stopped) => (Phase::Stopped, None),
            Some(Ending::TimedOut) => (Phase::TimedOut, None),
            Some(Ending::Unknown) => (Phase::Ended, None),
        };
        let end = if row.running {
            Some(now)
        } else {
            row.ended_at_ms
        };
        Some(Command {
            task: Some(&row.task_id),
            background: row.background,
            phase: Some(phase),
            elapsed: end
                .zip(row.started_at_ms)
                .and_then(|(end, start)| end.checked_sub(start)),
            start: row.started_at_ms,
            exit,
            output: (!self.text.is_empty()).then(|| self.text.clone()),
            live: true,
            ..Command::default()
        })
    }
}

/// What stands in place of a command's result that isn't held.
pub fn missing_raw_result(shell: Option<&CommandRow>) -> &'static str {
    if shell.is_some_and(|row| row.running) {
        "No result yet: the command is still running."
    } else {
        "This result wasn't kept."
    }
}

/// Add what the command printed, and how it ended, to the page of a call that
/// follows it, when the call has no answer of its own.
pub(crate) fn show_task_output(call: &Call<'_>, shell: LiveShell<'_>, view: &mut View) {
    if call.output.text.is_some() || call.completion.is_some() {
        return;
    }
    let Some(mut command) = shell.command(call.now) else {
        return;
    };
    if command.phase != Some(Phase::Running) {
        if let Some(head) = &mut view.head {
            head.outcome = command.outcome();
        }
        view.parts.retain(|part| {
            !matches!(
                part,
                Part::State {
                    kind: StateKind::Running,
                    ..
                }
            )
        });
        // The task is already named in the request's table.
        command.task = None;
        view.parts.splice(0..0, command.state());
    }
    command.push_output(&mut view.parts);
}

/// AFT's launch record identifies the task. Older replies may only name it in
/// the first line of the tool result.
pub fn background_task<'a>(record: Option<&'a Value>, text: Option<&'a str>) -> Option<&'a str> {
    match record {
        Some(record) => {
            let record = Fields([Some(record)]);
            (record.word("phase") == Some("background_started"))
                .then(|| record.word("taskId"))
                .flatten()
        }
        None => launch_line(text?.lines().next()?),
    }
}

pub fn is_background_completion(completion: &Value) -> bool {
    completion.get("phase").and_then(Value::as_str) == Some("background_finished")
}

/// Whether AFT's record of how a command ended leaves its row to say more:
/// a killed command may have been stopped by the person, which only the
/// command's row tells (`stopped_by`), so the call follows the row while
/// AFT still lists it, and reads the record once the row is gone.
pub fn row_tells_the_end(completion: &Value) -> bool {
    let fields = Fields([Some(completion)]);
    fields.word("endReason").or_else(|| fields.word("reason")) == Some("killed")
}

fn background_ending(completion: &Value) -> (Phase, Option<i64>) {
    let fields = Fields([Some(completion)]);
    let exit = fields.int("exitCode");
    match (fields.word("endReason"), exit, fields.word("outcome")) {
        (Some("killed"), _, _) => (Phase::Stopped, None),
        (Some("timed_out"), _, _) => (Phase::TimedOut, None),
        (_, Some(0), _) | (_, None, Some("success")) => (Phase::Done, exit),
        (_, Some(_), _) | (_, None, Some("error")) => (Phase::Failed, exit),
        _ => (Phase::Ended, None),
    }
}

/// Arrange the held shell call, using input for values not kept by AFT.
pub(crate) fn command(call: &Call<'_>) -> Option<View> {
    let (record, completion, shell) = (call.record, call.completion, call.shell);
    let input = call
        .input
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let stored = Fields([completion, call.detail, record]);
    let given = Fields([input.as_ref()]);
    let text = call.output.as_deref();
    // A range of the call's own result, for any part cut from it.
    let shared = |part: &str| {
        let whole = call.output.text.as_ref();
        whole.map_or_else(|| part.into(), |whole| whole.share(part))
    };
    let launch = background_task(record, text);
    let awaited = matches!(shell, Some(ShellRow::Awaited));
    // The row of the call's own command, or of the task AFT handed it to,
    // says how the command went, whatever the runner says of the call.
    let shell = shell
        .and_then(ShellRow::held)
        .filter(|shell| launch.is_none_or(|task| shell.row.task_id == task))
        .and_then(|shell| shell.command(call.now));
    let known = text
        .map(|text| Framing::of(text, launch.is_some()))
        .unwrap_or_default();
    let finished = completion.filter(|value| is_background_completion(value));
    let (phase, exit) = if let Some(shell) = &shell {
        (shell.phase, shell.exit)
    } else if launch.is_some() {
        // The runner's tool part ended at handoff, not when the command ended.
        let (phase, exit) = finished.map_or((Phase::Running, None), background_ending);
        (Some(phase), exit)
    } else {
        let recorded_phase = stored
            .word("status")
            .or_else(|| stored.word("outcome"))
            .and_then(Phase::from_status);
        let transcript_phase = call
            .status
            .and_then(Phase::from_status)
            .filter(|phase| *phase != Phase::Running)
            .or_else(|| call.unanswered.and_then(Phase::from_status));
        let phase = recorded_phase
            .or(transcript_phase.filter(|s| *s == Phase::Refused))
            .or_else(|| known.refusal.map(|_| Phase::Refused))
            .or(transcript_phase)
            .or_else(|| {
                call.outcome().and_then(|s| match s.label.as_ref() {
                    "Done" => Some(Phase::Done),
                    "Failed" => Some(Phase::Failed),
                    "Running" => Some(Phase::Running),
                    "Interrupted" => Some(Phase::Stopped),
                    _ => None,
                })
            })
            .or_else(|| (known.task.is_some() && known.exit.is_none()).then_some(Phase::Done));
        let exit = stored.int("exitCode").or(known.exit).or_else(|| {
            // A successful foreground result ends with a task ID but no exit code.
            (known.task.is_some() && phase == Some(Phase::Done)).then_some(0)
        });
        if awaited && phase != Some(Phase::Running) {
            // AFT's row, once the command list answers, may say otherwise:
            // a command the runner reports failed may have moved to the
            // background and gone on. Until then the call says neither.
            (None, None)
        } else {
            (phase, exit)
        }
    };
    let task = shell
        .as_ref()
        .and_then(|shell| shell.task)
        .or(launch)
        .or_else(|| stored.word("taskId"))
        .or(known.task);
    let background = stored
        .boolean("background")
        .or_else(|| given.boolean("background"))
        .unwrap_or(false)
        || launch.is_some()
        || shell.as_ref().is_some_and(|shell| shell.background);
    let phase = match (exit, phase) {
        (Some(code), None | Some(Phase::Done | Phase::Failed)) => Some(if code == 0 {
            Phase::Done
        } else {
            Phase::Failed
        }),
        _ => phase,
    };
    let command = stored.word("command").or_else(|| given.word("command"));
    if call.input.text.is_none() && text.is_none() && command.is_none() && phase.is_none() {
        return None;
    }
    let refusal = (phase == Some(Phase::Refused))
        .then(|| {
            stored
                .word("reason")
                .or_else(|| stored.word("message"))
                .or(known.refusal)
                .or(text)
                .map(shared)
        })
        .flatten();
    let folder = stored
        .word("workdir")
        .or_else(|| given.word("workdir"))
        .or_else(|| command.and_then(command_folder));
    let launch_note = launch.and(known.body).filter(|text| !text.is_empty());
    let transcript_output = known.body.filter(|_| launch.is_none() && refusal.is_none());
    let stored_output = stored.text("output").map(Text::from);
    // What the command printed stands for its output while it runs, and
    // for a command handed to the background. Otherwise the call's own
    // result is the command's output, once it has one; a result held while
    // the command still runs only handed it over.
    let printed = shell
        .as_ref()
        .filter(|_| launch.is_some() || text.is_none() || phase == Some(Phase::Running))
        .and_then(|shell| shell.output.clone());
    let start = shell
        .as_ref()
        .and_then(|shell| shell.start)
        .or(call.started_at_ms);
    let mut view = Command {
        command,
        title: stored
            .word("description")
            .or_else(|| given.word("description")),
        folder,
        server: stored.word("runon").or_else(|| given.word("runon")),
        timeout: stored.uint("timeout").or_else(|| given.uint("timeout")),
        task,
        background,
        phase,
        elapsed: if let Some(shell) = &shell {
            shell.elapsed
        } else if phase == Some(Phase::Running) {
            stored.uint("elapsedMs").or_else(|| {
                call.started_at_ms
                    .and_then(|start| call.now.checked_sub(start))
            })
        } else if launch.is_some() {
            Fields([finished]).uint("durationMs")
        } else {
            stored.uint("durationMs")
        },
        start,
        now: call.now,
        zone: call.zone,
        exit,
        output: printed.or_else(|| stored_output.clone()).or_else(|| {
            transcript_output
                .filter(|_| phase != Some(Phase::Running))
                .map(shared)
        }),
        cut: stored.boolean("outputCut").unwrap_or(false),
        reason: refusal,
        launch_note: launch_note.map(shared),
        watch: None,
        live: shell.is_some(),
        counted: call.counted,
    }
    .view();
    if phase != Some(Phase::Running)
        && let Some(text) = transcript_output
            .filter(|text| stored_output.as_ref().is_some_and(|stored| stored != *text))
    {
        output(
            &mut view.parts,
            "TRANSCRIPT OUTPUT".into(),
            shared(text),
            Format::Literal,
            Fold::OUTPUT,
            vec![line_count(text)],
        );
    }
    if command.is_none()
        && let Some(input) = &call.input.text
    {
        let index = usize::from(phase == Some(Phase::Refused));
        let mut parts = Vec::new();
        output(
            &mut parts,
            "INPUT".into(),
            input.clone(),
            Format::Json,
            Fold::OUTPUT,
            Vec::new(),
        );
        view.parts.splice(index..index, parts);
    }
    Some(view)
}

/// A notice about a command, as its module wrote it. It has no link back to
/// the call that started the command.
#[derive(Clone, Copy, Debug)]
pub struct Notice<'a> {
    /// The module that sent it.
    pub sender: &'a str,
    /// The kind and version of what `data` holds, such as
    /// `nv1:aft:bash_finished:1`.
    pub view: &'a str,
    pub data: &'a Value,
}

/// The page of a command that a notice reports.
pub fn reported(notice: Notice<'_>) -> Option<View> {
    if notice.sender != "aft"
        || !matches!(
            notice.view,
            "nv1:aft:bash_finished:1" | "nv1:aft:bash_still_running:1" | "nv1:aft:bash_watch:1"
        )
    {
        return None;
    }
    let data = Fields([Some(notice.data)]);
    let phase = data.word("status").and_then(Phase::from_status);
    let watch = (data.word("watch_reason") == Some("pattern_match"))
        .then(|| data.word("watch_match"))
        .flatten();
    Some(
        Command {
            command: data.word("command"),
            title: data.word("description"),
            task: data.word("task_id"),
            background: true,
            phase,
            elapsed: data.uint("duration_ms").or_else(|| data.uint("elapsed_ms")),
            exit: data.int("exit_code"),
            output: data
                .text("output_preview")
                .filter(|text| !text.is_empty())
                .map(Text::from),
            cut: data.boolean("output_cut").unwrap_or(false),
            watch,
            ..Command::default()
        }
        .view(),
    )
}

struct Fields<'a, const N: usize>([Option<&'a Value>; N]);

impl<'a, const N: usize> Fields<'a, N> {
    fn get<T>(&self, name: &str, read: impl Fn(&'a Value) -> Option<T>) -> Option<T> {
        self.0
            .iter()
            .flatten()
            .find_map(|value| read(value.get(name)?))
    }

    fn text(&self, name: &str) -> Option<&'a str> {
        self.get(name, Value::as_str)
    }
    fn word(&self, name: &str) -> Option<&'a str> {
        self.get(name, |v| v.as_str().filter(|s| !s.trim().is_empty()))
    }
    fn int(&self, name: &str) -> Option<i64> {
        self.get(name, Value::as_i64)
    }
    fn uint(&self, name: &str) -> Option<u64> {
        self.get(name, Value::as_u64)
    }
    fn boolean(&self, name: &str) -> Option<bool> {
        self.get(name, Value::as_bool)
    }
}

#[derive(Default)]
struct Framing<'a> {
    body: Option<&'a str>,
    task: Option<&'a str>,
    exit: Option<i64>,
    refusal: Option<&'a str>,
}

impl<'a> Framing<'a> {
    fn of(text: &'a str, launched: bool) -> Self {
        if launched {
            let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
            return Self {
                body: Some(if launch_line(first).is_some() {
                    rest
                } else {
                    text
                }),
                ..Self::default()
            };
        }
        // The transport refusal ends with three lines, for example:
        // module: aft / code: module_reloading / nothing was sent.
        if let Some((message, code)) = text
            .strip_suffix("\nnothing was sent")
            .and_then(|s| s.rsplit_once("\nmodule: aft\ncode: "))
            && !message.is_empty()
            && code == "module_reloading"
        {
            return Self {
                body: Some(text),
                refusal: Some(text),
                ..Self::default()
            };
        }
        let (before, last) = last_line(text);
        // [task bash-0123456789abcdef] may follow the exit line or stdout.
        let task = last
            .strip_prefix("[task ")
            .and_then(|s| s.strip_suffix(']'))
            .filter(|s| task_id(s));
        let (body, line) = if task.is_some() {
            last_line(before)
        } else {
            (before, last)
        };
        // [exit code: 7] is meaningful only at the end (before an optional task).
        let exit = line
            .strip_prefix("[exit code: ")
            .and_then(|s| s.strip_suffix(']'))
            .filter(|s| {
                s.strip_prefix('-')
                    .unwrap_or(s)
                    .bytes()
                    .all(|c| c.is_ascii_digit())
            })
            .and_then(|s| s.parse::<i64>().ok());
        Self {
            body: Some(if exit.is_some() {
                body
            } else if task.is_some() {
                before
            } else {
                text
            }),
            task,
            exit,
            ..Self::default()
        }
    }
}

fn last_line(text: &str) -> (&str, &str) {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let (before, last) = text.rsplit_once('\n').unwrap_or(("", text));
    (before, last.strip_suffix('\r').unwrap_or(last))
}

fn task_id(text: &str) -> bool {
    text.strip_prefix("bash-")
        .is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn launch_line(first: &str) -> Option<&str> {
    let tail = first
        .strip_prefix("Background task started: ")
        .or_else(|| first.strip_prefix("PTY task started: "))
        .or_else(|| first.strip_prefix("Foreground bash is running in background as "))
        .or_else(|| {
            first
                .strip_prefix("Foreground bash didn't finish within ")?
                .split_once(" and was promoted to background: ")
                .map(|(_, tail)| tail)
        })
        .or_else(|| {
            first
                .strip_prefix("The command is still running after ")?
                .split_once(", the wait limit (bash.worker_wait_max_ms), so it now runs in the background as ")
                .map(|(_, tail)| tail)
        })?;
    let task = tail.split(|c: char| c == '.' || c.is_whitespace()).next()?;
    task_id(task).then_some(task)
}

fn command_folder(command: &str) -> Option<&str> {
    // Only the simple `cd /some/folder && …` idiom says unambiguously where
    // the rest ran. Quoted paths and shell expressions remain in the command.
    let (path, _) = command.strip_prefix("cd ")?.split_once(" && ")?;
    (path.starts_with(['/', '~'])
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"~/._-".contains(&c)))
    .then_some(path)
}

impl Command<'_> {
    fn outcome(&self) -> Option<Outcome> {
        let phase = self.phase;
        let running = phase == Some(Phase::Running);
        let label = if running {
            self.elapsed
                .map_or_else(|| "Running".into(), duration)
                .into()
        } else if let Some(exit) = self.exit {
            format!("Exit {exit}").into()
        } else {
            phase?.label().into()
        };
        Some(Outcome {
            label,
            tone: phase.map_or_else(
                || {
                    if self.exit == Some(0) {
                        Tone::Muted
                    } else {
                        Tone::Danger
                    }
                },
                Phase::tone,
            ),
            running,
        })
    }

    fn view(&self) -> View {
        let refused = self.phase == Some(Phase::Refused);
        let title = self.title.or_else(|| {
            self.command
                .and_then(|s| s.lines().find(|line| !line.trim().is_empty()))
        });
        let head = Some(Head {
            icon: Icon::Command,
            title: title.unwrap_or("Command").into(),
            beside: None,
            outcome: self.outcome(),
        });
        let mut parts = Vec::new();
        if refused {
            parts.push(Part::State {
                kind: StateKind::Failed,
                words: self
                    .reason
                    .clone()
                    .unwrap_or_else(|| "The command was refused.".into()),
                beside: None,
            });
        }
        if let Some(command) = self.command {
            output(
                &mut parts,
                "COMMAND".into(),
                command.into(),
                Format::Literal,
                Fold::Whole,
                Vec::new(),
            );
        }
        let facts = [
            self.folder
                .map(|folder| (Icon::Folder, display_folder(folder))),
            self.server
                .map(|server| (Icon::Server, format!("On a build server ({server})"))),
            self.timeout.map(|timeout| {
                (
                    Icon::Timer,
                    time_limit(timeout, self.phase == Some(Phase::Running)),
                )
            }),
        ]
        .into_iter()
        .flatten()
        .map(|(icon, text)| Fact {
            icon: Some(icon),
            label: None,
            text,
            copies: None,
        })
        .collect::<Vec<_>>();
        if !facts.is_empty() {
            parts.push(Part::Facts(facts));
        }
        parts.extend(self.state());
        self.push_output(&mut parts);
        if self.cut {
            parts.push(dashed("Only the end of the output was kept."));
        }
        if let Some(note) = &self.launch_note {
            parts.push(dashed(note));
        }
        View {
            head,
            action: None,
            parts,
        }
    }

    fn state(&self) -> Option<Part> {
        let phase = self.phase;
        if let Some(watch) = self.watch {
            return Some(Part::State {
                kind: StateKind::Ended(CompletionMark::Check),
                words: format!("Watch matched: {watch}").into(),
                beside: self.task.map(str::to_owned),
            });
        }
        if phase != Some(Phase::Refused)
            && (self.background
                || phase == Some(Phase::Running)
                || matches!(
                    phase,
                    Some(Phase::Stopped | Phase::StoppedByYou | Phase::TimedOut | Phase::Ended)
                )
                || (phase == Some(Phase::Failed) && self.exit.is_none()))
        {
            let words = match (phase, self.background, self.server, self.elapsed) {
                (Some(Phase::Running), true, Some(_), _) => {
                    "Running in the background on a build server.".into()
                }
                (Some(Phase::Running), true, None, _) => "Running in the background.".into(),
                (Some(Phase::Running), false, _, _) => {
                    running_since(self.start, self.now, self.zone)
                }
                (Some(Phase::Done), true, _, Some(ms)) => {
                    format!("Ran in the background and ended {} later.", later(ms))
                }
                (Some(Phase::Done), true, _, None) => "Ran in the background and ended.".into(),
                (Some(Phase::Failed), true, _, Some(ms)) => {
                    format!("Ran in the background and failed {} later.", later(ms))
                }
                (Some(Phase::Failed), true, _, None) => "Ran in the background and failed.".into(),
                (Some(phase), _, _, _) => format!("{}.", phase.label()),
                (None, _, _, _) => "Moved to the background.".into(),
            };
            Some(Part::State {
                kind: match phase {
                    Some(Phase::Running) => StateKind::Running,
                    Some(Phase::Done) => StateKind::Ended(CompletionMark::Check),
                    Some(Phase::Ended | Phase::StoppedByYou) | None => StateKind::Info,
                    Some(_) => StateKind::Failed,
                },
                words: words.into(),
                beside: self.task.map(str::to_owned),
            })
        } else {
            None
        }
    }

    fn push_output(&self, parts: &mut Vec<Part>) {
        let running = self.phase == Some(Phase::Running);
        let elapsed = self.elapsed.filter(|_| !self.counted).map(duration);
        let exit = self.exit.map(|code| format!("Exit {code}"));
        if running && self.live {
            let mut facts = self
                .output
                .as_ref()
                .map(|text| format!("{} so far", line_count(text)))
                .into_iter()
                .collect::<Vec<_>>();
            facts.push(elapsed.map_or_else(|| "Running".into(), |e| format!("Running, {e}")));
            if let Some(text) = &self.output {
                output(
                    parts,
                    "OUTPUT".into(),
                    text.clone(),
                    Format::Literal,
                    Fold::OUTPUT,
                    facts,
                );
            } else {
                parts.push(Part::Caption {
                    label: "OUTPUT".into(),
                    facts,
                    copies: None,
                });
                parts.push(dashed("Nothing printed yet. The output shows here while the command runs and after it ends."));
            }
        } else if running && self.watch.is_none() {
            parts.push(Part::Caption {
                label: "OUTPUT".into(),
                facts: vec![elapsed.map_or_else(|| "Running".into(), |e| format!("Running, {e}"))],
                copies: None,
            });
            parts.push(dashed(
                "Nothing printed yet. The output shows here after the command ends.",
            ));
        } else if let Some(text) = &self.output {
            let mut facts = vec![line_count(text)];
            facts.extend(exit);
            output(
                parts,
                if self.background && !running {
                    "OUTPUT, WHEN IT ENDED"
                } else {
                    "OUTPUT"
                }
                .into(),
                text.clone(),
                Format::Literal,
                Fold::OUTPUT,
                facts,
            );
        } else if self.live {
            parts.push(Part::Caption {
                label: "OUTPUT".into(),
                facts: exit.into_iter().collect(),
                copies: None,
            });
        }
    }
}

fn time_limit(timeout: u64, running: bool) -> String {
    let limit = limit(timeout);
    if running {
        format!("Stops after {limit} at most")
    } else {
        format!("Time limit: {limit}")
    }
}

fn dashed(text: impl Into<Text>) -> Part {
    Part::Hint {
        text: text.into(),
        style: HintStyle::Dashed,
    }
}

fn later(ms: u64) -> String {
    if ms < 60_000 {
        return duration(ms);
    }
    let minutes = (ms as f64 / 60_000.).round() as u64;
    count(minutes, "minute", "minutes")
}

pub(crate) fn display_folder(path: &str) -> String {
    for root in ["/Users/", "/home/"] {
        if let Some((_, inside)) = path
            .strip_prefix(root)
            .and_then(|rest| rest.split_once('/'))
        {
            return format!("~/{inside}");
        }
    }
    path.into()
}
