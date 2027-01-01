//! What Ferrum keeps from websites and from the network.
use crate::Test;
use crate::browser::{Browser, CTRL, PLAIN, wait};
use std::io::Read;
use std::net::TcpListener;
use std::sync::mpsc::channel;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn flip(b: &Browser, name: &str) {
    b.open("ferrum://settings", "Settings");
    b.write("search", name);
    b.flip(name);
}

fn shield_says(b: &Browser, text: &str) {
    let name = format!("Site protection, {text}");
    wait(&name, || b.find("shield").is_some_and(|e| e.name == name));
}

/// The page asks for a listed tracker on a port that Chromium itself never connects to.
/// So nothing leaves this computer, whether Ferrum refuses the request or not.
pub fn shield(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/one"), "First rendered");
    shield_says(&b, "No trackers blocked");
    b.open(&test.site.url("/tracked"), "Tracked 3");
    shield_says(&b, "3 tracker requests blocked");
    b.click("shield");
    b.need_named("Turn off for 127.0.0.1");
    test.picture(&b, "shield");
    b.click_named("Turn off for 127.0.0.1");
    shield_says(&b, "Protection is off for this site");
    b.key(VK_F5, PLAIN);
    wait("the page again", || test.site.count("/tracked") > 1);
    b.wait_page("Tracked 3");
    shield_says(&b, "Protection is off for this site");
    b.stop();

    // The exception is kept, and ends with one click too.
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/tracked"), "Tracked 3");
    shield_says(&b, "Protection is off for this site");
    b.click("shield");
    b.click_named("Protect again on 127.0.0.1");
    shield_says(&b, "3 tracker requests blocked");

    // One site loses its data, the other keeps it.
    let other = test.site.origin.replace("127.0.0.1", "localhost");
    b.open(&format!("{other}/store"), "Stored");
    b.open(&test.site.url("/store"), "Stored");
    b.click("shield");
    b.click_named("Clear cookies and data of this site");
    b.need_named("Cleared 1 cookie and the data of 1 site.");
    b.open(&test.site.url("/look"), "Found nothing");
    b.go(&format!("{other}/look"));
    wait("the data of the other site", || {
        b.title().starts_with("Found cookie local database")
    });
    flip(&b, "Block trackers");
    b.open(&test.site.url("/tracked"), "Tracked 3");
    shield_says(&b, "Trackers are not blocked");
    b.stop();
}

/// A page of 127.0.0.1 shows one of localhost, which is a different site.
pub fn cookies(test: &Test) {
    let framed = test.site.url("/framed");
    let b = test.browser(&["--profile", "test"]);
    b.open(&framed, "Third refused");
    b.click("shield");
    b.click_named("Turn off for 127.0.0.1");
    shield_says(&b, "Protection is off for this site");
    b.open(&framed, "Third kept");
    b.click("shield");
    b.click_named("Protect again on 127.0.0.1");
    b.open(&framed, "Third refused");
    flip(&b, "Block third-party cookies");
    b.open(&framed, "Third kept");
    b.stop();
}

pub fn signal(test: &Test) {
    let page = test.site.url("/signal");
    let b = test.browser(&["--profile", "test"]);
    b.open(&page, "Signal true");
    assert_eq!(test.site.count("signal /signal"), 1);
    flip(&b, "Ask sites not to sell data");
    b.stop();
    let b = test.browser(&["--profile", "test"]);
    b.open(&page, "Signal off");
    assert_eq!(test.site.count("signal /signal"), 1);
    b.stop();
}

/// The field hides the scheme until it has the keyboard.
#[track_caller]
fn full_address(b: &Browser, url: &str) {
    b.key(VK_L, CTRL);
    wait(url, || b.value("address") == url);
}

/// Windows refuses connections to the broadcast address at once.
pub fn https(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open("http://255.255.255.255/a", "Page unavailable");
    full_address(&b, "https://255.255.255.255/a");
    b.need_named("Open without encryption");
    test.picture(&b, "unencrypted");
    b.click_named("Open without encryption");
    let offered = || {
        let list = b.elements();
        list.iter().any(|e| e.name == "Open without encryption")
    };
    wait("no further offer", || !offered());
    b.wait_page("Page unavailable");
    full_address(&b, "http://255.255.255.255/a");
    // The consent is for this site until Ferrum closes.
    b.open("255.255.255.255/b", "Page unavailable");
    full_address(&b, "http://255.255.255.255/b");
    // This computer needs no encryption.
    b.open(&test.site.url("/one"), "First rendered");
    b.stop();

    let b = test.browser(&["--profile", "test"]);
    flip(&b, "Encrypted connections first");
    b.open("http://255.255.255.255/a", "Page unavailable");
    full_address(&b, "http://255.255.255.255/a");
    b.stop();
}

/// Lookups reach the chosen server, encrypted, and no site opens without it.
pub fn dns(test: &Test) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("https://{}/dns-query", listener.local_addr().unwrap());
    let (send, first) = channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut byte = [0];
            if stream.read_exact(&mut byte).is_ok() && send.send(byte[0]).is_err() {
                return;
            }
        }
    });
    let b = test.browser(&["--profile", "test"]);
    b.open("ferrum://settings", "Settings");
    b.write("search", "Secure DNS");
    b.click_named("Your own");
    b.write("form.address", "http://127.0.0.1/");
    b.click_named("Save");
    b.need_named("Enter an address that starts with https.");
    b.write("form.address", &server);
    b.click_named("Save");
    wait("the saved server", || {
        test.state("test")
            .is_some_and(|s| s["dns_template"] == server.as_str())
    });
    let asked = || {
        b.open("http://ferrum.example/", "Page unavailable");
        first.recv_timeout(Duration::from_secs(5))
    };
    assert_eq!(asked(), Ok(0x16), "no TLS handshake arrived");
    b.stop();
}
