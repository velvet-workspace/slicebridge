#[path = "../src/preferences.rs"]
mod preferences;

use preferences::{
    json_schema, load, parse, save, Locale, Preferences, PreferencesError, MAX_FILE_BYTES,
};
use std::fs;
use std::path::PathBuf;

/// Isolated scratch directory under the system temp dir, removed on drop.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("slicebridge-prefs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("preferences.json")
    }

    fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample() -> Preferences {
    Preferences {
        locale: Locale::He,
        last_open_directory: Some(PathBuf::from(r"C:\Models\Open")),
        last_save_directory: Some(PathBuf::from(r"D:\Exports")),
    }
}

#[test]
fn round_trips_saved_preferences_without_stray_files() {
    let dir = TestDir::new("round-trip");
    save(&dir.file(), &sample()).unwrap();
    assert_eq!(load(&dir.file()).unwrap(), sample());
    assert_eq!(dir.entries(), vec!["preferences.json"]);
}

#[test]
fn missing_file_loads_english_ltr_defaults_and_creates_nothing() {
    let dir = TestDir::new("defaults");
    let prefs = load(&dir.file()).unwrap();
    assert_eq!(prefs, Preferences::default());
    assert_eq!(prefs.locale, Locale::En);
    assert!(!prefs.is_rtl());
    assert!(prefs.last_open_directory.is_none());
    assert!(prefs.last_save_directory.is_none());
    assert!(dir.entries().is_empty());
}

#[test]
fn hebrew_is_rtl_and_english_is_not() {
    assert!(Locale::He.is_rtl());
    assert!(!Locale::En.is_rtl());
    let dir = TestDir::new("rtl");
    save(&dir.file(), &sample()).unwrap();
    assert!(load(&dir.file()).unwrap().is_rtl());
}

#[test]
fn minimal_v1_document_takes_defaults_for_omitted_fields() {
    assert_eq!(
        parse(r#"{"schema_version":1}"#).unwrap(),
        Preferences::default()
    );
}

#[test]
fn refuses_malformed_documents() {
    for text in [
        "",
        "not json",
        r#"["schema_version",1]"#,
        r#"{"locale":"en"}"#,
        r#"{"schema_version":"1"}"#,
        r#"{"schema_version":1,"locale":"fr"}"#,
        r#"{"schema_version":1,"theme":"dark"}"#,
    ] {
        assert!(
            matches!(parse(text), Err(PreferencesError::Malformed(_))),
            "{text}"
        );
    }
}

#[test]
fn refuses_newer_and_older_schema_versions() {
    assert!(matches!(
        parse(r#"{"schema_version":2,"locale":"en","theme":"dark"}"#),
        Err(PreferencesError::UnsupportedVersion(2))
    ));
    assert!(matches!(
        parse(r#"{"schema_version":0,"locale":"en"}"#),
        Err(PreferencesError::UnsupportedVersion(0))
    ));
}

#[test]
fn malformed_existing_file_is_not_read_as_defaults_or_overwritten() {
    let dir = TestDir::new("malformed");
    let original = r#"{"schema_version":1,"locale":"fr"}"#;
    fs::write(dir.file(), original).unwrap();
    assert!(matches!(
        load(&dir.file()),
        Err(PreferencesError::Malformed(_))
    ));
    assert!(matches!(
        save(&dir.file(), &sample()),
        Err(PreferencesError::Malformed(_))
    ));
    assert_eq!(fs::read_to_string(dir.file()).unwrap(), original);
    assert_eq!(dir.entries(), vec!["preferences.json"]);
}

#[test]
fn newer_schema_file_is_left_byte_for_byte_unchanged() {
    let dir = TestDir::new("newer");
    let original = br#"{"schema_version":2,"locale":"en","layout":{"panes":3}}"#;
    fs::write(dir.file(), original).unwrap();
    assert!(matches!(
        load(&dir.file()),
        Err(PreferencesError::UnsupportedVersion(2))
    ));
    assert!(matches!(
        save(&dir.file(), &sample()),
        Err(PreferencesError::UnsupportedVersion(2))
    ));
    assert_eq!(fs::read(dir.file()).unwrap(), original);
    assert_eq!(dir.entries(), vec!["preferences.json"]);
}

#[test]
fn valid_file_is_replaced_and_reads_back() {
    let dir = TestDir::new("replace");
    save(&dir.file(), &Preferences::default()).unwrap();
    save(&dir.file(), &sample()).unwrap();
    assert_eq!(load(&dir.file()).unwrap(), sample());
    assert_eq!(dir.entries(), vec!["preferences.json"]);
}

#[test]
fn oversized_file_is_refused() {
    let dir = TestDir::new("oversized");
    fs::write(dir.file(), vec![b' '; MAX_FILE_BYTES as usize + 1]).unwrap();
    assert!(matches!(
        load(&dir.file()),
        Err(PreferencesError::TooLarge { .. })
    ));
}

#[test]
fn unreadable_target_fails_without_creating_temp_files() {
    let dir = TestDir::new("unreadable");
    // A directory where the preferences file should be.
    fs::create_dir(dir.file()).unwrap();
    assert!(matches!(
        save(&dir.file(), &sample()),
        Err(PreferencesError::Io { .. })
    ));
    assert_eq!(dir.entries(), vec!["preferences.json"]);
}

#[cfg(windows)]
#[test]
fn failed_replace_keeps_original_and_removes_temp_file() {
    let dir = TestDir::new("failed-replace");
    save(&dir.file(), &Preferences::default()).unwrap();
    let original = fs::read(dir.file()).unwrap();

    // A read-only destination makes the rename fail on Windows.
    let mut perms = fs::metadata(dir.file()).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(dir.file(), perms.clone()).unwrap();
    let result = save(&dir.file(), &sample());
    perms.set_readonly(false);
    fs::set_permissions(dir.file(), perms).unwrap();

    assert!(matches!(result, Err(PreferencesError::Io { .. })));
    assert_eq!(fs::read(dir.file()).unwrap(), original);
    assert_eq!(dir.entries(), vec!["preferences.json"]);
}

#[test]
fn schema_describes_v1_fields() {
    let schema = serde_json::to_string(&json_schema()).unwrap();
    for field in [
        "schema_version",
        "locale",
        "last_open_directory",
        "last_save_directory",
    ] {
        assert!(schema.contains(field), "{field}");
    }
}

#[test]
fn oversized_input_and_saved_value_are_refused_before_replacing_existing_file() {
    let dir = TestDir::new("oversized-output");
    save(&dir.file(), &Preferences::default()).unwrap();
    let original = fs::read(dir.file()).unwrap();
    let oversized = Preferences {
        last_open_directory: Some(PathBuf::from("a".repeat(MAX_FILE_BYTES as usize))),
        ..Preferences::default()
    };
    assert!(matches!(
        save(&dir.file(), &oversized),
        Err(PreferencesError::TooLarge { .. })
    ));
    assert_eq!(fs::read(dir.file()).unwrap(), original);
    assert_eq!(dir.entries(), vec!["preferences.json"]);
    assert!(matches!(
        parse(&" ".repeat(MAX_FILE_BYTES as usize + 1)),
        Err(PreferencesError::TooLarge { .. })
    ));
}

#[cfg(windows)]
#[test]
fn maximum_length_preferences_name_can_be_saved_and_replaced() {
    let dir = TestDir::new("long-name");
    let name = format!("{}.json", "a".repeat(250));
    let path = dir.0.join(&name);
    save(&path, &Preferences::default()).unwrap();
    save(&path, &sample()).unwrap();
    assert_eq!(load(&path).unwrap(), sample());
    assert_eq!(dir.entries(), vec![name]);
}
