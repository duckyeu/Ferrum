//! Questions of pages: permissions, messages, sign-in, files. And sound.
//! Nothing here uses a real camera or microphone, shows the screen or a notification.
use crate::Test;
use crate::browser::{Browser, CTRL, Mouse, PLAIN, wait};
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn no_question(b: &Browser) {
    wait("no question", || b.find("question").is_none());
}

/// Choices of a permission only count after a moment.
#[track_caller]
pub fn decide(b: &Browser, choice: &str) {
    b.need_named(choice);
    std::thread::sleep(Duration::from_millis(700));
    b.click_named(choice);
    no_question(b);
}

fn click(b: &Browser) {
    b.click_page(300, 400, Mouse::Left);
}

pub fn permissions(test: &Test) {
    let page = test.site.url("/ask");
    let other = page.replace("127.0.0.1", "localhost");
    let host = test.site.origin.trim_start_matches("http://");
    let named = format!("{host} wants to");
    let b = test.browser(&["--profile", "test"]);
    // A page of another site inside the visible one cannot ask.
    let holder = other.replace("/ask", "/holds-ask");
    b.open(&holder, "Inside denied denied");
    assert!(b.find("question").is_none());
    b.open(&page, "Now default");
    b.click("site");
    b.need_named("You allowed and blocked nothing here");
    b.key(VK_ESCAPE, PLAIN);
    click(&b);
    assert_eq!(b.need("question").name, named);
    b.need_named("Always allow");
    test.picture(&b, "permission");

    // Only with its own tab, and not answered by anything but a choice.
    b.click("new-tab");
    b.wait_page("New tab");
    no_question(&b);
    b.key(VK_1, CTRL);
    b.wait_page("Now default");
    b.need("question");
    b.click("question.close");
    no_question(&b);
    b.wait_page("Answer default");

    // For this visit: a reload still has it, another site ends it.
    click(&b);
    decide(&b, "Allow this time");
    b.wait_page("Answer granted");
    b.key(VK_F5, PLAIN);
    b.wait_page("Now granted");
    b.open(&other, "Now default");
    b.open(&page, "Now default");
    // Also a way to another site that fails.
    click(&b);
    decide(&b, "Allow this time");
    b.wait_page("Answer granted");
    b.open("http://127.0.0.1:1/", "Page unavailable");
    b.open(&page, "Now default");

    // Also if the browser ends badly.
    click(&b);
    decide(&b, "Allow this time");
    b.wait_page("Answer granted");
    b.crash();
    let b = test.browser(&["--profile", "test"]);
    b.open(&page, "Now default");

    click(&b);
    decide(&b, "Always allow");
    b.wait_page("Answer granted");
    b.click("site");
    b.need_named("Notifications: allowed. Ask again");
    test.picture(&b, "site");
    b.key(VK_ESCAPE, PLAIN);
    b.stop();
    let b = test.browser(&["--profile", "test"]);
    b.open(&page, "Now granted");

    // Chromium keeps notifications by the asking site alone, so there it has them
    // inside another page too. `embedded` shows that the page around it gains nothing.
    b.open(&holder, "Inside granted granted");
    assert!(b.find("question").is_none());
    b.open(&page, "Now granted");
    b.click("site");
    b.click_named("Notifications: allowed. Ask again");
    b.open(&page, "Now default");

    click(&b);
    decide(&b, "Block");
    b.wait_page("Answer denied");
    b.open(&page, "Now denied");
    click(&b);
    b.wait_page("Answer denied");
    assert!(b.find("question").is_none());

    // Clearing what the site stores also clears this.
    b.click("shield");
    b.click_named("Clear cookies and data of this site");
    b.need_named("Cleared 0 cookies and the data of 1 site.");
    b.open(&page, "Now default");
    click(&b);
    decide(&b, "Always allow");
    b.wait_page("Answer granted");
    b.open("ferrum://settings", "Settings");
    b.key(VK_DELETE, crate::browser::CTRL_SHIFT);
    b.need_named("Cookies and site data");
    b.click_named("Clear");
    wait("the end of the form", || {
        !b.elements()
            .iter()
            .any(|e| e.name == "Cookies and site data")
    });
    b.open(&page, "Now default");
    b.stop();
}

/// What a site may do counts for its own pages, not when it is inside another one.
pub fn embedded(test: &Test) {
    let page = test.site.url("/screens");
    let other = test.site.origin.replace("127.0.0.1", "localhost");
    let b = test.browser(&["--profile", "test"]);
    b.open(&page, "Screens prompt");
    click(&b);
    b.need("question");
    b.need_named("See and use all your screens");
    decide(&b, "Always allow");
    b.wait_page("Screens seen");
    b.open(&page, "Screens granted");
    b.open(&format!("{other}/holds-screens"), "Inside prompt");
    b.open(&format!("{other}/screens"), "Screens prompt");
    b.open(&page, "Screens granted");
    b.stop();
}

/// A private window never offers to remember, and the profile never learns of it.
pub fn private(test: &Test) {
    let page = test.site.url("/ask");
    let b = test.browser(&["--private"]);
    b.open(&page, "Now default");
    click(&b);
    b.need("question");
    assert!(b.elements().iter().all(|e| e.name != "Always allow"));
    decide(&b, "Allow this time");
    b.wait_page("Answer granted");
    b.stop();
    let b = test.browser(&["--private"]);
    b.open(&page, "Now default");
    b.stop();
}

/// Camera and screen. Without a camera Chromium itself answers that there is none.
pub fn capture(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/screen"), "Page for the screen");
    click(&b);
    b.need_named("See everything on your screen");
    assert!(b.elements().iter().all(|e| e.name != "Always allow"));
    decide(&b, "Don't allow");
    b.wait_page("Screen NotAllowedError");

    b.open(&test.site.url("/camera"), "Page for the camera");
    click(&b);
    wait("a question or an answer", || {
        b.find("question").is_some() || b.title().starts_with("Camera ")
    });
    if b.find("question").is_some() {
        b.need_named("Use your camera");
        b.need_named("Use your microphone");
        decide(&b, "Block");
        b.wait_page("Camera NotAllowedError");
        b.click("site");
        b.need_named("Camera: blocked. Ask again");
        b.need_named("Microphone: blocked. Ask again");
        b.click_named("Ask again for everything");
        b.open(&test.site.url("/camera"), "Page for the camera");
        click(&b);
        b.need("question");
        // A page that goes away takes its question along.
        b.open(&test.site.url("/one"), "First rendered");
        no_question(&b);
    } else {
        test.note("no camera or microphone here, so their question was not seen");
    }

    // A page of another site inside this one is refused, even if this one permits it.
    b.go(&test.site.url("/holds-camera"));
    wait("the refusal", || {
        let title = b.title();
        title.starts_with("Inside NotAllowedError") || title.starts_with("Inside NotFoundError")
    });
    assert!(b.find("question").is_none());
    b.stop();
}

/// A page with a camera, a question, a message or muted sound neither stops nor goes
/// away in the background. Once the camera is off, the page rests like any other.
pub fn awake(test: &Test) {
    let Some(b) = test.resting("250,900") else {
        return;
    };
    b.open(&test.site.url("/films"), "Page that films");
    click(&b);
    b.need_named("Use your camera");
    decide(&b, "Allow this time");
    b.wait_page("Filming");
    b.click("site");
    b.need_named("Uses your camera, microphone or screen now");
    test.picture(&b, "camera");
    b.key(VK_ESCAPE, PLAIN);
    for (path, title) in [
        ("/ask", "Now default"),
        ("/talk", "Page that talks"),
        ("/tone", "Page with sound"),
    ] {
        b.click("new-tab");
        b.wait_page("New tab");
        b.open(&test.site.url(path), title);
        click(&b);
        if path != "/tone" {
            b.need("question");
        }
    }
    b.wait_page("Playing");
    b.need("mute-tab");
    b.click("mute-tab");
    b.need_named("Unmute tab");
    b.click("new-tab");
    b.wait_page("New tab");
    b.open("ferrum://performance", "Performance");
    // Longer than both deadlines and than a check of the sound.
    std::thread::sleep(Duration::from_secs(5));
    test.picture(&b, "awake");
    for (title, reason) in [
        ("Filming", "Stays awake: camera, microphone or screen"),
        ("Now default", "Stays awake: a question waits"),
        ("Page that talks", "Stays awake: a question waits"),
        ("Playing", "Stays awake: sound"),
    ] {
        super::lifecycle::wait_state(&b, title, reason);
    }
    b.click_tab("Now default", Mouse::Left);
    b.need("question");
    b.click_tab("Filming", Mouse::Left);
    b.wait_page("Filming");
    click(&b);
    b.wait_page("Filmed");
    b.click_tab("Performance", Mouse::Left);
    super::lifecycle::wait_state(&b, "Filmed", "Asleep");
    for path in ["/films", "/ask", "/talk", "/tone"] {
        assert_eq!(test.site.count(path), 1, "{path} was loaded again");
    }
    b.stop();
}

pub fn messages(test: &Test) {
    let host = test.site.origin.trim_start_matches("http://");
    let says = format!("{host} says");
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/talk"), "Page that talks");
    click(&b);
    assert_eq!(b.need("question").name, says);
    b.need_named("First line\nSecond line");
    test.picture(&b, "alert");
    // The rest of the browser works, and the message waits in its tab.
    b.click("new-tab");
    b.wait_page("New tab");
    no_question(&b);
    b.click_tab("Page that talks", Mouse::Left);
    b.need("question");
    wait("the keyboard in the question", || b.focused() == b.window);
    b.key(VK_RETURN, PLAIN);
    b.need_named("Really?");
    b.need_named("No more messages");
    b.click_named("Cancel");
    b.need_named("Your name?");
    assert_eq!(b.value("question.text"), "iron");
    b.write("question.text", "rust");
    test.picture(&b, "prompt");
    b.click_named("OK");
    b.wait_page("Talked false rust");
    no_question(&b);

    // The message of a page does not stay over the next one.
    click(&b);
    b.need_named("First line\nSecond line");
    b.open(&test.site.url("/one"), "First rendered");
    no_question(&b);

    // One click ends a page that does not stop.
    b.open(&test.site.url("/flood"), "Page with many messages");
    click(&b);
    b.need_named("Message 1");
    b.click_named("OK");
    b.need_named("Message 2");
    b.click_named("No more messages");
    b.wait_page("Messages ended");

    // The address and closing the tab always work, also against an endless loop.
    for close in [false, true] {
        b.open(&test.site.url("/endless"), "Endless");
        click(&b);
        b.need_named("Message 1");
        if close {
            b.click_tab("Endless", Mouse::Middle);
            wait("the end of the tab", || {
                !b.tabs().iter().any(|t| t.starts_with("Endless"))
            });
        } else {
            b.open(&test.site.url("/one"), "First rendered");
        }
        no_question(&b);
    }
    b.open(&test.site.url("/two"), "Second rendered");
    b.stop();
}

/// Nobody can read the password from the field.
#[track_caller]
fn write_password(b: &Browser, text: &str) {
    let field = b.need("question.password");
    field.focus().unwrap();
    field.set_value(text).unwrap();
    let stars = "*".repeat(text.len());
    wait("the covered password", || {
        b.value("question.password") == stars
    });
}

pub fn login(test: &Test) {
    let host = test.site.origin.trim_start_matches("http://");
    let asks = format!("{host} asks you to sign in");
    let b = test.browser(&["--profile", "test"]);
    b.go(&test.site.url("/secret"));
    assert_eq!(b.need("question").name, asks);
    b.write("question.name", "iron");
    write_password(&b, "wrong");
    test.picture(&b, "login");
    b.click_named("Sign in");
    wait("another question", || {
        b.find("question.name")
            .is_some_and(|e| e.value().is_ok_and(|v| v.is_empty()))
    });
    b.write("question.name", "iron");
    write_password(&b, "rust");
    b.key(VK_RETURN, PLAIN);
    b.wait_page("Secret page");
    no_question(&b);
    b.stop();

    let b = test.browser(&["--profile", "test"]);
    let sign_in = || {
        b.go(&test.site.url("/secret"));
        assert_eq!(b.need("question").name, asks);
        b.write("question.name", "iron");
        write_password(&b, "rust");
        b.key(VK_RETURN, PLAIN);
        b.wait_page("Secret page");
    };
    // Clearing forgets the sign-in: of this site, and of all.
    sign_in();
    b.open(&test.site.url("/secret"), "Secret page");
    b.click("shield");
    b.click_named("Clear cookies and data of this site");
    b.need_named("Cleared 0 cookies and the data of 1 site.");
    sign_in();
    b.open("ferrum://settings", "Settings");
    b.key(VK_DELETE, crate::browser::CTRL_SHIFT);
    b.need_named("Cookies and site data");
    b.click_named("Clear");
    wait("the end of the clearing", || {
        b.elements().iter().any(|e| e.name.starts_with("Cleared "))
    });
    b.go(&test.site.url("/secret"));
    b.need("question");
    b.click_named("Cancel");
    b.wait_page("Refused");
    no_question(&b);
    // A frame of another site cannot ask for a password.
    b.open(&test.site.url("/holds-secret"), "Frame shown");
    assert!(b.find("question").is_none());
    b.stop();
}

/// The question about a sign-in goes with its page.
pub fn stray(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/two"), "Second rendered");
    b.go(&test.site.url("/secret"));
    b.need("question");
    b.open(&test.site.url("/one"), "First rendered");
    no_question(&b);
    b.go(&test.site.url("/secret"));
    b.need("question");
    b.click("stop");
    no_question(&b);
    b.stop();
}

/// A way to another site that ends without a page changes nothing about who may ask.
pub fn origin(test: &Test) {
    let host = test.site.origin.trim_start_matches("http://");
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/strays"), "Page that strays");
    click(&b);
    b.wait_page("Frame shown");
    assert!(b.find("question").is_none(), "another site asked");
    click(&b);
    let question = b.need("question").name;
    assert_eq!(question, format!("{host} asks you to sign in"));
    b.stop();
}

/// Closing the window finds the question about unsaved changes in any tab.
pub fn leave(test: &Test) {
    let mut b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/dirty"), "Edit page");
    b.click_page(80, 80, Mouse::Left);
    b.wait_page("Edited");
    let asks = "Changes you made may not be saved.";
    let aside = || {
        b.need_named(asks);
        b.click("new-tab");
        b.wait_page("New tab");
        no_question(&b);
    };
    let stay = || {
        b.need_named(asks);
        b.click_named("Stay");
        b.wait_page("Edited");
        no_question(&b);
    };
    // The question waits because of a reload, and Chromium would close the page at once.
    b.key(VK_F5, PLAIN);
    aside();
    b.click_tab("Edited", Mouse::Middle);
    stay();
    b.key(VK_F5, PLAIN);
    aside();
    b.close();
    stay();
    // It waits because its tab was closed.
    b.click_tab("Edited", Mouse::Middle);
    aside();
    b.close();
    stay();
    assert_eq!(test.site.count("/dirty"), 1, "the page was loaded again");

    // One answer is enough, for the tab and for the window.
    let tabs = b.tabs().len();
    b.key(VK_F5, PLAIN);
    aside();
    b.click_tab("Edited", Mouse::Middle);
    b.need_named(asks);
    b.click_named("Leave");
    b.wait_tabs(tabs);
    no_question(&b);
    b.open(&test.site.url("/dirty"), "Edit page");
    b.click_page(80, 80, Mouse::Left);
    b.wait_page("Edited");
    b.key(VK_F5, PLAIN);
    aside();
    b.close();
    b.need_named(asks);
    b.click_named("Leave");
    b.wait_end();
}

pub fn files(test: &Test) {
    let file = test.root.join("chosen.txt");
    std::fs::write(&file, "iron").unwrap();
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/choose"), "Page that takes a file");
    click(&b);
    b.choose_file("");
    click(&b);
    b.choose_file(&file);
    b.wait_page("Chose chosen.txt iron");
    b.stop();
}

/// The sound is far too quiet to hear, but Windows measures it.
pub fn sound(test: &Test) {
    let b = test.browser(&["--profile", "test"]);
    b.open(&test.site.url("/tone"), "Page with sound");
    let peak = || crate::sound::peak(b.id()).unwrap_or(0.0);
    assert!(b.find("mute-tab").is_none());
    if crate::sound::peak(b.id()).is_none() {
        test.note("Windows has no sound device here, so nothing was checked");
        return b.stop();
    }
    click(&b);
    b.wait_page("Playing");
    wait("a sound that Windows plays", || peak() > 0.0);
    test.note(&format!("playing with a peak of {:.5}", peak()));
    assert_eq!(b.need("mute-tab").name, "Mute tab");
    test.picture(&b, "sound");
    // A new address of the same document changes nothing.
    wait("the new address", || b.value("address").contains("tone-on"));
    std::thread::sleep(Duration::from_millis(300));
    b.need_named("Mute tab");
    std::thread::sleep(Duration::from_secs(3));
    assert!(peak() > 0.0, "the sound ended");
    b.click("mute-tab");
    b.need_named("Unmute tab");
    wait("silence", || peak() == 0.0);
    b.wait_page("Playing");
    b.click("mute-tab");
    b.need_named("Mute tab");
    wait("the sound again", || peak() > 0.0);
    click(&b);
    b.wait_page("Silent");
    // Chromium keeps the device for a while.
    let start = std::time::Instant::now();
    while b.find("mute-tab").is_some() {
        assert!(start.elapsed() < Duration::from_secs(40), "the sign stays");
        std::thread::sleep(Duration::from_millis(500));
    }
    test.note(&format!(
        "the sign ended after {} ms",
        start.elapsed().as_millis()
    ));
    b.stop();
}
