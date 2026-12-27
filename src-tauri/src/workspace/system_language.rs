//! macOS draws some of our interface itself: the page's context menu, file dialogs and spelling panels.
//! It picks their language once per launch, from the languages in Info.plist and this preference.
use core_foundation::{array::CFArray, base::TCFType, string::CFString};
use core_foundation_sys::preferences::{
    CFPreferencesSetAppValue, kCFPreferencesCurrentApplication,
};
use std::io::Read;

fn system_code(language: &str) -> Option<&'static str> {
    Some(match language {
        "zh-cn" => "zh-Hans",
        "zh-tw" => "zh-Hant",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        "fr" => "fr",
        "de" => "de",
        _ => return None,
    })
}

/// Only an explicit choice counts. Without one the app follows macOS, including its per-app language.
fn chosen(preferences: impl Read) -> Option<&'static str> {
    let saved: serde_json::Value = serde_json::from_reader(preferences.take(64 * 1024)).ok()?;
    system_code(saved["language"].as_str()?)
}

/// Call before the first window or menu exists. This only reads the file; its owner validates and writes it.
pub fn apply() {
    let Some(code) = std::env::home_dir()
        .and_then(|home| std::fs::File::open(home.join(".zonecode/preferences.json")).ok())
        .and_then(chosen)
    else {
        return;
    };
    let key = CFString::from_static_string("AppleLanguages");
    let value = CFArray::from_CFTypes(&[CFString::from_static_string(code)]);
    // SAFETY: both objects outlive the call, and the preference system keeps its own reference.
    unsafe {
        CFPreferencesSetAppValue(
            key.as_concrete_TypeRef(),
            value.as_CFTypeRef(),
            kCFPreferencesCurrentApplication,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_only_an_explicit_supported_language() {
        let pick = |text: &str| chosen(text.as_bytes());
        assert_eq!(pick(r#"{"language":"zh-cn"}"#), Some("zh-Hans"));
        assert_eq!(pick(r#"{"language":"zh-tw"}"#), Some("zh-Hant"));
        for none in [
            "{}",
            r#"{"language":null}"#,
            r#"{"language":"xx"}"#,
            "broken",
        ] {
            assert_eq!(pick(none), None);
        }
        // Every language of the app is declared in the bundle, or macOS would ignore it.
        let plist = include_str!("../../Info.plist");
        for language in ["zh-cn", "zh-tw", "en", "ja", "ko", "fr", "de"] {
            let code = system_code(language).unwrap();
            assert!(plist.contains(&format!("    <string>{code}</string>")));
        }
    }
}
