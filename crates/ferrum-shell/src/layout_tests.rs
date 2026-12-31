use crate::{layout::*, scene::*};
use ferrum_contract::{Command, Layout, Lifecycle, Page, Snapshot, Tab, TabId};

fn tabs(n: usize, layout: Layout) -> Snapshot {
    let mut snapshot = Snapshot::default();
    snapshot.settings.layout = layout;
    snapshot.active = TabId(n as u64);
    snapshot.tabs = (1..=n)
        .map(|id| Tab {
            id: TabId(id as u64),
            title: format!("Page {id}"),
            url: "https://example.test/".into(),
            page: Page::Web,
            zoom_percent: 100,
            lifecycle: if id == n {
                Lifecycle::Active
            } else {
                Lifecycle::Background
            },
            ..Tab::default()
        })
        .collect();
    snapshot
}

fn build(view: &Snapshot, width: i32, height: i32) -> Scene {
    LayoutContext {
        view,
        input: &Interaction {
            reveal_active: true,
            ..Default::default()
        },
        colors: Palette::theme(true),
        width,
        height,
    }
    .build()
}

#[test]
fn web_content_and_controls_do_not_overlap_at_supported_widths() {
    for layout in [Layout::Horizontal, Layout::Left, Layout::Right] {
        let mut view = tabs(512, layout);
        for compact in [true, false] {
            for collapsed in [true, false] {
                view.settings.compact = compact;
                view.settings.sidebar_collapsed = collapsed;
                for width in [600, 720, 1024, 1366, 2560] {
                    for dpi in [96, 120, 144, 192] {
                        let s = build(&view, width, 664);
                        assert!(s.end - s.start < 32);
                        assert!(s.end == 512 && s.start > 0);
                        assert!(s.hits.iter().any(|h| h.action == Action::Tab(view.active)));
                        let web = s.content.pixels(dpi);
                        let bar = s.address.pixels(dpi);
                        assert!(web.width >= 350 && web.height >= 560);
                        assert!(
                            bar.width >= 80
                                && bar.x >= web.x
                                && bar.x + bar.width <= web.x + web.width
                        );
                        assert!(bar.y + bar.height <= web.y);
                        if layout == Layout::Right {
                            assert_eq!(web.x, 0);
                            assert!(web.x + web.width <= s.strip.pixels(dpi).x);
                        }
                        if layout == Layout::Left {
                            assert_eq!(web.x, s.strip.pixels(dpi).width);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn select_and_close_have_distinct_targets() {
    let mut v = tabs(3, Layout::Horizontal);
    v.tabs[0].pinned = true;
    let s = build(&v, 860, 600);
    let id = v.active;
    let close = s
        .hits
        .iter()
        .find(|h| h.action == Action::Send(Command::CloseTab(id)))
        .unwrap()
        .rect;
    assert!(
        matches!(s.hit(close.x+6,close.y+6).map(|h|&h.action), Some(Action::Send(Command::CloseTab(t))) if *t==id)
    );
    assert!(matches!(s.hit(close.x-12,close.y+6).map(|h|&h.action),Some(Action::Tab(t)) if *t==id));
}

#[test]
fn internal_pages_are_local_and_fit_small_windows() {
    let mut view = tabs(1, Layout::Left);
    for page in [
        Page::NewTab,
        Page::Performance,
        Page::Error,
        Page::Settings,
        Page::History,
        Page::Bookmarks,
    ] {
        view.tabs[0].page = page;
        let s = build(&view, 680, 468);
        assert!(s.content.w > 320);
        if matches!(
            page,
            Page::NewTab | Page::Settings | Page::Bookmarks | Page::History
        ) {
            assert!(
                s.search
                    .is_some_and(|r| r.x >= s.content.x && r.x + r.w <= s.content.x + s.content.w)
            );
        }
    }
}
