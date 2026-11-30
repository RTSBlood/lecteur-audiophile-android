//! Internationalization of the texts produced by the core (error messages,
//! signal-path inspector, smart playlist titles…).
//!
//! Each language has its own folder under `core/i18n/<code>/core.txt`
//! (`key = value` lines, `#` for comments, `{0}`, `{1}`… for arguments).
//! The Android app passes the system language at startup
//! (`set_core_language`); English is the default and the fallback for any
//! missing key or unsupported language.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En = 0,
    Fr = 1,
    Es = 2,
}

const SOURCES: [&str; 3] = [
    include_str!("../i18n/en/core.txt"),
    include_str!("../i18n/fr/core.txt"),
    include_str!("../i18n/es/core.txt"),
];

static LANG: AtomicU8 = AtomicU8::new(Lang::En as u8);
static TABLES: OnceLock<Vec<HashMap<&'static str, &'static str>>> = OnceLock::new();

fn tables() -> &'static [HashMap<&'static str, &'static str>] {
    TABLES.get_or_init(|| {
        SOURCES
            .iter()
            .map(|src| {
                src.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .filter_map(|l| l.split_once('='))
                    .map(|(k, v)| (k.trim(), v.trim()))
                    .collect()
            })
            .collect()
    })
}

/// Selects the language from a BCP 47 / ISO 639 code (`"fr"`, `"es-ES"`…).
/// Any unsupported language falls back to English.
pub fn set_language(code: &str) {
    let primary = code.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    let lang = match primary.as_str() {
        "fr" => Lang::Fr,
        "es" => Lang::Es,
        _ => Lang::En,
    };
    LANG.store(lang as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Fr,
        2 => Lang::Es,
        _ => Lang::En,
    }
}

/// Text for `key` in the current language (English if missing there).
pub fn t(key: &'static str) -> &'static str {
    let tabs = tables();
    tabs[lang() as usize]
        .get(key)
        .or_else(|| tabs[Lang::En as usize].get(key))
        .copied()
        .unwrap_or(key)
}

/// Same as `t`, with `{0}`, `{1}`… replaced by `args`.
pub fn tf(key: &'static str, args: &[&dyn Display]) -> String {
    let mut s = t(key).to_string();
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), &a.to_string());
    }
    s
}

/// Text for `key` in every supported language (to recognize a label that
/// may have been produced before a language change).
pub fn all(key: &'static str) -> impl Iterator<Item = &'static str> {
    tables().iter().filter_map(move |t| t.get(key).copied())
}

/// Applies the decimal separator of the current language to a number
/// formatted with a dot (`"44.1"` → `"44,1"` in French and Spanish).
pub fn dec(s: String) -> String {
    match lang() {
        Lang::En => s,
        _ => s.replace('.', ","),
    }
}

/// Exposed to Kotlin: language of the texts produced by the core.
#[uniffi::export]
pub fn set_core_language(code: String) {
    set_language(&code);
}
