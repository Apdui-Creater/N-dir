//! Windows 전용 기능: 실제 파일 아이콘, 드라이브 이름
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS};
use windows_sys::Win32::Storage::FileSystem::{GetLogicalDrives, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_DISPLAYNAME, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

fn wide(s: &std::ffi::OsStr) -> Vec<u16> { s.encode_wide().chain(Some(0)).collect() }

/// 탐색기가 보여 주는 작은 아이콘을 (가로, 세로, RGBA) 로 돌려줌.
/// by_name 이면 파일을 열어 보지 않고 확장자·종류만으로 정함(빠름, 네트워크 드라이브에서도 안전)
pub fn icon_rgba(target: &Path, by_name: bool, dir: bool) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut info: SHFILEINFOW = zeroed();
        let mut flags = SHGFI_ICON | SHGFI_SMALLICON;
        if by_name { flags |= SHGFI_USEFILEATTRIBUTES; }
        let attr = if dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        let w = wide(target.as_os_str());
        if SHGetFileInfoW(w.as_ptr(), attr, &mut info, size_of::<SHFILEINFOW>() as u32, flags) == 0 || info.hIcon.is_null() { return None; }
        let out = hicon_rgba(info.hIcon);
        DestroyIcon(info.hIcon);
        out
    }
}

unsafe fn hicon_rgba(h: HICON) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut ii: ICONINFO = zeroed();
        if GetIconInfo(h, &mut ii) == 0 { return None; }
        let mut res = None;
        if !ii.hbmColor.is_null() {
            let mut bm: BITMAP = zeroed();
            if GetObjectW(ii.hbmColor as _, size_of::<BITMAP>() as i32, &mut bm as *mut BITMAP as *mut c_void) != 0 && bm.bmWidth > 0 && bm.bmHeight > 0 {
                let (w, hgt) = (bm.bmWidth, bm.bmHeight);
                let mut bi: BITMAPINFO = zeroed();
                bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                bi.bmiHeader.biWidth = w;
                bi.bmiHeader.biHeight = -hgt; // 위에서 아래로
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                let mut buf = vec![0u8; (w * hgt * 4) as usize];
                let dc = GetDC(null_mut());
                let n = GetDIBits(dc, ii.hbmColor, 0, hgt as u32, buf.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
                ReleaseDC(null_mut(), dc);
                if n != 0 {
                    let no_alpha = buf.chunks_exact(4).all(|p| p[3] == 0); // 옛 방식 아이콘은 투명도 정보가 없음
                    for p in buf.chunks_exact_mut(4) { p.swap(0, 2); if no_alpha { p[3] = 255; } } // BGRA → RGBA
                    res = Some((w as usize, hgt as usize, buf));
                }
            }
        }
        if !ii.hbmColor.is_null() { DeleteObject(ii.hbmColor as _); }
        if !ii.hbmMask.is_null() { DeleteObject(ii.hbmMask as _); }
        res
    }
}

/// 드라이브 목록: (탐색기에 보이는 이름, 경로). 예: ("Google Drive (G:)", "G:\")
pub fn drives() -> Vec<(String, PathBuf)> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u32).filter(|i| mask & (1 << i) != 0).map(|i| {
        let c = (b'A' + i as u8) as char;
        let root = format!("{c}:\\");
        let name = unsafe {
            let mut info: SHFILEINFOW = zeroed();
            let w = wide(std::ffi::OsStr::new(&root));
            if SHGetFileInfoW(w.as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME) != 0 {
                let n = info.szDisplayName.iter().position(|&x| x == 0).unwrap_or(0);
                String::from_utf16_lossy(&info.szDisplayName[..n])
            } else { String::new() }
        };
        (if name.is_empty() { format!("로컬 디스크 ({c}:)") } else { name }, PathBuf::from(root))
    }).collect()
}
