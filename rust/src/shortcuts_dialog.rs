// Native Win32 DPI-aware editor for text shortcuts ("Sửa gõ tắt...").

use std::cell::Cell;
use std::ffi::c_void;
use std::io::Read;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::features::{self, ShortcutMap};
use crate::shortcut_text;
use crate::win32::{self, HFONT, HWND, LPARAM, LRESULT, WPARAM};

const DLG_CLASS: &str = "VietypeShortcutsDialog";

const IDC_HINT: usize = 100;
const IDC_LIST: usize = 101;
const IDC_KEY_LBL: usize = 102;
const IDC_KEY_EDIT: usize = 103;
const IDC_VAL_LBL: usize = 104;
const IDC_VAL_EDIT: usize = 105;
const IDC_APPLY_BTN: usize = 106;
const IDC_DELETE_BTN: usize = 107;
const IDC_SAVE_BTN: usize = 108;
const IDC_CANCEL_BTN: usize = 109;
const IDC_RESTORE_BTN: usize = 110;
const IDC_IMPORT_BTN: usize = 111;
const IDC_EXPORT_BTN: usize = 112;

const TITLE: &str = "Sửa gõ tắt";
const MAX_IMPORT_BYTES: usize = 4 * 1024 * 1024;
const PATH_CHARS: usize = 1024;

const EM_GETLINE: u32 = 0x00C4;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const WA_INACTIVE: usize = 0;

static ACTIVE_DIALOG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

struct DialogState<'a> {
    hwnd: HWND,
    dpi: i32,
    hint: HWND,
    list: HWND,
    key_lbl: HWND,
    key_edit: HWND,
    val_lbl: HWND,
    val_edit: HWND,
    apply_btn: HWND,
    delete_btn: HWND,
    save_btn: HWND,
    cancel_btn: HWND,
    restore_btn: HWND,
    import_btn: HWND,
    export_btn: HWND,
    rows: Vec<(String, String)>,
    pause_typing: &'a mut dyn FnMut(bool),
    result: Option<ShortcutMap>,
    done: bool,
    updating_inputs: bool,
}

thread_local! {
    static CLASS_REGISTERED: Cell<bool> = const { Cell::new(false) };
}

fn scale(v: i32, dpi: i32) -> i32 {
    (v * dpi + 48) / 96
}

fn get_edit_text(edit: HWND) -> String {
    let len = unsafe { win32::SendMessageW(edit, win32::WM_GETTEXTLENGTH, 0, 0) } as usize;
    if len == 0 {
        return String::new();
    }
    let cap = (len + 2).max(4);
    let mut buf = vec![0u16; cap];
    // EM_GETLINE expects the buffer capacity in the first u16 word.
    buf[0] = (cap.min(0x7FFF)) as u16;
    let copied = unsafe { win32::SendMessageW(edit, EM_GETLINE, 0, buf.as_mut_ptr() as LPARAM) } as usize;
    String::from_utf16_lossy(&buf[..copied.min(cap)])
}

fn set_edit_text(edit: HWND, s: &str) {
    let w = win32::to_wide(s);
    unsafe {
        win32::SetWindowTextW(edit, w.as_ptr());
    }
}

fn set_font(hwnd: HWND, font: HFONT) {
    unsafe {
        win32::SendMessageW(hwnd, win32::WM_SETFONT, font as WPARAM, 1);
    }
}

fn selected_row(list: HWND) -> Option<usize> {
    let idx = unsafe {
        win32::SendMessageW(list, win32::LVM_GETNEXTITEM, usize::MAX, win32::LVNI_SELECTED as LPARAM)
    };
    if idx >= 0 { Some(idx as usize) } else { None }
}

fn insert_lv_row(list: HWND, idx: usize, key: &str, val: &str) {
    let mut kw = win32::to_wide(key);
    let mut item = win32::LVITEMW {
        mask: win32::LVIF_TEXT,
        iItem: idx as i32,
        iSubItem: 0,
        pszText: kw.as_mut_ptr(),
        ..Default::default()
    };
    unsafe {
        win32::SendMessageW(list, win32::LVM_INSERTITEMW, 0, (&mut item as *mut win32::LVITEMW) as LPARAM);
    }
    let mut vw = win32::to_wide(val);
    let mut sub = win32::LVITEMW {
        iSubItem: 1,
        pszText: vw.as_mut_ptr(),
        ..Default::default()
    };
    unsafe {
        win32::SendMessageW(
            list,
            win32::LVM_SETITEMTEXTW,
            idx,
            (&mut sub as *mut win32::LVITEMW) as LPARAM,
        );
    }
}

fn update_lv_row(list: HWND, idx: usize, key: &str, val: &str) {
    let mut kw = win32::to_wide(key);
    let mut s0 = win32::LVITEMW {
        iSubItem: 0,
        pszText: kw.as_mut_ptr(),
        ..Default::default()
    };
    let mut vw = win32::to_wide(val);
    let mut s1 = win32::LVITEMW {
        iSubItem: 1,
        pszText: vw.as_mut_ptr(),
        ..Default::default()
    };
    unsafe {
        win32::SendMessageW(list, win32::LVM_SETITEMTEXTW, idx, (&mut s0 as *mut win32::LVITEMW) as LPARAM);
        win32::SendMessageW(list, win32::LVM_SETITEMTEXTW, idx, (&mut s1 as *mut win32::LVITEMW) as LPARAM);
    }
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
    let edit_h = scale(24, d);
    let lbl_h = scale(18, d);
    let btn_h = scale(28, d);
    let footer_h = btn_h * 2 + gap + pad * 2;
    let editor_row_h = lbl_h + scale(2, d) + edit_h + pad;

    let list_y = pad + hint_h + gap;
    let list_h = (h - list_y - editor_row_h - footer_h).max(scale(80, d));
    let list_w = (w - pad * 2).max(scale(100, d));

    unsafe {
        win32::MoveWindow(st.hint, pad, pad, list_w, hint_h, 1);
        win32::MoveWindow(st.list, pad, list_y, list_w, list_h, 1);

        let col0 = (list_w * 35) / 100;
        let col1 = (list_w - col0 - scale(22, d)).max(scale(80, d));
        win32::SendMessageW(st.list, win32::LVM_SETCOLUMNWIDTH, 0, col0 as LPARAM);
        win32::SendMessageW(st.list, win32::LVM_SETCOLUMNWIDTH, 1, col1 as LPARAM);

        let ed_y = list_y + list_h + gap;
        let apply_w = scale(88, d);
        let key_w = ((list_w - apply_w - gap * 2) * 35 / 100).max(scale(70, d));
        let val_w = (list_w - key_w - apply_w - gap * 2).max(scale(90, d));

        win32::MoveWindow(st.key_lbl, pad, ed_y, key_w, lbl_h, 1);
        win32::MoveWindow(st.val_lbl, pad + key_w + gap, ed_y, val_w, lbl_h, 1);

        let box_y = ed_y + lbl_h + scale(2, d);
        win32::MoveWindow(st.key_edit, pad, box_y, key_w, edit_h, 1);
        win32::MoveWindow(st.val_edit, pad + key_w + gap, box_y, val_w, edit_h, 1);
        win32::MoveWindow(
            st.apply_btn,
            pad + key_w + gap + val_w + gap,
            box_y - scale(1, d),
            apply_w,
            edit_h + scale(2, d),
            1,
        );

        let tools_y = h - pad - btn_h * 2 - gap;
        let restore_w = scale(132, d);
        let file_w = scale(108, d);
        win32::MoveWindow(st.restore_btn, pad, tools_y, restore_w, btn_h, 1);
        win32::MoveWindow(st.import_btn, pad + restore_w + gap, tools_y, file_w, btn_h, 1);
        win32::MoveWindow(st.export_btn, pad + restore_w + gap + file_w + gap, tools_y, file_w, btn_h, 1);

        let foot_y = h - pad - btn_h;
        let del_w = scale(88, d);
        let save_w = scale(80, d);
        let cancel_w = scale(80, d);
        win32::MoveWindow(st.delete_btn, pad, foot_y, del_w, btn_h, 1);
        win32::MoveWindow(st.cancel_btn, w - pad - cancel_w, foot_y, cancel_w, btn_h, 1);
        win32::MoveWindow(
            st.save_btn,
            w - pad - cancel_w - scale(8, d) - save_w,
            foot_y,
            save_w,
            btn_h,
            1,
        );
    }
}

fn show_warning(owner: HWND, msg: &str) {
    let mw = win32::to_wide(msg);
    let tw = win32::to_wide(TITLE);
    unsafe {
        win32::MessageBoxW(owner, mw.as_ptr(), tw.as_ptr(), win32::MB_OK | win32::MB_ICONWARNING);
    }
}

fn show_info(owner: HWND, msg: &str) {
    let mw = win32::to_wide(msg);
    let tw = win32::to_wide(TITLE);
    unsafe {
        win32::MessageBoxW(owner, mw.as_ptr(), tw.as_ptr(), win32::MB_OK | win32::MB_ICONINFORMATION);
    }
}

fn reload_list(st: &mut DialogState) {
    unsafe {
        win32::SendMessageW(st.list, win32::LVM_DELETEALLITEMS, 0, 0);
    }
    for (idx, (k, v)) in st.rows.iter().enumerate() {
        insert_lv_row(st.list, idx, k, v);
    }
    st.updating_inputs = true;
    set_edit_text(st.key_edit, "");
    set_edit_text(st.val_edit, "");
    st.updating_inputs = false;
}

fn on_restore(st: &mut DialogState) {
    let defaults = features::default_shortcuts();
    let msg = format!(
        "Thay cả danh sách bằng {} gõ tắt mặc định? Danh sách chỉ đổi hẳn khi bạn bấm Lưu.",
        defaults.len()
    );
    let mw = win32::to_wide(&msg);
    let tw = win32::to_wide(TITLE);
    let answer = unsafe {
        win32::MessageBoxW(st.hwnd, mw.as_ptr(), tw.as_ptr(), win32::MB_OKCANCEL | win32::MB_ICONQUESTION)
    };
    if answer != win32::IDOK {
        return;
    }
    st.rows = defaults.sorted_entries();
    reload_list(st);
}

// Shows the open or save box and gives back the path the user picked, with the number of
// the file type chosen (1-based).
fn pick_file(owner: HWND, save: bool, filter: &str, title: &str, name: &str) -> Option<(String, u32)> {
    let filter_w: Vec<u16> = filter.encode_utf16().chain(std::iter::once(0)).collect();
    let title_w = win32::to_wide(title);
    let def_ext = win32::to_wide("txt");
    let mut file = vec![0u16; PATH_CHARS];
    for (i, u) in name.encode_utf16().take(PATH_CHARS - 1).enumerate() {
        file[i] = u;
    }
    let mut ofn = win32::OPENFILENAMEW {
        lStructSize: std::mem::size_of::<win32::OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        hInstance: std::ptr::null_mut(),
        lpstrFilter: filter_w.as_ptr(),
        lpstrCustomFilter: std::ptr::null_mut(),
        nMaxCustFilter: 0,
        nFilterIndex: 1,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: PATH_CHARS as u32,
        lpstrFileTitle: std::ptr::null_mut(),
        nMaxFileTitle: 0,
        lpstrInitialDir: std::ptr::null(),
        lpstrTitle: title_w.as_ptr(),
        Flags: win32::OFN_EXPLORER
            | win32::OFN_HIDEREADONLY
            | win32::OFN_NOCHANGEDIR
            | win32::OFN_PATHMUSTEXIST
            | if save { win32::OFN_OVERWRITEPROMPT } else { win32::OFN_FILEMUSTEXIST },
        nFileOffset: 0,
        nFileExtension: 0,
        lpstrDefExt: if save { def_ext.as_ptr() } else { std::ptr::null() },
        lCustData: 0,
        lpfnHook: std::ptr::null(),
        lpTemplateName: std::ptr::null(),
        pvReserved: std::ptr::null_mut(),
        dwReserved: 0,
        FlagsEx: 0,
    };
    let ok = unsafe {
        if save {
            win32::GetSaveFileNameW(&mut ofn)
        } else {
            win32::GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        return None;
    }
    let path = win32::from_wide_slice(&file);
    if path.is_empty() {
        None
    } else {
        Some((path, ofn.nFilterIndex))
    }
}

fn read_import(reader: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_IMPORT_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[test]
fn import_reads_at_most_one_byte_beyond_the_limit() {
    let bytes = read_import(std::io::repeat(0).take((MAX_IMPORT_BYTES * 2) as u64)).unwrap();
    assert_eq!(bytes.len(), MAX_IMPORT_BYTES + 1);
    assert_eq!(read_import(&b"ko=khong"[..]).unwrap(), b"ko=khong");
}

fn on_import(st: &mut DialogState) {
    let filter = "File gõ tắt (*.txt; *.reg)\0*.txt;*.reg\0Mọi file (*.*)\0*.*\0";
    let Some((path, _)) = pick_file(st.hwnd, false, filter, "Nhập gõ tắt từ file", "") else {
        return;
    };
    // The only file this dialog reads: the one just picked in the open box.
    let bytes = match std::fs::File::open(&path).and_then(read_import) {
        Ok(b) => b,
        Err(e) => {
            show_warning(st.hwnd, &format!("Không đọc được file này: lỗi {}.", e.raw_os_error().unwrap_or(0)));
            return;
        }
    };
    if bytes.len() > MAX_IMPORT_BYTES {
        show_warning(st.hwnd, "File này lớn quá 4 MB, không phải file gõ tắt.");
        return;
    }
    let im = shortcut_text::import(&bytes);
    if im.pairs.is_empty() {
        show_warning(
            st.hwnd,
            if im.from_windows {
                "File .reg này không có gõ tắt nào của vietype (mục HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts)."
            } else {
                "File này không có dòng gõ tắt nào đọc được. Mỗi dòng cần có dạng: vn = Việt Nam"
            },
        );
        return;
    }
    if !apply_pending(st) {
        return;
    }
    let m = shortcut_text::merge_rows(&mut st.rows, &im.pairs);
    reload_list(st);
    let mut msg = format!(
        "Đã nhập {} gõ tắt: {} mới, {} cập nhật, {} không đổi.",
        m.added + m.updated + m.same,
        m.added,
        m.updated,
        m.same
    );
    if im.skipped > 0 {
        msg.push_str(&format!(" Bỏ qua {} dòng không đọc được.", im.skipped));
    }
    if m.over_limit > 0 {
        msg.push_str(&format!(
            " {} gõ tắt không thêm được vì danh sách đã có {} dòng.",
            m.over_limit,
            features::MAX_SHORTCUTS
        ));
    }
    msg.push_str("\n\nDanh sách chỉ đổi hẳn khi bạn bấm Lưu.");
    show_info(st.hwnd, &msg);
}

fn on_export(st: &mut DialogState) {
    if !apply_pending(st) {
        return;
    }
    let map = shortcut_text::rows_to_map(&st.rows);
    if map.is_empty() {
        show_warning(st.hwnd, "Danh sách gõ tắt đang trống, không có gì để xuất.");
        return;
    }
    let filter = "File chữ, cho vietype trên Windows và Mac (*.txt)\0*.txt\0\
        File registry của Windows (*.reg)\0*.reg\0";
    let Some((path, index)) = pick_file(st.hwnd, true, filter, "Xuất gõ tắt ra file", "go-tat") else {
        return;
    };
    let lower = path.to_lowercase();
    // Only this exact path went through the save dialog's overwrite prompt.
    let reg = lower.ends_with(".reg") || (index == 2 && !lower.ends_with(".txt"));
    let bytes = if reg {
        shortcut_text::export_reg(&map)
    } else {
        shortcut_text::export_text(&map)
    };
    // The only file this dialog writes: the one just picked in the save box.
    match std::fs::write(&path, &bytes) {
        Ok(()) => show_info(st.hwnd, &format!("Đã xuất {} gõ tắt ra file:\n{}", map.len(), path)),
        Err(e) => show_warning(st.hwnd, &format!("Không ghi được file này: lỗi {}.", e.raw_os_error().unwrap_or(0))),
    }
}

fn validate_pair(owner: HWND, k: &str, v: &str) -> bool {
    if k.is_empty() || v.is_empty() {
        show_warning(owner, "Mỗi dòng cần có cả cột Gõ và cột Thành.");
        return false;
    }
    if k.contains('=') {
        show_warning(owner, "Hãy bỏ dấu = trong cột Gõ. vietype dùng dấu này để ngăn cách hai cột.");
        return false;
    }
    for c in k.chars() {
        if c.is_whitespace() || c.is_control() {
            show_warning(owner, &format!("Từ viết tắt ở cột Gõ không được chứa dấu cách: {}", k));
            return false;
        }
    }
    if k.encode_utf16().count() > features::MAX_SHORTCUT_KEY {
        show_warning(
            owner,
            &format!(
                "Từ viết tắt ở cột Gõ dài quá {} ký tự: {}",
                features::MAX_SHORTCUT_KEY, k
            ),
        );
        return false;
    }
    true
}

fn on_apply(st: &mut DialogState) {
    apply_pending(st);
}

fn apply_pending(st: &mut DialogState) -> bool {
    let k = get_edit_text(st.key_edit).trim().to_string();
    let v = features::clean_expansion(&get_edit_text(st.val_edit));
    if k.is_empty() && v.is_empty() {
        return true;
    }
    if !validate_pair(st.hwnd, &k, &v) {
        return false;
    }
    // Update existing row if key matches (case-insensitive) or update selected row if key unchanged.
    let folded: Vec<_> = k.chars().map(crate::engine::to_lower_invariant).collect();
    if let Some(existing) = st.rows.iter().position(|(rk, _)| {
        rk.chars().map(crate::engine::to_lower_invariant).eq(folded.iter().copied())
    }) {
        st.rows[existing] = (k.clone(), v.clone());
        update_lv_row(st.list, existing, &k, &v);
    } else {
        if st.rows.len() >= features::MAX_SHORTCUTS {
            show_warning(
                st.hwnd,
                &format!(
                    "Danh sách có {} dòng. Gõ tắt lưu được nhiều nhất {} dòng.",
                    st.rows.len() + 1,
                    features::MAX_SHORTCUTS
                ),
            );
            return false;
        }
        let idx = st.rows.len();
        st.rows.push((k.clone(), v.clone()));
        insert_lv_row(st.list, idx, &k, &v);
    }
    st.updating_inputs = true;
    set_edit_text(st.key_edit, "");
    set_edit_text(st.val_edit, "");
    st.updating_inputs = false;
    unsafe {
        win32::SetFocus(st.key_edit);
    }
    true
}

fn on_delete(st: &mut DialogState) {
    if let Some(idx) = selected_row(st.list) {
        if idx < st.rows.len() {
            st.rows.remove(idx);
            unsafe {
                win32::SendMessageW(st.list, win32::LVM_DELETEITEM, idx, 0);
            }
            st.updating_inputs = true;
            set_edit_text(st.key_edit, "");
            set_edit_text(st.val_edit, "");
            st.updating_inputs = false;
        }
    }
}

fn on_save(st: &mut DialogState) {
    if !apply_pending(st) {
        return;
    }

    let mut map = ShortcutMap::new();
    for (raw_k, raw_v) in &st.rows {
        let k = raw_k.trim();
        let v = features::clean_expansion(raw_v);
        if k.is_empty() && v.is_empty() {
            continue;
        }
        if !validate_pair(st.hwnd, k, &v) {
            return;
        }
        if map.contains_key(k) {
            show_warning(st.hwnd, &format!("Trùng từ viết tắt: {}", k));
            return;
        }
        map.insert(k.to_string(), v);
    }
    if map.len() > features::MAX_SHORTCUTS {
        show_warning(
            st.hwnd,
            &format!(
                "Danh sách có {} dòng. Gõ tắt lưu được nhiều nhất {} dòng.",
                map.len(),
                features::MAX_SHORTCUTS
            ),
        );
        return;
    }
    st.result = Some(map);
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
            mmi.ptMinTrackSize.x = scale(360, st.dpi);
            mmi.ptMinTrackSize.y = scale(300, st.dpi);
            0
        }
        win32::WM_CTLCOLORSTATIC => unsafe {
            win32::SetBkMode(wparam as win32::HDC, 1); // TRANSPARENT
            win32::GetSysColorBrush(win32::COLOR_BTNFACE) as LRESULT
        },
        win32::WM_ACTIVATE => {
            let active = (wparam & 0xFFFF) != WA_INACTIVE;
            let key_focused = active && unsafe { win32::GetFocus() == st.key_edit };
            (st.pause_typing)(key_focused);
            0
        }
        win32::WM_COMMAND => {
            let id = wparam & 0xFFFF;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if id == IDC_KEY_EDIT {
                if code == win32::EN_SETFOCUS {
                    (st.pause_typing)(true);
                } else if code == win32::EN_KILLFOCUS {
                    (st.pause_typing)(false);
                }
            } else if code == win32::BN_CLICKED {
                match id {
                    IDC_APPLY_BTN => on_apply(st),
                    IDC_DELETE_BTN => on_delete(st),
                    IDC_SAVE_BTN => on_save(st),
                    IDC_RESTORE_BTN => on_restore(st),
                    IDC_IMPORT_BTN => on_import(st),
                    IDC_EXPORT_BTN => on_export(st),
                    IDC_CANCEL_BTN => {
                        st.done = true;
                        unsafe { win32::DestroyWindow(hwnd) };
                    }
                    _ => {}
                }
            }
            0
        }
        win32::WM_NOTIFY => {
            let hdr = unsafe { &*(lparam as *const win32::NMHDR) };
            if hdr.idFrom == IDC_LIST && (hdr.code == win32::LVN_ITEMCHANGED || hdr.code == win32::NM_DBLCLK) {
                if let Some(idx) = selected_row(st.list) {
                    if idx < st.rows.len() {
                        st.updating_inputs = true;
                        let (ref k, ref v) = st.rows[idx];
                        set_edit_text(st.key_edit, k);
                        set_edit_text(st.val_edit, v);
                        st.updating_inputs = false;
                        if hdr.code == win32::NM_DBLCLK {
                            unsafe { win32::SetFocus(st.val_edit) };
                        }
                    }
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

pub fn show(current: &ShortcutMap, pause_typing: &mut dyn FnMut(bool)) -> Option<ShortcutMap> {
    let existing = ACTIVE_DIALOG.load(Ordering::SeqCst);
    if !existing.is_null() && unsafe { win32::IsWindow(existing) != 0 } {
        unsafe { win32::SetForegroundWindow(existing) };
        return None;
    }

    unsafe {
        let icc = win32::INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<win32::INITCOMMONCONTROLSEX>() as u32,
            dwICC: win32::ICC_LISTVIEW_CLASSES,
        };
        win32::InitCommonControlsEx(&icc);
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
        if !dc.is_null() {
            let y = win32::GetDeviceCaps(dc, win32::LOGPIXELSY);
            win32::ReleaseDC(std::ptr::null_mut(), dc);
            if y > 0 { y } else { 96 }
        } else {
            96
        }
    };

    let win_w = scale(460, dpi);
    let win_h = scale(440, dpi);
    let scr_w = unsafe { win32::GetSystemMetrics(win32::SM_CXSCREEN) };
    let scr_h = unsafe { win32::GetSystemMetrics(win32::SM_CYSCREEN) };
    let x = ((scr_w - win_w) / 2).max(0);
    let y = ((scr_h - win_h) / 2).max(0);

    let title_w = win32::to_wide(TITLE);
    let hwnd = unsafe {
        win32::CreateWindowExW(
            win32::WS_EX_DLGMODALFRAME,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            win32::WS_OVERLAPPED | win32::WS_CAPTION | win32::WS_SYSMENU | win32::WS_THICKFRAME,
            x,
            y,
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

    let hint_text = "Nhập chữ viết tắt ở cột Gõ và nội dung thay thế ở cột Thành (không phân biệt hoa thường). \
        Ở cột Gõ, vietype tạm ngừng bỏ dấu để chữ viết tắt giữ đúng phím bạn bấm.";
    let hint = create_child("STATIC", hint_text, 0, win32::SS_LEFT, IDC_HINT);
    let list = create_child(
        "SysListView32",
        "",
        win32::WS_EX_CLIENTEDGE,
        win32::WS_TABSTOP | win32::LVS_REPORT | win32::LVS_SINGLESEL | win32::LVS_SHOWSELALWAYS,
        IDC_LIST,
    );
    unsafe {
        win32::SendMessageW(
            list,
            win32::LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (win32::LVS_EX_FULLROWSELECT | win32::LVS_EX_GRIDLINES) as LPARAM,
        );
        let mut c0_text = win32::to_wide("Gõ");
        let mut c0 = win32::LVCOLUMNW {
            mask: win32::LVCF_TEXT | win32::LVCF_WIDTH,
            cx: scale(140, dpi),
            pszText: c0_text.as_mut_ptr(),
            ..Default::default()
        };
        win32::SendMessageW(list, win32::LVM_INSERTCOLUMNW, 0, (&mut c0 as *mut win32::LVCOLUMNW) as LPARAM);

        let mut c1_text = win32::to_wide("Thành");
        let mut c1 = win32::LVCOLUMNW {
            mask: win32::LVCF_TEXT | win32::LVCF_WIDTH,
            cx: scale(260, dpi),
            pszText: c1_text.as_mut_ptr(),
            ..Default::default()
        };
        win32::SendMessageW(list, win32::LVM_INSERTCOLUMNW, 1, (&mut c1 as *mut win32::LVCOLUMNW) as LPARAM);
    }

    let key_lbl = create_child("STATIC", "Gõ:", 0, win32::SS_LEFT, IDC_KEY_LBL);
    let val_lbl = create_child("STATIC", "Thành:", 0, win32::SS_LEFT, IDC_VAL_LBL);
    let key_edit = create_child(
        "EDIT",
        "",
        win32::WS_EX_CLIENTEDGE,
        win32::WS_TABSTOP | win32::ES_AUTOHSCROLL,
        IDC_KEY_EDIT,
    );
    let val_edit = create_child(
        "EDIT",
        "",
        win32::WS_EX_CLIENTEDGE,
        win32::WS_TABSTOP | win32::ES_AUTOHSCROLL,
        IDC_VAL_EDIT,
    );
    unsafe {
        win32::SendMessageW(key_edit, EM_SETLIMITTEXT, features::MAX_SHORTCUT_KEY, 0);
        win32::SendMessageW(val_edit, EM_SETLIMITTEXT, features::MAX_EXPANSION, 0);
    }

    let apply_btn = create_child("BUTTON", "Thêm / Sửa", 0, win32::WS_TABSTOP | win32::BS_DEFPUSHBUTTON, IDC_APPLY_BTN);
    let delete_btn = create_child("BUTTON", "Xóa dòng", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_DELETE_BTN);
    let save_btn = create_child("BUTTON", "Lưu", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_SAVE_BTN);
    let cancel_btn = create_child("BUTTON", "Hủy", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_CANCEL_BTN);
    let restore_btn = create_child(
        "BUTTON",
        "Khôi phục mặc định",
        0,
        win32::WS_TABSTOP | win32::BS_PUSHBUTTON,
        IDC_RESTORE_BTN,
    );
    let import_btn = create_child("BUTTON", "Nhập từ file...", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_IMPORT_BTN);
    let export_btn = create_child("BUTTON", "Xuất ra file...", 0, win32::WS_TABSTOP | win32::BS_PUSHBUTTON, IDC_EXPORT_BTN);

    let rows = current.sorted_entries();
    for (idx, (k, v)) in rows.iter().enumerate() {
        insert_lv_row(list, idx, k, v);
    }

    let mut state = DialogState {
        hwnd,
        dpi,
        hint,
        list,
        key_lbl,
        key_edit,
        val_lbl,
        val_edit,
        apply_btn,
        delete_btn,
        save_btn,
        cancel_btn,
        restore_btn,
        import_btn,
        export_btn,
        rows,
        pause_typing,
        result: None,
        done: false,
        updating_inputs: false,
    };

    unsafe {
        win32::SetWindowLongPtrW(hwnd, win32::GWLP_USERDATA, (&mut state as *mut DialogState) as isize);
    }
    layout_controls(&state);
    unsafe {
        win32::ShowWindow(hwnd, win32::SW_SHOW);
        win32::UpdateWindow(hwnd);
        win32::SetForegroundWindow(hwnd);
    }

    let mut msg = win32::MSG::default();
    while !state.done {
        let ret = unsafe { win32::GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            if ret == 0 {
                // Repost WM_QUIT so the main TrayApp loop receives it cleanly.
                unsafe { win32::PostQuitMessage(msg.wParam as i32) };
            }
            break;
        }
        // Escape closes the dialog (CancelButton equivalent).
        if msg.message == win32::WM_KEYDOWN && msg.wParam == 0x1B {
            state.done = true;
            unsafe { win32::DestroyWindow(hwnd) };
            break;
        }
        // Enter inside Gõ/Thành edits commits the row.
        if msg.message == win32::WM_KEYDOWN && msg.wParam == 0x0D {
            let focus = unsafe { win32::GetFocus() };
            if focus == state.key_edit || focus == state.val_edit {
                on_apply(&mut state);
                continue;
            }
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
