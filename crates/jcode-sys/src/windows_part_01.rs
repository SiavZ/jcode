// Purpose: Preserve the windows implementation in bounded source parts.

/// Global launch hotkeys: a single-instance mutex, `RegisterHotKey`, a
/// low-level keyboard hook for the Copilot key, and the thread message loop.
/// All types are thread-affine: create and drop them on the listener thread.
pub mod hotkey {
    use std::io;
    use std::marker::PhantomData;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, LRESULT, WPARAM,
    };
    use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_F23, VK_LWIN, VK_RWIN,
        VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, PeekMessageW,
        PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_HOTKEY,
        WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    /// Marker making a type `!Send` and `!Sync`.
    type ThreadBound = PhantomData<*const ()>;

    /// An owned named mutex held by this process.
    pub struct NamedMutex(HANDLE);

    impl NamedMutex {
        /// Create and own the mutex. Returns `Ok(None)` if another process
        /// already holds one with this name.
        pub fn create_unique(name: &str) -> io::Result<Option<Self>> {
            let wide = super::wide_null(std::path::Path::new(name));
            // SAFETY: wide is NUL-terminated and outlives the call; null
            // security attributes are permitted.
            let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 1, wide.as_ptr()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: reads this thread's last-error value, set by CreateMutexW.
            let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            let mutex = Self(handle);
            Ok(if existed { None } else { Some(mutex) })
        }
    }

    impl Drop for NamedMutex {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateMutexW and is closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    /// A thread hotkey registered with `RegisterHotKey`; unregistered on drop.
    pub struct Registration {
        id: i32,
        _thread: ThreadBound,
    }

    impl Registration {
        /// Register `vk` with `modifiers` (auto-repeat suppressed) on this thread.
        pub fn register(id: i32, modifiers: u32, vk: u32) -> io::Result<Self> {
            // SAFETY: integer arguments only; a null window means this thread.
            if unsafe { RegisterHotKey(std::ptr::null_mut(), id, modifiers | MOD_NOREPEAT, vk) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                id,
                _thread: PhantomData,
            })
        }

        pub fn id(&self) -> i32 {
            self.id
        }
    }

    impl Drop for Registration {
        fn drop(&mut self) {
            // SAFETY: integer arguments; we are on the registering thread
            // because Registration is !Send.
            unsafe {
                UnregisterHotKey(std::ptr::null_mut(), self.id);
            }
        }
    }

    const COPILOT_HOOK_MESSAGE: u32 = 0x8000 + 0x4A;
    static COPILOT_HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
    static COPILOT_F23_HELD: AtomicBool = AtomicBool::new(false);

    fn key_down(vk: u16) -> bool {
        // SAFETY: integer argument only.
        unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
    }

    /// Capture the physical Copilot key (Win+Shift+F23) even when Windows
    /// Shell reserves it and rejects `RegisterHotKey`. The hook only posts a
    /// private message to the listener thread.
    unsafe extern "system" fn copilot_keyboard_hook(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 {
            // SAFETY: for WH_KEYBOARD_LL with code >= 0, lparam points to a
            // KBDLLHOOKSTRUCT valid for the duration of this callback.
            let event = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            if event.vkCode == u32::from(VK_F23) {
                let message = wparam as u32;
                if message == WM_KEYDOWN || message == WM_SYSKEYDOWN {
                    let win_down = key_down(VK_LWIN) || key_down(VK_RWIN);
                    if win_down && key_down(VK_SHIFT) {
                        let first_press = !COPILOT_F23_HELD.swap(true, Ordering::Relaxed);
                        let thread_id = COPILOT_HOOK_THREAD_ID.load(Ordering::Relaxed);
                        if first_press && thread_id != 0 {
                            // SAFETY: integer arguments only.
                            let posted = unsafe {
                                PostThreadMessageW(thread_id, COPILOT_HOOK_MESSAGE, 0, 0)
                            } != 0;
                            if !posted {
                                COPILOT_F23_HELD.store(false, Ordering::Relaxed);
                                // SAFETY: forwards the hook arguments unchanged.
                                return unsafe {
                                    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
                                };
                            }
                        }
                        return 1;
                    }
                } else if (message == WM_KEYUP || message == WM_SYSKEYUP)
                    && COPILOT_F23_HELD.swap(false, Ordering::Relaxed)
                {
                    return 1;
                }
            }
        }
        // SAFETY: forwards the hook arguments unchanged.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    /// The installed Copilot-key hook. Removed on drop.
    pub struct CopilotHook {
        hook: HHOOK,
        _thread: ThreadBound,
    }

    impl CopilotHook {
        /// Install the hook, routing presses to this thread's message queue.
        pub fn install() -> io::Result<Self> {
            // PostThreadMessageW requires a thread message queue. Create it
            // before the global hook can receive the first key event.
            // SAFETY: MSG is plain data; zero is valid.
            let mut probe: MSG = unsafe { std::mem::zeroed() };
            // SAFETY: probe is a valid out pointer; PM_NOREMOVE leaves the queue.
            unsafe {
                PeekMessageW(&mut probe, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            }
            // SAFETY: no arguments.
            COPILOT_HOOK_THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
            COPILOT_F23_HELD.store(false, Ordering::Relaxed);
            // SAFETY: the callback is a 'static function with the hook ABI.
            let hook = unsafe {
                SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(copilot_keyboard_hook),
                    std::ptr::null_mut(),
                    0,
                )
            };
            if hook.is_null() {
                let error = io::Error::last_os_error();
                COPILOT_HOOK_THREAD_ID.store(0, Ordering::Relaxed);
                return Err(error);
            }
            Ok(Self {
                hook,
                _thread: PhantomData,
            })
        }
    }

    impl Drop for CopilotHook {
        fn drop(&mut self) {
            // SAFETY: the hook came from SetWindowsHookExW and is removed once.
            unsafe {
                UnhookWindowsHookEx(self.hook);
            }
            COPILOT_HOOK_THREAD_ID.store(0, Ordering::Relaxed);
            COPILOT_F23_HELD.store(false, Ordering::Relaxed);
        }
    }

    /// A message received by the listener thread.
    pub enum Message {
        Hotkey(i32),
        Copilot,
        Other,
    }

    /// Block for the next thread message. `Ok(None)` means WM_QUIT.
    pub fn next_message() -> io::Result<Option<Message>> {
        // SAFETY: MSG is plain data; zero is valid.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: msg is a valid out pointer for the call.
        let rc = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if rc == 0 {
            return Ok(None);
        }
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(if msg.message == WM_HOTKEY {
            Message::Hotkey(msg.wParam as i32)
        } else if msg.message == COPILOT_HOOK_MESSAGE {
            Message::Copilot
        } else {
            Message::Other
        }))
    }
}

/// Power-plan settings: the active scheme and the lid close action.
pub mod power {
    use std::io;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::System::Power::{
        PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme,
        PowerWriteACValueIndex, PowerWriteDCValueIndex,
    };
    use windows_sys::Win32::System::SystemServices::GUID_SYSTEM_BUTTON_SUBGROUP;
    pub use windows_sys::core::GUID;

    /// Power setting "Lid close action" (`LIDACTION`).
    const GUID_LIDACTION: GUID = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);

    fn check(code: u32, what: &str) -> io::Result<()> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "{what} failed: {}",
                io::Error::from_raw_os_error(code as i32)
            )))
        }
    }

    fn same(a: &GUID, b: &GUID) -> bool {
        (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
    }

    /// The GUID of the active power scheme.
    pub fn active_scheme() -> io::Result<GUID> {
        let mut ptr: *mut GUID = std::ptr::null_mut();
        // SAFETY: ptr is a valid out pointer; the API allocates with LocalAlloc.
        let code = unsafe { PowerGetActiveScheme(std::ptr::null_mut(), &mut ptr) };
        check(code, "PowerGetActiveScheme")?;
        if ptr.is_null() {
            return Err(io::Error::other("PowerGetActiveScheme returned null"));
        }
        // SAFETY: on success ptr points to a valid GUID that we copy out and
        // then free exactly once.
        let scheme = unsafe { *ptr };
        // SAFETY: see above.
        unsafe {
            LocalFree(ptr.cast());
        }
        Ok(scheme)
    }

    /// Read the (AC, DC) lid close action of `scheme`.
    pub fn read_lid_action(scheme: &GUID) -> io::Result<(u32, u32)> {
        let mut ac = 0u32;
        let mut dc = 0u32;
        // SAFETY: GUID pointers reference live values; out pointers are locals.
        let code = unsafe {
            PowerReadACValueIndex(
                std::ptr::null_mut(),
                scheme,
                &GUID_SYSTEM_BUTTON_SUBGROUP,
                &GUID_LIDACTION,
                &mut ac,
            )
        };
        check(code, "PowerReadACValueIndex")?;
        // SAFETY: as above.
        let code = unsafe {
            PowerReadDCValueIndex(
                std::ptr::null_mut(),
                scheme,
                &GUID_SYSTEM_BUTTON_SUBGROUP,
                &GUID_LIDACTION,
                &mut dc,
            )
        };
        check(code, "PowerReadDCValueIndex")?;
        Ok((ac, dc))
    }

    /// Write the lid close action of `scheme`, and re-apply the scheme if it
    /// is still active so the change takes effect immediately. Restoring never
    /// switches away from a plan the user picked in the meantime.
    pub fn write_lid_action(scheme: &GUID, ac: u32, dc: u32) -> io::Result<()> {
        // SAFETY: all pointers reference live stack/static GUIDs.
        let code = unsafe {
            PowerWriteACValueIndex(
                std::ptr::null_mut(),
                scheme,
                &GUID_SYSTEM_BUTTON_SUBGROUP,
                &GUID_LIDACTION,
                ac,
            )
        };
        check(code, "PowerWriteACValueIndex")?;
        // SAFETY: as above.
        let code = unsafe {
            PowerWriteDCValueIndex(
                std::ptr::null_mut(),
                scheme,
                &GUID_SYSTEM_BUTTON_SUBGROUP,
                &GUID_LIDACTION,
                dc,
            )
        };
        check(code, "PowerWriteDCValueIndex")?;
        if !active_scheme().is_ok_and(|active| same(&active, scheme)) {
            return Ok(());
        }
        // SAFETY: scheme references a live GUID.
        let code = unsafe { PowerSetActiveScheme(std::ptr::null_mut(), scheme) };
        check(code, "PowerSetActiveScheme")
    }
}
