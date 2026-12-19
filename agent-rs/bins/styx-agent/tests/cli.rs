use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_styx-agent"))
}

#[test]
fn version_flag() {
    let o = bin().arg("--version").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout), "styx-agent 0.1.0\n");
}

#[test]
fn unknown_command_exits_2() {
    let o = bin().arg("bogus").output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&o.stderr)
            .contains("Unknown command: bogus (expected run|status|update)")
            || String::from_utf8_lossy(&o.stdout)
                .contains("Unknown command: bogus (expected run|status|update)")
    );
}
