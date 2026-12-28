//! The browser: a web page in a panel (WebView2, through gpui-webview). The
//! page is made the first time it is drawn. While it has the keyboard, Escape
//! goes to the page, not to Sol. It starts at its home page, or at an empty
//! page when none is set.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
    base::input::{Input, InputEvent, InputState},
    div,
    prelude::FluentBuilder as _,
    px, rgb,
};
use gpui_webview::WebView;
use serde_json::{Map, Value, json};
use sol_core::{
    Entry, OwnSettings, Place, Revision, Tool, ToolView, WindowType, data_dir,
    ui::{self, setting_row, theme},
};
use wry::{PageLoadEvent, WebContext, WebViewBuilder};

/// The empty page, shown with an empty address bar.
const BLANK: &str = "about:blank";
const HOME_KEY: &str = "home";

/// Tells Sol the main frame's new address when a page changes it without
/// loading a new page. The Navigation API's `currententrychange` covers every
/// way to do that (`navigation.navigate` with `intercept`, the History API,
/// the fragment); engines without it get the History API and fragment events.
/// The message can arrive before WebView2 has the new address, so it carries
/// the address itself.
const WATCH_ADDRESS: &str = r#"(() => {
    if (window.top !== window) return;
    const ping = () => window.ipc.postMessage(location.href);
    if (window.navigation) {
        navigation.addEventListener("currententrychange", ping);
        navigation.addEventListener("navigatesuccess", ping);
        return;
    }
    for (const name of ["pushState", "replaceState"]) {
        const original = history[name];
        history[name] = function (...args) {
            const result = original.apply(this, args);
            ping();
            return result;
        };
    }
    addEventListener("popstate", ping);
    addEventListener("hashchange", ping);
})();"#;

/// What outlives the view: the address, the home page and the WebView2 profile.
struct State {
    url: RefCell<String>,
    /// Bumped when the page navigates, so the address bar follows.
    navigated: Arc<Revision>,
    /// Bumped when the page may have changed its address without navigating,
    /// or a load ended somewhere else than it started.
    moved: Arc<Revision>,
    /// The address the page last reported, not yet shown.
    reported: RefCell<Option<String>>,
    /// As typed in Settings; empty for none.
    home: RefCell<String>,
    /// Made with the first page: WebKitGTK's needs GTK running, which it isn't
    /// yet when the tools are made.
    context: RefCell<Option<WebContext>>,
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
    let url = saved
        .and_then(|v| v["url"].as_str())
        .unwrap_or_default()
        .to_string();
    let state = Rc::new(State {
        url: RefCell::new(url),
        navigated: Arc::default(),
        moved: Arc::default(),
        reported: RefCell::default(),
        home: RefCell::default(),
        context: RefCell::default(),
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
        view: Box::new(move |window, cx| {
            Rc::new(BrowserHandle(
                cx.new(|cx| Browser::new(state.clone(), window, cx)),
            ))
        }),
        page: None,
        start: None,
        save: None,
        state: Some(Box::new(
            move || json!({ "url": *saved_state.url.borrow() }),
        )),
        settings: Some(OwnSettings {
            load: Box::new(move |values| {
                let home = values
                    .get(HOME_KEY)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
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
                cx.new(|cx| {
                    BrowserSettings::new(
                        settings_state.clone(),
                        settings_changed.clone(),
                        window,
                        cx,
                    )
                })
                .into()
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

/// `https://example.com:8080` of `https://example.com:8080/a?b#c`; none for
/// an address without a host, such as `about:blank`.
fn origin(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    (end > 0).then(|| &url[..scheme.len() + 3 + end])
}

/// What the address bar shows for `url`: nothing for the empty page.
fn shown_address(url: &str) -> String {
    if url == BLANK {
        String::new()
    } else {
        url.to_string()
    }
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
        let address = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Address")
                .default_value(SharedString::from(url))
        });
        let enter = cx.subscribe_in(
            &address,
            window,
            |this, address, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let url = normalize(&address.read(cx).value());
                    this.go(&url, cx);
                }
            },
        );

        // The page navigated (links, redirects): show where it went.
        let navigated = state.navigated.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut seen = navigated.get();
            loop {
                seen = navigated.changed(seen).await;
                let updated = this.update_in(cx, |this, window, cx| {
                    let url = shown_address(&this.state.url.borrow());
                    this.address
                        .update(cx, |address, cx| address.set_value(url, window, cx));
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        // The page changed its address in place. What it reported is taken
        // only within the origin WebView2 shows, since a page can't change
        // its origin without loading a new page: a page can't make up another
        // site's address. Not while the address bar has the keyboard, so
        // typing isn't overwritten.
        let moved = state.moved.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut seen = moved.get();
            loop {
                seen = moved.changed(seen).await;
                let updated = this.update_in(cx, |this, window, cx| {
                    if this.address.focus_handle(cx).is_focused(window) {
                        return;
                    }
                    let reported = this.state.reported.take();
                    let Some(Ok(current)) =
                        this.page.as_ref().map(|page| page.read(cx).raw().url())
                    else {
                        return;
                    };
                    let url = match reported {
                        Some(reported)
                            if origin(&reported).is_some_and(|o| origin(&current) == Some(o)) =>
                        {
                            reported
                        }
                        _ => current,
                    };
                    this.state.set_url(url);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            state,
            address,
            page: None,
            error: None,
            _enter: enter,
        }
    }

    fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // gpui-webview embeds pages in X11 windows only, and Sol's panels are
        // Wayland surfaces.
        if cfg!(target_os = "linux") {
            self.error = Some("The browser doesn't work on Linux yet.".into());
            return;
        }
        let url = self.state.url.borrow().clone();
        let on_navigate = self.state.clone();
        let (on_message, on_load) = (self.state.clone(), self.state.moved.clone());
        let built = {
            let mut context = self.state.context.borrow_mut();
            let context =
                context.get_or_insert_with(|| WebContext::new(Some(data_dir().join("webview"))));
            let builder = WebViewBuilder::new_with_web_context(context)
                .with_url(url)
                .with_initialization_script(WATCH_ADDRESS)
                .with_ipc_handler(move |request| {
                    *on_message.reported.borrow_mut() = Some(request.into_body());
                    on_message.moved.bump();
                })
                .with_on_page_load_handler(move |event, _| {
                    if let PageLoadEvent::Finished = event {
                        on_load.bump();
                    }
                })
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
            .child(ui::icon(glyph))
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
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .text_size(px(12.))
                    .child(Input::new(&self.address)),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1().min_h_0().map(|el| {
                match (&self.page, &self.error) {
                    (Some(page), _) => el.child(page.clone()),
                    (None, Some(error)) => el
                        .p_4()
                        .text_sm()
                        .text_color(rgb(0xdc2626))
                        .child(SharedString::from(error.clone())),
                    (None, None) => el,
                }
            }))
    }
}

/// The panel view as the host holds it.
struct BrowserHandle(Entity<Browser>);

impl ToolView for BrowserHandle {
    fn view(&self) -> gpui_kit::AnyView {
        self.0.clone().into()
    }

    /// WebView2 is a native window: hide it while another tool has the panel.
    fn set_shown(&self, shown: bool, cx: &mut gpui_kit::App) {
        if let Some(page) = self.0.read(cx).page.clone() {
            page.update(cx, |page, _| if shown { page.show() } else { page.hide() });
        }
    }

    /// The page, if it is up (WebView2 takes the keyboard natively), else the
    /// address bar, which the empty page also leaves it to.
    fn focus(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        let browser = self.0.read(cx);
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
    fn new(
        state: Rc<State>,
        changed: Arc<Revision>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let home = state.home.borrow().clone();
        let home = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("None: an empty page")
                .default_value(SharedString::from(home))
        });
        let change = cx.subscribe_in(&home, window, move |_, home, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                *state.home.borrow_mut() = home.read(cx).value().to_string();
                changed.bump();
            }
        });
        Self {
            home,
            _change: change,
        }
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
        setting_row(
            "Home page",
            Some("Where a new browser starts and Home goes."),
            field.into_any_element(),
            false,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::origin;

    #[test]
    fn origin_is_scheme_host_and_port() {
        assert_eq!(
            origin("https://example.com:8080/a?b#c"),
            Some("https://example.com:8080")
        );
        assert_eq!(
            origin("https://example.com#top"),
            Some("https://example.com")
        );
        assert_eq!(origin("https://example.com"), Some("https://example.com"));
        assert_eq!(origin("about:blank"), None);
        assert_eq!(origin("file:///C:/page.html"), None);
    }
}
