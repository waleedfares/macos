use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE,
};

use crate::config::{
    DEFAULT_DISPLAY_MODE, DEFAULT_DURATION_MS, DEFAULT_OPACITY, DEFAULT_SOLVE_HOTKEY,
    DEFAULT_TEXT_COLOR, DEFAULT_TOGGLE_HOTKEY,
};

const REG_SUBKEY: &str = "Software\\QuestionSolver";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    pub vk: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl HotkeySpec {
    pub fn matches(&self, vk: u32, ctrl: bool, alt: bool, shift: bool) -> bool {
        self.vk == vk && self.ctrl == ctrl && self.alt == alt && self.shift == shift
    }

    pub fn format(&self) -> String {
        if self.vk == 0xBF && self.shift && !self.ctrl && !self.alt {
            return "?".to_string();
        }
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        parts.push(vk_to_name(self.vk));
        parts.join("+")
    }

    pub fn parse(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed == "?" {
            return Some(Self {
                vk: 0xBF,
                ctrl: false,
                alt: false,
                shift: true,
            });
        }

        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut vk: Option<u32> = None;

        for part in trimmed.split('+') {
            let p = part.trim();
            if p.eq_ignore_ascii_case("ctrl") || p.eq_ignore_ascii_case("control") {
                ctrl = true;
            } else if p.eq_ignore_ascii_case("alt") {
                alt = true;
            } else if p.eq_ignore_ascii_case("shift") {
                shift = true;
            } else {
                vk = name_to_vk(p);
            }
        }

        vk.map(|v| Self {
            vk: v,
            ctrl,
            alt,
            shift,
        })
    }
}

fn vk_to_name(vk: u32) -> String {
    match vk {
        0x41..=0x5A | 0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        0x20 => "Space".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0xC0 => "`".to_string(),
        0xBD => "-".to_string(),
        0xBB => "=".to_string(),
        0xDB => "[".to_string(),
        0xDD => "]".to_string(),
        0xDC => "\\".to_string(),
        0xBA => ";".to_string(),
        0xDE => "'".to_string(),
        0xBC => ",".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        _ => format!("VK_{vk:02X}"),
    }
}

fn name_to_vk(name: &str) -> Option<u32> {
    let up = name.trim().to_ascii_uppercase();
    if up.len() == 1 {
        let ch = up.chars().next()?;
        if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
            return Some(ch as u32);
        }
    }
    if let Some(rest) = up.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Some(0x6F + n);
            }
        }
    }
    if let Some(hex) = up.strip_prefix("VK_") {
        if let Ok(code) = u32::from_str_radix(hex, 16) {
            return Some(code);
        }
    }
    match up.as_str() {
        "SPACE" => Some(0x20),
        "TAB" => Some(0x09),
        "ENTER" => Some(0x0D),
        "`" => Some(0xC0),
        "-" => Some(0xBD),
        "=" => Some(0xBB),
        "[" => Some(0xDB),
        "]" => Some(0xDD),
        "\\" => Some(0xDC),
        ";" => Some(0xBA),
        "'" => Some(0xDE),
        "," => Some(0xBC),
        "." => Some(0xBE),
        "/" => Some(0xBF),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppSettings {
    pub display_mode: String,
    pub opacity: f32,
    pub duration_ms: u64,
    pub text_color: String,
    pub solve_hotkey: String,
    pub toggle_hotkey: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            display_mode: DEFAULT_DISPLAY_MODE.to_string(),
            opacity: DEFAULT_OPACITY,
            duration_ms: DEFAULT_DURATION_MS,
            text_color: DEFAULT_TEXT_COLOR.to_string(),
            solve_hotkey: DEFAULT_SOLVE_HOTKEY.to_string(),
            toggle_hotkey: DEFAULT_TOGGLE_HOTKEY.to_string(),
        }
    }
}

impl AppSettings {
    pub fn normalized(mut self) -> Self {
        if self.display_mode != "auto" && self.display_mode != "reveal" {
            self.display_mode = DEFAULT_DISPLAY_MODE.to_string();
        }
        self.opacity = self.opacity.clamp(0.12, 0.95);
        self.duration_ms = self.duration_ms.clamp(800, 10000);
        if self.text_color != "black" && self.text_color != "white" {
            self.text_color = DEFAULT_TEXT_COLOR.to_string();
        }
        if HotkeySpec::parse(&self.solve_hotkey).is_none() {
            self.solve_hotkey = DEFAULT_SOLVE_HOTKEY.to_string();
        }
        if HotkeySpec::parse(&self.toggle_hotkey).is_none() {
            self.toggle_hotkey = DEFAULT_TOGGLE_HOTKEY.to_string();
        }
        self
    }

    pub fn solve_spec(&self) -> HotkeySpec {
        HotkeySpec::parse(&self.solve_hotkey)
            .unwrap_or_else(|| HotkeySpec::parse(DEFAULT_SOLVE_HOTKEY).unwrap())
    }

    pub fn toggle_spec(&self) -> HotkeySpec {
        HotkeySpec::parse(&self.toggle_hotkey)
            .unwrap_or_else(|| HotkeySpec::parse(DEFAULT_TOGGLE_HOTKEY).unwrap())
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn read_reg_string(hkey: HKEY, name: &str) -> Option<String> {
    let wname = to_wide(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut size = 0u32;
    unsafe {
        if RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut ty),
            None,
            Some(&mut size),
        ) != ERROR_SUCCESS
            || ty != REG_SZ
            || size < 2
        {
            return None;
        }
        let mut buf = vec![0u16; (size as usize + 1) / 2];
        if RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

fn read_reg_dword(hkey: HKEY, name: &str) -> Option<u32> {
    let wname = to_wide(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    unsafe {
        if RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut ty),
            Some((&mut val as *mut u32).cast()),
            Some(&mut size),
        ) == ERROR_SUCCESS
            && ty == REG_DWORD
        {
            Some(val)
        } else {
            None
        }
    }
}

fn write_reg_string(hkey: HKEY, name: &str, value: &str) {
    let wname = to_wide(name);
    let wval = to_wide(value);
    let bytes = unsafe {
        std::slice::from_raw_parts(wval.as_ptr().cast::<u8>(), wval.len() * 2)
    };
    unsafe {
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), 0, REG_SZ, Some(bytes));
    }
}

fn write_reg_dword(hkey: HKEY, name: &str, value: u32) {
    let wname = to_wide(name);
    let bytes = value.to_le_bytes();
    unsafe {
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), 0, REG_DWORD, Some(&bytes));
    }
}

pub fn load_settings_from_subkey(subkey: &str) -> AppSettings {
    let wsubkey = to_wide(subkey);
    let mut hkey = HKEY::default();
    let mut out = AppSettings::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsubkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        ) == ERROR_SUCCESS
        {
            if let Some(v) = read_reg_string(hkey, "DisplayMode") {
                out.display_mode = v;
            }
            if let Some(pct) = read_reg_dword(hkey, "Opacity") {
                out.opacity = pct as f32 / 100.0;
            }
            if let Some(v) = read_reg_string(hkey, "TextColor") {
                out.text_color = v;
            }
            if let Some(v) = read_reg_string(hkey, "SolveHotkey") {
                out.solve_hotkey = v;
            }
            if let Some(v) = read_reg_string(hkey, "ToggleHotkey") {
                out.toggle_hotkey = v;
            }
            let _ = RegCloseKey(hkey);
        }
    }
    out.normalized()
}

pub fn save_settings_to_subkey(settings: &AppSettings, subkey: &str) -> AppSettings {
    let clean = settings.clone().normalized();
    let wsubkey = to_wide(subkey);
    let mut hkey = HKEY::default();
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsubkey.as_ptr()),
            0,
            PCWSTR(null_mut()),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        ) == ERROR_SUCCESS
        {
            write_reg_string(hkey, "DisplayMode", &clean.display_mode);
            let pct = (clean.opacity * 100.0).round() as u32;
            write_reg_dword(hkey, "Opacity", pct);
            write_reg_string(hkey, "TextColor", &clean.text_color);
            write_reg_string(hkey, "SolveHotkey", &clean.solve_hotkey);
            write_reg_string(hkey, "ToggleHotkey", &clean.toggle_hotkey);
            let _ = RegCloseKey(hkey);
        }
    }
    clean
}

pub fn load_settings() -> AppSettings {
    load_settings_from_subkey(REG_SUBKEY)
}

pub fn save_settings(settings: &AppSettings) -> AppSettings {
    save_settings_to_subkey(settings, REG_SUBKEY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn hotkey_spec_parse_and_format() {
        let q = HotkeySpec::parse("?").unwrap();
        assert_eq!(q.vk, 0xBF);
        assert!(q.shift);
        assert_eq!(q.format(), "?");

        let r = HotkeySpec::parse("R").unwrap();
        assert_eq!(r.vk, 0x52);
        assert!(!r.shift);
        assert_eq!(r.format(), "R");

        let combo = HotkeySpec::parse("Ctrl+Shift+S").unwrap();
        assert!(combo.ctrl && combo.shift && !combo.alt);
        assert_eq!(combo.vk, 0x53);
        assert_eq!(combo.format(), "Ctrl+Shift+S");
    }

    #[test]
    fn registry_roundtrip_and_default_fallback() {
        let test_key = "Software\\QuestionSolver_UnitTest";
        let wkey = to_wide(test_key);
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wkey.as_ptr()));
        }

        let def = load_settings_from_subkey(test_key);
        assert_eq!(def, AppSettings::default());
        assert_eq!(def.text_color, "black");
        assert_eq!(def.solve_hotkey, "?");
        assert_eq!(def.toggle_hotkey, "R");

        let saved = save_settings_to_subkey(
            &AppSettings {
                display_mode: "reveal".to_string(),
                opacity: 0.70,
                duration_ms: 2500,
                text_color: "white".to_string(),
                solve_hotkey: "Ctrl+Shift+S".to_string(),
                toggle_hotkey: "F8".to_string(),
            },
            test_key,
        );
        let loaded = load_settings_from_subkey(test_key);
        assert_eq!(loaded, saved);

        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wkey.as_ptr()));
        }
    }
}
