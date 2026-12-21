#![windows_subsystem = "windows"]

mod icon_data;
mod model;
mod paint;

use model::{epoch_millis, format_duration, AppData, Stopwatch, Theme, APP_TITLE};
use paint::{color, dot, icon, rounded, rounded_gradient, text, wide, DrawingRuntime, Resources};
use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    ffi::c_void,
    hash::{Hash, Hasher},
    path::PathBuf,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const MAIN_CLASS: PCWSTR = w!("StopwatchRustMain");
const PILL_CLASS: PCWSTR = w!("StopwatchRustPill");
const ROW_CLASS: PCWSTR = w!("StopwatchRustCards");
const ROW_HOST: u16 = 180;
const TRAY: u32 = WM_APP + 1;
const RAISE_PILL: u32 = WM_APP + 2;
const RESTORE_INSTANCE: u32 = WM_APP + 3;
const ADD: u16 = 101;
const NAME: u16 = 102;
const THEME: u16 = 140;
const START_ALL: u16 = 130;
const PAUSE_ALL: u16 = 131;
const RESET_ALL: u16 = 132;
const CLEAR_ALL: u16 = 133;
const EXIT: u16 = 304;
const OPEN: u16 = 301;
const FLOAT: u16 = 141;
const PICK: u16 = 201;
const PLAY: u16 = 202;
const RESET: u16 = 203;
const EXPAND: u16 = 204;
const CLOSE: u16 = 205;
const PILL_TIME: u16 = 206;
const ROW_BASE: u16 = 1000;
const ROW_STRIDE: u16 = 20;
const SS_OWNERDRAW: u32 = 0x000d;
const NEW_LABEL: u16 = 103;

#[derive(Clone)]
struct Row {
    id: u64,
    controls: Vec<HWND>,
}

struct State {
    data: AppData,
    path: PathBuf,
    instance_key: Vec<u16>,
    main: HWND,
    pill: HWND,
    rows: Vec<Row>,
    selected: Option<u64>,
    expanded: Option<u64>,
    expanded_laps: Option<u64>,
    scroll: i32,
    max_scroll: i32,
    scrolling: bool,
    pill_dragging: bool,
    keyboard_focus: bool,
    main_resources: Resources,
    pill_resources: Resources,
    tray: bool,
    icon: HICON,
    error: Option<String>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn get_text(hwnd: HWND) -> String {
    unsafe {
        let mut buffer = vec![0; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
        let count = GetWindowTextW(hwnd, &mut buffer).max(0) as usize;
        String::from_utf16_lossy(&buffer[..count])
    }
}

fn set_text(hwnd: HWND, value: &str) {
    if get_text(hwnd) != value {
        let value = wide(value);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(value.as_ptr()));
        }
    }
}

unsafe fn child(parent: HWND, id: u16) -> HWND {
    GetDlgItem(parent, id as i32)
        .or_else(|_| GetDlgItem(GetDlgItem(parent, ROW_HOST as i32)?, id as i32))
        .unwrap_or_default()
}

unsafe fn control(
    parent: HWND,
    id: u16,
    class: PCWSTR,
    label: &str,
    style: u32,
) -> windows::core::Result<HWND> {
    let label = wide(label);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        PCWSTR(label.as_ptr()),
        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WINDOW_STYLE(style),
        0,
        0,
        0,
        0,
        parent,
        HMENU(id as usize as *mut c_void),
        GetModuleHandleW(None)?,
        None,
    )?;
    if class == w!("EDIT") {
        let _ = SetWindowSubclass(hwnd, Some(edit_proc), 1, 0);
    } else if id == PILL_TIME {
        let _ = SetWindowSubclass(hwnd, Some(pill_time_proc), 1, 0);
    }
    Ok(hwnd)
}

unsafe fn button(parent: HWND, id: u16, label: &str) -> windows::core::Result<HWND> {
    let hwnd = control(
        parent,
        id,
        w!("BUTTON"),
        label,
        WS_TABSTOP.0 | BS_OWNERDRAW as u32 | BS_NOTIFY as u32,
    )?;
    let tooltip = HWND(GetPropW(parent, w!("StopwatchTooltip")).0);
    if !tooltip.0.is_null() {
        let info = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: parent,
            uId: hwnd.0 as usize,
            lpszText: windows::core::PWSTR(-1isize as *mut u16),
            ..Default::default()
        };
        SendMessageW(
            tooltip,
            TTM_ADDTOOLW,
            WPARAM(0),
            LPARAM((&info as *const TTTOOLINFOW) as isize),
        );
    }
    Ok(hwnd)
}

unsafe fn create_tooltip(hwnd: HWND) {
    if let Ok(tooltip) = CreateWindowExW(
        WS_EX_TOPMOST,
        TOOLTIPS_CLASSW,
        None,
        WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP),
        0,
        0,
        0,
        0,
        hwnd,
        HMENU::default(),
        GetModuleHandleW(None).unwrap(),
        None,
    ) {
        let _ = SetPropW(hwnd, w!("StopwatchTooltip"), HANDLE(tooltip.0));
        SendMessageW(tooltip, TTM_SETMAXTIPWIDTH, WPARAM(0), LPARAM(320));
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let id = GetDlgCtrlID(hwnd);
    let cue = if id == NAME as i32 {
        "e.g., Performance Test 1, Dev Sprint, Cooking..."
    } else if id >= ROW_BASE as i32 && (id - ROW_BASE as i32) % ROW_STRIDE as i32 == 14 {
        "Minutes"
    } else {
        ""
    };
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if !cue.is_empty() {
        if msg == WM_PAINT
            && GetWindowTextLengthW(hwnd) == 0
            && windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() != hwnd
        {
            let dc = GetDC(hwnd);
            STATE.with(|s| {
                let s = s.borrow();
                let r = &s.as_ref().unwrap().main_resources;
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                text(
                    dc,
                    r.normal,
                    r.palette.muted,
                    rect,
                    cue,
                    DT_LEFT | DT_END_ELLIPSIS,
                );
            });
            ReleaseDC(hwnd, dc);
        }
        if matches!(
            msg,
            WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_SETTEXT
                | WM_CHAR
                | WM_PASTE
                | WM_CUT
                | WM_CLEAR
                | WM_UNDO
        ) {
            let _ = InvalidateRect(hwnd, None, true);
        }
    }
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(edit_proc), 1);
    }
    result
}

unsafe extern "system" fn pill_time_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(pill_time_proc), 1);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

fn persist(state: &mut State) {
    state.error = (|| -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&state.data).map_err(|e| e.to_string())?;
        let temp = state.path.with_extension("json.tmp");
        std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(temp, &state.path).map_err(|e| e.to_string())
    })()
    .err();
}

fn handles() -> (HWND, HWND) {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| (s.main, s.pill))
            .unwrap_or_default()
    })
}

unsafe fn appearance(hwnd: HWND, dark: bool) {
    let dark = BOOL::from(dark);
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&dark as *const BOOL).cast(),
        std::mem::size_of::<BOOL>() as u32,
    );
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
        std::mem::size_of_val(&corner) as u32,
    );
}

unsafe fn create_main(hwnd: HWND) -> windows::core::Result<()> {
    create_tooltip(hwnd);
    for (id, label) in [
        (THEME, "Toggle light / dark theme"),
        (START_ALL, "Start All"),
        (PAUSE_ALL, "Pause All"),
        (RESET_ALL, "Reset All"),
        (CLEAR_ALL, "Delete all stopwatches"),
        (ADD, "Add Stopwatch  +"),
    ] {
        button(hwnd, id, label)?;
    }
    control(
        hwnd,
        NEW_LABEL,
        w!("STATIC"),
        "New stopwatch label",
        SS_OWNERDRAW,
    )?;
    let edit = control(
        hwnd,
        NAME,
        w!("EDIT"),
        "",
        WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
    )?;
    SendMessageW(edit, EM_SETLIMITTEXT, WPARAM(160), LPARAM(0));
    let host = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        ROW_CLASS,
        w!("Stopwatches"),
        WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        0,
        0,
        0,
        0,
        hwnd,
        HMENU(ROW_HOST as usize as *mut c_void),
        GetModuleHandleW(None)?,
        None,
    )?;
    create_tooltip(host);
    Ok(())
}

unsafe fn rebuild_rows() -> windows::core::Result<()> {
    let (main, timers, old_rows) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut().unwrap();
        (
            s.main,
            s.data.stopwatches.clone(),
            std::mem::take(&mut s.rows),
        )
    });
    for row in old_rows {
        for hwnd in row.controls {
            let tooltip =
                HWND(GetPropW(GetParent(hwnd).unwrap_or_default(), w!("StopwatchTooltip")).0);
            if !tooltip.0.is_null() {
                let info = TTTOOLINFOW {
                    cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                    hwnd: GetParent(hwnd).unwrap_or_default(),
                    uId: hwnd.0 as usize,
                    uFlags: TTF_IDISHWND,
                    ..Default::default()
                };
                SendMessageW(
                    tooltip,
                    TTM_DELTOOLW,
                    WPARAM(0),
                    LPARAM((&info as *const TTTOOLINFOW) as isize),
                );
            }
            let _ = DestroyWindow(hwnd);
        }
    }
    let mut rows = Vec::new();
    let host = child(main, ROW_HOST);
    for (index, timer) in timers.iter().enumerate() {
        let base = ROW_BASE + index as u16 * ROW_STRIDE;
        let mut controls = Vec::new();
        controls.push(button(host, base, &timer.name)?);
        controls.push(control(
            host,
            base + 1,
            w!("STATIC"),
            "00:00:00.00",
            SS_OWNERDRAW,
        )?);
        for (offset, label) in [
            (2, "Show floating timer"),
            (3, "Show stopwatch details"),
            (4, "Start stopwatch"),
            (5, "Record lap"),
            (6, "Reset stopwatch"),
            (7, "Delete stopwatch"),
        ] {
            controls.push(button(host, base + offset, label)?);
        }
        controls.push(control(
            host,
            base + 8,
            w!("EDIT"),
            &timer.name,
            WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
        )?);
        SendMessageW(controls[8], EM_SETLIMITTEXT, WPARAM(160), LPARAM(0));
        for (offset, label) in [
            (9, "Rename"),
            (10, "-1 min"),
            (11, "+1 min"),
            (12, "-10 min"),
            (13, "+10 min"),
        ] {
            controls.push(button(host, base + offset, label)?);
        }
        controls.push(control(
            host,
            base + 14,
            w!("EDIT"),
            "",
            WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
        )?);
        for (offset, label) in [(15, "Add minutes"), (16, "Subtract"), (17, "Clear laps")] {
            controls.push(button(host, base + offset, label)?);
        }
        controls.push(control(
            host,
            base + 18,
            w!("LISTBOX"),
            "",
            WS_TABSTOP.0 | WS_VSCROLL.0 | LBS_NOINTEGRALHEIGHT as u32 | LBS_NOTIFY as u32,
        )?);
        controls.push(button(host, base + 19, "Show lap history")?);
        rows.push(Row {
            id: timer.id,
            controls,
        });
    }
    STATE.with(|s| s.borrow_mut().as_mut().unwrap().rows = rows);
    layout(main);
    refresh(true);
    Ok(())
}

unsafe fn layout(hwnd: HWND) {
    let snapshot = STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref().unwrap();
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        (
            s.rows.clone(),
            s.expanded,
            s.expanded_laps,
            s.scroll,
            rect.right * 96 / dpi,
            rect.bottom * 96 / dpi,
            dpi,
        )
    });
    let (rows, expanded, expanded_laps, scroll, width, height, dpi) = snapshot;
    let pos = |control: HWND, x: i32, y: i32, w: i32, h: i32| {
        let _ = SetWindowPos(
            control,
            HWND::default(),
            x * dpi / 96,
            y * dpi / 96,
            w * dpi / 96,
            h * dpi / 96,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_NOREDRAW,
        );
    };
    for (id, x, w) in [
        (THEME, width - 440, 36),
        (START_ALL, width - 390, 104),
        (PAUSE_ALL, width - 276, 104),
        (RESET_ALL, width - 162, 104),
        (CLEAR_ALL, width - 48, 36),
    ] {
        pos(child(hwnd, id), x, 48, w, 36);
    }
    pos(child(hwnd, NAME), 60, 196, width - 324, 22);
    pos(child(hwnd, NEW_LABEL), 58, 160, 300, 22);
    pos(child(hwnd, ADD), width - 236, 176, 196, 48);
    pos(child(hwnd, ROW_HOST), 0, 288, width, (height - 288).max(0));
    let height = (height - 288).max(0);
    let mut y = 10 - scroll;
    for row in &rows {
        let c = &row.controls;
        let details = expanded == Some(row.id);
        let laps = details && expanded_laps == Some(row.id);
        let row_height = row_height(details, laps);
        let visible = y + row_height > 0 && y < height;
        for (i, control) in c.iter().enumerate() {
            let should_show = visible && (i < 8 || (details && (i != 17 && i != 18 || laps)));
            let shown = GetWindowLongW(*control, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0;
            if should_show != shown {
                let _ = ShowWindow(*control, if should_show { SW_SHOW } else { SW_HIDE });
            }
        }
        pos(c[0], 76, y + 12, (width - 696).max(160), 54);
        pos(c[1], width - 580, y + 14, 242, 50);
        for (i, x) in [
            (2, width - 326),
            (3, width - 276),
            (4, width - 226),
            (5, width - 176),
            (6, width - 126),
            (7, width - 76),
        ] {
            pos(c[i], x, y + 18, 42, 42);
        }
        if details {
            pos(c[8], 60, y + 105, 260, 20);
            pos(c[9], 332, y + 96, 90, 38);
            for (i, x) in [(10, 450), (11, 544), (12, 638), (13, 732)] {
                pos(c[i], x, y + 96, 86, 38);
            }
            pos(c[14], 60, y + 155, 120, 20);
            pos(c[15], 192, y + 146, 120, 38);
            pos(c[16], 324, y + 146, 100, 38);
            pos(c[19], width - 200, y + 96, 164, 38);
            if laps {
                pos(c[17], width - 156, y + 146, 120, 38);
                pos(c[18], 60, y + 216, width - 120, 122);
            }
        }
        y += row_height + 18;
    }
    let max_scroll = (y + scroll + 24 - height).max(0);
    if scroll > max_scroll {
        STATE.with(|s| s.borrow_mut().as_mut().unwrap().scroll = max_scroll);
        layout(hwnd);
        return;
    }
    STATE.with(|s| s.borrow_mut().as_mut().unwrap().max_scroll = max_scroll);
    let fonts = STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref().unwrap();
        (s.main_resources.normal, s.main_resources.small)
    });
    let set_font = |control: HWND, font: HFONT| {
        if SendMessageW(control, WM_GETFONT, WPARAM(0), LPARAM(0)).0 != font.0 as isize {
            SendMessageW(control, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
        }
    };
    set_font(child(hwnd, NAME), fonts.0);
    for row in rows {
        for i in [8, 14, 18] {
            set_font(row.controls[i], fonts.1);
        }
    }
    redraw_layout(hwnd);
}

unsafe fn redraw_layout(hwnd: HWND) {
    let _ = RedrawWindow(
        hwnd,
        None,
        HRGN::default(),
        RDW_INVALIDATE | RDW_ALLCHILDREN,
    );
}

fn refresh(details: bool) {
    let (main, pill, rows, timers, selected, expanded, expanded_laps) = STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref().unwrap();
        (
            s.main,
            s.pill,
            s.rows.clone(),
            s.data
                .stopwatches
                .iter()
                .map(|timer| Stopwatch {
                    id: timer.id,
                    name: if details {
                        timer.name.clone()
                    } else {
                        String::new()
                    },
                    elapsed_ms: timer.elapsed_ms,
                    started_at_ms: timer.started_at_ms,
                    laps: if details {
                        timer.laps.clone()
                    } else {
                        Vec::new()
                    },
                })
                .collect::<Vec<_>>(),
            s.selected,
            s.expanded,
            s.expanded_laps,
        )
    });
    let now = epoch_millis();
    unsafe {
        let visible = IsWindowVisible(main).as_bool() && !IsIconic(main).as_bool();
        for (row, timer) in rows.iter().zip(&timers) {
            if visible && IsWindowVisible(row.controls[1]).as_bool() {
                set_text(row.controls[1], &format_duration(timer.elapsed_at(now)));
            }
            if details {
                set_text(row.controls[0], &timer.name);
                set_text(
                    row.controls[2],
                    if !pill.0.is_null()
                        && IsWindowVisible(pill).as_bool()
                        && selected == Some(timer.id)
                    {
                        "Unfloat stopwatch"
                    } else {
                        "Show floating timer"
                    },
                );
                set_text(
                    row.controls[3],
                    if expanded == Some(timer.id) {
                        "Hide stopwatch details"
                    } else {
                        "Show stopwatch details"
                    },
                );
                set_text(
                    row.controls[4],
                    if timer.is_running() {
                        "Pause stopwatch"
                    } else {
                        "Start stopwatch"
                    },
                );
                if expanded == Some(timer.id) {
                    set_text(
                        row.controls[19],
                        &format!(
                            "{} lap history ({})",
                            if expanded_laps == Some(timer.id) {
                                "Hide"
                            } else {
                                "Show"
                            },
                            timer.laps.len()
                        ),
                    );
                    let list = row.controls[18];
                    SendMessageW(list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
                    for lap in timer.laps.iter().rev() {
                        let value = wide(&format!(
                            "Lap {:>3}     {}     Total {}",
                            lap.number,
                            format_duration(lap.split_ms),
                            format_duration(lap.total_ms)
                        ));
                        SendMessageW(
                            list,
                            LB_ADDSTRING,
                            WPARAM(0),
                            LPARAM(value.as_ptr() as isize),
                        );
                    }
                }
            }
        }
        if !pill.0.is_null() && IsWindowVisible(pill).as_bool() {
            let timer = timers.iter().find(|t| Some(t.id) == selected);
            let value = timer
                .map(|t| compact_duration(t.elapsed_at(now)))
                .unwrap_or_else(|| "No timer".into());
            set_text(child(pill, PILL_TIME), &value);
            set_text(
                child(pill, PLAY),
                if timer.is_some_and(Stopwatch::is_running) {
                    "Pause stopwatch"
                } else {
                    "Start stopwatch"
                },
            );
        }
        if timers.iter().any(Stopwatch::is_running)
            && (visible || (!pill.0.is_null() && IsWindowVisible(pill).as_bool()))
        {
            SetTimer(main, 1, 50, None);
        } else {
            let _ = KillTimer(main, 1);
        }
        if details {
            let _ = InvalidateRect(main, None, false);
            let _ = InvalidateRect(child(main, ROW_HOST), None, false);
            if !pill.0.is_null() {
                let _ = InvalidateRect(pill, None, false);
            }
        }
    }
}

fn compact_duration(ms: u64) -> String {
    if ms >= 3_600_000 {
        format_duration(ms)
    } else {
        format!(
            "{:02}:{:02}.{:02}",
            ms / 60_000,
            (ms / 1000) % 60,
            (ms % 1000) / 10
        )
    }
}

fn row_height(details: bool, laps: bool) -> i32 {
    if !details {
        80
    } else if laps {
        356
    } else {
        202
    }
}

unsafe fn paint_main(hwnd: HWND, dc: HDC, cards: bool) {
    STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref().unwrap();
        let r = &s.main_resources;
        let p = r.palette;
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        FillRect(dc, &client, r.background);
        let width = client.right * 96 / r.dpi;
        if !cards {
            text(
                dc,
                r.heading,
                p.text,
                r.rect(32, 36, width - 510, 42),
                &s.data.title,
                DT_LEFT | DT_END_ELLIPSIS,
            );
            text(
                dc,
                r.normal,
                p.muted,
                r.rect(32, 78, width - 64, 26),
                "Manage multiple stopwatches concurrently with precision syncing.",
                DT_LEFT,
            );
            rounded(dc, r.rect(32, 116, width - 64, 1), 0, p.border, p.border);
            rounded_gradient(
                dc,
                r.rect(32, 144, width - 64, 116),
                r.px(28),
                p.panel,
                if s.data.theme == Theme::Dark {
                    0x171a32
                } else {
                    0xf6f2ff
                },
                p.border,
            );
            rounded(
                dc,
                r.rect(48, 184, width - 304, 46),
                r.px(22),
                p.background,
                p.border,
            );
            if let Some(error) = &s.error {
                text(
                    dc,
                    r.small,
                    0xf87171,
                    r.rect(32, 264, width - 64, 26),
                    &format!("Could not save: {error}"),
                    DT_LEFT | DT_END_ELLIPSIS,
                );
            }
            return;
        }
        let mut y = 10 - s.scroll;
        let saved = SaveDC(dc);
        IntersectClipRect(dc, 0, 0, client.right, client.bottom);
        for timer in &s.data.stopwatches {
            let details = s.expanded == Some(timer.id);
            let laps = details && s.expanded_laps == Some(timer.id);
            let height = row_height(details, laps);
            if y + height > 0 && y < client.bottom * 96 / r.dpi {
                rounded(
                    dc,
                    r.rect(32, y, width - 64, height),
                    r.px(24),
                    p.card,
                    p.card,
                );
                dot(
                    dc,
                    r.rect(48, y + 32, 14, 14),
                    if timer.is_running() {
                        0x21d4a7
                    } else {
                        0x596a80
                    },
                );
                if height > 80 {
                    rounded(
                        dc,
                        r.rect(48, y + 94, 278, 42),
                        r.px(14),
                        p.background,
                        p.border,
                    );
                    rounded(
                        dc,
                        r.rect(48, y + 144, 138, 42),
                        r.px(14),
                        p.background,
                        p.border,
                    );
                    if laps {
                        text(
                            dc,
                            r.small,
                            p.muted,
                            r.rect(60, y + 184, 400, 24),
                            "LAP HISTORY   /   SPLIT   /   TOTAL",
                            DT_LEFT,
                        );
                    }
                }
            }
            y += height + 18;
        }
        if s.rows.is_empty() {
            text(
                dc,
                r.normal,
                p.muted,
                r.rect(32, 22, width - 64, 40),
                "Add your first stopwatch to get started.",
                DT_CENTER,
            );
        }
        let _ = RestoreDC(dc, saved);
        if s.max_scroll > 0 {
            let height = client.bottom * 96 / r.dpi;
            let thumb = (height * height / (height + s.max_scroll)).max(32);
            let top = s.scroll * (height - thumb) / s.max_scroll;
            rounded(
                dc,
                r.rect(width - 10, top, 4, thumb),
                r.px(4),
                p.muted,
                p.muted,
            );
        }
    });
}

unsafe fn draw_item(item: &DRAWITEMSTRUCT, pill: bool) {
    STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref().unwrap();
        let r = if pill {
            &s.pill_resources
        } else {
            &s.main_resources
        };
        let p = r.palette;
        let dark = s.data.theme == Theme::Dark;
        let id = item.CtlID as u16;
        let label = get_text(item.hwndItem);
        let mut rect = item.rcItem;
        let dc = item.hDC;
        let row = id >= ROW_BASE;
        let offset = if row { (id - ROW_BASE) % ROW_STRIDE } else { 0 };
        if id == NEW_LABEL {
            FillRect(dc, &rect, r.panel);
            text(
                dc,
                r.small,
                p.muted,
                rect,
                "N E W  S T O P W A T C H  L A B E L",
                DT_LEFT,
            );
            return;
        }
        if id == PILL_TIME || (row && offset == 1) {
            let brush = if pill { r.background } else { r.card };
            FillRect(dc, &rect, brush);
            if pill {
                text(dc, r.compact, p.text, rect, &label, DT_CENTER);
            } else {
                let split = label.rfind('.').unwrap_or(label.len());
                let mut small = rect;
                small.left = rect.right - r.px(40);
                rect.right = small.left;
                text(dc, r.timer, p.text, rect, &label[..split], DT_RIGHT);
                text(dc, r.compact, p.muted, small, &label[split..], DT_LEFT);
            }
            return;
        }
        if row && offset == 0 {
            FillRect(dc, &rect, r.card);
            text(dc, r.name, p.text, rect, &label, DT_LEFT | DT_END_ELLIPSIS);
        } else {
            let (glyph, mut fill, ink) = match (id, offset) {
                (ADD, _) => (label.as_str(), 0x7c35ee, 0xffffff),
                (THEME, _) => ("☼", p.panel, if dark { 0xb9c6dc } else { 0x586984 }),
                (START_ALL, _) => (
                    "▶  Start All",
                    if dark { 0x0d2927 } else { 0xe1f6ee },
                    if dark { 0x26d7ab } else { 0x087c61 },
                ),
                (PAUSE_ALL, _) => (
                    "Ⅱ  Pause All",
                    if dark { 0x30271a } else { 0xfff1d6 },
                    if dark { 0xffc04a } else { 0x946000 },
                ),
                (RESET_ALL, _) => (
                    "↻  Reset All",
                    p.panel,
                    if dark { 0xc1d3f2 } else { 0x465e82 },
                ),
                (CLEAR_ALL, _) => (
                    "×",
                    if dark { 0x30202b } else { 0xfff0f2 },
                    if dark { 0xfa737e } else { 0xbd3348 },
                ),
                (PICK, _) => ("⌄", p.button, 0x9badc8),
                (PLAY, _) => (
                    if label.starts_with("Pause") {
                        "Ⅱ"
                    } else {
                        "▶"
                    },
                    if dark { 0x302044 } else { 0xeee4ff },
                    if dark { 0xbe95ff } else { 0x8255d8 },
                ),
                (RESET, _) => ("↻", p.button, 0x9badc8),
                (EXPAND, _) => ("↗", p.button, 0x9badc8),
                (CLOSE, _) => ("×", p.background, 0x9badc8),
                (_, 2) if row => ("↗", p.button, if dark { 0xb19aff } else { 0x8255d8 }),
                (_, 3) if row => ("+", p.button, if dark { 0xb19aff } else { 0x8255d8 }),
                (_, 4) if row => (
                    if label.starts_with("Pause") {
                        "Ⅱ"
                    } else {
                        "▶"
                    },
                    if dark { 0x133936 } else { 0xdff6ef },
                    if dark { 0x2dd4aa } else { 0x087c61 },
                ),
                (_, 5) if row => (
                    "◷",
                    if dark { 0x27233f } else { 0xf1eaff },
                    if dark { 0xb19aff } else { 0x7548c9 },
                ),
                (_, 6) if row => ("↻", p.button, if dark { 0xc0cddd } else { 0x465e82 }),
                (_, 7) if row => (
                    "×",
                    if dark { 0x322434 } else { 0xfff0f2 },
                    if dark { 0xf87583 } else { 0xbd3348 },
                ),
                _ => (label.as_str(), p.button, p.text),
            };
            if item.itemState.0 & ODS_SELECTED.0 != 0 {
                fill = 0x5531a0;
            }
            let base = if pill {
                r.background
            } else if row {
                r.card
            } else {
                r.background
            };
            FillRect(dc, &rect, base);
            rounded(
                dc,
                rect,
                r.px(if pill { 14 } else { 18 }),
                fill,
                if id == ADD { fill } else { p.border },
            );
            let kind = match (id, offset) {
                (THEME, _) => "sun",
                (CLEAR_ALL, _) => "delete",
                (PICK, _) => "down",
                (PLAY, _) => {
                    if label.starts_with("Pause") {
                        "pause"
                    } else {
                        "play"
                    }
                }
                (RESET, _) => "reset",
                (EXPAND, _) => "expand",
                (CLOSE, _) => "close",
                (_, 2) if row => "expand",
                (_, 3) if row => "adjust",
                (_, 4) if row => {
                    if label.starts_with("Pause") {
                        "pause"
                    } else {
                        "play"
                    }
                }
                (_, 5) if row => "clock",
                (_, 6) if row => "reset",
                (_, 7) if row => "delete",
                _ => "",
            };
            if kind.is_empty() {
                text(
                    dc,
                    if pill { r.compact } else { r.normal },
                    ink,
                    rect,
                    glyph,
                    DT_CENTER,
                );
            } else {
                icon(dc, rect, ink, kind, row && (offset == 2 || offset == 3));
            }
        }
        if item.itemState.0 & ODS_FOCUS.0 != 0 && (!(row && offset == 0) || s.keyboard_focus) {
            rect.left += 3;
            rect.top += 3;
            rect.right -= 3;
            rect.bottom -= 3;
            let _ = DrawFocusRect(dc, &rect);
        }
    });
}

unsafe fn theme() {
    let (main, pill, dark) = STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref().unwrap();
        (s.main, s.pill, s.data.theme == Theme::Dark)
    });
    let resources = Resources::new(GetDpiForWindow(main).max(96) as i32, dark);
    let pill_resources = Resources::new(
        if pill.0.is_null() {
            96
        } else {
            GetDpiForWindow(pill).max(96) as i32
        },
        dark,
    );
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut().unwrap();
        s.main_resources = resources;
        s.pill_resources = pill_resources;
    });
    appearance(main, dark);
    layout(main);
    if !pill.0.is_null() {
        appearance(pill, dark);
        place_pill(pill);
    }
    let _ = RedrawWindow(
        main,
        None,
        HRGN::default(),
        RDW_INVALIDATE | RDW_ALLCHILDREN,
    );
    if !pill.0.is_null() {
        let _ = RedrawWindow(
            pill,
            None,
            HRGN::default(),
            RDW_INVALIDATE | RDW_ALLCHILDREN,
        );
    }
}

unsafe fn command(id: u16) {
    let (main, pill) = handles();
    if id == EXIT {
        let _ = DestroyWindow(main);
        return;
    }
    if id == OPEN || id == EXPAND {
        if id == EXPAND && !pill.0.is_null() {
            let _ = ShowWindow(pill, SW_HIDE);
        }
        let _ = ShowWindow(main, SW_RESTORE);
        let _ = SetForegroundWindow(main);
        refresh(true);
        return;
    }
    if id == FLOAT {
        toggle_pill();
        return;
    }
    if id == CLOSE {
        let _ = ShowWindow(pill, SW_HIDE);
        refresh(true);
        return;
    }
    if id == PICK {
        pick_timer(pill);
        return;
    }
    let input = if id == ADD {
        get_text(child(main, NAME)).trim().to_owned()
    } else {
        String::new()
    };
    let previous_selection = STATE.with(|s| s.borrow().as_ref().unwrap().selected);
    let previously_visible = !pill.0.is_null() && IsWindowVisible(pill).as_bool();
    let row_input = if id >= ROW_BASE {
        let base = ROW_BASE + (id - ROW_BASE) / ROW_STRIDE * ROW_STRIDE;
        (
            get_text(child(main, base + 8)).trim().to_owned(),
            get_text(child(main, base + 14)).trim().parse::<f64>().ok(),
        )
    } else {
        (String::new(), None)
    };
    let mut rebuild = false;
    let mut show_pill = false;
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut().unwrap();
        let now = epoch_millis();
        match id {
            ADD => {
                if s.rows.len() >= 2900 {
                    s.error = Some("Too many stopwatches.".into());
                    return;
                }
                let next = s
                    .data
                    .stopwatches
                    .iter()
                    .map(|t| t.id)
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1)
                    .max(now);
                let name = if input.is_empty() {
                    format!("Stopwatch {}", s.rows.len() + 1)
                } else {
                    input
                };
                s.data.stopwatches.push(Stopwatch::new(next, name));
                s.selected = Some(next);
                rebuild = true;
            }
            THEME => {
                s.data.theme = if s.data.theme == Theme::Dark {
                    Theme::Light
                } else {
                    Theme::Dark
                };
            }
            START_ALL | PAUSE_ALL => {
                for t in &mut s.data.stopwatches {
                    if t.is_running() != (id == START_ALL) {
                        t.toggle(now);
                    }
                }
            }
            RESET_ALL => {
                for t in &mut s.data.stopwatches {
                    t.reset();
                }
            }
            CLEAR_ALL => {
                s.data.stopwatches.clear();
                s.selected = None;
                s.expanded = None;
                s.expanded_laps = None;
                rebuild = true;
            }
            PLAY | RESET => {
                if let Some(t) = s
                    .data
                    .stopwatches
                    .iter_mut()
                    .find(|t| Some(t.id) == s.selected)
                {
                    if id == PLAY {
                        t.toggle(now);
                    } else {
                        t.reset();
                    }
                }
            }
            _ if id >= ROW_BASE => {
                let index = ((id - ROW_BASE) / ROW_STRIDE) as usize;
                let action = (id - ROW_BASE) % ROW_STRIDE;
                if let Some(t) = s.data.stopwatches.get_mut(index) {
                    s.selected = Some(t.id);
                    match action {
                        0 | 3 => {
                            s.expanded = if s.expanded == Some(t.id) {
                                None
                            } else {
                                Some(t.id)
                            };
                            s.expanded_laps = None;
                        }
                        2 => {
                            show_pill = true;
                        }
                        4 => t.toggle(now),
                        5 => t.record_lap(now),
                        6 => t.reset(),
                        7 => {
                            if s.expanded == Some(t.id) {
                                s.expanded = None;
                                s.expanded_laps = None;
                            }
                            s.data.stopwatches.remove(index);
                            s.selected = s.data.stopwatches.first().map(|t| t.id);
                            rebuild = true;
                        }
                        9 if !row_input.0.is_empty() => {
                            t.name = row_input.0;
                        }
                        10..=13 => t.adjust(
                            match action {
                                10 => -60_000,
                                11 => 60_000,
                                12 => -600_000,
                                _ => 600_000,
                            },
                            now,
                        ),
                        15 | 16 => {
                            if let Some(m) = row_input
                                .1
                                .filter(|m| m.is_finite() && *m > 0.0 && *m < 1e10)
                            {
                                let delta = (m * 60_000.0).round() as i64;
                                t.adjust(if action == 15 { delta } else { -delta }, now);
                            } else {
                                s.error = Some("Enter a positive number of minutes.".into());
                                return;
                            }
                        }
                        17 => t.laps.clear(),
                        19 => {
                            s.expanded_laps = if s.expanded_laps == Some(t.id) {
                                None
                            } else {
                                Some(t.id)
                            };
                        }
                        _ => return,
                    }
                }
            }
            _ => return,
        }
        persist(s);
    });
    if rebuild {
        if let Err(e) = rebuild_rows() {
            report(main, &e.to_string());
        }
        if id == ADD {
            set_text(child(main, NAME), "");
        }
    } else if id == THEME {
        theme();
    } else {
        layout(main);
        refresh(true);
    }
    if show_pill {
        let selected = STATE.with(|s| s.borrow().as_ref().unwrap().selected);
        if previously_visible && previous_selection == selected {
            toggle_pill();
        } else {
            show_floating();
        }
    }
}

unsafe fn place_pill(hwnd: HWND) {
    let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default();
    let mut rect = RECT::default();
    let _ = GetWindowRect(taskbar, &mut rect);
    if rect.right == 0 {
        rect = RECT {
            left: 0,
            top: GetSystemMetrics(SM_CYSCREEN) - 48,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        };
    }
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let width = 280 * dpi / 96;
    let height = 36 * dpi / 96;
    let horizontal = rect.right - rect.left > rect.bottom - rect.top;
    let mut x = rect.left + 8 * dpi / 96;
    let y = if horizontal {
        rect.top + ((rect.bottom - rect.top - height) / 2).max(0)
    } else {
        rect.top + 8 * dpi / 96
    };
    let mut obstacles = PillObstacles {
        hwnd,
        taskbar: rect,
        rects: Vec::new(),
    };
    let _ = EnumWindows(
        Some(pill_obstacle),
        LPARAM((&mut obstacles as *mut PillObstacles) as isize),
    );
    obstacles.rects.sort_by_key(|r| r.left);
    for other in obstacles.rects {
        if other.left < x + width && other.right > x {
            x = other.right + 8 * dpi / 96;
        }
    }
    if x + width > rect.left + (rect.right - rect.left) / 3 {
        x = rect.left + 8 * dpi / 96;
    }
    let saved = STATE.with(|s| s.borrow().as_ref().unwrap().data.floating_position);
    let position = visible_pill_position(
        saved
            .map(|p| POINT { x: p[0], y: p[1] })
            .unwrap_or(POINT { x, y }),
        width,
        height,
    );
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        position.x,
        position.y,
        width,
        height,
        SWP_NOACTIVATE,
    );
    layout_pill(hwnd);
}

fn clamp_pill_position(point: POINT, width: i32, height: i32, bounds: RECT) -> POINT {
    POINT {
        x: point
            .x
            .clamp(bounds.left, (bounds.right - width).max(bounds.left)),
        y: point
            .y
            .clamp(bounds.top, (bounds.bottom - height).max(bounds.top)),
    }
}

unsafe fn visible_pill_position(point: POINT, width: i32, height: i32) -> POINT {
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        clamp_pill_position(point, width, height, info.rcMonitor)
    } else {
        point
    }
}

unsafe fn layout_pill(hwnd: HWND) {
    let mut rect = RECT::default();
    let _ = GetClientRect(hwnd, &mut rect);
    let height = rect.bottom;
    let width = rect.right;
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let region = CreateRoundRectRgn(0, 0, width, height, height, height);
    if SetWindowRgn(hwnd, region, true) == 0 {
        let _ = DeleteObject(HGDIOBJ(region.0));
    }

    for (id, x, w) in [
        (PILL_TIME, 30, 98),
        (PICK, 130, 26),
        (PLAY, 160, 26),
        (RESET, 190, 26),
        (EXPAND, 220, 26),
        (CLOSE, 250, 24),
    ] {
        let _ = SetWindowPos(
            child(hwnd, id),
            HWND::default(),
            x * dpi / 96,
            5 * dpi / 96,
            w * dpi / 96,
            26 * dpi / 96,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_NOREDRAW,
        );
    }
    redraw_layout(hwnd);
}

struct PillObstacles {
    hwnd: HWND,
    taskbar: RECT,
    rects: Vec<RECT>,
}

unsafe extern "system" fn pill_obstacle(hwnd: HWND, lp: LPARAM) -> BOOL {
    let obstacles = &mut *(lp.0 as *mut PillObstacles);
    if hwnd != obstacles.hwnd && IsWindowVisible(hwnd).as_bool() {
        let mut rect = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rect);
        if rect.top >= obstacles.taskbar.top - 8
            && rect.bottom <= obstacles.taskbar.bottom + 8
            && rect.right - rect.left < 600
            && rect.bottom - rect.top < 150
        {
            obstacles.rects.push(rect);
        }
    }
    true.into()
}

unsafe fn show_floating() {
    let (main, pill) = handles();
    if pill.0.is_null() {
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            PILL_CLASS,
            w!("Floating Stop Watch"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            280,
            36,
            main,
            HMENU::default(),
            GetModuleHandleW(None).unwrap(),
            None,
        );
        if let Err(e) = hwnd {
            report(main, &e.to_string());
            return;
        }
    }
    let (_, pill) = handles();
    let _ = ShowWindow(pill, SW_SHOWNOACTIVATE);
    place_pill(pill);
    refresh(true);
}

unsafe fn raise_visible_pill() {
    let (_, pill) = handles();
    let dragging = STATE.with(|s| s.borrow().as_ref().is_some_and(|s| s.pill_dragging));
    if !dragging && !pill.0.is_null() && IsWindowVisible(pill).as_bool() {
        let _ = SetWindowPos(
            pill,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

unsafe fn taskbar_covers_pill(pill: HWND) -> bool {
    let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default();
    if taskbar.0.is_null() {
        return false;
    }
    let mut above = GetWindow(pill, GW_HWNDPREV).unwrap_or_default();
    while !above.0.is_null() {
        if above == taskbar {
            return true;
        }
        above = GetWindow(above, GW_HWNDPREV).unwrap_or_default();
    }
    false
}

unsafe extern "system" fn stacking_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let (main, pill) = handles();
    if pill.0.is_null() || !IsWindowVisible(pill).as_bool() {
        return;
    }
    let reorder = event == EVENT_OBJECT_REORDER
        && (object == OBJID_WINDOW.0 || object == OBJID_CLIENT.0)
        && (hwnd == GetDesktopWindow()
            || hwnd == FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default())
        && taskbar_covers_pill(pill);
    if event == EVENT_SYSTEM_FOREGROUND || reorder {
        // Defer until Windows has finished applying the activation's z-order changes.
        let _ = PostMessageW(main, RAISE_PILL, WPARAM(0), LPARAM(0));
    }
}

struct StackingHooks(Vec<HWINEVENTHOOK>);

impl StackingHooks {
    unsafe fn install() -> Result<Self, String> {
        let mut hooks = Self(Vec::new());
        for event in [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_REORDER] {
            let hook = SetWinEventHook(
                event,
                event,
                HMODULE::default(),
                Some(stacking_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            if hook.0.is_null() {
                return Err(windows::core::Error::from_win32().to_string());
            }
            hooks.0.push(hook);
        }
        Ok(hooks)
    }
}

impl Drop for StackingHooks {
    fn drop(&mut self) {
        for hook in &self.0 {
            unsafe {
                let _ = UnhookWinEvent(*hook);
            }
        }
    }
}

unsafe fn toggle_pill() {
    let (_, pill) = handles();
    if !pill.0.is_null() && IsWindowVisible(pill).as_bool() {
        let _ = ShowWindow(pill, SW_HIDE);
        refresh(true);
    } else {
        show_floating();
    }
}

unsafe fn pick_timer(hwnd: HWND) {
    let timers = STATE.with(|s| s.borrow().as_ref().unwrap().data.stopwatches.clone());
    if let Ok(menu) = CreatePopupMenu() {
        for (i, t) in timers.iter().enumerate() {
            let name = wide(&t.name);
            let _ = AppendMenuW(menu, MF_STRING, 400 + i, PCWSTR(name.as_ptr()));
        }
        let mut rect = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rect);
        let _ = SetForegroundWindow(hwnd);
        let result = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_BOTTOMALIGN,
            rect.left,
            rect.top,
            0,
            hwnd,
            None,
        );
        let index = result.0 - 400;
        if index >= 0 {
            if let Some(t) = timers.get(index as usize) {
                STATE.with(|s| s.borrow_mut().as_mut().unwrap().selected = Some(t.id));
            }
        }
        let _ = DestroyMenu(menu);
        refresh(true);
    }
}

unsafe fn tray_menu(hwnd: HWND) {
    if let Ok(menu) = CreatePopupMenu() {
        for (id, label) in [
            (OPEN, "Open Stop Watch"),
            (FLOAT, "Floating timer"),
            (PLAY, "Start / Pause selected"),
            (EXIT, "Exit"),
        ] {
            let value = wide(label);
            let _ = AppendMenuW(menu, MF_STRING, id as usize, PCWSTR(value.as_ptr()));
        }
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

unsafe fn tray_icon(hwnd: HWND, add: bool) -> bool {
    let mut icon = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        ..Default::default()
    };
    icon.hIcon = STATE.with(|s| s.borrow().as_ref().unwrap().icon);
    for (dest, src) in icon.szTip.iter_mut().zip(wide(APP_TITLE)) {
        *dest = src;
    }
    Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &icon).as_bool()
}

unsafe fn create_app_icon(instance: HINSTANCE) -> windows::core::Result<HICON> {
    let (pixels, mask) = icon_data::pixels_and_mask();
    CreateIcon(instance, 32, 32, 1, 32, mask.as_ptr(), pixels.as_ptr())
}

unsafe fn report(hwnd: HWND, error: &str) {
    let value = wide(error);
    let title = wide(APP_TITLE);
    let _ = MessageBoxW(
        hwnd,
        PCWSTR(value.as_ptr()),
        PCWSTR(title.as_ptr()),
        MB_ICONERROR,
    );
}

unsafe extern "system" fn rows_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            paint_main(hwnd, dc, true);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_COMMAND | WM_DRAWITEM | WM_NOTIFY | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT
        | WM_CTLCOLORLISTBOX | WM_MOUSEWHEEL => {
            SendMessageW(GetParent(hwnd).unwrap_or_default(), msg, wp, lp)
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let y = (((lp.0 >> 16) as u16) as i16 as i32 + 288 * dpi / 96) as u16;
            let translated = LPARAM((lp.0 & 0xffff) | ((y as isize) << 16));
            SendMessageW(GetParent(hwnd).unwrap_or_default(), msg, wp, translated)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pill = GetClassLongPtrW(hwnd, GCW_ATOM) == GetClassInfoAtom::pill_atom();
    match msg {
        WM_CREATE => {
            if pill {
                create_tooltip(hwnd);
                let dark = STATE.with(|s| s.borrow().as_ref().unwrap().data.theme == Theme::Dark);
                let resources = Resources::new(GetDpiForWindow(hwnd).max(96) as i32, dark);
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let s = s.as_mut().unwrap();
                    s.pill = hwnd;
                    s.pill_resources = resources;
                });
                let result = (|| -> windows::core::Result<()> {
                    control(hwnd, PILL_TIME, w!("STATIC"), "00:00.00", SS_OWNERDRAW)?;
                    for (id, label) in [
                        (PICK, "Choose stopwatch"),
                        (PLAY, "Start stopwatch"),
                        (RESET, "Reset stopwatch"),
                        (EXPAND, "Unfloat and open main window"),
                        (CLOSE, "Hide floating timer"),
                    ] {
                        button(hwnd, id, label)?;
                    }
                    Ok(())
                })();
                if result.is_err() {
                    return LRESULT(-1);
                }
                place_pill(hwnd);
            } else {
                STATE.with(|s| s.borrow_mut().as_mut().unwrap().main = hwnd);
                if let Err(e) = create_main(hwnd) {
                    report(hwnd, &e.to_string());
                    return LRESULT(-1);
                }
                let added = tray_icon(hwnd, true);
                STATE.with(|s| s.borrow_mut().as_mut().unwrap().tray = added);
                theme();
                if let Err(e) = rebuild_rows() {
                    report(hwnd, &e.to_string());
                    return LRESULT(-1);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            if pill {
                STATE.with(|s| {
                    let s = s.borrow();
                    let s = s.as_ref().unwrap();
                    let r = &s.pill_resources;
                    let mut rect = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rect);
                    FillRect(dc, &rect, r.background);
                    rect.left += 1;
                    rect.top += 1;
                    rect.right -= 1;
                    rect.bottom -= 1;
                    rounded(
                        dc,
                        rect,
                        rect.bottom - rect.top,
                        r.palette.background,
                        0x8b5cf6,
                    );
                    let running = s
                        .data
                        .stopwatches
                        .iter()
                        .any(|t| Some(t.id) == s.selected && t.is_running());
                    dot(
                        dc,
                        r.rect(14, 13, 10, 10),
                        if running { 0x2dd4aa } else { 0x6a7d96 },
                    );
                });
            } else {
                paint_main(hwnd, dc, false);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST if pill => {
            let mut point = POINT {
                x: (lp.0 as u16) as i16 as i32,
                y: ((lp.0 >> 16) as u16) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut point);
            let target = ChildWindowFromPoint(hwnd, point);
            if target == hwnd || target == child(hwnd, PILL_TIME) {
                LRESULT(HTCAPTION as isize)
            } else {
                LRESULT(HTCLIENT as isize)
            }
        }
        WM_SETCURSOR if pill && lp.0 & 0xffff == HTCAPTION as isize => {
            if let Ok(cursor) = LoadCursorW(None, IDC_SIZEALL) {
                SetCursor(cursor);
            }
            LRESULT(1)
        }
        WM_ENTERSIZEMOVE if pill => {
            STATE.with(|s| s.borrow_mut().as_mut().unwrap().pill_dragging = true);
            LRESULT(0)
        }
        WM_EXITSIZEMOVE if pill => {
            let mut rect = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rect);
            let position = visible_pill_position(
                POINT {
                    x: rect.left,
                    y: rect.top,
                },
                rect.right - rect.left,
                rect.bottom - rect.top,
            );
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                position.x,
                position.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                let s = s.as_mut().unwrap();
                s.pill_dragging = false;
                s.data.floating_position = Some([position.x, position.y]);
                persist(s);
            });
            raise_visible_pill();
            LRESULT(0)
        }
        RAISE_PILL => {
            raise_visible_pill();
            LRESULT(0)
        }
        RESTORE_INSTANCE if !pill => {
            command(OPEN);
            LRESULT(0)
        }
        WM_ACTIVATE if !pill => {
            let result = DefWindowProcW(hwnd, msg, wp, lp);
            if wp.0 & 0xffff != WA_INACTIVE as usize {
                let _ = PostMessageW(hwnd, RAISE_PILL, WPARAM(0), LPARAM(0));
            }
            result
        }
        WM_DRAWITEM => {
            draw_item(&*(lp.0 as *const DRAWITEMSTRUCT), pill);
            LRESULT(1)
        }
        WM_NOTIFY => {
            let header = &*(lp.0 as *const NMHDR);
            if header.code == TTN_GETDISPINFOW {
                let info = &mut *(lp.0 as *mut NMTTDISPINFOW);
                let label = wide(&get_text(HWND(header.idFrom as *mut c_void)));
                for (target, source) in info.szText.iter_mut().zip(label) {
                    *target = source;
                }
                info.szText[79] = 0;
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => STATE.with(|s| {
            let s = s.borrow();
            let s = s.as_ref().unwrap();
            let r = &s.main_resources;
            let dc = HDC(wp.0 as *mut c_void);
            let _ = SetTextColor(dc, color(r.palette.text));
            let _ = SetBkColor(dc, color(r.palette.background));
            LRESULT(r.input.0 as isize)
        }),
        WM_COMMAND => {
            let notification = (wp.0 >> 16) as u16;
            if notification == 0 {
                command((wp.0 & 0xffff) as u16);
            } else if !pill
                && (notification == BN_SETFOCUS as u16
                    || notification == EN_SETFOCUS as u16
                    || notification == LBN_SETFOCUS as u16)
                && (wp.0 & 0xffff) >= ROW_BASE as usize
            {
                let focus = HWND(lp.0 as *mut c_void);
                let mut rect = RECT::default();
                let _ = GetWindowRect(focus, &mut rect);
                let mut origin = POINT {
                    x: rect.left,
                    y: rect.top,
                };
                let _ = ScreenToClient(hwnd, &mut origin);
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let delta = if origin.y < 288 * dpi / 96 {
                    origin.y - 288 * dpi / 96
                } else {
                    (origin.y + rect.bottom - rect.top - client.bottom + 8).max(0)
                };
                if delta != 0 {
                    STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        let s = s.as_mut().unwrap();
                        s.scroll = (s.scroll + delta * 96 / dpi).max(0);
                    });
                    layout(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            refresh(false);
            LRESULT(0)
        }
        WM_SIZE => {
            if wp.0 == SIZE_MINIMIZED as usize {
                if !pill {
                    refresh(false);
                }
                return LRESULT(0);
            }
            if !pill {
                layout(hwnd);
                refresh(false);
            } else {
                layout_pill(hwnd);
            }
            LRESULT(0)
        }
        WM_SHOWWINDOW => {
            if wp.0 != 0 {
                refresh(true);
            } else {
                refresh(false);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DPICHANGED => {
            let rect = &*(lp.0 as *const RECT);
            if pill {
                let dark = STATE.with(|s| s.borrow().as_ref().unwrap().data.theme == Theme::Dark);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let resources = Resources::new(dpi, dark);
                STATE.with(|s| s.borrow_mut().as_mut().unwrap().pill_resources = resources);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    rect.left,
                    rect.top,
                    280 * dpi / 96,
                    36 * dpi / 96,
                    SWP_NOACTIVATE,
                );
            } else {
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                theme();
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
            let (_, widget) = handles();
            if !widget.0.is_null() {
                place_pill(widget);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_GETMINMAXINFO if !pill => {
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            info.ptMinTrackSize = POINT {
                x: 1040 * dpi / 96,
                y: 500 * dpi / 96,
            };
            LRESULT(0)
        }
        WM_MOUSEWHEEL if !pill => {
            let (old, max) = STATE.with(|s| {
                let s = s.borrow();
                let s = s.as_ref().unwrap();
                (s.scroll, s.max_scroll)
            });
            let next = old - ((wp.0 >> 16) as i16 as i32) * 60 / 120;
            STATE.with(|s| s.borrow_mut().as_mut().unwrap().scroll = next.clamp(0, max));
            layout(hwnd);
            refresh(false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE if !pill => {
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let x = (lp.0 as u16) as i16 as i32 * 96 / dpi;
            let y = ((lp.0 >> 16) as u16) as i16 as i32 * 96 / dpi;
            let drag = STATE.with(|s| {
                let mut s = s.borrow_mut();
                let s = s.as_mut().unwrap();
                if msg == WM_LBUTTONDOWN
                    && x >= client.right * 96 / dpi - 16
                    && y >= 288
                    && s.max_scroll > 0
                {
                    s.scrolling = true;
                }
                if s.scrolling {
                    let height = (client.bottom * 96 / dpi - 288).max(1);
                    s.scroll = ((y - 288) * s.max_scroll / height).clamp(0, s.max_scroll);
                }
                s.scrolling
            });
            if drag {
                windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                layout(hwnd);
                refresh(false);
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_LBUTTONUP if !pill => {
            STATE.with(|s| s.borrow_mut().as_mut().unwrap().scrolling = false);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        TRAY => {
            if lp.0 as u32 == WM_RBUTTONUP {
                tray_menu(hwnd);
            } else if lp.0 as u32 == WM_LBUTTONDBLCLK {
                command(OPEN);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if pill {
                let _ = ShowWindow(hwnd, SW_HIDE);
                refresh(true);
            } else {
                let tray = STATE.with(|s| s.borrow().as_ref().unwrap().tray);
                if tray {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    refresh(false);
                } else {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if pill {
                STATE.with(|s| s.borrow_mut().as_mut().unwrap().pill = HWND::default());
            } else {
                let _ = tray_icon(hwnd, false);
                let _ = KillTimer(hwnd, 1);
                STATE.with(|s| {
                    let s = s.borrow();
                    let _ = RemovePropW(hwnd, PCWSTR(s.as_ref().unwrap().instance_key.as_ptr()));
                });
                let icon = STATE.with(|s| s.borrow().as_ref().unwrap().icon);
                let _ = DestroyIcon(icon);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

struct GetClassInfoAtom;
thread_local! {static PILL_ATOM: RefCell<usize> = const {RefCell::new(0)};}
impl GetClassInfoAtom {
    fn pill_atom() -> usize {
        PILL_ATOM.with(|a| *a.borrow())
    }
}

struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct InstanceSearch<'a> {
    key: &'a [u16],
    hwnd: HWND,
}

unsafe extern "system" fn find_instance(hwnd: HWND, lp: LPARAM) -> BOOL {
    let search = &mut *(lp.0 as *mut InstanceSearch<'_>);
    if !GetPropW(hwnd, PCWSTR(search.key.as_ptr())).0.is_null() {
        search.hwnd = hwnd;
        return false.into();
    }
    true.into()
}

unsafe fn restore_instance(key: &[u16]) -> bool {
    for _ in 0..100 {
        let mut search = InstanceSearch {
            key,
            hwnd: HWND::default(),
        };
        let _ = EnumWindows(
            Some(find_instance),
            LPARAM((&mut search as *mut InstanceSearch<'_>) as isize),
        );
        if !search.hwnd.0.is_null() {
            let mut process = 0;
            GetWindowThreadProcessId(search.hwnd, Some(&mut process));
            let _ = AllowSetForegroundWindow(process);
            return PostMessageW(search.hwnd, RESTORE_INSTANCE, WPARAM(0), LPARAM(0)).is_ok();
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

fn run() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA is unavailable")?)
        .join("StopwatchRust");
    let mut hasher = DefaultHasher::new();
    dir.to_string_lossy().to_lowercase().hash(&mut hasher);
    let instance_name = format!("StopwatchRust-{:016x}", hasher.finish());
    let instance_key = wide(&instance_name);
    let mutex_name = wide(&format!("Local\\{instance_name}"));
    let _instance = unsafe {
        let handle =
            CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())).map_err(|e| e.to_string())?;
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let guard = InstanceGuard(handle);
        if exists {
            if restore_instance(&instance_key) {
                return Ok(());
            }
            return Err("Stop Watch is already running but could not be opened.".into());
        }
        guard
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("settings.json");
    let mut data = if path.exists() {
        serde_json::from_slice::<AppData>(&std::fs::read(&path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?
    } else {
        AppData::default()
    };
    let title_changed = data.title != APP_TITLE;
    data.title = APP_TITLE.to_owned();
    let dark = data.theme == Theme::Dark;
    unsafe {
        let _drawing = DrawingRuntime::start()?;
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        });
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance: HINSTANCE = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
        let selected = data.stopwatches.first().map(|t| t.id);
        let icon = create_app_icon(instance).map_err(|e| e.to_string())?;
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                data,
                path,
                instance_key,
                main: HWND::default(),
                pill: HWND::default(),
                rows: Vec::new(),
                selected,
                expanded: None,
                expanded_laps: None,
                scroll: 0,
                max_scroll: 0,
                scrolling: false,
                pill_dragging: false,
                keyboard_focus: false,
                main_resources: Resources::new(96, dark),
                pill_resources: Resources::new(96, dark),
                tray: false,
                icon,
                error: None,
            })
        });
        if title_changed {
            STATE.with(|s| persist(s.borrow_mut().as_mut().unwrap()));
        }
        for name in [MAIN_CLASS, PILL_CLASS, ROW_CLASS] {
            let class = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: if name == ROW_CLASS {
                    Some(rows_proc)
                } else {
                    Some(procedure)
                },
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.to_string())?,
                lpszClassName: name,
                hIcon: icon,
                ..Default::default()
            };
            let atom = RegisterClassW(&class);
            if atom == 0 {
                return Err(windows::core::Error::from_win32().to_string());
            }
            if name == PILL_CLASS {
                PILL_ATOM.with(|a| *a.borrow_mut() = atom as usize);
            }
        }
        let title = STATE.with(|s| wide(&s.borrow().as_ref().unwrap().data.title));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            MAIN_CLASS,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1200,
            720,
            HWND::default(),
            HMENU::default(),
            instance,
            None,
        )
        .map_err(|e| e.to_string())?;
        STATE
            .with(|s| {
                let s = s.borrow();
                SetPropW(
                    hwnd,
                    PCWSTR(s.as_ref().unwrap().instance_key.as_ptr()),
                    HANDLE(std::ptr::dangling_mut::<c_void>()),
                )
            })
            .map_err(|e| e.to_string())?;
        let _stacking_hooks = StackingHooks::install()?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        refresh(true);
        let mut msg = MSG::default();
        loop {
            let result = GetMessageW(&mut msg, None, 0, 0);
            if result.0 == 0 {
                break;
            }
            if result.0 == -1 {
                return Err(windows::core::Error::from_win32().to_string());
            }
            let (_, pill) = handles();
            let target =
                if !pill.0.is_null() && (msg.hwnd == pill || IsChild(pill, msg.hwnd).as_bool()) {
                    pill
                } else {
                    hwnd
                };
            let keyboard = match msg.message {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => Some(false),
                _ => None,
            };
            if let Some(keyboard) = keyboard {
                let changed = STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let s = s.as_mut().unwrap();
                    let changed = s.keyboard_focus != keyboard;
                    s.keyboard_focus = keyboard;
                    changed
                });
                if changed {
                    let focus = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
                    if !focus.0.is_null() {
                        let _ = InvalidateRect(focus, None, false);
                    }
                }
            }
            if msg.message == WM_KEYDOWN && msg.wParam.0 == 13 {
                let id = GetDlgCtrlID(msg.hwnd) as u16;
                if id == NAME {
                    command(ADD);
                    continue;
                }
                if id >= ROW_BASE {
                    let offset = (id - ROW_BASE) % ROW_STRIDE;
                    if offset == 8 || offset == 14 {
                        command(id + 1);
                        continue;
                    }
                }
                let mut class = [0u16; 16];
                let count = GetClassNameW(msg.hwnd, &mut class).max(0) as usize;
                if String::from_utf16_lossy(&class[..count]) == "Button" {
                    SendMessageW(msg.hwnd, BM_CLICK, WPARAM(0), LPARAM(0));
                    continue;
                }
            }
            if !IsDialogMessageW(target, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        STATE.with(|s| *s.borrow_mut() = None);
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        unsafe {
            report(HWND::default(), &e);
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pill_time_preserves_hours_only_when_needed() {
        assert_eq!(compact_duration(2_742_250), "45:42.25");
        assert_eq!(compact_duration(3_600_000), "01:00:00.00");
    }

    #[test]
    fn layout_redraw_invalidates_nested_controls() {
        unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            let parent = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
                -32000,
                -32000,
                300,
                200,
                HWND::default(),
                HMENU::default(),
                instance,
                None,
            )
            .unwrap();
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
                0,
                0,
                200,
                100,
                parent,
                HMENU::default(),
                instance,
                None,
            )
            .unwrap();
            let button = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                w!("test"),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                80,
                30,
                child,
                HMENU::default(),
                instance,
                None,
            )
            .unwrap();
            for window in [parent, child, button] {
                let _ = ValidateRect(window, None);
            }
            redraw_layout(parent);
            let invalidated =
                [parent, child, button].map(|window| GetUpdateRect(window, None, false).as_bool());
            let _ = DestroyWindow(parent);
            assert_eq!(invalidated, [true; 3]);
        }
    }

    #[test]
    fn moved_pill_remains_inside_its_monitor() {
        let bounds = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        for (input, expected) in [
            (POINT { x: -2100, y: -50 }, (-1920, 0)),
            (POINT { x: -20, y: 1060 }, (-280, 1044)),
            (POINT { x: -1000, y: 500 }, (-1000, 500)),
        ] {
            let actual = clamp_pill_position(input, 280, 36, bounds);
            assert_eq!((actual.x, actual.y), expected);
        }
    }
}
