//! The `efivarfs` of a chroot on EFI: the host's follows the chroot's
//! mode inside the namespace and is set back to read-only once it ended,
//! and none is touched on BIOS.

use pretty_assertions::assert_eq;

use super::*;

#[test]
fn on_efi_the_host_efivars_follow_the_mode_and_go_back_to_read_only() {
    for (readonly, mode, said) in [("off", "rw", "read/write"), ("on", "ro", "read-only")] {
        let fake = machine(readonly);
        efi(&fake);
        let host = "mount -t efivarfs efivarfs /sys/firmware/efi/efivars -o";
        let seen = in_namespace_at(&fake, &[host]);
        open_on(&fake, "tank/ROOT/be").unwrap();
        let lines = ran(&fake);
        let inside = format!("{MP}/sys/firmware/efi/efivars");
        let efivarfs = [
            format!("{host} remount,{mode}"),
            format!("mount -t efivarfs efivarfs {inside} -o {mode}"),
        ];
        // After `/dev`, which comes after the read-only `/proc/sys`.
        let dev = position(&lines, &format!("mount -B /dev {MP}/dev"));
        assert_eq!(lines[dev + 1..dev + 3], efivarfs, "{lines:#?}");
        assert_eq!(lines.last(), Some(&format!("{host} remount,ro")));
        assert_eq!(lines[lines.len() - 2], "/bin/sh");
        // Remounted in the namespace, and set back once it ended.
        let host_lines = [
            (format!("{host} remount,{mode}"), true),
            (format!("{host} remount,ro"), false),
        ];
        assert_eq!(seen.lock().unwrap()[..], host_lines);
        let events = fake.processes.namespace_events();
        assert_eq!(events.last(), Some(&NamespaceEvent::Ended));
        let shown = decolorize(&fake.console.output_text());
        assert!(
            shown.contains(&format!("* efivarfs is mounted {said}\n")),
            "{shown}"
        );
    }

    // The host's set to the mode, but none mounted in the chroot: it is
    // set back all the same (at once, `links.rs` shows), and no notice says
    // one is mounted.
    let fake = machine("off");
    efi(&fake);
    let inside = format!("mount -t efivarfs efivarfs {MP}/sys/firmware/efi/efivars -o rw");
    fake.runner.respond(&inside, 32, "");
    open_on(&fake, "tank/ROOT/be").unwrap();
    let lines = ran(&fake);
    assert!(
        lines.iter().any(|line| line.ends_with("remount,ro")),
        "{lines:#?}"
    );
    assert!(!fake.console.output_text().contains("efivarfs"));
}

#[test]
fn on_bios_no_efivarfs_is_touched() {
    let bios = machine("off");
    open_on(&bios, "tank/ROOT/be").unwrap();
    // On EFI, an efivarfs that cannot be remounted is left alone.
    let refused = machine("off");
    efi(&refused);
    refused.runner.respond(
        "mount -t efivarfs efivarfs /sys/firmware/efi/efivars -o remount,rw",
        32,
        "",
    );
    open_on(&refused, "tank/ROOT/be").unwrap();
    let lines = ran(&bios);
    assert!(
        !lines.iter().any(|line| line.contains("efivar")),
        "{lines:?}"
    );
    let lines = ran(&refused);
    let efivarfs: Vec<_> = lines
        .iter()
        .filter(|line| line.contains("efivar"))
        .collect();
    assert_eq!(efivarfs.len(), 1, "{lines:#?}");
}

#[test]
fn on_efi_an_efivarfs_not_mounted_on_the_host_is_mounted_in_the_chroot_alone() {
    // It is the only one, and it ends with the namespace.
    let fake = machine("on");
    fake.files.dir("/sys/firmware/efi");
    open_on(&fake, "tank/ROOT/be").unwrap();
    let lines = ran(&fake);
    let inside = format!("{MP}/sys/firmware/efi/efivars");
    let efivarfs = format!("mount -t efivarfs efivarfs {inside} -o ro");
    let dev = position(&lines, &format!("mount -B /dev {MP}/dev"));
    assert_eq!(lines[dev + 1], efivarfs, "{lines:#?}");
    let host = "mount -t efivarfs efivarfs /sys/firmware/efi/efivars";
    assert!(
        !lines.iter().any(|line| line.starts_with(host)),
        "{lines:#?}"
    );
    assert_eq!(lines.last().map(String::as_str), Some("/bin/sh"));
    let shown = decolorize(&fake.console.output_text());
    assert!(
        shown.contains("* efivarfs is mounted read-only\n"),
        "{shown}"
    );
}
