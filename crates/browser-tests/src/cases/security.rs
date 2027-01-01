//! Browser-process regression cases. All navigation targets and profiles
//! belong to this isolated test worker.
use crate::Test;
use crate::browser::{Mouse, PLAIN, wait};
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_F5;
use windows::Win32::UI::WindowsAndMessaging::{IDNO, IDYES};

pub fn launch(test: &Test) {
    for arguments in [
        &["--unrecognized-ferrum-switch"][..],
        &["--profile", "../escape"],
        &["--private", "--profile", "test"],
        &["--profile", "NUL"],
        &["--engine-probe", "--private"],
        &["file:///should-not-open"],
        &["ferrum://unknown"],
    ] {
        let mut child = test.command(arguments).spawn().expect("launch failed");
        let mut result = None;
        wait("invalid arguments to be refused", || {
            result = child.try_wait().unwrap();
            result.is_some()
        });
        assert_eq!(result.unwrap().code(), Some(9));
    }
    assert!(!test.root.join("Ferrum").exists());
}

pub fn unload(test: &Test) {
    let mut b = test.browser(&["--profile", "test"]);
    // The first POST result is already closed when the second vetoes shutdown.
    b.open(&test.site.url("/post"), "Posted");
    b.click("new-tab");
    b.wait_page("New tab");
    b.open(&test.site.url("/dirty-post"), "Edit page");
    b.click_page(80, 80, Mouse::Left);
    b.wait_page("Edited");
    b.close();
    b.answer(IDNO);
    b.wait_page("Edited");
    b.wait_tabs(2);
    b.click_tab("Page closed", Mouse::Left);
    b.wait_page("Page closed");
    assert_eq!(b.value("address"), "");
    b.key(VK_F5, PLAIN);
    std::thread::sleep(Duration::from_millis(400));
    b.wait_page("Page closed");
    b.click_tab("Edited", Mouse::Left);
    b.wait_page("Edited");
    b.close();
    b.answer(IDYES);
    b.wait_end();
    for target in ["/receipt", "/dirty-receipt"] {
        assert_eq!(test.site.count(target), 1);
        assert_eq!(test.site.count(&format!("POST {target}")), 1);
    }
    let state = test.state("test").expect("no saved state").to_string();
    assert!(!state.contains("/receipt") && !state.contains("/dirty-receipt"));
}

/// A fresh self-signed certificate with the correct IP identity is never
/// installed in a trust store. Only this test process ever holds its key.
// This throwaway server on loopback needs no protection from future computers.
#[allow(deprecated)]
pub fn certificate(test: &Test) {
    use rustls::pki_types::PrivatePkcs8KeyDer;
    use rustls::{ServerConfig, ServerConnection, StreamOwned};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    let key = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    let config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![key.cert.der().clone()],
                PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
            )
            .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("https://{}/protected", listener.local_addr().unwrap());
    let attempts = Arc::new(AtomicU32::new(0));
    let disclosed = Arc::new(AtomicBool::new(false));
    let seen = attempts.clone();
    let sent = disclosed.clone();
    // A worker runs exactly this case and exits afterwards. Bound the total
    // number of connections as well as read and write time per connection.
    std::thread::spawn(move || {
        for socket in listener.incoming().take(8).flatten() {
            let _ = socket.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = socket.set_write_timeout(Some(Duration::from_secs(5)));
            let connection = ServerConnection::new(config.clone()).unwrap();
            let mut stream = StreamOwned::new(connection, socket);
            if stream.read(&mut [0u8; 1]).is_ok_and(|amount| amount > 0) {
                sent.store(true, Ordering::Release);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                );
            }
            seen.fetch_add(1, Ordering::AcqRel);
        }
    });
    let b = test.browser(&["--profile", "test"]);
    b.open(&address, "Page unavailable");
    wait("certificate rejection", || {
        b.elements()
            .iter()
            .any(|e| e.name.contains("certificate could not be verified"))
    });
    wait("a terminated handshake", || {
        attempts.load(Ordering::Acquire) > 0
    });
    assert!(
        !b.elements()
            .iter()
            .any(|e| e.name == "Open without encryption")
    );
    b.stop();
    assert!(
        !disclosed.load(Ordering::Acquire),
        "the browser sent HTTP through an untrusted connection"
    );
}
