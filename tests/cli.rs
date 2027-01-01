//! Real profile files stay in temporary homes. Device operations use demo mode.
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

fn cli(args: &[&str], code: i32) -> Value {
    demo("--demo", args, code)
}

fn demo(mode: &str, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_dap"))
        .args([mode, "--json"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn version_includes_package_version_and_os() {
    let output = Command::new(env!("CARGO_BIN_EXE_dap"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        format!(
            "daplink-switch {} ({})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS
        )
    );
}

#[test]
fn help_matches_each_command() {
    let help = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_dap"))
            .args(args)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty());
        assert!(!out.stdout.contains(&0x1b));
        String::from_utf8(out.stdout).unwrap()
    };
    let root = help(&["--help"]);
    assert!(root.contains("DAPLink Switch") && root.contains("--color"));
    assert_eq!(root.contains("unmount"), cfg!(target_os = "linux"));
    #[cfg(target_os = "linux")]
    {
        let mount = help(&["mount", "--help"]);
        assert!(mount.contains("--no-auto-unmount") && mount.contains("残留"));
        let unmount = help(&["unmount", "--help"]);
        assert!(unmount.contains("残留") && !unmount.contains("--no-auto-unmount"));
    }
    let set = help(&["set", "--help"]);
    assert!(set.contains("<ID>") && set.contains("--expect-rate") && set.contains("--busid"));
    assert!(set.contains("master") && set.contains("usb") && set.contains("slave"));
    assert!(set.contains("写入并校验成功后"));
    assert!(set.contains("配套固件") && set.contains("手动插拔"));
    let undo = help(&["help", "undo"]);
    assert!(undo.contains("--expect"));
    for write in [set, undo] {
        assert_eq!(write.contains("--no-auto-mount"), cfg!(target_os = "linux"));
        #[cfg(target_os = "linux")]
        assert!(
            write.contains("按需挂载") && write.contains("已有挂载") && write.contains("重启前")
        );
    }
    let tui = help(&["tui", "--help"]);
    assert!(tui.contains("烧录器主机") && tui.contains("只有一台时自动选中"));
    assert_eq!(tui.contains("--no-auto-mount"), cfg!(target_os = "linux"));
    assert_eq!(root.contains("--no-auto-mount"), cfg!(target_os = "linux"));
    assert!(!help(&["status", "-h"]).contains("--no-auto-mount"));
    assert!(!help(&["status", "-h"]).contains("--expect"));
    assert!(!help(&["tui", "-h"]).contains("--json"));
    let config = help(&["config", "--help"]);
    assert!(config.contains("--json") && !config.contains("--demo") && !config.contains("--vid"));
    let sync = help(&["sync", "--help"]);
    assert!(sync.contains("--stdin") && !sync.contains("--paste"));
}

#[test]
fn debug_options_are_absent_from_help_and_typo_suggestions() {
    for command in [
        None,
        Some("tui"),
        Some("status"),
        Some("list"),
        Some("set"),
        Some("undo"),
    ] {
        for arg in ["-h", "--help", "--dem", "--dem-multi"] {
            let output = Command::new(env!("CARGO_BIN_EXE_dap"))
                .args(command)
                .arg(arg)
                .env("NO_COLOR", "1")
                .output()
                .unwrap();
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(!text.contains("--demo") && !text.contains("演示"), "{text}");
        }
    }
    for (typo, expected) in [("--dem", None), ("--seria", Some("--serial"))] {
        let out = Command::new(env!("CARGO_BIN_EXE_dap"))
            .args(["status", typo, "--json"])
            .output()
            .unwrap();
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        let message = json["Message"].as_str().unwrap();
        assert!(!message.contains("--demo"), "{message}");
        if let Some(flag) = expected {
            assert!(message.contains(flag), "{message}");
        }
    }
}

#[test]
fn terminal_color_controls_apply_to_help_status_and_errors() {
    for (args, code) in [
        (&["--help"][..], 0),
        (&["--demo-multi", "status"], 0),
        (&["--demo", "set", "central"], 0),
        (&["--demo", "set"], 2),
        (&["--demo", "set", "missing"], 2),
    ] {
        for (color, styled) in [("auto", false), ("never", false), ("always", true)] {
            let out = Command::new(env!("CARGO_BIN_EXE_dap"))
                .env_remove("CLICOLOR_FORCE")
                .env_remove("NO_COLOR")
                .args(["--color", color])
                .args(args)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(code));
            let bytes = if code == 0 { &out.stdout } else { &out.stderr };
            assert!(!bytes.is_empty());
            assert_eq!(bytes.contains(&0x1b), styled, "{args:?} {color}");
        }
    }
}

#[test]
fn json_stays_plain_even_for_clap_errors_and_forced_color() {
    for (args, code) in [
        (&["--demo", "status"][..], 0),
        (&["--demo", "set"], 2),
        (&["--invalid"], 2),
        (&["--demo", "undo"], 2),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_dap"))
            .arg("--color=always")
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code));
        assert!(out.stderr.is_empty());
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["Ok"], code == 0);
        assert!(!reply["Message"].as_str().unwrap().contains('\x1b'));
    }
}

#[test]
fn options_on_both_sides_never_override_a_selector_or_precondition() {
    let out = demo(
        "--demo-multi",
        &[
            "-s0000DEAD",
            "--expect-rate=500K",
            "set",
            "trident",
            "--busid=1-2",
        ],
        0,
    );
    assert_eq!(out["State"]["Devices"][0]["BusId"], "1-2");
    assert_eq!(out["Changed"], true);
    for args in [
        &["--busid=1-2", "set", "central", "--busid=1-1"][..],
        &["-s0000DEAD", "list", "--serial=0000dead"],
        &["--expect=00000000", "set", "tele", "--expect=1af12ab4"],
        &["--expect-rate=1M", "set", "tele", "--expect-rate=2M"],
        &["--demo-multi", "status"],
        &["status", "--demo-multi"],
        &["status", "--demo"],
        &["--color=invalid", "status"],
    ] {
        assert_eq!(cli(args, 2)["Ok"], false, "{args:?}");
    }
    assert_eq!(cli(&["list"], 0)["Ok"], true);
    assert_eq!(cli(&[], 0)["Ok"], true);
}

#[test]
fn config_prints_the_path_creates_a_template_and_never_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("测试 用户");
    let path = home.join(".daplink-switch").join("config.toml");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dap"));
    cmd.env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home)
        .env("WSL_INTEROP", "/run/WSL/test")
        .arg("config");
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let dir = path.parent().unwrap();
    for name in [
        "config.toml",
        "profiles",
        "profiles/local.toml",
        "profiles/shared.toml",
        "profiles/backups",
        "backups",
    ] {
        let expected: std::path::PathBuf = dir.join(name).components().collect();
        assert!(text.contains(expected.to_str().unwrap()), "{text}");
    }
    assert!(text.contains("尚未同步") && text.contains("trident-rm/DAPLink-Switch#1"));
    assert!(std::fs::read_to_string(dir.join("profiles/local.toml"))
        .unwrap()
        .contains("# [[profiles]]"));
    assert!(!dir.join("profiles/shared.toml").exists());
    let reply: Value = serde_json::from_slice(&cmd.arg("--json").output().unwrap().stdout).unwrap();
    assert_eq!(reply["Path"], path.to_str().unwrap());
    assert_eq!(reply["Changed"], false);
    assert_eq!(reply["SharedCount"], 0);
    std::fs::write(&path, "invalid TOML").unwrap();
    let out = cmd.output().unwrap();
    assert!(!out.status.success());
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(reply["Message"].as_str().unwrap().contains("config.toml"));
    assert_eq!(reply["Path"], path.to_str().unwrap());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "invalid TOML");
}

#[test]
fn set_uses_profile_id_only() {
    for (id, address) in [
        ("trident", "1af12ab4"),
        ("central", "375f0497"),
        ("tele", "1af12ab7"),
    ] {
        let out = cli(&["set", id], 0);
        let d = &out["State"]["Devices"][0];
        assert_eq!(d["Address"], address);
        assert_eq!(d["Mode"], "master");
        assert!(!out["Message"].as_str().unwrap().contains("重新插拔"));
        assert!(d.get("ProfileId").is_none());
        assert_eq!(d["ProfileMatches"][0]["Id"], id);
        assert_eq!(d["Rate"], "2M");
        assert!(d.get("Id").is_none() && d.get("UndoId").is_none());
        assert_eq!(out["Changed"], id != "trident");
        assert_eq!(out["ReplugRequired"], false);
        assert_eq!(out["RadioVerified"], false);
        if id != "trident" {
            assert_eq!(d["UndoAddress"], "1af12ab4");
            assert_eq!(d["UndoRate"], "2M");
            assert_eq!(d["UndoMode"], "master");
        } else {
            assert!(d["UndoMode"].is_null());
        }
    }
    let state = cli(&["status"], 0);
    assert_eq!(
        state["State"]["Profiles"][0],
        serde_json::json!({
            "Id":"trident","Name":"Trident","Description":"","Address":"1af12ab4","Rate":"2M","Source":"shared","Index":1
        })
    );
}

#[test]
fn same_serial_select_by_bus_and_change_mode_and_rate() {
    let run = |args: &[&str], code| demo("--demo-multi", args, code);
    let state = run(&["status"], 0);
    let devices = state["State"]["Devices"].as_array().unwrap();
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0]["Serial"], devices[1]["Serial"]);
    assert_eq!(devices[0]["BusId"], "1-1");
    assert_eq!(devices[1]["BusId"], "1-2");
    assert_eq!(devices[1]["Mode"], "usb");
    assert_eq!(devices[1]["Ready"], true);
    assert_eq!(devices[1]["ProfileMatches"], serde_json::json!([]));
    for args in [
        &["set", "central"][..],
        &["status", "--pid", "4873"],
        &["set", "tele", "--serial", "0000DEAD"],
        &["undo", "--vid", "FAED"],
        &["status", "--busid", "1-2", "--pid", "4874"],
        &["set", "tele", "--busid", "1-9"],
    ] {
        assert_eq!(run(args, 2)["Ok"], false);
    }
    let result = run(
        &[
            "set",
            "trident",
            "--vid",
            "faed",
            "--pid",
            "4873",
            "--busid",
            "1-2",
            "--serial",
            "0000dead",
            "--expect",
            "1AF12AB4",
            "--expect-rate",
            "500K",
        ],
        0,
    );
    assert_eq!(result["Changed"], true);
    let device = &result["State"]["Devices"][0];
    assert_eq!(device["ProfileMatches"][0]["Id"], "trident");
    assert_eq!(device["UndoAddress"], device["Address"]);
    assert_eq!(device["UndoRate"], "500K");
    assert_eq!(device["Mode"], "master");
    assert_eq!(device["UndoMode"], "usb");
    assert_eq!(device["Rate"], "2M");
}

#[test]
fn reject_invalid_inputs_and_stale_values() {
    for input in [
        &["undo"][..],
        &["status", "--serial", "abcdef99"],
        &["--serial", "--demo"],
        &["central"],
        &["2"],
        &["set", "2"],
        &["set", "375f0497"],
        &["set", "bbbbbbbb"],
        &["add", "custom", "0123abcd"],
        &["remove", "tele"],
        &["mount"],
        &["unmount"],
        &["--native"],
        &["-n"],
        &["--bad"],
        &["--vid", "123"],
        &["--busid", "/dev/sdb"],
        &["--pid", "4873", "--pid", "4873"],
        &["--expect-rate", "keep", "undo"],
        &["status", "--expect-rate", "2M"],
        &["set", "central", "--expect-rate", "1M"],
    ] {
        assert_eq!(cli(input, 2)["Ok"], false);
    }
}

#[test]
fn tui_is_the_only_interactive_command() {
    for command in ["gui", "menu"] {
        let output = Command::new(env!("CARGO_BIN_EXE_dap"))
            .args(["--demo", command, "--help"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains(command));
    }
}

#[test]
fn status_is_a_fresh_demo_each_time() {
    cli(&["set", "central"], 0);
    let s = cli(&["status"], 0);
    assert_eq!(s["State"]["Profiles"].as_array().unwrap().len(), 3);
    assert_eq!(s["State"]["Devices"][0]["Serial"], "0000DEAD");
    assert!(s["State"]["Devices"][0].get("MountStatus").is_none());
    assert_eq!(
        s["State"]["Devices"][0]["ProfileMatches"][0]["Id"],
        "trident"
    );
    assert_eq!(s["Changed"], false);
    assert_eq!(s["RadioVerified"], false);
}

#[test]
fn agent_calls_never_enter_the_interactive_ui() {
    let good = cli(
        &[
            "--serial", "0000DEAD", "--expect", "1AF12AB4", "set", "central",
        ],
        0,
    );
    assert_eq!(good["Changed"], true);
    assert!(good["Message"].as_str().unwrap().contains("临时副本"));
    assert_eq!(good["RadioVerified"], false);
    assert_eq!(good["State"]["Devices"][0]["Address"], "375f0497");
    let stale = cli(&["--expect", "1af12ab7", "set", "central"], 2);
    assert_eq!(stale["Ok"], false);
    assert!(stale["Message"].as_str().unwrap().contains("预期"));
    assert_eq!(cli(&["tui"], 2)["Ok"], false);
    let piped = Command::new(env!("CARGO_BIN_EXE_dap"))
        .args(["--demo", "tui"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(piped.status.code(), Some(2));
    assert!(piped.stdout.is_empty());
}

#[test]
fn migrate_legacy_preserving_comments_and_existing_targets() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join(".daplink-switch");
    let settings = root.join("config.toml");
    let local = root.join("profiles/local.toml");
    let backup = root.join("config.toml.bak");
    let legacy = "# 私人备注\r\n[[profiles]]\r\nid='lab'\r\nname='测试'\r\naddress='00123456'\r\nrate='keep'\r\n";
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&settings, legacy).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dap"));
    cmd.env(
        if cfg!(windows) { "USERPROFILE" } else { "HOME" },
        temp.path(),
    )
    .args(["config", "--json"]);
    let first = cmd.output().unwrap();
    assert!(first.status.success(), "{first:?}");
    let reply: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(reply["Changed"], true);
    assert_eq!(reply["LocalCount"], 1);
    assert_eq!(std::fs::read_to_string(&local).unwrap(), legacy);
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), legacy);
    assert!(!std::fs::read_to_string(&settings)
        .unwrap()
        .contains("profiles"));
    let second: Value = serde_json::from_slice(&cmd.output().unwrap().stdout).unwrap();
    assert_eq!(second["Changed"], false);

    let other = legacy.replace("00123456", "000000ff");
    std::fs::write(&settings, &other).unwrap();
    let conflict = cmd.output().unwrap();
    assert!(!conflict.status.success());
    assert!(String::from_utf8(conflict.stdout)
        .unwrap()
        .contains("手动迁移"));
    assert_eq!(std::fs::read_to_string(&local).unwrap(), legacy);
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), other);
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), legacy);
}

#[test]
fn sync_flags_json_and_demo_are_isolated() {
    let temp = tempfile::tempdir().unwrap();
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let root = temp.path().join(".daplink-switch");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("config.toml"), "[sync]\nissue=0").unwrap();
    for args in [
        &["sync", "--dry-run", "--rollback"][..],
        &["sync", "--stdin", "--rollback"],
        &["sync", "--paste"],
        &["--demo", "sync"],
        &["sync", "--demo"],
        &["sync", "--busid", "1-1"],
        &["sync", "--dry-run"],
        &["sync", "--rollback"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_dap"))
            .env(home, temp.path())
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stderr.is_empty());
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["Ok"], false);
    }
    let demo = Command::new(env!("CARGO_BIN_EXE_dap"))
        .env(home, temp.path())
        .args(["--demo", "set", "shared/central", "--json"])
        .output()
        .unwrap();
    assert!(demo.status.success());
    assert_eq!(
        std::fs::read_to_string(root.join("config.toml")).unwrap(),
        "[sync]\nissue=0"
    );
    assert!(!root.join("profiles").exists());
}

fn offline(home: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dap"));
    cmd.env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, home)
        .env("ALL_PROXY", "http://127.0.0.1:0")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy");
    cmd
}

#[test]
fn failed_download_exits_with_the_configured_browser_link_and_pipe_instructions() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join(".daplink-switch");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(
        root.join("config.toml"),
        "[sync]\nrepo='team/probes'\nissue=77",
    )
    .unwrap();
    let url = "https://github.com/team/probes/issues/77";
    let plain = offline(temp.path()).arg("sync").output().unwrap();
    assert_eq!(plain.status.code(), Some(2));
    assert!(plain.stdout.is_empty());
    let err = String::from_utf8(plain.stderr).unwrap();
    for fragment in [url, "复制", "TOML", "dap sync --stdin", "dap tui", "按 P"] {
        assert!(err.contains(fragment), "{err}");
    }
    let out = offline(temp.path())
        .args(["sync", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.is_empty());
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(reply["Ok"], false);
    assert_eq!(reply["IssueUrl"], url);
    assert!(reply["Hint"]
        .as_str()
        .unwrap()
        .contains("dap sync --stdin --dry-run"));
    assert!(!root.join("profiles").exists());
}

#[test]
fn stdin_accepts_markdown_and_toml_offline_and_never_publishes_invalid_input() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join(".daplink-switch");
    let run = |args: &[&str], input: &[u8], code| {
        let mut child = offline(temp.path())
            .args(args)
            .arg("--json")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert!(out.stderr.is_empty());
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let demo = include_str!("../src/profiles/demo.toml");
    let body = format!("\u{feff}# 共享 Profile\n\n```TOML\n{demo}```\n\n```sh\ndap sync\n```")
        .replace('\n', "\r\n");
    let preview = run(&["sync", "--stdin", "--dry-run"], body.as_bytes(), 0);
    assert_eq!(preview["DryRun"], true);
    assert_eq!(preview["Changed"], false);
    assert!(!root.exists());
    let import = &["sync", "--stdin"];
    let reply = run(import, body.as_bytes(), 0);
    assert_eq!(reply["Changed"], true);
    assert_eq!(reply["UpdateMethod"], "manual");
    assert_eq!(reply["Changes"], preview["Changes"]);
    assert_eq!(reply["Changes"].as_array().unwrap().len(), 3);
    let config = run(&["config"], b"", 0);
    assert_eq!(config["CacheSource"], "trident-rm/DAPLink-Switch#1");
    assert_eq!(config["UpdateMethod"], "manual");
    assert!(config["SyncedAt"].is_string());
    assert_eq!(config["SharedCount"], 3);
    let path = root.join("profiles/shared.toml");
    let original = std::fs::read(&path).unwrap();
    for bad in [&b""[..], b"\xff\xfe", b"profiles=[]", b"```toml\nbroken"] {
        let error = run(import, bad, 2);
        assert_eq!(error["Ok"], false);
        assert!(error.get("IssueUrl").is_none());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
    let twice = demo.repeat(2);
    assert_eq!(run(import, twice.as_bytes(), 0)["Changed"], true);
    assert_eq!(run(&["config"], b"", 0)["SharedCount"], 6);
    assert_eq!(
        run(&["sync", "--rollback"], b"", 0)["UpdateMethod"],
        "manual"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(!root.join("backups").exists());
}
