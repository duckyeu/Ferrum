//! What sites may do. Chromium's own content settings are the only list, so its checks
//! and those of Ferrum never disagree. They belong to the profile, and those of a private
//! window only exist in memory.
use cef::*;
use ferrum_contract::{Access, Answer, Grant, Permission};
use ferrum_core::navigation::{WebUrl, origin};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use Permission::*;

/// Kinds of requests in the two calls of Chromium. Bits that are not here are refused.
const MEDIA: &[(u32, Permission)] = &[(1, Microphone), (1 << 1, Camera), (1 << 3, Screen)];
const PROMPTS: &[(u32, Permission)] = &[
    (1 << 2, Camera),
    (1 << 4, Clipboard),
    (1 << 7, Fonts),
    (1 << 8, Location),
    (1 << 11, Idle),
    (1 << 12, Microphone),
    (1 << 13, Midi),
    (1 << 14, Downloads),
    (1 << 15, Notifications),
    (1 << 23, Screens),
    (1 << 26, LocalNetwork),
    (1 << 27, ThisComputer),
];
/// Sound of the computer, which only comes together with the screen.
const SCREEN_SOUND: u32 = 1 << 2;

fn named(list: &[(u32, Permission)], bits: u32) -> Option<Vec<Permission>> {
    let known = list.iter().fold(0, |all, (bit, _)| all | bit);
    (bits != 0 && bits & !known == 0).then(|| {
        let asked = list.iter().filter(|(bit, _)| bits & bit != 0);
        asked.map(|(_, permission)| *permission).collect()
    })
}

pub fn media(bits: u32) -> Option<Vec<Permission>> {
    named(MEDIA, bits & !SCREEN_SOUND)
}

pub fn prompted(bits: u32) -> Option<Vec<Permission>> {
    named(PROMPTS, bits)
}

/// The kind of setting, and its name in the preferences of Chromium.
fn setting(permission: Permission) -> Option<(ContentSettingTypes, &'static str)> {
    use ContentSettingTypes as T;
    Some(match permission {
        Camera => (T::MEDIASTREAM_CAMERA, "media_stream_camera"),
        Microphone => (T::MEDIASTREAM_MIC, "media_stream_mic"),
        Location => (T::GEOLOCATION, "geolocation"),
        Notifications => (T::NOTIFICATIONS, "notifications"),
        Clipboard => (T::CLIPBOARD_READ_WRITE, "clipboard"),
        Downloads => (T::AUTOMATIC_DOWNLOADS, "automatic_downloads"),
        LocalNetwork => (T::LOCAL_NETWORK, "local_network"),
        ThisComputer => (T::LOOPBACK_NETWORK, "loopback_network"),
        Midi => (T::MIDI_SYSEX, "midi_sysex"),
        Fonts => (T::LOCAL_FONTS, "local_fonts"),
        Screens => (T::WINDOW_MANAGEMENT, "window_placement"),
        Idle => (T::IDLE_DETECTION, "idle_detection"),
        Screen => return None,
    })
}

/// Names of the lists in the file with the preferences of Chromium.
pub fn lists() -> impl Iterator<Item = &'static str> {
    let kept = Permission::KEPT.into_iter();
    kept.filter_map(|p| setting(p).map(|s| s.1))
}

fn set(site: &str, permission: Permission, value: ContentSettingValues) {
    if let Some((kind, _)) = setting(permission)
        && let Some(context) = request_context_get_global_context()
    {
        let site = CefString::from(site);
        context.set_content_setting(Some(&site), Some(&site), kind, value);
    }
}

pub fn access(site: &str, permission: Permission) -> Option<Access> {
    let (kind, _) = setting(permission)?;
    let text = CefString::from(site);
    let value =
        request_context_get_global_context()?.content_setting(Some(&text), Some(&text), kind);
    match value {
        ContentSettingValues::ALLOW if Once::has(site, permission) => Some(Access::AllowedNow),
        ContentSettingValues::ALLOW => Some(Access::Allowed),
        ContentSettingValues::BLOCK => Some(Access::Blocked),
        _ => None,
    }
}

pub fn grants(url: &str) -> Vec<Grant> {
    let Some(site) = origin(url) else {
        return Vec::new();
    };
    let kept = Permission::KEPT.into_iter();
    kept.filter_map(|permission| {
        let access = access(site, permission)?;
        Some(Grant { permission, access })
    })
    .collect()
}

/// Permissions that end when the user leaves the site. Chromium does not know this kind,
/// so a file remembers what to take back if the browser ends badly.
#[derive(Default)]
struct Once {
    list: Vec<(String, Permission)>,
    file: PathBuf,
}

thread_local! {
    static ONCE: RefCell<Once> = RefCell::default();
}

impl Once {
    fn has(site: &str, permission: Permission) -> bool {
        ONCE.with_borrow(|once| {
            let mut list = once.list.iter();
            list.any(|(s, p)| s == site && *p == permission)
        })
    }

    fn save(&self) -> std::io::Result<()> {
        if self.list.is_empty() {
            return match fs::remove_file(&self.file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let lines = self
            .list
            .iter()
            .filter_map(|(site, permission)| Some(format!("{} {site}\n", setting(*permission)?.1)));
        fs::write(&self.file, lines.collect::<String>())
    }

    /// A lasting decision replaces the one for this visit.
    fn replace(site: &str, wants: &[Permission]) {
        ONCE.with_borrow_mut(|once| {
            let before = once.list.len();
            once.list.retain(|(s, p)| s != site || !wants.contains(p));
            if once.list.len() != before {
                // An old file only takes back more at the next start.
                let _ = once.save();
            }
        });
    }

    /// Takes back what fits, in Chromium first.
    fn end(mut out: impl FnMut(&str, Permission) -> bool) {
        let ended = ONCE.with_borrow_mut(|once| {
            let (ended, rest) = std::mem::take(&mut once.list)
                .into_iter()
                .partition(|(site, permission)| out(site, *permission));
            once.list = rest;
            ended
        });
        if ended.is_empty() {
            return;
        }
        for (site, permission) in &ended {
            set(site, *permission, ContentSettingValues::DEFAULT);
        }
        // An old file only takes back more at the next start.
        let _ = ONCE.with_borrow(Once::save);
    }
}

fn read(text: &str) -> Vec<(String, Permission)> {
    let kinds = || Permission::KEPT.into_iter();
    text.lines()
        .filter_map(|line| {
            let (name, site) = line.split_once(' ')?;
            let permission = kinds().find(|p| setting(*p).is_some_and(|s| s.1 == name))?;
            WebUrl::parse(site)?;
            Some((site.to_owned(), permission))
        })
        .collect()
}

/// Run before any page opens.
pub fn start(root: &Path) {
    let file = root.join("once.txt");
    let list = read(&fs::read_to_string(&file).unwrap_or_default());
    ONCE.set(Once { list, file });
    Once::end(|_, _| true);
}

/// Notes the decision of the user. Call this before Chromium gets the answer, because it
/// then allows what was asked for. Returns what the answer may be.
pub fn decide(site: &str, wants: &[Permission], answer: &Answer) -> bool {
    let kept = || wants.iter().filter(|p| setting(**p).is_some());
    match answer {
        Answer::AllowOnce => {
            let noted = ONCE.with_borrow_mut(|once| {
                let before = once.list.clone();
                for permission in kept() {
                    let entry = (site.to_owned(), *permission);
                    // What was allowed for good stays so.
                    if !once.list.contains(&entry) && !is_allowed(site, *permission) {
                        once.list.push(entry);
                    }
                }
                once.save().map_err(|_| once.list = before)
            });
            // Without the note it could last longer than the user wants.
            noted.is_ok()
        }
        Answer::AllowAlways | Answer::Block => {
            Once::replace(site, wants);
            *answer == Answer::AllowAlways
        }
        _ => false,
    }
}

fn is_allowed(site: &str, permission: Permission) -> bool {
    let text = CefString::from(site);
    setting(permission)
        .zip(request_context_get_global_context())
        .is_some_and(|((kind, _), context)| {
            context.content_setting(Some(&text), Some(&text), kind) == ContentSettingValues::ALLOW
        })
}

/// Chromium does not remember answers about camera and microphone by itself.
pub fn remember(site: &str, wants: &[Permission], answer: &Answer) {
    let value = match answer {
        Answer::AllowOnce | Answer::AllowAlways => ContentSettingValues::ALLOW,
        Answer::Block => ContentSettingValues::BLOCK,
        _ => return,
    };
    for permission in wants {
        set(site, *permission, value);
    }
}

/// Ends what was allowed for one visit, for all sites that are not open any more.
pub fn left(open: impl Fn(&str) -> bool) {
    Once::end(|site, _| !open(site));
}

/// Asks again for one permission or for all. Returns whether Chromium agrees.
pub fn reset(site: &str, what: Option<Permission>) -> bool {
    let fits = |permission| what.is_none_or(|p| p == permission);
    Once::end(|s, permission| s == site && fits(permission));
    for permission in Permission::KEPT.into_iter().filter(|p| fits(*p)) {
        set(site, permission, ContentSettingValues::DEFAULT);
    }
    let mut kept = Permission::KEPT.into_iter().filter(|p| fits(*p));
    kept.all(|permission| access(site, permission).is_none())
}

/// Forgets the decisions for all sites.
pub fn reset_all() -> bool {
    Once::end(|_, _| true);
    crate::prefs::forget_exceptions(lists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_requests_are_refused_as_a_whole() {
        assert_eq!(media(3), Some(vec![Microphone, Camera]));
        assert_eq!(media(0b1100), Some(vec![Screen]));
        assert_eq!(media(0), None);
        assert_eq!(media(1 << 2), None);
        assert_eq!(media(1 | 1 << 9), None);
        assert_eq!(prompted(1 << 8), Some(vec![Location]));
        // Cookies inside other sites, together with something known.
        assert_eq!(prompted(1 << 8 | 1 << 20), None);
    }

    #[test]
    fn every_permission_has_a_setting_and_a_way_to_ask() {
        for permission in Permission::KEPT {
            assert!(setting(permission).is_some(), "{permission:?}");
            let asked = MEDIA.iter().chain(PROMPTS).any(|(_, p)| *p == permission);
            assert!(asked, "{permission:?}");
        }
        assert_eq!(lists().count(), Permission::KEPT.len());
    }

    #[test]
    fn a_lasting_decision_ends_the_one_for_this_visit() {
        let root = tempfile::tempdir().unwrap();
        for answer in [Answer::Block, Answer::AllowAlways] {
            let site = "https://a.test";
            let once = Once {
                list: vec![(site.into(), Camera), (site.into(), Location)],
                file: root.path().join("once.txt"),
            };
            once.save().unwrap();
            ONCE.set(once);
            decide(site, &[Camera, Microphone], &answer);
            assert!(!Once::has(site, Camera), "{answer:?} ends with the visit");
            assert!(Once::has(site, Location));
            let text = fs::read_to_string(root.path().join("once.txt")).unwrap();
            assert_eq!(read(&text), [(site.to_owned(), Location)]);
        }
    }

    #[test]
    fn the_note_for_the_next_start_is_read_back() {
        let root = tempfile::tempdir().unwrap();
        let mut once = Once {
            list: vec![
                ("https://a.test".into(), Camera),
                ("http://127.0.0.1:81".into(), Location),
            ],
            file: root.path().join("once.txt"),
        };
        once.save().unwrap();
        let text = fs::read_to_string(&once.file).unwrap();
        assert_eq!(read(&text), once.list);
        assert_eq!(read("nonsense\nfly https://a.test\ncamera"), []);
        once.list.clear();
        once.save().unwrap();
        assert!(!once.file.exists());
        once.save().unwrap();
    }
}
