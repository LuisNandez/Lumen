use super::*;
use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS},
};
const FIRST: i32 = 501;
const MAX: usize = 12;
const BACK: i32 = 520;
struct Tile {
    title: String,
    meta: String,
    id: String,
    art: Option<Vec<u8>>,
}
#[derive(Default)]
struct Grid {
    tiles: Vec<Tile>,
    page: usize,
    size: usize,
    total: usize,
    generation: Arc<AtomicU64>,
    rx: Option<mpsc::Receiver<(usize, Vec<u8>)>>,
}
thread_local! {static GRID:RefCell<Grid>=RefCell::new(Grid::default()); static BROWSE:Cell<bool>=const{Cell::new(true)};static ACTIVE:Cell<bool>=const{Cell::new(false)};}
fn visible(w: HWND, id: i32, on: bool) {
    unsafe {
        ShowWindow(GetDlgItem(w, id), if on { SW_SHOW } else { SW_HIDE });
    }
}
pub fn create(w: HWND) {
    for i in 0..MAX {
        control(w, "BUTTON", "", FIRST + i as i32, 0, 0, 1, 1, WS_TABSTOP);
    }
    for (id, label) in [
        (513, "Anterior"),
        (514, "Siguiente"),
        (BACK, "Volver al catálogo"),
    ] {
        control(w, "BUTTON", label, id, 0, 0, 1, 1, WS_TABSTOP);
    }
    control(w, "STATIC", "", 515, 0, 0, 1, 1, 0);
    BROWSE.set(true);
    ACTIVE.set(false);
    GRID.with_borrow_mut(|g| *g = Grid::default());
}
pub fn reset() {
    BROWSE.set(true);
    GRID.with_borrow_mut(|g| g.page = 0);
}
fn rect(w: HWND) -> RECT {
    unsafe {
        let mut r = std::mem::zeroed();
        GetClientRect(w, &mut r);
        r
    }
}
fn geometry(w: HWND) -> (usize, usize, i32, i32) {
    let r = rect(w);
    let cols = ((r.right - 194) / 156).clamp(3, 6);
    let nrows = if r.bottom >= 690 { 2 } else { 1 };
    let width = (r.right - 192 - (cols - 1) * 14) / cols;
    let height = ((r.bottom - 210 - (nrows - 1) * 12) / nrows).min(width * 3 / 2 + 48);
    (cols as usize, nrows as usize, width, height)
}
pub fn sync(w: HWND, d: &Desk) {
    let on = d.page == 0 && BROWSE.get();
    ACTIVE.set(on);
    for id in 513..=515 {
        visible(w, id, on);
    }
    visible(w, BACK, d.page == 0 && !on);
    let r = rect(w);
    place(w, BACK, r.right - 192, 10, 172, 32);
    for id in [LIST, OPS, LABEL, 113] {
        visible(w, id, !on);
    }
    if !on {
        for i in 0..MAX {
            visible(w, FIRST + i as i32, false);
        }
        return;
    }
    for id in [BODY, GO, PICK, 117, 118, STATUS]
        .into_iter()
        .chain(70..75)
        .chain(300..324)
    {
        visible(w, id, false);
    }
    let (cols, nrows, width, height) = geometry(w);
    let size = cols * nrows;
    let items = rows(d);
    let (mut paths, mut visible_count) = (Vec::new(), 0);
    GRID.with_borrow_mut(|g| {
        let ticket = g.generation.fetch_add(1, Ordering::Relaxed) + 1;
        g.total = items.len();
        g.size = size;
        g.page = g.page.min(items.len().saturating_sub(1) / size);
        g.tiles.clear();
        let start = g.page * size;
        for (i, v) in items.iter().skip(start).take(size).enumerate() {
            let title = v["title"].as_str().unwrap_or("").to_owned();
            let id = v["id"].as_str().unwrap_or("").to_owned();
            let mut meta = if v["isShow"] == true {
                "Serie".to_string()
            } else {
                "Película".to_string()
            };
            if let Some(year) = v["year"].as_i64() {
                meta.push_str(&format!("   ·   {year}"));
            }
            if v["hasPoster"] == true && id.bytes().all(|c| c.is_ascii_hexdigit()) {
                paths.push((i, dir().join("art").join(format!("{id}_poster.jpg"))));
            }
            g.tiles.push(Tile {
                title,
                meta,
                id,
                art: None,
            });
        }
        visible_count = g.tiles.len();
        let (tx, rx) = mpsc::channel();
        g.rx = Some(rx);
        let generation = g.generation.clone();
        let jobs = std::mem::take(&mut paths);
        if !jobs.is_empty() {
            thread::spawn(move || {
                for (i, path) in jobs {
                    if generation.load(Ordering::Relaxed) != ticket {
                        break;
                    }
                    if let Ok(img) = image::open(path) {
                        let rgba = img
                            .resize_to_fill(236, 354, image::imageops::FilterType::Triangle)
                            .to_rgba8();
                        let mut bgra = rgba.into_raw();
                        for px in bgra.chunks_exact_mut(4) {
                            px.swap(0, 2);
                        }
                        if tx.send((i, bgra)).is_err() {
                            break;
                        }
                    }
                }
            });
        }
    });
    // Native control visibility can synchronously cause a paint. Update outside the grid borrow.
    for i in 0..MAX {
        let id = FIRST + i as i32;
        visible(w, id, i < visible_count);
        if i < visible_count {
            place(
                w,
                id,
                174 + (i % cols) as i32 * (width + 14),
                123 + (i / cols) as i32 * (height + 12),
                width,
                height,
            );
            let title = GRID.with_borrow(|g| g.tiles[i].title.clone());
            set(w, id, &title);
            unsafe {
                InvalidateRect(GetDlgItem(w, id), null(), 0);
            }
        }
    }
    place(w, 60, 174, 59, 90, 23);
    place(w, 61, 264, 54, (r.right - 492).max(180), 30);
    place(w, 62, r.right - 210, 54, 192, 160);
    set(w, 60, "Buscar título");
    place(w, 515, 174, r.bottom - 58, 310, 28);
    place(w, 513, r.right - 245, r.bottom - 66, 103, 32);
    place(w, 514, r.right - 130, r.bottom - 66, 112, 32);
    GRID.with_borrow(|g| {
        let count = g.total;
        set(
            w,
            515,
            &if count == 0 {
                "Sin títulos para este filtro".into()
            } else {
                format!(
                    "{}–{} de {} títulos",
                    g.page * size + 1,
                    g.page * size + visible_count,
                    count
                )
            },
        );
        unsafe {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
            EnableWindow(GetDlgItem(w, 513), (g.page > 0).into());
            EnableWindow(GetDlgItem(w, 514), ((g.page + 1) * size < count).into());
        }
    });
}
pub fn resize(w: HWND) {
    if ACTIVE.get() {
        DESK.with(|c| {
            if let Ok(d) = c.try_borrow()
                && let Some(d) = d.as_ref()
            {
                sync(w, d);
            }
        });
    }
}
pub fn command(w: HWND, id: i32) -> bool {
    if !((FIRST..FIRST + MAX as i32).contains(&id) || matches!(id, 513 | 514 | BACK)) {
        return false;
    }
    DESK.with_borrow_mut(|s| {
        let Some(d) = s else { return };
        if id == BACK {
            BROWSE.set(true);
        } else if id == 513 || id == 514 {
            GRID.with_borrow_mut(|g| {
                if id == 513 {
                    g.page = g.page.saturating_sub(1);
                } else {
                    g.page += 1;
                }
            });
        } else {
            let index = GRID.with_borrow(|g| g.page * g.size + (id - FIRST) as usize);
            msg(w, LIST, LB_SETCURSEL, index, 0);
            BROWSE.set(false);
        }
        layout(w);
        display(w, d);
    });
    true
}
pub fn tick(w: HWND) {
    if !ACTIVE.get() {
        return;
    }
    let updated = GRID.with_borrow_mut(|g| {
        let mut ids = Vec::new();
        if let Some(rx) = &g.rx {
            for (i, pixels) in rx.try_iter() {
                if let Some(t) = g.tiles.get_mut(i) {
                    t.art = Some(pixels);
                    ids.push(i);
                }
            }
        }
        ids
    });
    for i in updated {
        unsafe {
            InvalidateRect(GetDlgItem(w, FIRST + i as i32), null(), 0);
        }
    }
}
pub fn draw(b: isize) -> bool {
    unsafe {
        let item = &*(b as *const DRAWITEMSTRUCT);
        let i = item.CtlID as i32 - FIRST;
        if !(0..MAX as i32).contains(&i) {
            return false;
        }
        GRID.with(|cell| {
            let Ok(g) = cell.try_borrow() else { return };
            let Some(tile) = g.tiles.get(i as usize) else {
                return;
            };
            let dc = item.hDC;
            let r = item.rcItem;
            let bottom = r.bottom - 51;
            let saved = SaveDC(dc);
            let fill = |rc: RECT, c: u32| {
                SetDCBrushColor(dc, c);
                FillRect(dc, &rc, GetStockObject(DC_BRUSH));
            };
            fill(r, 0x211f20);
            if let Some(pixels) = &tile.art {
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = 236;
                info.bmiHeader.biHeight = -354;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                SetStretchBltMode(dc, HALFTONE);
                StretchDIBits(
                    dc,
                    0,
                    0,
                    r.right,
                    bottom,
                    0,
                    0,
                    236,
                    354,
                    pixels.as_ptr().cast(),
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            } else {
                let seed = tile
                    .id
                    .bytes()
                    .fold(0usize, |v, c| v.wrapping_mul(31).wrapping_add(c as usize));
                let colors = [0x342437, 0x363222, 0x222d45, 0x30362a, 0x352a23];
                fill(RECT { bottom, ..r }, colors[seed % colors.len()]);
                let mut area = RECT {
                    left: 12,
                    right: r.right - 12,
                    top: 0,
                    bottom,
                };
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0xf4f1ef);
                SelectObject(dc, visual::typeface(121));
                DrawTextW(
                    dc,
                    wide(&tile.title).as_ptr(),
                    -1,
                    &mut area,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            SetBkMode(dc, TRANSPARENT as i32);
            let mut area = RECT {
                left: 8,
                top: bottom + 4,
                right: r.right - 6,
                bottom: r.bottom - 22,
            };
            SelectObject(dc, visual::typeface(105));
            SetTextColor(dc, 0xf7f5f5);
            DrawTextW(
                dc,
                wide(&tile.title).as_ptr(),
                -1,
                &mut area,
                DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            area.top = r.bottom - 23;
            area.bottom = r.bottom;
            SelectObject(dc, visual::typeface(0));
            SetTextColor(dc, 0xb7b5bd);
            DrawTextW(
                dc,
                wide(&tile.meta).as_ptr(),
                -1,
                &mut area,
                DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            if item.itemState & ODS_FOCUS != 0 {
                DrawFocusRect(dc, &r);
            }
            RestoreDC(dc, saved);
        });
        true
    }
}
