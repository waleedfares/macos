#![windows_subsystem = "windows"]

mod capture;
mod config;
mod overlay;
mod settings;
mod solver;

use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use arboard::Clipboard;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    HHOOK, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_APP, WM_DESTROY, WM_KEYDOWN, WM_SYSKEYDOWN,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::capture::capture_and_prepare_data_uri;
use crate::config::{DEFAULT_SOLVE_HOTKEY, DEFAULT_TOGGLE_HOTKEY};
use crate::overlay::OverlayWindow;
use crate::settings::{load_settings, save_settings, AppSettings, HotkeySpec};
use crate::solver::solve_screenshot;

const WM_APP_SOLVE: u32 = WM_APP + 1;
const WM_APP_TOGGLE: u32 = WM_APP + 2;
const WM_APP_SOLVE_DONE: u32 = WM_APP + 3;
const WM_APP_MENU: u32 = WM_APP + 4;
const WM_APP_KEYBIND_CAPTURED: u32 = WM_APP + 5;

const OPACITY_PRESETS: &[(u32, &str)] = &[
    (20, "20%"),
    (35, "35%"),
    (50, "50%"),
    (70, "70%"),
    (85, "85%"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordingTarget {
    None,
    Solve,
    Toggle,
}

struct HotkeyRuntime {
    solve_spec: HotkeySpec,
    toggle_spec: HotkeySpec,
    recording: RecordingTarget,
    captured: Option<(RecordingTarget, Option<HotkeySpec>)>,
}

static HOTKEY_RUNTIME: Mutex<Option<HotkeyRuntime>> = Mutex::new(None);
static MENU_EVENTS: Mutex<Vec<MenuEvent>> = Mutex::new(Vec::new());

struct AppState {
    settings: AppSettings,
    overlay: OverlayWindow,
    last_answer: Option<String>,
    solving: Arc<AtomicBool>,
    solve_result: Arc<Mutex<Option<Result<String, String>>>>,
    solve_item: MenuItem,
    toggle_item: MenuItem,
    mode_auto_item: MenuItem,
    mode_reveal_item: MenuItem,
    color_black_item: MenuItem,
    color_white_item: MenuItem,
    opacity_items: Vec<(u32, &'static str, MenuItem)>,
    set_solve_key_item: MenuItem,
    set_toggle_key_item: MenuItem,
    reset_keys_item: MenuItem,
    quit_item: MenuItem,
    tray: TrayIcon,
}

thread_local! {
    static APP_HWND: RefCell<HWND> = RefCell::new(HWND::default());
    static APP_STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn radio_label(selected: bool, text: &str) -> String {
    if selected {
        format!("●  {text}")
    } else {
        format!("    {text}")
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as u16,
        x if x == VK_SHIFT.0
            || x == VK_LSHIFT.0
            || x == VK_RSHIFT.0
            || x == VK_CONTROL.0
            || x == VK_LCONTROL.0
            || x == VK_RCONTROL.0
            || x == VK_MENU.0
            || x == VK_LMENU.0
            || x == VK_RMENU.0
            || x == VK_LWIN.0
            || x == VK_RWIN.0
    )
}

fn create_tray_icon_rgba() -> Icon {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let in_outer = x >= 2 && x < 30 && y >= 2 && y < 30;
            let in_inner = x >= 8 && x < 24 && y >= 8 && y < 24;
            let dx = x as i32 - 16;
            let dy = y as i32 - 16;
            let in_dot = dx * dx + dy * dy <= 9;

            if in_dot {
                rgba[idx..idx + 4].copy_from_slice(&[243, 244, 246, 255]);
            } else if in_inner {
                rgba[idx..idx + 4].copy_from_slice(&[11, 13, 18, 255]);
            } else if in_outer {
                rgba[idx..idx + 4].copy_from_slice(&[16, 185, 129, 255]);
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("valid tray icon")
}

unsafe extern "system" fn keyboard_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN) {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let shift_down = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
        let ctrl_down = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
        let alt_down = GetAsyncKeyState(VK_MENU.0 as i32) < 0;

        let mut post_msg: Option<u32> = None;
        let mut consume = false;

        if let Ok(mut guard) = HOTKEY_RUNTIME.lock() {
            if let Some(rt) = guard.as_mut() {
                if rt.recording != RecordingTarget::None {
                    if !is_modifier_vk(kb.vkCode) {
                        let target = rt.recording;
                        rt.recording = RecordingTarget::None;
                        if kb.vkCode == VK_ESCAPE.0 as u32 {
                            rt.captured = Some((target, None));
                        } else {
                            rt.captured = Some((
                                target,
                                Some(HotkeySpec {
                                    vk: kb.vkCode,
                                    ctrl: ctrl_down,
                                    alt: alt_down,
                                    shift: shift_down,
                                }),
                            ));
                        }
                        post_msg = Some(WM_APP_KEYBIND_CAPTURED);
                        consume = true;
                    }
                } else if rt.solve_spec.matches(kb.vkCode, ctrl_down, alt_down, shift_down) {
                    post_msg = Some(WM_APP_SOLVE);
                } else if rt.toggle_spec.matches(kb.vkCode, ctrl_down, alt_down, shift_down) {
                    post_msg = Some(WM_APP_TOGGLE);
                }
            }
        }

        if let Some(msg) = post_msg {
            APP_HWND.with(|h| {
                let hwnd = *h.borrow();
                if !hwnd.is_invalid() {
                    let _ = PostMessageW(hwnd, msg, WPARAM(0), LPARAM(0));
                }
            });
        }
        if consume {
            return LRESULT(1);
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

fn sync_hotkey_ui_and_runtime(state: &AppState) {
    let solve_str = &state.settings.solve_hotkey;
    let toggle_str = &state.settings.toggle_hotkey;

    state
        .solve_item
        .set_text(format!("Solve Screen ({solve_str})"));
    state
        .toggle_item
        .set_text(format!("Toggle Answer ({toggle_str})"));
    state
        .set_solve_key_item
        .set_text(format!("Set Solve Key ({solve_str})"));
    state
        .set_toggle_key_item
        .set_text(format!("Set Toggle Key ({toggle_str})"));
    let _ = state
        .tray
        .set_tooltip(Some(format!("Question Solver ({solve_str} / {toggle_str})")));

    if let Ok(mut guard) = HOTKEY_RUNTIME.lock() {
        if let Some(rt) = guard.as_mut() {
            rt.solve_spec = state.settings.solve_spec();
            rt.toggle_spec = state.settings.toggle_spec();
        }
    }
}

fn trigger_solve(hwnd: HWND) {
    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return;
        };
        if state
            .solving
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let solving_flag = Arc::clone(&state.solving);
        let result_slot = Arc::clone(&state.solve_result);
        let hwnd_val = hwnd.0 as isize;

        std::thread::spawn(move || {
            let res = capture_and_prepare_data_uri().and_then(|(uri, _)| solve_screenshot(&uri));
            if let Ok(mut guard) = result_slot.lock() {
                *guard = Some(res);
            }
            solving_flag.store(false, Ordering::SeqCst);
            unsafe {
                let target = HWND(hwnd_val as *mut std::ffi::c_void);
                let _ = PostMessageW(target, WM_APP_SOLVE_DONE, WPARAM(0), LPARAM(0));
            }
        });
    });
}

fn handle_solve_done() {
    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return;
        };
        let res = state
            .solve_result
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        let Some(res) = res else {
            return;
        };

        match res {
            Ok(answer) => {
                if let Ok(mut cb) = Clipboard::new() {
                    let _ = cb.set_text(answer.clone());
                }
                state.last_answer = Some(answer.clone());
                if state.settings.display_mode == "auto" {
                    state.overlay.show_text(
                        &answer,
                        state.settings.opacity,
                        state.settings.duration_ms,
                        &state.settings.text_color,
                    );
                }
            }
            Err(err) => {
                let short_err: String = format!("err: {err}").chars().take(60).collect();
                state.last_answer = Some(short_err.clone());
                if state.settings.display_mode == "auto" {
                    state.overlay.show_text(
                        &short_err,
                        state.settings.opacity,
                        3000,
                        &state.settings.text_color,
                    );
                }
            }
        }
    });
}

fn handle_toggle() {
    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return;
        };
        if let Some(ans) = &state.last_answer {
            state.overlay.toggle(
                ans,
                state.settings.opacity,
                state.settings.duration_ms,
                &state.settings.text_color,
            );
        }
    });
}

fn handle_keybind_captured() {
    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return;
        };

        let captured = HOTKEY_RUNTIME
            .lock()
            .ok()
            .and_then(|mut g| g.as_mut().and_then(|rt| rt.captured.take()));

        if let Some((target, Some(spec))) = captured {
            let formatted = spec.format();
            match target {
                RecordingTarget::Solve => {
                    if spec != state.settings.toggle_spec() {
                        state.settings.solve_hotkey = formatted;
                        state.settings = save_settings(&state.settings);
                    }
                }
                RecordingTarget::Toggle => {
                    if spec != state.settings.solve_spec() {
                        state.settings.toggle_hotkey = formatted;
                        state.settings = save_settings(&state.settings);
                    }
                }
                RecordingTarget::None => {}
            }
        }

        sync_hotkey_ui_and_runtime(state);
    });
}

fn handle_menu_event(hwnd: HWND, id: &tray_icon::menu::MenuId) {
    let mut action_solve = false;
    let mut action_toggle = false;
    let mut action_quit = false;

    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return;
        };

        if id == state.solve_item.id() {
            action_solve = true;
        } else if id == state.toggle_item.id() {
            action_toggle = true;
        } else if id == state.quit_item.id() {
            action_quit = true;
        } else if id == state.mode_auto_item.id() {
            state.settings.display_mode = "auto".to_string();
            state.settings = save_settings(&state.settings);
            state
                .mode_auto_item
                .set_text(radio_label(true, "Auto-show (bottom-left)"));
            state
                .mode_reveal_item
                .set_text(radio_label(false, "Hidden until toggle pressed"));
        } else if id == state.mode_reveal_item.id() {
            state.settings.display_mode = "reveal".to_string();
            state.settings = save_settings(&state.settings);
            state
                .mode_auto_item
                .set_text(radio_label(false, "Auto-show (bottom-left)"));
            state
                .mode_reveal_item
                .set_text(radio_label(true, "Hidden until toggle pressed"));
        } else if id == state.color_black_item.id() {
            state.settings.text_color = "black".to_string();
            state.settings = save_settings(&state.settings);
            state
                .color_black_item
                .set_text(radio_label(true, "Black"));
            state
                .color_white_item
                .set_text(radio_label(false, "White"));
        } else if id == state.color_white_item.id() {
            state.settings.text_color = "white".to_string();
            state.settings = save_settings(&state.settings);
            state
                .color_black_item
                .set_text(radio_label(false, "Black"));
            state
                .color_white_item
                .set_text(radio_label(true, "White"));
        } else if id == state.set_solve_key_item.id() {
            if let Ok(mut guard) = HOTKEY_RUNTIME.lock() {
                if let Some(rt) = guard.as_mut() {
                    rt.recording = RecordingTarget::Solve;
                    rt.captured = None;
                }
            }
            state
                .set_solve_key_item
                .set_text("Press new Solve key... (Esc cancels)");
            state
                .set_toggle_key_item
                .set_text(format!("Set Toggle Key ({})", state.settings.toggle_hotkey));
            let _ = state
                .tray
                .set_tooltip(Some("Press new Solve key... (Esc cancels)"));
        } else if id == state.set_toggle_key_item.id() {
            if let Ok(mut guard) = HOTKEY_RUNTIME.lock() {
                if let Some(rt) = guard.as_mut() {
                    rt.recording = RecordingTarget::Toggle;
                    rt.captured = None;
                }
            }
            state
                .set_toggle_key_item
                .set_text("Press new Toggle key... (Esc cancels)");
            state
                .set_solve_key_item
                .set_text(format!("Set Solve Key ({})", state.settings.solve_hotkey));
            let _ = state
                .tray
                .set_tooltip(Some("Press new Toggle key... (Esc cancels)"));
        } else if id == state.reset_keys_item.id() {
            if let Ok(mut guard) = HOTKEY_RUNTIME.lock() {
                if let Some(rt) = guard.as_mut() {
                    rt.recording = RecordingTarget::None;
                    rt.captured = None;
                }
            }
            state.settings.solve_hotkey = DEFAULT_SOLVE_HOTKEY.to_string();
            state.settings.toggle_hotkey = DEFAULT_TOGGLE_HOTKEY.to_string();
            state.settings = save_settings(&state.settings);
            sync_hotkey_ui_and_runtime(state);
        } else {
            let mut matched_pct = None;
            for (pct, _, item) in &state.opacity_items {
                if id == item.id() {
                    matched_pct = Some(*pct);
                    break;
                }
            }
            if let Some(target_pct) = matched_pct {
                state.settings.opacity = target_pct as f32 / 100.0;
                state.settings = save_settings(&state.settings);
                for (pct, label, item) in &state.opacity_items {
                    item.set_text(radio_label(*pct == target_pct, label));
                }
            }
        }
    });

    if action_solve {
        trigger_solve(hwnd);
    } else if action_toggle {
        handle_toggle();
    } else if action_quit {
        unsafe {
            PostQuitMessage(0);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_SOLVE => {
            trigger_solve(hwnd);
            LRESULT(0)
        }
        WM_APP_TOGGLE => {
            handle_toggle();
            LRESULT(0)
        }
        WM_APP_SOLVE_DONE => {
            handle_solve_done();
            LRESULT(0)
        }
        WM_APP_KEYBIND_CAPTURED => {
            handle_keybind_captured();
            LRESULT(0)
        }
        WM_APP_MENU => {
            let events: Vec<MenuEvent> = MENU_EVENTS
                .lock()
                .map(|mut g| std::mem::take(&mut *g))
                .unwrap_or_default();
            for ev in events {
                handle_menu_event(hwnd, &ev.id);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            APP_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().as_mut() {
                    state.overlay.hide();
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let settings = load_settings();
    if let Ok(mut guard) = HOTKEY_RUNTIME.lock() {
        *guard = Some(HotkeyRuntime {
            solve_spec: settings.solve_spec(),
            toggle_spec: settings.toggle_spec(),
            recording: RecordingTarget::None,
            captured: None,
        });
    }

    let class_name = to_wide("QuestionSolverOverlayClass");
    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(to_wide("QuestionSolver").as_ptr()),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            hinstance,
            None,
        )
        .expect("CreateWindowExW")
    };

    APP_HWND.with(|h| *h.borrow_mut() = hwnd);

    let solve_item = MenuItem::new(
        format!("Solve Screen ({})", settings.solve_hotkey),
        true,
        None,
    );
    let toggle_item = MenuItem::new(
        format!("Toggle Answer ({})", settings.toggle_hotkey),
        true,
        None,
    );

    let mode_auto_item = MenuItem::new(
        radio_label(settings.display_mode == "auto", "Auto-show (bottom-left)"),
        true,
        None,
    );
    let mode_reveal_item = MenuItem::new(
        radio_label(
            settings.display_mode == "reveal",
            "Hidden until toggle pressed",
        ),
        true,
        None,
    );
    let mode_submenu = Submenu::with_items(
        "Display Mode",
        true,
        &[&mode_auto_item, &mode_reveal_item],
    )
    .expect("mode submenu");

    let color_black_item = MenuItem::new(
        radio_label(settings.text_color == "black", "Black"),
        true,
        None,
    );
    let color_white_item = MenuItem::new(
        radio_label(settings.text_color == "white", "White"),
        true,
        None,
    );
    let color_submenu = Submenu::with_items(
        "Answer Color",
        true,
        &[&color_black_item, &color_white_item],
    )
    .expect("color submenu");

    let current_pct = (settings.opacity * 100.0).round() as u32;
    let mut closest_pct = OPACITY_PRESETS[0].0;
    let mut best_diff = u32::MAX;
    for &(p, _) in OPACITY_PRESETS {
        let diff = p.abs_diff(current_pct);
        if diff < best_diff {
            best_diff = diff;
            closest_pct = p;
        }
    }

    let mut opacity_items = Vec::new();
    let opacity_submenu = Submenu::new("Opacity", true);
    for &(pct, label) in OPACITY_PRESETS {
        let item = MenuItem::new(radio_label(pct == closest_pct, label), true, None);
        let _ = opacity_submenu.append(&item);
        opacity_items.push((pct, label, item));
    }

    let set_solve_key_item = MenuItem::new(
        format!("Set Solve Key ({})", settings.solve_hotkey),
        true,
        None,
    );
    let set_toggle_key_item = MenuItem::new(
        format!("Set Toggle Key ({})", settings.toggle_hotkey),
        true,
        None,
    );
    let reset_keys_item = MenuItem::new("Reset Defaults (?, R)", true, None);
    let keybinds_submenu = Submenu::with_items(
        "Keybinds",
        true,
        &[
            &set_solve_key_item,
            &set_toggle_key_item,
            &PredefinedMenuItem::separator(),
            &reset_keys_item,
        ],
    )
    .expect("keybinds submenu");

    let quit_item = MenuItem::new("Quit", true, None);

    let tray_menu = Menu::with_items(&[
        &solve_item,
        &toggle_item,
        &PredefinedMenuItem::separator(),
        &mode_submenu,
        &color_submenu,
        &opacity_submenu,
        &keybinds_submenu,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])
    .expect("tray menu");

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip(format!(
            "Question Solver ({} / {})",
            settings.solve_hotkey, settings.toggle_hotkey
        ))
        .with_icon(create_tray_icon_rgba())
        .build()
        .expect("tray icon");

    let hwnd_raw = hwnd.0 as isize;
    MenuEvent::set_event_handler(Some(move |ev| {
        if let Ok(mut g) = MENU_EVENTS.lock() {
            g.push(ev);
        }
        unsafe {
            let target = HWND(hwnd_raw as *mut std::ffi::c_void);
            let _ = PostMessageW(target, WM_APP_MENU, WPARAM(0), LPARAM(0));
        }
    }));

    APP_STATE.with(|cell| {
        *cell.borrow_mut() = Some(AppState {
            settings,
            overlay: OverlayWindow::new(hwnd),
            last_answer: None,
            solving: Arc::new(AtomicBool::new(false)),
            solve_result: Arc::new(Mutex::new(None)),
            solve_item,
            toggle_item,
            mode_auto_item,
            mode_reveal_item,
            color_black_item,
            color_white_item,
            opacity_items,
            set_solve_key_item,
            set_toggle_key_item,
            reset_keys_item,
            quit_item,
            tray,
        });
    });

    let hook = unsafe {
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), hinstance, 0)
            .expect("SetWindowsHookExW")
    };

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
    }
}
