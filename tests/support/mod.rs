//! Run notebook scenarios with the test-only owner. Keep production denials
//! in authorization.rs on CARGO_BIN_EXE_weave. Never set a production override.
use std::{path::PathBuf, process::Command, sync::OnceLock};
pub fn authorized() -> Command {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    let exe = EXE.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "test",
                "--offline",
                "--locked",
                "--no-run",
                "--test",
                "notebook_fixture",
                "--message-format=json",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .find_map(|line| {
                let message: serde_json::Value = serde_json::from_str(line).ok()?;
                if message["target"]["name"] != "notebook_fixture" {
                    return None;
                }
                Some(PathBuf::from(message["executable"].as_str()?))
            })
            .expect("missing Cargo test executable")
    });
    Command::new(exe)
}
