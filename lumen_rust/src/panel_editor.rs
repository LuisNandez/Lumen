use super::*;
use windows_sys::Win32::UI::Controls::Dialogs::*;
pub(super) fn file_dialog(w: HWND, filter: &str) -> Option<String> {
    file_dialog_many(w, filter, false).into_iter().next()
}
pub(super) fn file_dialog_many(w: HWND, filter: &str, multiple: bool) -> Vec<String> {
    // The administration page lives in another process; owning the dialog by
    // the foreground window keeps it in front of that page instead of behind.
    let w = if w.is_null() {
        unsafe { GetForegroundWindow() }
    } else {
        w
    };
    let filter = wide(filter);
    let mut path = vec![0u16; 65535];
    let mut dlg = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: w,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | if multiple { OFN_ALLOWMULTISELECT } else { 0 },
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { GetOpenFileNameW(&mut dlg) } == 0 {
        return Vec::new();
    }
    let parts: Vec<_> = path
        .split(|c| *c == 0)
        .take_while(|p| !p.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    if parts.len() < 2 {
        return parts;
    }
    let root = PathBuf::from(&parts[0]);
    parts[1..]
        .iter()
        .map(|name| root.join(name).to_string_lossy().into_owned())
        .collect()
}
