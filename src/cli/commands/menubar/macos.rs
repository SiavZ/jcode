// Purpose: Draw the macOS status item and refresh its session menu.
// Invariants: One helper per user holds the global lock. AppKit is used on the main thread only.
// Outbound module/file tree:
// src/cli/commands/menubar/macos.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: block2 [runtime]
// ├── external: libc [runtime]
// ├── external: objc2 [runtime]
// ├── external: objc2_app_kit [runtime]
// ├── external: objc2_foundation [runtime]
// ├── external: std [runtime]
// ├── src/cli/commands/menubar.rs
// ├── src/cli/commands/menubar/helper_process.rs
// └── src/cli/commands/menubar/sandbox.rs
use super::{
    counts_for_presence, format_menubar_summary, format_menubar_title,
    format_session_menu_item_title, load_user_root_session,
};
use crate::session::{self, SessionPresence};

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSCellImagePosition, NSColor, NSFont,
    NSFontWeightRegular, NSImage, NSImageSymbolConfiguration, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSArray, NSObject, NSString, NSUserDefaults, ns_string};

/// Poll interval for refreshing the counts (milliseconds).
const REFRESH_INTERVAL_MS: u64 = 1000;

/// A held singleton lock for the menu bar helper. Keeps the lock file open
/// for the whole process lifetime; the kernel releases the advisory lock
/// automatically when the process exits (including via `terminate:`).
struct SingletonLock {
    #[allow(dead_code)]
    file: std::fs::File,
}

/// Acquire the exclusive, system-wide "only one menu bar helper" lock.
///
/// Uses a non-blocking `flock(LOCK_EX | LOCK_NB)` on the *global*
/// `~/.jcode/menubar.lock` (see [`super::sandbox::global_menubar_dir`]) so the lock
/// is shared across every jcode process for this OS user, including ones
/// running with a sandboxed `$JCODE_HOME`. The menu bar itself is a single
/// per-login-session resource, so the guard must be global too.
///
/// Returns `Some(guard)` if we are the sole helper, or `None` if another
/// live helper already holds the lock (in which case the caller should exit
/// without creating a second status item). On any unexpected error we fall
/// back to `Some` so a transient filesystem issue never permanently hides
/// the indicator.
fn acquire_singleton_lock() -> Option<SingletonLock> {
    let dir = super::sandbox::global_menubar_dir()?;
    let lock_path = dir.join("menubar.lock");
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
    {
        Ok(file) => file,
        // If we cannot open the lock file at all, don't block the indicator.
        Err(_) => {
            return Some(SingletonLock {
                file: dummy_file()?,
            });
        }
    };

    // LOCK_NB makes this non-blocking.
    match jcode_sys::flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
        Ok(()) => Some(SingletonLock { file }),
        Err(err) => match err.raw_os_error() {
            // Another helper holds the lock: we are the duplicate, bail out.
            Some(libc::EWOULDBLOCK) => None,
            // Unexpected error: don't permanently suppress the indicator.
            _ => Some(SingletonLock { file }),
        },
    }
}

/// Open `/dev/null` as a stand-in lock handle for the rare case where the
/// real lock file cannot be created. Returns `None` only if even that
/// fails, in which case the caller proceeds without a guard.
fn dummy_file() -> Option<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .ok()
}

/// Autosave name under which macOS persists the status item's position.
const STATUS_ITEM_AUTOSAVE: &str = "jcode-menubar";

/// Number of fixed items at the end of the menu (separator, New Window,
/// separator, Quit). Session rows are inserted between the summary header
/// and this tail.
const MENU_TAIL_ITEMS: isize = 4;

define_class!(
       // SAFETY: NSObject has no subclassing requirements and MenuHandler
       // does not implement Drop.
       #[unsafe(super(NSObject))]
       #[thread_kind = MainThreadOnly]
       #[name = "JcodeMenubarHandler"]
       struct MenuHandler;

       impl MenuHandler {
           /// Open the clicked session (stored in the item's representedObject)
           /// in a new terminal window via `jcode --resume <id>`.
           #[unsafe(method(openSession:))]
           fn open_session(&self, sender: &NSMenuItem)
{
               let Some(object) = sender.representedObject() else {
                   return;
               };
               let Ok(session_id) = object.downcast::<NSString>() else {
                   return;
               };
               launch_jcode_window(vec!["--resume".to_string(), session_id.to_string()]);
           }

           /// Launch a brand-new jcode session in a new terminal window.
           #[unsafe(method(newWindow:))]
           fn new_window(&self, _sender: &NSMenuItem) {
               launch_jcode_window(Vec::new());
           }
       }
   );

impl MenuHandler {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: this is a freshly allocated NSObject subclass with initialized ivars.
        unsafe { msg_send![super(this), init] }
    }
}

/// Launch a jcode window off the main thread so slow terminal startup
/// (osascript / `open`) never blocks the menu bar UI.
fn launch_jcode_window(args: Vec<String>) {
    std::thread::spawn(move || {
        if let Err(err) = crate::setup_hints::launch_jcode_in_macos_terminal(&args) {
            crate::logging::warn(&format!(
                "menubar: failed to launch jcode window ({args:?}): {err}"
            ));
        }
    });
}

pub(super) fn run_status_item_app() {
    let mtm = MainThreadMarker::new()
        .expect("jcode menubar must run on the main thread (the process entry point)");

    // Defense in depth: a process running under an explicit test/temp marker
    // must never paint into the real user's menu bar. The real protection
    // against duplicates is `ensure_menubar_helper_running` (which refuses
    // to spawn from sandboxes) plus the global singleton lock below, but a
    // stray `jcode menubar` invoked directly inside a test harness should
    // still never realize a status item.
    if super::sandbox::running_in_menubar_sandbox()
        || !super::helper_process::menubar_enabled_in_config()
    {
        return;
    }

    // Enforce a single live menu bar helper. The process check in
    // `ensure_menubar_helper_running` is best-effort and can race or be
    // bypassed entirely (e.g. a self-dev `target/.../jcode` and the
    // installed `~/.local/bin/jcode` both spawn helpers, or a reload
    // re-runs startup). Without a hard guard each extra helper creates its
    // own NSStatusItem, so the user ends up with a duplicate menu bar item
    // per spawn. Acquire an exclusive advisory lock here; if another helper
    // already holds it, exit immediately before creating any UI. The
    // returned guard must stay alive for the whole process lifetime (it is
    // held by `_singleton_lock` until `app.run()` is terminated).
    let Some(_singleton_lock) = acquire_singleton_lock() else {
        return;
    };

    let app = NSApplication::sharedApplication(mtm);
    // Accessory: no Dock icon, no main menu, just a menu bar item.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let status_bar = NSStatusBar::systemStatusBar();
    let status_item: Retained<NSStatusItem> =
        status_bar.statusItemWithLength(NSVariableStatusItemLength);

    // Give the item a persistent identity and seed a sane preferred
    // position the first time. Without this, macOS appends brand-new
    // status items at the far left of the status area; if another app owns
    // an oversized status item (or the menu bar is crowded), a freshly
    // created item can be pushed completely off-screen and the user never
    // sees it. Seeding "NSStatusItem Preferred Position <name>" (distance
    // in points from the right screen edge) before the item is realized
    // places it among the system icons; afterwards macOS keeps tracking
    // the user's chosen position under the same key.
    let defaults = NSUserDefaults::standardUserDefaults();
    let pos_key = NSString::from_str(&format!(
        "NSStatusItem Preferred Position {STATUS_ITEM_AUTOSAVE}"
    ));
    if defaults.objectForKey(&pos_key).is_none() {
        defaults.setInteger_forKey(550, &pos_key);
    }
    status_item.setAutosaveName(Some(&NSString::from_str(STATUS_ITEM_AUTOSAVE)));

    // Style the button like a native menu bar extra: a template SF Symbol
    // (auto-adapts to light/dark menu bars and tinting) plus a compact
    // monospaced-digit count. Keeping the item narrow matters: macOS hides
    // wide status items first whenever the frontmost app's menus need the
    // space, which is why a verbose title appears and disappears depending
    // on which app is focused.
    let menu_bar_font_size = NSFont::menuBarFontOfSize(0.0).pointSize();
    // SAFETY: AppKit exports this immutable CGFloat font-weight constant.
    let regular_weight = unsafe { NSFontWeightRegular };
    let title_font =
        NSFont::monospacedDigitSystemFontOfSize_weight(menu_bar_font_size, regular_weight);
    if let Some(button) = status_item.button(mtm) {
        button.setImagePosition(NSCellImagePosition::ImageTrailing);
        if let Some(icon) = status_icon(false) {
            button.setImage(Some(&icon));
        }
        button.setFont(Some(&title_font));
    }

    // The target of menu item actions. NSMenuItem holds its target weakly,
    // so keep a strong reference alive in the refresh closure below.
    let handler = MenuHandler::new(mtm);

    // Build the dropdown menu: summary header, dynamic session rows, then
    // a fixed tail (New Window / Quit).
    let menu = NSMenu::new(mtm);
    let summary_item = NSMenuItem::new(mtm);
    summary_item.setEnabled(false);
    menu.addItem(&summary_item);

    menu.addItem(&NSMenuItem::separatorItem(mtm));
    // SAFETY: the retained handler implements newWindow: with the NSMenuItem action ABI.
    let new_window_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("New jcode Window"),
            Some(sel!(newWindow:)),
            ns_string!("n"),
        )
    };
    // SAFETY: handler is retained by the refresh closure for the weak menu target's lifetime.
    unsafe { new_window_item.setTarget(Some(&handler)) };
    menu.addItem(&new_window_item);
    menu.addItem(&NSMenuItem::separatorItem(mtm));

    // SAFETY: terminate: uses the standard NSApplication responder action ABI.
    let quit_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("Quit jcode menu bar"),
            Some(objc2::sel!(terminate:)),
            ns_string!("q"),
        )
    };
    menu.addItem(&quit_item);
    status_item.setMenu(Some(&menu));

    let last_sessions: RefCell<Vec<SessionPresence>> = RefCell::new(Vec::new());
    // Streaming state the icon was last built for, so the image is only
    // swapped when it flips rather than on every refresh tick.
    let icon_streaming = std::cell::Cell::new(false);
    // Classification does not change for a session ID. Cache it so a large
    // population of internal workers costs one metadata read each rather
    // than one read per worker every second.
    let root_visibility: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
    let app_for_refresh = app.clone();
    let refresh = move || {
        // `[menubar] enabled = false` turns the helper off without the user
        // having to find and kill the process.
        if !super::helper_process::menubar_enabled_in_config() {
            app_for_refresh.terminate(None);
            return;
        }
        let mut sessions = session::user_session_presence();
        let active_ids: HashSet<String> = sessions
            .iter()
            .map(|presence| presence.session_id.clone())
            .collect();
        root_visibility
            .borrow_mut()
            .retain(|session_id, _| active_ids.contains(session_id));
        sessions.retain(|presence| {
            if let Some(visible) = root_visibility.borrow().get(&presence.session_id).copied() {
                return visible;
            }
            let Some(visible) = load_user_root_session(&presence.session_id) else {
                // The marker may race the first session save. Retry next tick.
                return true;
            };
            root_visibility
                .borrow_mut()
                .insert(presence.session_id.clone(), visible);
            visible
        });
        sessions.sort_by_key(|s| (Reverse(s.streaming), s.session_id.clone()));

        let counts = counts_for_presence(&sessions);
        if let Some(button) = status_item.button(mtm) {
            let title = format_menubar_title(counts);
            // Let the status button choose contrast for its actual menu bar.
            button.setTitle(&NSString::from_str(&title));
            let streaming = counts.streaming > 0;
            if streaming != icon_streaming.get() {
                if let Some(icon) = status_icon(streaming) {
                    button.setImage(Some(&icon));
                }
                icon_streaming.set(streaming);
            }
        }
        summary_item.setTitle(&NSString::from_str(&format_menubar_summary(counts)));

        // Only touch the menu structure when the session set changed, so
        // an open menu is not visually disturbed every second.
        if *last_sessions.borrow() != sessions {
            rebuild_session_items(&menu, &handler, mtm, &sessions);
            *last_sessions.borrow_mut() = sessions;
        }
    };

    // Initial render before the run loop starts spinning.
    refresh();

    spawn_refresh_timer(mtm, refresh);

    // Run the Cocoa event loop. `terminate:` (the Quit item) exits the process.
    app.run();
}

/// The status item icon. Idle uses a template SF Symbol so AppKit renders
/// it like every other menu bar extra. While streaming it is a non-template
/// image drawn in the streaming color through a palette configuration.
/// Tinting the template with `contentTintColor` instead takes the button
/// off the vibrancy path, so the symbol draws its literal black artwork on
/// a dark menu bar and never shows the green (#1124). Palette configurations
/// need macOS 12; where they are unavailable, or the configured image
/// cannot be produced, fall back to the template so the icon stays visible.
fn status_icon(streaming: bool) -> Option<Retained<NSImage>> {
    let icon = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        ns_string!("terminal.fill"),
        Some(ns_string!("jcode sessions")),
    )?;
    let palette = sel!(configurationWithPaletteColors:);
    if streaming
        && objc2::class!(NSImageSymbolConfiguration)
            .metaclass()
            .responds_to(palette)
    {
        let colors = NSArray::from_retained_slice(&[streaming_color()]);
        let config = NSImageSymbolConfiguration::configurationWithPaletteColors(&colors);
        if let Some(colored) = icon.imageWithSymbolConfiguration(&config) {
            colored.setTemplate(false);
            return Some(colored);
        }
    }
    icon.setTemplate(true);
    Some(icon)
}

/// Color used for the count (and streaming icon) while any session is actively
/// streaming a response. A slightly muted system green that reads well in
/// both light and dark menu bars.
fn streaming_color() -> Retained<NSColor> {
    NSColor::systemGreenColor()
}

/// Replace the dynamic session rows between the summary header (index 0)
/// and the fixed tail with one clickable row per running session.
fn rebuild_session_items(
    menu: &NSMenu,
    handler: &MenuHandler,
    mtm: MainThreadMarker,
    sessions: &[SessionPresence],
) {
    while menu.numberOfItems() > 1 + MENU_TAIL_ITEMS {
        menu.removeItemAtIndex(1);
    }

    let mut index = 1;
    if !sessions.is_empty() {
        menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), index);
        index += 1;
    }
    for presence in sessions {
        let title = format_session_menu_item_title(&presence.session_id, presence.streaming);
        // SAFETY: handler implements openSession: with the NSMenuItem action ABI.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(&title),
                Some(sel!(openSession:)),
                ns_string!(""),
            )
        };
        let target: &AnyObject = handler;
        {
            // SAFETY: the refresh closure retains this handler while the menu uses its weak target.
            unsafe { item.setTarget(Some(target)) };
            // SAFETY: NSMenuItem retains the NSString through its representedObject property.
            unsafe { item.setRepresentedObject(Some(&NSString::from_str(&presence.session_id))) };
        }
        item.setToolTip(Some(&NSString::from_str(&format!(
            "Open {} in a new terminal window",
            presence.session_id
        ))));
        menu.insertItem_atIndex(&item, index);
        index += 1;
    }
}

/// Schedule a repeating timer on the main run loop that re-renders the item.
// Inherited NSTimer use: the generated API asks for a sendable block,
// while UI captures are !Send. Keep creation, scheduling and callbacks
// confined to this owning main run loop; never expose or transfer the timer.
fn spawn_refresh_timer<F>(_mtm: MainThreadMarker, refresh: F)
where
    F: Fn() + 'static,
{
    use std::ptr::NonNull;

    use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};

    let interval = REFRESH_INTERVAL_MS as f64 / 1000.0;
    let block = block2::RcBlock::new(move |_timer: NonNull<NSTimer>| {
        refresh();
    });

    {
        // SAFETY: the marker binds installation to the main thread; the block never escapes
        // except into the timer immediately scheduled on that same owning run loop.
        let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(interval, true, &block) };
        let run_loop = NSRunLoop::currentRunLoop();
        // Common modes (not just the default mode) so the counts and the
        // session list keep updating while the dropdown menu is open
        // (menu tracking runs the loop in NSEventTrackingRunLoopMode).
        // SAFETY: the timer and main-thread run loop are live and CommonModes is an immutable mode.
        unsafe { run_loop.addTimer_forMode(&timer, NSRunLoopCommonModes) };
        // The run loop retains the timer; keep our reference alive too so the
        // owned closure (and its captured `status_item`) lives for the whole
        // process lifetime.
        std::mem::forget(timer);
    }
}
