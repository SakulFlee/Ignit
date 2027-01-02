use anyhow::{Result, bail};

/// Validates a project folder/display name and returns it without outer whitespace.
pub(crate) fn validate_project_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        bail!("Project name must not be empty");
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains(['/', '\\']) {
        bail!("Project name must not contain path separators");
    }
    if trimmed.chars().any(char::is_control) {
        bail!("Project name must not contain control characters");
    }
    if !trimmed.chars().any(|ch| ch.is_ascii_alphanumeric()) {
        bail!("Project name must contain at least one ASCII letter or digit");
    }
    Ok(trimmed.to_string())
}

/// Derives a valid Cargo package name while preserving already-valid characters.
///
/// Spaces and other unsupported characters become a single `-` separator.
pub(crate) fn cargo_package_name(project_name: &str) -> String {
    let mut result = String::new();
    let mut pending_separator = false;
    for ch in project_name.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if pending_separator && !result.is_empty() {
                result.push('-');
            }
            pending_separator = false;
            result.push(ch);
        } else if ch == '-' {
            if !result.is_empty() && !result.ends_with('-') {
                result.push('-');
            }
        } else if !result.is_empty() {
            pending_separator = true;
        }
    }
    result.trim_end_matches('-').to_string()
}

/// Derives the default project folder name from the project name.
///
/// The folder is a lowercase, separator-safe slug; callers that need a
/// different location can pass `--project-path` or edit the launcher field.
pub(crate) fn project_folder_name(project_name: &str) -> String {
    cargo_package_name(project_name).to_ascii_lowercase()
}

/// Derives the Rust crate/lib identifier from a Cargo package name.
pub(crate) fn lib_name(cargo_name: &str) -> String {
    let mut result: String = cargo_name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if result.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        result.insert(0, '_');
    }
    result
}

/// Derives the desktop binary name from a Cargo package name.
pub(crate) fn bin_name(cargo_name: &str) -> String {
    format!("{cargo_name}_desktop")
}

/// Derives the default Android package and iOS bundle identifier from a Cargo package name.
pub(crate) fn platform_package_name(cargo_name: &str) -> String {
    let mut identifier = String::new();
    for ch in cargo_name.chars() {
        if ch.is_ascii_alphanumeric() {
            identifier.push(ch.to_ascii_lowercase());
        } else {
            identifier.push('_');
        }
    }
    if identifier.is_empty()
        || !identifier
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
    {
        identifier.insert_str(0, "ignit_");
    }
    format!("com.example.{identifier}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_trims_project_names() {
        assert_eq!(validate_project_name("  My Game  ").unwrap(), "My Game");
        assert!(validate_project_name("").is_err());
        assert!(validate_project_name("   ").is_err());
        assert!(validate_project_name(".").is_err());
        assert!(validate_project_name("..").is_err());
        assert!(validate_project_name("bad/name").is_err());
        assert!(validate_project_name("bad\\name").is_err());
        assert!(validate_project_name("bad\nname").is_err());
        assert!(validate_project_name("!!!").is_err());
    }

    #[test]
    fn derives_cargo_identifiers_from_names_with_spaces() {
        assert_eq!(cargo_package_name("My Game"), "My-Game");
        assert_eq!(cargo_package_name("My   Game"), "My-Game");
        assert_eq!(cargo_package_name("My Game!"), "My-Game");
        assert_eq!(cargo_package_name("my-game"), "my-game");
        assert_eq!(cargo_package_name("my_game"), "my_game");

        assert_eq!(project_folder_name("My Game"), "my-game");
        assert_eq!(project_folder_name("My   Game!"), "my-game");
        assert_eq!(project_folder_name("my-game"), "my-game");
        assert_eq!(project_folder_name("My_Game"), "my_game");

        assert_eq!(lib_name("My-Game"), "my_game");
        assert_eq!(lib_name("my-game"), "my_game");
        assert_eq!(lib_name("123-Game"), "_123_game");
        assert_eq!(bin_name("My-Game"), "My-Game_desktop");
    }

    #[test]
    fn derives_platform_package_identifiers() {
        assert_eq!(platform_package_name("demo"), "com.example.demo");
        assert_eq!(platform_package_name("my-game"), "com.example.my_game");
        assert_eq!(platform_package_name("My-Game"), "com.example.my_game");
        assert_eq!(
            platform_package_name("123-Game"),
            "com.example.ignit_123_game"
        );
    }
}
