//! `ck-occipital doctor` against `doctor/v1`: the shipped entry point run as
//! `ck doctor` runs it, the conformance kit's rules, and the log-template
//! manifest kept current. It is its own harness, since the kit runs this
//! binary as the module program.

use cortexkit_doctor::{runner, Mode};
use cortexkit_doctor_conformance::{Adapter, Outcome};
use cortexkit_store::{Isolation, StorageBackend, StorageDescriptor};
use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

fn main() -> ExitCode {
    let argument = std::env::args_os().nth(1);
    match argument.as_deref().and_then(std::ffi::OsStr::to_str) {
        // The kit runs this binary as the module program: serve the entry the
        // shipped `main` serves.
        Some("doctor") => {
            let args: Vec<String> = std::env::args_os()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            return occipital_module::startup::run(&args);
        }
        Some("--check") => return cortexkit_log_manifest::run_cli(),
        _ => (),
    }
    the_program_reads_the_runner_s_data_home();
    println!("the_program_reads_the_runner_s_data_home ... ok");
    the_manifest_matches_the_log_calls();
    println!("the_manifest_matches_the_log_calls ... ok");
    the_conformance_rules_pass();
    println!("the_conformance_rules_pass ... ok");
    println!("test result: ok. 3 passed; 0 failed");
    ExitCode::SUCCESS
}

struct ChatViews {
    program: PathBuf,
}

impl Adapter for ChatViews {
    fn program(&self) -> &Path {
        &self.program
    }

    fn seed(&mut self, data: &Path, _: &Path) -> io::Result<()> {
        seed_stores(data).map(drop)
    }
}

/// A store that didn't open, as the kit's seed error.
fn opened(error: occipital_module::store::OpenError) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

/// The four stores as this build leaves them once stopped, under `data`.
fn seed_stores(data: &Path) -> io::Result<PathBuf> {
    with_stores(data, |folder| folder.to_path_buf())
}

/// Opens the four stores under `data`, as serving does, for as long as `work`
/// goes on.
fn with_stores<T>(data: &Path, work: impl FnOnce(&Path) -> T) -> io::Result<T> {
    let folder = data.join("cortexkit").join("occipital");
    std::fs::create_dir_all(&folder)?;
    let descriptor = StorageDescriptor {
        module_id: "occipital".into(),
        storage_namespace: "default".into(),
        isolation: Isolation::Module,
        backend: StorageBackend::Sqlite {
            path: folder.join("store.db").to_string_lossy().into_owned(),
        },
    };
    let _store = occipital_module::store::open(&descriptor).map_err(opened)?;
    let _display = occipital_module::display::store::DisplayStore::open(&descriptor, &folder)
        .map_err(opened)?;
    let _notices =
        occipital_module::notices::NoticeStore::open(&descriptor, &folder).map_err(opened)?;
    Ok(work(&folder))
}

/// `ck doctor` passes only the two homes, with no `HOME`: the check finds
/// the stores under the data home it names, or reports none.
fn the_program_reads_the_runner_s_data_home() {
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data # %");
    let config = scratch.path().join("config");
    std::fs::create_dir(&config).unwrap();
    let folder = seed_stores(&data).unwrap();
    let program = env!("CARGO_BIN_EXE_ck-occipital");
    let options = runner::Options::new()
        .with_data_home(data.canonicalize().unwrap())
        .with_config_home(config.canonicalize().unwrap());
    let output = runner::check(program, Mode::Full, &options).unwrap();
    assert!(output.findings().is_empty(), "{:?}", output.findings());
    // While somebody serves from the stores, none of them is read.
    let output = with_stores(&data, |_| runner::check(program, Mode::Full, &options));
    let output = output.unwrap().unwrap();
    assert_eq!(output.findings().len(), 1, "{:?}", output.findings());
    assert_eq!(output.findings()[0].id().as_str(), "store.in_use");
    std::fs::remove_file(folder.join("store.db")).unwrap();
    let output = runner::check(program, Mode::Quick, &options).unwrap();
    assert_eq!(output.findings().len(), 1);
    assert_eq!(output.findings()[0].id().as_str(), "store.missing");
}

/// Each crate that logs inside the program is read; a new one belongs here too.
fn the_manifest_matches_the_log_calls() {
    let module = env!("CARGO_MANIFEST_DIR");
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--check",
            "--crate",
            module,
            "--crate",
            &format!("{module}/../occipital-app-reader"),
            "--out",
            &format!("{module}/doctor-manifest.json"),
            "--module-id",
            "occipital",
            "--repository",
            "https://github.com/cortexkit/occipital",
            "--log-glob",
            "logs/occipital.*.log",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "regenerate with `cortexkit-log-manifest --crate crates/occipital-module \
         --crate crates/occipital-app-reader --out crates/occipital-module/doctor-manifest.json`:\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
}

/// Every rule passes but the fix rules, which a module with no fix skips.
fn the_conformance_rules_pass() {
    let results = cortexkit_doctor_conformance::run(&mut ChatViews {
        program: std::env::current_exe().unwrap(),
    });
    for result in &results {
        println!("{}: {:?}", result.name, result.outcome);
    }
    assert!(!results.is_empty());
    for result in results {
        if result.name.starts_with("fix.") {
            assert!(
                matches!(result.outcome, Outcome::Skipped { .. }),
                "{result:?}"
            );
        } else {
            assert_eq!(result.outcome, Outcome::Passed, "{}", result.name);
        }
    }
}
