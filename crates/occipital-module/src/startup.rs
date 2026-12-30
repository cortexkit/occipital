//! How the `ck-occipital` process starts, in the order the daemon relies on.
//!
//! ```text
//! ck-occipital --manifest      print the manifest (with its build provenance) and exit 0
//! ck-occipital --version       print the crate version and build commit and exit 0
//! ck-occipital --decode-frame  decode one video key frame from stdin to stdout
//! ck-occipital --help, -h      print how it is started and exit 0
//! ck-occipital --subc <file>    serve (how the daemon starts it)
//! ```
//!
//! Any other argument is refused by name before anything else, so a mistyped
//! command does nothing. `--manifest` and `--version` are handled before
//! anything else too: neither takes
//! what the daemon hands a start, opens the store or connects to the daemon, so the
//! placement script can probe a staged binary safely. `--decode-frame` is how the serving module
//! decodes a video's key frame in a process of its own (see `media`): it reads
//! one request, writes one picture and exits, touching nothing else. Every
//! other start first proves that the daemon made it, before the process spawns
//! or opens anything, and refuses to go on otherwise ([`require_daemon_start`]).

use std::process::ExitCode;

use subc_os::registration_channel::{self, RegistrationRefusal};
use subc_os::{LaunchNonce, LaunchNonceError, LaunchNonceSource};

/// The exit status when the launch nonce is missing or unreadable.
pub const EXIT_NONCE_UNAVAILABLE: u8 = 2;

/// The exit status when the store cannot be served, including a store written
/// by a newer build.
pub const EXIT_STORE_FAILURE: u8 = 1;

/// The exit status for every other failure to start or keep serving.
pub const EXIT_SERVE_FAILURE: u8 = 1;

/// The exit status for an argument this program doesn't take.
pub const EXIT_UNEXPECTED_ARGUMENT: u8 = 2;

/// The start of the stderr line written when the launch nonce is unavailable.
pub const NONCE_UNAVAILABLE_PREFIX: &str = "ck-occipital: launch nonce unavailable:";

/// A reason the process must stop, with the one stderr line it writes and
/// the status it exits with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fatal {
    pub code: u8,
    pub line: String,
}

impl Fatal {
    pub fn new(code: u8, prefix: &str, reason: impl std::fmt::Display) -> Self {
        Self {
            code,
            line: format!("{prefix} {reason}"),
        }
    }

    /// Write the line and turn the status into an exit code.
    pub fn report(&self) -> ExitCode {
        cortexkit_cli_output::errln!("{}", self.line);
        ExitCode::from(self.code)
    }
}

/// Refuse a start the daemon didn't make. Its proof is the registration
/// channel, a connection the daemon left open for this process and whose peer
/// `subc_os` has checked, or the launch nonce. A daemon that protects its
/// settings gives only the channel; an older one gives only the nonce.
pub fn require_daemon_start(
    has_channel: bool,
    refusal: Option<RegistrationRefusal>,
    read: Result<Option<LaunchNonce>, LaunchNonceError>,
) -> Result<(), Fatal> {
    if has_channel {
        return Ok(());
    }
    let mut refused = match require_launch_nonce(read) {
        Ok(_) => return Ok(()),
        Err(fatal) => fatal,
    };
    // The start had a channel that isn't the daemon's, which says more than
    // the missing nonce.
    if let Some(refusal) = refusal {
        refused.line.push_str(&format!("; {refusal}"));
    }
    Err(refused)
}

/// Decide whether the nonce this process read may be used.
///
/// The daemon hands a module its nonce through a descriptor (`fd`, named by
/// `SUBC_LAUNCH_NONCE_FD`) or, on Windows, a one-time named pipe (`pipe`).
/// `subc_os::launch_nonce` still falls back to the `SUBC_LAUNCH_NONCE`
/// environment copy when neither is named, but any process of the same user
/// can read another's environment, so Occipital never accepts a nonce from
/// there. A missing nonce has no default either: without one the daemon would
/// not admit this process as the reserved module.
pub fn require_launch_nonce(
    read: Result<Option<LaunchNonce>, LaunchNonceError>,
) -> Result<LaunchNonce, Fatal> {
    let refuse =
        |reason: String| Fatal::new(EXIT_NONCE_UNAVAILABLE, NONCE_UNAVAILABLE_PREFIX, reason);
    match read {
        Ok(Some(nonce)) => match nonce.source() {
            LaunchNonceSource::Fd | LaunchNonceSource::Pipe => Ok(nonce),
            other => Err(refuse(format!(
                "the nonce came from source {:?}, not the daemon's descriptor or pipe; \
                 ck-occipital never reads it from the environment",
                other.as_str()
            ))),
        },
        Ok(None) => Err(refuse(format!(
            "{} is not set (nor, on Windows, {}); ck-occipital must be started by the daemon",
            subc_os::LAUNCH_NONCE_FD_ENV,
            subc_os::LAUNCH_NONCE_PIPE_ENV,
        ))),
        Err(error) => Err(refuse(error.to_string())),
    }
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Print the chat error vocabulary without opening any stores.
    Causes,
    /// Print the manifest and exit.
    Manifest,
    /// Print the crate version and embedded build commit and exit.
    Version,
    /// Decode one video key frame and exit.
    DecodeFrame,
    /// Print how the program is started and exit.
    Help,
    /// Check Chat Views' data on disk for `ck doctor` and exit
    /// (`crate::doctor`), with the arguments after `doctor`.
    Doctor,
    /// Check that the daemon made this start, and serve. The SDK reads
    /// `--subc <file>` itself.
    Serve,
    /// Refuse this argument by name and exit, doing nothing else.
    Unexpected(String),
}

/// Only `--causes`, `--manifest`, `--version`, `--decode-frame`, `--help` or `-h` on its
/// own, or `doctor` first, runs without proof that the daemon started it.
/// `--subc <file>` is a start that must have that proof
/// ([`require_daemon_start`]); any other argument is refused by name, and the
/// process stops without serving, so a mistyped command can never serve
/// without the check.
pub fn mode(args: &[String]) -> Mode {
    match args {
        [first, ..] if first == "doctor" => Mode::Doctor,
        [flag] if flag == "--manifest" => Mode::Manifest,
        [flag] if flag == "--causes" => Mode::Causes,
        [flag] if flag == "--version" => Mode::Version,
        [flag] if flag == crate::media::DECODE_FRAME_FLAG => Mode::DecodeFrame,
        [flag] if flag == "--help" || flag == "-h" => Mode::Help,
        _ => unexpected(args).map_or(Mode::Serve, Mode::Unexpected),
    }
}

/// The first argument a serving start doesn't take: anything but `--subc`
/// with its file, or `--subc=<file>`. A probe flag beside them is one too.
fn unexpected(args: &[String]) -> Option<String> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--subc" {
            args.next();
        } else if !arg.starts_with("--subc=") {
            return Some(arg.clone());
        }
    }
    None
}

/// What `--help` prints. The daemon starts the module; a person runs it only
/// to ask what it is.
pub const USAGE: &str = "\
ck-occipital: Chat Views (Occipital), the CortexKit module the apps read chats through.
The daemon starts it; it isn't run by hand.

usage:
  ck-occipital --subc <connection-file>   serve the daemon's connection (the daemon passes this)
  ck-occipital --version                  print the version and build commit
  ck-occipital --manifest                 print the module manifest as JSON
  ck-occipital --causes                   print the list of chat error causes as JSON
  ck-occipital --help, -h                 print this help
  ck-occipital doctor ...                 check Chat Views' data for `ck doctor` (doctor --help)

ck-occipital --decode-frame is for the module's own use: it decodes one video frame.
";

/// A machine reader needs the entire document, even if it closes the pipe.
fn required_output(bytes: &[u8]) -> ExitCode {
    match cortexkit_cli_output::write_all(bytes) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => Fatal::new(
            EXIT_SERVE_FAILURE,
            "ck-occipital: cannot write output:",
            error,
        )
        .report(),
    }
}

/// Print the manifest for `--manifest`.
pub fn print_manifest() -> ExitCode {
    match crate::manifest::manifest_json() {
        Ok(mut json) => {
            json.push('\n');
            required_output(json.as_bytes())
        }
        Err(error) => Fatal::new(EXIT_SERVE_FAILURE, "ck-occipital:", error).report(),
    }
}

/// The whole process: safe probes first, then the nonce, then serving.
pub fn run(args: &[String]) -> ExitCode {
    match mode(args) {
        // Before logging or anything else, as `doctor/v1` requires: the
        // helper takes over stdout for its document.
        Mode::Doctor => return crate::doctor::run(&args[1..]),
        Mode::Unexpected(argument) => {
            return Fatal::new(
                EXIT_UNEXPECTED_ARGUMENT,
                "ck-occipital:",
                format!("unexpected argument {argument:?}\nRun 'ck-occipital --help' for usage."),
            )
            .report();
        }
        Mode::Manifest => return print_manifest(),
        Mode::Causes => return required_output(crate::causes::LIST.as_bytes()),
        Mode::Version => {
            cortexkit_cli_output::outln!(
                "ck-occipital {} {}",
                env!("CARGO_PKG_VERSION"),
                crate::manifest::BUILD_GIT_SHA
            );
            return ExitCode::SUCCESS;
        }
        Mode::DecodeFrame => return crate::media::serve_decode_frame(),
        Mode::Help => {
            cortexkit_cli_output::out!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Mode::Serve => {}
    }
    // The daemon client proves this module's identity on its own connections,
    // from the registration channel or else this same cached nonce, so both are
    // only checked here, never passed on. Reading the nonce also closes its
    // descriptor, so it is read under a channel, too.
    let started = require_daemon_start(
        registration_channel::supervised(),
        registration_channel::registration_refusal(),
        subc_os::launch_nonce(),
    );
    if let Err(fatal) = started {
        return fatal.report();
    }
    // The fleet log, installed before anything that logs. A start the daemon
    // did not make (no `SUBC_MODULE_ID`) serves without it rather than refusing.
    if let Err(error) = cortexkit_log::init_from_env_with_crates(log_crates()) {
        cortexkit_cli_output::errln!("ck-occipital: fleet log unavailable: {error}");
    }
    let Some(connection_file) = connection_file(args) else {
        return Fatal::new(
            EXIT_SERVE_FAILURE,
            "ck-occipital:",
            "missing required --subc <connection-file> argument",
        )
        .report();
    };
    // The app reader calls the runners and Entorhinal as this module, so they
    // see `reserved:occipital` rather than a plain caller.
    let consumer = crate::serve::Consumer { connection_file };
    match crate::serve::run(consumer) {
        Ok(()) => ExitCode::SUCCESS,
        Err(fatal) => fatal.report(),
    }
}

/// The crates whose events the log names `occipital`, and how loud the others
/// may be. Any other crate is named `occipital.dep.<crate>` and capped at WARN.
/// The NATS client logs every reconnect at INFO, about one every ten minutes
/// as the bus credential is renewed. The bus client reports a lost and
/// restored link itself, once each, so those lines would only repeat it. Its
/// connector's per-retry ERROR lines during a bus outage are hidden by
/// cortexkit-log itself.
pub(crate) fn log_crates() -> cortexkit_log::Crates {
    cortexkit_log::Crates::new()
        .own([
            "ck_occipital",
            "occipital_module",
            "occipital_app_reader",
            "occipital_files",
            "cortexkit_occipital_lang",
            "cortexkit_occipital_registry",
            "cortexkit_occipital_refs",
        ])
        .ceiling("async_nats", cortexkit_log::LevelFilter::WARN)
}

/// The daemon's connection file, from `--subc <file>` or `--subc=<file>`, as
/// the SDK reads it to serve.
pub fn connection_file(args: &[String]) -> Option<std::path::PathBuf> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--subc" {
            return args.next().filter(|path| !path.is_empty()).map(Into::into);
        }
        if let Some(path) = arg.strip_prefix("--subc=").filter(|path| !path.is_empty()) {
            return Some(path.into());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    mod log_policy {
        use cortexkit_log::{Config, LogLayer};
        use tracing::{Event, Level, Metadata};
        use tracing_core::{callsite::DefaultCallsite, field::FieldSet, metadata::Kind};
        use tracing_subscriber::{layer::SubscriberExt, Layer, Registry};

        /// An event's static metadata, as a crate's `tracing` call would
        /// register it from `module_path`.
        macro_rules! event {
            ($level:ident, $module_path:literal) => {{
                static CALLSITE: DefaultCallsite = DefaultCallsite::new(&METADATA);
                static METADATA: Metadata<'static> = Metadata::new(
                    "test event",
                    $module_path,
                    Level::$level,
                    None,
                    None,
                    Some($module_path),
                    FieldSet::new(&[], tracing_core::identify_callsite!(&CALLSITE)),
                    Kind::EVENT,
                );
                &METADATA
            }};
        }

        /// The NATS client's reconnect lines are dropped, and its other
        /// warnings, the module's own lines and other crates' warnings are
        /// kept, each under its logger name.
        #[test]
        fn the_log_drops_the_nats_client_s_reconnect_lines() {
            let dir = tempfile::tempdir().unwrap();
            let mut config = Config::in_dir(crate::MODULE_ID, dir.path());
            config.spec = Some("info".to_owned());
            let (layer, handle) = cortexkit_log::layer(config).unwrap();
            let layer = layer.with_crates(super::log_crates());
            // The NATS client's `event: connected` and friends, then its
            // connector's `connected successfully` and its per-retry ERROR.
            let dropped = [
                event!(INFO, "async_nats"),
                event!(INFO, "async_nats::connector"),
                event!(ERROR, "async_nats::connector"),
            ];
            let kept = [
                event!(WARN, "async_nats::client"),
                event!(INFO, "occipital_module::bus"),
                event!(INFO, "occipital_app_reader::display"),
                event!(WARN, "subc_client_rs::consumer"),
            ];
            for metadata in dropped {
                assert!(
                    <LogLayer as Layer<Registry>>::register_callsite(&layer, metadata).is_never(),
                    "{} at {} must be dropped",
                    metadata.target(),
                    metadata.level()
                );
            }
            let dispatch = tracing::Dispatch::new(Registry::default().with(layer));
            for metadata in dropped.into_iter().chain(kept) {
                // Past the callsite filter, so the write path's check is tested too.
                dispatch.event(&Event::new(metadata, &metadata.fields().value_set(&[])));
            }
            let written = std::fs::read_to_string(handle.path()).unwrap();
            let loggers: Vec<&str> = written
                .lines()
                .map(|line| line.split_whitespace().nth(2).unwrap())
                .collect();
            assert_eq!(
                loggers,
                [
                    "occipital.dep.async-nats:",
                    "occipital:",
                    "occipital:",
                    "occipital.dep.subc-client-rs:",
                ],
                "{written}"
            );
        }
    }

    /// No call or watch this module makes names a consumer identity. Under the
    /// daemon's registration channel every connection is bound to this module
    /// by a claim, and the daemon client refuses a call that names one
    /// ("consumer identity conflicts with connection binding"). The test
    /// harness's connections aren't claim-bound, so only this check stops one
    /// from coming back.
    #[test]
    fn no_call_names_a_consumer_identity() {
        fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    if name != "tests" {
                        walk(&path, found);
                    }
                } else if name.ends_with(".rs") && name != "tests.rs" {
                    let text = std::fs::read_to_string(&path).unwrap();
                    // Production code ends where its test module starts.
                    let shipped = text.split("#[cfg(test)]").next().unwrap_or_default();
                    if shipped.contains("consumer_identity") {
                        found.push(path.display().to_string());
                    }
                }
            }
        }
        let mut found = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        assert!(found.is_empty(), "{found:?}");
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_connection_file_is_read_as_the_sdk_reads_it() {
        assert_eq!(
            connection_file(&args(&["--subc", "/run/c.json"])),
            Some("/run/c.json".into())
        );
        assert_eq!(
            connection_file(&args(&["x", "--subc=/run/c.json"])),
            Some("/run/c.json".into())
        );
        for missing in [
            &[][..],
            &["--subc"][..],
            &["--subc="][..],
            &["--subc", ""][..],
        ] {
            assert_eq!(connection_file(&args(missing)), None, "{missing:?}");
        }
    }

    #[test]
    fn only_lone_probe_flags_skip_the_nonce() {
        assert_eq!(mode(&args(&["--manifest"])), Mode::Manifest);
        assert_eq!(mode(&args(&["--version"])), Mode::Version);
        assert_eq!(mode(&args(&["--decode-frame"])), Mode::DecodeFrame);
        assert_eq!(mode(&args(&["--help"])), Mode::Help);
        assert_eq!(mode(&args(&["-h"])), Mode::Help);
        for start in [
            &[][..],
            &["--subc"][..],
            &["--subc", "/x"][..],
            &["--subc=/x"][..],
        ] {
            assert_eq!(mode(&args(start)), Mode::Serve, "{start:?}");
        }
        // Anything else names its first argument a start doesn't take.
        for (other, named) in [
            (&["--manifest", "--subc", "/x"][..], "--manifest"),
            (&["--subc", "/x", "--manifest"][..], "--manifest"),
            (&["--manifest="][..], "--manifest="),
            (&["--version", "--subc", "/x"][..], "--version"),
            (&["--subc", "/x", "--version"][..], "--version"),
            (&["--version="][..], "--version="),
            (&["--decode-frame", "--subc", "/x"][..], "--decode-frame"),
            (&["--subc", "/x", "--decode-frame"][..], "--decode-frame"),
            (&["--help", "--subc", "/x"][..], "--help"),
            (&["--subc", "/x", "-h"][..], "-h"),
            (&["--bogus"][..], "--bogus"),
            (&["serve"][..], "serve"),
            (&["--subc", "/x", "/y"][..], "/y"),
        ] {
            assert_eq!(
                mode(&args(other)),
                Mode::Unexpected(named.to_owned()),
                "{other:?}"
            );
        }
    }

    fn pinned(path: &str) -> String {
        let full = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pinned")
            .join(path);
        std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{}: {e}", full.display()))
    }

    /// The error variants the pinned subc-os excerpt declares.
    fn pinned_error_variants() -> Vec<String> {
        pinned("subc-os-0.1.19/launch_nonce.rs.L99-L138.excerpt")
            .lines()
            .filter_map(|line| {
                let name = line.strip_prefix("    ")?;
                let end = name.find([',', ' ', '{'])?;
                let name = &name[..end];
                name.starts_with(|c: char| c.is_ascii_uppercase())
                    .then(|| name.to_owned())
            })
            .collect()
    }

    #[test]
    fn the_gate_is_typed_against_the_pinned_launch_nonce_signature() {
        let excerpt = pinned("subc-os-0.1.19/launch_nonce.rs.L223-L280.excerpt");
        assert!(excerpt
            .contains("pub fn launch_nonce() -> Result<Option<LaunchNonce>, LaunchNonceError> {"));
        // The accessor falls back to the environment copy when no descriptor
        // is named, which is why the gate checks the nonce's source.
        assert!(excerpt.contains("Ok(environment_nonce(lookup(LAUNCH_NONCE_ENV)))"));
        let _: fn() -> Result<Option<LaunchNonce>, LaunchNonceError> = subc_os::launch_nonce;
        let contract = pinned("subconscious-7a6be091/launch-nonce.md.L66-L99.excerpt");
        assert!(contract.contains(
            "`subc_os::launch_nonce() -> Result<Option<LaunchNonce>, LaunchNonceError>`"
        ));
    }

    #[test]
    fn the_handoff_error_test_covers_every_pinned_variant() {
        let variants = pinned_error_variants();
        assert_eq!(
            variants,
            [
                "Malformed",
                "NotOpen",
                "NotAPipe",
                "WrongPipe",
                "Empty",
                "Unreadable",
                "NotUtf8",
                "PipeNotOpen",
                "PipeEmpty",
                "PipeUnreadable",
                "PipeNotUtf8",
            ]
        );
    }

    #[test]
    fn no_named_handoff_is_refused_with_exit_2() {
        let fatal = require_launch_nonce(Ok(None)).unwrap_err();
        assert_eq!(fatal.code, 2);
        assert!(
            fatal.line.starts_with(NONCE_UNAVAILABLE_PREFIX),
            "{}",
            fatal.line
        );
        assert!(
            fatal.line.contains("SUBC_LAUNCH_NONCE_FD"),
            "{}",
            fatal.line
        );
    }

    /// A daemon that protects its settings hands over a channel and no nonce,
    /// or one whose descriptor can't be read any more.
    #[test]
    fn a_registration_channel_is_proof_enough() {
        let unreadable = Err(LaunchNonceError::NotOpen { fd: 3, errno: 9 });
        for nonce in [Ok(None), unreadable] {
            assert_eq!(require_daemon_start(true, None, nonce.clone()), Ok(()));
            let fatal = require_daemon_start(false, None, nonce.clone()).unwrap_err();
            assert_eq!(fatal, require_launch_nonce(nonce).unwrap_err());
        }
        // A channel that isn't the daemon's proves nothing, and the line says so.
        let refusal = Some(RegistrationRefusal::WrongPeer);
        let fatal = require_daemon_start(false, refusal, Ok(None)).unwrap_err();
        assert_eq!(fatal.code, EXIT_NONCE_UNAVAILABLE);
        assert!(
            fatal.line.starts_with(NONCE_UNAVAILABLE_PREFIX)
                && fatal
                    .line
                    .ends_with("registration peer is not the expected process"),
            "{}",
            fatal.line
        );
    }

    #[test]
    fn every_named_handoff_error_is_refused_with_exit_2() {
        for error in [
            LaunchNonceError::Malformed { value: "3".into() },
            LaunchNonceError::NotOpen { fd: 3, errno: 9 },
            LaunchNonceError::NotAPipe { fd: 3 },
            LaunchNonceError::WrongPipe {
                fd: 3,
                expected_inode: 1,
                found_inode: 2,
            },
            LaunchNonceError::Empty { fd: 3 },
            LaunchNonceError::Unreadable { fd: 3, errno: None },
            LaunchNonceError::NotUtf8 { fd: 3 },
            LaunchNonceError::PipeNotOpen { errno: 2 },
            LaunchNonceError::PipeEmpty,
            LaunchNonceError::PipeUnreadable { errno: None },
            LaunchNonceError::PipeNotUtf8,
        ] {
            let expected = format!("{NONCE_UNAVAILABLE_PREFIX} {error}");
            let fatal = require_launch_nonce(Err(error)).unwrap_err();
            assert_eq!(fatal.code, EXIT_NONCE_UNAVAILABLE);
            assert_eq!(fatal.line, expected);
        }
    }
}
