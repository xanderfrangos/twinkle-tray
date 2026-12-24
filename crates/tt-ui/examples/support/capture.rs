//! Captures a window's client area with GDI and writes it as a BMP.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// `PW_CLIENTONLY | PW_RENDERFULLCONTENT`: the client area, including
/// DirectComposition content, even where other windows cover it.
const FLAGS: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(1 | 2);

/// A 32-bit top-down image: width, height and BGRA bytes.
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

/// The window's client area.
pub fn capture(hwnd: HWND) -> Image {
    let mut r = RECT::default();
    // SAFETY: plain calls on our window and a memory DC; every handle made
    // here is released before returning, and the buffer fits the bitmap.
    unsafe {
        let _ = DwmFlush();
        let _ = GetClientRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bitmap.into());
        let _ = PrintWindow(hwnd, dc, FLAGS);
        SelectObject(dc, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        Image {
            width: w,
            height: h,
            pixels,
        }
    }
}

impl Image {
    /// The part inside `(x, y, w, h)`, clipped to the image.
    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Image {
        let x0 = x.clamp(0, self.width);
        let y0 = y.clamp(0, self.height);
        let x1 = (x + w).clamp(x0, self.width);
        let y1 = (y + h).clamp(y0, self.height);
        let mut pixels = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
        for row in y0..y1 {
            let start = ((row * self.width + x0) * 4) as usize;
            let end = ((row * self.width + x1) * 4) as usize;
            pixels.extend_from_slice(&self.pixels[start..end]);
        }
        Image {
            width: x1 - x0,
            height: y1 - y0,
            pixels,
        }
    }

    /// Writes a 32-bit BMP.
    pub fn write_bmp(&self, path: &std::path::Path) {
        let size = self.pixels.len() as u32;
        let mut out = Vec::with_capacity(54 + self.pixels.len());
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + size).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&(-self.height).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&[0u8; 16]);
        out.extend_from_slice(&self.pixels);
        std::fs::write(path, out).expect("write the capture");
    }
}
