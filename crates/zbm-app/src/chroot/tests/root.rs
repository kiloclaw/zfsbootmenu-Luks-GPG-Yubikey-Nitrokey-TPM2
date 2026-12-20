//! The root on its own path (SB16), in the chroot's mount namespace.

use pretty_assertions::assert_eq;
use zbm_platform::KernelLog;
use zbm_testkit::fakes::FileOperation;
use zbm_tools::mount::table::MOUNTINFO;

use super::*;

/// Where environments are mounted below the state directory.
const ENVIRONMENTS: &str = "/zfsbootmenu/environments";

/// The kernel's line for a mount `id` of `tank/ROOT/be` on `point`,
/// escaped as written.
fn line(id: u64, point: &str) -> String {
    format!("{id} 25 0:50 / {point} rw,relatime shared:1 - zfs tank/ROOT/be rw,xattr")
}

/// Installs the kernel log of `fake` for this thread, where error lines
/// go, without a journal.
fn kernel_log(fake: &FakeSystem) -> zbm_platform::Installed {
    KernelLog::new(&fake.files, "7", Path::new("/zfsbootmenu"), 1)
        .without_journal()
        .install()
}

/// The error lines of a chroot of `fs` on `fake`, which is refused
/// before anything is mounted.
fn refused(fake: &FakeSystem, fs: &str) -> String {
    let log = kernel_log(fake);
    let error = open_on(fake, fs).unwrap_err();
    drop(log);
    assert!(matches!(error, ChrootError::Mount(_)), "{error:?}");
    let lines = ran(fake);
    assert!(
        !lines.iter().any(|line| line.contains("mount")),
        "{lines:#?}"
    );
    fake.kmsg()
}

/// The mark the kernel log leaves for an error line.
const HAVE_ERRORS: &str = "/zfsbootmenu/have_errors";

/// Asserts that nothing was written, created or removed on `fake` but the
/// error line and the mark the kernel log leaves for it.
fn only_logged(fake: &FakeSystem) {
    let logged = [Path::new("/dev/kmsg"), Path::new(HAVE_ERRORS)];
    let operations = fake.files.operations();
    assert!(
        operations.iter().all(|operation| match operation {
            FileOperation::Append(path, _) | FileOperation::Write(path, _) => {
                logged.contains(&path.as_path())
            }
            _ => false,
        }),
        "{operations:#?}"
    );
}

/// Sets `fake`'s mountinfo to `lines`, the image's root first.
fn table(fake: &FakeSystem, lines: &[String]) {
    let mut text = "25 1 0:2 / / rw - rootfs rootfs rw\n".to_owned();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    fake.files.file(MOUNTINFO, text);
}

#[test]
fn a_root_path_through_a_link_in_the_state_is_refused() {
    // A link that root planted on a directory of the state, to the
    // image's `/etc`.
    let fake = machine("off");
    fake.files
        .symlink(format!("{ENVIRONMENTS}/tank"), "/etc\x1b[2J");
    let before = fake.files.paths();
    let log = kernel_log(&fake);

    let error = open_on(&fake, "tank/ROOT/be").unwrap_err();

    drop(log);
    assert!(matches!(error, ChrootError::Mount(_)), "{error:?}");
    assert_eq!(error.to_string(), "failed to mount tank/ROOT/be");
    // The error line says why, the link's target escaped.
    let said =
        format!("tank/ROOT/be is not mounted: {ENVIRONMENTS}/tank is a link to /etc\\x1b[2J");
    assert!(fake.kmsg().contains(&said), "{}", fake.kmsg());
    let lines = ran(&fake);
    assert!(
        !lines.iter().any(|line| line.contains("mount")),
        "{lines:#?}"
    );
    // Nothing is written, created or removed but the error line and the
    // mark the kernel log leaves for it.
    only_logged(&fake);
    let mut paths = fake.files.paths();
    paths.retain(|path| *path != Path::new(HAVE_ERRORS));
    assert_eq!(paths, before);
}

#[test]
fn a_root_path_through_a_mount_in_the_state_is_refused() {
    // A dataset whose `mountpoint` is a directory of the state, mounted
    // there by `zfs mount -a` in the recovery shell, whose copy in the
    // chroot's namespace could not be detached: the fake files make no
    // system call.
    let fake = machine("off");
    table(&fake, &[line(40, &format!("{ENVIRONMENTS}/tank/ROOT"))]);
    let said = refused(&fake, "tank/ROOT/be");
    let why = format!("tank/ROOT/be is not mounted: {ENVIRONMENTS}/tank/ROOT is a mount point");
    assert!(said.contains(&why), "{said}");
    only_logged(&fake);
    // The directory of the environments is on the way too.
    let fake = machine("off");
    table(&fake, &[line(40, ENVIRONMENTS)]);
    let said = refused(&fake, "tank/ROOT/be");
    let why = format!("tank/ROOT/be is not mounted: {ENVIRONMENTS} is a mount point");
    assert!(said.contains(&why), "{said}");
}

#[test]
fn a_child_named_mnt_opens_in_a_chroot_while_its_parent_is_mounted() {
    // `tank/a` is mounted on its own path, where the state of
    // `tank/a/mnt` was before its piece `mnt` was escaped (SB19).
    const CHILD: &str = "/zfsbootmenu/environments/tank/a/+mnt/mnt";
    let fake = machine("off");
    fake.files
        .file_with_mode(format!("{CHILD}/bin/sh"), "", 0o755);
    let parent = format!("40 25 0:50 / {ENVIRONMENTS}/tank/a/mnt rw - zfs tank/a rw");
    table(&fake, &[parent]);

    assert_eq!(open_on(&fake, "tank/a/mnt").unwrap(), 0);

    let lines = ran(&fake);
    let mounted = format!("mount -o zfsutil,rw -t zfs tank/a/mnt {CHILD}");
    assert_eq!(lines[0], mounted, "{lines:#?}");
    assert!(lines.contains(&"/bin/sh".to_owned()), "{lines:#?}");
}

#[test]
fn a_root_path_whose_names_cannot_be_read_is_refused() {
    let fake = machine("off");
    fake.files.fail(
        format!("{ENVIRONMENTS}/tank"),
        io::ErrorKind::PermissionDenied,
    );
    let error = open_on(&fake, "tank/ROOT/be").unwrap_err();
    assert!(matches!(error, ChrootError::Mount(_)), "{error:?}");
    assert!(ran(&fake).is_empty(), "{:#?}", ran(&fake));
}

#[test]
fn a_link_on_the_root_s_way_is_named_in_full() {
    // The link's own path, in full, and its target are the reason.
    let fake = machine("off");
    fake.files
        .symlink(format!("{ENVIRONMENTS}/tank/ROOT"), "/etc");
    let said = refused(&fake, "tank/ROOT/be");
    let why = format!("tank/ROOT/be is not mounted: {ENVIRONMENTS}/tank/ROOT is a link to /etc");
    assert!(said.contains(&why), "{said}");
    // The directory of the environments is walked too.
    let fake = machine("off");
    fake.files.symlink(ENVIRONMENTS, "/tmp");
    let said = refused(&fake, "tank/ROOT/be");
    let why = format!("tank/ROOT/be is not mounted: {ENVIRONMENTS} is a link to /tmp");
    assert!(said.contains(&why), "{said}");
}

#[test]
fn a_dataset_already_mounted_on_its_own_path_is_detached_and_mounted_again() {
    // As the boot path leaves it before the emergency shell: its copy in
    // the chroot's namespace is detached, and the chroot mounts its own,
    // which the namespace's end takes. The boot path's is not touched.
    let fake = machine("off");
    fake.files.mount_calls(true);
    table(&fake, &[line(40, MP)]);

    assert_eq!(open_on(&fake, "tank/ROOT/be").unwrap(), 0);

    assert_eq!(
        fake.files.mounts_made(),
        [format!("detach {MP}"), format!("mount tank/ROOT/be {MP}")]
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
fn a_prefix_of_the_root_s_path_is_refused_through_an_escape() {
    // A dataset with a space in its name: the kernel writes it `\040`.
    let fake = machine("off");
    let prefix = "/zfsbootmenu/environments/tank/my\\040be";
    table(&fake, &[line(40, prefix)]);
    let said = refused(&fake, "tank/my be/x");
    let why = "tank/my be/x is not mounted: /zfsbootmenu/environments/tank/my be is a mount point";
    assert!(said.contains(why), "{said}");
}
