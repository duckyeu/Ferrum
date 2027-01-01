//! A web server for the tests, reachable from this machine only.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Result, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Blue, green and red of the background of every page.
pub const BACKGROUND: [u8; 3] = [0x58, 0x46, 0x12];

type Counts = Arc<Mutex<HashMap<String, usize>>>;

pub struct Site {
    pub origin: String,
    counts: Counts,
}

impl Site {
    pub fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let origin = format!("http://{}", listener.local_addr()?);
        let counts = Counts::default();
        let (shared, base) = (counts.clone(), origin.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (counts, base) = (shared.clone(), base.clone());
                // Errors are aborted loads, which are part of the tests.
                std::thread::spawn(move || serve(stream, &counts, &base));
            }
        });
        Ok(Self { origin, counts })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    /// Requests for a path, or for a method and a path such as `POST /form`.
    pub fn count(&self, request: &str) -> usize {
        *self.counts.lock().unwrap().get(request).unwrap_or(&0)
    }
}

fn serve(stream: TcpStream, counts: &Counts, origin: &str) -> Result<()> {
    let limit = Some(Duration::from_secs(5));
    stream.set_read_timeout(limit)?;
    stream.set_write_timeout(limit)?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return Ok(());
    };
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? <= 2 {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<u64>().unwrap_or(0).min(1024);
        }
    }
    std::io::copy(&mut reader.by_ref().take(length), &mut std::io::sink())?;
    let nth = {
        let mut counts = counts.lock().unwrap();
        *counts.entry(format!("{method} {path}")).or_default() += 1;
        let n = counts.entry(path.to_owned()).or_default();
        *n += 1;
        *n
    };
    match path {
        // No answer at all is a real failure of a form that was sent.
        "/lost" if method == "POST" => return Ok(()),
        "/redirect" => {
            return stream.write_all(
                b"HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: /one\r\nContent-Length: 0\r\n\r\n",
            );
        }
        _ => {}
    }
    let body = page(path, method, nth, origin);
    let status = if body.is_some() {
        "200 OK"
    } else {
        "404 Not Found"
    };
    let body = body.unwrap_or_default();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: text/html; charset=utf-8\r\n\
         Cache-Control: no-store\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const COVER: &str = "position:fixed;inset:0;width:100%;height:100%";

fn page(path: &str, method: &str, nth: usize, origin: &str) -> Option<String> {
    let title = |text: &str| format!("<script>document.title='{text}'</script>");
    // Chromium ignores input until people could have seen the page.
    let ready = |text: &str| {
        format!(
            "<script>requestAnimationFrame(()=>setTimeout(()=>{{document.title='{text}'}},120))\
             </script>"
        )
    };
    let button = |label: &str, action: &str| {
        format!("<button style='{COVER}' onclick=\"{action}\">{label}</button>")
    };
    let body = match path {
        "/one" => title("First rendered"),
        "/two" => title("Second rendered"),
        "/input" => {
            button("Click this page", "document.title='Page received click'")
                + &ready("Ready for input")
        }
        "/keys" => {
            ready("Waiting for keys")
                + "<script>onkeydown=e=>{document.title='Key '+e.key}</script>"
        }
        "/words" => title("Words") + "<p>Iron iron IRON. Rust never sleeps, iron does.</p>",
        "/link" => {
            format!("<a style='{COVER}' href='/two'>A link to the second page</a>")
                + &ready("Page with a link")
        }
        "/popup" => button("Open", "window.open('/two')") + &ready("Opener"),
        "/storage" => "<script>document.title=localStorage.test||'Isolated storage';\
                       localStorage.test='Saved storage'</script>"
            .into(),
        // Everything a page can store. Chromium cannot create the cache below a very long
        // path, as the folders of the tests sometimes are. The name is what a search in the profile looks for.
        "/store" => "<script>(async()=>{document.cookie='jar=ferrumcrumb;max-age=9000';\
             localStorage.jar='ferrumcrumb';\
             try{let c=await caches.open('ferrumcrumb');\
             await c.put('/x',new Response('ferrumcrumb'))}catch{}\
             let o=indexedDB.open('ferrumcrumb');\
             o.onupgradeneeded=()=>o.result.createObjectStore('ferrumcrumb').put('ferrumcrumb',1);\
             o.onsuccess=()=>{o.result.close();document.title='Stored'}})().catch(e=>document.title=''+e)</script>"
            .into(),
        "/look" => "<script>(async()=>{let n=[];if(document.cookie)n.push('cookie');\
             if(localStorage.jar)n.push('local');if((await indexedDB.databases()).length)n.push('database');\
             if((await caches.keys()).length)n.push('cache');\
             document.title=n.length?'Found '+n.join(' '):'Found nothing'})()</script>"
            .into(),
        "/post" => send_form("/receipt"),
        "/receipt" if method == "POST" => title("Posted"),
        "/receipt" => title("Replayed"),
        "/unsent" => send_form("/lost"),
        "/lost" => title("Unexpected GET"),
        "/dirty" => {
            button(
                "Edit",
                "onbeforeunload=e=>{e.preventDefault();e.returnValue=true};\
                 document.title='Edited'",
            ) + &ready("Edit page")
        }
        "/internal" => {
            title("Restricted origin")
                + "<script>setTimeout(()=>{location.href='ferrum://settings'},50)</script>"
        }
        "/memory" => {
            format!(
                "<script>window.kept=new Uint8Array(64*1024*1024);kept.fill(7);\
                 document.title='Allocated {nth}'</script>"
            )
        }
        "/frame" => {
            let other = origin.replace("127.0.0.1", "localhost");
            format!(
                "<iframe src='{other}/child'></iframe><script>addEventListener('message',e=>{{\
                 if(e.data==='child ready')document.title='Subframe loaded'}})</script>"
            )
        }
        "/child" => "<script>parent.postMessage('child ready','*')</script>".into(),
        _ => return None,
    };
    let [blue, green, red] = BACKGROUND;
    Some(format!(
        "<!doctype html><meta charset=utf-8><title>Loading</title><style>body{{\
         background:rgb({red},{green},{blue});color:#fff;font:32px Segoe UI}}</style>{body}"
    ))
}

fn send_form(to: &str) -> String {
    format!(
        "<form method=post action='{to}'><input type=hidden name=sample value=mock></form>\
         <script>document.forms[0].submit()</script>"
    )
}
