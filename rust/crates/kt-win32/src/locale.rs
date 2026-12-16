use kt_core::traits::LocaleProvider;
use windows::Win32::Globalization::{GetUserDefaultLocaleName, GetUserDefaultUILanguage};

const LOCALE_NAME_MAX_LENGTH: usize = 85;

const LANG_ENGLISH: u16 = 0x09;
const LANG_INDONESIAN: u16 = 0x21;

pub fn lang_id_to_tag(lang_id: u16) -> &'static str {
    match lang_id & 0x03FF {
        LANG_INDONESIAN => "id-ID",
        LANG_ENGLISH => "en-US",
        _ => "",
    }
}

pub fn detect_windows_locale_name() -> Option<String> {
    let mut buf = [0u16; LOCALE_NAME_MAX_LENGTH];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len > 0 {
        let max_len = (len as usize).min(buf.len());
        let slice = &buf[..max_len];
        let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let tag = String::from_utf16_lossy(&slice[..nul_pos])
            .trim()
            .to_owned();
        if !tag.is_empty() {
            return Some(tag);
        }
    }

    let lang_id = unsafe { GetUserDefaultUILanguage() };
    let mapped = lang_id_to_tag(lang_id);
    if mapped.is_empty() {
        None
    } else {
        Some(mapped.to_owned())
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Win32LocaleProvider;

impl Win32LocaleProvider {
    pub const fn new() -> Self {
        Self
    }
}

impl LocaleProvider for Win32LocaleProvider {
    fn system_language_tag(&self) -> String {
        detect_windows_locale_name().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_valid_windows_locale_tag() {
        assert_eq!(lang_id_to_tag(0x0421), "id-ID");
        assert_eq!(lang_id_to_tag(0x0409), "en-US");
        let tag = Win32LocaleProvider::new().system_language_tag();
        assert!(!tag.contains('\0'));
        assert!(!tag.is_empty());
    }
}
