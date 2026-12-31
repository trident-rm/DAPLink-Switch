use super::*;
use crate::linux::mount::tests::{key, serial, Fixture, SN, UID};
use std::{cell::Cell, fs};

impl Fixture {
    fn session<'a>(&'a self, filter: &'a Filter) -> Session<'a> {
        static OPEN: AtomicBool = AtomicBool::new(false);
        Session {
            volumes: self.volumes(),
            uid: UID,
            ..Session::new(self.tmp.path(), filter, &OPEN)
        }
    }
}

fn no_prompt() -> Result<()> {
    panic!("unexpected authentication")
}

fn no_command(_: &Volumes, _: Action, _: Option<&Block>, _: &Path) -> Result<()> {
    panic!("unexpected mount command")
}

#[test]
fn hotplug_mounts_once_and_unmounts_only_on_exit() -> Result<()> {
    let f = Fixture::new()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    fs::remove_file(f.sys.join(key(f.dev)))?;
    let empty = session.refresh_with(false, no_prompt, no_command)?;
    assert!(empty.devices.is_empty() && empty.warning.contains("usbipd"));

    f.add("1-1", "sda", f.dev, SN)?;
    let state = session.refresh_with(false, no_prompt, |_, op, disk, root| {
        assert_eq!(op, Action::Mount);
        assert_eq!(disk.unwrap().dev, f.dev);
        f.mounted(root)
    })?;
    assert_eq!(state.devices.len(), 1);
    let device = &state.devices[0];
    assert!(device.ready && state.warning.is_empty());
    assert_eq!(device.mount, MountStatus::UnmountOnExit);
    let store = crate::profiles::Store::new(f.tmp.path());
    files::save(&store.shared, crate::profiles::DEMO.as_bytes())?;
    let state = session.refresh_with(false, no_prompt, no_command)?;
    let applied = session.engine().switch(
        &all,
        device,
        crate::engine::Action::Set(state.profiles[1].clone()),
    )?;
    assert!(applied.changed && applied.replug);
    for retry in [false, true] {
        let refreshed = session.refresh_with(retry, no_prompt, no_command)?;
        assert_eq!(refreshed.devices[0].address, "375f0497");
        assert_eq!(refreshed.devices[0].mount, MountStatus::UnmountOnExit);
    }
    let mut reports = Vec::new();
    session.close_with(
        no_prompt,
        |_, op, disk, root| {
            assert_eq!(op, Action::Unmount);
            assert_eq!(disk.unwrap().dev, f.dev);
            assert_eq!(root, f.managed());
            fs::write(&f.table, "")?;
            Ok(())
        },
        |text| reports.push(text.to_owned()),
    )?;
    assert_eq!(reports, ["Bus 1-1 配置盘已卸载。"]);
    assert_eq!(fs::read_dir(f.volumes().records)?.count(), 0);
    Ok(())
}

#[test]
fn quitting_during_mount_finishes_that_disk_and_skips_the_next() -> Result<()> {
    let f = Fixture::new()?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    let all = Filter::default();
    let closing = AtomicBool::new(false);
    let mut session = f.session(&all);
    session.closing = &closing;
    session.refresh_with(false, no_prompt, |_, op, _, root| {
        assert_eq!(op, Action::Mount);
        assert_eq!(root, f.managed());
        closing.store(true, Ordering::Relaxed);
        f.mounted(root)
    })?;
    session.close_with(
        no_prompt,
        |_, op, _, root| {
            assert_eq!(op, Action::Unmount);
            assert_eq!(root, f.managed());
            Ok(fs::write(&f.table, "")?)
        },
        |_| {},
    )?;
    assert!(f.volumes().table()?.is_empty());
    Ok(())
}

#[test]
fn existing_external_legacy_and_registered_mounts_are_never_adopted() -> Result<()> {
    for kind in ["desktop", "legacy", "registered"] {
        let f = Fixture::new()?;
        let all = Filter::default();
        let mut session = f.session(&all);
        let root = if kind == "desktop" {
            f.tmp.path().join("desktop")
        } else {
            f.managed()
        };
        f.mounted(&root)?;
        if kind == "registered" {
            let v = f.volumes();
            v.register(UID, &f.select(&all)?, &v.table()?[0])?;
        }
        let state = session.refresh_with(false, no_prompt, no_command)?;
        assert_eq!(state.devices[0].mount, MountStatus::Existing);
        assert!(state.devices[0].ready);
        fs::write(root.join("CONF.TXT"), "invalid")?;
        let updated = session.refresh_with(true, no_prompt, no_command)?;
        assert!(!updated.devices[0].ready);
        session.close_with(no_prompt, no_command, |_| panic!("nothing to unmount"))?;
        assert_eq!(f.volumes().table()?.len(), 1);
    }
    Ok(())
}

#[test]
fn each_unique_probe_is_attempted_and_a_failed_one_waits_for_r() -> Result<()> {
    let f = Fixture::new()?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let mut attempts = vec![];
    let mut mount = |_: &Volumes, op, disk: Option<&Block>, root: &Path| {
        assert_eq!(op, Action::Mount);
        let bus = &disk.unwrap().usb.bus_id;
        attempts.push(bus.clone());
        if bus == "1-2" {
            bail!("busy");
        }
        f.mounted(root)
    };
    let first = session.refresh_with(false, no_prompt, &mut mount)?;
    assert_eq!(first.devices.len(), 1);
    assert!(first.warning.contains("1-2") && first.warning.contains("按 R 重试"));
    let waiting = session.refresh_with(false, no_prompt, no_command)?;
    assert_eq!(waiting.warning, first.warning);
    session.refresh_with(true, no_prompt, &mut mount)?;
    assert_eq!(attempts, ["1-1", "1-2", "1-2"]);
    fs::remove_file(f.sys.join(key(f.dev + 1)))?;
    assert!(session
        .refresh_with(false, no_prompt, no_command)?
        .warning
        .is_empty());
    Ok(())
}

#[test]
fn unique_selection_counts_unmounted_disks_before_mount_and_before_write() -> Result<()> {
    let f = Fixture::new()?;
    let filter = serial(SN);
    let mut session = f.session(&filter);
    let state = session.refresh_with(false, no_prompt, |_, _, _, root| f.mounted(root))?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    assert!(session.refresh_with(true, no_prompt, no_command).is_err());
    let action = crate::engine::Action::Undo;
    let err = session
        .engine()
        .switch(&filter, &state.devices[0], action)
        .unwrap_err();
    assert!(err.to_string().contains("筛选条件匹配 2"));
    let by_bus = Filter {
        bus_id: Some("1-1".into()),
        ..filter
    };
    let mut pinned = f.session(&by_bus);
    assert_eq!(
        pinned
            .refresh_with(false, no_prompt, no_command)?
            .devices
            .len(),
        1
    );
    f.add("1-2", "sdb/sdb1", f.dev + 2, SN)?;
    f.add("1-2", "sdb/sdb2", f.dev + 3, SN)?;
    let state = f
        .session(&Filter::default())
        .refresh_with(false, no_prompt, no_command)?;
    assert_eq!(state.devices.len(), 1);
    assert!(state.warning.contains("多个分区"));
    Ok(())
}

#[test]
fn canceled_authorization_is_not_repeated_and_r_rechecks_the_device() -> Result<()> {
    assert!(password_required(b"sudo: a password is required\n"));
    assert!(!password_required(b"mount: permission denied"));
    let f = Fixture::new()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    let mut prompts = 0;
    let state = session.refresh_with(
        false,
        || {
            prompts += 1;
            bail!("canceled")
        },
        |_, _, _, _| Err(PasswordRequired.into()),
    )?;
    assert_eq!(prompts, 1);
    assert!(state.warning.contains("canceled") && state.warning.contains("按 R 重试"));
    session.refresh_with(false, no_prompt, no_command)?;
    fs::remove_file(f.sys.join(key(f.dev + 1)))?;
    let mut attempts = 0;
    session.refresh_with(
        true,
        || {
            let _lock = files::session_lock(f.tmp.path())?;
            fs::remove_file(f.sys.join(key(f.dev)))?;
            Ok(())
        },
        |_, _, _, _| {
            attempts += 1;
            Err(PasswordRequired.into())
        },
    )?;
    assert_eq!(attempts, 1, "must not mount after a disconnect during sudo");
    session.close_with(no_prompt, no_command, |_| panic!())?;
    Ok(())
}

#[test]
fn authentication_retries_mount_and_exit_only_after_revalidation() -> Result<()> {
    let f = Fixture::new()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let allowed = Cell::new(false);
    let prompt = || {
        assert!(!allowed.replace(true));
        Ok(())
    };
    let mut run = |_: &Volumes, op, _: Option<&Block>, root: &Path| {
        if !allowed.get() {
            return Err(PasswordRequired.into());
        }
        match op {
            Action::Mount => f.mounted(root),
            Action::Unmount => Ok(fs::write(&f.table, "")?),
        }
    };
    let state = session.refresh_with(false, prompt, &mut run)?;
    assert!(allowed.replace(false));
    assert_eq!(state.devices[0].mount, MountStatus::UnmountOnExit);
    session.close_with(prompt, &mut run, |_| {})?;
    assert!(allowed.get());
    assert!(f.volumes().table()?.is_empty());
    Ok(())
}

#[test]
fn cleans_registered_blocker_on_reconnect_then_own_residue_on_exit() -> Result<()> {
    let f = Fixture::new()?;
    f.stale(true)?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let mut actions = vec![];
    let mut run = |_: &Volumes, op, disk: Option<&Block>, root: &Path| {
        actions.push(op);
        assert_eq!(root, f.managed());
        match op {
            Action::Unmount => {
                assert!(disk.is_none());
                fs::write(&f.table, "")?;
            }
            Action::Mount => f.mounted(root)?,
        }
        Ok(())
    };
    let state = session.refresh_with(false, no_prompt, &mut run)?;
    assert!(state.devices[0].ready);
    fs::remove_file(f.sys.join(key(f.dev)))?;
    session.refresh_with(false, no_prompt, no_command)?;
    session.close_with(no_prompt, &mut run, |_| {})?;
    assert_eq!(actions, [Action::Unmount, Action::Mount, Action::Unmount]);
    assert!(f.volumes().table()?.is_empty());
    Ok(())
}

#[test]
fn another_sessions_new_registration_never_authorizes_our_cleanup() -> Result<()> {
    let f = Fixture::new()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    session.refresh_with(false, no_prompt, |_, _, _, root| f.mounted(root))?;
    let original = fs::read_to_string(&f.table)?;
    fs::write(&f.table, original.replace("52 2 ", "93 2 "))?;
    let v = f.volumes();
    v.register(UID, &f.select(&all)?, &v.table()?[0])?;
    let state = session.refresh_with(false, no_prompt, no_command)?;
    assert_eq!(state.devices[0].mount, MountStatus::Existing);
    let err = session
        .close_with(no_prompt, no_command, |_| panic!())
        .unwrap_err();
    assert!(err.to_string().contains("已被替换"));
    assert_eq!(v.table()?[0].id, 93);
    Ok(())
}

#[test]
fn a_busy_mount_does_not_prevent_cleanup_of_other_disks() -> Result<()> {
    let f = Fixture::new()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    session.refresh_with(false, no_prompt, |_, _, _, root| f.mounted(root))?;
    // Add another previously mounted device, now offline.
    let v = f.volumes();
    let mut old = f.select(&all)?;
    old.usb.bus_id = "1-2".into();
    old.dev = crate::linux::device_number("8:64").unwrap();
    let root = v.root(UID, &old.usb)?;
    let original = fs::read_to_string(&f.table)?;
    fs::write(
        &f.table,
        format!(
            "{original}95 2 8:64 / {} rw - vfat /dev/sdb rw\n",
            root.display()
        ),
    )?;
    let mount = v.table()?.remove(1);
    v.register(UID, &old, &mount)?;
    session.owned.push(Owned { disk: old, mount });
    let mut reports = Vec::new();
    let result = session.close_with(
        no_prompt,
        |_, op, disk, _| {
            assert_eq!(op, Action::Unmount);
            if disk.is_some() {
                bail!("busy");
            }
            fs::write(&f.table, &original)?;
            Ok(())
        },
        |message| reports.push(message.to_owned()),
    );
    let error = result.unwrap_err().to_string();
    assert!(error.contains("1-1") && error.contains("busy") && error.contains("请勿拔线"));
    assert_eq!(reports, ["Bus 1-2 配置盘已卸载。"]);
    assert_eq!(v.table()?.len(), 1);
    assert_eq!(fs::read_dir(v.records)?.count(), 1);
    Ok(())
}
