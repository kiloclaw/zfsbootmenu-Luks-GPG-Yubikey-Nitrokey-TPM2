//! The copies of ZFSBootMenu's mounts that pin a filesystem, detached from
//! the chroot's mount namespace before its root is mounted (SB18).

use pretty_assertions::assert_eq;
use zbm_tools::mount::table::MOUNTINFO;

use super::*;

/// ZFSBootMenu's mounts, as its table lists them: the virtual ones,
/// another environment, the EFI system partition with a dataset below it,
/// a USB stick below a directory that is a link, and a key device on a
/// LUKS mapping below the `tmpfs` on `/run`.
const TABLE: &str = "\
25 1 0:2 / / rw - rootfs rootfs rw
26 25 0:3 / /proc rw - proc proc rw
27 25 0:4 / /sys rw - sysfs sysfs rw
28 27 0:5 / /sys/firmware/efi/efivars ro - efivarfs efivarfs ro
29 25 0:6 / /dev rw - devtmpfs devtmpfs rw
30 29 0:7 / /dev/pts rw - devpts devpts rw
31 25 0:8 / /tmp rw - tmpfs tmpfs rw
33 25 0:50 / /zfsbootmenu/environments/tank/ROOT/other/mnt ro - zfs tank/ROOT/other ro
34 25 8:1 / /esp rw - vfat /dev/sda1 rw
35 34 0:51 / /esp/inside ro - zfs tank/inside ro
36 25 0:9 / /run rw - tmpfs tmpfs rw
37 25 8:17 / /media/usb ro - vfat /dev/sdb1 ro
38 36 253:0 / /run/zfsbootmenu-keys/luks-key.0 ro - ext4 /dev/mapper/key ro
";

/// A machine with [`TABLE`], its `/media` a link, and the mount system
/// calls made, succeeding when `succeed` holds.
fn listed(succeed: bool) -> FakeSystem {
    let fake = machine("off");
    fake.files.file(MOUNTINFO, TABLE);
    fake.files.symlink("/media", "/etc");
    fake.files.mount_calls(succeed);
    fake
}

#[test]
fn the_copies_that_pin_a_filesystem_are_detached_shallowest_first() {
    let fake = listed(true);

    assert_eq!(open_on(&fake, "tank/ROOT/be").unwrap(), 0);

    // The dataset below the detached ESP went with it; the USB stick, below
    // a link, is left; the virtual ones are kept. Then the root is mounted.
    assert_eq!(
        fake.files.mounts_made(),
        [
            "detach /esp".to_owned(),
            "detach /run/zfsbootmenu-keys/luks-key.0".to_owned(),
            "detach /zfsbootmenu/environments/tank/ROOT/other/mnt".to_owned(),
            format!("mount tank/ROOT/be {MP}"),
        ]
    );
    assert!(nothing_left_but_the_namespace_end(&fake));
}

#[test]
fn a_copy_that_cannot_be_detached_is_left_and_the_chroot_opens() {
    let fake = listed(false);

    assert_eq!(open_on(&fake, "tank/ROOT/be").unwrap(), 0);

    let made = fake.files.mounts_made();
    let detached: Vec<&String> = made
        .iter()
        .filter(|call| call.starts_with("detach "))
        .collect();
    // Nothing went: the dataset below the ESP is tried too.
    assert_eq!(detached.len(), 4, "{made:#?}");
    assert!(made.contains(&"detach /esp/inside".to_owned()), "{made:#?}");
    // The root's system call failed too, and `mount` mounted it.
    let lines = ran(&fake);
    assert_eq!(
        lines[0],
        format!("mount -o zfsutil,rw -t zfs tank/ROOT/be {MP}")
    );
}

#[test]
fn a_copy_under_a_mount_that_pins_nothing_is_not_reached_by_its_path() {
    // A `tmpfs` over a dataset on one path: detaching the path would take
    // the `tmpfs`. Two datasets on one path are both detached.
    let fake = machine("off");
    let table = "\
25 1 0:2 / / rw - rootfs rootfs rw
40 25 0:50 / /under ro - zfs tank/under ro
41 25 0:9 / /under rw - tmpfs tmpfs rw
42 25 0:51 / /twice ro - zfs tank/a ro
43 25 0:52 / /twice ro - zfs tank/b ro
";
    fake.files.file(MOUNTINFO, table);
    fake.files.mount_calls(true);

    open_on(&fake, "tank/ROOT/be").unwrap();

    let made = fake.files.mounts_made();
    assert_eq!(made[..2], ["detach /twice", "detach /twice"], "{made:#?}");
    assert!(
        !made.iter().any(|call| call.contains("/under")),
        "{made:#?}"
    );
}

#[test]
fn a_copy_on_another_mount_than_the_one_detached_on_its_path_is_detached_too() {
    // A dataset mounted over `/tmp` after a USB stick was mounted below
    // the `tmpfs` there, and one over `/mnt` after the ESP was mounted on
    // `/mnt/efi`: the stick and the ESP are on the mounts below, not on
    // the datasets, and stay once those are detached.
    let fake = machine("off");
    let table = "\
25 1 0:2 / / rw - rootfs rootfs rw
31 25 0:8 / /tmp rw - tmpfs tmpfs rw
32 31 8:33 / /tmp/stick ro - vfat /dev/sdc1 ro
33 31 0:50 / /tmp ro - zfs tank/tmp ro
40 25 8:1 / /mnt/efi rw - vfat /dev/sda1 rw
41 25 0:51 / /mnt ro - zfs tank/data ro
";
    fake.files.file(MOUNTINFO, table);
    fake.files.mount_calls(true);

    open_on(&fake, "tank/ROOT/be").unwrap();

    let made = fake.files.mounts_made();
    assert_eq!(
        made[..4],
        [
            "detach /mnt",
            "detach /tmp",
            "detach /mnt/efi",
            "detach /tmp/stick"
        ],
        "{made:#?}"
    );
}

#[test]
fn without_a_table_every_copy_is_kept() {
    let fake = machine("off");
    fake.files
        .fail(MOUNTINFO, io::ErrorKind::PermissionDenied)
        .mount_calls(true);
    let _ = open_on(&fake, "tank/ROOT/be");
    let made = fake.files.mounts_made();
    assert!(
        !made.iter().any(|call| call.starts_with("detach")),
        "{made:#?}"
    );
}

#[test]
fn a_copy_with_dot_dot_or_a_name_that_cannot_be_read_is_left() {
    let fake = machine("off");
    let table = "\
25 1 0:2 / / rw - rootfs rootfs rw
40 25 0:50 / /x/../etc ro - zfs tank/odd ro
41 25 0:51 / /locked/mnt ro - zfs tank/locked ro
42 25 0:52 / /open ro - zfs tank/open ro
";
    fake.files.file(MOUNTINFO, table);
    fake.files
        .fail("/locked", io::ErrorKind::PermissionDenied)
        .mount_calls(true);

    open_on(&fake, "tank/ROOT/be").unwrap();

    let made = fake.files.mounts_made();
    assert_eq!(made[0], "detach /open", "{made:#?}");
    let detached = made
        .iter()
        .filter(|call| call.starts_with("detach"))
        .count();
    assert_eq!(detached, 1, "{made:#?}");
}
