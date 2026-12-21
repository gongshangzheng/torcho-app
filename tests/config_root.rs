use std::process::Command;

#[test]
fn config_root_uses_only_torcho_app_config_dir() {
    let root = std::env::temp_dir().join(format!(
        "torcho-config-root-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
    ));
    let torcho_home = root.join("torcho-home");
    let herdr_config = root.join("herdr-config");
    let herdr_home = root.join("herdr-home");
    let output = Command::new(env!("CARGO_BIN_EXE_torcho-app"))
        .arg("status")
        .env("TORCHO_APP_CONFIG_DIR", &torcho_home)
        .env("HERDR_APP_CONFIG_DIR", &herdr_config)
        .env("HERDR_APP_HOME", &herdr_home)
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();
    assert!(!output.status.success(), "status without a window must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(&torcho_home.join("torcho-app.sock").display().to_string()), "{stderr}");
    assert!(!stderr.contains(&herdr_config.display().to_string()), "{stderr}");
    assert!(!stderr.contains(&herdr_home.display().to_string()), "{stderr}");
    assert!(!torcho_home.exists() && !herdr_config.exists() && !herdr_home.exists());
}

#[cfg(unix)]
#[test]
fn default_config_root_is_home_dot_config_torcho_app() {
    let root = std::env::temp_dir().join(format!("torcho-config-default-{}", std::process::id()));
    let home = root.join("home");
    let output = Command::new(env!("CARGO_BIN_EXE_torcho-app"))
        .arg("status")
        .env_remove("TORCHO_APP_CONFIG_DIR")
        .env_remove("HERDR_APP_CONFIG_DIR")
        .env_remove("HERDR_APP_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(!output.status.success(), "status without a window must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(&home.join(".config/torcho-app/torcho-app.sock").display().to_string()), "{stderr}");
    assert!(!home.exists());
}

#[test]
fn version_names_torcho_app() {
    let output = Command::new(env!("CARGO_BIN_EXE_torcho-app")).arg("--version").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("torcho-app "), "{stdout}");
}
