//! Reading part of the screen back. This uses GDI, which also gives ordinary colours
//! when the display is in HDR (desktop duplication returned black frames there).
use std::io::Write;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;

/// The next frame the display shows, inside `r`, as BGRA rows from the top.
pub fn frame(r: &RECT) -> Vec<u8> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let mut buf = vec![0u8; (w * h * 4) as usize];
    unsafe {
        let _ = DwmFlush();
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bitmap.into());
        let _ = BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT);
        SelectObject(dc, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default()
            },
            ..Default::default()
        };
        GetDIBits(dc, bitmap, 0, h as u32, Some(buf.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
    }
    buf
}

pub fn write_bmp(path: &str, w: i32, h: i32, buf: &[u8]) {
    let mut f = std::fs::File::create(path).unwrap();
    let n = buf.len() as u32;
    let mut hdr = Vec::new();
    hdr.extend_from_slice(b"BM");
    hdr.extend_from_slice(&(54 + n).to_le_bytes());
    hdr.extend_from_slice(&0u32.to_le_bytes());
    hdr.extend_from_slice(&54u32.to_le_bytes());
    hdr.extend_from_slice(&40u32.to_le_bytes());
    hdr.extend_from_slice(&w.to_le_bytes());
    hdr.extend_from_slice(&(-h).to_le_bytes());
    hdr.extend_from_slice(&1u16.to_le_bytes());
    hdr.extend_from_slice(&32u16.to_le_bytes());
    hdr.extend_from_slice(&0u32.to_le_bytes());
    hdr.extend_from_slice(&n.to_le_bytes());
    hdr.extend_from_slice(&[0u8; 16]);
    f.write_all(&hdr).unwrap();
    f.write_all(buf).unwrap();
}
