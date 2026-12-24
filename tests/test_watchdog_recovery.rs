use std::fs;
use std::time::Duration;
use winengine_core::watchdog::{run_with_watchdog, WatchdogState};

#[test]
fn task_4_watchdog_kills_timeout_and_cleans_artifacts() {
    let tmp = std::env::temp_dir().join("winengine_watchdog_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let artifact = tmp.join("build.tmp.o");
    fs::write(&artifact, "temp").unwrap();

    #[cfg(unix)]
    let (prog, args) = ("sleep", vec!["5"]);
    #[cfg(windows)]
    let (prog, args) = ("ping", vec!["-n", "6", "127.0.0.1"]);

    let report = run_with_watchdog(
        prog,
        &args,
        &tmp,
        "rust",
        Duration::from_millis(120),
        &["build.tmp.o"],
    );

    assert_eq!(report.state, WatchdogState::TIMED_OUT);
    assert!(!artifact.exists());
    assert!(report.cleaned_artifacts.contains(&"build.tmp.o".to_string()));

    let _ = fs::remove_dir_all(&tmp);
}
