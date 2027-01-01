//! A small list of hosts that exist to follow people across sites. It was written by
//! hand for Ferrum from public knowledge of these companies and is not taken from any
//! filter list. It is no ad blocker: most advertising and every unknown tracker passes.
use crate::navigation::bare_host;

/// In alphabetical order, because lookups divide it in halves. An entry covers the host
/// and everything below it.
const TRACKERS: &[&str] = &[
    "2mdn.net",
    "2o7.net",
    "33across.com",
    "3lift.com",
    "adform.net",
    "adition.com",
    "adnxs.com",
    "adroll.com",
    "adsafeprotected.com",
    "adsrvr.org",
    "adtechus.com",
    "advertising.com",
    "agkn.com",
    "amazon-adsystem.com",
    "amplitude.com",
    "analytics.google.com",
    "analytics.tiktok.com",
    "analytics.twitter.com",
    "analytics.yahoo.com",
    "app-measurement.com",
    "appsflyer.com",
    "bat.bing.com",
    "bidswitch.net",
    "bizographics.com",
    "bluekai.com",
    "bounceexchange.com",
    "branch.io",
    "casalemedia.com",
    "chartbeat.com",
    "chartbeat.net",
    "clarity.ms",
    "connect.facebook.net",
    "contextweb.com",
    "crazyegg.com",
    "criteo.com",
    "criteo.net",
    "crwdcntrl.net",
    "ct.pinterest.com",
    "demdex.net",
    "dotomi.com",
    "doubleclick.net",
    "doubleverify.com",
    "everesttech.net",
    "exelator.com",
    "eyeota.net",
    "fullstory.com",
    "gemius.pl",
    "google-analytics.com",
    "googleadservices.com",
    "googlesyndication.com",
    "googletagmanager.com",
    "googletagservices.com",
    "heapanalytics.com",
    "hotjar.com",
    "hotjar.io",
    "id5-sync.com",
    "imrworldwide.com",
    "intentiq.com",
    "krxd.net",
    "lijit.com",
    "liveintent.com",
    "liveramp.com",
    "logrocket.com",
    "luckyorange.com",
    "mathtag.com",
    "mc.yandex.ru",
    "media.net",
    "mixpanel.com",
    "moatads.com",
    "mouseflow.com",
    "mxpnl.com",
    "nr-data.net",
    "omtrdc.net",
    "openx.net",
    "outbrain.com",
    "parsely.com",
    "permutive.com",
    "pippio.com",
    "pubmatic.com",
    "px.ads.linkedin.com",
    "quantcount.com",
    "quantserve.com",
    "quantummetric.com",
    "rfihub.com",
    "rlcdn.com",
    "rubiconproject.com",
    "scorecardresearch.com",
    "sharethis.com",
    "sharethrough.com",
    "simpli.fi",
    "sitescout.com",
    "smartadserver.com",
    "snap.licdn.com",
    "stackadapt.com",
    "statcounter.com",
    "taboola.com",
    "tapad.com",
    "teads.tv",
    "tr.snapchat.com",
    "tremorhub.com",
    "tribalfusion.com",
    "turn.com",
    "yieldmo.com",
    "zemanta.com",
];

/// The entry that covers a host in lower case.
fn entry(host: &str) -> Option<&'static str> {
    let mut rest = host;
    loop {
        if let Ok(at) = TRACKERS.binary_search(&rest) {
            return Some(TRACKERS[at]);
        }
        rest = rest.split_once('.')?.1;
    }
}

fn covers(entry: &str, host: &str) -> bool {
    host.strip_suffix(entry)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// Whether a page may not ask this host. Both are in lower case. People who visit the
/// company itself get its page.
pub fn is_tracker(host: &str, page: &str) -> bool {
    entry(host).is_some_and(|entry| !covers(bare_host(page), entry) && !covers(entry, page))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_everything_below_them_are_found() {
        assert!(TRACKERS.is_sorted());
        for host in ["doubleclick.net", "stats.g.doubleclick.net", "mc.yandex.ru"] {
            assert!(is_tracker(host, "news.test"), "{host}");
        }
        for host in [
            "notdoubleclick.net",
            "doubleclick.net.example.org",
            "yandex.ru",
            "google.com",
            "net",
            "",
            "127.0.0.1",
        ] {
            assert!(!is_tracker(host, "news.test"), "{host}");
        }
    }

    #[test]
    fn a_company_can_be_visited() {
        assert!(!is_tracker("cdn.hotjar.com", "www.hotjar.com"));
        assert!(!is_tracker("bat.bing.com", "www.bing.com"));
        assert!(is_tracker("bat.bing.com", "shop.test"));
    }

    #[test]
    #[ignore = "a measurement"]
    fn measure() {
        let hosts = [
            "static.news.test",
            "a.very.long.host.name.example.org",
            "stats.g.doubleclick.net",
            "cdn.jsdelivr.net",
        ];
        let rounds = 1_000_000;
        let start = std::time::Instant::now();
        let mut hits = 0_u32;
        for _ in 0..rounds {
            for host in hosts {
                hits += u32::from(is_tracker(std::hint::black_box(host), "www.news.test"));
            }
        }
        let each = start.elapsed().as_nanos() / (rounds * hosts.len() as u128);
        println!("{each} ns per request, {hits} found");
    }
}
