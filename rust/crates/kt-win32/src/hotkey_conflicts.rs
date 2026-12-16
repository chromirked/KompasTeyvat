use std::collections::BTreeSet;

pub const MODIFIER_VKS: [u32; 11] = [
    0x10, 0x11, 0x12,
    0xA0, 0xA1,
    0xA2, 0xA3,
    0xA4, 0xA5,
    0x5B, 0x5C,
];

pub const MOUSE_BUTTON_MAP: [(&str, &str); 23] = [
    ("mouse4", "mouse4"),
    ("mouse_4", "mouse4"),
    ("xbutton1", "mouse4"),
    ("xbtn1", "mouse4"),
    ("mouse_back", "mouse4"),
    ("btn4", "mouse4"),
    ("mouse5", "mouse5"),
    ("mouse_5", "mouse5"),
    ("xbutton2", "mouse5"),
    ("xbtn2", "mouse5"),
    ("mouse_forward", "mouse5"),
    ("btn5", "mouse5"),
    ("middle", "middle"),
    ("mouse_middle", "middle"),
    ("mbutton", "middle"),
    ("wheel", "middle"),
    ("wheel_click", "middle"),
    ("btn3", "middle"),
    ("right", "right"),
    ("mouse_right", "right"),
    ("rbutton", "right"),
    ("mouse_left", "mouse_left"),
    ("lbutton", "mouse_left"),
];

pub fn lookup_mouse_alias(token: &str) -> Option<&'static str> {
    MOUSE_BUTTON_MAP
        .iter()
        .find(|&&(alias, _)| alias == token)
        .map(|&(_, canonical)| canonical)
}

pub fn key_to_vk(key: &str) -> Option<u32> {
    let vk = match key {
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "insert" | "ins" => 0x2D,
        "delete" | "del" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "up" | "arrowup" => 0x26,
        "down" | "arrowdown" => 0x28,
        "left" | "arrowleft" => 0x25,
        "arrowright" => 0x27,
        "capslock" => 0x14,
        "pause" => 0x13,
        "printscreen" | "prtsc" => 0x2C,
        "`" | "grave" | "tilde" | "backquote" => 0xC0,
        "-" | "minus" => 0xBD,
        "=" | "equal" | "plus" => 0xBB,
        "[" | "bracketleft" => 0xDB,
        "]" | "bracketright" => 0xDD,
        "\\" | "backslash" => 0xDC,
        ";" | "semicolon" => 0xBA,
        "'" | "quote" => 0xDE,
        "," | "comma" => 0xBC,
        "." | "period" => 0xBE,
        "/" | "slash" => 0xBF,
        "numpadmultiply" => 0x6A,
        "numpadadd" => 0x6B,
        "numpadsubtract" => 0x6D,
        "numpaddecimal" => 0x6E,
        "numpaddivide" => 0x6F,
        _ => {
            if key.len() == 1 {
                let b = key.as_bytes()[0];
                if b.is_ascii_lowercase() {
                    return Some((b - b'a' + 0x41) as u32);
                }
                if b.is_ascii_digit() {
                    return Some((b - b'0' + 0x30) as u32);
                }
            }
            if let Some(rest) = key.strip_prefix("numpad")
                && rest.len() == 1
            {
                let b = rest.as_bytes()[0];
                if b.is_ascii_digit() {
                    return Some((b - b'0' + 0x60) as u32);
                }
            }
            if let Some(rest) = key.strip_prefix('f')
                && !rest.is_empty()
                && !rest.starts_with('0')
                && rest.bytes().all(|b| b.is_ascii_digit())
                && let Ok(n) = rest.parse::<u32>()
                && (1..=24).contains(&n)
            {
                return Some(0x70 + (n - 1));
            }
            return None;
        }
    };
    Some(vk)
}

pub fn hotkey_to_vk_combo(hotkey_str: &str) -> Option<(u32, BTreeSet<&'static str>)> {
    let lower = hotkey_str.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let mut modifiers = BTreeSet::new();
    let mut main_key = String::new();
    for raw in lower.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        if lookup_mouse_alias(raw).is_some() {
            return None;
        }
        match raw {
            "ctrl" | "control" => {
                modifiers.insert("ctrl");
            }
            "alt" | "menu" => {
                modifiers.insert("alt");
            }
            "shift" => {
                modifiers.insert("shift");
            }
            other => {
                main_key = other.to_owned();
            }
        }
    }
    if main_key.is_empty() {
        return None;
    }
    let vk = key_to_vk(&main_key).or_else(|| {
        if main_key.len() == 1 && main_key.is_ascii() {
            Some(main_key.as_bytes()[0].to_ascii_uppercase() as u32)
        } else {
            None
        }
    })?;
    if MODIFIER_VKS.contains(&vk) {
        return None;
    }
    Some((vk, modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keyboard_and_mouse_hotkeys() {
        let (vk, mods) = hotkey_to_vk_combo("alt+m").expect("alt+m");
        assert_eq!(vk, 0x4D);
        assert!(mods.contains("alt"));
        assert!(hotkey_to_vk_combo("shift+mouse_left").is_none());
        assert_eq!(lookup_mouse_alias("mouse_left"), Some("mouse_left"));
        assert_eq!(lookup_mouse_alias("right"), Some("right"));
    }
}
