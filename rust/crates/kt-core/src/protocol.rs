pub fn format_hotkey_display_name(hotkey_str: &str) -> String {
    let lower = hotkey_str.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return String::new();
    }

    let tokens: Vec<&str> = lower
        .split(['+', '-'])
        .flat_map(|part| part.split_whitespace())
        .filter(|part| !part.is_empty())
        .collect();

    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut mouse_btn: Option<&str> = None;
    let mut keys: Vec<String> = Vec::new();

    for token in &tokens {
        match *token {
            "ctrl" | "control" => {
                if !has_ctrl {
                    has_ctrl = true;
                    keys.push("Ctrl".to_owned());
                }
            }
            "alt" | "menu" => {
                if !has_alt {
                    has_alt = true;
                    keys.push("Alt".to_owned());
                }
            }
            "shift" => {
                if !has_shift {
                    has_shift = true;
                    keys.push("Shift".to_owned());
                }
            }
            "mouse4" | "mouse_4" | "xbutton1" | "xbtn1" | "mouse_back" | "btn4" => {
                mouse_btn = Some("mouse4");
            }
            "mouse5" | "mouse_5" | "xbutton2" | "xbtn2" | "mouse_forward" | "btn5" => {
                mouse_btn = Some("mouse5");
            }
            "middle" | "mouse_middle" | "mbutton" | "wheel" | "wheel_click" | "btn3" => {
                mouse_btn = Some("middle");
            }
            "right" | "mouse_right" | "rbutton" => {
                mouse_btn = Some("right");
            }
            "mouse_left" | "lbutton" => {
                mouse_btn = Some("mouse_left");
            }
            other => keys.push(other.to_ascii_uppercase()),
        }
    }

    if let Some(btn) = mouse_btn {
        let mut parts = Vec::new();
        if has_ctrl {
            parts.push("Ctrl");
        }
        if has_alt {
            parts.push("Alt");
        }
        if has_shift {
            parts.push("Shift");
        }
        let main_name = match btn {
            "mouse4" => "Mouse 4",
            "mouse5" => "Mouse 5",
            "middle" => "Klik Tengah",
            "right" => "Klik Kanan",
            "mouse_left" => "Klik Kiri",
            _ => btn,
        };
        parts.push(main_name);
        return parts.join(" + ");
    }

    keys.join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_keyboard_and_mouse_hotkeys() {
        assert_eq!(format_hotkey_display_name("alt+m"), "Alt + M");
        assert_eq!(format_hotkey_display_name("shift+right"), "Shift + Klik Kanan");
        assert_eq!(format_hotkey_display_name("shift+mouse_left"), "Shift + Klik Kiri");
    }
}
