//! The picture shown while the user is not looking at the game: black, with a short text.

use kept_core::tr;
use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::{COLORREF, E_FAIL, HWND, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// True when another program is in front of this window's program.
pub fn is_away(window: u64) -> bool {
    let process = |w: HWND| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
        pid
    };
    let front = process(unsafe { GetForegroundWindow() });
    // Nothing is in front for a moment while windows change.
    front != 0 && front != process(HWND(window as *mut _))
}

/// The picture, as a texture of this size.
pub fn picture(device: &ID3D11Device, size: (u32, u32)) -> Result<ID3D11Texture2D> {
    let pixels = unsafe { draw(size)? };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: size.0 * 4,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))? };
    texture.ok_or_else(|| E_FAIL.into())
}

/// Blue, green, red and an unused byte for each pixel, top row first.
unsafe fn draw((width, height): (u32, u32)) -> Result<Vec<u8>> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Below zero means the top row comes first.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = CreateCompatibleDC(None);
    let mut data = std::ptr::null_mut();
    let result = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut data, None, 0).map(|bitmap| {
        let old = SelectObject(dc, bitmap.into());
        SetBkMode(dc, TRANSPARENT);
        let h = height as i32;
        let text = |text: String, size: i32, bold: bool, colour: u32, top: i32| {
            let weight = if bold { FW_BOLD.0 } else { FW_NORMAL.0 };
            let font = CreateFontW(
                -size,
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let before = SelectObject(dc, font.into());
            SetTextColor(dc, COLORREF(colour));
            let side = width as i32 / 12;
            let mut r = RECT { left: side, top, right: width as i32 - side, bottom: h };
            let mut text = HSTRING::from(text).to_vec();
            DrawTextW(dc, &mut text, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(dc, before);
            let _ = DeleteObject(font.into());
        };
        let title = tr!("The game is not in focus", "El juego no está enfocado");
        let about = tr!("so it is not being captured", "así que no se está capturando");
        // Colours here are blue, green, red.
        text(title, h / 18, true, 0x00_EC_EE_F0, h * 43 / 100);
        text(about, h / 30, false, 0x00_A8_A2_9F, h * 51 / 100);
        let _ = GdiFlush();
        let size = width as usize * height as usize * 4;
        let pixels = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        pixels
    });
    let _ = DeleteDC(dc);
    result
}
