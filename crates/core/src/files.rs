//! Names of downloaded files. A name comes from a server, so it can try to leave the
//! folder, reach a device or hide what kind of file it is.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Leaves room for a folder, a number and the mark Windows stores beside the file.
const MAX_UNITS: usize = 160;
const MAX_EXTENSION: usize = 24;

/// Invisible characters, and characters that change the direction of the text.
fn deceptive(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}'
            | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// Stem and extension, which includes its dot. A name such as `.profile` has no extension.
pub fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && name[at + 1..].chars().count() <= MAX_EXTENSION => name.split_at(at),
        _ => (name, ""),
    }
}

fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let stem = stem.to_lowercase();
    if matches!(
        stem.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" | "clock$"
    ) {
        return true;
    }
    let digit = stem
        .strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"));
    digit.is_some_and(|d| {
        let mut chars = d.chars();
        matches!(chars.next(), Some('0'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
    })
}

fn shorten(text: &str, units: usize) -> &str {
    let mut used = 0;
    let end = text.char_indices().find(|(_, ch)| {
        used += ch.len_utf16();
        used > units
    });
    end.map_or(text, |(at, _)| &text[..at])
}

/// A single file name for Windows that shows its real extension.
pub fn safe_name(suggested: &str) -> String {
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or("");
    let mut name = String::with_capacity(last.len());
    for ch in last.chars().filter(|&ch| !deceptive(ch)) {
        match ch {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => name.push('_'),
            // Many spaces push the real extension out of sight.
            ch if ch.is_whitespace() => {
                if !name.ends_with(' ') {
                    name.push(' ');
                }
            }
            ch => name.push(ch),
        }
    }
    // Windows drops dots and spaces at the end, which would change the extension.
    let mut name = name.trim_start().trim_end_matches(['.', ' ']).to_owned();
    if name.is_empty() {
        return "download".into();
    }
    if is_device(&name) {
        name.insert(0, '_');
    }
    let (stem, extension) = split(&name);
    let room = MAX_UNITS - extension.encode_utf16().count().min(MAX_UNITS / 2);
    let stem = shorten(stem, room).trim_end();
    format!("{stem}{extension}")
}

/// `report.pdf`, `report (1).pdf`, `report (2).pdf` and so on.
pub fn numbered(name: &str, number: u32) -> String {
    if number == 0 {
        return name.into();
    }
    let (stem, extension) = split(name);
    format!("{stem} ({number}){extension}")
}

/// Files that can run code or change Windows when they are opened.
pub fn is_dangerous(name: &str) -> bool {
    const TYPES: &[&str] = &[
        "accda",
        "accde",
        "accdr",
        "ade",
        "adp",
        "apk",
        "appinstaller",
        "application",
        "appref-ms",
        "appx",
        "appxbundle",
        "asp",
        "bas",
        "bat",
        "chm",
        "cmd",
        "com",
        "cpl",
        "crt",
        "crx",
        "daa",
        "desktop",
        "diagcab",
        "diagcfg",
        "diagpkg",
        "dll",
        "docm",
        "dotm",
        "drv",
        "exe",
        "fon",
        "gadget",
        "grp",
        "hlp",
        "hta",
        "htt",
        "img",
        "inf",
        "ins",
        "iqy",
        "iso",
        "isp",
        "jar",
        "jnlp",
        "job",
        "js",
        "jse",
        "library-ms",
        "lnk",
        "mad",
        "mam",
        "maq",
        "mar",
        "mat",
        "mau",
        "mda",
        "mdb",
        "mde",
        "mdt",
        "mdw",
        "mht",
        "mhtml",
        "msc",
        "msh",
        "msh1",
        "msh2",
        "msi",
        "msix",
        "msixbundle",
        "msp",
        "mst",
        "ocx",
        "one",
        "oqy",
        "partial",
        "pif",
        "plg",
        "potm",
        "ppam",
        "ppsm",
        "pptm",
        "prf",
        "ps1",
        "ps1xml",
        "ps2",
        "ps2xml",
        "psc1",
        "psc2",
        "psd1",
        "psm1",
        "py",
        "pyc",
        "pyo",
        "pyw",
        "pyz",
        "pyzw",
        "rdp",
        "reg",
        "rgs",
        "rqy",
        "scf",
        "scr",
        "sct",
        "search-ms",
        "searchconnector-ms",
        "settingcontent-ms",
        "sh",
        "shb",
        "shs",
        "slk",
        "sldm",
        "sys",
        "theme",
        "themepack",
        "udl",
        "url",
        "vb",
        "vbe",
        "vbp",
        "vbs",
        "vhd",
        "vhdx",
        "vsix",
        "vxd",
        "wbk",
        "website",
        "wsc",
        "wsf",
        "wsh",
        "xbap",
        "xla",
        "xlam",
        "xll",
        "xlm",
        "xlsb",
        "xlsm",
        "xltm",
        "xnk",
        "xrm-ms",
    ];
    let name = name.trim_end_matches(['.', ' ']).to_lowercase();
    if matches!(name.as_str(), "desktop.ini" | "autorun.inf") {
        return true;
    }
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| TYPES.contains(&extension))
}

/// Slows down pages that start one download after another.
#[derive(Default)]
pub struct Burst(VecDeque<Instant>);

impl Burst {
    const LIMIT: usize = 10;
    const SPAN: Duration = Duration::from_secs(10);

    pub fn allow(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|&t| now.duration_since(t) > Self::SPAN)
        {
            self.0.pop_front();
        }
        let allowed = self.0.len() < Self::LIMIT;
        if allowed {
            self.0.push_back(now);
        }
        allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_leave_the_folder_or_reach_a_device() {
        for (given, kept) in [
            ("report.pdf", "report.pdf"),
            ("../../Startup/evil.exe", "evil.exe"),
            ("C:\\Windows\\win.ini", "win.ini"),
            ("a:stream.txt", "a_stream.txt"),
            ("file.txt::$DATA", "file.txt__$DATA"),
            ("NUL", "_NUL"),
            ("con.txt", "_con.txt"),
            ("Aux .tar.gz", "_Aux .tar.gz"),
            ("com1.log", "_com1.log"),
            ("LPT³", "_LPT³"),
            ("com10.log", "com10.log"),
            ("console.log", "console.log"),
            ("", "download"),
            ("...", "download"),
            ("folder/", "download"),
            (" .. ", "download"),
            ("żółw 🐢.png", "żółw 🐢.png"),
        ] {
            assert_eq!(safe_name(given), kept, "{given:?}");
        }
    }

    #[test]
    fn the_real_extension_stays_visible() {
        assert_eq!(safe_name("invoice\u{202e}fdp.exe"), "invoicefdp.exe");
        assert_eq!(safe_name("photo.jpg\u{200b}.exe"), "photo.jpg.exe");
        assert_eq!(
            safe_name(&format!("a.pdf{}.scr", " ".repeat(200))),
            "a.pdf.scr"
        );
        assert_eq!(safe_name("setup.exe. . ."), "setup.exe");
        assert_eq!(safe_name("bad\r\nname\t.txt"), "badname.txt");
        let long = safe_name(&format!("{}.exe", "ż".repeat(4000)));
        assert!(long.ends_with(".exe") && long.encode_utf16().count() <= MAX_UNITS);
        let odd = safe_name(&format!("x.{}", "y".repeat(4000)));
        assert!(odd.encode_utf16().count() <= MAX_UNITS);
        assert_eq!(split("photo.jpg.exe"), ("photo.jpg", ".exe"));
    }

    #[test]
    fn numbers_go_before_the_extension() {
        assert_eq!(numbered("report.pdf", 0), "report.pdf");
        assert_eq!(numbered("report.pdf", 2), "report (2).pdf");
        assert_eq!(numbered("Makefile", 1), "Makefile (1)");
        assert_eq!(numbered(".profile", 1), ".profile (1)");
    }

    #[test]
    fn programs_scripts_and_shortcuts_are_dangerous() {
        for name in [
            "a.EXE",
            "photo.jpg.scr",
            "x.lnk",
            "y.js",
            "z.iso",
            "Desktop.ini",
            "q.exe .",
        ] {
            assert!(is_dangerous(name), "{name}");
        }
        for name in [
            "a.pdf",
            "exe",
            "photo.jpg",
            "notes.txt",
            "archive.zip",
            "a.exe.txt",
        ] {
            assert!(!is_dangerous(name), "{name}");
        }
    }

    #[test]
    fn a_burst_ends_and_can_start_again_later() {
        let (mut burst, start) = (Burst::default(), Instant::now());
        assert!((0..Burst::LIMIT).all(|_| burst.allow(start)));
        assert!(!burst.allow(start + Duration::from_secs(9)));
        assert!(burst.allow(start + Duration::from_secs(11)));
    }
}
