//! What Windows shows a person of the finished program: its name, version and
//! icon. Without them it runs as before, so only this notices that they're gone.
#![cfg(windows)]

use cortexkit_windows_program_info::{check_program, module_name, Program};

#[test]
fn windows_shows_the_program_s_name_version_and_icon() {
    check_program(
        env!("CARGO_BIN_EXE_ck-occipital").as_ref(),
        &Program {
            file: "ck-occipital",
            description: module_name("occipital"),
            version: env!("CARGO_PKG_VERSION"),
        },
    )
    .unwrap_or_else(|wrong| panic!("{wrong}"));
}
