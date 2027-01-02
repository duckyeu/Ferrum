# Ferrum design record

The web page is the brightest and largest thing in the window. Everything else is a quiet frame around it: graphite in the dark theme, warm grey in the light one, one accent used sparingly. This page describes what is built. `crates/ferrum-shell/src/theme.rs` holds the values, `crates/ferrum-ui` the toolkit.

## Surfaces

| Token | Dark | Light | Use |
| --- | --- | --- | --- |
| window | #101113 | #e9e9e6 | Frame with tabs and toolbar |
| page | #18191b | #fbfbfa | Ferrum's own pages |
| group | #1e1f21 | #ffffff | Rows that belong together |
| raised | #232427 | #ffffff | Menus, suggestions, find bar, messages, questions of a page |
| tab | #242528 | #ffffff | Selected tab |
| field | #1d1e20 | #f7f7f5 | Text fields |

Private windows use the same steps in a violet tint and are always dark. Lines are white or black at 8 to 10 % opacity, outlines at 16 to 20 %. Only things that float above a page have a shadow. There are no gradients except the hue slider, which shows the hues it sets.

Text has three levels: text, soft and faint. The test `text_is_readable_with_every_accent_in_every_theme` requires 4.5:1 on every surface where they appear. The accent is moved in lightness until it has 4.5:1 on the hardest surface, so any custom hue stays readable. A Windows contrast theme replaces the whole palette with its own colours and has no translucent mixtures.

## Type, icons and shape

Segoe UI Variable carries the interface at 13 px, small text at 12 and 11, headings at 15. Bahnschrift is used only for page titles (28), the date on the new tab page (36) and measured figures (24). Icons are paths on a 16 px grid drawn by Ferrum, except the caption buttons, which come from the Windows symbol font.

Radii grow with the size of a thing: 4 for marks, 6 for controls, 8 for tabs and rows, 9 for the page, 10 for menus and groups. The address field is a pill.

Comfortable density has 32 px tabs and rows and a 40 px toolbar, compact 28 and 36. The gap around the page is 6 or 4.

## Layout

The page is a rounded card with a hairline border. The gap runs along both sides and the bottom. A maximized window has no gap and no round corners, so the scroll bar reaches the edge of the screen. The corners are painted over the page by the topmost layer of the window; Chromium's window stays rectangular. `content_bounds()` is exactly the rectangle inside the hairline.

With tabs beside the page the toolbar is the title bar. The sidebar has a row for a new tab, pinned tabs as a grid, the other tabs, and a foot with the number of tabs, the measured memory and buttons for History, Bookmarks, Downloads, Performance and Settings. `PLACES` in `sidebar.rs` lists these buttons. Icons only is 48 px wide. A small window narrows the sidebar so that the toolbar keeps 520 px, and shows icons only below 192 px, where its buttons would not fit. If less than 640 px are left beside the sidebar, the address field drops the star and the number on the shield before it drops the host.

A tab group is a tinted label in the colour of the group and a 2 px line: under the label and its tabs in the strip, beside its tabs in the sidebar. A group that hides its tabs shows their number. In the icons-only sidebar the label is that number. Group colours are made from hues and keep a contrast of 3:1 to their background.

Downloads, history and bookmarks are lists on hairlines with the same width, search field and row buttons. The progress of a download runs along its hairline. The list of saved passwords is built the same way, and a row opens its menu, so that every action has a name and a key. A shown password stands in a frame in the accent colour above the list, in the monospaced font, where `l`, `I`, `1`, `0` and `O` differ. The answer of Windows Hello appears in the line below the search or, while a form is open, in the form. Forms, tab search and dialogs share the surface, border, shadow and radius of menus; the action that carries a form out is the only filled button. A question of a page has the same surface and hangs below the address: a permission at the left under the sign of the site, a message in the middle. The choices for a permission all look the same, so that none is suggested. For unsaved changes, staying is the filled button.

The address field is centred between the buttons, at most 680 px wide. At rest it shows the host brightly and the rest of the address faintly; with the keyboard in it, it shows the complete address. Suggestions have the width of the field. The new tab page holds the only address field while it is shown.

## Motion

Springs are critically damped, can turn round at any moment and never overshoot. Three speeds exist: 80 ms for hover, press and fades, 160 ms for tabs, highlights and lists, 220 ms for the sidebar.

| What | How |
| --- | --- |
| Selected tab, segmented choice | One highlight slides to its new place |
| Tab groups | Label and line slide along with their tabs, the tabs after a hidden group close the gap |
| Tabs | New ones grow, closed ones shrink, neighbours follow, a dropped tab settles |
| Menus, suggestions, dialogs, forms, tab search, hints, messages, find bar | Fade in over a few pixels and fade out, done by the compositor without painting again |
| Ferrum's pages | Come in over 8 px within about 140 ms and can be used from the first frame |
| Sidebar | Slides over the page, which is resized once and not in every frame |

A spring stops when what is left is invisible: a five hundredth of its way, at most a fifth of a pixel. At rest nothing is painted and no timer runs, apart from the caret and the ring of a loading tab. Reduced motion, chosen in Ferrum or in Windows, shows every result at once.

## Cost

`cargo test --release -p ferrum-shell frame_times -- --ignored --nocapture` measures the time from an event to the finished picture of what changed, in a window of 2400 by 1500 pixels at 150 %, rasterized by the CPU. Medians on one Windows 11 machine with other work running, before (e775765) and after the redesign:

| Step | Before | After | Frames after |
| --- | ---: | ---: | ---: |
| Hover a tab | 0.88 ms | 0.84 ms | 22 |
| Select a tab, tabs at the top | 1.19 ms | 0.55 ms | 52 |
| Select a tab, tabs at the side | 1.91 ms | 0.49 ms | 42 |
| Slide the sidebar | 1.04 ms | 1.28 ms | 100 |
| Open one of Ferrum's pages | 2.48 ms | 2.73 ms | 22 |
| Open a menu | 0.93 ms | 0.05 ms | 42 |

Selecting a tab, opening a page and opening a menu were one single frame before and are animations now. The frame is cheaper or equal, the sum over the animation is higher. Opening a page paints about 84 % of the window in each of its frames. Single frames reached 48 ms while other programs were busy.

## Accessibility

Every control has a name, a role and a keyboard way to it; the tests read the whole interface through the consumer side of AccessKit after every step. Focus has a 2 px ring in the accent colour, only for keyboard use. Colour is never the only sign: a sleeping tab has a moon, an insecure page has a symbol and words. Hidden fields tell assistive technology only marks, and a shown password is announced without its text, because every program of the user can read what is announced.

## Limits

- The find bar and questions of a page are windows of their own, because they have to receive the pointer above Chromium's window. Their corners are cut by Windows without smoothing.
- The page itself has no shadow and no transition when tabs change, because its picture belongs to Chromium.
- Icons of websites are drawn as they are and can be hard to see on the frame.
- Tab titles in a crowded strip shrink to a few letters. The strip scrolls after that.
- Pictures were checked at 100, 150 and 200 % from the painter and in the real browser on a hidden desktop at 100 %, not on several physical monitors.
