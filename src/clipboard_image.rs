//! Clipboard image support: DIB/PNG conversion via the Windows Imaging
//! Component (WIC), base64 helpers and preview bitmaps.

use crate::clipboard_history::ClipboardImage;
use std::ffi::c_void;
use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CBM_INIT, CreateDIBSection, CreateDIBitmap,
    DIB_RGB_COLORS, DeleteObject, GetDC, HBITMAP, HGDIOBJ, HPALETTE, RGBQUAD, ReleaseDC,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapFrameEncode, IWICBitmapSource, IWICImagingFactory, IWICPalette,
    WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapIgnoreAlpha,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, GetHGlobalFromStream, IPropertyBag2,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, STATFLAG_NONAME, STATSTG,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::core::GUID;

/// Maximum PNG payload stored per clipboard item (before base64 encoding).
pub const MAX_IMAGE_PNG_BYTES: usize = 4 * 1024 * 1024;
/// Maximum DIB/PNG pixel dimension accepted from the clipboard or history.
pub const MAX_IMAGE_DIM: u32 = 12_000;
/// Maximum raw DIB bytes read from the clipboard.
pub const MAX_CAPTURE_DIB_BYTES: usize = 64 * 1024 * 1024;
/// Maximum PNG bytes decoded into memory.
pub const MAX_DECODE_PNG_BYTES: usize = 8 * 1024 * 1024;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(Self { uninit: true })
        } else if hr.0 as u32 == 0x8001_0106 {
            // RPC_E_CHANGED_MODE: COM is already initialized on this thread.
            Ok(Self { uninit: false })
        } else {
            Err(format!("COM 초기화 실패 (0x{:08X})", hr.0 as u32))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn create_factory() -> Result<IWICImagingFactory, String> {
    unsafe {
        CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|e| format!("WIC 팩토리 생성 실패: {e}"))
}

pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// Top-down BGRA rows, `width * 4` bytes per row.
    pub bgra: Vec<u8>,
}

/// Owned GDI bitmap used for image previews; released on drop.
pub struct ImageBitmap {
    pub hbitmap: HBITMAP,
    pub width: u32,
    pub height: u32,
}

impl Drop for ImageBitmap {
    fn drop(&mut self) {
        if !self.hbitmap.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.hbitmap.0));
            }
        }
    }
}

/// Convert clipboard CF_DIB/CF_DIBV5 bytes into a PNG-backed history image.
pub fn dib_to_png_image(dib: &[u8]) -> Result<ClipboardImage, String> {
    dib_to_png_image_with_limit(dib, MAX_IMAGE_PNG_BYTES)
}

/// Same as [`dib_to_png_image`] but enforces a caller-provided PNG size cap.
pub fn dib_to_png_image_with_limit(
    dib: &[u8],
    max_png_bytes: usize,
) -> Result<ClipboardImage, String> {
    if dib.len() > MAX_CAPTURE_DIB_BYTES {
        return Err("이미지가 너무 커서 기록하지 않습니다".to_string());
    }
    let max_png_bytes = max_png_bytes.min(MAX_DECODE_PNG_BYTES);
    let parsed = parse_dib(dib)?;
    let _com = ComGuard::new()?;
    let hdc = unsafe { GetDC(None) };
    if hdc.0.is_null() {
        return Err("화면 DC를 얻지 못했습니다".to_string());
    }
    let hbitmap = unsafe {
        CreateDIBitmap(
            hdc,
            Some(parsed.info.as_ptr() as *const BITMAPINFOHEADER),
            CBM_INIT as u32,
            Some(dib.as_ptr().add(parsed.bits_offset) as *const c_void),
            Some(parsed.info.as_ptr() as *const BITMAPINFO),
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        ReleaseDC(None, hdc);
    }
    if hbitmap.0.is_null() {
        return Err("클립보드 이미지를 비트맵으로 변환하지 못했습니다".to_string());
    }
    let result = encode_hbitmap_to_png(hbitmap, parsed.width, parsed.height, max_png_bytes);
    unsafe {
        let _ = DeleteObject(HGDIOBJ(hbitmap.0));
    }
    result
}

fn encode_hbitmap_to_png(
    hbitmap: HBITMAP,
    width: u32,
    height: u32,
    max_png_bytes: usize,
) -> Result<ClipboardImage, String> {
    let _com = ComGuard::new()?;
    let factory = create_factory()?;
    let bitmap = unsafe {
        factory.CreateBitmapFromHBITMAP(hbitmap, HPALETTE::default(), WICBitmapIgnoreAlpha)
    }
    .map_err(|e| format!("WIC 비트맵 변환 실패: {e}"))?;
    let stream = unsafe { CreateStreamOnHGlobal(HGLOBAL(std::ptr::null_mut()), true) }
        .map_err(|e| format!("PNG 출력 스트림 생성 실패: {e}"))?;
    let encoder = unsafe { factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()) }
        .map_err(|e| format!("PNG 인코더 생성 실패: {e}"))?;
    unsafe { encoder.Initialize(&stream, WICBitmapEncoderNoCache) }
        .map_err(|e| format!("PNG 인코더 초기화 실패: {e}"))?;

    let mut frame_opt: Option<IWICBitmapFrameEncode> = None;
    let mut props: Option<IPropertyBag2> = None;
    unsafe { encoder.CreateNewFrame(&mut frame_opt, &mut props) }
        .map_err(|e| format!("PNG 프레임 생성 실패: {e}"))?;
    let frame = frame_opt.ok_or_else(|| "PNG 프레임을 만들지 못했습니다".to_string())?;
    unsafe { frame.Initialize(None::<&IPropertyBag2>) }
        .map_err(|e| format!("PNG 프레임 초기화 실패: {e}"))?;
    unsafe { frame.SetSize(width, height) }.map_err(|e| format!("PNG 크기 설정 실패: {e}"))?;
    let mut format: GUID = GUID_WICPixelFormat32bppBGRA;
    unsafe { frame.SetPixelFormat(&mut format) }
        .map_err(|e| format!("PNG 픽셀 형식 설정 실패: {e}"))?;
    let source: &IWICBitmapSource = &bitmap;
    unsafe { frame.WriteSource(source, std::ptr::null()) }
        .map_err(|e| format!("PNG 픽셀 쓰기 실패: {e}"))?;
    unsafe { frame.Commit() }.map_err(|e| format!("PNG 프레임 커밋 실패: {e}"))?;
    unsafe { encoder.Commit() }.map_err(|e| format!("PNG 커밋 실패: {e}"))?;

    let mut stat = STATSTG::default();
    unsafe { stream.Stat(&mut stat, STATFLAG_NONAME) }
        .map_err(|e| format!("PNG 크기 확인 실패: {e}"))?;
    let hglobal =
        unsafe { GetHGlobalFromStream(&stream) }.map_err(|e| format!("PNG 버퍼 접근 실패: {e}"))?;
    let total_size = unsafe { GlobalSize(hglobal) };
    let len = (stat.cbSize as usize).min(total_size);
    let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
    if ptr.is_null() || len == 0 {
        return Err("PNG 버퍼를 읽지 못했습니다".to_string());
    }
    let png = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    drop(stream);

    if png.len() > max_png_bytes {
        return Err(format!(
            "이미지 PNG가 너무 큽니다 ({} bytes, 최대 {} bytes)",
            png.len(),
            max_png_bytes
        ));
    }
    Ok(ClipboardImage {
        png_base64: base64_encode(&png),
        width,
        height,
        bytes: png.len() as u32,
    })
}

pub fn decode_base64_png(png_base64: &str) -> Result<Vec<u8>, String> {
    let png = base64_decode(png_base64)?;
    if png.len() > MAX_DECODE_PNG_BYTES {
        return Err("저장된 이미지가 너무 큽니다".to_string());
    }
    if png.len() < PNG_SIGNATURE.len() || png[..PNG_SIGNATURE.len()] != PNG_SIGNATURE {
        return Err("이미지 데이터가 PNG 형식이 아닙니다".to_string());
    }
    Ok(png)
}

pub fn decode_png_to_bgra(png: &[u8]) -> Result<DecodedImage, String> {
    if png.len() < PNG_SIGNATURE.len() || png[..PNG_SIGNATURE.len()] != PNG_SIGNATURE {
        return Err("이미지 데이터가 PNG 형식이 아닙니다".to_string());
    }
    let _com = ComGuard::new()?;
    let factory = create_factory()?;
    let stream =
        unsafe { factory.CreateStream() }.map_err(|e| format!("WIC 스트림 생성 실패: {e}"))?;
    unsafe { stream.InitializeFromMemory(png) }
        .map_err(|e| format!("WIC 스트림 초기화 실패: {e}"))?;
    let decoder = unsafe {
        factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
    }
    .map_err(|e| format!("PNG 디코더 생성 실패: {e}"))?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|e| format!("PNG 프레임 읽기 실패: {e}"))?;
    let source: &IWICBitmapSource = &frame;
    let (mut width, mut height) = (0u32, 0u32);
    unsafe { source.GetSize(&mut width, &mut height) }
        .map_err(|e| format!("PNG 크기 읽기 실패: {e}"))?;
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return Err(format!(
            "지원하지 않는 이미지 크기입니다 ({width}×{height})"
        ));
    }
    let converter = unsafe { factory.CreateFormatConverter() }
        .map_err(|e| format!("WIC 변환기 생성 실패: {e}"))?;
    unsafe {
        converter.Initialize(
            source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(|e| format!("WIC 픽셀 변환 초기화 실패: {e}"))?;
    let stride = width
        .checked_mul(4)
        .ok_or_else(|| "이미지 크기가 너무 큽니다".to_string())?;
    let total = stride
        .checked_mul(height)
        .ok_or_else(|| "이미지 크기가 너무 큽니다".to_string())?;
    if total as usize > MAX_CAPTURE_DIB_BYTES {
        return Err("이미지가 너무 큽니다".to_string());
    }
    let mut bgra = vec![0u8; total as usize];
    let converter_source: &IWICBitmapSource = &converter;
    unsafe { converter_source.CopyPixels(std::ptr::null(), stride, &mut bgra) }
        .map_err(|e| format!("PNG 픽셀 읽기 실패: {e}"))?;
    Ok(DecodedImage {
        width,
        height,
        bgra,
    })
}

/// Decode a stored PNG image and create a GDI bitmap for preview drawing.
/// Semi-transparent pixels are composited over white.
pub fn preview_bitmap_from_base64(png_base64: &str) -> Result<ImageBitmap, String> {
    let png = decode_base64_png(png_base64)?;
    let decoded = decode_png_to_bgra(&png)?;
    let hdc = unsafe { GetDC(None) };
    if hdc.0.is_null() {
        return Err("화면 DC를 얻지 못했습니다".to_string());
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: decoded.width as i32,
            biHeight: -(decoded.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD::default()],
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let hbitmap = unsafe { CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) };
    unsafe {
        ReleaseDC(None, hdc);
    }
    let hbitmap = hbitmap.map_err(|e| format!("미리보기 비트맵 생성 실패: {e}"))?;
    if bits.is_null() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(hbitmap.0));
        }
        return Err("미리보기 비트맵 버퍼를 얻지 못했습니다".to_string());
    }
    let dst = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, decoded.bgra.len()) };
    let dst_chunks = dst.as_chunks_mut::<4>().0;
    let src_chunks = decoded.bgra.as_chunks::<4>().0;
    for (dst_px, src_px) in dst_chunks.iter_mut().zip(src_chunks.iter()) {
        let alpha = src_px[3] as u32;
        if alpha == 255 {
            dst_px.copy_from_slice(src_px);
        } else {
            for i in 0..3 {
                let c = (src_px[i] as u32 * alpha + 255 * (255 - alpha)) / 255;
                dst_px[i] = c as u8;
            }
            dst_px[3] = 255;
        }
    }
    Ok(ImageBitmap {
        hbitmap,
        width: decoded.width,
        height: decoded.height,
    })
}

/// Copy a history image back to the Windows clipboard as CF_DIB.
pub fn write_image_to_clipboard(hwnd: HWND, image: &ClipboardImage) -> Result<u32, String> {
    let png = decode_base64_png(&image.png_base64)?;
    let decoded = decode_png_to_bgra(&png)?;
    let dib = bgra_to_dib(&decoded)?;
    crate::clipboard::write_dib(hwnd, &dib)
}

pub fn bgra_to_dib(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let stride = image.width as usize * 4;
    let pixels = stride
        .checked_mul(image.height as usize)
        .ok_or_else(|| "이미지 크기가 너무 큽니다".to_string())?;
    if pixels != image.bgra.len() || pixels > MAX_CAPTURE_DIB_BYTES - 40 {
        return Err("이미지 픽셀 크기가 올바르지 않습니다".to_string());
    }
    let mut out = Vec::with_capacity(40 + pixels);
    let header = BITMAPINFOHEADER {
        biSize: 40,
        biWidth: image.width as i32,
        biHeight: image.height as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixels as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    out.extend_from_slice(unsafe {
        std::slice::from_raw_parts(&header as *const BITMAPINFOHEADER as *const u8, 40)
    });
    for row in (0..image.height as usize).rev() {
        let start = row * stride;
        out.extend_from_slice(&image.bgra[start..start + stride]);
    }
    Ok(out)
}

struct ParsedDib {
    info: Vec<u8>,
    bits_offset: usize,
    width: u32,
    height: u32,
}

fn parse_dib(dib: &[u8]) -> Result<ParsedDib, String> {
    if dib.len() < 40 {
        return Err("DIB 헤더가 짧습니다".to_string());
    }
    let u32_at = |off: usize| -> u32 {
        u32::from_le_bytes([dib[off], dib[off + 1], dib[off + 2], dib[off + 3]])
    };
    let i32_at = |off: usize| -> i32 {
        i32::from_le_bytes([dib[off], dib[off + 1], dib[off + 2], dib[off + 3]])
    };
    let u16_at = |off: usize| -> u16 { u16::from_le_bytes([dib[off], dib[off + 1]]) };

    let header_size = u32_at(0) as usize;
    if header_size < 40 || header_size > dib.len() {
        return Err("DIB 헤더 크기가 올바르지 않습니다".to_string());
    }
    let width = i32_at(4);
    let height = i32_at(8);
    let planes = u16_at(12);
    let bit_count = u16_at(14);
    let compression = u32_at(16);
    let size_image = u32_at(20);
    let x_pels = i32_at(24);
    let y_pels = i32_at(28);
    let clr_used = u32_at(32);
    let clr_important = u32_at(36);

    if width <= 0
        || height == 0
        || width as u32 > MAX_IMAGE_DIM
        || height.unsigned_abs() > MAX_IMAGE_DIM
    {
        return Err("지원하지 않는 이미지 크기입니다".to_string());
    }
    if planes != 1 || !matches!(bit_count, 1 | 4 | 8 | 16 | 24 | 32) {
        return Err("지원하지 않는 DIB 형식입니다".to_string());
    }
    // BI_RGB (0) and BI_BITFIELDS (3) are supported.
    if compression != 0 && compression != 3 {
        return Err("지원하지 않는 DIB 압축 형식입니다".to_string());
    }
    let bitfields = compression == 3;
    if bitfields && header_size == 40 && dib.len() < 52 {
        return Err("DIB 비트필드 마스크가 없습니다".to_string());
    }
    let palette_entries: usize = if clr_used != 0 {
        clr_used as usize
    } else if bit_count <= 8 {
        1usize << bit_count
    } else {
        0
    };
    if palette_entries > 256 {
        return Err("DIB 팔레트가 너무 큽니다".to_string());
    }
    // For a 40-byte BITMAPINFOHEADER with BI_BITFIELDS the 3 masks sit between
    // the header and palette; V2+ headers already contain the masks.
    let palette_offset = if header_size == 40 && bitfields {
        52
    } else {
        header_size
    };
    let bits_offset = palette_offset
        .checked_add(palette_entries * 4)
        .ok_or_else(|| "DIB 크기가 너무 큽니다".to_string())?;
    let stride = (width as u64 * bit_count as u64).div_ceil(32) * 4;
    let pixel_bytes = stride
        .checked_mul(height.unsigned_abs() as u64)
        .ok_or_else(|| "이미지 크기가 너무 큽니다".to_string())?;
    if pixel_bytes > (MAX_CAPTURE_DIB_BYTES - 128) as u64 {
        return Err("이미지가 너무 큽니다".to_string());
    }
    let end = bits_offset
        .checked_add(pixel_bytes as usize)
        .ok_or_else(|| "이미지 크기가 너무 큽니다".to_string())?;
    if end > dib.len() {
        return Err("DIB 픽셀 데이터가 잘렸습니다".to_string());
    }
    let _ = size_image;

    let header = BITMAPINFOHEADER {
        biSize: 40,
        biWidth: width,
        biHeight: height,
        biPlanes: 1,
        biBitCount: bit_count,
        biCompression: compression,
        biSizeImage: pixel_bytes as u32,
        biXPelsPerMeter: x_pels,
        biYPelsPerMeter: y_pels,
        biClrUsed: clr_used,
        biClrImportant: clr_important,
    };
    let mut info = Vec::with_capacity(40 + if bitfields { 12 } else { 0 } + palette_entries * 4);
    info.extend_from_slice(unsafe {
        std::slice::from_raw_parts(&header as *const BITMAPINFOHEADER as *const u8, 40)
    });
    if bitfields {
        info.extend_from_slice(&dib[40..52]);
    }
    info.extend_from_slice(&dib[palette_offset..palette_offset + palette_entries * 4]);
    Ok(ParsedDib {
        info,
        bits_offset,
        width: width as u32,
        height: height.unsigned_abs(),
    })
}

pub fn format_image_size(bytes: u32) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", bytes.div_ceil(1024).max(1))
    }
}

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    let mut padding = false;
    for ch in text.bytes() {
        if ch.is_ascii_whitespace() {
            continue;
        }
        if ch == b'=' {
            padding = true;
            continue;
        }
        if padding {
            return Err("base64 패딩 뒤에 데이터가 있습니다".to_string());
        }
        let value = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("base64 문자가 올바르지 않습니다".to_string()),
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    if bits >= 6 {
        return Err("base64 데이터가 잘렸습니다".to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dib(width: i32, height: i32) -> Vec<u8> {
        let header = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: width,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: (width * height * 4) as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut dib = Vec::new();
        dib.extend_from_slice(unsafe {
            std::slice::from_raw_parts(&header as *const BITMAPINFOHEADER as *const u8, 40)
        });
        // Bottom-up rows: bottom row solid blue, top row solid red.
        for _ in 0..width {
            dib.extend_from_slice(&[255, 0, 0, 0]);
        }
        for _ in 0..width {
            dib.extend_from_slice(&[0, 0, 255, 0]);
        }
        dib
    }

    #[test]
    fn base64_roundtrips_known_vectors_and_rejects_garbage() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"Man"), "TWFu");
        for data in [b"".as_slice(), b"a", b"ab", b"abc", b"\0\xFF\x10\x20hello"] {
            let encoded = base64_encode(data);
            assert_eq!(base64_decode(&encoded).unwrap(), data);
        }
        assert!(base64_decode("Zg=").is_ok());
        assert_eq!(base64_decode(" Zm9v\n").unwrap(), b"foo");
        assert!(base64_decode("Z").is_err());
        assert!(base64_decode("Zm9v!").is_err());
        assert!(base64_decode("Zg==Zg==").is_err());
    }

    #[test]
    fn parse_dib_supports_rgb_and_bitfields_and_rejects_truncated() {
        let dib = sample_dib(2, 2);
        let parsed = parse_dib(&dib).unwrap();
        assert_eq!((parsed.width, parsed.height), (2, 2));
        assert_eq!(parsed.bits_offset, 40);
        assert_eq!(parsed.info.len(), 40);

        // 40-byte header + BI_BITFIELDS masks + 8-bit palette (2 entries).
        let mut bf = Vec::new();
        let mut header = [0u8; 40];
        header[0..4].copy_from_slice(&40u32.to_le_bytes());
        header[4..8].copy_from_slice(&2i32.to_le_bytes());
        header[8..12].copy_from_slice(&2i32.to_le_bytes());
        header[12..14].copy_from_slice(&1u16.to_le_bytes());
        header[14..16].copy_from_slice(&8u16.to_le_bytes());
        header[16..20].copy_from_slice(&3u32.to_le_bytes());
        header[32..36].copy_from_slice(&2u32.to_le_bytes());
        bf.extend_from_slice(&header);
        bf.extend_from_slice(&[0x00, 0x00, 0xFF, 0x00]); // R mask
        bf.extend_from_slice(&[0x00, 0xFF, 0x00, 0x00]); // G mask
        bf.extend_from_slice(&[0xFF, 0x00, 0x00, 0x00]); // B mask
        bf.extend_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]); // palette
        bf.extend_from_slice(&[0u8; 8]); // 2x2 8bpp rows padded to 4 bytes each
        let parsed = parse_dib(&bf).unwrap();
        assert_eq!(parsed.bits_offset, 60);
        assert_eq!(parsed.info.len(), 40 + 12 + 8);

        // Top-down negative height is kept.
        let top_down = sample_dib(2, -2);
        assert_eq!(parse_dib(&top_down).unwrap().height, 2);

        // Truncated pixel data is rejected.
        let mut short = sample_dib(2, 2);
        short.truncate(50);
        assert!(parse_dib(&short).is_err());
        // Unsupported compression is rejected.
        let mut compressed = sample_dib(2, 2);
        compressed[16..20].copy_from_slice(&1u32.to_le_bytes());
        assert!(parse_dib(&compressed).is_err());
    }

    #[test]
    fn bgra_to_dib_builds_bottom_up_rows() {
        let image = DecodedImage {
            width: 2,
            height: 2,
            bgra: vec![
                255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255,
            ],
        };
        let dib = bgra_to_dib(&image).unwrap();
        assert_eq!(dib.len(), 40 + 16);
        assert_eq!(u32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        // Last top row written first in bottom-up DIB.
        assert_eq!(&dib[40..44], &[0, 0, 255, 255]);
        assert_eq!(&dib[48..52], &[255, 0, 0, 255]);
    }

    #[test]
    fn wic_dib_to_png_and_back_preserves_pixels() {
        let dib = sample_dib(2, 2);
        let image = dib_to_png_image(&dib).expect("PNG encode");
        assert_eq!((image.width, image.height), (2, 2));
        assert!(image.bytes > 0);
        let png = decode_base64_png(&image.png_base64).unwrap();
        assert!(png.starts_with(&PNG_SIGNATURE));
        let decoded = decode_png_to_bgra(&png).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert_eq!(decoded.bgra.len(), 16);
        // Top row is red, bottom row is blue (BGRA order).
        assert_eq!(&decoded.bgra[0..4], &[0, 0, 255, 255]);
        assert_eq!(&decoded.bgra[8..12], &[255, 0, 0, 255]);
        let bitmap = preview_bitmap_from_base64(&image.png_base64).expect("preview bitmap");
        assert_eq!((bitmap.width, bitmap.height), (2, 2));
    }

    #[test]
    fn formats_image_sizes() {
        assert_eq!(format_image_size(0), "1 KB");
        assert_eq!(format_image_size(512), "1 KB");
        assert_eq!(format_image_size(1024), "1 KB");
        assert_eq!(format_image_size(2048), "2 KB");
        assert_eq!(format_image_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_image_size(1024 * 1024 * 3 + 512 * 1024), "3.5 MB");
    }

    #[test]
    fn invalid_png_data_is_rejected() {
        assert!(decode_png_to_bgra(b"not a png").is_err());
        assert!(decode_base64_png(&base64_encode(b"not a png")).is_err());
        assert!(preview_bitmap_from_base64("!!!").is_err());
    }
}
