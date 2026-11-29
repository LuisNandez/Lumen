use super::*;
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
};

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
const NAV: u32 = rgb(13, 14, 15);
const PAPER: u32 = rgb(23, 24, 26);
const SURFACE: u32 = rgb(35, 36, 39);
const WHITE: u32 = rgb(244, 244, 241);
const INK: u32 = rgb(234, 234, 231);
const DIM: u32 = rgb(178, 179, 178);

thread_local! {static ORBIT:std::cell::Cell<Option<u8>>=const{std::cell::Cell::new(None)};}
#[allow(dead_code)] // Used by the retired native administration.
pub fn activity(w: HWND, pending: bool) {
    if !pending && ORBIT.get().is_none() {
        return;
    }
    unsafe {
        let mut animate = 0i32;
        let enabled = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animate as *mut i32).cast(),
            0,
        ) != 0
            && animate != 0;
        ORBIT.with(|state| {
            let next = if pending {
                Some(if enabled {
                    (state.get().unwrap_or(5) + 1) % 6
                } else {
                    0
                })
            } else {
                None
            };
            if state.replace(next) != next {
                InvalidateRect(GetDlgItem(w, 43), std::ptr::null(), 0);
            }
        });
    }
}
fn orbit(dc: HDC, x: i32, y: i32, phase: u8) {
    unsafe {
        // Six positions on a circle, with a short grayscale trail.
        for (i, (dx, dy)) in [(0, -7), (6, -4), (6, 4), (0, 7), (-6, 4), (-6, -4)]
            .into_iter()
            .enumerate()
        {
            let age = (6 + phase as usize - i) % 6;
            let shade = [25, 60, 95, 140, 165, 185][age];
            SetDCBrushColor(dc, rgb(shade, shade, shade));
            Ellipse(dc, x + dx - 2, y + dy - 2, x + dx + 3, y + dy + 3);
        }
    }
}
pub fn font(height: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            OUT_DEFAULT_PRECIS as _,
            CLIP_DEFAULT_PRECIS as _,
            CLEARTYPE_QUALITY as _,
            DEFAULT_PITCH as _,
            wide("Segoe UI").as_ptr(),
        )
    }
}
struct Fonts(HFONT, HFONT, HFONT);
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for f in [self.0, self.1, self.2] {
                DeleteObject(f);
            }
        }
    }
}
thread_local! {static FONTS:Fonts=Fonts(font(15,400),font(15,600),font(23,650));}
pub fn typeface(id: i32) -> HFONT {
    FONTS.with(|f| match id {
        120 | 121 => f.2,
        43 | 103 | 105 | 1101 => f.1,
        _ => f.0,
    })
}
fn fill(dc: HDC, r: &RECT, color: u32) {
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, r, GetStockObject(DC_BRUSH));
    }
}
pub fn message(w: HWND, m: u32, a: usize, b: isize, desk: bool) -> Option<isize> {
    unsafe {
        match m {
            WM_ERASEBKGND => {
                let mut r = std::mem::zeroed();
                GetClientRect(w, &mut r);
                fill(a as _, &r, PAPER);
                if desk {
                    r.right = 162;
                    fill(a as _, &r, NAV);
                }
                Some(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let dc = a as HDC;
                let id = GetDlgCtrlID(b as HWND);
                let bg = if desk && id == 120 {
                    NAV
                } else if m == WM_CTLCOLORSTATIC {
                    PAPER
                } else {
                    SURFACE
                };
                SetTextColor(
                    dc,
                    if bg == NAV {
                        WHITE
                    } else if m == WM_CTLCOLORSTATIC && id != 121 {
                        DIM
                    } else {
                        INK
                    },
                );
                SetBkColor(dc, bg);
                SetDCBrushColor(dc, bg);
                Some(GetStockObject(DC_BRUSH) as isize)
            }
            WM_MEASUREITEM if desk && a == 41 => {
                let item = &mut *(b as *mut windows_sys::Win32::UI::Controls::MEASUREITEMSTRUCT);
                item.itemHeight = 36;
                Some(1)
            }
            WM_DRAWITEM => {
                let draw = &*(b as *const DRAWITEMSTRUCT);
                if desk
                    && draw.CtlID == 41
                    && draw.CtlType == windows_sys::Win32::UI::Controls::ODT_LISTBOX
                {
                    let selected = draw.itemState & ODS_SELECTED != 0;
                    let dc = draw.hDC;
                    let saved = SaveDC(dc);
                    fill(
                        dc,
                        &draw.rcItem,
                        if selected { rgb(59, 60, 62) } else { SURFACE },
                    );
                    if draw.itemID != u32::MAX {
                        let index = draw.itemID as usize;
                        let len = SendMessageW(draw.hwndItem, LB_GETTEXTLEN, index, 0);
                        if len >= 0 {
                            let mut title = vec![0u16; len as usize + 1];
                            SendMessageW(
                                draw.hwndItem,
                                LB_GETTEXT,
                                index,
                                title.as_mut_ptr() as isize,
                            );
                            let mut r = draw.rcItem;
                            r.left += 12;
                            r.right -= 8;
                            SelectObject(dc, typeface(if selected { 105 } else { 0 }));
                            SetTextColor(dc, if selected { WHITE } else { INK });
                            SetBkMode(dc, TRANSPARENT as i32);
                            DrawTextW(
                                dc,
                                title.as_ptr(),
                                -1,
                                &mut r,
                                DT_LEFT
                                    | DT_SINGLELINE
                                    | DT_VCENTER
                                    | DT_END_ELLIPSIS
                                    | DT_NOPREFIX,
                            );
                        }
                    }
                    if draw.itemState & ODS_FOCUS != 0 {
                        let mut r = draw.rcItem;
                        InflateRect(&mut r, -2, -2);
                        DrawFocusRect(dc, &r);
                    }
                    RestoreDC(dc, saved);
                    return Some(1);
                }
                if draw.CtlType != windows_sys::Win32::UI::Controls::ODT_BUTTON {
                    return None;
                }
                let id = draw.CtlID as i32;
                let nav = desk && ((100..107).contains(&id) || matches!(id, 111 | 112 | 114 | 115));
                let active = nav && (100..107).contains(&id) && draw.itemState & ODS_DISABLED != 0;
                let pressed = draw.itemState & ODS_SELECTED != 0;
                let main = matches!(id, 43 | 103 | 1101);
                let copy = desk && matches!(id, 114 | 115);
                let confirmed = copy && get(w, id) == "Copiado";
                let disabled = draw.itemState & ODS_DISABLED != 0 && !active;
                let bright = (main && !disabled) || confirmed;
                let bg = if bright && pressed {
                    rgb(208, 209, 205)
                } else if bright {
                    WHITE
                } else if active || pressed {
                    rgb(58, 59, 62)
                } else if nav && !copy {
                    NAV
                } else {
                    SURFACE
                };
                let fg = if bright {
                    NAV
                } else if disabled {
                    DIM
                } else {
                    INK
                };
                let dc = draw.hDC;
                let r = draw.rcItem;
                fill(dc, &r, if nav { NAV } else { PAPER });
                let saved = SaveDC(dc);
                SelectObject(dc, GetStockObject(DC_BRUSH));
                SetDCBrushColor(dc, bg);
                SelectObject(dc, GetStockObject(NULL_PEN));
                let radius = if copy || main { r.bottom - r.top } else { 10 };
                RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
                if active {
                    fill(
                        dc,
                        &RECT {
                            left: r.left + 1,
                            top: r.top + 8,
                            right: r.left + 4,
                            bottom: r.bottom - 8,
                        },
                        WHITE,
                    );
                }
                let mut text = vec![0u16; GetWindowTextLengthW(draw.hwndItem) as usize + 1];
                GetWindowTextW(draw.hwndItem, text.as_mut_ptr(), text.len() as i32);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, fg);
                SelectObject(dc, typeface(id));
                let mut tr = r;
                if desk
                    && id == 43
                    && let Some(phase) = ORBIT.get()
                {
                    orbit(dc, r.left + 18, (r.top + r.bottom) / 2, phase);
                    tr.left += 30;
                }
                if confirmed {
                    let mut tick = r;
                    tick.left += 10;
                    DrawTextW(
                        dc,
                        wide("✓").as_ptr(),
                        -1,
                        &mut tick,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                    tr.left += 18;
                }
                if nav {
                    tr.left += 13;
                    tr.right -= 4;
                }
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    -1,
                    &mut tr,
                    DT_SINGLELINE
                        | DT_VCENTER
                        | DT_NOPREFIX
                        | DT_END_ELLIPSIS
                        | if nav { DT_LEFT } else { DT_CENTER },
                );
                if draw.itemState & ODS_FOCUS != 0 {
                    let mut focus = r;
                    InflateRect(&mut focus, -3, -3);
                    DrawFocusRect(dc, &focus);
                }
                RestoreDC(dc, saved);
                Some(1)
            }
            _ => None,
        }
    }
}
