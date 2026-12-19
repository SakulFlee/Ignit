use anyhow::{Context, Result};
use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::CargoFeatures;
use crate::config;

/// Returns true if stdin is a terminal (interactive mode).
fn is_terminal() -> bool {
    std::io::stdin().is_terminal()
}

pub fn build(package_name: Option<&str>, release: bool, features: &CargoFeatures) -> Result<()> {
    let project_root = config::find_project_root()?;
    let android_dir = project_root.join("Android");

    let interactive = std::io::stdin().is_terminal();
    config::ensure_android_config(interactive)?;

    if !android_dir.exists() {
        println!("Android/ directory not found. Generating project first...");
        super::project::init()?;
    }

    let android_config = config::load_android_config()?;

    let (package, lib_name) = if let Some(pkg) = package_name {
        // Workspace mode: build specified package
        (pkg.to_string(), config::find_package_lib_name(pkg)?)
    } else {
        // Standalone mode: build current project
        (config::get_package_name()?, config::get_lib_name()?)
    };

    println!("Building for Android...");
    println!("  Package: {}", package);
    println!("  Library: {}", lib_name);
    println!("  Mode: {}", if release { "release" } else { "debug" });
    if !features.is_empty() {
        println!("  Cargo: {}", features.summary());
    }

    // Ensure Android SDK is configured
    super::sdk::ensure_android_sdk()?;

    // Get SDK and NDK paths for cargo-ndk
    let sdk_path =
        super::sdk::current_sdk_path().context("Android SDK path not available after setup")?;
    let ndk_version = android_config.ndk_version();
    let ndk_path = super::sdk::ndk_path(&sdk_path, ndk_version);

    // Verify NDK exists
    if !ndk_path.exists() {
        anyhow::bail!(
            "Android NDK not found at: {}\n\
             Run 'ignit build android' again to install it, or set ANDROID_NDK_HOME.",
            ndk_path.display()
        );
    }

    // Ensure Java is available (gradlew needs it)
    let java_home = crate::java::ensure_java()?;

    // Update the Android project with the correct library name and app name
    update_android_project(&android_dir, &package, &lib_name, &android_config)?;

    // Ensure keystore exists for signing release APKs
    let _keystore_path = if release {
        ensure_keystore(&android_dir, &android_config, &project_root)?
    } else {
        None
    };

    // Ensure cargo-ndk is installed
    ensure_cargo_ndk()?;

    // Ensure required Rust targets are installed
    let targets = android_config.targets();
    ensure_rust_targets(&targets)?;

    // Run cargo ndk
    let jni_libs_dir = android_dir
        .join("app")
        .join("src")
        .join("main")
        .join("jniLibs");

    // Clean previous build artifacts
    if jni_libs_dir.exists() {
        std::fs::remove_dir_all(&jni_libs_dir).context("Failed to clean previous jniLibs")?;
    }

    println!("\nRunning cargo ndk...");

    // Use to_string_lossy to handle non-UTF-8 paths on Unix
    let jni_libs_str = jni_libs_dir.to_string_lossy().to_string();
    let mut cargo_ndk_args = vec![
        "-o".to_string(),
        jni_libs_str.clone(),
        "--platform".to_string(),
        android_config.min_sdk().to_string(),
        "build".to_string(),
        "--lib".to_string(),
        "--package".to_string(),
        package.clone(),
    ];

    // Add targets from config
    for target in &targets {
        cargo_ndk_args.push("-t".to_string());
        cargo_ndk_args.push(target.clone());
    }

    if release {
        cargo_ndk_args.push("--release".to_string());
    }
    features.apply(&mut cargo_ndk_args);

    let status = Command::new("cargo")
        .arg("ndk")
        .args(&cargo_ndk_args)
        .env("ANDROID_NDK_HOME", &ndk_path)
        .current_dir(&project_root)
        .status()
        .context("Failed to run cargo ndk")?;

    if !status.success() {
        anyhow::bail!("cargo ndk build failed");
    }

    // Run gradlew
    let apk_mode = android_config.apk_mode();
    println!("\nRunning gradlew...");

    let gradlew = if cfg!(windows) {
        android_dir.join("gradlew.bat")
    } else {
        android_dir.join("gradlew")
    };

    match apk_mode {
        "single" => {
            // Build separate APKs for each architecture
            for target in &targets {
                let abi_dir = jni_libs_dir.join(target);
                if !abi_dir.exists() {
                    continue;
                }

                println!("\nBuilding APK for {}...", target);

                // Clean build for this ABI
                let build_dir = android_dir.join("app").join("build");
                if build_dir.exists() {
                    std::fs::remove_dir_all(&build_dir).ok();
                }

                // Build with split ABI
                let gradle_task = if release {
                    "assembleRelease"
                } else {
                    "assembleDebug"
                };
                let status = Command::new(&gradlew)
                    .env("JAVA_HOME", &java_home)
                    .args([gradle_task, &format!("-PtargetAbi={}", target)])
                    .current_dir(&android_dir)
                    .status()
                    .context("Failed to run gradlew")?;

                if !status.success() {
                    anyhow::bail!("gradlew build failed for {}", target);
                }
            }
        }
        "both" => {
            // Build multiarch first, then single APKs
            println!("\nBuilding multiarch APK...");
            let gradle_task = if release {
                "assembleRelease"
            } else {
                "assembleDebug"
            };
            let status = Command::new(&gradlew)
                .env("JAVA_HOME", &java_home)
                .arg(gradle_task)
                .current_dir(&android_dir)
                .status()
                .context("Failed to run gradlew")?;

            if !status.success() {
                anyhow::bail!("gradlew multiarch build failed");
            }

            // Then build single APKs
            for target in &targets {
                let abi_dir = jni_libs_dir.join(target);
                if !abi_dir.exists() {
                    continue;
                }

                println!("\nBuilding single APK for {}...", target);

                let build_dir = android_dir.join("app").join("build");
                if build_dir.exists() {
                    std::fs::remove_dir_all(&build_dir).ok();
                }

                let status = Command::new(&gradlew)
                    .env("JAVA_HOME", &java_home)
                    .args([gradle_task, &format!("-PtargetAbi={}", target)])
                    .current_dir(&android_dir)
                    .status()
                    .context("Failed to run gradlew")?;

                if !status.success() {
                    anyhow::bail!("gradlew build failed for {}", target);
                }
            }
        }
        _ => {
            // Default: multiarch (all targets in one APK)
            let gradle_task = if release {
                "assembleRelease"
            } else {
                "assembleDebug"
            };
            let status = Command::new(&gradlew)
                .env("JAVA_HOME", &java_home)
                .arg(gradle_task)
                .current_dir(&android_dir)
                .status()
                .context("Failed to run gradlew")?;

            if !status.success() {
                anyhow::bail!("gradlew build failed");
            }
        }
    }

    let apk_path = if release {
        android_dir
            .join("app")
            .join("build")
            .join("outputs")
            .join("apk")
            .join("release")
    } else {
        android_dir
            .join("app")
            .join("build")
            .join("outputs")
            .join("apk")
            .join("debug")
    };

    println!("\nBuild successful!");
    println!("APK output: {}", apk_path.display());

    Ok(())
}

/// Ensures a keystore exists for signing release APKs.
/// If no keystore is configured, prompts the user to generate a debug keystore.
/// Returns the path to the keystore file, or None if signing is skipped.
fn ensure_keystore(
    android_dir: &Path,
    config: &config::AndroidConfig,
    project_root: &Path,
) -> Result<Option<PathBuf>> {
    let keystore_path = if let Some(path) = config.keystore_path() {
        let path = PathBuf::from(path);
        if path.is_absolute() {
            path
        } else {
            android_dir.join("app").join(path)
        }
    } else {
        // No keystore configured - check if debug keystore exists
        let debug_keystore = android_dir
            .join("app")
            .join("keystore")
            .join("debug.keystore");
        if debug_keystore.exists() {
            return Ok(Some(debug_keystore));
        }

        // No keystore exists - prompt user to generate one
        if is_terminal() {
            println!("\nNo signing keystore found for release builds.");
            print!("Generate a debug keystore? [Y/n] ");
            std::io::stdout().flush()?;

            let mut input = String::new();
            std::io::stdin().read_line(&mut input)?;

            if input.trim().to_lowercase() == "n" {
                println!("\nSkipping keystore generation.");
                println!("Release APK will not be signed and cannot be installed on devices.");
                println!("To configure signing, add keystore_path to your Ignit.toml:");
                println!("  [android]");
                println!("  keystore_path = \"keystore/release.keystore\"");
                return Ok(None);
            }
        } else {
            // Non-interactive mode (CI) - auto-generate
            println!("\nNo signing keystore found. Generating debug keystore...");
        }

        // Generate the debug keystore
        generate_debug_keystore(&debug_keystore)?;

        // Update Ignit.toml to record the keystore path
        update_ignit_toml_keystore(project_root, "keystore/debug.keystore")?;

        debug_keystore
    };

    if !keystore_path.exists() {
        anyhow::bail!(
            "Keystore not found at: {}\n\
             Please check the keystore_path in your Ignit.toml",
            keystore_path.display()
        );
    }

    Ok(Some(keystore_path))
}

/// Generates a debug keystore for signing release APKs.
fn generate_debug_keystore(keystore_path: &Path) -> Result<()> {
    // Create the keystore directory if it doesn't exist
    if let Some(parent) = keystore_path.parent() {
        std::fs::create_dir_all(parent).context("Failed to create keystore directory")?;
    }

    println!("Generating debug keystore...");

    // Use keytool to generate a debug keystore
    let status = Command::new("keytool")
        .args([
            "-genkeypair",
            "-v",
            "-keystore",
            keystore_path.to_str().unwrap_or("debug.keystore"),
            "-alias",
            "androiddebugkey",
            "-keyalg",
            "RSA",
            "-keysize",
            "2048",
            "-validity",
            "10000",
            "-storepass",
            "android",
            "-keypass",
            "android",
            "-dname",
            "CN=Android Debug,O=Android,C=US",
        ])
        .status()
        .context("Failed to run keytool. Is Java installed?")?;

    if !status.success() {
        anyhow::bail!(
            "Failed to generate debug keystore.\n\
             Ensure Java keytool is available in your PATH."
        );
    }

    println!("Debug keystore generated at: {}", keystore_path.display());
    Ok(())
}

/// Updates Ignit.toml to record the keystore path.
fn update_ignit_toml_keystore(project_root: &Path, keystore_path: &str) -> Result<()> {
    let ignit_toml_path = project_root.join("Ignit.toml");
    if !ignit_toml_path.exists() {
        return Ok(());
    }

    let content = std::fs::read_to_string(&ignit_toml_path).context("Failed to read Ignit.toml")?;

    // Check if keystore_path is already configured
    if content.contains("keystore_path") {
        return Ok(());
    }

    // Add keystore_path after the [android] section
    let updated_content = if let Some(pos) = content.find("[android]") {
        // Find the end of the [android] section (next [ section or end of file)
        let section_end = content[pos..]
            .find("\n[")
            .map(|p| pos + p)
            .unwrap_or(content.len());

        // Insert keystore_path before the next section
        let before = &content[..section_end];
        let after = &content[section_end..];
        format!("{}keystore_path = \"{}\"\n{}", before, keystore_path, after)
    } else {
        // No [android] section - add it
        format!(
            "{}\n[android]\nkeystore_path = \"{}\"\n",
            content, keystore_path
        )
    };

    std::fs::write(&ignit_toml_path, updated_content).context("Failed to write Ignit.toml")?;

    println!("Updated Ignit.toml with keystore path.");
    Ok(())
}

/// Replaces the value of an existing `android:screenOrientation` attribute so
/// orientation changes from the config take effect on rebuild. Returns the
/// content unchanged if the attribute is not present.
fn set_screen_orientation_value(content: &str, screen_orientation: &str) -> String {
    const MARKER: &str = "android:screenOrientation=\"";
    match content.find(MARKER) {
        Some(start) => {
            let value_start = start + MARKER.len();
            match content[value_start..].find('"') {
                Some(len) => {
                    let value_end = value_start + len;
                    format!(
                        "{}{}{}",
                        &content[..value_start],
                        screen_orientation,
                        &content[value_end..]
                    )
                }
                None => content.to_string(),
            }
        }
        None => content.to_string(),
    }
}

fn update_android_project(
    android_dir: &Path,
    package_name: &str,
    lib_name: &str,
    config: &config::AndroidConfig,
) -> Result<()> {
    // Update AndroidManifest.xml
    let manifest_path = android_dir
        .join("app")
        .join("src")
        .join("main")
        .join("AndroidManifest.xml");

    if manifest_path.exists() {
        let content = std::fs::read_to_string(&manifest_path)
            .context("Failed to read AndroidManifest.xml")?;
        let content = content.replace("@@@LIBRARY_NAME@@@", lib_name);
        // Migrate projects generated by older CLI versions that baked in a
        // literal "placeholder" value.
        let content = content.replace("placeholder", lib_name);

        // Resolve the screen orientation. New templates carry the
        // @@@SCREEN_ORIENTATION@@@ placeholder, which is resolved on first
        // build. On later rebuilds the attribute already holds a literal
        // value, which is rewritten from the config so that changes to
        // Ignit.toml take effect. Manifests generated before this feature
        // existed (which never had the attribute or placeholder) get the
        // attribute inserted before the configChanges line.
        let screen_orientation = config.screen_orientation();
        let content = content.replace("@@@SCREEN_ORIENTATION@@@", screen_orientation);
        let content = if content.contains("android:screenOrientation=") {
            set_screen_orientation_value(&content, screen_orientation)
        } else {
            let anchor = "android:configChanges=\"orientation|keyboardHidden|screenSize\"";
            let replacement =
                format!("android:screenOrientation=\"{screen_orientation}\"\n            {anchor}");
            match content.replacen(anchor, &replacement, 1) {
                updated if updated != content => updated,
                _ => {
                    anyhow::bail!(
                        "Failed to insert android:screenOrientation into {}: \
                         expected the activity to contain {anchor}",
                        manifest_path.display()
                    )
                }
            }
        };

        std::fs::write(&manifest_path, content).context("Failed to write AndroidManifest.xml")?;
    }

    // Update strings.xml
    let strings_path = android_dir
        .join("app")
        .join("src")
        .join("main")
        .join("res")
        .join("values")
        .join("strings.xml");

    if strings_path.exists() {
        let content =
            std::fs::read_to_string(&strings_path).context("Failed to read strings.xml")?;
        let content = content.replace("@@@APP_NAME@@@", package_name);
        std::fs::write(&strings_path, content).context("Failed to write strings.xml")?;
    }

    // Update app/build.gradle
    let build_gradle_path = android_dir.join("app").join("build.gradle");
    if build_gradle_path.exists() {
        let content = std::fs::read_to_string(&build_gradle_path)
            .context("Failed to read app/build.gradle")?;
        let content = content.replace("@@@PACKAGE_NAME@@@", config.package_name());
        let content = content.replace("@@@MIN_SDK@@@", &config.min_sdk().to_string());
        let content = content.replace("@@@TARGET_SDK@@@", &config.target_sdk().to_string());

        // Update signing configuration placeholders
        let keystore_path = config
            .keystore_path()
            .map(|p| p.to_string())
            .unwrap_or_else(|| "keystore/debug.keystore".to_string());
        let content = content.replace("@@@KEYSTORE_PATH@@@", &keystore_path);
        let content = content.replace("@@@KEYSTORE_PASSWORD@@@", config.keystore_password());
        let content = content.replace("@@@KEY_ALIAS@@@", config.key_alias());
        let content = content.replace("@@@KEY_PASSWORD@@@", config.key_password());

        std::fs::write(&build_gradle_path, content).context("Failed to write app/build.gradle")?;
    }

    Ok(())
}

/// Ensure cargo-ndk is installed, auto-install if missing
fn ensure_cargo_ndk() -> Result<()> {
    // Check if cargo-ndk is already installed
    let ndk_check = Command::new("cargo").arg("ndk").arg("--version").output();

    if let Ok(output) = ndk_check
        && output.status.success()
    {
        return Ok(());
    }

    // cargo-ndk not found, attempt to install it
    println!("cargo-ndk not found. Installing...");

    let status = Command::new("cargo")
        .args(["install", "cargo-ndk"])
        .status()
        .context("Failed to run 'cargo install cargo-ndk'. Is Cargo installed?")?;

    if !status.success() {
        anyhow::bail!(
            "Failed to install cargo-ndk automatically.\n\n\
             Please install it manually:\n  \
             cargo install cargo-ndk\n\n\
             Also ensure you have the Android NDK installed and ANDROID_NDK_HOME set."
        );
    }

    println!("cargo-ndk installed successfully!");

    // Verify installation
    let verify = Command::new("cargo")
        .arg("ndk")
        .arg("--version")
        .output()
        .context("Failed to verify cargo-ndk installation")?;

    if !verify.status.success() {
        anyhow::bail!(
            "cargo-ndk installation completed but verification failed.\n\
             Please restart your terminal and try again."
        );
    }

    Ok(())
}

/// Ensure required Rust targets are installed, prompt user to install if missing.
///
/// This checks the active toolchain directly instead of assuming `rustup`, so
/// Nix/fenix toolchains that already bundle the Android standard libraries work
/// without a rustup shim on PATH.
fn ensure_rust_targets(targets: &[String]) -> Result<()> {
    let target_map = HashMap::from([
        ("arm64-v8a", "aarch64-linux-android"),
        ("armeabi-v7a", "armv7-linux-androideabi"),
        ("x86_64", "x86_64-linux-android"),
        ("x86", "i686-linux-android"),
    ]);

    let missing: Vec<String> = targets
        .iter()
        .filter_map(|abi| target_map.get(abi.as_str()).copied())
        .filter(|triple| !rust_target_installed(triple))
        .map(ToString::to_string)
        .collect();

    if missing.is_empty() {
        return Ok(());
    }

    if !rustup_available() {
        if crate::tooling::is_nixos() {
            anyhow::bail!(
                "Missing Rust targets: {}\n\
                 The active toolchain does not include them, and rustup is not available.\n\
                 Add the targets to your Rust toolchain, or build in a container that has them.",
                missing.join(", ")
            );
        }

        anyhow::bail!(
            "Missing Rust targets: {}\n\
             Install them with `rustup target add {}`, or use a toolchain that includes them.",
            missing.join(", "),
            missing.join(" ")
        );
    }

    // Ask user if they want to install missing targets
    println!("\nMissing Rust targets: {}", missing.join(", "));
    print!("Install them now? [Y/n] ");
    std::io::stdout().flush()?;

    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;

    if input.trim().to_lowercase() == "n" {
        anyhow::bail!(
            "Cannot build without required targets.\n\
             Install them with:\n  \
             rustup target add {}",
            missing.join(" ")
        );
    }

    for target in &missing {
        println!("Installing {}...", target);
        let status = Command::new("rustup")
            .args(["target", "add", target])
            .status()
            .context("Failed to run 'rustup target add'")?;

        if !status.success() {
            anyhow::bail!("Failed to install target: {}", target);
        }
    }

    println!("All targets installed successfully!");

    Ok(())
}

/// Returns true if the Rust standard library for `triple` is available to the
/// active toolchain.
fn rust_target_installed(triple: &str) -> bool {
    let Ok(output) = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", triple])
        .output()
    else {
        return false;
    };

    if !output.status.success() {
        return false;
    }

    let libdir = String::from_utf8_lossy(&output.stdout);
    let libdir = libdir.trim();
    !libdir.is_empty() && Path::new(libdir).is_dir()
}

fn rustup_available() -> bool {
    Command::new("rustup")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}
