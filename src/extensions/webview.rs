//! Embedded macOS WKWebView mounted in a GPUI window through `NativeView`.

use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;

#[cfg(target_os = "macos")]
use anyhow::{Context, anyhow};
#[cfg(target_os = "macos")]
use block2::RcBlock;
#[cfg(target_os = "macos")]
use gpui::NativeView;
#[cfg(target_os = "macos")]
use objc2::MainThreadMarker;
#[cfg(target_os = "macos")]
use objc2::MainThreadOnly as _;
#[cfg(target_os = "macos")]
use objc2::rc::Retained;
#[cfg(target_os = "macos")]
use objc2::runtime::AnyObject;
#[cfg(target_os = "macos")]
use objc2_foundation::{NSError, NSRect, NSString, NSURL, NSURLRequest};
#[cfg(target_os = "macos")]
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
#[cfg(target_os = "macos")]
use std::ptr::NonNull;

const PROBE_JS: &str = r#"JSON.stringify({title: document.title, readyState: document.readyState, url: location.href, text: (document.body && document.body.innerText ? document.body.innerText.slice(0, 300) : ""), graphNodes: document.querySelectorAll(".react-flow__node").length, graphEdges: document.querySelectorAll(".react-flow__edge").length})"#;

#[derive(Clone, Debug, Default)]
pub struct WebViewStatus {
    pub url: String,
    pub probe: Option<Value>,
    pub error: Option<String>,
    pub sequence: u64,
}

pub struct WebView {
    state: Rc<RefCell<WebViewStatus>>,
    // NativeView drops first so the platform detaches the view before WKWebView is released.
    #[cfg(target_os = "macos")]
    native: NativeView,
    #[cfg(target_os = "macos")]
    webview: Retained<WKWebView>,
}

impl WebView {
    pub fn new(
        url: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> anyhow::Result<Self> {
        #[cfg(target_os = "macos")]
        {
            let mtm = MainThreadMarker::new()
                .ok_or_else(|| anyhow!("task graph WebView must be created on the main thread"))?;
            let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
            let webview = unsafe {
                WKWebView::initWithFrame_configuration(
                    WKWebView::alloc(mtm),
                    NSRect::ZERO,
                    &configuration,
                )
            };
            let view_ptr = NonNull::new((&*webview as *const WKWebView).cast_mut().cast())
                .ok_or_else(|| anyhow!("WKWebView returned a null view pointer"))?;
            let native = unsafe { NativeView::new(view_ptr, window, cx) }
                .context("cannot attach the task graph WebView")?;
            let this = Self {
                state: Rc::new(RefCell::new(WebViewStatus {
                    url: url.to_owned(),
                    ..Default::default()
                })),
                native,
                webview,
            };
            this.load(url)?;
            Ok(this)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (url, window, cx);
            Err(anyhow::anyhow!("embedded WebView is only available on macOS"))
        }
    }

    pub fn load(&self, url: &str) -> anyhow::Result<()> {
        #[cfg(target_os = "macos")]
        {
            let ns_url = NSURL::URLWithString(&NSString::from_str(url))
                .ok_or_else(|| anyhow!("invalid WebView URL: {url}"))?;
            let request = NSURLRequest::requestWithURL(&ns_url);
            let _ = unsafe { self.webview.loadRequest(&request) };
            self.state.borrow_mut().url = url.to_owned();
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = url;
            Err(anyhow::anyhow!("embedded WebView is only available on macOS"))
        }
    }

    pub fn probe(&self) {
        #[cfg(target_os = "macos")]
        {
            let state = self.state.clone();
            let script = NSString::from_str(PROBE_JS);
            let handler = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
                let mut status = state.borrow_mut();
                status.sequence += 1;
                if let Some(error) = unsafe { error.as_ref() } {
                    status.probe = None;
                    status.error = Some(error.localizedDescription().to_string());
                    return;
                }
                if result.is_null() {
                    status.probe = None;
                    status.error = Some("evaluateJavaScript returned no result".to_owned());
                    return;
                }
                let text = unsafe { (&*result).downcast_ref::<NSString>() }
                    .map(|text| text.to_string());
                status.error = None;
                status.probe = text.as_deref().and_then(|text| serde_json::from_str::<Value>(text).ok())
                    .or_else(|| text.map(Value::String));
            });
            unsafe { self.webview.evaluateJavaScript_completionHandler(&script, Some(&handler)) };
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut status = self.state.borrow_mut();
            status.sequence += 1;
            status.probe = None;
            status.error = Some("embedded WebView is only available on macOS".to_owned());
        }
    }

    pub fn status(&self) -> WebViewStatus {
        self.state.borrow().clone()
    }

    pub fn native_view(&self) -> gpui::NativeView {
        #[cfg(target_os = "macos")]
        {
            self.native.clone()
        }
        #[cfg(not(target_os = "macos"))]
        {
            unreachable!("embedded WebView is only available on macOS")
        }
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            self.webview.stopLoading();
        }
    }
}
