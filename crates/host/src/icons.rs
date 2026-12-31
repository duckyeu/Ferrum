//! Same-origin page icons. Chromium decodes the image in its normal pipeline.
//! Do not turn a page-provided icon list into arbitrary browser-process requests.
use crate::{
    client::Target,
    events::{Event, Events, Key, Notice},
};
use cef::*;
use ferrum_contract::Icon;
use ferrum_core::navigation::{MAX_URL_BYTES, WebUrl};
use std::sync::{Arc, atomic::Ordering};

fn choose(icons: &mut CefStringList, origin: &WebUrl) -> Option<WebUrl> {
    let list: *mut sys::_cef_string_list_t = icons.into();
    if list.is_null() {
        return None;
    }
    // SAFETY: CEF owns this non-null list for the callback duration. Limit work
    // to the first eight entries. Each copied UTF-16 value is released by its
    // owning CefString before returning, including overlong or malformed input.
    unsafe {
        for index in 0..sys::cef_string_list_size(list).min(8) {
            let mut item = CefString::from("");
            let raw: *mut sys::_cef_string_utf16_t = (&mut item).into();
            if !raw.is_null()
                && sys::cef_string_list_value(list, index, raw) > 0
                && (*raw).length <= MAX_URL_BYTES
                && let Some(url) = WebUrl::parse(&item.to_string())
                && origin.same_origin(&url)
            {
                return Some(url);
            }
        }
    }
    None
}

pub fn request(target: &Target, browser: &Browser, icons: &mut CefStringList) {
    let visit = target
        .navigations
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .current()
        .cloned();
    let Some(visit) = visit else { return };
    let Some(host) = browser.host() else { return };
    let Some(icon) = choose(icons, &visit.url) else {
        return;
    };
    if target.icon_requested.swap(visit.serial, Ordering::AcqRel) == visit.serial {
        return;
    }
    let mut handler = Decoded::new(target.key, target.bus.clone(), visit.serial, icon.clone());
    // is_favicon disables sending and receiving cookies. Honor the normal cache.
    host.download_image(
        Some(&CefString::from(icon.as_str())),
        1,
        32,
        0,
        Some(&mut handler),
    );
}

fn pixels(image: &Image) -> Option<Icon> {
    if image.is_empty() != 0 || image.width() > 64 || image.height() > 64 {
        return None;
    }
    let (mut width, mut height) = (0, 0);
    let bitmap = image.as_bitmap(
        1.0,
        ColorType::BGRA_8888,
        AlphaType::PREMULTIPLIED,
        Some(&mut width),
        Some(&mut height),
    )?;
    if !(1..=64).contains(&width) || !(1..=64).contains(&height) {
        return None;
    }
    let size = (width * height * 4) as usize;
    if bitmap.size() != size {
        return None;
    }
    let mut bgra = vec![0; size];
    (bitmap.data(Some(&mut bgra), 0) == size).then_some(Icon {
        width: width as u32,
        height: height as u32,
        bgra,
    })
}

wrap_download_image_callback! {
    struct Decoded { key: Key, bus: Events, serial: u64, expected: WebUrl }
    impl DownloadImageCallback {
        fn on_download_image_finished(&self, url: Option<&CefString>, status: i32, image: Option<&mut Image>) {
            if (200..300).contains(&status)
                && url.and_then(|s| WebUrl::parse(&s.to_string())).as_ref() == Some(&self.expected)
                && let Some(icon) = image.as_deref().and_then(pixels) {
                self.bus.send(Event::Engine(self.key, Notice::Favicon(self.serial, Arc::new(icon))));
            }
        }
    }
}
