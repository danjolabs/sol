//! The browser: a web page in a panel (WebView2, through gpui-webview). The
//! page is made the first time it is drawn. While it has the keyboard, Escape
//! goes to the page, not to Sol. It starts at its home page, or at an empty
//! page when none is set.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px, rgb,
    base::input::{Input, InputEvent, InputState},
};
use gpui_webview::WebView;
use serde_json::{Map, Value, json};
use wry::{WebContext, WebViewBuilder};

use super::{Entry, OwnSettings, Tool, ToolView};
use crate::{
    host::{WindowType, Place, data_dir},
    revision::Revision,
    ui::{setting_row, theme},
};

/// The empty page, shown with an empty address bar.
const BLANK: &str = "about:blank";
const HOME_KEY: &str = "home";

/// What outlives the view: the address, the home page and the WebView2 profile.
struct State {
    url: RefCell<String>,
    /// Bumped when the page navigates, so the address bar follows.
    navigated: Arc<Revision>,
    /// As typed in Settings; empty for none.
    home: RefCell<String>,
    context: RefCell<WebContext>,
}

impl State {
    fn set_url(&self, url: String) {
        if *self.url.borrow() != url {
            *self.url.borrow_mut() = url;
            self.navigated.bump();
        }
    }

    fn home_url(&self) -> String {
        normalize(&self.home.borrow())
    }
}

/// The browser tool, at the address in `saved` (`{ "url": ... }`), else at
/// its home page once settings are loaded.
pub fn tool(saved: Option<&Value>) -> Tool {
    let url = saved.and_then(|v| v["url"].as_str()).unwrap_or_default().to_string();
    let state = Rc::new(State {
        url: RefCell::new(url),
        navigated: Arc::default(),
        home: RefCell::default(),
        context: RefCell::new(WebContext::new(Some(data_dir().join("webview")))),
    });
    let saved_state = state.clone();
    let changed: Arc<Revision> = Arc::default();
    let (load_state, values_state, settings_state, settings_changed) =
        (state.clone(), state.clone(), state.clone(), changed.clone());
    Tool {
        entry: Entry {
            id: "browser",
            name: "Browser",
            place: Place::Right,
            places: &[Place::Left, Place::Right],
            window_type: WindowType::Popup,
        },
        view: Box::new(move |window, cx| Rc::new(cx.new(|cx| Browser::new(state.clone(), window, cx)))),
        page: None,
        start: None,
        save: None,
        state: Some(Box::new(move || json!({ "url": *saved_state.url.borrow() }))),
        settings: Some(OwnSettings {
            load: Box::new(move |values| {
                let home = values.get(HOME_KEY).and_then(Value::as_str).unwrap_or_default().trim().to_string();
                *load_state.home.borrow_mut() = home;
                if load_state.url.borrow().is_empty() {
                    let url = load_state.home_url();
                    *load_state.url.borrow_mut() = url;
                }
            }),
            values: Box::new(move || {
                let home = values_state.home.borrow().trim().to_string();
                let mut values = Map::new();
                if !home.is_empty() {
                    values.insert(HOME_KEY.into(), json!(home));
                }
                values
            }),
            schema: json!({
                HOME_KEY: { "type": "string", "description": "Where a new browser starts and Home goes; unset: an empty page" }
            }),
            changed,
            view: Box::new(move |window, cx| {
                cx.new(|cx| BrowserSettings::new(settings_state.clone(), settings_changed.clone(), window, cx)).into()
            }),
        }),
    }
}

/// `example.com` → `https://example.com`; anything with a scheme as is;
/// nothing → the empty page.
fn normalize(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        BLANK.to_string()
    } else if text.contains("://") || text.starts_with("about:") {
        text.to_string()
    } else {
        format!("https://{text}")
    }
}

/// What the address bar shows for `url`: nothing for the empty page.
fn shown_address(url: &str) -> String {
    if url == BLANK { String::new() } else { url.to_string() }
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
        if state.url.borrow().is_empty() {
            let url = state.home_url();
            *state.url.borrow_mut() = url;
        }
        let url = shown_address(&state.url.borrow());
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
                    let url = shown_address(&this.state.url.borrow());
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
            .child(self.button("home", "\u{E80F}", cx, |this, cx| {
                let home = this.state.home_url();
                this.go(&home, cx);
            }))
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

    /// The page, if it is up (WebView2 takes the keyboard natively), else the
    /// address bar, which the empty page also leaves it to.
    fn focus(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        let browser = self.read(cx);
        let blank = *browser.state.url.borrow() == BLANK;
        match browser.page.clone().filter(|_| !blank) {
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

/// The browser's rows in Settings: its home page.
pub struct BrowserSettings {
    home: Entity<InputState>,
    _change: Subscription,
}

impl BrowserSettings {
    fn new(state: Rc<State>, changed: Arc<Revision>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = state.home.borrow().clone();
        let home = cx.new(|cx| {
            InputState::new(window, cx).placeholder("None: an empty page").default_value(SharedString::from(home))
        });
        let change = cx.subscribe_in(&home, window, move |_, home, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                *state.home.borrow_mut() = home.read(cx).value().to_string();
                changed.bump();
            }
        });
        Self { home, _change: change }
    }
}

impl Render for BrowserSettings {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let field = div()
            .w(px(240.))
            .h(px(28.))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .text_size(px(12.))
            .child(Input::new(&self.home));
        setting_row("Home page", Some("Where a new browser starts and Home goes."), field.into_any_element(), false)
    }
}
