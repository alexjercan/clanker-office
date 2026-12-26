//! The scripts of the browser extension. Node.js runs them without a browser.

#![cfg(unix)]

use std::process::Command;

#[test]
fn the_scripts_of_the_extension_work() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/extension.mjs");
    let done = Command::new("node")
        .args(["--test", script])
        .output()
        .expect("the ci shell has Node.js");
    let text = String::from_utf8_lossy(&done.stdout);
    assert!(done.status.success(), "{text}");
}
