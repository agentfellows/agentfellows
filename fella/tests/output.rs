//! fella's output into a pipe its reader has closed, as `fella skills list
//! | head -1` leaves it.

use std::process::{Command, Stdio};

#[test]
fn a_closed_pipe_ends_fella_quietly() {
    // The reader's end is dropped as soon as fella starts, so fella's
    // first write usually finds it closed; a run that wrote first is fine
    // too. Neither may panic.
    for _ in 0..20 {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fella"))
            .arg("help")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("fella starts");
        drop(child.stdout.take());
        let out = child.wait_with_output().expect("fella ends");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("panicked"), "fella panicked: {stderr}");
        assert!(
            matches!(out.status.code(), Some(0) | Some(141)),
            "fella ended with {:?}",
            out.status
        );
    }
}
