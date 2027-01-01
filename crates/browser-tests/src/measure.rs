//! Repeatable measurements, separate from the tests. They run one after the other and
//! print the median and the range of every value. Use a release build for real numbers.
use crate::browser::{Browser, CTRL, wait};
use crate::site::Site;
use crate::{Case, Test, process};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_T;

pub const ALL: &[Case] = &[
    ("start", start),
    ("pages", pages),
    ("open", open),
    ("speed", speed),
];

const STARTS: usize = 7;
const ROUNDS: usize = 3;

fn report(test: &Test, name: &str, unit: &str, mut values: Vec<f64>) {
    if values.is_empty() {
        test.note(&format!("{name:<34} no value"));
        return;
    }
    values.sort_unstable_by(f64::total_cmp);
    test.note(&format!(
        "{name:<34} {:>7.1} {unit}  ({:.1} to {:.1}, n={})",
        values[values.len() / 2],
        values[0],
        values[values.len() - 1],
        values.len()
    ));
}

/// Files of the browser are in the cache of Windows after the first start, which is not
/// counted. A start after a reboot takes longer.
fn start(test: &Test) {
    let url = test.site.url("/start");
    let run = |profile: &str| {
        // A saved tab would show the title of an earlier run.
        let title = format!("Start {}", test.site.count("/start") + 1);
        let (browser, times) = Browser::start_timed(test, &["--profile", profile, &url], &title);
        browser.stop();
        times
    };
    test.browser(&["--profile", "warm"]).stop();
    let mut times = [const { Vec::new() }; 3];
    for i in 0..STARTS {
        let fresh = format!("fresh{i}");
        let seen = [run(&fresh), run("warm")];
        for (list, i) in times.iter_mut().zip(0..) {
            list.push(seen.map(|s| s[i]));
        }
    }
    for (which, profile) in ["new profile", "used profile"].iter().enumerate() {
        for (list, what) in times.iter().zip(["window", "shell painted", "page loaded"]) {
            let values = list.iter().map(|v| v[which]).collect();
            report(test, &format!("{profile}: {what}"), "ms", values);
        }
    }
}

/// Private memory and process count after everything became quiet.
fn cost(b: &Browser) -> (f64, f64) {
    std::thread::sleep(Duration::from_millis(1500));
    let mut samples: Vec<_> = (0..3)
        .map(|_| {
            std::thread::sleep(Duration::from_millis(150));
            let ids = process::tree(b.id());
            (process::private_bytes(&ids), ids.len())
        })
        .collect();
    samples.sort_unstable();
    (samples[1].0 as f64 / 1024.0 / 1024.0, samples[1].1 as f64)
}

fn pages(test: &Test) {
    // Different websites, so that no two pages may share a renderer.
    let sites: Vec<Site> = (1..=10).map(|n| Site::at(n).expect("no server")).collect();
    let steps = [0, 1, 5, 10];
    let mut costs = steps.map(|_| (Vec::new(), Vec::new()));
    let mut kinds: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let (mut switched, mut painted) = (Vec::new(), Vec::new());
    for round in 0..ROUNDS {
        let b = test.browser(&["--profile", &format!("round{round}")]);
        let mut open = 0;
        for (count, (memory, processes)) in steps.iter().zip(&mut costs) {
            while open < *count {
                if open > 0 {
                    b.key(VK_T, CTRL);
                    b.wait_page("New tab");
                }
                b.type_address(&sites[open].url("/work"), "Work done");
                open += 1;
            }
            let (bytes, number) = cost(&b);
            memory.push(bytes);
            processes.push(number);
        }
        for id in process::tree(b.id()) {
            let bytes = process::private_bytes(&[id]) as f64 / 1024.0 / 1024.0;
            kinds.entry(kind(id)).or_default().push(bytes);
        }
        for (digit, site) in (1..=8).zip(&sites) {
            let begin = Instant::now();
            switched.push(b.switch_timed(digit));
            let seen = begin + Duration::from_millis(400);
            // The page asks for this address after its second frame.
            while site.count("/seen") <= round && Instant::now() < seen {
                std::thread::sleep(Duration::from_millis(1));
            }
            if site.count("/seen") > round {
                painted.push(begin.elapsed().as_secs_f64() * 1000.0);
            }
        }
        b.stop();
    }
    for (count, (memory, processes)) in steps.iter().zip(costs) {
        report(
            test,
            &format!("{count} pages: private memory"),
            "MiB",
            memory,
        );
        report(test, &format!("{count} pages: processes"), "", processes);
    }
    for (kind, bytes) in kinds {
        report(test, &format!("10 pages: one {kind}"), "MiB", bytes);
    }
    report(test, "tab switch: page window visible", "ms", switched);
    report(test, "tab switch: page drew two frames", "ms", painted);
}

/// The type of a Chromium process, from its own command line.
fn kind(id: u32) -> String {
    let line = process::command_line(id).unwrap_or_default();
    let value = |name: &str| {
        line.split_whitespace()
            .find_map(|word| word.strip_prefix(name))
            .map(|v| v.rsplit('.').next().unwrap_or(v).to_owned())
    };
    value("--utility-sub-type=")
        .or_else(|| value("--type="))
        .unwrap_or_else(|| "browser".into())
}

/// Time of a processor-bound script, which memory options must not slow down.
fn speed(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    let mut times = Vec::new();
    for _ in 0..9 {
        b.type_address(&test.site.url("/one"), "First rendered");
        b.type_address(&test.site.url("/speed"), "Loading");
        let mut time: Option<f64> = None;
        wait("the result", || {
            let title = b.title();
            time = title
                .strip_prefix("Speed ")
                .and_then(|t| t.split(' ').next()?.parse().ok());
            time.is_some()
        });
        times.extend(time);
    }
    report(test, "script", "ms", times);
    b.stop();
}

/// Time from Enter in a new tab until the title of a website that has no renderer yet.
fn open(test: &Test) {
    let sites: Vec<Site> = (1..=12).map(|n| Site::at(n).expect("no server")).collect();
    let b = test.browser(&["--profile", "test"]);
    let mut times = Vec::new();
    for site in &sites {
        b.key(VK_T, CTRL);
        b.wait_page("New tab");
        // As long as it takes to type an address, a renderer could be prepared.
        std::thread::sleep(Duration::from_millis(1200));
        times.push(b.type_address(&site.url("/two"), "Second rendered"));
    }
    // The first page also waits for services that start with it.
    report(test, "first page", "ms", times[..1].to_vec());
    report(test, "page in a new tab", "ms", times[1..].to_vec());
    b.stop();
}
