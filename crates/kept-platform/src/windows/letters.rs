//! Kept's own letters, for the texts that Kept draws without a window library.

use std::sync::OnceLock;
use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Gdi::*;

const REGULAR: &[u8] = include_bytes!("../../../../fonts/Kept-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../../fonts/Kept-Bold.ttf");

/// Makes Kept Sans known to this program alone, the first time it is needed.
fn known() -> bool {
    static KNOWN: OnceLock<bool> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        [REGULAR, BOLD].into_iter().all(|f| {
            let fonts = 0;
            !unsafe { AddFontMemResourceEx(f.as_ptr().cast(), f.len() as u32, None, &fonts) }.is_invalid()
        })
    })
}

fn create(family: PCWSTR, size: i32, bold: bool) -> HFONT {
    let weight = if bold { FW_BOLD.0 } else { FW_NORMAL.0 } as i32;
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            // Colored edges would look wrong over a game.
            ANTIALIASED_QUALITY,
            0,
            family,
        )
    }
}

/// Letters for this text, `size` pixels high. The caller deletes them. Names of games can have
/// letters that Kept Sans lacks, such as Japanese ones, and then Windows' own are used.
pub fn letters(dc: HDC, text: &str, size: i32, bold: bool) -> HFONT {
    if known() {
        let font = create(w!("Kept Sans"), size, bold);
        if has_all(dc, font, text) {
            return font;
        }
        let _ = unsafe { DeleteObject(font.into()) };
    }
    create(w!("Segoe UI"), size, bold)
}

fn has_all(dc: HDC, font: HFONT, text: &str) -> bool {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut found = vec![0u16; text.len()];
    unsafe {
        let old = SelectObject(dc, font.into());
        let n = GetGlyphIndicesW(
            dc,
            PCWSTR(text.as_ptr()),
            text.len() as i32,
            found.as_mut_ptr(),
            GGI_MARK_NONEXISTING_GLYPHS,
        );
        SelectObject(dc, old);
        n as usize == text.len() && !found.contains(&0xffff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family(text: &str, bold: bool) -> String {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let font = letters(dc, text, 20, bold);
            let old = SelectObject(dc, font.into());
            let mut name = [0u16; 64];
            let n = GetTextFaceW(dc, Some(&mut name));
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            let _ = DeleteDC(dc);
            String::from_utf16_lossy(&name[..(n as usize).saturating_sub(1)])
        }
    }

    #[test]
    fn our_letters_unless_one_is_missing() {
        for text in ["Clip saved", "Złoty środek", "Gösterişli", "Größe", "¿Qué? 30 s"] {
            assert_eq!(family(text, false), "Kept Sans", "{text}");
            assert_eq!(family(text, true), "Kept Sans", "{text}");
        }
        assert_eq!(family("원신", true), "Segoe UI");
        assert_eq!(family("ゼルダ", false), "Segoe UI");
    }
}
