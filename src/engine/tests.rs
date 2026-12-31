use super::*;
use std::cell::Cell;

#[derive(Default)]
struct Fake {
    ports: Vec<Port>,
    calls: Cell<usize>,
    change_at: usize,
    break_at: usize,
}
impl Host for Fake {
    fn label(&self) -> &'static str {
        "测试"
    }
    fn scan(&self) -> Result<Vec<Port>> {
        self.calls.set(self.calls.get() + 1);
        let mut ps = self.ports.clone();
        if self.calls.get() == self.change_at {
            ps[0].arrival += 1;
        }
        if self.calls.get() == self.break_at {
            ps.clear();
        }
        Ok(ps)
    }
}
fn setup() -> Result<(tempfile::TempDir, Fake)> {
    let tmp = tempfile::tempdir()?;
    let demo = Demo::create(tmp.path())?;
    Ok((
        tmp,
        Fake {
            ports: demo.scan()?,
            ..Default::default()
        },
    ))
}

#[test]
fn activate_once_only_after_readback_and_preserve_changed_on_timeout() -> Result<()> {
    struct Managed(Fake, Cell<usize>);
    impl Host for Managed {
        fn scan(&self) -> Result<Vec<Port>> {
            self.0.scan()
        }
        fn label(&self) -> &'static str {
            "test"
        }
        fn activate(
            &self,
            port: &Port,
            _previous: &config::Config,
            expected: &[u8],
        ) -> Result<Option<String>> {
            assert_eq!(port.bytes()?, expected);
            self.1.set(self.1.get() + 1);
            ensure!(self.1.get() == 1, "timeout");
            Ok(Some("activated".into()))
        }
    }
    let (tmp, fake) = setup()?;
    let host = Managed(fake, Cell::new(0));
    let e = Engine {
        home: tmp.path().join("state"),
        host: &host,
    };
    let f = Filter::default();
    let first = e.state()?.devices.remove(0);
    assert!(!e.switch(&f, &first, set("trident"))?.changed);
    assert_eq!(host.1.get(), 0);
    let ok = e.switch(&f, &first, set("central"))?;
    assert!(ok.changed && !ok.replug && ok.message.contains("activated"));
    assert!(e.switch(&f, &first, set("central")).is_err());
    let pending = e.switch(&f, &e.state()?.devices.remove(0), Action::Undo)?;
    assert!(pending.changed && pending.replug && pending.message.contains("timeout"));
    assert_eq!(host.1.get(), 2);
    Ok(())
}

fn demo_profiles() -> Vec<Profile> {
    profiles::parse(profiles::DEMO.as_bytes(), profiles::Source::Shared).unwrap()
}

fn set(id: &str) -> Action {
    Action::Set(profiles::choose(&demo_profiles(), id).unwrap().clone())
}

fn custom(rate: &str, address: &str) -> String {
    format!(
        r#"[[profiles]]
id="test"
name="测试"
description="自定义配置"
address="{address}"
rate="{rate}"
"#
    )
}

#[test]
fn switch_backup_preserve_and_undo() -> Result<()> {
    let (tmp, fake) = setup()?;
    fs::rename(tmp.path().join("state"), tmp.path().join("测试 空间"))?;
    let e = Engine {
        home: tmp.path().join("测试 空间"),
        host: &fake,
    };
    let d = &e.state()?.devices.remove(0);
    let orig = d.port.bytes()?;
    assert!(d.ready);
    assert!(!e.switch(&Filter::default(), d, set("trident"))?.changed);
    assert!(!e.home.join("backups").exists());
    let out = e.switch(&Filter::default(), d, set("central"))?;
    assert!(out.changed && out.replug);
    assert!(REPLUG.contains("手动重新插拔") && REPLUG.contains("才会生效"));
    let dir = e.backups(&d.usb)?;
    let path = fs::read_dir(&dir)?.next().unwrap()?.path();
    assert_eq!(fs::read(path)?, orig);
    let now = String::from_utf8(d.port.bytes()?)?;
    assert_eq!(
        now,
        String::from_utf8(orig.clone())?.replace("1af12ab4", "375f0497")
    );
    assert!(e.switch(&Filter::default(), d, set("tele")).is_err());
    let after = &e.state()?.devices.remove(0);
    assert_eq!(after.undo.address.as_ref(), Some(&d.address));
    fs::write(d.port.path(), now.replace("rate=2M", "rate=1M"))?;
    assert!(e.switch(&Filter::default(), after, Action::Undo).is_err());
    assert!(e.state()?.devices[0].undo.address.is_none());
    fs::write(d.port.path(), now)?;
    assert!(e.switch(&Filter::default(), after, Action::Undo)?.changed);
    assert_eq!(d.port.bytes()?, orig);
    assert_eq!(
        e.state()?.devices[0].undo.address.as_deref(),
        Some("375f0497")
    );
    Ok(())
}

#[test]
fn rates_round_trip_even_after_profile_edit_or_config_error() -> Result<()> {
    for rate in ["1M", "500K", "125K"] {
        let (tmp, h) = setup()?;
        let e = Engine {
            home: tmp.path().join("state"),
            host: &h,
        };
        let path = Store::new(&e.home).local;
        fs::write(&path, custom(rate, "1af12ab4"))?;
        let mut state = e.state()?;
        let profile = state.profiles.pop().unwrap();
        let d = state.devices.remove(0);
        let orig = d.port.bytes()?;
        fs::write(&path, custom(rate, "00000000"))?;
        assert!(e
            .switch(&Filter::default(), &d, Action::Set(profile.clone()))
            .is_err());
        assert_eq!(d.port.bytes()?, orig);
        fs::write(&path, custom(rate, "1af12ab4"))?;
        assert!(
            e.switch(&Filter::default(), &d, Action::Set(profile))?
                .changed
        );
        let now = e.state()?.devices.remove(0);
        assert_eq!(now.profile_matches[0].id, "test");
        assert_eq!(now.rate, rate);
        assert_eq!(now.undo.rate.as_deref(), Some("2M"));
        fs::write(&path, "invalid TOML")?;
        let mut invalid = e.state()?;
        assert!(invalid.profiles.is_empty());
        assert!(invalid.warning.contains("local.toml"));
        let d = invalid.devices.remove(0);
        assert_eq!(d.rate, rate);
        assert!(e.switch(&Filter::default(), &d, set("tele")).is_err());
        assert!(e.switch(&Filter::default(), &d, Action::Undo)?.changed);
        assert_eq!(d.port.bytes()?, orig);
    }
    Ok(())
}

#[test]
fn keep_undo_does_not_overwrite_rate() -> Result<()> {
    let (tmp, h) = setup()?;
    let e = Engine {
        home: tmp.path().join("state"),
        host: &h,
    };
    let path = Store::new(&e.home).local;
    fs::write(path, custom("keep", "12345678"))?;
    let file = h.ports[0].path();
    fs::write(&file, fs::read_to_string(&file)?.replace("master", "usb"))?;
    let mut state = e.state()?;
    let d = &state.devices[0];
    e.switch(
        &Filter::default(),
        d,
        Action::Set(state.profiles.pop().unwrap()),
    )?;
    assert_eq!(e.state()?.devices[0].profile_matches[0].id, "test");
    fs::write(
        d.port.path(),
        String::from_utf8(d.port.bytes()?)?.replace("2M", "1M"),
    )?;
    let changed = e.state()?.devices.remove(0);
    assert_eq!(changed.mode, "master");
    assert_eq!(changed.undo.mode.as_deref(), Some("usb"));
    assert!(changed.undo.rate.is_none());
    e.switch(&Filter::default(), &changed, Action::Undo)?;
    let after = e.state()?.devices.remove(0);
    assert_eq!(after.mode, "usb");
    assert_eq!(after.rate, "1M");
    assert_eq!(after.address, d.address);
    Ok(())
}

#[test]
fn different_port_or_reconnection_never_inherits_undo() -> Result<()> {
    let (tmp, mut h) = setup()?;
    let home = tmp.path().join("state");
    let e = Engine {
        home: home.clone(),
        host: &h,
    };
    e.switch(&Filter::default(), &e.state()?.devices[0], set("central"))?;
    let after = e.state()?.devices.remove(0);
    assert!(after.undo.address.is_some());
    let original = h.ports[0].clone();
    for kind in ["port", "connection", "unsupported", "missing", "pid"] {
        let mut p = original.clone();
        match kind {
            "port" => p.usb.bus_id = "1-9".into(),
            "connection" => p.connection = Some("new".into()),
            "unsupported" => p.connection = None,
            "pid" => p.usb.pid = "4874".into(),
            _ => p.usb.bus_id.clear(),
        }
        h.ports[0] = p;
        let e = Engine {
            home: home.clone(),
            host: &h,
        };
        let d = e.state()?.devices.remove(0);
        assert_eq!(d.ready, kind != "missing");
        assert!(d.undo.address.is_none());
        assert!(e.switch(&Filter::default(), &after, Action::Undo).is_err());
        assert!(e.switch(&Filter::default(), &d, Action::Undo).is_err());
    }
    Ok(())
}

#[test]
fn disconnect_after_backup_blocks_write() -> Result<()> {
    let (tmp, mut h) = setup()?;
    h.break_at = 4;
    let e = Engine {
        home: tmp.path().join("state"),
        host: &h,
    };
    let d = e.state()?.devices.remove(0);
    let before = d.port.bytes()?;
    assert!(e.switch(&Filter::default(), &d, set("central")).is_err());
    assert_eq!(d.port.bytes()?, before);
    Ok(())
}

#[test]
fn mode_only_writes_are_matched_and_undoable_on_the_same_connection() -> Result<()> {
    for mode in ["usb", "slave"] {
        let (tmp, h) = setup()?;
        let e = Engine {
            home: tmp.path().join("state"),
            host: &h,
        };
        let file = h.ports[0].path();
        let original = fs::read_to_string(&file)?.replace("master", mode);
        fs::write(&file, &original)?;
        let d = e.state()?.devices.remove(0);
        assert!(d.ready && d.profile_matches.is_empty());
        assert_eq!(d.mode, mode);

        let filter = Filter::default();
        assert!(e.switch(&filter, &d, set("trident"))?.changed);
        let applied = e.state()?.devices.remove(0);
        assert_eq!(applied.mode, "master");
        assert_eq!(applied.profile_matches[0].id, "trident");
        assert_eq!(serde_json::to_value(&applied)?["UndoMode"], mode);
        assert!(!e.switch(&filter, &applied, set("trident"))?.changed);
        assert!(e.switch(&filter, &applied, Action::Undo)?.changed);
        assert_eq!(fs::read_to_string(&file)?, original);
        let restored = e.state()?.devices.remove(0);
        assert_eq!(serde_json::to_value(&restored)?["UndoMode"], "master");
        assert!(e.switch(&filter, &restored, Action::Undo)?.changed);
        assert_eq!(e.state()?.devices[0].mode, "master");
    }
    Ok(())
}

#[test]
fn external_mode_change_invalidates_pending_writes_and_undo() -> Result<()> {
    let (tmp, h) = setup()?;
    let e = Engine {
        home: tmp.path().join("state"),
        host: &h,
    };
    let file = h.ports[0].path();
    let initial = fs::read_to_string(&file)?;
    fs::write(&file, initial.replace("master", "slave"))?;
    let slave = e.state()?.devices.remove(0);
    let filter = Filter::default();
    fs::write(&file, &initial)?;
    assert!(e.switch(&filter, &slave, set("central")).is_err());
    assert!(!e.home.join("backups").exists());
    fs::write(&file, initial.replace("master", "slave"))?;
    assert!(e.switch(&filter, &slave, set("central"))?.changed);
    let applied = e.state()?.devices.remove(0);
    fs::write(&file, fs::read_to_string(&file)?.replace("master", "usb"))?;
    assert!(e.state()?.devices[0].undo.address.is_none());
    assert!(e.switch(&filter, &applied, Action::Undo).is_err());
    Ok(())
}

#[test]
fn deny_duplicate_readonly_invalid_mode_or_marker() -> Result<()> {
    let (tmp, mut h) = setup()?;
    let home = tmp.path().join("store");
    let f = h.ports[0].path();
    h.ports.push(h.ports[0].clone());
    assert!(Engine {
        host: &h,
        home: home.clone()
    }
    .state()?
    .devices
    .iter()
    .all(|d| !d.ready));
    h.ports.pop();
    h.ports[0].readonly = true;
    assert!(
        !Engine {
            host: &h,
            home: home.clone()
        }
        .state()?
        .devices[0]
            .ready
    );
    h.ports[0].readonly = false;
    let orig = fs::read(&f)?;
    let e = Engine { home, host: &h };
    for mode in ["bad", ""] {
        let data = format!("[base]\naddr=12345678\nmode={mode}\n[advance]\nrate=2M\n");
        fs::write(&f, &data)?;
        let d = e.state()?.devices.remove(0);
        assert!(!d.ready);
        assert!(e.switch(&Filter::default(), &d, set("central")).is_err());
        assert_eq!(fs::read(&f)?, data.as_bytes());
    }
    fs::write(&f, orig)?;
    fs::write(h.ports[0].root.join("README.TXT"), "other")?;
    assert!(!e.state()?.devices[0].ready);
    Ok(())
}

#[test]
fn fail_closed_at_every_recheck() -> Result<()> {
    for step in 2..=5 {
        let (tmp, mut h) = setup()?;
        h.change_at = step;
        let e = Engine {
            home: tmp.path().join("state"),
            host: &h,
        };
        let d = &e.state()?.devices.remove(0);
        let before = d.port.bytes()?;
        let err = e.switch(&Filter::default(), d, set("tele")).unwrap_err();
        if step < 5 {
            assert_eq!(d.port.bytes()?, before);
        } else {
            assert!(err.to_string().contains("备份"));
            assert_eq!(
                e.state()?.devices[0].undo.address.as_deref(),
                Some("1af12ab4")
            );
        }
    }
    Ok(())
}

#[test]
fn block_unsaved_target_failed_backup_and_parallel_writer() -> Result<()> {
    let (tmp, h) = setup()?;
    let e = Engine {
        home: tmp.path().join("state"),
        host: &h,
    };
    let d = &e.state()?.devices.remove(0);
    let old = d.port.bytes()?;
    let mut forged = demo_profiles().remove(0);
    forged.address = "11223344".into();
    assert!(e
        .switch(&Filter::default(), d, Action::Set(forged))
        .is_err());
    assert!(e.switch(&Filter::default(), d, Action::Undo).is_err());
    {
        let _held = files::session_lock(&e.home)?;
        assert!(e.switch(&Filter::default(), d, set("tele")).is_err());
    }
    fs::write(e.home.join("backups"), "unavailable")?;
    assert!(e.switch(&Filter::default(), d, set("tele")).is_err());
    assert_eq!(d.port.bytes()?, old);
    Ok(())
}

#[test]
fn no_implicit_profiles_and_recheck_new_ambiguity_before_cli_write() -> Result<()> {
    let (tmp, h) = setup()?;
    let e = Engine {
        home: tmp.path().join("empty"),
        host: &h,
    };
    let empty = e.state()?;
    assert!(empty.profiles.is_empty() && empty.warning.is_empty());
    assert!(empty.devices[0].profile_matches.is_empty());
    assert!(!e.home.exists());
    let store = Store::new(&e.home);
    store.init()?;
    fs::write(&store.local, custom("2M", "01020304"))?;
    let before = e.state()?;
    let device = &before.devices[0];
    let original = device.port.bytes()?;
    let row = profiles::choose(&before.profiles, "test")?.clone();
    fs::write(&store.shared, custom("keep", "11112222"))?;
    let err = e
        .switch(
            &Filter::default(),
            device,
            Action::SetById(row.clone(), "test".into()),
        )
        .unwrap_err();
    assert!(err.to_string().contains("多条记录"));
    assert_eq!(original, device.port.bytes()?);
    assert!(!e.home.join("backups").exists());
    assert!(
        e.switch(
            &Filter::default(),
            device,
            Action::SetById(row, "local/test".into())
        )?
        .changed
    );
    Ok(())
}
