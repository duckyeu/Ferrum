#![cfg(windows)]
use ferrum_contract::Reading::{Measured, Unavailable};
use ferrum_resources::Sampler;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
};

fn start(depth: u8) -> Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper", "--nocapture"])
        .env("FERRUM_TEST_DEPTH", depth.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("ready!") {
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
    }
    child.stdout = Some(reader.into_inner());
    child
}

#[test]
fn helper() {
    let Ok(depth) = std::env::var("FERRUM_TEST_DEPTH") else {
        return;
    };
    let nested = (depth == "2").then(|| start(1));
    println!("ready!");
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_to_end(&mut vec![]).unwrap();
    if let Some(mut child) = nested {
        assert!(child.wait().unwrap().success())
    }
}

#[test]
fn live_tree() {
    let mut s = Sampler::new();
    let first = s.sample();
    assert_eq!(first.cpu_percent, Unavailable);
    assert_eq!(first.process_count, Measured(1));
    assert!(matches!(first.system_total_bytes,Measured(n) if n>0));
    assert!(matches!(first.system_available_bytes, Measured(_)));
    let mut child = start(2);
    let joined = s.sample();
    assert_eq!(joined.process_count, Measured(3));
    assert_eq!(joined.cpu_percent, Unavailable);
    std::thread::sleep(std::time::Duration::from_millis(250));
    let stable = s.sample();
    println!("{stable:?}");
    assert!(matches!(stable.cpu_percent,Measured(n) if (0.0..=100.0).contains(&n)));
    assert!(matches!(stable.private_bytes,Measured(n) if n>0));
    assert!(matches!(stable.working_set_bytes,Measured(n) if n>0));
    assert!(stable.samples.is_empty());
    assert_eq!(stable.startup_ms, Unavailable);
    assert_eq!(stable.last_restore_ms, Unavailable);
    assert!(child.wait().unwrap().success());
    let end = s.sample();
    assert_eq!(end.process_count, Measured(1));
    assert_eq!(end.cpu_percent, Unavailable);
}
