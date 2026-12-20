use super::*;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use zbm_platform::exec::{Command, Runner, Stream};
use zbm_platform::secret::Secret;
use zbm_platform::{Clock, Console, FileKind, Files, Processes, Signal};

fn path(text: &str) -> PathBuf {
    PathBuf::from(text)
}

#[test]
fn prefixes_special_files_and_defaults() {
    let files = FakeFiles::default();
    files.file("/boot/vmlinuz", "MZ and more");
    files.socket("/run/socket").block_device("/dev/sda");

    assert_eq!(files.read_prefix(&path("/boot/vmlinuz"), 2).unwrap(), b"MZ");
    assert!(files.read_prefix(&path("/boot/missing"), 2).is_err());
    assert_eq!(
        files.metadata(&path("/run/socket")).unwrap().kind,
        FileKind::Socket
    );
    assert_eq!(
        files.metadata(&path("/dev/sda")).unwrap().kind,
        FileKind::BlockDevice
    );
    assert!(FakeSystem::default().kmsg().is_empty());
}

#[test]
fn files_behave_like_a_file_system() {
    let files = FakeFiles::new();
    files.file("/zfsbootmenu/bootfs", "tank/ROOT/one\n");
    assert_eq!(
        files.read_to_string(&path("/zfsbootmenu/bootfs")).unwrap(),
        "tank/ROOT/one\n"
    );
    assert!(files.is_dir(&path("/zfsbootmenu")));
    assert_eq!(
        files.read(&path("/missing")).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        files.write(&path("/missing/file"), b"").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        files
            .write(&path("/zfsbootmenu/bootfs/x"), b"")
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotADirectory
    );
    assert_eq!(
        files.read(&path("/zfsbootmenu")).unwrap_err().kind(),
        io::ErrorKind::IsADirectory
    );
    assert_eq!(
        files.read(&path("relative")).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );

    files
        .append(&path("/zfsbootmenu/degraded"), b"tank\n")
        .unwrap();
    files
        .append(&path("/zfsbootmenu/degraded"), b"data\n")
        .unwrap();
    files
        .write(&path("/zfsbootmenu/bootfs"), b"tank/ROOT/two\n")
        .unwrap();
    assert_eq!(files.text("/zfsbootmenu/degraded").unwrap(), "tank\ndata\n");
    assert_eq!(
        files.text("/zfsbootmenu/bootfs").unwrap(),
        "tank/ROOT/two\n"
    );
    assert_eq!(
        files.operations(),
        [
            FileOperation::Append(path("/zfsbootmenu/degraded"), b"tank\n".to_vec()),
            FileOperation::Append(path("/zfsbootmenu/degraded"), b"data\n".to_vec()),
            FileOperation::Write(path("/zfsbootmenu/bootfs"), b"tank/ROOT/two\n".to_vec()),
        ]
    );
}

#[test]
fn directories_list_sort_and_lock() {
    let files = FakeFiles::new();
    for name in ["b", "B", "10-x", "9-y"] {
        files.file(format!("/hooks/{name}"), "");
    }
    files.dir("/hooks/sub");
    files.file("/hooks/sub/deeper", "");
    assert_eq!(
        files.read_dir(&path("/hooks")).unwrap(),
        ["10-x", "9-y", "B", "b", "sub"]
    );
    assert_eq!(
        files.read_dir(&path("/hooks/b")).unwrap_err().kind(),
        io::ErrorKind::NotADirectory
    );

    files.create_dir(&path("/hooks/lock")).unwrap();
    assert_eq!(
        files.create_dir(&path("/hooks/lock")).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        files.remove_dir(&path("/hooks/sub")).unwrap_err().kind(),
        io::ErrorKind::DirectoryNotEmpty
    );
    files.remove_dir(&path("/hooks/lock")).unwrap();
    assert_eq!(
        files.remove_dir(&path("/hooks/b")).unwrap_err().kind(),
        io::ErrorKind::NotADirectory
    );
    assert_eq!(
        files.remove_file(&path("/hooks/sub")).unwrap_err().kind(),
        io::ErrorKind::IsADirectory
    );
    files.remove_file(&path("/hooks/b")).unwrap();
    assert!(!files.exists(&path("/hooks/b")));

    files.create_dir_all(&path("/a/b/c")).unwrap();
    files.create_dir_all(&path("/a/b/c")).unwrap();
    assert!(files.is_dir(&path("/a/b/c")));
    assert_eq!(
        files
            .create_dir_all(&path("/hooks/B/x"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
}

#[test]
fn links_resolve_like_readlink() {
    let files = FakeFiles::new();
    files.file("/pool/keys/key.bin", "key");
    files.symlink("/pool/link", "keys/key.bin");
    files.symlink("/pool/escape", "../etc/shadow");
    files.symlink("/pool/dirlink", "/pool/keys");
    files.symlink("/loop", "/loop");
    files.file("/etc/shadow", "");
    assert_eq!(files.read(&path("/pool/link")).unwrap(), b"key");
    assert_eq!(
        files.read_link(&path("/pool/link")).unwrap(),
        path("keys/key.bin")
    );
    assert_eq!(
        files
            .read_link(&path("/pool/dirlink/key.bin"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        files.read_link(&path("/pool/none")).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        files
            .canonicalize(&path("/pool/./dirlink/../keys/key.bin"))
            .unwrap(),
        path("/pool/keys/key.bin")
    );
    assert_eq!(
        files.canonicalize(&path("/pool/escape")).unwrap(),
        path("/etc/shadow")
    );
    assert_eq!(
        files
            .canonicalize(&path("/pool/missing"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    assert!(files.read(&path("/loop")).is_err());
    // Removing a link removes the link, not its target.
    files.remove_file(&path("/pool/link")).unwrap();
    assert!(files.exists(&path("/pool/keys/key.bin")));
    // An unmount or detach of a link is made and refused, as
    // `UMOUNT_NOFOLLOW` makes the kernel refuse it; the link's target is
    // not unmounted.
    files.mount_calls(true);
    for call in [Files::unmount, Files::detach] {
        let error = call(&files, &path("/pool/dirlink")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        call(&files, &path("/pool/keys")).unwrap();
    }
    assert_eq!(
        files.mounts_made(),
        [
            "umount /pool/dirlink",
            "umount /pool/keys",
            "detach /pool/dirlink",
            "detach /pool/keys"
        ]
    );
}

#[test]
fn metadata_modes_and_times() {
    let files = FakeFiles::new();
    files.file_with_mode("/hooks/10-run", "#!/bin/sh\n", 0o755);
    files.file("/hooks/20-skip", "");
    let metadata = files.metadata(&path("/hooks/10-run")).unwrap();
    assert_eq!(metadata.kind, FileKind::File);
    assert_eq!(metadata.len, 10);
    assert!(metadata.is_executable());
    assert!(
        !files
            .metadata(&path("/hooks/20-skip"))
            .unwrap()
            .is_executable()
    );
    files.set_mode(&path("/hooks/10-run"), 0).unwrap();
    assert!(
        !files
            .metadata(&path("/hooks/10-run"))
            .unwrap()
            .is_executable()
    );
    assert_eq!(
        files.metadata(&path("/dev/kmsg")).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    files.device("/dev/kmsg");
    assert_eq!(
        files.metadata(&path("/dev/kmsg")).unwrap().kind,
        FileKind::CharDevice
    );

    // Every change is one second later than the one before.
    files.write(&path("/older"), b"").unwrap();
    files.write(&path("/newer"), b"").unwrap();
    let older = files.metadata(&path("/older")).unwrap().modified;
    let newer = files.metadata(&path("/newer")).unwrap().modified;
    assert_eq!(newer.duration_since(older).unwrap(), Duration::from_secs(1));
    files.set_modified("/older", SystemTime::UNIX_EPOCH);
    assert_eq!(
        files.metadata(&path("/older")).unwrap().modified,
        SystemTime::UNIX_EPOCH
    );
}

#[test]
fn sized_files_and_regular_reads() {
    let files = FakeFiles::new();
    files
        .sized("/boot/huge.img", 2 << 30)
        .file("/boot/small.kcl", "quiet\n")
        .symlink("/boot/link.kcl", "small.kcl")
        .fifo("/boot/fifo.kcl");
    let metadata = files.metadata(&path("/boot/huge.img")).unwrap();
    assert_eq!((metadata.kind, metadata.len), (FileKind::File, 2 << 30));
    let read = |name: &str, limit: u64| files.read_regular(&path(name), limit);
    assert_eq!(read("/boot/small.kcl", 6).unwrap(), b"quiet\n");
    let kind = |name: &str, limit: u64| read(name, limit).unwrap_err().kind();
    assert_eq!(kind("/boot/small.kcl", 5), io::ErrorKind::FileTooLarge);
    assert_eq!(kind("/boot/huge.img", 1 << 30), io::ErrorKind::FileTooLarge);
    assert_eq!(kind("/boot/fifo.kcl", 6), io::ErrorKind::InvalidInput);
    assert_eq!(kind("/boot", 6), io::ErrorKind::InvalidInput);
    assert_eq!(kind("/boot/missing", 6), io::ErrorKind::NotFound);
    // A link at the last name is not followed: ELOOP, as O_NOFOLLOW gives.
    let error = read("/boot/link.kcl", 6).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(40), "{error}");
}

#[test]
fn a_given_size_moves_with_its_file_and_goes_when_it_is_rewritten() {
    let files = FakeFiles::new();
    let len = |name: &str| files.metadata(&path(name)).unwrap().len;
    files
        .sized("/a", 2 << 30)
        .sized("/b", 2 << 30)
        .sized("/c", 2 << 30);
    files.file("/a", "x");
    files.write(&path("/b"), b"yz").unwrap();
    files.rename(&path("/c"), &path("/d")).unwrap();
    assert_eq!((len("/a"), len("/b"), len("/d")), (1, 2, 2 << 30));
    files.remove_file(&path("/d")).unwrap();
    files.write(&path("/d"), b"new").unwrap();
    assert_eq!(len("/d"), 3);
}

#[test]
fn renames_move_whole_trees_and_replace_files() {
    let files = FakeFiles::new();
    files.file("/a/dir/file", "x");
    files.rename(&path("/a/dir"), &path("/a/moved")).unwrap();
    assert_eq!(files.text("/a/moved/file").unwrap(), "x");
    assert!(!files.exists(&path("/a/dir")));

    files.file("/state/kernels", "old");
    files.replace(&path("/state/kernels"), b"new").unwrap();
    assert_eq!(files.text("/state/kernels").unwrap(), "new");
    assert_eq!(files.read_dir(&path("/state")).unwrap(), ["kernels"]);
    assert_eq!(
        files
            .rename(&path("/missing"), &path("/a/x"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        files
            .rename(&path("/state/kernels"), &path("/a"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::IsADirectory
    );
    files
        .copy(&path("/state/kernels"), &path("/state/copy"))
        .unwrap();
    assert_eq!(files.text("/state/copy").unwrap(), "new");
}

#[test]
fn injected_failures() {
    let files = FakeFiles::new();
    files.dir("/zfsbootmenu");
    files.fail("/zfsbootmenu/bootfs", io::ErrorKind::StorageFull);
    assert_eq!(
        files
            .write(&path("/zfsbootmenu/bootfs"), b"x")
            .unwrap_err()
            .kind(),
        io::ErrorKind::StorageFull
    );
    assert!(files.operations().is_empty());
    files.fail("/zfsbootmenu", io::ErrorKind::PermissionDenied);
    assert!(files.read_dir(&path("/zfsbootmenu")).is_err());
    assert!(files.paths().contains(&path("/zfsbootmenu")));
}

#[test]
fn the_clock_moves_only_when_asked() {
    let clock = FakeClock::new();
    assert_eq!(clock.now(), Duration::ZERO);
    clock.sleep(Duration::from_secs(5));
    clock.advance(Duration::from_millis(500));
    let other = clock.clone();
    assert_eq!(other.now(), Duration::from_millis(5500));
    assert_eq!(clock.sleeps(), [Duration::from_secs(5)]);
    assert_eq!(
        clock.wall(),
        SystemTime::UNIX_EPOCH + START + Duration::from_millis(5500)
    );
}

#[test]
fn the_console_plays_its_script() {
    let clock = FakeClock::new();
    let console = FakeConsole::new().with_clock(clock.clone());
    console.keys(b"\n").timeout().line("y").secret(b"hunter2");
    console.write(b"Booting in 10 seconds").unwrap();
    assert_eq!(
        console.read_key(Some(Duration::from_secs(1))).unwrap(),
        Some(b'\n')
    );
    assert_eq!(
        console.read_key(Some(Duration::from_secs(1))).unwrap(),
        None
    );
    assert_eq!(clock.now(), Duration::from_secs(1));
    assert_eq!(console.read_line().unwrap().as_deref(), Some("y"));
    assert_eq!(console.read_secret().unwrap().unwrap().expose(), b"hunter2");
    assert_eq!(console.read_secret().unwrap(), None);
    assert_eq!(console.read_key(None).unwrap(), None);
    assert_eq!(console.output_text(), "Booting in 10 seconds");
    console.set_size(50, 132);
    assert_eq!(console.size().unwrap().columns, 132);

    console.line("unread").push(ConsoleInput::End);
    assert_eq!(console.remaining().len(), 2);
}

#[test]
#[should_panic(expected = "the code reads a secret, but the script holds Line")]
fn the_console_fails_on_unexpected_reads() {
    let console = FakeConsole::new();
    console.line("text");
    let _ = console.read_secret();
}

#[test]
fn processes_record_signals() {
    let processes = FakeProcesses::new(100);
    assert_eq!(processes.id(), 100);
    processes.signal(200, Signal::User1).unwrap();
    processes.end(300);
    assert_eq!(
        processes
            .signal(300, Signal::Terminate)
            .unwrap_err()
            .raw_os_error(),
        Some(3)
    );
    assert_eq!(processes.signals(), [(200, Signal::User1)]);
}

#[test]
fn processes_record_namespaces() {
    let processes = FakeProcesses::default();
    let runner = FakeRunner::new();
    let watched = processes.clone();
    runner.on(move |_| {
        assert!(watched.in_namespace());
        None
    });
    processes.probe_namespaces(true).unwrap();
    assert!(!processes.in_namespace());
    let init = Command::new("zbm").arg("chroot-init");
    let mut namespace = processes.mount_namespace().unwrap();
    let space = namespace.pid_namespace(&init).unwrap();
    // A second process 1, or one in a namespace already, is refused, as
    // the real one refuses it.
    for init in [init.clone(), init.clone().pid_namespace(space.clone())] {
        let error = namespace.pid_namespace(&init).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
    runner
        .run(&Command::new("sh").pid_namespace(space))
        .unwrap();
    namespace.end().unwrap();
    assert!(!processes.in_namespace());
    // Dropped, a namespace ends too.
    drop(processes.mount_namespace().unwrap());
    assert_eq!(
        processes.namespace_events(),
        [
            NamespaceEvent::Probed(true),
            NamespaceEvent::Entered,
            NamespaceEvent::PidSpace(Box::new(init.clone())),
            NamespaceEvent::Ended,
            NamespaceEvent::Entered,
            NamespaceEvent::Ended,
        ]
    );

    let mut open = processes.mount_namespace().unwrap();
    processes.fail_namespaces();
    for refused in [
        processes.probe_namespaces(false).unwrap_err(),
        processes.mount_namespace().map(|_| ()).unwrap_err(),
        open.pid_namespace(&init).map(|_| ()).unwrap_err(),
    ] {
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    }
    drop(open);
    let events = processes.namespace_events();
    assert_eq!(
        events[6..],
        [NamespaceEvent::Entered, NamespaceEvent::Ended]
    );
}

#[test]
fn a_refused_pid_namespace_leaves_the_mount_namespace_and_the_probe() {
    use NamespaceEvent::{Ended, Entered, Probed};
    let processes = FakeProcesses::default();
    processes.fail_pid_namespaces();
    processes.probe_namespaces(true).unwrap();
    let mut namespace = processes.mount_namespace().unwrap();
    let refused = namespace.pid_namespace(&Command::new("init")).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    namespace.end().unwrap();
    assert_eq!(processes.namespace_events(), [Probed(true), Entered, Ended]);
}

#[test]
fn a_namespace_that_cannot_end_strands_the_thread() {
    let processes = FakeProcesses::default();
    assert!(processes.in_initial_mount_namespace());
    processes.fail_namespace_end();
    let error = processes.mount_namespace().unwrap().end().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert!(processes.in_namespace());
    assert!(!processes.in_initial_mount_namespace());
    // Only that end fails; the thread stays stranded.
    drop(processes.mount_namespace().unwrap());
    assert!(!processes.in_initial_mount_namespace());
    assert_eq!(
        processes.namespace_events(),
        [
            NamespaceEvent::Entered,
            NamespaceEvent::Entered,
            NamespaceEvent::Ended
        ]
    );
}

#[test]
fn the_system_lends_its_fakes() {
    let fake = FakeSystem::new();
    let system = fake.system();
    system
        .files
        .append(&path("/dev/kmsg"), b"<6>ZFSBootMenu: hello\n")
        .unwrap();
    assert_eq!(fake.kmsg(), "<6>ZFSBootMenu: hello\n");
    let log = system.kernel_log("7", Path::new("/"));
    zbm_trace::error!("broken");
    drop(log);
    assert!(fake.kmsg().ends_with("<3>ZFSBootMenu: broken\n"));
    assert!(fake.files.exists(&path("/have_errors")));
    assert_eq!(system.processes.id(), 4242);
    assert_eq!(system.environment.var("SSH_TTY"), None);
    fake.environment
        .set("SSH_TTY", "/dev/pts/0")
        .set("read_write", "");
    assert_eq!(
        system.environment.var("SSH_TTY").as_deref(),
        Some("/dev/pts/0")
    );
    assert_eq!(system.environment.var("read_write").as_deref(), Some(""));
    assert_eq!(system.environment.non_empty("read_write"), None);
    assert_eq!(system.environment.vars_os().len(), 2);
    fake.environment.remove("SSH_TTY");
    assert_eq!(system.environment.vars_os()[0].0, "read_write");
}

#[test]
fn leak_checks_pass_for_secrets_on_pipes() {
    let fake = FakeSystem::new();
    let secret = Secret::copy_from(b"hunter2");
    fake.runner
        .run(
            &Command::new("cryptsetup")
                .args(["open", "--key-file=-", "/dev/vda2", "luks-x"])
                .stdin(Input::secret(secret))
                .stdout(Stream::Null),
        )
        .unwrap();
    fake.files
        .write(&path("/zfsbootmenu-luks"), b"luks-x\t/dev/vda2\t0\n")
        .unwrap();
    fake.console.write(b"Passphrase: \n").unwrap();
    fake.assert_no_leak(b"hunter2");
}

fn leaks(setup: impl FnOnce(&FakeSystem)) -> String {
    let fake = FakeSystem::new();
    setup(&fake);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fake.assert_no_leak(b"hunter2");
    }));
    let error = result.expect_err("the leak was found");
    match error.downcast_ref::<String>() {
        Some(message) => message.clone(),
        None => error
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .unwrap_or_default(),
    }
}

#[test]
fn leak_checks_find_secrets_everywhere_else() {
    let run = |command: Command| {
        move |fake: &FakeSystem| {
            fake.runner.run(&command).unwrap();
        }
    };
    assert!(
        leaks(run(Command::new("openssl").arg("pass:hunter2")))
            .contains("arguments of `openssl pass:hunter2`")
    );
    assert!(leaks(run(Command::new("gpg").env("PIN", "hunter2"))).contains("environment of `gpg`"));
    assert!(
        leaks(run(
            Command::new("cryptsetup").stdin(Input::Bytes(b"hunter2".to_vec()))
        ))
        .contains("as plain bytes")
    );
    assert!(
        leaks(|fake| fake.files.write(&path("/key"), b"xhunter2x").unwrap())
            .contains("written to /key")
    );
    // Split over two writes, as a log written in pieces holds it.
    assert!(
        leaks(|fake| {
            fake.files.write(&path("/log"), b"key: hun").unwrap();
            fake.files.append(&path("/log"), b"ter2\n").unwrap();
        })
        .contains("written to /log")
    );
    assert!(
        leaks(|fake| fake.files.create_dir(&path("/hunter2")).unwrap()).contains("file operation")
    );
    assert!(leaks(|fake| fake.console.write(b"hunter2").unwrap()).contains("console"));
}
