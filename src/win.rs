//! Windows 전용 기능: 실제 파일 아이콘, 드라이브 이름
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{
    BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, GetLogicalDrives};
use windows_sys::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_DISPLAYNAME, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

/// 탐색기의 "유형"에 나오는 이름 (docx → "Microsoft Word 문서"). 파일을 열어 보지 않고 확장자로만 묻는다
pub fn type_name(ext: &str) -> Option<String> {
    unsafe {
        let mut info: SHFILEINFOW = zeroed();
        let w = wide(std::ffi::OsStr::new(&format!("x.{ext}")));
        let flags = SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES;
        if SHGetFileInfoW(
            w.as_ptr(),
            FILE_ATTRIBUTE_NORMAL,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            flags,
        ) == 0
        {
            return None;
        }
        let n = info.szTypeName.iter().position(|&x| x == 0).unwrap_or(info.szTypeName.len());
        Some(String::from_utf16_lossy(&info.szTypeName[..n])).map(|s| s.replace("Text Document", "텍스트 문서").replace("MP4 Video", "MP4 비디오").replace(" File", " 파일")).filter(|s| !s.trim().is_empty())
    }
}

/// 탐색기가 보여 주는 작은 아이콘을 (가로, 세로, RGBA) 로 돌려줌.
/// by_name 이면 파일을 열어 보지 않고 확장자·종류만으로 정함(빠름, 네트워크 드라이브에서도 안전)
pub fn icon_rgba(target: &Path, by_name: bool, dir: bool, large: bool) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut info: SHFILEINFOW = zeroed();
        let mut flags = if large { SHGFI_ICON } else { SHGFI_ICON | SHGFI_SMALLICON };
        if by_name {
            flags |= SHGFI_USEFILEATTRIBUTES;
        }
        let attr = if dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let w = wide(target.as_os_str());
        if SHGetFileInfoW(w.as_ptr(), attr, &mut info, size_of::<SHFILEINFOW>() as u32, flags) == 0 || info.hIcon.is_null() {
            return None;
        }
        let out = hicon_rgba(info.hIcon);
        DestroyIcon(info.hIcon);
        out
    }
}

/// 파일을 열어 그 파일만의 아이콘을 읽음. 느린 디스크에서 오래 걸릴 수 있으므로 화면 스레드에서 부르지 말 것
pub fn own_icon(p: &Path, large: bool) -> Option<(usize, usize, Vec<u8>)> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    let co = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let out = icon_rgba(p, false, false, large);
    if co.is_ok() {
        unsafe { CoUninitialize() };
    }
    out
}

unsafe fn hicon_rgba(h: HICON) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut ii: ICONINFO = zeroed();
        if GetIconInfo(h, &mut ii) == 0 {
            return None;
        }
        let mut res = None;
        if !ii.hbmColor.is_null() {
            let mut bm: BITMAP = zeroed();
            if GetObjectW(
                ii.hbmColor as _,
                size_of::<BITMAP>() as i32,
                &mut bm as *mut BITMAP as *mut c_void,
            ) != 0
                && bm.bmWidth > 0
                && bm.bmHeight > 0
            {
                let (w, hgt) = (bm.bmWidth, bm.bmHeight);
                let mut bi: BITMAPINFO = zeroed();
                bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                bi.bmiHeader.biWidth = w;
                bi.bmiHeader.biHeight = -hgt; // 위에서 아래로
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                let mut buf = vec![0u8; (w * hgt * 4) as usize];
                let dc = GetDC(null_mut());
                let n = GetDIBits(
                    dc,
                    ii.hbmColor,
                    0,
                    hgt as u32,
                    buf.as_mut_ptr() as *mut c_void,
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(null_mut(), dc);
                if n != 0 {
                    let no_alpha = buf.chunks_exact(4).all(|p| p[3] == 0); // 옛 방식 아이콘은 투명도 정보가 없음
                    for p in buf.chunks_exact_mut(4) {
                        p.swap(0, 2);
                        if no_alpha {
                            p[3] = 255;
                        }
                    } // BGRA → RGBA
                    res = Some((w as usize, hgt as usize, buf));
                }
            }
        }
        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor as _);
        }
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask as _);
        }
        res
    }
}

/// 드라이브 목록: (탐색기에 보이는 이름, 경로). 예: ("Google Drive (G:)", "G:\")
pub fn drives() -> Vec<(String, PathBuf)> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u32)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| {
            let c = (b'A' + i as u8) as char;
            let root = format!("{c}:\\");
            let name = unsafe {
                let mut info: SHFILEINFOW = zeroed();
                let w = wide(std::ffi::OsStr::new(&root));
                if SHGetFileInfoW(w.as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME) != 0 {
                    let n = info.szDisplayName.iter().position(|&x| x == 0).unwrap_or(0);
                    String::from_utf16_lossy(&info.szDisplayName[..n])
                } else {
                    String::new()
                }
            };
            (
                if name.is_empty() {
                    format!("로컬 디스크 ({c}:)")
                } else {
                    name
                },
                PathBuf::from(root),
            )
        })
        .collect()
}

/// 드라이브마다 안에 든 디스크를 가리는 번호. 뺐다 꽂을 수 있는 드라이브만 디스크에 물어보고(빈 카드 슬롯이면 0), 나머지는 1.
/// 이름을 묻지 않으므로 잠든 디스크나 끊긴 네트워크 드라이브를 깨우지 않는다
/// known 이 번호를 알려 주면 디스크에 묻지 않고 그것을 쓴다
pub fn drive_marks(known: impl Fn(&Path) -> Option<u32>) -> Vec<(PathBuf, u32)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
    let mask = unsafe { GetLogicalDrives() };
    for i in (0..26).filter(|i| mask & (1 << i) == 0) {
        USB[i].store(0, Relaxed); // 다음에 다른 드라이브가 이 글자를 쓸 수 있다
    }
    (0..26u32)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| {
            let root = format!("{}:\\", (b'A' + i as u8) as char);
            if let Some(n) = known(Path::new(&root)) {
                return (PathBuf::from(root), n);
            }
            let w = wide(std::ffi::OsStr::new(&root));
            let mut serial = 1u32;
            // 2 = 뺐다 꽂을 수 있는 드라이브
            let usb = unsafe { GetDriveTypeW(w.as_ptr()) } == 2;
            USB[i as usize].store(1 + u8::from(usb), Relaxed);
            if usb {
                let ok = unsafe {
                    GetVolumeInformationW(w.as_ptr(), null_mut(), 0, &mut serial, null_mut(), null_mut(), null_mut(), 0)
                };
                serial = if ok == 0 { 0 } else { serial.max(1) };
            }
            (PathBuf::from(root), serial)
        })
        .collect()
}

// ---------------------------------------------------------------- 클립보드 (탐색기와 파일 복사·붙여넣기 주고받기)
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::Shell::{DragQueryFileW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, ShellExecuteExW};

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

unsafe fn put(format: u32, bytes: &[u8]) {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if h.is_null() {
            return;
        }
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(h);
        SetClipboardData(format, h as _);
    }
}
fn drop_effect() -> u32 {
    let w = wide(std::ffi::OsStr::new("Preferred DropEffect"));
    unsafe { RegisterClipboardFormatW(w.as_ptr()) }
}

/// 파일 목록을 클립보드에 올림 (탐색기에서 붙여 넣을 수 있음). cut 이면 "이동"으로 표시
pub fn clip_set(paths: &[PathBuf], cut: bool) {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return;
        }
        EmptyClipboard();
        // DROPFILES 머리(20바이트: 목록 시작 위치 20, 좌표 0, 0, 유니코드 1) + 경로들(각각 0 으로 끝, 마지막에 0 하나 더)
        let mut names: Vec<u16> = vec![];
        for p in paths {
            names.extend(p.as_os_str().encode_wide());
            names.push(0);
        }
        names.push(0);
        let mut b: Vec<u8> = vec![];
        for v in [20u32, 0, 0, 0, 1] {
            b.extend(v.to_le_bytes());
        }
        for u in &names {
            b.extend(u.to_le_bytes());
        }
        put(CF_HDROP, &b);
        put(drop_effect(), &(if cut { 2u32 } else { 5u32 }).to_le_bytes());
        let text: Vec<u16> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\r\n")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let tb: Vec<u8> = text.iter().flat_map(|u| u.to_le_bytes()).collect();
        put(CF_UNICODETEXT, &tb);
        CloseClipboard();
    }
}

/// 클립보드에 있는 파일 목록과 "잘라내기인지"
pub fn clip_get() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_HDROP);
        let mut out = vec![];
        if !h.is_null() {
            let n = DragQueryFileW(h as _, u32::MAX, null_mut(), 0);
            for i in 0..n {
                let len = DragQueryFileW(h as _, i, null_mut(), 0) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(h as _, i, buf.as_mut_ptr(), buf.len() as u32);
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
        }
        let mut cut = false;
        let e = GetClipboardData(drop_effect());
        if !e.is_null() {
            let p = GlobalLock(e as _) as *const u32;
            if !p.is_null() {
                cut = (*p & 2) != 0;
                GlobalUnlock(e as _);
            }
        }
        CloseClipboard();
        if out.is_empty() { None } else { Some((out, cut)) }
    }
}
pub fn clip_clear() {
    unsafe {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}

/// Ctrl+V 가 지금 눌려 있는지 (화면 도구는 클립보드에 글자가 없으면 붙여넣기 키를 알려 주지 않아서 직접 확인)
pub fn ctrl_v_down() -> bool {
    unsafe {
        (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0
            && (GetAsyncKeyState(0x56) as u16 & 0x8000) != 0
            && (GetAsyncKeyState(0x10) as u16 & 0x8000) == 0
            && (GetAsyncKeyState(0x12) as u16 & 0x8000) == 0
    }
}

/// 탐색기의 "속성" 창 열기
pub fn properties(path: &Path) {
    unsafe {
        let (verb, file) = (wide(std::ffi::OsStr::new("properties")), wide(path.as_os_str()));
        let mut info: SHELLEXECUTEINFOW = zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_INVOKEIDLIST;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.nShow = 5;
        ShellExecuteExW(&mut info);
    }
}

// ---------------------------------------------------------------- 파일을 탐색기 등 다른 프로그램으로 끌어 내보내기
/// 고른 파일들을 Windows 의 끌어다 놓기로 넘김. 놓을 때까지 기다렸다가 결과를 돌려줌: Ok(0 = 놓지 않음, 1 = 복사, 2 = 이동, 4 = 바로가기), Err(오류 번호)
pub fn drag_out(paths: &[PathBuf]) -> Result<u32, i32> {
    use std::sync::atomic::Ordering;
    // 우리가 내보낸 끌기가 우리 창으로 돌아와 놓이면, 받는 쪽(droptarget)이 '내 것'임을 알고 놓은 자리만 적어 둔다 → 호출한 쪽이 한 군데에서만 처리
    if let Ok(mut d) = OWN_DROP.lock() {
        *d = None;
    }
    OWN_DRAG.store(true, Ordering::Relaxed);
    let r = drag_out_now(paths);
    OWN_DRAG.store(false, Ordering::Relaxed);
    r
}
/// 우리가 내보낸 끌기가 우리 창에 놓였으면 그 자리(창 안 화소 좌표. 자리를 알아내지 못했으면 None)와 놓는 순간의 (Ctrl, Shift). 한 번 가져가면 비워짐
pub fn take_own_drop() -> Option<(Option<(f32, f32)>, bool, bool)> {
    OWN_DROP.lock().ok().and_then(|mut d| d.take())
}
static OWN_DRAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static OWN_DROP: std::sync::Mutex<Option<(Option<(f32, f32)>, bool, bool)>> = std::sync::Mutex::new(None);
fn drag_out_now(paths: &[PathBuf]) -> Result<u32, i32> {
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_DataObject, ILCreateFromPathW, ILFree, IShellItemArray, SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
    };
    use windows::core::HSTRING;
    unsafe {
        let pidls: Vec<*mut ITEMIDLIST> = paths
            .iter()
            .map(|p| ILCreateFromPathW(&HSTRING::from(p.as_os_str())))
            .filter(|p| !p.is_null())
            .collect();
        if pidls.is_empty() {
            return Err(-1);
        }
        let consts: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const ITEMIDLIST).collect();
        let res = (|| -> windows::core::Result<u32> {
            let arr: IShellItemArray = SHCreateShellItemArrayFromIDLists(&consts)?;
            let data: IDataObject = arr.BindToHandler(None, &BHID_DataObject)?;
            // 커서에 붙는 그림을 작은 아이콘으로 정해 준다. 정해 주지 않으면 Windows 가 큰 미리보기 크기의 그림을 만들어 붙인다.
            // 실패해도 끌기는 그대로 진행(그때는 Windows 기본 그림)
            set_drag_image(&data, &paths[0]);
            let wait = crate::lag::Dropped::new();
            let eff = SHDoDragDrop(
                Some(GetActiveWindow()),
                &data,
                None,
                DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            );
            let own = OWN_DROP.lock().is_ok_and(|d| d.is_some());
            wait.finish(paths.len(), own, eff.as_ref().map_or(0, |e| e.0));
            Ok(eff?.0)
        })();
        for p in pidls {
            ILFree(Some(p as *const ITEMIDLIST));
        }
        res.map_err(|e| e.code().0)
    }
}

/// 끌어 내보낼 때 커서에 붙는 그림을 첫 파일의 일반 크기 아이콘으로 정한다. 성공하면 true
unsafe fn set_drag_image(data: &windows::Win32::System::Com::IDataObject, first: &Path) -> bool {
    use windows::Win32::Foundation::{COLORREF, POINT, SIZE};
    use windows::Win32::Graphics::Gdi::HBITMAP;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDragSourceHelper, SHDRAGIMAGE};
    use windows_sys::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DeleteObject};
    let Some((iw, ih, rgba)) = icon_rgba(first, false, first.is_dir(), true) else {
        return false;
    };
    if iw == 0 || ih == 0 || rgba.len() < iw * ih * 4 {
        return false;
    }
    unsafe {
        // 위에서 아래로 놓인 32비트 그림. 투명도를 미리 곱한 BGRA 로 채운다
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = iw as i32;
        bi.bmiHeader.biHeight = -(ih as i32);
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut c_void = null_mut();
        let hbmp = CreateDIBSection(null_mut(), &bi, 0, &mut bits, null_mut(), 0);
        if hbmp.is_null() || bits.is_null() {
            return false;
        }
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, iw * ih * 4);
        for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
            let a = s[3] as u32;
            d[0] = (s[2] as u32 * a / 255) as u8;
            d[1] = (s[1] as u32 * a / 255) as u8;
            d[2] = (s[0] as u32 * a / 255) as u8;
            d[3] = s[3];
        }
        let img = SHDRAGIMAGE {
            sizeDragImage: SIZE {
                cx: iw as i32,
                cy: ih as i32,
            },
            ptOffset: POINT {
                x: iw as i32 / 2,
                y: ih as i32 / 2,
            },
            hbmpDragImage: HBITMAP(hbmp as *mut c_void),
            crColorKey: COLORREF(0xFFFF_FFFF), // 색으로 투명을 정하지 않음 (그림 자체의 투명도 사용)
        };
        let ok = (|| -> windows::core::Result<()> {
            let helper: IDragSourceHelper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
            helper.InitializeFromBitmap(&img, data)
        })()
        .is_ok();
        if !ok {
            DeleteObject(hbmp as _); // 성공하면 그림은 받는 쪽 것이 된다. 실패했을 때만 직접 지움
        }
        ok
    }
}

/// 마우스가 지금 우리 창 위에 있으면 창 안에서의 위치(픽셀). 다른 프로그램 창 위에 있으면 None
pub fn cursor_in_window() -> Option<(f32, f32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetCursorPos, WindowFromPoint};
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p).ok()?;
        let under = GetAncestor(WindowFromPoint(p), GA_ROOT);
        let ours = GetActiveWindow();
        if ours.is_invalid() || under != ours {
            return None;
        }
        if !ScreenToClient(ours, &mut p).as_bool() {
            return None;
        }
        Some((p.x as f32, p.y as f32))
    }
}
pub fn ctrl_down() -> bool {
    unsafe { (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0 }
}
pub fn shift_down() -> bool {
    unsafe { (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0 }
}

// ---------------------------------------------------------------- 삭제(Windows 의 확인 창 그대로), 디스크 여유 공간
/// 탐색기와 같은 방식으로 삭제. to_trash 면 휴지통으로, 아니면 완전 삭제. 확인 창과 진행 표시는 Windows 가 띄움.
/// 돌려주는 값: 끝까지 했으면 true (사용자가 "아니요"를 누르거나 실패하면 false)
pub fn shell_delete(paths: &[PathBuf], to_trash: bool) -> bool {
    delete_with(paths, if to_trash { 0x40 } else { 0 }) // FOF_ALLOWUNDO = 휴지통
}
fn delete_with(paths: &[PathBuf], flags: u16) -> bool {
    let _quiet = crate::drives::Quiet::new();
    use windows_sys::Win32::UI::Shell::{SHFILEOPSTRUCTW, SHFileOperationW};
    unsafe {
        let mut from: Vec<u16> = vec![];
        for p in paths {
            from.extend(p.as_os_str().encode_wide());
            from.push(0);
        }
        from.push(0);
        let mut op: SHFILEOPSTRUCTW = zeroed();
        op.hwnd = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        op.wFunc = 3; // FO_DELETE
        op.pFrom = from.as_ptr();
        op.fFlags = flags;
        SHFileOperationW(&mut op) == 0 && op.fAnyOperationsAborted == 0
    }
}

/// 복사·이동을 Windows 에 맡김: 탐색기와 같은 진행 창·이름 충돌 창이 그대로 뜬다. → (전부 끝남, 사용자가 취소하거나 일부를 건너뜀)
/// keep_both = 같은 폴더에 복사할 때 "이름 - 복사본" 으로 만들기
pub fn shell_transfer(srcs: &[PathBuf], dest: &Path, mv: bool, keep_both: bool) -> (bool, bool) {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::UI::Shell::{SHFILEOPSTRUCTW, SHFileOperationW};
    unsafe {
        let co = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // 이 작업 스레드에서 셸을 쓰기 위한 준비. 끝나면 아래에서 짝 맞춰 해제
        let mut from: Vec<u16> = vec![];
        for p in srcs {
            from.extend(p.as_os_str().encode_wide());
            from.push(0);
        }
        from.push(0);
        let mut to: Vec<u16> = dest.as_os_str().encode_wide().collect();
        to.push(0);
        to.push(0);
        let mut op: SHFILEOPSTRUCTW = zeroed();
        op.wFunc = if mv { 1 } else { 2 }; // FO_MOVE / FO_COPY
        op.pFrom = from.as_ptr();
        op.pTo = to.as_ptr();
        op.fFlags = 0x40 | 0x200 | if keep_both { 0x8 } else { 0 }; // 되돌리기 허용 | 폴더 만들기는 묻지 않음 | (같은 폴더면) 이름 바꿔 둘 다 유지
        let rc = SHFileOperationW(&mut op);
        if co.is_ok() {
            CoUninitialize();
        }
        (
            rc == 0 && op.fAnyOperationsAborted == 0,
            op.fAnyOperationsAborted != 0 || rc == 1223,
        )
    }
}

/// Windows 에 직접 물을 때 쓰는 경로 글자열. 드라이브 글자로 시작하는 경로에는 긴 경로용 표기(\\\\?\\)를 붙인다 —
/// 붙이지 않으면 전체 길이가 260자쯤 넘는 경로는 실제로 있어도 "경로 없음"으로 답이 와서, 멀쩡한 폴더를 없는 것으로 오해하게 된다
pub(crate) fn long_wide(p: &Path) -> Vec<u16> {
    let raw: Vec<u16> = p.as_os_str().encode_wide().collect();
    let bs = b'\\' as u16;
    if raw.len() >= 4 && raw[0] == bs && raw[1] == bs && (raw[2] == b'?' as u16 || raw[2] == b'.' as u16) {
        return raw; // 이미 긴 경로·장치 표기
    }
    if raw.len() >= 3 && raw[1] == b':' as u16 && raw[2] == bs {
        // C:\... → \\?\C:\...
        let mut v: Vec<u16> = "\\\\?\\".encode_utf16().collect();
        v.extend(raw);
        return v;
    }
    if raw.len() >= 3 && raw[0] == bs && raw[1] == bs {
        // 네트워크 경로 \\서버\공유\... → \\?\UNC\서버\공유\...
        let mut v: Vec<u16> = "\\\\?\\UNC\\".encode_utf16().collect();
        v.extend_from_slice(&raw[2..]);
        return v;
    }
    raw
}
/// 폴더 안 이름을 두 가지 조회 방식으로 각각 모음 (기본 정보 방식 / 표준 방식). 실패한 쪽은 None.
/// 어떤 프로그램(보안 프로그램의 숨은 폴더 등)은 한쪽 방식에서만 이름이 보이는 항목을 만든다 → 양쪽에 다 있는 것만 진짜로 본다.
pub fn dir_names(
    dir: &Path,
) -> (
    Option<std::collections::HashSet<String>>,
    Option<std::collections::HashSet<String>>,
) {
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileExW, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW};
    let mut pat: Vec<u16> = long_wide(dir);
    if pat.last() != Some(&(b'\\' as u16)) {
        pat.push(b'\\' as u16);
    }
    pat.push(b'*' as u16);
    pat.push(0);
    let collect = |basic: bool| -> Option<std::collections::HashSet<String>> {
        unsafe {
            let mut fd: WIN32_FIND_DATAW = zeroed();
            let h = if basic {
                FindFirstFileExW(pat.as_ptr(), 1, &mut fd as *mut _ as *mut _, 0, null_mut(), 2)
            } else {
                FindFirstFileW(pat.as_ptr(), &mut fd)
            }; // 1 = FindExInfoBasic, 2 = LARGE_FETCH
            if h as isize == -1 || h.is_null() {
                return None;
            }
            let mut out = std::collections::HashSet::new();
            loop {
                let n = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len());
                out.insert(String::from_utf16_lossy(&fd.cFileName[..n]));
                if FindNextFileW(h, &mut fd) == 0 {
                    break;
                }
            }
            FindClose(h);
            Some(out)
        }
    };
    (collect(true), collect(false))
}
/// 폴더 안을 훑으려 하면 "파일을 찾을 수 없습니다"가 나오는가. 진짜 폴더는 비어 있어도 자기 자신을 뜻하는 "." 항목이 꼭 나오므로,
/// 이 오류가 나는 것은 보안 프로그램이 만들어 감춰 둔 미끼 폴더처럼 겉이름만 보이는 것이다 (cmd 의 dir 이 같은 말을 함)
pub fn listing_refused(p: &Path) -> bool {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let mut pat: Vec<u16> = long_wide(p);
    pat.extend("\\*".encode_utf16());
    pat.push(0);
    unsafe {
        let mut fd: WIN32_FIND_DATAW = zeroed();
        let h = FindFirstFileW(pat.as_ptr(), &mut fd);
        if h as isize == -1 || h.is_null() {
            return matches!(GetLastError(), 2 | 3 | 18); // 파일 없음 · 경로 없음 · 더 이상 파일 없음
        }
        FindClose(h);
        false
    }
}
/// 그 경로를 이름으로 직접 물었을 때 "없음"이라고 나오는가 (목록에는 나오는데 실제로는 없는 항목 가려내기)
pub fn missing_by_name(p: &Path) -> bool {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::GetFileAttributesW;
    let mut w = long_wide(p);
    w.push(0);
    unsafe { GetFileAttributesW(w.as_ptr()) == u32::MAX && matches!(GetLastError(), 2 | 3 | 123 | 161) } // 파일 없음·경로 없음·이름 잘못됨
}

/// 메뉴가 떠 있는 동안 창으로 오는 메뉴 메시지를 셸에 넘겨 줌: "연결 프로그램"·"보내기" 같은 하위 메뉴와 아이콘은 이 메시지를 받아야 채워짐
unsafe extern "system" fn menu_hook(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
    _id: usize,
    data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::{DefSubclassProc, IContextMenu, IContextMenu2, IContextMenu3};
    use windows::core::Interface;
    // WM_INITMENUPOPUP 0x117, WM_DRAWITEM 0x2B, WM_MEASUREITEM 0x2C, WM_MENUCHAR 0x120
    if matches!(msg, 0x117 | 0x2B | 0x2C | 0x120) && data != 0 {
        let cm = unsafe { &*(data as *const IContextMenu) };
        if let Ok(c3) = cm.cast::<IContextMenu3>() {
            let mut r = windows::Win32::Foundation::LRESULT(0);
            if unsafe { c3.HandleMenuMsg2(msg, wp, lp, Some(&mut r)) }.is_ok() {
                return if msg == 0x120 {
                    r
                } else {
                    windows::Win32::Foundation::LRESULT(if msg == 0x117 { 0 } else { 1 })
                };
            }
        } else if let Ok(c2) = cm.cast::<IContextMenu2>() {
            if unsafe { c2.HandleMenuMsg(msg, wp, lp) }.is_ok() {
                return windows::Win32::Foundation::LRESULT(if msg == 0x117 { 0 } else { 1 });
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}
/// 기본 메뉴에서 고른 결과
pub enum ShellPick {
    /// 메뉴를 띄우지 못함
    Failed,
    /// 아무것도 고르지 않았거나, 고른 명령을 Windows 가 이미 실행함
    Done,
    /// 우리가 끼워 넣은 항목을 고름 (넘겨준 번호)
    Extra(u32),
    /// N-dir 이 직접 처리할 Windows 명령 (rename·delete·cut·copy)
    Verb(String),
}
/// Windows 기본 우클릭 메뉴(다른 프로그램이 추가한 항목 포함)를 마우스 자리에 띄운다. paths 는 같은 폴더 안의 항목들.
/// extra = 메뉴 맨 위에 끼워 넣을 N-dir 항목 (번호, 이름). take = N-dir 이 대신 처리할 명령 이름들(고르면 실행하지 않고 돌려줌)
pub fn shell_menu(paths: &[PathBuf], extra: &[(u32, &str)], take: &[&str]) -> ShellPick {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        CMINVOKECOMMANDINFO, IContextMenu, ILFindLastID, IShellFolder, RemoveWindowSubclass, SHBindToParent, SHParseDisplayName,
        SetWindowSubclass,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetCursorPos, GetForegroundWindow, InsertMenuW, MENU_ITEM_FLAGS, TrackPopupMenuEx,
    };
    use windows::core::{HSTRING, PCSTR, PCWSTR, PSTR};
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut full: Vec<*mut ITEMIDLIST> = vec![];
        for p in paths {
            let mut pidl: *mut ITEMIDLIST = null_mut();
            if SHParseDisplayName(&HSTRING::from(p.as_os_str()), None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
                full.push(pidl);
            }
        }
        if full.is_empty() {
            return ShellPick::Failed;
        }
        let picked = (|| -> windows::core::Result<ShellPick> {
            let folder: IShellFolder = SHBindToParent(full[0], None)?;
            let kids: Vec<*const ITEMIDLIST> = full.iter().map(|p| ILFindLastID(*p) as *const ITEMIDLIST).collect();
            let cm: IContextMenu = folder.GetUIObjectOf(hwnd, &kids, None)?;
            let menu = CreatePopupMenu()?;
            // 0x10 = 이름 바꾸기 항목을 넣어도 된다는 신호(CMF_CANRENAME), 0x100 = Shift 를 누른 채면 확장 항목까지(CMF_EXTENDEDVERBS)
            let shift = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x10) as u16 & 0x8000 != 0;
            cm.QueryContextMenu(menu, 0, 1, 0x7FFF, 0x10 | if shift { 0x100 } else { 0 })
                .ok()?; // Windows 항목은 1 ~ 0x7FFF 번
            // N-dir 항목은 0x8000 번부터, 맨 위에. (0x400 = 자리 번호로 넣기, 0x800 = 구분선)
            if !extra.is_empty() {
                let _ = InsertMenuW(menu, 0, MENU_ITEM_FLAGS(0x400 | 0x800), 0, PCWSTR::null());
                for (id, label) in extra.iter().rev() {
                    let w = HSTRING::from(*label);
                    let _ = InsertMenuW(menu, 0, MENU_ITEM_FLAGS(0x400), 0x8000 + *id as usize, &w);
                }
            }
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetWindowSubclass(hwnd, Some(menu_hook), 0x4E44, &cm as *const IContextMenu as usize);
            let cmd = TrackPopupMenuEx(menu, 0x0100 | 0x0002, pt.x, pt.y, hwnd, None).0 as u32; // 고른 번호를 돌려받음 | 오른쪽 단추로도 고름
            let _ = RemoveWindowSubclass(hwnd, Some(menu_hook), 0x4E44);
            let mut res = ShellPick::Done;
            if cmd >= 0x8000 {
                res = ShellPick::Extra(cmd - 0x8000);
            } else if cmd > 0 {
                let mut buf = [0u16; 128];
                let verb = if cm
                    .GetCommandString((cmd - 1) as usize, 4, None, PSTR(buf.as_mut_ptr() as *mut u8), 128)
                    .is_ok()
                {
                    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
                    String::from_utf16_lossy(&buf[..n]).to_lowercase()
                } else {
                    String::new()
                };
                if take.contains(&verb.as_str()) {
                    res = ShellPick::Verb(verb);
                } else {
                    let ci = CMINVOKECOMMANDINFO {
                        cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                        hwnd,
                        lpVerb: PCSTR((cmd - 1) as usize as *const u8),
                        nShow: 1,
                        ..Default::default()
                    };
                    let _ = cm.InvokeCommand(&ci);
                }
            }
            let _ = DestroyMenu(menu);
            Ok(res)
        })();
        for p in &full {
            CoTaskMemFree(Some(*p as *const _));
        }
        picked.unwrap_or(ShellPick::Failed)
    }
}

/// 창에 끌어다 놓인 것 한 묶음. temp = 메일 첨부처럼 '내용'으로 넘어와 임시 폴더에 받아 쓴 파일(놓은 폴더로 옮기면 됨)
pub struct DropIn {
    pub paths: Vec<PathBuf>,
    pub temp: bool,
    pub note: Option<String>,
    /// 놓은 자리 (우리 창 안의 좌표, 화소). Windows 가 놓는 순간 알려 준 것 — 어느 프로그램이 활성인지와 상관없고, 그 뒤 마우스가 움직여도 변하지 않는다
    pub at: Option<(f32, f32)>,
    /// 놓는 순간 Ctrl·Shift 가 눌려 있었는지 (다른 프로그램에서 끌어올 때는 우리 창이 키 입력을 받지 못하므로 Windows 가 알려 준 값을 쓴다)
    pub ctrl: bool,
    pub shift: bool,
}
/// 끌어 넣기를 받도록 등록한 우리 창
static DROP_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static DROPS: std::sync::Mutex<Vec<DropIn>> = std::sync::Mutex::new(Vec::new());
static DROP_WAKE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();
/// 놓기 영역(우리 창 안의 화소 좌표 [왼쪽, 위, 오른쪽, 아래] 와 그 자리의 폴더). 뒤에 있을수록 구체적(폴더 줄)이라 뒤에서부터 찾는다
static DROP_ZONES: std::sync::Mutex<Vec<([f32; 4], PathBuf)>> = std::sync::Mutex::new(Vec::new());
/// 지금 끌려 들어오는 것: (받을 수 있는 종류인가, 디스크에 있는 파일인가, 그 파일들이 있는 드라이브). 끌기가 끝나면(놓음·나감) 비운다
static DRAG_SRC: std::sync::Mutex<(bool, bool, Option<std::ffi::OsString>)> = std::sync::Mutex::new((false, false, None));
/// 밖에서 끌려 들어온 것이 지금 우리 창 위 어디에 있는지 (창 안 화소 좌표). 놓일 자리를 화면에 표시하는 데 씀. 창을 벗어나거나 놓으면 None
static DRAG_HOVER: std::sync::Mutex<Option<(f32, f32)>> = std::sync::Mutex::new(None);
pub fn drag_hover() -> Option<(f32, f32)> {
    DRAG_HOVER.lock().ok().and_then(|h| *h)
}
/// 끌려 들어온 것의 위치를 적어 두고, 바뀌었으면 화면을 다시 그리게 깨운다
fn set_drag_hover(v: Option<(f32, f32)>) {
    let changed = DRAG_HOVER
        .lock()
        .map(|mut h| {
            let c = *h != v;
            *h = v;
            c
        })
        .unwrap_or(false);
    if changed {
        if let Some(wake) = DROP_WAKE.get() {
            wake();
        }
    }
}
/// 화면을 그릴 때마다 놓기 영역을 알려 둠 (끄는 동안의 커서를 정하는 데 씀)
pub fn set_drop_zones(v: Vec<([f32; 4], PathBuf)>) {
    if let Ok(mut z) = DROP_ZONES.lock() {
        *z = v;
    }
}
fn drive_of(p: &Path) -> Option<std::ffi::OsString> {
    p.components().next().map(|c| c.as_os_str().to_ascii_uppercase())
}
/// 그동안 놓인 것들을 가져감
pub fn take_drops() -> Vec<DropIn> {
    DROPS.lock().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default()
}

mod droptarget {
    //! 끌어 넣기를 직접 받음. 기본 처리(winit)는 탐색기처럼 '디스크에 있는 파일의 경로'(CF_HDROP)만 받는데,
    //! 메일 첨부·웹 브라우저의 파일은 아직 디스크에 없어서 '이름 목록(FileGroupDescriptorW) + 내용(FileContents)'으로 온다.
    use super::{DRAG_SRC, DROP_HWND, DROP_WAKE, DROP_ZONES, DROPS, DropIn, OWN_DRAG, OWN_DROP, drive_of, set_drag_hover};
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use windows::Win32::Foundation::{HWND, POINTL};
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL, TYMED_ISTORAGE, TYMED_ISTREAM};
    use windows::Win32::System::Ole::{
        DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, ReleaseStgMedium,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Shell::{DragQueryFileW, FILEDESCRIPTORW, FILEGROUPDESCRIPTORW, HDROP};
    use windows::core::{Ref, implement, w};

    fn fmt(cf: u16, index: i32, tymed: u32) -> FORMATETC {
        FORMATETC {
            cfFormat: cf,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0 as u32,
            lindex: index,
            tymed,
        }
    }
    fn reg(name: windows::core::PCWSTR) -> u16 {
        unsafe { windows::Win32::System::DataExchange::RegisterClipboardFormatW(name) as u16 }
    }
    /// HGLOBAL 에 든 바이트를 복사해 옴
    /// HGLOBAL 에 든 바이트를 복사해 옴. limit 보다 크면 복사하지 않고 Err(크기), 잠글 수 없으면(받기 실패) Err(0) —
    /// 정말로 내용이 0바이트인 것(Ok(빈 것))과 구분한다
    unsafe fn global_bytes(h: windows::Win32::Foundation::HGLOBAL, limit: u64) -> Result<Vec<u8>, u64> {
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
        let raw = h.0 as *mut core::ffi::c_void;
        if raw.is_null() {
            return Err(0);
        }
        let n = unsafe { GlobalSize(raw) };
        if n as u64 > limit {
            return Err(n as u64); // 메모리로 옮기기 전에 거절
        }
        let p = unsafe { GlobalLock(raw) } as *const u8;
        if p.is_null() {
            return Err(0);
        }
        let v = unsafe { std::slice::from_raw_parts(p, n).to_vec() };
        unsafe { GlobalUnlock(raw) };
        Ok(v)
    }
    /// 저장소(.msg) 안에 든 내용의 전체 크기를 복사하기 전에 미리 셈. 한도(limit)를 넘거나 구조가 비정상적으로 깊고 많으면 None
    unsafe fn storage_size(
        st: &windows::Win32::System::Com::StructuredStorage::IStorage,
        limit: u64,
        depth: u32,
        seen: &mut u32,
    ) -> Option<u64> {
        // 돌려주는 값: Some(크기) = 다 셈 · Some(u64::MAX) = 한도를 넘음 · None = 크기를 알 수 없음(오류·비정상 구조)
        use windows::Win32::System::Com::{CoTaskMemFree, STATSTG, STGM_READ, STGM_READWRITE, STGM_SHARE_EXCLUSIVE};
        if depth > 24 {
            return None;
        }
        let en = unsafe { st.EnumElements(None, None, None) }.ok()?;
        let mut sum = 0u64;
        loop {
            let mut item = [STATSTG::default()];
            let mut got = 0u32;
            // 오류로 끊긴 것과 끝까지 다 본 것을 구분: 오류면 '크기를 알 수 없음'으로 보고 복사하지 않음
            if unsafe { en.Next(&mut item, Some(&mut got)) }.is_err() {
                return None;
            }
            if got == 0 {
                break;
            }
            *seen += 1;
            let it = &item[0];
            let name = it.pwcsName;
            let sub = if it.r#type == 1 {
                // 1 = 안쪽 저장소(첨부 등): 열어서 그 안도 셈
                // 읽기 전용으로 열어 보고, 안 되면 읽기·쓰기로 한 번 더 (보낸 프로그램에 따라 한쪽만 받아 줌)
                let open = |mode| unsafe {
                    st.OpenStorage(
                        windows::core::PCWSTR(name.0),
                        None,
                        mode | STGM_SHARE_EXCLUSIVE,
                        std::ptr::null(),
                        0,
                    )
                };
                let inner = open(STGM_READ).or_else(|_| open(STGM_READWRITE));
                match inner {
                    Ok(s2) => unsafe { storage_size(&s2, limit, depth + 1, seen) },
                    Err(_) => None, // 안을 확인할 수 없으면 크기를 알 수 없는 것 → 복사하지 않음
                }
            } else {
                Some(it.cbSize)
            };
            if !name.0.is_null() {
                unsafe { CoTaskMemFree(Some(name.0 as *const _)) };
            }
            sum = sum.saturating_add(sub?);
            if sum > limit {
                return Some(u64::MAX); // 실제로 한도를 넘음
            }
            if *seen > 200_000 {
                return None;
            }
        }
        Some(sum)
    }
    /// 이름에서 폴더 구분·금지 글자를 걷어 냄 (보낸 쪽이 준 이름을 그대로 경로로 쓰지 않기 위해)
    fn safe_name(s: &str) -> String {
        let base = s.rsplit(['\\', '/']).next().unwrap_or(s);
        let t: String = base
            .chars()
            .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
            .collect();
        let t = t.trim().trim_matches('.').to_string();
        if t.is_empty() { "첨부파일".into() } else { t }
    }

    #[implement(IDropTarget)]
    pub struct Target;

    impl Target_Impl {
        fn accepts(data: Option<&IDataObject>) -> bool {
            let Some(d) = data else { return false };
            unsafe {
                d.QueryGetData(&fmt(15, -1, TYMED_HGLOBAL.0 as u32)).is_ok()
                    || d.QueryGetData(&fmt(reg(w!("FileGroupDescriptorW")), -1, TYMED_HGLOBAL.0 as u32))
                        .is_ok()
            }
        }
        /// 탐색기에서 온 것: 경로 목록
        unsafe fn paths(d: &IDataObject) -> Vec<PathBuf> {
            let mut out = vec![];
            if let Ok(mut m) = unsafe { d.GetData(&fmt(15, -1, TYMED_HGLOBAL.0 as u32)) } {
                let h = HDROP(unsafe { m.u.hGlobal.0 });
                let n = unsafe { DragQueryFileW(h, u32::MAX, None) };
                for i in 0..n {
                    let len = unsafe { DragQueryFileW(h, i, None) } as usize;
                    let mut buf = vec![0u16; len + 1];
                    let got = unsafe { DragQueryFileW(h, i, Some(&mut buf)) } as usize;
                    out.push(PathBuf::from(std::ffi::OsString::from_wide(&buf[..got])));
                }
                unsafe { ReleaseStgMedium(&mut m) };
            }
            out
        }
        /// 메일 첨부 등: 이름 목록을 읽고, 파일마다 내용을 받아 임시 폴더에 씀 → (쓴 파일들, 못 받은 개수)
        /// → (받아 쓴 파일들, 받지 못한 항목과 이유)
        unsafe fn virtual_files(d: &IDataObject) -> (Vec<PathBuf>, Vec<String>) {
            let (mut out, mut bad): (Vec<PathBuf>, Vec<String>) = (vec![], vec![]);
            let Ok(mut m) = (unsafe { d.GetData(&fmt(reg(w!("FileGroupDescriptorW")), -1, TYMED_HGLOBAL.0 as u32)) }) else {
                bad.push("끌어온 항목의 목록을 보낸 프로그램이 주지 않았습니다".into());
                return (out, bad);
            };
            // 이름 목록은 클 이유가 없음(64MB 한도). 받지 못했으면 '아무것도 없었다'로 넘기지 않고 알림
            let got = unsafe { global_bytes(m.u.hGlobal, 64 * 1024 * 1024) };
            unsafe { ReleaseStgMedium(&mut m) };
            let bytes = match got {
                Ok(b) if b.len() >= 4 => b,
                _ => {
                    bad.push("끌어온 항목의 목록을 받지 못했습니다".into());
                    return (out, bad);
                }
            };
            let count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
            let (first, each) = (std::mem::offset_of!(FILEGROUPDESCRIPTORW, fgd), size_of::<FILEDESCRIPTORW>());
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |t| t.as_nanos());
            let dir = std::env::temp_dir()
                .join("N-dir_drop")
                .join(format!("{}-{stamp}", std::process::id()));
            if std::fs::create_dir_all(&dir).is_err() {
                bad.push("임시 폴더를 만들지 못했습니다".into());
                return (out, bad);
            }
            // 한도: 파일 하나 2GB, 한 번에 받는 전체는 8GB 와 '임시 드라이브 여유 − 500MB' 중 작은 쪽. 비정상적으로 큰 내용이 디스크를 다 채우지 못하게
            const ONE: u64 = 2 * 1024 * 1024 * 1024;
            let room = super::disk_free(&dir).map_or(8 * 1024 * 1024 * 1024, |f| {
                f.0.saturating_sub(500 * 1024 * 1024).min(8 * 1024 * 1024 * 1024)
            });
            let mut total: u64 = 0;
            if count > 2000 {
                bad.push(format!(
                    "한 번에 2,000개까지만 받습니다 — 나머지 {}개는 받지 않음",
                    count - 2000
                ));
            }
            let cf = reg(w!("FileContents"));
            for i in 0..count.min(2000) {
                let at = first + i * each;
                if at + each > bytes.len() {
                    // 목록에 적힌 개수보다 실제 자료가 짧음: 여기까지만 받고, 나머지는 받지 못했다고 알림
                    bad.push(format!("목록이 중간에 끊겨 나머지 {}개는 받지 못함", count.min(2000) - i));
                    break;
                }
                let fd: FILEDESCRIPTORW = unsafe { std::ptr::read_unaligned(bytes.as_ptr().add(at) as *const FILEDESCRIPTORW) };
                let name = fd.cFileName;
                let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                let name = safe_name(&String::from_utf16_lossy(&name[..n]));
                if fd.dwFileAttributes & 0x10 != 0 {
                    continue; // 폴더 표시는 건너뜀 (안의 파일은 각자 항목으로 옴)
                }
                // 내용을 받는 형태: 흐름(첨부 파일 대부분) · 메모리 덩어리 · 저장소(Outlook 의 메일 한 통 = .msg).
                // 한꺼번에 물어서 안 주는 프로그램이 있어, 안 되면 하나씩 다시 물어봄
                let kinds = [
                    (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0 | TYMED_ISTORAGE.0) as u32,
                    TYMED_ISTREAM.0 as u32,
                    TYMED_ISTORAGE.0 as u32,
                    TYMED_HGLOBAL.0 as u32,
                ];
                let Some(mut c) = kinds.iter().find_map(|k| unsafe { d.GetData(&fmt(cf, i as i32, *k)) }.ok()) else {
                    bad.push(format!("{name} (보낸 프로그램이 내용을 주지 않음)"));
                    continue;
                };
                let to = crate::ops::free_name(&dir, &name, "");
                let c_was_storage = c.tymed == TYMED_ISTORAGE.0 as u32;
                let too_big = std::cell::Cell::new(0u8);
                let mut why = "내용을 쓰지 못함";
                let before = total;
                let ok = if c.tymed == TYMED_ISTREAM.0 as u32 {
                    // 흐름으로 온 내용: 조금씩 읽어 파일에 씀
                    (|| -> std::io::Result<()> {
                        use std::io::Write;
                        let st = unsafe { (*c.u.pstm).clone() }.ok_or_else(|| std::io::Error::other("내용 없음"))?;
                        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
                        let mut buf = vec![0u8; 256 * 1024];
                        loop {
                            let mut got = 0u32;
                            let hr = unsafe { st.Read(buf.as_mut_ptr() as *mut _, buf.len() as u32, Some(&mut got)) };
                            if got > 0 {
                                total += got as u64;
                                if total - before > ONE || total > room {
                                    return Err(std::io::Error::other("한도 초과"));
                                }
                                f.write_all(&buf[..got as usize])?;
                            }
                            if hr.is_err() || got == 0 {
                                return if hr.is_err() {
                                    Err(std::io::Error::other("읽기 실패"))
                                } else {
                                    Ok(())
                                };
                            }
                        }
                    })()
                    .map_err(|e| {
                        if e.to_string() == "한도 초과" {
                            why = "너무 큼: 파일 하나 2GB, 한 번에 8GB 또는 임시 드라이브 여유 공간까지";
                        }
                    })
                    .is_ok()
                } else if c.tymed == TYMED_ISTORAGE.0 as u32 {
                    // Outlook 에서 메일 한 통을 끌어온 경우: 저장소째 새 복합 파일(.msg)로 복사
                    (|| -> windows::core::Result<()> {
                        use windows::Win32::System::Com::StructuredStorage::StgCreateDocfile;
                        use windows::Win32::System::Com::{STGC_DEFAULT, STGM_CREATE, STGM_READWRITE, STGM_SHARE_EXCLUSIVE};
                        let src = unsafe { (*c.u.pstg).clone() }
                            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
                        // 복사를 시작하기 전에 안에 든 내용의 크기를 미리 세어, 한도를 넘으면 시작하지 않음
                        let mut seen = 0u32;
                        match unsafe { storage_size(&src, ONE.min(room.saturating_sub(total)), 0, &mut seen) } {
                            Some(u64::MAX) => {
                                too_big.set(1); // 실제로 너무 큼
                                return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
                            }
                            None => {
                                too_big.set(2); // 크기를 확인하지 못함 (크다는 뜻이 아님)
                                return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
                            }
                            Some(_) => {}
                        }
                        let dst = unsafe {
                            StgCreateDocfile(
                                &windows::core::HSTRING::from(to.as_os_str()),
                                STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE,
                                None,
                            )?
                        };
                        unsafe {
                            src.CopyTo(None, None, &dst)?;
                            dst.Commit(STGC_DEFAULT.0 as u32)?;
                        }
                        Ok(())
                    })()
                    .is_ok()
                } else if c.tymed == TYMED_HGLOBAL.0 as u32 {
                    // 메모리 덩어리로 온 내용: 크기를 먼저 보고, 한도를 넘으면 메모리로 옮기지도 않음
                    match unsafe { global_bytes(c.u.hGlobal, ONE.min(room.saturating_sub(total))) } {
                        Ok(mut b) => {
                            let size = ((fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64) as usize;
                            if fd.dwFlags & 0x40 != 0 && size <= b.len() {
                                b.truncate(size); // 보낸 쪽이 크기를 알려 줬으면 그만큼만 (메모리 덩어리는 조금 더 크게 잡힐 수 있음)
                            }
                            total += b.len() as u64;
                            std::fs::write(&to, b).is_ok()
                        }
                        Err(0) => {
                            why = "내용을 받지 못함";
                            false
                        }
                        Err(_) => {
                            why = "너무 큼: 파일 하나 2GB, 한 번에 8GB 또는 임시 드라이브 여유 공간까지";
                            false
                        }
                    }
                } else {
                    false
                };
                unsafe { ReleaseStgMedium(&mut c) };
                match too_big.get() {
                    1 => why = "너무 큼: 파일 하나 2GB, 한 번에 8GB 또는 임시 드라이브 여유 공간까지",
                    2 => {
                        why = "이 메일의 크기를 확인하지 못해 받지 않음 (메일을 열어 '다른 이름으로 저장'으로 저장할 수 있습니다)"
                    }
                    _ => {}
                }
                // 메일(.msg)은 미리 센 크기와 실제로 만들어진 파일 크기가 조금 다를 수 있어(파일 구조에 드는 부가 자료), 저장한 뒤 한 번 더 확인
                let made = if ok && c_was_storage {
                    std::fs::metadata(&to).map_or(0, |m| m.len())
                } else {
                    0
                };
                if ok && c_was_storage && (made > ONE || total + made > room) {
                    let _ = std::fs::remove_file(&to);
                    total = before;
                    bad.push(format!(
                        "{name} (너무 큼: 파일 하나 2GB, 한 번에 8GB 또는 임시 드라이브 여유 공간까지)"
                    ));
                } else if ok {
                    total += made;
                    out.push(to);
                } else {
                    let _ = std::fs::remove_file(&to);
                    total = before;
                    bad.push(format!("{name} ({why})"));
                }
                if total > room {
                    bad.push("임시 드라이브 여유 공간이 부족해 나머지는 받지 않음".into());
                    break;
                }
            }
            (out, bad)
        }
    }

    impl Target {
        /// 끄는 동안 보여 줄 표시(복사·이동). 놓았을 때 실제로 하는 일과 같은 규칙:
        /// Ctrl = 복사, Shift = 이동, 아무것도 안 누르면 같은 드라이브는 이동·다른 드라이브는 복사. 메일 첨부처럼 디스크에 없는 것은 늘 복사.
        /// 표시일 뿐이다 — 놓을 때 보낸 쪽에 돌려주는 값은 늘 '복사'라서, 보낸 프로그램이 원본을 스스로 지우는 일은 없다(옮기는 일은 N-dir 이 직접 한다)
        fn cursor_effect(keys: MODIFIERKEYS_FLAGS, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
            let (ok, files, src) = DRAG_SRC.lock().map(|s| s.clone()).unwrap_or((false, false, None));
            // 받을 수 없는 종류면 끄는 내내 '놓을 수 없음' (들어올 때 한 번만 그렇게 답하면, 움직이는 동안 '복사'로 바뀌어 보인다)
            if !ok {
                set_drag_hover(None);
                return DROPEFFECT_NONE;
            }
            let can = |e: DROPEFFECT| allowed.0 & e.0 != 0; // 보낸 쪽이 허용한 것만 답한다
            let (ctrl, shift) = (keys.0 & 0x8 != 0, keys.0 & 0x4 != 0);
            // 놓일 자리의 폴더. 놓기 영역이 아닌 곳(폴더 트리·메뉴 줄·상태 표시줄 등)은 '놓을 수 없음'
            let h = DROP_HWND.load(std::sync::atomic::Ordering::Relaxed);
            let mut p = windows::Win32::Foundation::POINT { x: pt.x, y: pt.y };
            let inside = h != 0
                && unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(HWND(h as *mut core::ffi::c_void), &mut p) }.as_bool();
            let (x, y) = (p.x as f32, p.y as f32);
            // 놓일 자리를 화면에 표시할 수 있게 위치를 알려 둔다 (우리가 내보낸 끌기일 때는 화면이 멈춰 있어 소용없으므로 뺌)
            set_drag_hover((inside && !OWN_DRAG.load(std::sync::atomic::Ordering::Relaxed)).then_some((x, y)));
            let dir = DROP_ZONES.lock().ok().and_then(|z| {
                z.iter()
                    .rev()
                    .find(|(r, _)| x >= r[0] && y >= r[1] && x < r[2] && y < r[3])
                    .map(|z| z.1.clone())
            });
            if inside && dir.as_ref().map_or(true, |d| d.as_os_str().is_empty()) {
                return DROPEFFECT_NONE;
            }
            let mv = if !files || ctrl {
                false
            } else if shift {
                true
            } else {
                match (dir.as_deref().and_then(drive_of), src) {
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                }
            };
            if mv && can(DROPEFFECT_MOVE) {
                DROPEFFECT_MOVE
            } else if can(DROPEFFECT_COPY) {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE // 복사를 허용하지 않는 것은 받지 않는다 ('이동'으로 답하면 보낸 쪽이 원본을 지울 수 있어서)
            }
        }
    }
    impl IDropTarget_Impl for Target_Impl {
        fn DragEnter(
            &self,
            data: Ref<IDataObject>,
            keys: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            let ok = Self::accepts(data.as_ref());
            // 끌려 들어오는 것이 디스크의 파일이면 어느 드라이브 것인지 기억해 둔다 (끄는 동안의 커서를 정하는 데 씀)
            let first = data.as_ref().and_then(|d| unsafe { Self::paths(d) }.into_iter().next());
            if let Ok(mut s) = DRAG_SRC.lock() {
                *s = (ok, first.is_some(), first.as_deref().and_then(drive_of));
            }
            unsafe { *effect = Target::cursor_effect(keys, pt, *effect) };
            Ok(())
        }
        fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
            unsafe { *effect = Target::cursor_effect(keys, pt, *effect) };
            Ok(())
        }
        fn DragLeave(&self) -> windows::core::Result<()> {
            if let Ok(mut s) = DRAG_SRC.lock() {
                *s = (false, false, None);
            }
            set_drag_hover(None);
            Ok(())
        }
        fn Drop(
            &self,
            data: Ref<IDataObject>,
            keys: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            if let Ok(mut s) = DRAG_SRC.lock() {
                *s = (false, false, None);
            }
            set_drag_hover(None);
            // 보낸 쪽에는 늘 '복사'로 답한다(옮기는 일은 N-dir 이 직접 하므로 보낸 쪽이 원본을 지우면 안 된다). 복사를 허용하지 않는 것은 받지 않는다
            if unsafe { (*effect).0 } & DROPEFFECT_COPY.0 == 0 {
                unsafe { *effect = DROPEFFECT_NONE };
                return Ok(());
            }
            unsafe { *effect = DROPEFFECT_COPY };
            let Some(d) = data.as_ref() else { return Ok(()) };
            // 놓은 자리: 화면 좌표로 오므로 우리 창 안의 좌표로 바꿔 둔다
            let at = {
                let h = DROP_HWND.load(std::sync::atomic::Ordering::Relaxed);
                let mut p = windows::Win32::Foundation::POINT { x: pt.x, y: pt.y };
                let ok = h != 0
                    && unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(HWND(h as *mut core::ffi::c_void), &mut p) }
                        .as_bool();
                ok.then_some((p.x as f32, p.y as f32))
            };
            let (ctrl, shift) = (keys.0 & 0x8 != 0, keys.0 & 0x4 != 0); // MK_CONTROL, MK_SHIFT
            // 우리가 내보낸 끌기가 돌아와 놓인 것: 받은 것으로 쌓지 않고 자리만 적어 둔다 (내보낸 쪽이 처리 — 두 군데서 처리되지 않게)
            if OWN_DRAG.load(std::sync::atomic::Ordering::Relaxed) {
                if let Ok(mut o) = OWN_DROP.lock() {
                    *o = Some((at, ctrl, shift));
                }
                return Ok(());
            }
            let paths = unsafe { Self::paths(d) };
            let item = if !paths.is_empty() {
                DropIn {
                    paths,
                    temp: false,
                    note: None,
                    at,
                    ctrl,
                    shift,
                }
            } else {
                let (v, bad) = unsafe { Self::virtual_files(d) };
                // 받지 못한 것은 이름과 이유를 알림 (많으면 앞의 세 개와 나머지 개수)
                let note = (!bad.is_empty()).then(|| {
                    let more = if bad.len() > 3 {
                        format!(" 외 {}건", bad.len() - 3)
                    } else {
                        String::new()
                    };
                    format!(
                        "받지 못한 항목: {}{more}",
                        bad.iter().take(3).cloned().collect::<Vec<_>>().join(" · ")
                    )
                });
                DropIn {
                    paths: v,
                    temp: true,
                    note,
                    at,
                    ctrl,
                    shift,
                }
            };
            if let Ok(mut q) = DROPS.lock() {
                q.push(item);
            }
            if let Some(wake) = DROP_WAKE.get() {
                wake();
            }
            Ok(())
        }
    }

    /// 창의 끌어 넣기 담당을 우리 것으로 바꿈
    pub fn install(hwnd: HWND) -> bool {
        use windows::Win32::System::Ole::{RegisterDragDrop, RevokeDragDrop};
        unsafe {
            let _ = RevokeDragDrop(hwnd);
            let t: IDropTarget = Target.into();
            RegisterDragDrop(hwnd, &t).is_ok()
        }
    }
}
/// 지금 활성 창(프로그램을 막 켰을 때의 본 창)이 끌어 넣기를 직접 받게 한다. wake = 무언가 놓였을 때 화면을 다시 그리게 깨우는 함수.
/// 성공하면 true. 창이 아직 활성 상태가 아니면 false 를 돌려주니 다음 화면에서 다시 부르면 된다
pub fn install_drop_target(wake: impl Fn() + Send + Sync + 'static) -> bool {
    let hwnd = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
    if hwnd.0.is_null() {
        return false;
    }
    let _ = DROP_WAKE.set(Box::new(wake));
    DROP_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(shown_hook), 0x4E45, 0);
    }
    droptarget::install(hwnd)
}
/// 화면 계산이 끝났을 때 본 창에 보내 두는 쪽지. 창은 그린 것을 화면 장치에 다 넘긴 뒤에야 받으므로, 그때까지가 내보내는 데 걸린 시간이다
const SHOWN: u32 = 0x8000 + 0x2E45; // WM_APP + 우리 번호
pub fn post_shown() {
    let h = DROP_HWND.load(Relaxed);
    if h != 0 {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, SHOWN, 0, 0) };
    }
}
unsafe extern "system" fn shown_hook(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    if msg == SHOWN {
        crate::lag::shown();
        return windows::Win32::Foundation::LRESULT(0);
    }
    unsafe { windows::Win32::UI::Shell::DefSubclassProc(hwnd, msg, wp, lp) }
}
/// 마우스 단추를 하나라도 누르고 있는지
pub fn mouse_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    [VK_LBUTTON, VK_RBUTTON]
        .iter()
        .any(|&k| unsafe { GetAsyncKeyState(i32::from(k)) } < 0)
}

/// 파일·폴더를 연결된 프로그램으로 엶 (탐색기에서 더블클릭한 것과 같게).
/// · 작업 폴더는 그 파일이 있는 폴더로 넘김 — 넘기지 않으면 열린 프로그램이 N-dir 설치 폴더를 붙잡아, 새 버전 설치가 막힌다
/// · 인터넷에서 받은 파일에 붙는 "열기 전 경고"는 탐색기와 같은 기준으로: 실행 파일·스크립트처럼 위험한 종류에만 뜨고,
///   그림·문서 같은 종류는 묻지 않고 연다(이 표시를 켜지 않으면 받은 그림을 열 때마다 경고가 뜸)
/// 파일을 연결된 프로그램으로 엶. 돌려주는 값: false = 여기서 열지 않음(호출한 쪽이 예비 방식 = PowerShell 경유로 엶)
///
/// Windows 기본 프로그램(rundll32)에게 열기를 맡긴다. beta.11~16 에서 N-dir 이 직접 ShellExecuteEx 로 여는 방식을 여러 가지로
/// 써 봤지만(표시 조합, 전용 스레드, 위치 정보, 매니페스트), 그렇게 열면 Windows 사진 앱이 같은 폴더의 다른 사진 정보를 받지 못해
/// 방향키로 넘어가지 않았다. 탐색기(explorer.exe)에게 맡겨도 마찬가지였고, rundll32 나 PowerShell 을 거치면 된다(실제 PC 에서 확인).
/// rundll32 는 PowerShell 보다 훨씬 빨리 뜬다.
pub fn shell_open(p: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    if p.is_dir() {
        return false;
    }
    unblock_image(p);
    // Windows 경로에는 따옴표가 들어갈 수 없으므로 감싸기만 하면 됨
    std::process::Command::new("rundll32.exe")
        .raw_arg(format!("shell32.dll,ShellExec_RunDLL \"{}\"", p.display()))
        .creation_flags(0x0800_0000) // 창 없이
        .spawn()
        .is_ok()
}

/// 그림 파일이면 "인터넷에서 받음" 표시(Zone.Identifier)를 지운다 — 받은 그림을 열 때마다 보안 경고가 뜨지 않게 (사용자 결정, 3.0.3).
/// 탐색기 속성 창의 "차단 해제"와 같은 일. 그림 종류에만 적용하고 실행 파일·문서 등은 건드리지 않는다. 표시가 없거나 지우지 못해도 그냥 넘어감
fn unblock_image(p: &Path) {
    const IMAGES: [&str; 10] = ["jpg", "jpeg", "jpe", "png", "gif", "bmp", "webp", "tif", "tiff", "heic"];
    let is_image = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGES.iter().any(|x| e.eq_ignore_ascii_case(x)));
    if !is_image {
        return;
    }
    let mut stream = p.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    let w = wide(&stream);
    unsafe {
        windows_sys::Win32::Storage::FileSystem::DeleteFileW(w.as_ptr());
    }
}

/// 바로가기(.lnk)가 가리키는 곳. 읽지 못하면 None. 대상을 찾아다니지 않고(Resolve 안 함) 적혀 있는 경로만 읽으므로 창이 뜨거나 오래 걸리지 않는다
/// 함께 돌려주는 값: 바로가기 파일 안에 적혀 있는 '대상이 폴더인지' (적혀 있지 않으면 None). 대상에 직접 묻지 않고 알 수 있다
pub fn link_target(p: &Path) -> Option<(PathBuf, Option<bool>)> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, STGM,
    };
    use windows::Win32::UI::Shell::{IShellItem, IShellLinkW, SHCreateItemFromIDList, SIGDN_FILESYSPATH, ShellLink};
    use windows::core::{Interface, PCWSTR};
    let file = wide(p.as_os_str());
    unsafe {
        // 이 스레드에서 셸을 쓰기 위한 준비. 화면 스레드는 이미 준비돼 있지만(끌어다 놓기 때문에) 그것에 기대지 않는다.
        // 이미 다른 방식으로 준비돼 있으면 실패로 돌아오는데, 그때는 그 상태 그대로 쓰면 되고 짝 맞춰 정리하지도 않는다
        let co = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let target = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let pf: IPersistFile = link.cast().ok()?;
            pf.Load(PCWSTR(file.as_ptr()), STGM(0)).ok()?;
            // 바로가기 파일에 적힌 대상의 속성 (경로가 260자를 넘어 GetPath 가 실패해도 여기까지는 채워질 수 있어 따로 먼저 읽는다)
            let mut fd: windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW = zeroed();
            let mut short = [0u16; 300];
            let got = link.GetPath(&mut short, &mut fd, 0).is_ok();
            // 속성이 비어 있으면(0) '폴더 아님'이 아니라 '알 수 없음'
            let stored_dir = if got && fd.dwFileAttributes != 0 {
                Some(fd.dwFileAttributes & 0x10 != 0) // 0x10 = 폴더
            } else {
                None
            };
            // 먼저 위치 정보(IDLIST)로 읽는다 — GetPath 는 260자까지만 돌려주므로 긴 경로의 대상을 놓친다
            if let Ok(pidl) = link.GetIDList() {
                if !pidl.is_null() {
                    let item: windows::core::Result<IShellItem> = SHCreateItemFromIDList(pidl);
                    let name = item.and_then(|it| it.GetDisplayName(SIGDN_FILESYSPATH));
                    CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
                    if let Ok(name) = name {
                        let path = PathBuf::from(std::ffi::OsString::from_wide(name.as_wide()));
                        CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
                        if !path.as_os_str().is_empty() {
                            return Some((path, stored_dir));
                        }
                    }
                }
            }
            // 위치 정보가 없거나 파일 경로가 아닌 바로가기는 적혀 있는 경로로
            let mut buf = vec![0u16; 32768];
            link.GetPath(&mut buf, null_mut(), 0).ok()?;
            let n = buf.iter().position(|&c| c == 0)?; // 끝 표시가 없으면 잘린 것 — 쓰지 않음
            if n == 0 {
                return None;
            }
            Some((PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])), stored_dir))
        })();
        if co.is_ok() {
            CoUninitialize();
        }
        // 상대 경로로 적힌 바로가기는 바로가기 파일이 있는 폴더를 기준으로
        target.map(|(t, d)| {
            (
                if t.is_relative() {
                    p.parent().map_or(t.clone(), |q| q.join(&t))
                } else {
                    t
                },
                d,
            )
        })
    }
}

/// 바탕화면(0)·문서(1)·다운로드(2)의 실제 위치. OneDrive 의 "PC 폴더 백업"으로 옮겨진 경우도 옮겨진 곳을 돌려준다
pub fn known_folder(n: u8) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };
    let id = match n {
        0 => &FOLDERID_Desktop,
        1 => &FOLDERID_Documents,
        _ => &FOLDERID_Downloads,
    };
    unsafe {
        let s = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(s.as_wide()));
        CoTaskMemFree(Some(s.0 as *const core::ffi::c_void));
        Some(path).filter(|p| !p.as_os_str().is_empty())
    }
}

/// 드라이브의 이름(볼륨 레이블). 알 수 없으면 빈 글자
pub fn volume_label(root: &Path) -> String {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
    let w = wide(root.as_os_str());
    let mut name = [0u16; 261];
    unsafe {
        if GetVolumeInformationW(
            w.as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        ) == 0
        {
            return String::new();
        }
    }
    let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..n])
}

/// 네트워크 위치인가: \\서버\공유 꼴이거나, 네트워크 드라이브로 연결된 문자
pub fn is_remote(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    match p.components().next() {
        Some(Component::Prefix(pre)) => match pre.kind() {
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                let root = [d as u16, b':' as u16, b'\\' as u16, 0];
                unsafe { GetDriveTypeW(root.as_ptr()) == 4 } // 4 = 네트워크 드라이브
            }
            _ => false,
        },
        _ => false,
    }
}

fn drive_root(p: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    match p.components().next() {
        Some(Component::Prefix(pre)) => match pre.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(PathBuf::from(format!("{}:\\", d as char))),
            _ => None,
        },
        _ => None,
    }
}
/// USB 메모리·메모리 카드처럼 뺐다 꽂을 수 있는 드라이브 (외장 하드는 고정 디스크로 나오기도 한다)
/// 화면을 그리면서도 부르므로, 한 번 안 것은 디스크에 다시 묻지 않는다: 쓰느라 바쁜 USB 는 이것도 한참 뒤에야 답할 수 있다
pub fn is_removable(p: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(r) = drive_root(p) else { return false };
    let i = (r.as_os_str().as_encoded_bytes()[0].to_ascii_uppercase().wrapping_sub(b'A')) as usize;
    let Some(known) = USB.get(i) else { return false };
    match known.load(Relaxed) {
        0 => {
            let usb = unsafe { GetDriveTypeW(wide(r.as_os_str()).as_ptr()) } == 2;
            known.store(1 + u8::from(usb), Relaxed);
            usb
        }
        n => n == 2,
    }
}
/// 드라이브 글자마다: 0 = 모름, 1 = 뺐다 꽂는 것이 아님, 2 = 뺐다 꽂을 수 있음. drive_marks 가 1초마다 고쳐 적는다
static USB: [std::sync::atomic::AtomicU8; 26] = [const { std::sync::atomic::AtomicU8::new(0) }; 26];
use std::sync::atomic::Ordering::Relaxed;

// ---------------------------------------------------------------- 복사가 느릴 때 원인을 가르는 기록(lag.rs)에 쓰는 것
/// "E: 이동식 FAT32" 처럼. 네트워크 공유 폴더면 "네트워크"
pub fn disk_kind(p: &Path) -> String {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
    let Some(r) = drive_root(p) else {
        return "네트워크".into();
    };
    let w = wide(r.as_os_str());
    let mut fs = [0u16; 32];
    let kind = match unsafe { GetDriveTypeW(w.as_ptr()) } {
        2 => "이동식",
        3 => "고정",
        4 => "네트워크",
        _ => "기타",
    };
    unsafe {
        GetVolumeInformationW(
            w.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            fs.as_mut_ptr(),
            32,
        );
    }
    let n = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
    let letter = r.to_string_lossy();
    format!(
        "{} {kind} {}",
        letter.trim_end_matches('\\'),
        String::from_utf16_lossy(&fs[..n])
    )
}
/// 이 프로그램이 지금까지 파일에 쓴 양. 디스크에 묻지 않고 Windows 가 세어 둔 것을 읽는다
pub fn written_bytes() -> Option<u64> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, IO_COUNTERS};
    let mut c: IO_COUNTERS = unsafe { zeroed() };
    (unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut c) } != 0).then_some(c.WriteTransferCount)
}
/// 본 창이 말을 걸었을 때 대답하는 데 걸린 시간 (길어도 10초까지 기다림). 창을 아직 모르면 None
pub fn ping_window() -> Option<std::time::Duration> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SMTO_NORMAL, SendMessageTimeoutW, WM_NULL};
    let h = DROP_HWND.load(Relaxed);
    if h == 0 {
        return None;
    }
    let t = std::time::Instant::now();
    unsafe { SendMessageTimeoutW(h as _, WM_NULL, 0, 0, SMTO_NORMAL, 10_000, null_mut()) };
    Some(t.elapsed())
}
/// 빈 카드 리더기 등에 물었을 때 Windows 가 "디스크가 없습니다" 창을 띄우지 않고 오류만 돌려주게 한다. 켤 때 한 번 부른다
pub fn no_disk_popups() {
    use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SEM_FAILCRITICALERRORS, SetErrorMode};
    unsafe {
        SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS);
    }
}
/// 이 PC에 붙어 있는 디스크인가 (USB 메모리·네트워크·CD 가 아님). 휴지통이 있는 드라이브만 참
pub fn is_fixed(p: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    drive_root(p).is_some_and(|r| unsafe { GetDriveTypeW(wide(r.as_os_str()).as_ptr()) == 3 }) // 3 = 고정 디스크
}
pub fn on_google_drive(p: &Path) -> bool {
    drive_root(p).is_some_and(|r| volume_label(&r).to_lowercase().contains("google drive"))
}
/// 여러 파일을 묻지 않고 휴지통으로 보냄. 휴지통에 들어가지 못하고 완전히 지워질 파일(휴지통을 끈 드라이브, 네트워크, 너무 큰 파일)은
/// 지우지 않고 그대로 둔다. SHFileOperationW 는 조용히 부르면 그런 파일을 경고 없이 완전히 지우므로 쓰지 않는다(실제로 시험함).
/// N-dir 의 확인 화면을 거친 뒤 작업 스레드에서 조금씩 나눠 부른다. 무엇이 남았는지는 부른 쪽이 확인한다
pub fn trash_only(paths: &[PathBuf]) {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    let _quiet = crate::drives::Quiet::new();
    let co = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _ = recycle(paths);
    // 쓰는 중이거나 휴지통에 못 넣는 파일 하나 때문에 묶음이 통째로 멈췄을 수 있으므로, 남은 것은 하나씩 다시 보낸다
    if paths.len() > 1 {
        for p in paths.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()) {
            let _ = recycle(std::slice::from_ref(p));
        }
    }
    if co.is_ok() {
        unsafe { CoUninitialize() };
    }
}
fn recycle(paths: &[PathBuf]) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NO_UI, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
        SHCreateItemFromParsingName,
    };
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NO_UI | FOFX_RECYCLEONDELETE)?;
        let guard: IFileOperationProgressSink = bin_only::Guard.into();
        op.Advise(&guard)?;
        for p in paths {
            let w = wide(p.as_os_str());
            if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(windows::core::PCWSTR(w.as_ptr()), None) {
                op.DeleteItem(&i, None)?;
            }
        }
        op.PerformOperations()
    }
}
/// 이 파일이 있는 드라이브의 휴지통에 남은 자리(바이트). 이보다 많이 보내면 새 파일이나 먼저 버린 파일이 묻지 않고 완전히 지워진다.
/// 한도를 정한 값이 없으면 Windows 가 기본으로 쓰는 값보다 조금 작게 드라이브의 5%로 본다. 알 수 없으면 0
pub fn bin_room(p: &Path) -> u64 {
    use windows_sys::Win32::Storage::FileSystem::{GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
    unsafe {
        let (mut top, mut vol) = ([0u16; 300], [0u16; 60]);
        if GetVolumePathNameW(wide(p.as_os_str()).as_ptr(), top.as_mut_ptr(), 300) == 0
            || GetVolumeNameForVolumeMountPointW(top.as_ptr(), vol.as_mut_ptr(), 60) == 0
        {
            return 0;
        }
        let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
        // \\?\Volume{...}\ 에서 {...}
        let id = text(&vol);
        let id = id.split_once("Volume").map_or("", |x| x.1).trim_end_matches('\\');
        let key = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{id}");
        let num = |key: &str, name: &str| {
            let (mut n, mut size) = (0u32, 4u32);
            let (k, v) = (wide(std::ffi::OsStr::new(key)), wide(std::ffi::OsStr::new(name)));
            let to = &mut n as *mut u32 as _;
            let got = RegGetValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                v.as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                to,
                &mut size,
            );
            (got == 0).then_some(n as u64)
        };
        let all = disk_free(Path::new(&text(&top))).map_or(0, |x| x.1);
        let mut limit = num(&key, "MaxCapacity").map_or(all / 20, |mb| mb << 20);
        // 회사 PC 처럼 정책으로 한도(%)를 정해 두었으면 더 작은 쪽
        if let Some(n) = num(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer",
            "RecycleBinSize",
        ) {
            limit = limit.min(all / 100 * n.min(100));
        }
        let mut info: SHQUERYRBINFO = zeroed();
        info.cbSize = size_of::<SHQUERYRBINFO>() as u32;
        if SHQueryRecycleBinW(top.as_ptr(), &mut info) != 0 {
            return 0;
        }
        limit.saturating_sub(info.i64Size as u64)
    }
}
/// 휴지통으로 가지 않는 삭제를 막는 감시자
mod bin_only {
    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::UI::Shell::{
        IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, PCWSTR, Ref, Result, implement};
    #[implement(IFileOperationProgressSink)]
    pub struct Guard;
    type Item<'a> = Ref<'a, IShellItem>;
    impl IFileOperationProgressSink_Impl for Guard_Impl {
        // 휴지통에 넣을 수 있는 파일에만 이 표시가 붙어 온다. 표시가 없으면 완전 삭제이므로 멈춘다
        fn PreDeleteItem(&self, flags: u32, _: Item) -> Result<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                return Err(E_ABORT.into());
            }
            Ok(())
        }
        fn PostDeleteItem(&self, _: u32, _: Item, _: HRESULT, _: Item) -> Result<()> {
            Ok(())
        }
        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Result<()> {
            Ok(())
        }
        fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Result<()> {
            Ok(())
        }
        fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Result<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostNewItem(&self, _: u32, _: Item, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Item) -> Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
    }
}

/// (여유, 전체) 바이트
pub fn disk_free(root: &Path) -> Option<(u64, u64)> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    unsafe {
        let w = wide(root.as_os_str());
        let (mut free, mut total) = (0u64, 0u64);
        if GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, null_mut()) == 0 {
            None
        } else {
            Some((free, total))
        }
    }
}

// ---------------------------------------------------------------- 클립보드의 글·그림, PDF 미리보기
/// 클립보드의 글자
pub fn clip_text() -> Option<String> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if !h.is_null() {
            let p = GlobalLock(h as _) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h as _);
            }
        }
        CloseClipboard();
        out.filter(|s| !s.trim().is_empty())
    }
}
/// 클립보드의 그림 (가로, 세로, RGBA). 화면 캡처처럼 압축되지 않은 24·32비트 그림만
pub fn clip_image() -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(8); // CF_DIB
        let mut out = None;
        if !h.is_null() {
            let size = windows_sys::Win32::System::Memory::GlobalSize(h as _);
            let p = GlobalLock(h as _) as *const u8;
            if !p.is_null() && size >= 40 {
                let d = std::slice::from_raw_parts(p, size);
                let rd = |o: usize| i32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
                let (hdr, w, hgt, bpp, comp) = (rd(0) as usize, rd(4), rd(8), u16::from_le_bytes([d[14], d[15]]), rd(16));
                let (w, top_down, hh) = (w.max(0) as usize, hgt < 0, hgt.unsigned_abs() as usize);
                let off = hdr + if comp == 3 && hdr == 40 { 12 } else { 0 };
                let stride = ((w * bpp as usize + 31) / 32) * 4;
                if (bpp == 32 || bpp == 24) && (comp == 0 || comp == 3) && w > 0 && hh > 0 && d.len() >= off + stride * hh {
                    let mut px = vec![0u8; w * hh * 4];
                    let mut any_alpha = false;
                    for y in 0..hh {
                        let src = off + (if top_down { y } else { hh - 1 - y }) * stride;
                        for x in 0..w {
                            let s = src + x * (bpp as usize / 8);
                            let o = (y * w + x) * 4;
                            px[o] = d[s + 2];
                            px[o + 1] = d[s + 1];
                            px[o + 2] = d[s];
                            px[o + 3] = if bpp == 32 {
                                any_alpha |= d[s + 3] != 0;
                                d[s + 3]
                            } else {
                                255
                            };
                        }
                    }
                    if !any_alpha {
                        for c in px.chunks_exact_mut(4) {
                            c[3] = 255;
                        }
                    }
                    out = Some((w as u32, hh as u32, px));
                }
                GlobalUnlock(h as _);
            }
        }
        CloseClipboard();
        out
    }
}

/// PDF 첫 쪽을 그림(PNG 바이트)으로. Windows 에 들어 있는 PDF 기능을 씀
pub fn pdf_first_page(path: &Path) -> Result<Vec<u8>, String> {
    use windows::Data::Pdf::PdfDocument;
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    use windows::core::HSTRING;
    let run = || -> windows::core::Result<Vec<u8>> {
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
        }
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
        let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
        let page = doc.GetPage(0)?;
        let stream = InMemoryRandomAccessStream::new()?;
        page.RenderToStreamAsync(&stream)?.join()?;
        let size = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.join()?;
        let mut buf = vec![0u8; size as usize];
        reader.ReadBytes(&mut buf)?;
        Ok(buf)
    };
    run().map_err(|e| e.message().to_string())
}

/// 창이 너무 작아 잡을 수 없거나(96dpi 로 200x140 미만) 어느 화면에도 걸치지 않으면 새로 놓을 자리(왼쪽, 위, 너비, 높이).
/// r = 지금 창, area = 옮겨 놓을 화면의 작업 영역 (둘 다 왼쪽, 위, 오른쪽, 아래), k = 화면 배율
/// home = 최소화하기 전 자리로 Windows 가 기억하는 창 (화면 안에 있을 때만). 쓸 만하면 그 자리와 크기로 돌려놓는다
fn rescue_rect(r: [i32; 4], home: Option<[i32; 4]>, area: [i32; 4], on_screen: bool, k: f32) -> Option<[i32; 4]> {
    let small = |r: [i32; 4]| ((r[2] - r[0]) as f32) < 200.0 * k || ((r[3] - r[1]) as f32) < 140.0 * k;
    let tiny = small(r);
    if !tiny && on_screen {
        return None;
    }
    if let Some(m) = home.filter(|&m| !small(m)) {
        return Some([m[0], m[1], m[2] - m[0], m[3] - m[1]]);
    }
    let (w, h) = ((r[2] - r[0]) as f32, (r[3] - r[1]) as f32);
    let (aw, ah) = (area[2] - area[0], area[3] - area[1]);
    // 작아진 창은 처음 여는 크기로, 화면 밖으로 나간 창은 크기를 그대로 두고 가운데로
    let (w, h) = if tiny { (1200.0 * k, 790.0 * k) } else { (w, h) };
    let (w, h) = ((w as i32).min(aw), (h as i32).min(ah));
    Some([area[0] + (aw - w) / 2, area[1] + (ah - h) / 2, w, h])
}
/// 창을 되돌린 기록을 설정 폴더의 window.log 에 한 줄 남긴다 (왜 작아졌는지 나중에 찾으려고). 커지면 비우고 다시 쓴다
fn log_rescue(line: &str) {
    use std::io::Write;
    let dir = crate::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("window.log");
    let big = std::fs::metadata(&p).is_ok_and(|m| m.len() > 64 * 1024);
    let mut o = std::fs::OpenOptions::new();
    if big {
        o.write(true).truncate(true);
    } else {
        o.append(true).create(true);
    }
    if let Ok(mut f) = o.open(&p) {
        let _ = writeln!(
            f,
            "{} N-dir {} {line}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            env!("CARGO_PKG_VERSION")
        );
    }
}
/// 창이 최소화된 채 열리거나, 최소화가 풀리면서 손댈 수 없게 작아지거나, 화면 밖에 놓이면 바로잡는다.
/// 그런 창은 화면을 그리지 않을 수 있으므로 따로 도는 스레드에서 본다. 사용자가 최소화해 둔 창은 건드리지 않는다
pub fn guard_window(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromRect,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let Ok(RawWindowHandle::Win32(h)) = cc.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    let h = h.hwnd.get();
    std::thread::spawn(move || {
        let hwnd = h as windows_sys::Win32::Foundation::HWND;
        let ms = std::time::Duration::from_millis;
        let mut shown = 0; // 창이 보이기 시작한 뒤 지난 횟수 (0.1초마다)
        let mut opened = false; // 최소화된 채 열린 창을 이미 한 번 폈는지
        let mut bad = 0; // 잇따라 잘못된 것으로 나온 횟수: 창이 움직이는 도중의 한순간은 넘긴다
        while unsafe { IsWindow(hwnd) } != 0 {
            std::thread::sleep(ms(if shown < 20 { 100 } else { 1000 }));
            unsafe {
                if IsWindowVisible(hwnd) == 0 {
                    continue;
                }
                shown += 1;
                if IsIconic(hwnd) != 0 {
                    // 켠 뒤 2초 안에 최소화돼 있으면 한 번만 편다
                    if shown <= 20 && !opened {
                        opened = true;
                        ShowWindowAsync(hwnd, SW_RESTORE);
                        log_rescue(&format!("최소화된 채 열림: 보인 지 {}번째 확인", shown));
                        std::thread::sleep(ms(1000));
                    }
                    bad = 0;
                    continue;
                }
                let mut r = std::mem::zeroed();
                if IsZoomed(hwnd) != 0 || GetWindowRect(hwnd, &mut r) == 0 {
                    bad = 0;
                    continue;
                }
                let on = !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_null();
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                // 화면 밖에 있으면 가까운 화면(왼쪽 끝 모니터가 되기 쉬움) 대신 주 모니터로
                let near = if on {
                    MONITOR_DEFAULTTONEAREST
                } else {
                    MONITOR_DEFAULTTOPRIMARY
                };
                if GetMonitorInfoW(MonitorFromRect(&r, near), &mut mi) == 0 {
                    continue;
                }
                let k = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let a = mi.rcWork;
                let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
                wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
                let known = GetWindowPlacement(hwnd, &mut wp) != 0;
                let mut m = wp.rcNormalPosition;
                // 이 좌표는 작업 영역 기준이라, 작업 표시줄이 위나 왼쪽에 있으면 그만큼 밀어야 화면 좌표가 된다
                let mut hm: MONITORINFO = std::mem::zeroed();
                hm.cbSize = mi.cbSize;
                if GetMonitorInfoW(MonitorFromRect(&m, MONITOR_DEFAULTTONEAREST), &mut hm) != 0 {
                    let (dx, dy) = (hm.rcWork.left - hm.rcMonitor.left, hm.rcWork.top - hm.rcMonitor.top);
                    m.left += dx;
                    m.right += dx;
                    m.top += dy;
                    m.bottom += dy;
                }
                let m = (known && !MonitorFromRect(&m, MONITOR_DEFAULTTONULL).is_null())
                    .then_some([m.left, m.top, m.right, m.bottom]);
                let Some(n) = rescue_rect(
                    [r.left, r.top, r.right, r.bottom],
                    m,
                    [a.left, a.top, a.right, a.bottom],
                    on,
                    k,
                ) else {
                    bad = 0;
                    continue;
                };
                bad += 1;
                if bad >= 2 {
                    bad = 0;
                    let f = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_FRAMECHANGED;
                    log_rescue(&format!(
                        "창 되돌림: {}x{} ({},{}) 화면 안={on} 배율={k} -> {}x{} ({},{})",
                        r.right - r.left,
                        r.bottom - r.top,
                        r.left,
                        r.top,
                        n[2],
                        n[3],
                        n[0],
                        n[1]
                    ));
                    SetWindowPos(hwnd, std::ptr::null_mut(), n[0], n[1], n[2], n[3], f);
                    // 옮기기가 끝나기 전에 다시 재어 같은 기록을 또 남기지 않게 쉰다
                    std::thread::sleep(ms(1000));
                }
            }
        }
    });
}

#[cfg(test)]
mod window_tests {
    use super::rescue_rect;
    #[test]
    fn rescues_only_unusable_windows() {
        let area = [0, 0, 1920, 1040];
        // 보통 창, 가장 작게 줄인 창은 그대로
        assert_eq!(rescue_rect([10, 10, 1210, 800], None, area, true, 1.0), None);
        assert_eq!(rescue_rect([10, 10, 446, 349], None, area, true, 1.0), None);
        assert_eq!(rescue_rect([10, 10, 446, 349], None, area, true, 2.0), None);
        // 최소화된 크기로 남은 창은 처음 여는 크기로, 화면이 작으면 화면에 맞춰
        assert_eq!(
            rescue_rect([-32000, -32000, -31840, -31972], None, area, false, 1.0),
            Some([360, 125, 1200, 790])
        );
        assert_eq!(
            rescue_rect([0, 0, 160, 28], None, [0, 0, 1024, 728], true, 1.0),
            Some([0, 0, 1024, 728])
        );
        // 최소화가 풀리는 도중이면 쓰던 자리와 크기로. 기억한 크기도 작으면 처음 여는 크기로
        let away = [-32000, -32000, -31840, -31972];
        assert_eq!(
            rescue_rect(away, Some([50, 60, 950, 760]), area, false, 1.0),
            Some([50, 60, 900, 700])
        );
        assert_eq!(
            rescue_rect(away, Some([50, 60, 210, 88]), area, false, 1.0),
            Some([360, 125, 1200, 790])
        );
        // 화면 밖으로 나간 창은 크기를 지키고 가운데로
        assert_eq!(
            rescue_rect([3000, 100, 3800, 700], None, area, false, 1.0),
            Some([560, 220, 800, 600])
        );
    }
}

#[cfg(test)]
mod probe {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::AtomicBool;
    fn make(d: &str, n: usize) -> Vec<PathBuf> {
        let d = PathBuf::from(d);
        std::fs::create_dir_all(&d).unwrap();
        (0..n)
            .map(|i| {
                let p = d.join(format!("f{i}.txt"));
                std::fs::write(&p, format!("{i}")).unwrap();
                p
            })
            .collect()
    }
    fn left(v: &[PathBuf]) -> usize {
        v.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).count()
    }
    /// 휴지통 안의 파일 수
    fn bin() -> usize {
        let mut n = 0;
        for d in std::fs::read_dir("C:\\$Recycle.Bin").into_iter().flatten().flatten() {
            n += std::fs::read_dir(d.path()).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("$R")).count();
        }
        n
    }
    fn run(tag: &str, v: &[PathBuf]) {
        let b = bin();
        trash_only(v);
        println!("WARN {tag}: 남은 것 {}/{}, 휴지통에 늘어난 것 {}", left(v), v.len(), bin() - b);
    }
    #[test]
    #[ignore]
    fn trash_warns() {
        let unc = |v: &[PathBuf]| -> Vec<PathBuf> {
            v.iter().map(|p| PathBuf::from(format!("\\\\localhost\\C${}", &p.to_string_lossy()[2..]))).collect()
        };
        run("보통", &make("C:\\t0", 5));
        let v = make("C:\\t1", 5);
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&v[2]).unwrap();
        run("쓰는 중 섞임", &v);
        drop(lock);
        let v = unc(&make("C:\\t2", 4));
        run("네트워크", &v);
        let mut m = make("C:\\t3", 3);
        m.insert(1, v[0].clone());
        run("네트워크 하나 섞임", &m);
        let mut v = make("C:\\t4", 5);
        let d = PathBuf::from(format!("\\\\?\\C:\\t4\\{}\\{}", "가".repeat(140), "나".repeat(140)));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), "1").unwrap();
        v.insert(2, PathBuf::from(&d.to_string_lossy()[4..]).join("a.txt"));
        run("긴 경로 섞임", &v);
        println!("WARN 긴 파일이 그대로 있음 {}", d.join("a.txt").exists());
    }
    #[test]
    #[ignore]
    fn trash_off() {
        run("휴지통을 끈 드라이브", &make("C:\\t6", 4));
    }
    #[test]
    #[ignore]
    fn trash_speed() {
        for n in [1000, 4000] {
            let v: Vec<_> = make(&format!("C:\\tnew{n}"), n).iter().filter_map(|p| crate::dups::Stamp::of(p)).collect();
            let b = bin();
            let t = std::time::Instant::now();
            let g = crate::dups::trash(&v, &AtomicBool::new(false), &Default::default(), trash_only);
            println!("TRASH {n}개: {:.1}초, 없어진 것 {}, 휴지통에 늘어난 것 {}", t.elapsed().as_secs_f32(), g.len(), bin() - b);
        }
    }
    fn go(tag: &str, v: &[PathBuf]) {
        let b = bin();
        let s: Vec<_> = v.iter().filter_map(|p| crate::dups::Stamp::of(p)).collect();
        let (ok, over) = crate::dups::within(s, bin_room);
        crate::dups::trash(&ok, &AtomicBool::new(false), &Default::default(), trash_only);
        println!("WARN {tag}: 자리 모자람 {over}, 남은 것 {}/{}, 휴지통 {b} -> {}, 남은 자리 {}", left(v), v.len(), bin(), bin_room(&v[0]));
    }
    fn sized(d: &str, n: usize, mb: usize) -> Vec<PathBuf> {
        let v = make(d, n);
        v.iter().for_each(|p| std::fs::write(p, vec![1u8; mb << 20]).unwrap());
        v
    }
    #[test]
    #[ignore]
    fn trash_big() {
        println!("WARN 남은 자리 {}", bin_room(Path::new("C:\\t7")));
        go("20MB", &sized("C:\\t7", 1, 20));
        go("3MB 첫째", &sized("C:\\t8", 1, 3));
        go("3MB 둘째", &sized("C:\\t9", 1, 3));
        go("1MB 넷", &sized("C:\\t10", 4, 1));
    }
}
