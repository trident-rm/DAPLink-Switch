use super::*;

#[test]
fn cli_set_and_undo_each_use_one_mount_and_return_the_verified_configuration() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let mut session = f.session(&all);
    let central = session.engine().local_state().profiles[1].clone();
    session.activate = |_, _, _, _| Ok(Some("热切换".into()));
    let (out, state) = session.write_with(
        Change::SetById(central, "central".into()),
        |d| {
            assert_eq!(d.address, "1af12ab4");
            Ok(())
        },
        no_prompt,
        f.cycle(),
    )?;
    assert!(out.changed && !out.replug);
    let device = &state.devices[0];
    assert_eq!(device.address, "375f0497");
    assert_eq!(device.undo.address.as_deref(), Some("1af12ab4"));
    assert_eq!(device.profile_matches[0].id, "central");
    assert_eq!(device.mount, MountStatus::Unmounted);
    assert!(device.drive.is_empty() && device.ready);
    assert_eq!(serde_json::to_value(device)?["MountStatus"], "unmounted");
    f.detached(1)?;

    let mut next = f.session(&all);
    next.activate = |_, _, _, _| Ok(None);
    let (undo, state) = next.write_with(Change::Undo, |_| Ok(()), no_prompt, f.cycle())?;
    assert!(undo.changed && undo.replug);
    assert_eq!(state.devices[0].address, "1af12ab4");
    f.detached(2)
}

#[test]
fn cli_counts_all_matching_disks_before_mount_and_before_write() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    let session = f.session(&all);
    let central = session.engine().local_state().profiles[1].clone();
    let set = || Change::SetById(central.clone(), "central".into());
    // Another device appears between the initial read and the write.
    let err = session
        .write_with(
            set(),
            |_| f.add("1-2", "sdb", f.dev + 1, SN),
            no_prompt,
            f.cycle(),
        )
        .err()
        .expect("a second unmounted candidate must block a write");
    assert!(err.to_string().contains("1-2"), "{err:#}");
    f.detached(1)?;
    {
        let _lock = files::session_lock(f.tmp.path())?;
        f.command(Action::Mount, &f.managed())?;
    }
    for filter in [&all, &serial(SN)] {
        let err = f
            .session(filter)
            .write_with(set(), |_| Ok(()), no_prompt, no_command)
            .err()
            .expect("already mounted does not take priority");
        assert!(
            err.to_string().contains("1-1") && err.to_string().contains("1-2"),
            "{err:#}"
        );
    }
    let bus = Filter {
        bus_id: Some("1-1".into()),
        ..serial(SN)
    };
    let (out, state) = f
        .session(&bus)
        .write_with(set(), |_| Ok(()), no_prompt, no_command)?;
    assert!(out.changed);
    assert_eq!(state.devices[0].mount, MountStatus::Existing);
    assert_eq!(state.devices[0].usb.bus_id, "1-1");
    assert_eq!(f.volumes().table()?.len(), 1);
    Ok(())
}

#[test]
fn cli_releases_the_volume_on_a_failed_precondition_and_a_noop() -> Result<()> {
    let f = Fixture::connected()?;
    let filter = Filter::default();
    let mut session = f.session(&filter);
    let profiles = session.engine().local_state().profiles;
    session.activate = |_, _, _, _| panic!("must not activate after a failed check");
    let err = session
        .write_with(
            Change::SetById(profiles[1].clone(), "central".into()),
            |_| bail!("unexpected rate"),
            no_prompt,
            f.cycle(),
        )
        .err()
        .expect("stale precondition");
    assert!(format!("{err:#}").contains("unexpected rate"));
    f.detached(1)?;

    let mut session = f.session(&filter);
    session.activate = |_, _, _, _| panic!("must not activate a no-op");
    let (out, state) = session.write_with(
        Change::SetById(profiles[0].clone(), "trident".into()),
        |_| Ok(()),
        no_prompt,
        f.cycle(),
    )?;
    assert!(!out.changed && !out.replug);
    assert_eq!(state.devices[0].mount, MountStatus::Unmounted);
    assert!(state.devices[0].undo.address.is_none());
    f.detached(2)
}

#[test]
fn cli_rechecks_unfiltered_selection_after_sudo_before_mounting() -> Result<()> {
    let f = Fixture::connected()?;
    let mut attempts = 0;
    let err = f
        .session(&Filter::default())
        .write_with(
            Change::Undo,
            |_| panic!("unexpected read"),
            || {
                let _lock = files::session_lock(f.tmp.path())?;
                f.add("1-2", "sdb", f.dev + 1, SN)
            },
            |_, _, _, _| {
                attempts += 1;
                Err(PasswordRequired.into())
            },
        )
        .err()
        .expect("must not continue after the selection changes");
    assert!(format!("{err:#}").contains("1-2"), "{err:#}");
    assert_eq!(attempts, 1);
    assert!(f.volumes().table()?.is_empty());
    Ok(())
}

#[test]
fn cli_unmount_failure_preserves_the_write_and_gives_a_cli_recovery_command() -> Result<()> {
    let f = Fixture::connected()?;
    let filter = serial(SN);
    let mut session = f.session(&filter);
    let central = session.engine().local_state().profiles[1].clone();
    session.activate = |_, _, _, restart| {
        restart(Restart::Unmount)?;
        panic!("cannot restart with a busy volume");
    };
    let (out, state) = session.write_with(
        Change::SetById(central, "central".into()),
        |_| Ok(()),
        no_prompt,
        |_, op, _, root| match op {
            Action::Mount => f.command(op, root),
            Action::Unmount => bail!("busy"),
        },
    )?;
    assert!(out.changed && out.replug && out.unmount_failed);
    assert!(out.message.contains("已写入并校验") && out.message.contains("请勿拔线"));
    assert!(out.message.contains("dap unmount --busid 1-1") && !out.message.contains("按 R"));
    let d = &state.devices[0];
    assert_eq!(d.address, "375f0497");
    assert!(!d.ready && d.drive == f.managed().to_string_lossy());
    assert!(d.issue.contains("busy") && !d.issue.contains("按 R"));
    assert_eq!(serde_json::to_value(d)?["MountStatus"], "unmount_failed");
    assert_eq!(f.volumes().table()?.len(), 1);
    Ok(())
}

#[test]
fn cli_keeps_the_verified_file_when_activation_loses_the_device() -> Result<()> {
    let f = Fixture::connected()?;
    let filter = serial(SN);
    let mut session = f.session(&filter);
    let central = session.engine().local_state().profiles[1].clone();
    session.activate = |port, _, _, _| {
        fs::remove_file(port.path())?;
        fs::remove_file(
            port.root
                .parent()
                .unwrap()
                .join("sys")
                .join(key(port.dev.unwrap())),
        )?;
        bail!("回执丢失")
    };
    let (out, state) = session.write_with(
        Change::SetById(central, "central".into()),
        |_| Ok(()),
        no_prompt,
        |_, op, _, root| f.command(op, root),
    )?;
    assert!(out.changed && out.replug && out.message.contains("回执丢失"));
    assert_eq!(state.devices[0].address, "375f0497");
    assert!(!state.devices[0].ready && state.devices[0].undo.address.is_none());
    f.detached(1)
}

#[test]
fn cli_releases_both_temporary_mounts_on_a_verified_restart() -> Result<()> {
    let f = Fixture::connected()?;
    let filter = serial(SN);
    let mut session = f.session(&filter);
    let central = session.engine().local_state().profiles[1].clone();
    session.activate = |_, _, _, restart| {
        restart(Restart::Unmount)?;
        restart(Restart::Poll)?;
        restart(Restart::Poll)?;
        Ok(Some("主机已重启".into()))
    };
    session.reconnect = |v, old, _| {
        assert!(v.table()?.is_empty());
        fs::write(Path::new(&old.identity).join("diskseq"), "2")?;
        Ok(block(v.sys, old.dev.unwrap()))
    };
    let (out, state) = session.write_with(
        Change::SetById(central, "central".into()),
        |_| Ok(()),
        no_prompt,
        |_, op, _, root| f.command(op, root),
    )?;
    let d = &state.devices[0];
    assert!(out.changed && !out.replug && !out.unmount_failed);
    assert!(d.ready && d.drive.is_empty() && d.undo.address.is_none());
    assert_eq!(d.mount, MountStatus::Unmounted);
    assert_eq!(d.address, "375f0497");
    f.detached(2)
}

#[test]
fn cli_reports_an_external_mount_after_restart_without_releasing_it() -> Result<()> {
    let f = Fixture::connected()?;
    let filter = serial(SN);
    let mut session = f.session(&filter);
    let central = session.engine().local_state().profiles[1].clone();
    session.activate = |_, _, _, restart| {
        restart(Restart::Unmount)?;
        restart(Restart::Poll)?;
        Ok(Some("主机已重启".into()))
    };
    session.reconnect = |v, old, _| {
        fs::write(Path::new(&old.identity).join("diskseq"), "2")?;
        let desktop = v.run.join("desktop");
        fs::rename(&old.root, &desktop)?;
        fs::write(
            v.table,
            format!(
                "72 2 {} / {} rw - vfat /dev/sda rw\n",
                key(old.dev.unwrap()),
                desktop.display()
            ),
        )?;
        Ok(None)
    };
    let (out, state) = session.write_with(
        Change::SetById(central, "central".into()),
        |_| Ok(()),
        no_prompt,
        f.cycle(),
    )?;
    let d = &state.devices[0];
    assert!(out.changed && !out.replug && !out.message.contains("已卸载"));
    assert_eq!(d.drive, f.tmp.path().join("desktop").to_string_lossy());
    assert_eq!(d.address, "375f0497");
    assert!(d.undo.address.is_none());
    assert_eq!(serde_json::to_value(d)?["MountStatus"], "existing");
    assert_eq!(f.volumes().table()?.len(), 1);
    Ok(())
}

#[test]
fn cli_does_not_claim_a_borrowed_mount_was_released_on_scan_failure() -> Result<()> {
    let f = Fixture::connected()?;
    let all = Filter::default();
    f.mounted(&f.managed())?;
    let mut session = f.session(&all);
    let central = session.engine().local_state().profiles[1].clone();
    session.activate = |port, _, _, _| {
        fs::remove_file(port.root.parent().unwrap().join("mountinfo"))?;
        Ok(None)
    };
    let (out, state) = session.write_with(
        Change::SetById(central, "central".into()),
        |_| Ok(()),
        no_prompt,
        no_command,
    )?;
    let d = &state.devices[0];
    assert_eq!(d.address, "375f0497");
    assert!(!d.ready && d.mount == MountStatus::Existing);
    assert_eq!(d.drive, f.managed().to_string_lossy());
    assert!(out.changed && out.message.contains("核对") && !out.message.contains("已卸载"));
    Ok(())
}
