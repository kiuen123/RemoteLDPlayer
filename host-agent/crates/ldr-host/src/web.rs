//! The web app inside the window. Its WebView2 processes end when the `WebView` is dropped.
use std::{num::NonZeroIsize, path::Path};

use anyhow::{Context, Result};
use ldr_agent::config::Config;
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use webview2_com::{CoTaskMemPWSTR, ContainsFullScreenElementChangedEventHandler};
use windows::Win32::Foundation::{HWND, RECT};
use wry::{
    NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewExtWindows,
    dpi::{PhysicalPosition, PhysicalSize},
};

struct Parent(HWND);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0.0 as isize).ok_or(HandleError::Unavailable)?;
        // SAFETY: the caller of `open` passes its live window.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd)))
        })
    }
}

/// The page comes straight from the agent, which only answers origins it was told about.
pub fn page_url(cfg: &Config) -> String {
    let local = format!("http://localhost:{}", cfg.bind.port());
    match cfg.allowed_origins.first() {
        Some(first) if !cfg.allowed_origins.contains(&local) => first.clone(),
        _ => local,
    }
}

/// Links must not turn this window, which has no address bar, into a browser for other sites.
fn is_ours(origin: &str, url: &str) -> bool {
    url.strip_prefix(origin)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn bounds(area: RECT) -> Rect {
    Rect {
        position: PhysicalPosition::new(area.left, area.top).into(),
        size: PhysicalSize::new(area.right - area.left, area.bottom - area.top).into(),
    }
}

/// Handles messages while it waits, so the caller must expect to be called again meanwhile.
pub fn open(
    window: HWND,
    origin: &str,
    data: &Path,
    area: RECT,
    on_fullscreen: impl Fn(bool) + 'static,
    on_command: impl Fn(&str) + 'static,
) -> Result<WebView> {
    let (ours, sender) = (origin.to_owned(), origin.to_owned());
    let mut context = WebContext::new(Some(data.to_owned()));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_bounds(bounds(area))
        .with_navigation_handler(move |url| is_ours(&ours, &url))
        .with_ipc_handler(move |message| {
            if is_ours(&sender, &message.uri().to_string()) {
                on_command(message.body());
            }
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_url(origin)
        .build_as_child(&Parent(window))
        .context("WebView2")?;
    let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |view, _| {
        if let Some(view) = view {
            let mut full = Default::default();
            // SAFETY: a live WebView2 object on its own thread, and a place for the answer.
            unsafe { view.ContainsFullScreenElement(&mut full)? };
            on_fullscreen(full.as_bool());
        }
        Ok(())
    }));
    // SAFETY: as above. The handler lives as long as the web view.
    unsafe {
        view.webview()
            .add_ContainsFullScreenElementChanged(&handler, &mut 0)
    }?;
    Ok(view)
}

/// Answers the settings page.
pub fn tell(view: &WebView, autostart: bool) {
    let json = format!(r#"{{"autostart":{autostart}}}"#);
    let json = CoTaskMemPWSTR::from(json.as_str());
    // SAFETY: a live WebView2 object on its own thread; the string outlives the call.
    let _ = unsafe {
        view.webview()
            .PostWebMessageAsJson(*json.as_ref().as_pcwstr())
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_of_the_agent_open_inside() {
        let ours = |url| is_ours("http://localhost:8443", url);
        assert!(ours("http://localhost:8443"));
        assert!(ours("http://localhost:8443/view/ld9:3"));
        assert!(!ours("http://localhost:84430/"));
        assert!(!ours("http://localhost:8443@evil.example/"));
        assert!(!ours("https://example.com/"));
    }

    #[test]
    fn the_page_is_an_origin_that_the_agent_accepts() {
        let url = |origins: &[&str]| {
            let allowed_origins = origins.iter().map(ToString::to_string).collect();
            page_url(&Config {
                allowed_origins,
                ..Config::default()
            })
        };
        assert_eq!(
            url(&["http://localhost:8088", "http://localhost:8443"]),
            "http://localhost:8443"
        );
        assert_eq!(url(&["https://pc.ts.net"]), "https://pc.ts.net");
    }
}
