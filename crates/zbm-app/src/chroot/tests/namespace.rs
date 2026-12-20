//! The chroot's mount namespace: checked before anything is asked, ended
//! after the shell instead of any unmount, and each chroot's its own
//! (SB18).

use pretty_assertions::assert_eq;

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
        "unable to make a mount namespace for the chroot"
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
