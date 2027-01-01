//! Chromium itself: it starts, renders and keeps its renderers locked up.
use crate::browser::wait;
use crate::{Test, process};

/// Switches that would weaken the browser. None may ever reach a child process.
const UNSAFE: &[&str] = &[
    "--no-sandbox",
    "--disable-web-security",
    "--disable-site-isolation-trials",
    "--single-process",
    "--ignore-certificate-errors",
    "--remote-debugging-port",
    "--remote-debugging-pipe",
    "--disable-gpu-sandbox",
    "--ignore-certificate-errors-spki-list",
    "--allow-running-insecure-content",
    "--allow-insecure-localhost",
    "--disable-site-isolation",
];

#[track_caller]
pub fn check_sandbox(test: &Test, browser: u32) {
    let (mut renderers, mut children) = (0, 0);
    for id in process::tree(browser) {
        if id == browser {
            continue;
        }
        children += 1;
        let Ok(line) = process::command_line(id) else {
            continue;
        };
        for word in line.split_whitespace() {
            let name = word.trim_matches('"').split('=').next().unwrap_or("");
            assert!(!UNSAFE.contains(&name), "a child process runs with {name}");
        }
        if line.split_whitespace().any(|w| w == "--type=renderer") {
            renderers += 1;
            let level = process::sandbox(id).expect("the renderer cannot be inspected");
            // Untrusted or low integrity, with a restricted token.
            assert!(
                matches!(level, Some(0 | 0x1000)),
                "a renderer is not locked up: {level:x?}"
            );
        }
    }
    assert!(renderers > 0, "there is no renderer");
    test.note(&format!(
        "{renderers} locked up renderers among {children} child processes"
    ));
}

/// Renders a page without a window and without a network, then closes.
pub fn probe(test: &Test) {
    let mut process = test
        .command(&["--engine-probe"])
        .spawn()
        .expect("the probe did not start");
    wait("a renderer of the probe", || {
        assert!(
            matches!(process.try_wait(), Ok(None)),
            "the probe ended early"
        );
        process::tree(process.id())
            .into_iter()
            .any(|id| process::command_line(id).is_ok_and(|line| line.contains("--type=renderer")))
    });
    check_sandbox(test, process.id());
    let mut status = None;
    wait("the end of the probe", || {
        status = process.try_wait().ok().flatten();
        status.is_some()
    });
    assert!(status.is_some_and(|s| s.success()), "the probe failed");
}

pub fn sandbox(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    // Load a second site in the subframe. Token inspection alone does not
    // attribute renderer PIDs to individual frames.
    b.open(&test.site.url("/frame"), "Subframe loaded");
    check_sandbox(test, b.id());
    b.stop();
}
