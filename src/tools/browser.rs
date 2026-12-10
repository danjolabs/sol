//! The overlay browser: a web page (claude.ai to start with) in a panel,
//! summoned over any app and dismissed back to it like the other tools.
//! WebView2 on Windows, through gpui-webview (wry).
//!
//! - The page is made the first time its panel shows it, so a browser that is
//!   on but never summoned doesn't start WebView2.
//! - Sign-ins persist: the profile lives in `%APPDATA%\sol\webview`.
//! - The last address is remembered in `%APPDATA%\sol\browser.json`.
//! - Escape doesn't reach Sol while the page has the keyboard (WebView2 takes
//!   it); the panel's hotkey still dismisses it.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px, rgb,
    base::input::{Input, InputEvent, InputState},
};
use gpui_webview::WebView;
use serde_json::json;
use wry::{WebContext, WebViewBuilder};

use super::{Entry, Tool, ToolView};
use crate::{
    host::{Place, data_dir},
    revision::Revision,
};

/// Where a new browser starts.
const HOME: &str = "https://claude.ai";

/// What outlives the view (moving the browser to another panel remakes it):
/// the address, and the WebView2 profile.
struct State {
    url: RefCell<String>,
    /// Changed since the last write.
    dirty: Cell<bool>,
    /// Bumped when the page navigates, so the address bar follows.
    navigated: Arc<Revision>,
    context: RefCell<WebContext>,
    path: PathBuf,
}

impl State {
    fn open() -> Rc<Self> {
        let path = data_dir().join("browser.json");
        let url = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|v| v["url"].as_str().map(str::to_string))
            .unwrap_or_else(|| HOME.into());
        Rc::new(Self {
            url: RefCell::new(url),
            dirty: Cell::new(false),
            navigated: Arc::default(),
            context: RefCell::new(WebContext::new(Some(data_dir().join("webview")))),
            path,
        })
    }

    fn set_url(&self, url: String) {
        if *self.url.borrow() != url {
            *self.url.borrow_mut() = url;
            self.dirty.set(true);
            self.navigated.bump();
        }
    }

    fn save(&self) -> anyhow::Result<()> {
        if !self.dirty.get() {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, json!({ "url": *self.url.borrow() }).to_string())?;
        self.dirty.set(false);
        Ok(())
    }
}

pub fn tool() -> Tool {
    let state = State::open();
    let save_state = state.clone();
    Tool {
        entry: Entry {
            id: "browser",
            name: "Browser",
            place: Place::Right,
            places: &[Place::Left, Place::Right],
            needs_focus: true,
        },
        view: Box::new(move |window, cx| Rc::new(cx.new(|cx| Browser::new(state.clone(), window, cx)))),
        page: None,
        start: None,
        save: Some(Box::new(move || save_state.save())),
    }
}

/// `example.com` → `https://example.com`; anything with a scheme as is.
fn normalize(text: &str) -> String {
    let text = text.trim();
    if text.contains("://") || text.starts_with("about:") { text.to_string() } else { format!("https://{text}") }
}

struct Browser {
    state: Rc<State>,
    address: Entity<InputState>,
    /// Made on first render (the panel shown).
    page: Option<Entity<WebView>>,
    error: Option<String>,
    _enter: Subscription,
}

impl Browser {
    fn new(state: Rc<State>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = state.url.borrow().clone();
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder("Address").default_value(SharedString::from(url)));
        let enter = cx.subscribe_in(&address, window, |this, address, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let url = normalize(&address.read(cx).value());
                this.go(&url, cx);
            }
        });

        // The page navigated (links, redirects): show where it went.
        let navigated = state.navigated.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut seen = navigated.get();
            loop {
                seen = navigated.changed(seen).await;
                let updated = this.update_in(cx, |this, window, cx| {
                    let url = this.state.url.borrow().clone();
                    this.address.update(cx, |address, cx| address.set_value(url, window, cx));
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self { state, address, page: None, error: None, _enter: enter }
    }

    fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.state.url.borrow().clone();
        let on_navigate = self.state.clone();
        let built = {
            let mut context = self.state.context.borrow_mut();
            let builder = WebViewBuilder::new_with_web_context(&mut context)
                .with_url(url)
                .with_navigation_handler(move |url| {
                    on_navigate.set_url(url);
                    true
                });
            WebView::build(builder, window, cx)
        };
        match built {
            Ok(page) => self.page = Some(cx.new(|_| page)),
            Err(error) => self.error = Some(format!("Could not start the browser: {error}")),
        }
    }

    fn go(&mut self, url: &str, cx: &mut Context<Self>) {
        self.state.set_url(url.to_string());
        if let Some(page) = &self.page {
            page.update(cx, |page, _| page.load_url(url));
        }
    }

    fn button(
        &self,
        id: &'static str,
        glyph: &'static str,
        cx: &mut Context<Self>,
        act: fn(&mut Browser, &mut Context<Browser>),
    ) -> impl IntoElement {
        div()
            .id(id)
            .w(px(26.))
            .h(px(26.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .font_family("Segoe Fluent Icons")
            .text_size(px(12.))
            .text_color(rgb(0x52525b))
            .hover(|style| style.bg(rgb(0xe4e4e7)))
            .on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
            .child(glyph)
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.page.is_none() && self.error.is_none() {
            self.open_page(window, cx);
        }
        // Segoe Fluent Icons: Back, Forward, Refresh, Home.
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(36.))
            .px(px(6.))
            .border_b_1()
            .border_color(rgb(0xe4e4e7))
            .child(self.button("back", "\u{E72B}", cx, |this, cx| {
                if let Some(page) = &this.page {
                    page.update(cx, |page, _| {
                        let _ = page.back();
                    });
                }
            }))
            .child(self.button("forward", "\u{E72A}", cx, |this, cx| {
                if let Some(page) = &this.page {
                    page.update(cx, |page, _| {
                        let _ = page.forward();
                    });
                }
            }))
            .child(self.button("reload", "\u{E72C}", cx, |this, cx| {
                if let Some(page) = &this.page {
                    let _ = page.read(cx).raw().reload();
                }
            }))
            .child(self.button("home", "\u{E80F}", cx, |this, cx| this.go(HOME, cx)))
            .child(div().flex_1().min_w_0().px(px(6.)).text_size(px(12.)).child(Input::new(&self.address)));

        div().size_full().flex().flex_col().child(bar).child(div().flex_1().min_h_0().map(|el| {
            match (&self.page, &self.error) {
                (Some(page), _) => el.child(page.clone()),
                (None, Some(error)) => {
                    el.p_4().text_sm().text_color(rgb(0xdc2626)).child(SharedString::from(error.clone()))
                }
                (None, None) => el,
            }
        }))
    }
}

impl ToolView for Entity<Browser> {
    fn view(&self) -> gpui_kit::AnyView {
        self.clone().into()
    }

    /// WebView2 is a native window: hide it while another tool has the panel.
    fn set_shown(&self, shown: bool, cx: &mut gpui_kit::App) {
        if let Some(page) = self.read(cx).page.clone() {
            page.update(cx, |page, _| if shown { page.show() } else { page.hide() });
        }
    }

    /// The page, if it is up (WebView2 takes the keyboard natively), else the address bar.
    fn focus(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        let browser = self.read(cx);
        match browser.page.clone() {
            Some(page) => {
                page.focus_handle(cx).focus(window, cx);
                let _ = page.read(cx).focus();
            }
            None => {
                let address = browser.address.clone();
                address.focus_handle(cx).focus(window, cx);
            }
        }
    }
}
