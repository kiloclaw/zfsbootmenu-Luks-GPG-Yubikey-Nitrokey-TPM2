//! The chroot's namespaces: checked before anything is asked, ended
//! after the shell instead of any unmount, and each chroot's its own; the
//! process ID namespace of its `proc`, probes and shell; and the
//! capabilities of its mode (SB18).

use pretty_assertions::assert_eq;
use zbm_platform::Command;
use zbm_tools::mount::table::MOUNTINFO;

use super::*;

#[test]
fn nothing_is_unmounted_and_the_namespace_ends_after_the_shell() {
    let fake = mounting();
    let shell = in_namespace_at(&fake, &["/bin/sh"]);
    open_on(&fake, "tank/ROOT/be").unwrap();
    assert_eq!(
        shell.lock().unwrap()[..],
        [
            ("/bin/sh -c exit 0".to_owned(), true),
            ("/bin/sh".to_owned(), true)
        ]
    );
    let lines = ran(&fake);
    assert_eq!(
        lines.last().map(String::as_str),
        Some("/bin/sh"),
        "{lines:#?}"
    );
    assert!(nothing_left_but_the_namespace_end(&fake), "{lines:#?}");
}

#[test]
fn a_refused_namespace_asks_imports_and_mounts_nothing() {
    let fake = machine("on");
    imported_read_only(&fake, true);
    locked(&fake, true);
    fake.processes.fail_namespaces();
    let error = open_on(&fake, "tank/ROOT/be").unwrap_err();
    assert!(matches!(error, ChrootError::Namespace(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        "unable to make the namespaces of the chroot"
    );
    let why = std::error::Error::source(&error).map(ToString::to_string);
    assert_eq!(why.as_deref(), Some("permission denied"));
    assert!(!is_asked(&fake));
    assert_eq!(ran(&fake), Vec::<String>::new());
    assert_eq!(fake.processes.namespace_events(), []);
}

#[test]
fn two_chroots_of_one_dataset_each_end_their_own_namespace() {
    // Two chroots on one thread end in the reverse order, as a thread's
    // namespaces do: each goes back to the one it was made in.
    let fake = machine("off");
    let state = State::new(&fake.files, "/zfsbootmenu");
    let (system, settings) = (fake.system(), settings());
    let context = Context::new(system);
    let fs = "tank/ROOT/be".parse().unwrap();
    let first = prepare(&system, &context, &state, &settings, &fs).unwrap();
    let second = prepare(&system, &context, &state, &settings, &fs).unwrap();
    let ended = |fake: &FakeSystem| {
        fake.processes
            .namespace_events()
            .iter()
            .filter(|event| **event == NamespaceEvent::Ended)
            .count()
    };
    drop(second);
    // The first is still open, in its own namespace.
    assert!(fake.processes.in_namespace());
    assert_eq!(ended(&fake), 1);
    drop(first);
    assert!(!fake.processes.in_namespace());
    assert_eq!(ended(&fake), 2);
    let lines = ran(&fake);
    assert!(
        !lines.iter().any(|line| line.starts_with("umount")),
        "{lines:#?}"
    );
}

/// The commands `fake` ran that mount or are a shell, each with whether
/// it runs in a process ID namespace, and the capabilities it gives up.
fn confined(fake: &FakeSystem) -> Vec<(String, bool, u64)> {
    fake.runner
        .calls()
        .iter()
        .filter(|call| call.program() == "mount" || call.display().starts_with("/bin/"))
        .map(|call: &Command| {
            let pids = call.get_pid_namespace().is_some();
            (call.display(), pids, call.get_drop_capabilities())
        })
        .collect()
}

#[test]
fn the_proc_the_probe_and_the_shell_alone_run_in_the_process_id_namespace() {
    let fake = mounting();
    // Made after the mount namespace, before the root is mounted.
    let processes = fake.processes.clone();
    let at_root = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = Arc::clone(&at_root);
    fake.runner.first(move |command| {
        if command.display().starts_with("mount -o zfsutil") {
            *record.lock().unwrap() = processes.namespace_events();
        }
        None
    });
    open_on(&fake, "tank/ROOT/be").unwrap();
    assert_eq!(at_root.lock().unwrap()[..], namespaces_made());
    // Read/write: every capability is kept.
    let expected: Vec<(String, bool, u64)> = legacy_mounts()
        .into_iter()
        .chain(["/bin/sh -c exit 0".to_owned(), "/bin/sh".to_owned()])
        .map(|line| {
            let pids = line.starts_with("mount -t proc") || line.starts_with("/bin/");
            (line, pids, 0)
        })
        .collect();
    assert_eq!(confined(&fake), expected);
    assert!(nothing_left_but_the_namespace_end(&fake));
}

#[test]
fn a_read_only_chroot_and_a_snapshot_s_give_up_what_reaches_past_their_files() {
    let dropped = CapabilityPolicy::ReadOnly.dropped();
    for (readonly, fs) in [("on", "tank/ROOT/be"), ("off", "tank/ROOT/be@old")] {
        let fake = machine(readonly);
        open_on(&fake, fs).unwrap();
        let shells: Vec<_> = confined(&fake)
            .into_iter()
            .filter(|(line, _, _)| line.starts_with("/bin/"))
            .collect();
        assert_eq!(
            shells,
            [
                ("/bin/sh -c exit 0".to_owned(), true, dropped),
                ("/bin/sh".to_owned(), true, dropped)
            ],
            "{fs}"
        );
        // Its `/proc/sys` and `sysfs` are read-only too.
        let lines = ran(&fake);
        let at = if readonly == "on" { MP } else { SNAPSHOT_MP };
        for line in [
            format!("mount -o remount,bind,ro {at}/proc/sys"),
            format!("mount -t sysfs -o ro sys {at}/sys"),
        ] {
            assert!(lines.contains(&line), "{line} in {lines:#?}");
        }
    }
}

#[test]
fn a_read_only_chroot_has_no_proc_whose_sys_stays_writable() {
    let remount = format!("mount -o remount,bind,ro {MP}/proc/sys");
    let detach = format!("detach {MP}/proc");
    let detached = "* /proc is not mounted: its sys could not be made read-only\n";
    // The bind is unmounted, which leaves the `proc`'s own `sys`, and the
    // `proc` is detached.
    let fake = machine("on");
    fake.files.mount_calls(true);
    fake.runner.respond(&remount, 32, "");
    open_on(&fake, "tank/ROOT/be").unwrap();
    let made = fake.files.mounts_made();
    let unmount = format!("umount {MP}/proc/sys");
    assert_eq!(
        made.iter().rev().take(2).collect::<Vec<_>>(),
        [&detach, &unmount]
    );
    let shown = decolorize(&fake.console.output_text());
    assert!(shown.contains(detached), "{shown}");
    assert!(!shown.contains("/proc/sys is mounted"), "{shown}");
    // One that is a link is left alone, and said; the `proc` goes too.
    let fake = machine("on");
    fake.files.mount_calls(true);
    fake.files.symlink(format!("{MP}/proc/sys"), "/etc");
    open_on(&fake, "tank/ROOT/be").unwrap();
    let lines = ran(&fake);
    assert!(
        !lines.iter().any(|line| line.contains("proc/sys")),
        "{lines:#?}"
    );
    assert_eq!(fake.files.mounts_made().last(), Some(&detach));
    let shown = decolorize(&fake.console.output_text());
    assert!(
        shown.contains("* /proc/sys is not mounted: it is a link to /etc\n"),
        "{shown}"
    );
    assert!(shown.contains(detached), "{shown}");
}

#[test]
fn a_read_only_chroot_whose_proc_cannot_go_is_refused_before_its_programs() {
    // The bind stays read/write, and the `proc` cannot be detached.
    let fake = machine("on");
    fake.files.mount_calls(false);
    fake.runner
        .respond(&format!("mount -o remount,bind,ro {MP}/proc/sys"), 32, "");
    fake.runner
        .respond(&format!("umount {MP}/proc/sys"), 32, "");
    let error = open_on(&fake, "tank/ROOT/be").unwrap_err();
    assert!(matches!(error, ChrootError::Start(_)), "{error:?}");
    assert_eq!(
        fake.files.mounts_made().last(),
        Some(&format!("detach {MP}/proc"))
    );
    let lines = ran(&fake);
    assert!(
        !lines.iter().any(|line| line.starts_with("/bin/")),
        "{lines:#?}"
    );
    let events = fake.processes.namespace_events();
    assert_eq!(
        events,
        [&namespaces_made()[..], &[NamespaceEvent::Ended]].concat()
    );
}

#[test]
fn a_refused_process_id_namespace_mounts_nothing() {
    let fake = machine("off");
    let copy =
        "33 1 0:50 / /zfsbootmenu/environments/tank/ROOT/other/mnt ro - zfs tank/ROOT/other ro\n";
    fake.files.file(MOUNTINFO, copy);
    fake.files.mount_calls(true);
    fake.processes.fail_pid_namespaces();
    let error = open_on(&fake, "tank/ROOT/be").unwrap_err();
    assert!(matches!(error, ChrootError::Namespace(_)), "{error:?}");
    // The copies were detached in the mount namespace, which ended; the
    // root was not mounted.
    assert_eq!(
        fake.files.mounts_made(),
        ["detach /zfsbootmenu/environments/tank/ROOT/other/mnt"]
    );
    assert_eq!(ran(&fake), Vec::<String>::new());
    assert_eq!(
        fake.processes.namespace_events(),
        [
            NamespaceEvent::Probed(true),
            NamespaceEvent::Entered,
            NamespaceEvent::Ended
        ]
    );
}
