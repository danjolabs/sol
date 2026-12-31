//! Sol's main window: an app-drawn title bar, the page list (a page per tool
//! that has one, then Settings) and the page. Closing it leaves Sol running.

use gpui_kit::{
    AnyElement, AnyView, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, div, prelude::FluentBuilder as _, px, rgb, rgba,
};

mod settings;

use sol_core::{Tool, ui::theme};

use super::Shared;
use settings::SettingsView;

struct PageEntry {
    /// A tool id, or `settings`.
    id: &'static str,
    label: &'static str,
    view: AnyView,
}

pub struct MainView {
    state: Shared,
    pages: Vec<PageEntry>,
    /// Index into `pages`.
    page: usize,
    /// The last page request (`SolState::page_request`) acted on.
    seen_request: u64,
}

impl MainView {
    pub fn new(state: Shared, tools: &[Tool], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut pages: Vec<PageEntry> = tools
            .iter()
            .filter_map(|tool| {
                let page = tool.page.as_ref()?;
                Some(PageEntry {
                    id: tool.entry.id,
                    label: page.label,
                    view: (page.make)(window, cx),
                })
            })
            .collect();
        // Last: the nav pins it to the bottom.
        let own_settings = tools
            .iter()
            .filter_map(|tool| {
                let settings = tool.settings.as_ref()?;
                let view = (settings.view)(window, cx);
                Some((tool.entry.id.to_string(), (settings.title, view)))
            })
            .collect();
        let notifiers = tools
            .iter()
            .filter_map(|tool| {
                let notifies = tool.notifies.as_ref()?;
                let notifier = settings::Notifier {
                    sample: notifies.sample.clone(),
                    enabled: notifies.enabled.clone(),
                    view: (notifies.view)(window, cx),
                };
                Some((tool.entry.id.to_string(), notifier))
            })
            .collect();
        let settings = cx.new(|cx| SettingsView::new(state.clone(), own_settings, notifiers, cx));
        pages.push(PageEntry {
            id: "settings",
            label: "Settings",
            view: settings.into(),
        });

        // Asked for a page while open (tray → Settings).
        let revision = state.borrow().revision.clone();
        cx.spawn(async move |this, cx| {
            let mut seen = revision.get();
            loop {
                seen = revision.changed(seen).await;
                if this.update(cx, |this, cx| this.follow_request(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let mut this = Self {
            state,
            pages,
            page: 0,
            seen_request: 0,
        };
        // Opened for a page (tray → Settings): start there.
        this.follow_request(cx);
        this
    }

    /// Switches to the requested page, once per request.
    fn follow_request(&mut self, cx: &mut Context<Self>) {
        let (id, page) = self.state.borrow().page_request.clone();
        if id == self.seen_request {
            return;
        }
        self.seen_request = id;
        if let Some(index) = self.pages.iter().position(|p| p.id == page)
            && index != self.page
        {
            self.page = index;
            cx.notify();
        }
    }

    /// The tools' pages, scrolling, and Settings (the last of `pages`) pinned below.
    fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.pages.len() - 1;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("nav-tools")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .p(px(8.))
                    .gap(px(2.))
                    .children((0..settings).map(|index| self.nav_item(index, cx))),
            )
            .child(
                div()
                    .flex_none()
                    .p(px(8.))
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .child(self.nav_item(settings, cx)),
            )
    }

    fn nav_item(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.pages[index];
        let on = index == self.page;
        div()
            .id(SharedString::from(format!("nav-{}", page.id)))
            .flex_none()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(5.))
            .text_size(px(13.))
            .truncate()
            .map(|el| if on { el.bg(rgba(theme::SELECTED)) } else { el })
            .text_color(rgb(if on { theme::FOREGROUND } else { theme::MUTED }))
            .hover(|s| s.bg(rgba(theme::HOVER)).text_color(rgb(theme::FOREGROUND)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = index;
                cx.notify();
            }))
            .child(page.label)
            .into_any_element()
    }
}

/// Drag strip and caption buttons. macOS keeps its native traffic lights on the left.
pub(super) fn title_bar(title: SharedString) -> impl IntoElement {
    // Segoe Fluent Icons: ChromeMinimize, ChromeMaximize, ChromeClose.
    let caption = |area: WindowControlArea, glyph: &'static str, hover: u32, hover_text: u32| {
        div()
            .id(SharedString::from(format!("caption-{area:?}")))
            .window_control_area(area)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .font_family("Segoe Fluent Icons")
            .text_size(px(10.))
            .text_color(rgb(theme::MUTED))
            .hover(move |style| style.bg(rgba(hover)).text_color(rgb(hover_text)))
            .child(glyph)
    };
    div()
        .h(px(32.))
        .flex_none()
        .flex()
        .bg(rgb(theme::CHROME))
        .border_b_1()
        .border_color(rgb(theme::BORDER))
        .when(cfg!(target_os = "macos"), |el| {
            el.child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .w(px(80.))
                    .h_full()
                    .flex_none(),
            )
        })
        .child(
            div()
                .window_control_area(WindowControlArea::Drag)
                .flex_1()
                .h_full()
                .pl(px(12.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(rgb(theme::MUTED))
                .child(title),
        )
        .when(cfg!(windows), |el| {
            el.child(caption(
                WindowControlArea::Min,
                "\u{E921}",
                theme::HOVER,
                theme::FOREGROUND,
            ))
            .child(caption(
                WindowControlArea::Max,
                "\u{E922}",
                theme::HOVER,
                theme::FOREGROUND,
            ))
            .child(caption(
                WindowControlArea::Close,
                "\u{E8BB}",
                0xc42b1cff,
                0xffffff,
            ))
        })
}

impl Render for MainView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.pages[self.page].view.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BACKGROUND))
            .text_color(rgb(theme::FOREGROUND))
            .child(title_bar(sol_identity::NAME.into()))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .w(px(200.))
                            .h_full()
                            .flex_none()
                            .bg(rgb(theme::CHROME))
                            .border_r_1()
                            .border_color(rgb(theme::BORDER))
                            .child(self.nav(cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(page),
                    ),
            )
    }
}
