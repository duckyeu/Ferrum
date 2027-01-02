//! A web server for the tests, reachable from this machine only.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Result, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Blue, green and red of the background of every page.
pub const BACKGROUND: [u8; 3] = [0x58, 0x46, 0x12];

/// Bytes of a file under `/file/`, unless it is a slow one.
pub const FILE_SIZE: usize = 100_000;

type Counts = Arc<Mutex<HashMap<String, usize>>>;

pub struct Site {
    pub origin: String,
    counts: Counts,
}

impl Site {
    pub fn start() -> Result<Self> {
        Self::at(1)
    }

    /// Every address of the loopback network is a website of its own for Chromium.
    pub fn at(host: u8) -> Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::new(127, 0, 0, host), 0))?;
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

    /// From now on `broken` files arrive whole.
    pub fn mend(&self) {
        self.counts.lock().unwrap().insert("mended".into(), 1);
    }

    /// Lets uploads to `/upload` end.
    pub fn accept(&self) {
        self.counts.lock().unwrap().insert("accepted".into(), 1);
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
    let mut start = 0;
    let mut signal = false;
    let mut login = false;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? <= 2 {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            let from = value.trim().strip_prefix("bytes=");
            start = from
                .and_then(|v| v.split('-').next()?.parse().ok())
                .unwrap_or(0);
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<u64>().unwrap_or(0).min(1024);
        }
        // The name iron with the password rust.
        login |= header.trim_end() == "Authorization: Basic aXJvbjpydXN0";
        signal |= header.to_ascii_lowercase().trim_end() == "sec-gpc: 1";
    }
    std::io::copy(&mut reader.by_ref().take(length), &mut std::io::sink())?;
    let nth = {
        let mut counts = counts.lock().unwrap();
        *counts.entry(format!("{method} {path}")).or_default() += 1;
        if signal {
            *counts.entry(format!("signal {path}")).or_default() += 1;
        }
        let n = counts.entry(path.to_owned()).or_default();
        *n += 1;
        *n
    };
    if let Some(name) = path.strip_prefix("/file/") {
        let mended = counts.lock().unwrap().contains_key("mended");
        return file(&mut stream, name, start, nth, mended);
    }
    if path == "/picture.png" {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/png\r\n\
             Content-Length: {}\r\n\r\n",
            PICTURE.len()
        )?;
        return stream.write_all(PICTURE);
    }
    match path {
        // No answer at all is a real failure of a form that was sent.
        "/lost" if method == "POST" => return Ok(()),
        "/secret" if !login => {
            let body = "<!doctype html><title>Refused</title>";
            return write!(
                stream,
                "HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Type: text/html\r\n\
                 WWW-Authenticate: Basic realm=\"Call 0800 for help\"\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
        "/nothing" => {
            return stream.write_all(
                b"HTTP/1.1 204 No Content\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            );
        }
        "/redirect" => {
            return stream.write_all(
                b"HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: /one\r\nContent-Length: 0\r\n\r\n",
            );
        }
        _ => {}
    }
    while path == "/upload" && !counts.lock().unwrap().contains_key("accepted") {
        std::thread::sleep(Duration::from_millis(20));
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

/// Files to download. `slow` ones arrive in small pieces, `cut` ones lose their
/// connection in the middle of the first answer and `broken` ones until they are mended.
fn file(stream: &mut TcpStream, name: &str, start: usize, nth: usize, mended: bool) -> Result<()> {
    let (slow, cut) = (name.starts_with("slow"), name.starts_with("cut"));
    let total: usize = if slow { 8_000_000 } else { FILE_SIZE };
    let data: Vec<u8> = (start..total).map(|i| (i % 251) as u8).collect();
    let status = if start > 0 {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\
         Content-Disposition: attachment; filename*=UTF-8''{name}\r\nAccept-Ranges: bytes\r\n\
         ETag: \"one\"\r\nLast-Modified: Thu, 01 Jan 2026 00:00:00 GMT\r\n\
         Content-Length: {}\r\n",
        data.len()
    )?;
    if start > 0 {
        let last = total - 1;
        write!(stream, "Content-Range: bytes {start}-{last}/{total}\r\n")?;
    }
    stream.write_all(b"\r\n")?;
    if name.starts_with("broken") && !mended {
        return stream.write_all(&data[..1000.min(data.len())]);
    }
    if cut && nth == 1 {
        return stream.write_all(&data[..total / 2]);
    }
    if slow {
        for piece in data.chunks(40_000) {
            stream.write_all(piece)?;
            std::thread::sleep(Duration::from_millis(100));
        }
        return Ok(());
    }
    stream.write_all(&data)
}

/// One pixel.
const PICTURE: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 16, 114, 139, 248, 15, 0, 2,
    206, 1, 176, 176, 204, 26, 231, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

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
        "/secret" => title("Secret page"),
        "/ask" => {
            button(
                "Ask",
                "Notification.requestPermission().then(a=>{document.title='Answer '+a})",
            ) + "<script>requestAnimationFrame(()=>setTimeout(()=>{document.title=\
                   'Now '+Notification.permission},120))</script>"
        }
        "/holds-ask" => {
            let other = origin.to_owned();
            format!(
                "<iframe src='{other}/asks-inside' allow='notifications'></iframe>\
                 <script>onmessage=e=>{{document.title='Inside '+e.data}}</script>"
            )
        }
        "/asks-inside" => "<script>const now=Notification.permission;\
             Notification.requestPermission().then(a=>parent.postMessage(now+' '+a,'*'))</script>"
            .into(),
        "/screens" => {
            button(
                "Screens",
                "getScreenDetails().then(()=>{document.title='Screens seen'},\
                 e=>{document.title='Screens '+e.name})",
            ) + "<script>navigator.permissions.query({name:'window-management'}).then(s=>\
                   requestAnimationFrame(()=>setTimeout(()=>{document.title='Screens '+s.state},120)))\
                   </script>"
        }
        "/holds-screens" => {
            format!(
                "<iframe src='{origin}/screens-inside' allow='window-management'></iframe>\
                 <script>onmessage=e=>{{document.title='Inside '+e.data}}</script>"
            )
        }
        "/screens-inside" => "<script>navigator.permissions.query({name:'window-management'})\
             .then(s=>parent.postMessage(s.state,'*'))</script>"
            .into(),
        "/screen" => {
            button(
                "Show",
                "navigator.mediaDevices.getDisplayMedia().then(s=>{s.getTracks().forEach(t=>t.stop());\
                 document.title='Screen seen'},e=>{document.title='Screen '+e.name})",
            ) + &ready("Page for the screen")
        }
        "/camera" => {
            button(
                "Film",
                "navigator.mediaDevices.getUserMedia({video:true,audio:true}).then(s=>{\
                 s.getTracks().forEach(t=>t.stop());document.title='Camera seen'},\
                 e=>{document.title='Camera '+e.name})",
            ) + &ready("Page for the camera")
        }
        "/films" => {
            button(
                "Film",
                "if(window.film){film.getTracks().forEach(t=>t.stop());document.title='Filmed'}else{\
                 navigator.mediaDevices.getUserMedia({video:true,audio:true}).then(s=>{\
                 film=s;document.title='Filming'},e=>{document.title='Film '+e.name})}",
            ) + &ready("Page that films")
        }
        "/holds-camera" => {
            let other = origin.replace("127.0.0.1", "localhost");
            format!(
                "<iframe src='{other}/films-inside' allow='camera; microphone'></iframe>\
                 <script>onmessage=e=>{{document.title='Inside '+e.data}}</script>"
            )
        }
        "/films-inside" => "<script>navigator.mediaDevices.getUserMedia({audio:true}).then(s=>{\
             s.getTracks().forEach(t=>t.stop());parent.postMessage('seen','*')},\
             e=>parent.postMessage(e.name,'*'))</script>"
            .into(),
        "/talk" => {
            button(
                "Talk",
                "alert('First line\\nSecond line');const a=confirm('Really?');\
                 document.title='Talked '+a+' '+prompt('Your name?','iron')",
            ) + &ready("Page that talks")
        }
        "/flood" => {
            button(
                "Flood",
                "for(let i=1;i<=50;i++)alert('Message '+i);document.title='Messages ended'",
            ) + &ready("Page with many messages")
        }
        "/endless" => {
            button("Flood", "for(let i=1;;i++)alert('Message '+i)") + &ready("Endless")
        }
        // Goes to another site, which answers with nothing. Then shows a frame of that
        // site, and after another click one of its own.
        "/strays" => {
            let other = origin.replace("127.0.0.1", "localhost");
            let frame = format!(
                "const i=document.createElement('iframe');\
                 i.onload=()=>{{document.title='Frame shown'}};\
                 i.src=(window.own?'{origin}':'{other}')+'/secret';document.body.append(i);own=1"
            );
            button(
                "Go",
                &format!(
                    "if(!window.own)location='{other}/nothing';setTimeout(()=>{{{frame}}},1500)"
                ),
            ) + &ready("Page that strays")
        }
        "/holds-secret" => {
            let other = origin.replace("127.0.0.1", "localhost");
            format!(
                "<iframe src='{other}/secret' onload=\"document.title='Frame shown'\"></iframe>"
            )
        }
        "/choose" => {
            format!(
                "<input type=file style='{COVER}' onchange=\"files[0].text().then(t=>{{\
                 document.title='Chose '+files[0].name+' '+t}})\">"
            ) + &ready("Page that takes a file")
        }
        "/tone" => {
            button(
                "Play",
                "if(window.sound){sound.close();sound=null;document.title='Silent'}else{\
                 sound=new AudioContext();const o=sound.createOscillator(),g=sound.createGain();\
                 o.frequency.value=100;g.gain.value=.002;o.connect(g).connect(sound.destination);\
                 o.start();document.title='Playing';\
                 setTimeout(()=>history.pushState(0,'','/tone-on'),900)}",
            ) + &ready("Page with sound")
        }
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
        "/places" => {
            "<style>*{margin:0}img{display:block;width:400px;height:200px}\
             textarea{position:fixed;left:0;top:300px;width:400px;height:100px}</style>\
             <a href='/two'><img src='/picture.png'></a><textarea></textarea>\
             <script>const f=document.querySelector('textarea');\
             f.oninput=()=>{document.title=('Field '+f.value).trim()};\
             f.onselect=()=>{document.title='Selected '+f.value.slice(f.selectionStart,\
             f.selectionEnd)}</script>"
                .to_owned()
                + &ready("Places")
        }
        "/video" => {
            button(
                "Fill the screen",
                "document.documentElement.requestFullscreen()",
            ) + "<script>document.onfullscreenchange=()=>{document.title=document.fullscreenElement?\
                   'Full':'Small'}</script>"
                + &ready("Page with a video")
        }
        "/export" => {
            button(
                "Export",
                "const a=document.createElement('a');a.href=window.URL.createObjectURL(new \
                 Blob(['made by the page']));a.download='export.txt';a.click();\
                 document.title='Exported'",
            ) + &ready("Page with an export")
        }
        "/files" => {
            format!("<a style='{COVER}' target=_blank href='/file/linked.txt'>A file</a>")
                + &ready("Page with a file")
        }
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
        "/tracked" => "<script>let n=0;const ask=i=>{const p=new Image();p.onerror=()=>{\
             if(++n==3)document.title='Tracked 3'};\
             p.src='http://www.google-analytics.com:1/'+i};for(let i=0;i<3;i++)ask(i)</script>"
            .into(),
        "/framed" => {
            let other = origin.replace("127.0.0.1", "localhost");
            format!(
                "<script>onmessage=e=>{{document.title='Third '+e.data}}</script>\
                 <iframe src='{other}/third'></iframe>"
            )
        }
        "/third" => "<script>document.cookie='third=1;SameSite=None;Secure';\
             parent.postMessage(document.cookie?'kept':'refused','*')</script>"
            .into(),
        "/signal" => {
            "<script>document.title='Signal '+(navigator.globalPrivacyControl||'off')</script>"
                .into()
        }
        _ if path.starts_with("/searched?") => "<script>document.title=\
             'Searched '+new URLSearchParams(location.search).get('for')</script>"
            .into(),
        "/post" => send_form("/receipt"),
        "/receipt" if method == "POST" => title("Posted"),
        "/receipt" => title("Replayed"),
        "/unsent" => send_form("/lost"),
        "/lost" => title("Unexpected GET"),
        "/dirty-post" => send_form("/dirty-receipt"),
        "/dirty-receipt" if method != "POST" => title("Unexpected GET"),
        "/dirty" | "/dirty-receipt" => {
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
        // Every way a page has to get somewhere else.
        "/to-passwords" => "<iframe src='ferrum://passwords'></iframe><script>\
            const to='ferrum://passwords';setTimeout(async()=>{\
            let read='nothing';try{read=await(await fetch(to)).text()}catch{}\
            try{open(to)}catch{}try{location.href=to}catch{}\
            const a=document.createElement('a');a.href=to;document.body.append(a);a.click();\
            document.title='Read '+read},50)</script>"
            .into(),
        "/memory" => {
            format!(
                "<script>window.kept=new Uint8Array(64*1024*1024);kept.fill(7);\
                 document.title='Allocated {nth}'</script>"
            )
        }
        // Ordinary work: a long document, some retained data and short-lived objects.
        "/work" => "<div id=list></div><script>let html='';for(let i=0;i<1500;i++)\
                    html+=`<p>Row ${i} <a href=/one>link</a> <b>bold</b></p>`;\
                    list.innerHTML=html;window.kept=[];for(let i=0;i<60000;i++)\
                    kept.push({i,text:'item '+i});let n=0;for(let i=0;i<3000000;i++)\
                    n+=[i,i+1].length;document.title='Work done';\
                    document.onvisibilitychange=()=>{if(!document.hidden)\
                    requestAnimationFrame(()=>requestAnimationFrame(()=>fetch('/seen')))}\
                    </script>"
            .into(),
        "/start" => title(&format!("Start {nth}")),
        // A processor-bound load: short-lived objects, arithmetic, text and layout.
        "/speed" => "<div id=box></div><script>setTimeout(()=>{const t=performance.now();\
                     let keep=[];for(let i=0;i<6000000;i++){const o={a:i,b:[i]};\
                     if(i%50===0)keep.push(o);if(keep.length>40000)keep=[]}let x=0;\
                     for(let i=1;i<60000000;i++)x+=Math.sqrt(i)%3;let words={};\
                     for(let i=0;i<400000;i++)words['w'+i%5000]=(words['w'+i%5000]||0)+1;\
                     for(let i=0;i<60;i++){box.innerHTML='<p>'+'<b>text</b> '.repeat(400);\
                     x+=box.offsetHeight}document.title='Speed '+\
                     Math.round(performance.now()-t)},300)</script>"
            .into(),
        "/seen" | "/hidden" | "/frozen" | "/resumed" | "/upload" => String::new(),
        // Says when Chromium stops it, and how far down it is.
        "/tall" => {
            "<div style='height:5000px'></div>".to_owned()
                + &format!(
                    "<script>onclick=()=>scrollTo(0,1600);onscroll=()=>{{document.title=\
                     `Tall {nth} at ${{Math.round(scrollY)}}`}};document.onfreeze=()=>\
                     navigator.sendBeacon('/frozen','x');document.onresume=()=>fetch('/resumed');\
                     requestAnimationFrame(()=>setTimeout(()=>{{if(!scrollY)\
                     document.title='Tall {nth}'}},120))</script>"
                )
        }
        "/typed" => {
            format!("<textarea autofocus style='{COVER}' oninput=\"document.title='Typed'\">")
                + "</textarea>"
                + &ready("Empty field")
        }
        // Too low and too quiet for people, but Chromium counts it.
        "/sound" => {
            button(
                "Play",
                "const a=new AudioContext,o=a.createOscillator(),g=a.createGain();\
                 o.frequency.value=30;g.gain.value=.004;o.connect(g).connect(a.destination);\
                 o.start();window.stop=()=>o.stop();document.title='Playing'",
            ) + &ready("Silent page")
        }
        "/sender" => {
            button(
                "Send",
                "fetch('/upload',{method:'POST',body:'x'});document.title='Sending'",
            ) + &ready("Page with an upload")
        }
        // Says how much ran while it was in the background.
        "/busy" => "<script>let f=0,t=0,a=0,b=0,r=0;onresize=()=>r++;(function draw(){f++;\
                    requestAnimationFrame(draw)})();setInterval(()=>t++,10);\
                    document.onvisibilitychange=()=>{if(document.hidden){a=f;b=t;\
                    fetch('/hidden')}else document.title=`Ran ${f-a} ${t-b} ${r}`};\
                    document.title='Busy page'</script>"
            .into(),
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
