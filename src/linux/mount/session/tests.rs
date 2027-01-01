use super::*;
use crate::{
    linux::mount::tests::{key, serial, Fixture, SN, UID},
    profiles::{self, Store},
};
use std::{cell::Cell, fs};

impl Fixture {
    fn connected() -> Result<Self> {
        let f = Self::new()?;
        f.sequence(1)?;
        files::save(&Store::new(f.tmp.path()).shared, profiles::DEMO.as_bytes())?;
        Ok(f)
    }

    fn sequence(&self, n: u64) -> Result<()> {
        Ok(fs::write(
            self.sys.join(key(self.dev)).join("diskseq"),
            n.to_string(),
        )?)
    }

    fn session<'a>(&'a self, filter: &'a Filter) -> Session<'a> {
        static OPEN: AtomicBool = AtomicBool::new(false);
        Session {
            volumes: self.volumes(),
            uid: UID,
            ..Session::new(self.tmp.path(), filter, &OPEN)
        }
    }

    // Keep the backing files across mounts, but assign a fresh mount ID.
    fn command(&self, op: Action, root: &Path) -> Result<()> {
        assert!(files::session_lock(self.tmp.path()).is_err());
        assert_eq!(root, self.managed());
        match op {
            Action::Mount => {
                assert!(self.volumes().table()?.is_empty());
                if !root.exists() {
                    self.mounted(root)?;
                }
                let id = self.tmp.path().join("counter");
                let next = fs::read_to_string(&id)
                    .unwrap_or_default()
                    .parse::<u64>()
                    .unwrap_or(51)
                    + 1;
                fs::write(id, next.to_string())?;
                fs::write(
                    &self.table,
                    format!(
                        "{next} 2 {} / {} rw - vfat /dev/sda rw\n",
                        key(self.dev),
                        root.display()
                    ),
                )?;
            }
            Action::Unmount => {
                assert_eq!(self.volumes().table()?.len(), 1);
                fs::write(&self.table, "")?;
            }
        }
        Ok(())
    }

    fn cycle(&self) -> impl FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()> + '_ {
        let mut expected = [Action::Mount, Action::Unmount].into_iter();
        move |_, op, disk, root| {
            assert_eq!(Some(op), expected.next());
            assert_eq!(disk.unwrap().dev, self.dev);
            self.command(op, root)
        }
    }

    fn detached(&self, count: u64) -> Result<()> {
        assert!(self.volumes().table()?.is_empty());
        assert_eq!(fs::read_dir(self.volumes().records)?.count(), 0);
        assert_eq!(
            fs::read_to_string(self.tmp.path().join("counter"))?,
            (51 + count).to_string()
        );
        Ok(())
    }
}

fn no_prompt() -> Result<()> {
    panic!("unexpected authentication")
}

fn no_command(_: &Volumes, _: Action, _: Option<&Block>, _: &Path) -> Result<()> {
    panic!("unexpected mount command")
}

mod cli;

#[test]
fn hot_switch_and_undo_use_the_verified_mount_and_skip_noops() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let state = session.refresh_with(false, no_prompt, f.cycle())?;
    let set = |i: usize| {
        (
            state.devices[0].clone(),
            Change::Set(state.profiles[i].clone()),
        )
    };
    session.activate = |port, previous, expected, _| {
        assert_eq!(port.bytes()?, expected);
        assert_ne!(previous.address, config::parse(expected)?.address);
        assert!(files::session_lock(port.root.parent().unwrap()).is_err());
        Ok(Some("热切换".into()))
    };
    let (_, result) = session.change_with(set(1), no_prompt, f.cycle())?;
    assert!(result.changed && !result.replug && result.message.contains("热切换"));
    let device = session.state()?.devices.remove(0);
    assert_eq!(device.undo.address.as_deref(), Some("1af12ab4"));
    let (_, undo) = session.change_with((device, Change::Undo), no_prompt, f.cycle())?;
    assert!(undo.changed && !undo.replug);
    session.activate = |_, _, _, _| panic!("must not submit a no-op");
    assert!(!session.change_with(set(0), no_prompt, f.cycle())?.1.changed);
    f.detached(4)
}

#[test]
fn reboot_releases_the_old_and_new_mount_once_each_and_expires_undo() -> Result<()> {
    for firmware_fallback in [false, true] {
        let f = Fixture::connected()?;
        let all = Filter::default();
        let mut session = f.session(&all);
        let state = session.refresh_with(false, no_prompt, f.cycle())?;
        session.activate = if firmware_fallback {
            |_, _, _, restart| {
                restart(Restart::Poll)?;
                Ok(Some("固件回退重启".into()))
            }
        } else {
            |port, _, expected, restart| {
                assert_eq!(port.bytes()?, expected);
                restart(Restart::Unmount)?;
                restart(Restart::Poll)?;
                restart(Restart::Poll)?;
                Ok(Some("已重启".into()))
            }
        };
        // Emulate the verified reconnect on the same bus and device number.
        session.reconnect = |volumes, old, uid| {
            assert_eq!(old.root, volumes.root(uid, &old.usb)?);
            assert!(volumes.table()?.is_empty());
            assert_eq!(fs::read_dir(&volumes.records)?.count(), 0);
            fs::write(Path::new(&old.identity).join("diskseq"), "2")?;
            Ok(block(volumes.sys, old.dev.unwrap()))
        };
        let mut operations = Vec::new();
        let (original, outcome) = session.change_with(
            (
                state.devices[0].clone(),
                Change::Set(state.profiles[1].clone()),
            ),
            no_prompt,
            |_, op, disk, root| {
                operations.push((op, disk.unwrap().diskseq.unwrap()));
                f.command(op, root)
            },
        )?;
        assert!(outcome.changed && !outcome.replug && outcome.message.contains("重启"));
        assert_eq!(
            operations,
            [
                (Action::Mount, 1),
                (Action::Unmount, 1),
                (Action::Mount, 2),
                (Action::Unmount, 2),
            ]
        );
        let current = session
            .refresh_with(false, no_prompt, no_command)?
            .devices
            .remove(0);
        assert_eq!(original.diskseq, Some(1));
        assert_eq!(current.port.diskseq, Some(2));
        assert_eq!(current.address, "375f0497");
        assert!(current.ready && current.undo.address.is_none());
        assert_eq!(current.mount, MountStatus::Unmounted);
        f.detached(3)?;
        session.close_with(no_prompt, no_command, |_| panic!("nothing pending"))?;
    }
    Ok(())
}

#[test]
fn lost_acknowledgement_after_detach_preserves_the_verified_snapshot() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let state = session.refresh_with(false, no_prompt, f.cycle())?;
    session.activate = |port, _, _, restart| {
        restart(Restart::Unmount)?;
        fs::remove_file(port.path())?; // The old mount path is no longer readable.
        bail!("回执丢失")
    };
    let (_, outcome) = session.change_with(
        (
            state.devices[0].clone(),
            Change::Set(state.profiles[1].clone()),
        ),
        no_prompt,
        f.cycle(),
    )?;
    assert!(outcome.changed && outcome.replug && outcome.message.contains("回执丢失"));
    let current = session
        .refresh_with(false, no_prompt, no_command)?
        .devices
        .remove(0);
    assert!(current.ready && current.address == "375f0497");
    f.detached(2)
}

#[test]
fn borrowed_mount_allows_hot_switch_but_refuses_a_requested_restart() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    f.mounted(&f.managed())?;
    let state = session.refresh_with(false, no_prompt, no_command)?;
    session.activate = |_, _, _, _| Ok(Some("热切换".into()));
    let (_, hot) = session.change_with(
        (
            state.devices[0].clone(),
            Change::Set(state.profiles[1].clone()),
        ),
        no_prompt,
        no_command,
    )?;
    assert!(hot.changed && !hot.replug);
    session.activate = |_, _, _, restart| {
        restart(Restart::Unmount)?;
        panic!("must not restart a borrowed mount")
    };
    let current = session.state()?.devices.remove(0);
    let (_, undo) = session.change_with((current, Change::Undo), no_prompt, no_command)?;
    assert!(undo.changed && undo.replug && undo.message.contains("已有挂载"));
    session.close_with(no_prompt, no_command, |_| panic!("borrowed mount"))?;
    assert_eq!(f.volumes().table()?.len(), 1);
    Ok(())
}

#[test]
fn hotplug_reads_once_idle_rematches_local_profiles_and_r_rereads() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    fs::remove_file(f.sys.join(key(f.dev)))?;
    let empty = session.refresh_with(false, no_prompt, no_command)?;
    assert!(empty.devices.is_empty() && empty.warning.contains("usbipd"));
    f.add("1-1", "sda", f.dev, SN)?;
    let state = session.refresh_with(false, no_prompt, f.cycle())?;
    let device = &state.devices[0];
    assert!(device.ready && state.warning.is_empty());
    assert_eq!(device.mount, MountStatus::Unmounted);
    assert!(device.drive.is_empty() && device.port.root.as_os_str().is_empty());
    assert_eq!(device.profile_matches.len(), 1);
    f.detached(1)?;

    let path = f.managed().join("CONF.TXT");
    fs::write(
        &path,
        fs::read_to_string(&path)?.replace("1af12ab4", "375f0497"),
    )?;
    let store = Store::new(f.tmp.path());
    fs::write(
        &store.shared,
        profiles::DEMO.replace("1af12ab4", "12345678"),
    )?;
    for _ in 0..3 {
        let idle = session.refresh_with(false, no_prompt, no_command)?;
        assert_eq!(idle.devices[0].address, "1af12ab4");
        assert!(idle.devices[0].profile_matches.is_empty());
    }
    let updated = session.refresh_with(true, no_prompt, f.cycle())?;
    assert_eq!(updated.devices[0].address, "375f0497");
    assert_eq!(updated.devices[0].port, device.port);
    f.detached(2)?;
    session.close_with(no_prompt, no_command, |_| panic!("already unmounted"))
}

#[test]
fn writes_noops_and_failed_changes_each_use_one_mount_and_refresh_before_release() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let state = session.refresh_with(false, no_prompt, f.cycle())?;
    let device = state.devices[0].clone();
    let set = |i: usize| (device.clone(), Change::Set(state.profiles[i].clone()));
    let (_, noop) = session.change_with(set(0), no_prompt, f.cycle())?;
    assert!(!noop.changed);
    f.detached(2)?;
    let (port, outcome) = session.change_with(set(1), no_prompt, f.cycle())?;
    assert!(outcome.changed && outcome.replug);
    assert_eq!(port, device.port);
    let refreshed = session.refresh_with(false, no_prompt, no_command)?;
    assert_eq!(refreshed.devices[0].address, "375f0497");
    assert_eq!(refreshed.devices[0].port, port);
    f.detached(3)?;
    let err = session
        .change_with(set(2), no_prompt, f.cycle())
        .unwrap_err();
    assert!(err.to_string().contains("已变化"));
    f.detached(4)?;
    let latest = session.state()?.devices.remove(0);
    assert_eq!(latest.address, "375f0497");
    // Synthetic sysfs exposes only diskseq. Undo must work across mounts
    // of this disk, and expire even on an otherwise identical replacement.
    assert_eq!(latest.undo.address.as_deref(), Some("1af12ab4"));
    let (_, restored) = session.change_with((latest, Change::Undo), no_prompt, f.cycle())?;
    assert!(restored.changed);
    let original = session.state()?.devices.remove(0);
    assert_eq!(original.address, "1af12ab4");
    assert_eq!(original.undo.address.as_deref(), Some("375f0497"));
    f.detached(5)?;
    f.sequence(2)?;
    let replacement = session.refresh_with(false, no_prompt, f.cycle())?;
    assert!(replacement.devices[0].undo.address.is_none());
    f.detached(6)?;
    Ok(())
}

#[test]
fn same_port_and_serial_replacement_discards_snapshot_and_rejects_queued_write() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let first = session.refresh_with(false, no_prompt, f.cycle())?;
    let old = first.devices[0].clone();
    f.sequence(2)?;
    let path = f.managed().join("CONF.TXT");
    fs::write(
        &path,
        fs::read_to_string(&path)?.replace("1af12ab4", "12345678"),
    )?;
    let second = session.refresh_with(false, no_prompt, f.cycle())?;
    assert_ne!(old.port, second.devices[0].port);
    assert_eq!(second.devices[0].address, "12345678");
    let stale = (old, Change::Set(first.profiles[1].clone()));
    assert!(session.change_with(stale, no_prompt, no_command).is_err());
    assert!(!f.tmp.path().join("backups").exists());
    fs::remove_file(f.sys.join(key(f.dev)))?;
    assert!(session
        .refresh_with(false, no_prompt, no_command)?
        .devices
        .is_empty());
    f.add("1-1", "sda", f.dev, SN)?;
    assert_eq!(
        session
            .refresh_with(false, no_prompt, f.cycle())?
            .devices
            .len(),
        1
    );
    f.detached(3)
}

#[test]
fn no_connection_identity_only_allows_writes_to_the_same_existing_mount() -> Result<()> {
    let f = Fixture::new()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let first = session.refresh_with(false, no_prompt, f.cycle())?;
    let d = &first.devices[0];
    assert!(!d.ready && d.issue.contains("跨挂载"));
    assert_eq!(d.address, "1af12ab4");
    let mut forged = d.clone();
    forged.ready = true;
    assert!(session
        .change_with((forged, Change::Undo), no_prompt, no_command)
        .is_err());
    let lock = files::session_lock(f.tmp.path())?;
    f.command(Action::Mount, &f.managed())?;
    drop(lock);
    assert!(!session.refresh_with(false, no_prompt, no_command)?.devices[0].ready);
    let updated = session.refresh_with(true, no_prompt, no_command)?;
    assert!(updated.devices[0].ready);
    assert_eq!(updated.devices[0].mount, MountStatus::Existing);
    session.close_with(no_prompt, no_command, |_| panic!())
}

#[test]
fn quitting_during_mount_finishes_and_releases_that_disk_and_skips_the_next() -> Result<()> {
    let f = Fixture::connected()?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    let all = Filter::default();
    let closing = AtomicBool::new(false);
    let mut session = f.session(&all);
    session.closing = &closing;
    session.refresh_with(false, no_prompt, |_, op, _, root| {
        closing.store(true, Ordering::Relaxed);
        f.command(op, root)
    })?;
    f.detached(1)?;
    session.close_with(no_prompt, no_command, |_| panic!())
}

#[test]
fn existing_external_legacy_and_registered_mounts_are_never_adopted_or_polled_for_config(
) -> Result<()> {
    for kind in ["desktop", "legacy", "registered"] {
        let f = Fixture::connected()?;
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
        let change = (
            state.devices[0].clone(),
            Change::Set(state.profiles[1].clone()),
        );
        assert!(
            session
                .change_with(change, no_prompt, no_command)?
                .1
                .changed
        );
        fs::write(root.join("CONF.TXT"), "invalid")?;
        assert!(session.refresh_with(false, no_prompt, no_command)?.devices[0].ready);
        let updated = session.refresh_with(true, no_prompt, no_command)?;
        assert!(!updated.devices[0].ready);
        session.close_with(no_prompt, no_command, |_| panic!("nothing to unmount"))?;
        assert_eq!(f.volumes().table()?.len(), 1);
    }
    Ok(())
}

#[test]
fn unregistered_offline_mount_keeps_the_path_even_without_a_device_row() -> Result<()> {
    let f = Fixture::connected()?;
    f.stale(false)?;
    let all = Filter::default();
    let mut session = f.session(&all);
    for retry in [false, false, true] {
        let state = session.refresh_with(retry, no_prompt, no_command)?;
        assert!(state.devices.is_empty());
        assert!(state.warning.contains("无法清理离线挂载"));
        assert_eq!(state.mount_issues.len(), 1);
        assert_eq!(state.mount_issues[0].usb.bus_id, "1-1");
        assert_eq!(state.mount_issues[0].root, f.managed());
        assert!(serde_json::to_value(state)?.get("MountIssues").is_none());
    }
    fs::remove_file(f.sys.join(key(f.dev)))?;
    assert!(session.state()?.mount_issues.is_empty());
    Ok(())
}

#[test]
fn failed_probe_waits_for_r_and_does_not_block_other_operations() -> Result<()> {
    let f = Fixture::connected()?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let mut attempts = vec![];
    let mut run = |_: &Volumes, op, disk: Option<&Block>, root: &Path| {
        let bus = &disk.unwrap().usb.bus_id;
        attempts.push((bus.clone(), op));
        if bus == "1-2" {
            assert!(f.volumes().table()?.is_empty());
            bail!("busy");
        }
        f.command(op, root)
    };
    let first = session.refresh_with(false, no_prompt, &mut run)?;
    assert_eq!(first.devices.len(), 1);
    assert!(first.warning.contains("1-2") && first.warning.contains("按 R 重试"));
    assert_eq!(first.mount_issues.len(), 1);
    assert_eq!(first.mount_issues[0].usb.bus_id, "1-2");
    assert!(first.mount_issues[0]
        .root
        .ends_with("daplink-switch-1000-FAED-4873-0123ABCD-1-2"));
    let waiting = session.refresh_with(false, no_prompt, no_command)?;
    assert_eq!(waiting.warning, first.warning);
    session.change_with(
        (
            first.devices[0].clone(),
            Change::Set(first.profiles[1].clone()),
        ),
        no_prompt,
        &mut run,
    )?;
    session.refresh_with(true, no_prompt, &mut run)?;
    let a = ("1-1".to_owned(), Action::Mount);
    let b = ("1-1".to_owned(), Action::Unmount);
    let c = ("1-2".to_owned(), Action::Mount);
    assert_eq!(
        attempts,
        [
            a.clone(),
            b.clone(),
            c.clone(),
            a.clone(),
            b.clone(),
            a,
            b,
            c
        ]
    );
    fs::remove_file(f.sys.join(key(f.dev + 1)))?;
    assert!(session
        .refresh_with(false, no_prompt, no_command)?
        .warning
        .is_empty());
    Ok(())
}

#[test]
fn unique_selection_counts_unmounted_disks_before_mount_and_before_write() -> Result<()> {
    let f = Fixture::connected()?;
    let filter = serial(SN);
    let mut session = f.session(&filter);
    let state = session.refresh_with(false, no_prompt, f.cycle())?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    assert!(session.refresh_with(true, no_prompt, no_command).is_err());
    let err = session
        .change_with(
            (state.devices[0].clone(), Change::Undo),
            no_prompt,
            no_command,
        )
        .unwrap_err();
    assert!(err.to_string().contains("筛选条件匹配 2"));
    let by_bus = Filter {
        bus_id: Some("1-1".into()),
        ..filter
    };
    let mut pinned = f.session(&by_bus);
    assert_eq!(
        pinned
            .refresh_with(false, no_prompt, f.cycle())?
            .devices
            .len(),
        1
    );
    f.add("1-2", "sdb/sdb1", f.dev + 2, SN)?;
    f.add("1-2", "sdb/sdb2", f.dev + 3, SN)?;
    let state = f
        .session(&Filter::default())
        .refresh_with(false, no_prompt, f.cycle())?;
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
fn authentication_rechecks_identity_and_never_replays_a_write() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let allowed = Cell::new(false);
    let prompt = || {
        let _lock = files::session_lock(f.tmp.path())?;
        assert!(!allowed.replace(true));
        Ok(())
    };
    let state = session.refresh_with(false, prompt, |_, op, _, root| {
        if !allowed.get() {
            return Err(PasswordRequired.into());
        }
        f.command(op, root)
    })?;
    assert!(allowed.replace(false));
    f.detached(1)?;
    let mut commands = vec![];
    let (_, out) = session.change_with(
        (
            state.devices[0].clone(),
            Change::Set(state.profiles[1].clone()),
        ),
        prompt,
        |_, op, _, root| {
            commands.push(op);
            if op == Action::Unmount && !allowed.get() {
                return Err(PasswordRequired.into());
            }
            f.command(op, root)
        },
    )?;
    assert!(out.changed && allowed.get());
    assert_eq!(commands, [Action::Mount, Action::Unmount, Action::Unmount]);
    f.detached(2)?;

    let latest = session.state()?.devices.remove(0);
    let err = session
        .change_with(
            (latest, Change::Set(state.profiles[2].clone())),
            || f.sequence(2),
            |_, _, _, _| Err(PasswordRequired.into()),
        )
        .unwrap_err();
    assert!(format!("{err:#}").contains("待挂载设备已变化"));
    assert!(session.state()?.devices.is_empty());
    let new = session.refresh_with(false, no_prompt, f.cycle())?;
    assert_eq!(new.devices[0].address, "375f0497");
    f.detached(3)
}

#[test]
fn authorization_during_restart_only_retries_cleanup() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let state = session.refresh_with(false, no_prompt, f.cycle())?;
    session.activate = |_, _, _, restart| {
        restart(Restart::Unmount)?;
        panic!("cannot send a reset after dropping the write lock")
    };
    let authorized = Cell::new(false);
    let (_, result) = session.change_with(
        (
            state.devices[0].clone(),
            Change::Set(state.profiles[1].clone()),
        ),
        || {
            let _lock = files::session_lock(f.tmp.path())?;
            assert!(!authorized.replace(true));
            Ok(())
        },
        |_, op, _, root| {
            if op == Action::Unmount && !authorized.get() {
                return Err(PasswordRequired.into());
            }
            f.command(op, root)
        },
    )?;
    assert!(authorized.get() && result.changed && result.replug);
    let device = session.state()?.devices.remove(0);
    assert!(device.ready && device.address == "375f0497");
    assert_eq!(device.undo.address.as_deref(), Some("1af12ab4"));
    f.detached(2)
}

#[test]
fn release_failure_never_replays_activation_or_permits_a_reset() -> Result<()> {
    for hot in [false, true] {
        let f = Fixture::connected()?;
        let all = Filter::default();
        let mut session = f.session(&all);
        let state = session.refresh_with(false, no_prompt, f.cycle())?;
        session.activate = if hot {
            |_, _, _, _| Ok(Some("热切换".into()))
        } else {
            |_, _, _, restart| {
                restart(Restart::Unmount)?;
                panic!("cannot submit while the disk is busy")
            }
        };
        let mut unmounts = 0;
        let (_, outcome) = session.change_with(
            (
                state.devices[0].clone(),
                Change::Set(state.profiles[1].clone()),
            ),
            no_prompt,
            |_, op, _, root| match op {
                Action::Mount => f.command(op, root),
                Action::Unmount => {
                    unmounts += 1;
                    bail!("busy")
                }
            },
        )?;
        assert_eq!(unmounts, 1);
        assert!(outcome.changed && outcome.replug != hot && outcome.unmount_failed);
        let locked = session.state()?.devices.remove(0);
        assert!(!locked.ready && locked.mount == MountStatus::UnmountFailed);
        session.activate = |_, _, _, _| panic!("R must never activate");
        let released = session.refresh_with(true, no_prompt, |_, op, _, root| {
            assert_eq!(op, Action::Unmount);
            f.command(op, root)
        })?;
        assert!(released.devices[0].ready && released.warning.is_empty());
        f.detached(2)?;
    }
    Ok(())
}

#[test]
fn busy_after_write_locks_the_probe_and_r_only_retries_unmount() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let state = session.refresh_with(false, no_prompt, f.cycle())?;
    let change = || {
        (
            state.devices[0].clone(),
            Change::Set(state.profiles[1].clone()),
        )
    };
    let (port, out) = session.change_with(change(), no_prompt, |_, op, _, root| match op {
        Action::Mount => f.command(op, root),
        Action::Unmount => bail!("busy"),
    })?;
    assert!(out.changed && out.replug);
    let waiting = session.refresh_with(false, no_prompt, no_command)?;
    let d = &waiting.devices[0];
    assert_eq!(d.port, port);
    assert_eq!(d.address, "375f0497");
    assert!(!d.ready && d.issue.contains("请勿拔线") && d.issue.contains("busy"));
    assert_eq!(d.mount, MountStatus::UnmountFailed);
    assert!(session
        .change_with(change(), no_prompt, no_command)
        .is_err());
    let released = session.refresh_with(true, no_prompt, |_, op, _, root| {
        assert_eq!(op, Action::Unmount);
        f.command(op, root)
    })?;
    let d = &released.devices[0];
    assert!(d.ready && released.warning.is_empty());
    assert_eq!(d.mount, MountStatus::Unmounted);
    assert_eq!(d.port, port);
    assert_eq!(d.address, "375f0497");
    f.detached(2)?;
    session.close_with(no_prompt, no_command, |_| panic!())
}

#[test]
fn cleans_registered_blocker_on_reconnect_and_offline_residue_on_exit() -> Result<()> {
    let f = Fixture::connected()?;
    f.stale(true)?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let mut actions = vec![];
    let mut run = |_: &Volumes, op, disk: Option<&Block>, root: &Path| {
        actions.push(op);
        if op == Action::Unmount && disk.is_some() {
            bail!("busy");
        }
        f.command(op, root)
    };
    let state = session.refresh_with(false, no_prompt, &mut run)?;
    assert_eq!(state.devices[0].mount, MountStatus::UnmountFailed);
    fs::remove_file(f.sys.join(key(f.dev)))?;
    let state = session.refresh_with(false, no_prompt, no_command)?;
    assert!(state.devices.is_empty() && state.warning.contains("请勿拔线"));
    assert_eq!(state.mount_issues.len(), 1);
    assert_eq!(state.mount_issues[0].root, f.managed());
    assert_eq!(state.mount_issues[0].label, "卸载失败");
    let mut reports = vec![];
    session.close_with(no_prompt, &mut run, |msg| reports.push(msg.to_string()))?;
    assert_eq!(reports, ["Bus 1-1 配置盘已卸载。"]);
    assert_eq!(
        actions,
        [
            Action::Unmount,
            Action::Mount,
            Action::Unmount,
            Action::Unmount
        ]
    );
    f.detached(1)
}

#[test]
fn another_sessions_new_registration_never_authorizes_our_cleanup() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    session.refresh_with(false, no_prompt, |_, op, _, root| match op {
        Action::Mount => f.command(op, root),
        Action::Unmount => bail!("busy"),
    })?;
    let original = fs::read_to_string(&f.table)?;
    fs::write(&f.table, original.replace("52 2 ", "93 2 "))?;
    let v = f.volumes();
    v.register(UID, &f.select(&all)?, &v.table()?[0])?;
    let state = session.refresh_with(true, no_prompt, no_command)?;
    assert_eq!(state.devices[0].mount, MountStatus::UnmountFailed);
    assert!(state.devices[0].issue.contains("已被替换"));
    let err = session
        .close_with(no_prompt, no_command, |_| panic!())
        .unwrap_err();
    assert!(err.to_string().contains("已被替换"));
    assert_eq!(v.table()?[0].id, 93);
    Ok(())
}

#[test]
fn a_busy_mount_does_not_prevent_cleanup_of_other_disks() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let state = session.refresh_with(
        false,
        || bail!("cancel"),
        |_, op, _, root| match op {
            Action::Mount => f.command(op, root),
            Action::Unmount => Err(PasswordRequired.into()),
        },
    )?;
    assert!(state.devices[0].issue.contains("cancel"));
    // An offline mount left by another probe in this TUI.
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
    session.pending.push(Owned {
        disk: old,
        mount,
        rollback: false,
        error: "busy".into(),
    });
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

#[test]
fn failed_verification_rollback_only_retries_on_the_original_live_disk() -> Result<()> {
    for replacement in [false, true] {
        let f = Fixture::connected()?;
        let all = Filter::default();
        let mut session = f.session(&all);
        let initial = session.refresh_with(false, no_prompt, |_, op, _, root| match op {
            Action::Mount => {
                f.command(op, root)?;
                Ok(fs::write(root.join("CONF.TXT"), "invalid")?)
            }
            Action::Unmount => bail!("busy"),
        })?;
        assert!(initial.warning.contains("请勿拔线"));
        assert!(initial.devices.is_empty() && !f.volumes().records.exists());
        if replacement {
            f.sequence(2)?;
            let err = session
                .close_with(no_prompt, no_command, |_| panic!())
                .unwrap_err();
            assert!(err.to_string().contains("设备已变化"));
        } else {
            let state = session.refresh_with(true, no_prompt, |_, op, _, root| {
                assert_eq!(op, Action::Unmount);
                f.command(op, root)
            })?;
            assert!(state.devices.is_empty());
            assert!(!state.warning.contains("请勿拔线"));
            assert!(f.volumes().table()?.is_empty());
            session.close_with(no_prompt, no_command, |_| panic!())?;
        }
    }
    Ok(())
}
