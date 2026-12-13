// Native Win32 DPI-aware editor for the words kept in English ("Từ luôn giữ tiếng Anh...").
// One word per line. The text is read back line by line with EM_GETLINE; the dialog never
// asks a window for its whole text (source rule 3).

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::features::{self, WordList};
use crate::win32::{self, HFONT, HWND, LPARAM, LRESULT, WPARAM};

const DLG_CLASS: &str = "VietypeEnglishWordsDialog";
const TITLE: &str = "Từ luôn giữ tiếng Anh";

const IDC_HINT: usize = 200;
const IDC_EDIT: usize = 201;
const IDC_COUNT: usize = 202;
const IDC_CLEAR_BTN: usize = 203;
const IDC_SAVE_BTN: usize = 204;
const IDC_CANCEL_BTN: usize = 205;

const EM_GETLINECOUNT: u32 = 0x00BA;
const EM_LINEINDEX: u32 = 0x00BB;
const EM_LINELENGTH: u32 = 0x00C1;
const EM_GETLINE: u32 = 0x00C4;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EN_CHANGE: u16 = 0x0300;
const WA_INACTIVE: usize = 0;
// 500 words of 32 units, with a line break each.
const TEXT_LIMIT: usize = features::MAX_ENGLISH_WORDS * (features::MAX_SHORTCUT_KEY + 2) + 256;

static ACTIVE_DIALOG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    static CLASS_REGISTERED: Cell<bool> = const { Cell::new(false) };
}

struct DialogState<'a> {
    hwnd: HWND,
    dpi: i32,
    hint: HWND,
    edit: HWND,
    count: HWND,
    clear_btn: HWND,
    save_btn: HWND,
    cancel_btn: HWND,
    pause_typing: &'a mut dyn FnMut(bool),
    result: Option<WordList>,
    done: bool,
}

fn scale(v: i32, dpi: i32) -> i32 {
    (v * dpi + 48) / 96
}

fn set_font(hwnd: HWND, font: HFONT) {
    unsafe {
        win32::SendMessageW(hwnd, win32::WM_SETFONT, font as WPARAM, 1);
    }
}

fn set_text(hwnd: HWND, s: &str) {
    let w = win32::to_wide(s);
    unsafe {
        win32::SetWindowTextW(hwnd, w.as_ptr());
    }
}

// The edit's text, one line at a time.
fn edit_text(edit: HWND) -> String {
    let lines = unsafe { win32::SendMessageW(edit, EM_GETLINECOUNT, 0, 0) }.max(0) as usize;
    let mut out = String::new();
    for i in 0..lines {
        let start = unsafe { win32::SendMessageW(edit, EM_LINEINDEX, i, 0) };
        if start < 0 {
            break;
        }
        let len = unsafe { win32::SendMessageW(edit, EM_LINELENGTH, start as usize, 0) }.max(0) as usize;
        if len > 0 {
            let cap = (len + 1).max(2);
            let mut buf = vec![0u16; cap];
            buf[0] = cap.min(0xFFFF) as u16;
            let got = unsafe { win32::SendMessageW(edit, EM_GETLINE, i, buf.as_mut_ptr() as LPARAM) }.max(0) as usize;
            out.push_str(&String::from_utf16_lossy(&buf[..got.min(cap)]));
        }
        out.push('\n');
    }
    out
}

// Words read from the text, and how many tokens could not be kept.
fn read_words(text: &str) -> (WordList, usize) {
    let mut list = WordList::new();
    let mut skipped = 0usize;
    for token in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        if !token.is_empty() && !list.insert(token.to_string()) {
            skipped += 1;
        }
    }
    (list, skipped)
}

fn update_count(st: &DialogState) {
    let (list, skipped) = read_words(&edit_text(st.edit));
    let mut s = format!("{} từ. Lưu được nhiều nhất {} từ.", list.len(), features::MAX_ENGLISH_WORDS);
    if skipped > 0 {
        s.push_str(&format!(" {} từ sẽ bị bỏ qua (dài quá {} ký tự hoặc quá số từ).", skipped, features::MAX_SHORTCUT_KEY));
    }
    set_text(st.count, &s);
}

fn layout_controls(st: &DialogState) {
    let mut rc = win32::RECT::default();
    unsafe {
        win32::GetClientRect(st.hwnd, &mut rc);
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let d = st.dpi;
    let pad = scale(10, d);
    let gap = scale(6, d);
    let hint_h = scale(52, d);
    let count_h = scale(34, d);
    let btn_h = scale(28, d);
    let inner_w = (w - pad * 2).max(scale(100, d));
    let edit_y = pad + hint_h + gap;
    let foot_y = h - pad - btn_h;
    let count_y = foot_y - gap - count_h;
    let edit_h = (count_y - gap - edit_y).max(scale(60, d));
    let btn_w = scale(80, d);
    unsafe {
        win32::MoveWindow(st.hint, pad, pad, inner_w, hint_h, 1);
        win32::MoveWindow(st.edit, pad, edit_y, inner_w, edit_h, 1);
        win32::MoveWindow(st.count, pad, count_y, inner_w, count_h, 1);
        win32::MoveWindow(st.clear_btn, pad, foot_y, scale(88, d), btn_h, 1);
        win32::MoveWindow(st.cancel_btn, w - pad - btn_w, foot_y, btn_w, btn_h, 1);
        win32::MoveWindow(st.save_btn, w - pad - btn_w - scale(8, d) - btn_w, foot_y, btn_w, btn_h, 1);
    }
}

fn ask(owner: HWND, msg: &str) -> bool {
    let mw = win32::to_wide(msg);
    let tw = win32::to_wide(TITLE);
    unsafe {
        win32::MessageBoxW(owner, mw.as_ptr(), tw.as_ptr(), win32::MB_OKCANCEL | win32::MB_ICONQUESTION) == win32::IDOK
    }
}

fn on_save(st: &mut DialogState) {
    let (list, skipped) = read_words(&edit_text(st.edit));
    if skipped > 0
        && !ask(
            st.hwnd,
            &format!(
                "Lưu {} từ. {} từ sẽ bị bỏ qua vì dài quá {} ký tự, có ký tự lạ, hoặc vì danh sách đã có {} từ.\n\nVẫn lưu?",
                list.len(),
                skipped,
                features::MAX_SHORTCUT_KEY,
                features::MAX_ENGLISH_WORDS
            ),
        )
    {
        return;
    }
    st.result = Some(list);
    st.done = true;
    unsafe {
        win32::DestroyWindow(st.hwnd);
    }
}

extern "system" fn dlg_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = unsafe { win32::GetWindowLongPtrW(hwnd, win32::GWLP_USERDATA) as *mut DialogState };
    if ptr.is_null() {
        return unsafe { win32::DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let st = unsafe { &mut *ptr };
    match msg {
        win32::WM_SIZE => {
            layout_controls(st);
            0
        }
        win32::WM_GETMINMAXINFO => {
            let mmi = unsafe { &mut *(lparam as *mut win32::MINMAXINFO) };
            mmi.ptMinTrackSize.x = scale(320, st.dpi);
            mmi.ptMinTrackSize.y = scale(300, st.dpi);
            0
        }
        win32::WM_CTLCOLORSTATIC => unsafe {
            win32::SetBkMode(wparam as win32::HDC, 1);
            win32::GetSysColorBrush(win32::COLOR_BTNFACE) as LRESULT
        },
        win32::WM_ACTIVATE => {
            let active = (wparam & 0xFFFF) != WA_INACTIVE;
            let focused = active && unsafe { win32::GetFocus() == st.edit };
            (st.pause_typing)(focused);
            0
        }
        win32::WM_COMMAND => {
            let id = wparam & 0xFFFF;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if id == IDC_EDIT {
                if code == win32::EN_SETFOCUS {
                    (st.pause_typing)(true);
                } else if code == win32::EN_KILLFOCUS {
                    (st.pause_typing)(false);
                } else if code == EN_CHANGE {
                    update_count(st);
                }
            } else if code == win32::BN_CLICKED {
                match id {
                    IDC_CLEAR_BTN => {
                        set_text(st.edit, "");
                        update_count(st);
                        unsafe { win32::SetFocus(st.edit) };
                    }
                    IDC_SAVE_BTN => on_save(st),
                    IDC_CANCEL_BTN => {
                        st.done = true;
                        unsafe { win32::DestroyWindow(hwnd) };
                    }
                    _ => {}
                }
            }
            0
        }
        win32::WM_CLOSE => {
            st.done = true;
            unsafe { win32::DestroyWindow(hwnd) };
            0
        }
        win32::WM_DESTROY => {
            (st.pause_typing)(false);
            st.done = true;
            0
        }
        _ => unsafe { win32::DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn show(current: &WordList, pause_typing: &mut dyn FnMut(bool)) -> Option<WordList> {
    let existing = ACTIVE_DIALOG.load(Ordering::SeqCst);
    if !existing.is_null() && unsafe { win32::IsWindow(existing) != 0 } {
        unsafe { win32::SetForegroundWindow(existing) };
        return None;
    }

    let hinst = unsafe { win32::GetModuleHandleW(std::ptr::null()) };
    let cls_w = win32::to_wide(DLG_CLASS);
    if !CLASS_REGISTERED.with(|c| c.get()) {
        let wc = win32::WNDCLASSEXW {
            cbSize: std::mem::size_of::<win32::WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(dlg_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: unsafe { win32::LoadCursorW(std::ptr::null_mut(), win32::IDC_ARROW) },
            hbrBackground: unsafe { win32::GetSysColorBrush(win32::COLOR_BTNFACE) },
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_w.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        unsafe { win32::RegisterClassExW(&wc) };
        CLASS_REGISTERED.with(|c| c.set(true));
    }

    let dpi = unsafe {
        let dc = win32::GetDC(std::ptr::null_mut());
        if dc.is_null() {
            96
        } else {
            let y = win32::GetDeviceCaps(dc, win32::LOGPIXELSY);
            win32::ReleaseDC(std::ptr::null_mut(), dc);
            if y > 0 { y } else { 96 }
        }
    };

    let win_w = scale(400, dpi);
    let win_h = scale(440, dpi);
    let scr_w = unsafe { win32::GetSystemMetrics(win32::SM_CXSCREEN) };
    let scr_h = unsafe { win32::GetSystemMetrics(win32::SM_CYSCREEN) };
    let title_w = win32::to_wide(TITLE);
    let hwnd = unsafe {
        win32::CreateWindowExW(
            win32::WS_EX_DLGMODALFRAME,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            win32::WS_OVERLAPPED | win32::WS_CAPTION | win32::WS_SYSMENU | win32::WS_THICKFRAME,
            ((scr_w - win_w) / 2).max(0),
            ((scr_h - win_h) / 2).max(0),
            win_w,
            win_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return None;
    }
    ACTIVE_DIALOG.store(hwnd, Ordering::SeqCst);

    let font_face = win32::to_wide("Segoe UI");
    let font = unsafe {
        win32::CreateFontW(
            -scale(12, dpi),
            0,
            0,
            0,
            win32::FW_NORMAL,
            0,
            0,
            0,
            win32::DEFAULT_CHARSET,
            win32::OUT_DEFAULT_PRECIS,
            win32::CLIP_DEFAULT_PRECIS,
            win32::CLEARTYPE_QUALITY,
            win32::DEFAULT_PITCH,
            font_face.as_ptr(),
        )
    };
    let create_child = |cls: &str, text: &str, ex: u32, style: u32, id: usize| -> HWND {
        let cw = win32::to_wide(cls);
        let tw = win32::to_wide(text);
        let h = unsafe {
            win32::CreateWindowExW(
                ex,
                cw.as_ptr(),
                tw.as_ptr(),
                win32::WS_CHILD | win32::WS_VISIBLE | style,
                0,
                0,
                10,
                10,
                hwnd,
                id as win32::HMENU,
                hinst,
                std::ptr::null_mut(),
            )
        };
        if !font.is_null() {
            set_font(h, font);
        }
        h
    };

    let hint = create_child(
        "STATIC",
        "Mỗi dòng một từ, không phân biệt hoa thường. Gõ xong một từ trong danh sách, vietype giữ \
        nguyên phím bạn gõ mà không đổi sang tiếng Việt. Muốn đổi một lần, bấm phím đổi chữ.",
        0,
        win32::SS_LEFT,
        IDC_HINT,
    );
    let edit = create_child(
        "EDIT",
        "",
        win32::WS_EX_CLIENTEDGE,
        win32::WS_TABSTOP
            | win32::WS_VSCROLL
            | win32::ES_MULTILINE
            | win32::ES_AUTOVSCROLL
            | win32::ES_AUTOHSCROLL
            | win32::ES_WANTRETURN,
        IDC_EDIT,
    );
    unsafe {
        win32::SendMessageW(edit, EM_SETLIMITTEXT, TEXT_LIMIT, 0);
    }
    let count = create_child("STATIC", "", 0, win32::SS_LEFT, IDC_COUNT);
    let clear_btn = create_child("BUTTON", "Xóa hết", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_CLEAR_BTN);
    let save_btn = create_child("BUTTON", "Lưu", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_SAVE_BTN);
    let cancel_btn = create_child("BUTTON", "Hủy", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_CANCEL_BTN);

    let mut state = DialogState {
        hwnd,
        dpi,
        hint,
        edit,
        count,
        clear_btn,
        save_btn,
        cancel_btn,
        pause_typing,
        result: None,
        done: false,
    };
    // The window procedure sees the state only after the text is in, so EN_CHANGE from
    // SetWindowTextW is counted once below.
    set_text(edit, &current.sorted_words().join("\r\n"));
    unsafe {
        win32::SetWindowLongPtrW(hwnd, win32::GWLP_USERDATA, (&mut state as *mut DialogState) as isize);
    }
    layout_controls(&state);
    update_count(&state);
    unsafe {
        win32::ShowWindow(hwnd, win32::SW_SHOW);
        win32::UpdateWindow(hwnd);
        win32::SetForegroundWindow(hwnd);
        win32::SetFocus(edit);
    }

    let mut msg = win32::MSG::default();
    while !state.done {
        let ret = unsafe { win32::GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            if ret == 0 {
                unsafe { win32::PostQuitMessage(msg.wParam as i32) };
            }
            break;
        }
        if msg.message == win32::WM_KEYDOWN && msg.wParam == 0x1B {
            state.done = true;
            unsafe { win32::DestroyWindow(hwnd) };
            break;
        }
        if unsafe { win32::IsDialogMessageW(hwnd, &msg) } == 0 {
            unsafe {
                win32::TranslateMessage(&msg);
                win32::DispatchMessageW(&msg);
            }
        }
    }

    (state.pause_typing)(false);
    ACTIVE_DIALOG.store(std::ptr::null_mut(), Ordering::SeqCst);
    if !font.is_null() {
        unsafe { win32::DeleteObject(font) };
    }
    state.result
}
