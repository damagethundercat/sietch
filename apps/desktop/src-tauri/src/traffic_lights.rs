//! Keep the native controls aligned with the macOS web titlebar.

#[cfg(any(target_os = "macos", test))]
mod geometry {
    pub const HEIGHT: f64 = 42.0;
    pub const LEFT: f64 = 16.0;
    // Tao and Wry add this to the close button height to size the container.
    pub const TAO_EXTRA_HEIGHT: f64 = HEIGHT - 12.0;

    pub fn container_y(parent_height: f64, flipped: bool) -> f64 {
        if flipped {
            0.0
        } else {
            parent_height - HEIGHT
        }
    }

    pub fn button_origin(index: usize, height: f64) -> (f64, f64) {
        (LEFT + 20.0 * index as f64, (HEIGHT - height) / 2.0)
    }

    #[test]
    fn standard_controls_have_symmetric_padding() {
        assert_eq!(12.0 + TAO_EXTRA_HEIGHT, HEIGHT);
        assert_eq!(
            [0, 1, 2].map(|i| button_origin(i, 12.0)),
            [(16.0, 15.0), (36.0, 15.0), (56.0, 15.0)]
        );
        assert_eq!(button_origin(2, 12.0).0 + 12.0, 68.0);
    }

    #[test]
    fn top_edge_tracks_resize_and_button_center_tracks_native_size() {
        assert_eq!(container_y(920.0, false), 878.0);
        assert_eq!(container_y(600.5, false), 558.5);
        assert_eq!(container_y(920.0, true), 0.0);
        for height in [12.0, 13.0, 14.0] {
            assert_eq!(button_origin(0, height).1 + height / 2.0, 21.0);
        }
    }
}

#[cfg(target_os = "macos")]
pub use geometry::{HEIGHT, LEFT, TAO_EXTRA_HEIGHT};
#[cfg(target_os = "macos")]
pub use macos::{apply, install};

#[cfg(not(target_os = "macos"))]
pub fn install(_: &tauri::WebviewWindow) {}
#[cfg(not(target_os = "macos"))]
pub fn apply(_: &tauri::Window) {}

#[cfg(target_os = "macos")]
mod macos {
    use super::geometry::*;
    use block2::RcBlock;
    use objc2::{
        rc::Retained,
        runtime::{AnyObject, NSObjectProtocol, ProtocolObject},
        MainThreadMarker,
    };
    use objc2_app_kit::{
        NSView, NSViewFrameDidChangeNotification, NSWindow, NSWindowButton,
        NSWindowDidExitFullScreenNotification, NSWindowStyleMask, NSWindowWillCloseNotification,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSNotificationName};
    use std::{cell::RefCell, collections::HashMap, ptr::NonNull};

    // Tokens and views never leave the AppKit thread. Blocks capture no window or view.
    thread_local! {
        static OBSERVERS: RefCell<HashMap<*const NSWindow, Observers>> = RefCell::default();
    }

    struct Observers {
        container: Retained<NSView>,
        tokens: [Retained<ProtocolObject<dyn NSObjectProtocol>>; 3],
    }

    impl Drop for Observers {
        fn drop(&mut self) {
            let center = NSNotificationCenter::defaultCenter();
            for token in &self.tokens {
                // SAFETY: these are the same center's retained registration tokens.
                unsafe { center.removeObserver((**token).as_ref()) };
            }
        }
    }

    fn observe(
        name: &NSNotificationName,
        object: &AnyObject,
        callback: fn(&AnyObject),
    ) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
        let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
            if MainThreadMarker::new().is_some() {
                // SAFETY: the center supplies a live notification for this invocation.
                if let Some(object) = unsafe { notification.as_ref() }.object() {
                    callback(&object);
                }
            }
        });
        // SAFETY: filter on the posting AppKit object, deliver synchronously on
        // the posting thread, and capture only a sendable function pointer.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(name),
                Some(object),
                None,
                &block,
            )
        }
    }

    fn watch(window: &NSWindow, container: Retained<NSView>) {
        let key = window as *const NSWindow;
        if OBSERVERS.with(|all| {
            all.borrow()
                .get(&key)
                .is_some_and(|o| std::ptr::eq(&*o.container, &*container))
        }) {
            return;
        }
        container.setPostsFrameChangedNotifications(true);
        // SAFETY: these are AppKit's immutable notification name constants.
        let tokens = unsafe {
            [
                observe(NSViewFrameDidChangeNotification, &container, |object| {
                    if let Some(window) = object.downcast_ref::<NSView>().and_then(NSView::window) {
                        layout(&window);
                    }
                }),
                observe(NSWindowDidExitFullScreenNotification, window, |object| {
                    if let Some(window) = object.downcast_ref::<NSWindow>() {
                        layout(window);
                    }
                }),
                observe(NSWindowWillCloseNotification, window, |object| {
                    if let Some(window) = object.downcast_ref::<NSWindow>() {
                        OBSERVERS.with(|all| all.borrow_mut().remove(&(window as *const NSWindow)));
                    }
                }),
            ]
        };
        OBSERVERS.with(|all| {
            all.borrow_mut()
                .insert(key, Observers { container, tokens })
        });
    }

    fn layout(window: &NSWindow) {
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return;
        }

        let [Some(close), Some(minimize), Some(zoom)] = [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ]
        .map(|kind| window.standardWindowButton(kind)) else {
            return;
        };
        // SAFETY: inspect the live standard button hierarchy on the main thread.
        let Some(bar) = (unsafe { close.superview() }) else {
            return;
        };
        let Some(container) = (unsafe { bar.superview() }) else {
            return;
        };
        let Some(parent) = (unsafe { container.superview() }) else {
            return;
        };
        watch(window, container.clone());

        let bounds = parent.bounds();
        let mut frame = container.frame();
        frame.origin.y = bounds.origin.y + container_y(bounds.size.height, parent.isFlipped());
        frame.size.height = HEIGHT;
        // setFrame can synchronously notify us again. Only write changed frames.
        if frame != container.frame() {
            container.setFrame(frame);
        }
        for (i, button) in [close, minimize, zoom].iter().enumerate() {
            let mut rect = button.frame();
            let (x, y) = button_origin(i, rect.size.height);
            rect.origin.x = x;
            rect.origin.y = y;
            // The button's immediate parent can be offset within the container.
            let target = bar.convertRect_fromView(rect, Some(&container));
            if target.origin != button.frame().origin {
                button.setFrameOrigin(target.origin);
            }
        }
    }

    fn update(ptr: tauri::Result<*mut std::ffi::c_void>) {
        let (Some(_mtm), Ok(ptr)) = (MainThreadMarker::new(), ptr) else {
            return;
        };
        // SAFETY: Tauri returns this live window's NSWindow on the main thread.
        if let Some(window) = unsafe { Retained::retain(ptr.cast::<NSWindow>()) } {
            layout(&window);
        }
    }

    pub fn install(window: &tauri::WebviewWindow) {
        let native = window.clone();
        let _ = window.run_on_main_thread(move || update(native.ns_window()));
    }

    pub fn apply(window: &tauri::Window) {
        update(window.ns_window());
    }
}
