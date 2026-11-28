use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_BACK,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F10, VK_F11, VK_F12, VK_F2, VK_F3, VK_F4,
    VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_INSERT, VK_LEFT, VK_NEXT, VK_OEM_3,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub vk: u32,
}

/// Parses human-readable hotkey strings like `"Ctrl+Q"` or `"Ctrl+Shift+Space"`.
pub fn parse_hotkey(spec: &str) -> Option<ParsedHotkey> {
    let mut mods = MOD_NOREPEAT.0;
    let mut vk: Option<u32> = None;

    for part in spec.split('+').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL.0,
            "shift" => mods |= MOD_SHIFT.0,
            "alt" => mods |= MOD_ALT.0,
            "win" | "super" => mods |= MOD_WIN.0,
            key => {
                vk = parse_vk(key);
            }
        }
    }

    vk.map(|v| ParsedHotkey { modifiers: mods, vk: v })
}

pub fn to_win32_modifiers(mods: u32) -> HOT_KEY_MODIFIERS {
    HOT_KEY_MODIFIERS(mods)
}

fn parse_vk(key: &str) -> Option<u32> {
    if key.len() == 1 {
        let ch = key.chars().next()?.to_ascii_uppercase();
        if ch.is_ascii_alphanumeric() {
            return Some(ch as u32);
        }
    }
    let code = match key {
        "space" => VK_SPACE.0 as u32,
        "tab" => VK_TAB.0 as u32,
        "enter" | "return" => VK_RETURN.0 as u32,
        "esc" | "escape" => VK_ESCAPE.0 as u32,
        "backspace" => VK_BACK.0 as u32,
        "insert" => VK_INSERT.0 as u32,
        "delete" | "del" => VK_DELETE.0 as u32,
        "home" => VK_HOME.0 as u32,
        "end" => VK_END.0 as u32,
        "pgup" | "pageup" => VK_PRIOR.0 as u32,
        "pgdn" | "pagedown" => VK_NEXT.0 as u32,
        "up" => VK_UP.0 as u32,
        "down" => VK_DOWN.0 as u32,
        "left" => VK_LEFT.0 as u32,
        "right" => VK_RIGHT.0 as u32,
        "`" | "~" | "tilde" => VK_OEM_3.0 as u32,
        "f1" => VK_F1.0 as u32,
        "f2" => VK_F2.0 as u32,
        "f3" => VK_F3.0 as u32,
        "f4" => VK_F4.0 as u32,
        "f5" => VK_F5.0 as u32,
        "f6" => VK_F6.0 as u32,
        "f7" => VK_F7.0 as u32,
        "f8" => VK_F8.0 as u32,
        "f9" => VK_F9.0 as u32,
        "f10" => VK_F10.0 as u32,
        "f11" => VK_F11.0 as u32,
        "f12" => VK_F12.0 as u32,
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_hotkeys() {
        let hk = parse_hotkey("Ctrl+Q").unwrap();
        assert_eq!(hk.vk, b'Q' as u32);
        assert_ne!(hk.modifiers & MOD_CONTROL.0, 0);

        let hk2 = parse_hotkey("Ctrl+Shift+Space").unwrap();
        assert_eq!(hk2.vk, VK_SPACE.0 as u32);
        assert_ne!(hk2.modifiers & MOD_CONTROL.0, 0);
        assert_ne!(hk2.modifiers & MOD_SHIFT.0, 0);
    }
}
