#![allow(
    clippy::disallowed_methods,
    reason = "zbm-sys is tested against the kernel itself: real programs, files and threads"
)]

use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command, Stdio};
use std::sync::mpsc;

use super::*;
use crate::tests::PROCESSES;

/// The inode of the calling thread's namespace at `path`, which names the
/// namespace.
fn inode(path: &str) -> u64 {
    std::fs::metadata(path).unwrap().ino()
}

/// Asserts that `error` is the refusal of a process without
/// `CAP_SYS_ADMIN`.
fn assert_refused(error: &io::Error) {
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
}

#[test]
fn a_private_mount_namespace_is_the_thread_s_until_it_ends() {
    let outside = inode(MOUNT);
    let directory = std::env::current_dir().unwrap();
    let (inside_tx, inside_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let made = MountNamespace::private();
        let _ = inside_tx.send((made.is_ok(), inode(MOUNT)));
        let _ = done_rx.recv();
        let namespace = match made {
            Ok(namespace) => namespace,
            Err(error) => return assert_refused(&error),
        };
        let table = std::fs::read_to_string("/proc/thread-self/mountinfo").unwrap();
        assert!(!table.contains(" shared:"), "{table}");
        namespace.end().unwrap();
        assert_eq!(inode(MOUNT), outside);
        assert_eq!(std::env::current_dir().unwrap(), directory);

        // Dropped, it ends too.
        if let Ok(namespace) = MountNamespace::private() {
            assert_ne!(inode(MOUNT), outside);
            drop(namespace);
        }
        assert_eq!(inode(MOUNT), outside);
    });
    let (made, inside) = inside_rx.recv().unwrap();
    assert_eq!(made, inside != outside);
    // This thread stays where it was.
    assert_eq!(inode(MOUNT), outside);
    done_tx.send(()).unwrap();
    thread.join().unwrap();
}

#[test]
fn a_thread_goes_back_to_its_own_root() {
    let thread = std::thread::spawn(|| {
        let (outside, directory) = (inode(MOUNT), std::env::current_dir().unwrap());
        // A root of the thread's own, a tmpfs with `/proc` in it, in a
        // namespace that keeps its mounts.
        let outer = match MountNamespace::private() {
            Ok(namespace) => namespace,
            Err(error) => return assert_refused(&error),
        };
        let thread = rustix::thread::gettid().as_raw_pid();
        let root = std::env::temp_dir().join(format!("zbm-sys-root-{thread}"));
        std::fs::create_dir_all(&root).unwrap();
        let flags = rustix::mount::MountFlags::empty();
        rustix::mount::mount("tmpfs", &root, "tmpfs", flags, None).unwrap();
        std::fs::create_dir(root.join("proc")).unwrap();
        rustix::mount::mount_bind_recursive("/proc", root.join("proc")).unwrap();
        std::fs::write(root.join("marker"), "").unwrap();
        rustix::process::chroot(&root).unwrap();
        std::env::set_current_dir("/").unwrap();

        // Back from a namespace, it is in that root still, not the
        // namespace's.
        MountNamespace::private().unwrap().end().unwrap();
        assert!(std::path::Path::new("/marker").exists());
        drop(MountNamespace::private().unwrap());
        assert!(std::path::Path::new("/marker").exists());

        outer.end().unwrap();
        assert!(!std::path::Path::new("/marker").exists());
        assert_eq!(inode(MOUNT), outside);
        assert_eq!(std::env::current_dir().unwrap(), directory);
        let _ = std::fs::remove_dir(&root);
        assert!(!MountNamespace::is_stranded());
    });
    thread.join().unwrap();
}

#[test]
fn a_thread_that_cannot_go_back_is_stranded_for_good() {
    let thread = std::thread::spawn(|| {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let open = || rustix::fs::open("/", flags, Mode::empty()).unwrap();
        let nowhere = || MountNamespace {
            // A descriptor `setns` refuses (`EBADF`).
            back: Some(Back {
                namespace: open(),
                root: open(),
                directory: None,
            }),
            thread: PhantomData,
        };
        assert!(!MountNamespace::is_stranded());
        let error = nowhere().end().unwrap_err();
        assert_eq!(error.raw_os_error(), Some(9), "{error}"); // EBADF
        assert!(MountNamespace::is_stranded());
        // It stays so, and a drop that fails too keeps it.
        drop(nowhere());
        assert!(MountNamespace::is_stranded());
    });
    thread.join().unwrap();
    // The flag is the thread's.
    assert!(!MountNamespace::is_stranded());
    let marked = std::thread::spawn(|| {
        MountNamespace::mark_stranded();
        MountNamespace::is_stranded()
    });
    assert!(marked.join().unwrap());
}

#[test]
fn a_thread_started_inside_does_not_keep_the_namespace() {
    let thread = std::thread::spawn(|| {
        let outside = inode(MOUNT);
        let namespace = match MountNamespace::private() {
            Ok(namespace) => namespace,
            Err(error) => return assert_refused(&error),
        };
        // The helper shares this thread's directories, and the kernel lets
        // go of them in its own time after it ended.
        std::thread::spawn(|| ()).join().unwrap();
        namespace.end().unwrap();
        assert_eq!(inode(MOUNT), outside);

        // While a helper still runs, the return waits for it to end.
        let namespace = MountNamespace::private().unwrap();
        let helper = std::thread::spawn(|| std::thread::sleep(PAUSE * 10));
        namespace.end().unwrap();
        assert_eq!(inode(MOUNT), outside);
        helper.join().unwrap();
    });
    thread.join().unwrap();
}

/// Starts `script` with `sh -c`, its standard output a pipe.
fn sh(script: &str) -> io::Result<std::process::Child> {
    Command::new("sh")
        .args(["-c", script])
        .stdout(Stdio::piped())
        .spawn()
}

/// The first line `child` writes.
fn first_line(child: &mut std::process::Child) -> String {
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    line
}

#[test]
fn a_pid_namespace_holds_its_process_1_and_the_children_started_in_it() {
    let _guard = PROCESSES.lock().unwrap();
    let outside = inode(PIDS_FOR_CHILDREN);
    let (namespace, mut init) = match PidNamespace::create_with(|| sh("echo $$; exec sleep 60")) {
        Ok(made) => made,
        Err(error) => {
            assert_eq!(inode(PIDS_FOR_CHILDREN), outside);
            return assert_refused(&error);
        }
    };
    assert_eq!(first_line(&mut init), "1\n");
    // The thread is back: its next children are its own, and threads start.
    assert_eq!(inode(PIDS_FOR_CHILDREN), outside);
    std::thread::spawn(|| ()).join().unwrap();

    // Another thread, whose mount namespace may be another, cannot.
    let error = std::thread::scope(|scope| {
        scope
            .spawn(|| namespace.spawn_in(|| sh("true")).unwrap_err())
            .join()
            .unwrap()
    });
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");

    let mut second = namespace.spawn_in(|| sh("echo $$")).unwrap();
    assert_eq!(first_line(&mut second), "2\n");
    assert!(second.wait().unwrap().success());
    let mut here = sh("echo $$").unwrap();
    assert_eq!(first_line(&mut here), format!("{}\n", here.id()));
    assert!(here.wait().unwrap().success());

    init.kill().unwrap();
    assert_eq!(init.wait().unwrap().signal(), Some(9));
    let error = namespace.spawn_in(|| sh("true")).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(12), "{error}"); // ENOMEM
    assert_eq!(inode(PIDS_FOR_CHILDREN), outside);
    std::thread::spawn(|| ()).join().unwrap();
}

#[test]
fn a_process_that_cannot_start_leaves_no_namespace_behind() {
    let _guard = PROCESSES.lock().unwrap();
    let outside = inode(PIDS_FOR_CHILDREN);
    let error =
        PidNamespace::create_with(|| Command::new("/nonexistent/zbm-init").spawn()).unwrap_err();
    assert!(
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
        ),
        "{error}"
    );
    assert_eq!(inode(PIDS_FOR_CHILDREN), outside);
    std::thread::spawn(|| ()).join().unwrap();
}

#[test]
fn a_probe_leaves_the_thread_where_it_was() {
    let thread = std::thread::spawn(|| {
        let (mount, pids) = (inode(MOUNT), inode(PIDS_FOR_CHILDREN));
        for with_pids in [false, true] {
            if let Err(error) = probe(with_pids) {
                assert_refused(&error);
            }
            assert_eq!((inode(MOUNT), inode(PIDS_FOR_CHILDREN)), (mount, pids));
        }
        std::thread::spawn(|| ()).join().unwrap();
    });
    thread.join().unwrap();
}

#[test]
fn a_detached_empty_root_holds_nothing_and_has_no_way_out() {
    let thread = std::thread::spawn(|| {
        // A namespace of its own, which gives the thread directories of
        // its own, and its root back at the end.
        let namespace = match MountNamespace::private() {
            Ok(namespace) => namespace,
            Err(error) => return assert_refused(&error),
        };
        let outside = std::fs::read_dir("/").unwrap().count();
        enter_detached_empty_root().unwrap();
        for path in ["/", "/..", "../.."] {
            assert_eq!(std::fs::read_dir(path).unwrap().count(), 0, "{path}");
        }
        assert_eq!(std::env::current_dir().unwrap(), std::path::Path::new("/"));
        let error = std::fs::create_dir("/x").unwrap_err();
        assert_eq!(error.raw_os_error(), Some(30), "{error}"); // EROFS
        namespace.end().unwrap();
        assert_eq!(std::fs::read_dir("/").unwrap().count(), outside);
    });
    thread.join().unwrap();
}
