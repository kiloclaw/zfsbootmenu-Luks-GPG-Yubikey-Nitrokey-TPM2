Testing
=======

.. contents:: Contents
  :depth: 2
  :local:
  :backlinks: none

Introduction
------------

The LUKS support of ZFSBootMenu is tested at two levels:

Device suites (``crates/zbm-luks/tests/devices``)
  Rust suites that run ZFSBootMenu's LUKS code (``zbm-luks``) against real LUKS1 and LUKS2 headers on loop devices, a
  software TPM, real ``systemd-cryptenroll``, clevis and GnuPG, and stand-ins for FIDO2 keys and YubiKeys.
  Device-mapper and ``zpool`` are replaced by stubs, so the suites check the decisions the code makes: what it asks,
  which method it uses, what it opens and closes, and what it leaves behind. They were ported from Bash suites, case
  for case and check for check; the Bash suites, which also ran the legacy runtime's LUKS code, are gone.

Virtual-machine tests (``crates/zbm-vmtest``)
  A Rust program that boots ZFSBootMenu images in QEMU and follow every boot from the firmware or kernel to the booted
  system. The images are built by the build container from the source tree under test, so they contain OpenZFS 2.4.4
  and the container's cryptsetup, systemd and GnuPG. Every pool is created with the ZFS 2.4.4 tools of those images,
  and the boot environment that ZFSBootMenu hands over to also runs OpenZFS 2.4.4 (Linux 7.3, dracut with the ``zfs``
  and ``crypt`` modules, systemd-cryptsetup). The tests cover the vdev layouts, key management, root mount failures,
  boot-time races and the procedures in this documentation.

Requirements
------------

Both levels run as root on a Linux host.

Device suites
  ``cryptsetup`` 2.4 or later, ``systemd-cryptenroll``, ``tpm2-tools``, ``swtpm`` and ``swtpm_setup``, clevis with
  its TPM2 pin and ``jose``, GnuPG, OpenSSL, ``e2fsprogs``, ``losetup``, ``blkid``, ``mount`` and ``sfdisk``
  (util-linux), and the Rust toolchain; the build container has them. They need neither ``fido2-tools`` nor ``ykpers``:
  the stand-ins of ``fido2-assert``, ``fido2-token``, ``ykchalresp`` and ``ykinfo`` are on the cases' ``PATH``
  whether or not the host has these programs. The kernel needs loop devices. ``zbm-crypt``'s suite also needs
  device-mapper, and the two ``PARTUUID=`` cases of ``config.rs`` need a kernel that reads the GPT of a loop device
  (``losetup -P``, ``CONFIG_EFI_PARTITION``); without them, they are skipped and say so.

  The LUKS suites create no device-mapper devices and detach only the loop devices they attached. Their cases see
  only the lab's devices: ``blkid``'s searches, and so the discovery of LUKS volumes, find only the lab's loop devices,
  not the host's LUKS volumes; ZFSBootMenu's security-key code sees only the lab's ``/dev/hidraw99``, not the
  keyboards, mice and security keys of the host in ``/dev`` and ``/sys/class/hidraw``; and it sees no TPM device in
  ``/dev`` or ``/sys/class/tpm``, and loads no TPM driver, as the lab's TPM is ``swtpm`` on a socket. ``cryptsetup``'s
  token plugins, which two cases of ``edge.rs`` leave on, run outside that view: the ``systemd-fido2`` plugin may ask a
  security key plugged into the host whether it holds the lab's credential, which it does not, and no check depends on
  the answer. Where ``systemd-cryptenroll`` hardens TPM2 PINs with Argon2id (systemd 262 and later, which
  its ``--help`` shows by ``--tpm2-argon2id-memory``), the suites enrol ``--tpm2-with-pin=yes`` at small fixed costs
  (64 MiB, 2 passes, 4 lanes) and add a case for ``--tpm2-with-pin=direct``; with systemd 255 to 261, ``yes`` is
  PBKDF2. Each case reads from the token what was enrolled, as systemd 262 without Argon2id in its libcrypto enrols
  ``direct`` for ``yes``.

Virtual-machine tests
  QEMU (``qemu-system-x86_64``) with OVMF firmware, ``swtpm``, ``tpm2-tools``, ``systemd-cryptenroll`` (in the
  ``systemd-cryptsetup`` package on Ubuntu 24.04 and Debian 13 or later; with systemd 262 or later, the ``keys`` tests
  also cover Argon2id PINs), ``cryptsetup``, clevis and GnuPG (for the key-management setup), ``sgdisk``, ``sfdisk``,
  ``mkfs.ext4``, ``mkfs.vfat``, mtools, the Rust toolchain and a C compiler (``gcc``, Rust's linker) to build the
  harness, and Docker or Podman with the build container image (``localhost/zbm-builder``, see
  :doc:`/general/container-building`).
  ``runtime-rust-crash`` also runs ``cargo xtask symbolize`` on the host, which needs the Rust toolchain and
  ``addr2line`` (binutils); started with ``sudo``, it runs as the user who started it, with their
  *~/.cargo/bin*. ``runtime-rust-resolv``'s image installs ``network-manager`` in the build container each time it is
  built, so the container must reach Ubuntu's mirrors then; its name lookup needs a resolver on the host that answers
  QEMU's user network, as QEMU forwards each question to it (offline, an answer such as SERVFAIL passes; no answer
  fails). They use about 8 GB in the work directory. With KVM, the whole run takes about
  an hour; with software emulation (TCG), several hours. The harness writes partition tables for 4 KiB sectors itself
  and maps partitions of disk images to loop devices by offset, so it needs neither util-linux 2.40 nor a kernel that
  scans partitions on loop devices.

  The harness takes OVMF's firmware code and the template of its variables from one package: the first pair whose two
  files exist of */usr/share/OVMF/OVMF_CODE_4M.fd* and *OVMF_VARS_4M.fd* (Debian, Ubuntu),
  */usr/share/edk2/ovmf/OVMF_CODE.fd* and *OVMF_VARS.fd* (Fedora), and */usr/share/edk2/x64/OVMF_CODE.4m.fd* and
  *OVMF_VARS.4m.fd* (Arch), unless ``ZBMTEST_OVMF_CODE`` and ``ZBMTEST_OVMF_VARS`` name another pair. Only the
  ``firmware`` tests that boot (``firmware-boot``, ``-usbkey``, ``-usblate`` and ``-nostick``) use UEFI; without the
  firmware, or with only one of the two variables set, their boots fail and say why.

  On Fedora, the packages are ``qemu-system-x86``, ``edk2-ovmf``, ``swtpm``, ``swtpm-tools``, ``tpm2-tools``,
  ``cryptsetup``, ``clevis``, ``clevis-luks``, ``gnupg2``, ``gdisk``, ``mtools``, ``dosfstools``, ``e2fsprogs``,
  ``binutils``, ``gcc``, ``podman`` and ``rustup``. SELinux needs no setting: the harness and
  ``tests/luks/vm/old-image.sh`` run their containers without SELinux labels (``--security-opt label=disable``), as
  they mount the checkout and the work directory as they are.

clevis-pin-tpm2
  Where ``clevis-pin-tpm2`` is installed (Fedora), clevis's ``tpm2`` pin scripts run it in their place, for binding
  and for decrypting. It reads the TPM to use from ``TCTI``, not ``TPM2TOOLS_TCTI``, and without it takes the host's
  own TPM (*/dev/tpmrm0*). The device suites and ``keys-setup`` therefore set both variables to the software TPM, and
  check each clevis binding right after ``clevis luks bind``, so that a binding sealed to another TPM fails where it
  is made. They decrypt the token's JWE with ``clevis decrypt``, as ZFSBootMenu does, and not with ``clevis luks
  pass``, which misses a token behind another token where systemd's token plugins are installed (see `Problems found
  and fixed`_). ZFSBootMenu's ``clevis decrypt`` also sets both, to ``LUKS_TPM2_TCTI``, in either runtime.

Running the Tests
-----------------

.. code-block:: bash

  # cargo xtask test devices
  $ cargo build --release -p zbm-vmtest
  # target/release/zbm-vmtest run
  # target/release/zbm-vmtest run layouts-main complex-hotplug

``zbm-vmtest run`` runs every VM test, or the named ones, one virtual machine at a time, and prints a summary. Setups
must run before the scenarios that use their disks (``complex-setup`` before ``complex-healthy`` and so on); a setup
recreates its disks. The groups (``layouts``, ``complex``, ``keys``, ``firmware`` and ``procedures``) use separate
disks, as do ``runtime`` and ``menu``, so several ``zbm-vmtest run`` processes can run different groups at the same
time, given the memory (4 GB per virtual machine) and processors. Tests of the same group in two processes do not run at
once: a test waits while another process runs one of its group (a lock file, ``disks/<group>.lock``), so splitting a
group over two runs saves no time. Each run boots its own links to the ZFSBootMenu images (``zbm/in-use``), so a run
that rebuilds an image does not take it from another; an image out of date is built by one run while the others wait for
it (a lock file beside it).

Environment variables of the VM tests:

=======================  ===========================================================================================
Variable                 Meaning
=======================  ===========================================================================================
``ZBMTEST_WORK``         work directory for disks, images and logs (default */var/tmp/zbm-luks-test*)
``ZBMTEST_IMAGE``        build container image (default ``localhost/zbm-builder``)
``ZBMTEST_RUNTIME``      ``docker`` or ``podman`` (default: ``docker`` when installed)
``ZBMTEST_ACCEL``        ``kvm`` or ``tcg`` (default: ``kvm`` when */dev/kvm* is usable)
``ZBMTEST_REUSE``        ``1`` reuses ZFSBootMenu test images built earlier in the work directory from the same
                         inputs: crypttab, embedded files, configuration, the build container's image ID, and the
                         checkout's sources that go into images (the crates without their tests, ``legacy/``,
                         ``packaging/``, ``config/``, the guest hooks, ``Cargo.lock``, ``.cargo/config.toml`` and
                         the checksums of ``vendor/``); an image built from other sources is built again
``ZBMTEST_OLD_KERNEL``,  kernel and initramfs of a ZFSBootMenu image with an older ZFS, for the ``oldzfs`` tests;
``ZBMTEST_OLD_INITRD``   those tests are skipped when unset, and pass the test images' host ID with ``spl_hostid=``.
                         ``tests/luks/vm/old-image.sh [directory]`` builds one in an ``ubuntu:24.04`` container (Linux
                         6.8, OpenZFS 2.2, the legacy runtime of the checkout): *vmlinuz-bootmenu* and
                         *initramfs-bootmenu.img* in the directory, by default */var/tmp/zbm-luks-test/old*
``ZBMTEST_ZBM_RUNTIME``  ``rust`` (the default) or ``legacy``: the runtime of the ZFSBootMenu images. With ``rust``,
                         image and result names end in ``-rust`` (``complex-healthy-rust``); the ``runtime`` tests
                         choose their runtime themselves, and only the Rust runtime's run in the suite
``ZBMTEST_OVMF_CODE``,   UEFI firmware code and the template of its variables, from one package, for the
``ZBMTEST_OVMF_VARS``    ``firmware`` boot tests; set both or neither. By default, the first installed pair of Debian's,
                         Fedora's and Arch's (see Requirements)
=======================  ===========================================================================================

Each VM test writes to ``$ZBMTEST_WORK/tests/<test>/``:

* ``steps.log``: every command, prompt and check;
* ``serial-<boot>.log``: the serial console of each boot;
* ``result.json``: the number of passed and failed checks, the failures, and why parts did not run;
* ``qemu-<boot>.log``: QEMU's own messages.

A test that did not run, such as an ``oldzfs`` test without an older image, is ``SKIP`` in the summary, not
``PASS``; one that ran without making a check fails.

To find why a volume did not unlock, read the serial log of the Rust runtime's boots: at teardown, the test hook
``15-journal.sh`` prints the runtime's journal there, as ``zbm debug journal`` and ``zbm debug commands`` print it.
``ZW|`` lines are its warnings, such as a clevis failure with the last lines that clevis and tpm2-tools printed;
``ZD|`` lines its debug lines that name ``tpm2_``, ``clevis`` or ``cryptsetup``, such as a tpm2-tools command that
failed, with the TPM's response code and without the authorization value; ``ZC|`` lines the ``clevis``, ``jose``,
``tpm2_*`` and ``cryptsetup`` commands it ran, with their exit statuses. The ``keys`` tests copy these lines into
``steps.log``.

The harness is built as yourself and run as root; ``cargo xtask test vm [<test>...]`` does both, running the harness
with ``sudo env ZBMTEST_...=...`` unless it already runs as root, so that the ``ZBMTEST_`` settings reach it with
either sudo (``sudo-rs`` ignores ``sudo -E``). ``zbm-vmtest list`` lists the tests in the order ``run`` runs them. ``zbm-vmtest compare <work>
<work>`` compares the checks of two runs (two ``ZBMTEST_WORK`` directories, such as those of two commits) message by
message. The harness reads the serial console from a Unix socket in a thread, which feeds the log, a terminal emulator
(the screen as a user sees it) and the text that patterns match, with the terminal's escape sequences removed. A test
that cannot go on (a setup command that fails, a message that does not come in time) records a failed check with the
reason and still writes its result. ``zbm-vmtest run runtime-record-zfs`` (``cargo xtask record-zfs``) and
``runtime-record-fixtures`` are not tests: they record what ``zfs`` and ``zpool`` print as the fixtures of
``zbm-zfs``.

The harness replaced a Python one, whose results it reproduced check for check before the Python harness was removed
(``ROADMAP.md``, R3.6).

``cargo xtask test devices`` runs the device suites one after another, as root, and prints every case and check.
The suites call the LUKS code directly, with the real volumes, software TPM, clevis and GnuPG above, and stand-ins
for device-mapper and security keys.

Device Suites
-------------

``unlock.rs``
  Core unlocking and teardown: automatic discovery (one prompt for volumes with a shared passphrase, non-ZFS volumes
  closed again), empty answers, end of input, retries, ``zbm.luks=off``, ``zbm.luks=`` lists and missing devices,
  ``zbm.luks_key=path:LABEL=``, crypttab key files, ``noauto``, ``nofail``, key scripts, missing key files, duplicate
  devices, volumes already open, the teardown (exporting pools on LUKS, closing mappings, keeping busy ones),
  ``zluks close``, and device specification resolution.

``tokens.rs``
  Key management with a software TPM: TPM2 tokens with and without a PIN through systemd's plugin and the native
  code, wrong and empty PINs, PCR policies after the PCR changed, the TPM dictionary-attack lockout, clevis TPM2,
  disabling tokens; GnuPG key files encrypted symmetrically and to a public key, with the secret key or card absent;
  YubiKey challenge-response in both modes; FIDO2 tokens with and without a PIN, and with the key absent; secrets
  shared by several volumes. The PIN cases run on what ``--tpm2-with-pin=yes`` enrols on the host: Argon2id with
  systemd 262 and later, PBKDF2 before.

``tpm2_tokens.rs``
  systemd 262's TPM2 PIN tokens. On every host, a token whose PIN is hardened with Argon2id, made by hand from the
  SB21 plan's known-answer vector V3 (which OpenSSL computed, not the code under test): V3's sealed secret sealed to
  the software TPM below systemd's storage root key (made from systemd's template when missing) behind a
  ``PolicyAuthValue`` with V3's authorization value, with systemd's attributes (no ``userwithauth``, so that only the
  policy opens it), and V3's passphrase in a key slot; a wrong PIN, then V3's PIN, opens it through ZFSBootMenu's
  own unsealing, not the plugin. Where ``systemd-cryptenroll`` hardens PINs with Argon2id, a token enrolled with
  ``--tpm2-with-pin=direct`` opens with its PIN. Only a real systemd 262 enrolment (the ``keys`` tests and the PIN
  cases of ``tokens.rs`` on such a host) checks the format end to end.

``edge.rs``
  Failure paths and races: a TPM2 token whose key slot was removed; TPM2 and FIDO2 tokens on one volume without a TPM;
  listing every token of a volume, also when ``cryptsetup luksDump`` prints later tokens to standard error (systemd 261
  token plugins); a clevis token behind a TPM2 token with a PIN, and in a detached header; LUKS1 volumes; key scripts
  versus tokens; detached headers; wrong key files; GnuPG files with two recipients; unlocking without a crypttab;
  devices and FIDO2 keys that appear while ZFSBootMenu waits; volumes opened by another session during a prompt; two
  sessions unlocking one volume; the import retry loop (skipped volumes not offered again, nothing new to do,
  ``zbm.luks=off``, no ``cryptsetup``); everything failing; pools on a partition of a mapping and mixed LUKS and plain
  pools at teardown.

``config.rs``
  Configuration parsing: crypttab without a final newline, with CRLF line endings, tabs, blank lines and comments;
  upper-case ``UUID=``, ``PARTUUID=`` and bare UUIDs; ``luks-<UUID>`` names; repeated devices and names; mapping
  names already in use; unknown device specifications; non-LUKS devices; invalid ``key-slot=``, ``keyfile-offset=``,
  ``keyfile-size=`` and ``tries=``; key files inside larger files; empty and directory key files; passphrases with
  spaces, quotes, backslashes, ``$``, non-ASCII characters, a leading dash and 400 characters; volumes with different
  passphrases; USB key sticks that arrive late, never arrive (with and without ``zbm.luks_token_wait=0``), serve two
  volumes, are missing during the import retry, or lack the key file.

Virtual-Machine Tests
---------------------

Images and boot environment
  The ZFSBootMenu images are built by the build container from the source tree, with test hooks that print
  ``zpool status``, ``zluks status``, the runtime's journal and the state at teardown (devices still mapped, pools still
  imported). The test boot environment is built by the container too, again whenever ``tests/luks/vm/be/`` or the build
  container changes (``payload-inputs.txt`` in the work directory records what it was built from): the Ubuntu kernel, a
  dracut initramfs with the ZFS 2.4.4 ``zfs`` module and systemd-cryptsetup, which unlocks the volumes with key files
  and ``rd.luks.uuid=``/``rd.luks.key=`` or ``luks.*`` parameters (no crypttab), and a minimal root file system whose
  ``/sbin/init`` reports the kernel, the ZFS version, the root file system, the device-mapper table, every pool's status
  and feature states, writes to the root dataset, scrubs every pool and powers off.

Following a boot
  The harness answers prompts (LUKS passphrases, ZFS keys, TPM2 PINs, GnuPG passphrases) and records them, so tests
  check exactly which prompts appeared. It hot-plugs disks and USB sticks through the QEMU monitor. Rust images ask at
  start-up in the dialogs of the menu's start-up view rather than on the console; the harness answers them as it
  answers the console prompts, so a test checks the same prompts on both runtimes. It finds a dialog on the screen
  (its field still empty, for the unlock dialog), notes the screen once it has settled, types the answer and waits
  for the screen to change before it looks for the next prompt (``zbm_vmtest::boot::dialogs``). What a dialog said,
  such as the TPM lockout, is recorded with it.

``layouts``: main vdev layouts
  Pools are created in ZFSBootMenu's recovery shell with ``compatibility=openzfs-2.4-linux`` (except one), data is
  written, then the machine boots again with automatic unlocking.

  * ``layouts-main``: single disk, 2-way mirror, 3-way mirror, striped mirrors and RAIDZ1 on 13 LUKS volumes; the
    root is on the 2-way mirror.
  * ``layouts-parity``: RAIDZ2, RAIDZ3 created without a compatibility set (every default feature, zstd and blake3
    active), and dRAID ``draid2:3d:1s`` as the root pool, on 15 volumes; the RAIDZ2 pool also activates the read-only
    compatible features ``fast_dedup``, ``block_cloning_endian`` and ``physical_rewrite``.
  * ``layouts-parity-oldzfs``: the parity pools booted by an image with an older ZFS: every pool imported with the
    *unsupported features* warning, the RAIDZ2 pool despite its active read-only compatible features, and the
    ZFS 2.4.4 boot environment booted.

  Checked: one passphrase prompt for all volumes; every pool ``ONLINE`` in ZFSBootMenu with its vdev layout on LUKS
  mappings; a clean teardown; in the boot environment, ZFS 2.4.4, the root on the expected pool, every pool imported
  ``ONLINE``, the root writable, every scrub clean; ``dynamic_gang_header`` enabled after ``zpool create``, with and
  without a compatibility set.

``complex``: complex pools, failures and races
  A RAIDZ2 pool with special, dedup and log mirrors, a cache and a spare, expanded by RAIDZ expansion; a mirror of a
  LUKS volume with its own passphrase and a plain disk; a mirror of a LUKS partition and a plain partition; the boot
  environment's root uses ZFS native encryption. The setup activates ``raidz_expansion``, ``fast_dedup``,
  ``block_cloning``, ``block_cloning_endian``, ``longname``, ``physical_rewrite``, ``dynamic_gang_header`` (by forcing
  gang blocks), ``zstd_compress``, ``blake3``, ``allocation_classes`` and ``encryption``.

  * ``complex-healthy``: automatic unlocking with two passphrases; every pool ``ONLINE``, cache ``ONLINE``, spare
    ``AVAIL``, five RAIDZ2 members after expansion; the ZFS key asked by ZFSBootMenu and by the boot environment;
    every feature still active in the boot environment.
  * ``complex-crypttab``: the same through an embedded crypttab mixing ``UUID=`` (also upper case), ``ID=`` and
    ``PARTLABEL=``.
  * ``complex-degraded``: a RAIDZ2 member and the plain mirror half missing; both pools ``DEGRADED`` in ZFSBootMenu
    and in the boot environment, whose command line for this boot leaves out the missing volume
    (``zbm.kcl_override``, as *MOD+E* would).
  * ``complex-hotplug``: ``zbm.luks=`` lists every volume and one disk is missing; it is plugged in while ZFSBootMenu
    waits.
  * ``complex-hotplug-auto``: only the auxiliary disks are present; the others, LUKS volumes and the unencrypted
    halves of the mirrors, are plugged in during one interval of the import retry loop (``zbm.retry_delay=60``) and
    unlocked before the next import.
  * ``complex-badkey``: three wrong ZFS keys end in the recovery shell (a root mount failure) with every volume open
    and every pool imported; the key can be loaded there.
  * ``complex-skip-recover``: every passphrase prompt skipped; only the mirrors with unencrypted halves import
    (``DEGRADED``), so ZFSBootMenu finds no boot environment and opens its emergency shell; ``zluks unlock`` opens the
    volumes there, and after the shell ZFSBootMenu imports ``tank`` and boots it from its menu. The menu of the Rust
    runtime says it found no boot environment instead of opening the shell, and the test opens the shell from it.
  * ``complex-oldzfs``: an image with an older ZFS unlocks the volumes and imports the pools without unsupported
    active features, but not the RAIDZ2 pool with ``raidz_expansion`` active, so it boots nothing; ``zpool import``
    names the unsupported feature.

``keys``: key management
  Four partitions enrolled on the host with ``systemd-cryptenroll`` against a software TPM (PIN 1234 on two volumes;
  on the third a TPM2 token with another PIN plus a clevis TPM2 binding as second token) and a GnuPG-encrypted key
  file on the fourth; pools created with ZFS 2.4.4.

  The PINs are hardened as the host's systemd enrols them. With systemd 262 and later, the first and third volumes get
  Argon2id PINs at fixed small costs (``--tpm2-argon2id-memory=64M --tpm2-argon2id-iterations=2
  --tpm2-argon2id-parallelism=4``), which skip systemd's benchmark and fit the 4 GiB machine, and the second volume
  ``--tpm2-with-pin=direct`` (PBKDF2): the first volume then covers an Argon2id PIN, wrong then right, and the second
  the PIN cached from it on a PBKDF2 token. With systemd 255 to 261, every PIN is PBKDF2. ``keys-setup`` reads from each
  token what was enrolled (``zfs0 PIN: argon2id (64 MiB, 2, 4)``, ``pbkdf2`` or ``none``), records it as a check and
  writes it, with the first volume's LUKS UUID, to *disks/keys/hardening*, from which the other tests take their
  expectations; without that file (a setup from before SB21), or when it names another volume (a setup from before SB21
  run since), they fail and ask for ``keys-setup`` again. The legacy runtime refuses Argon2id PINs, so with it, on such
  a host, the first volume asks for its passphrase.

  * ``keys-plugin``: systemd's token plugin; a wrong PIN, the right PIN (reused for the second volume), the third
    volume opened silently by its second token, the GnuPG passphrase; boot into the boot environment. An Argon2id
    PIN never goes to the plugin: the Rust runtime unseals it itself. With the legacy runtime and an Argon2id PIN on
    the first volume, its passphrase comes first.
  * ``keys-native``: the same with ``zfsbootmenu_luks_token_plugins="no"`` (``tpm2-tools``).
  * ``keys-lockout``: the TPM allows one wrong PIN; ZFSBootMenu explains the lockout and falls back to the passphrase.
  * ``keys-notpm``: no TPM; the TPM2 volumes fall back to the passphrase without a PIN prompt.

``firmware``: UEFI boot from NVMe, without a crypttab
  An NVMe disk with 4 KiB sectors, an EFI system partition holding the ZFSBootMenu EFI image as
  *EFI/BOOT/BOOTX64.EFI*, and a LUKS2 partition with 4 KiB encryption sectors and the TRIM and work-queue flags stored
  in its header. ZFSBootMenu selects the volume with ``zbm.luks=UUID=``; the boot environment uses ``luks.uuid=``,
  ``luks.key=`` and ``luks.crypttab=no``.

  * ``firmware-boot``: one passphrase prompt; in the boot environment no prompt, 4096-byte sectors, flags active.
    With the Rust runtime, its image counts down 30 seconds (``zbm.timeout=30``); the test escapes the countdown, the
    menu's power sheet must offer Reboot into Firmware Setup, which OVMF can open (ADR 0018, point 11), and the
    environment is booted from the menu.
  * ``firmware-usbkey``: ``zbm.luks_key=`` names a key file on a FAT USB stick; no prompt.
  * ``firmware-usblate``: the stick is inserted while ZFSBootMenu waits for it; no prompt.
  * ``firmware-nostick``: no stick; ZFSBootMenu waits, then asks for the passphrase.

``procedures``: the documentation, as written
  The commands of :doc:`vdev-configurations` and of the pool sections of :doc:`administration` are extracted from the
  documentation and run with ZFS 2.4.4 and cryptsetup's default key derivation. Placeholder device names
  such as *ata-DISK1-part2* are links to virtual disks; only values the documentation abbreviates (UUIDs, GUIDs) are
  filled in. It runs Examples 1-12 (without the ``nvme-cli`` and installed-system steps of Example 12), the refusal of
  ``zpool add`` for a two-way special mirror on RAIDZ2, ``pool_luks_devices``, removing a cache vdev, replacing a failed
  disk, RAIDZ expansion, turning a single disk into a mirror, adding a vdev, upgrading pools created with the
  ``openzfs-2.3-linux`` set as in :doc:`zfs-versions` (``zpool upgrade`` leaves ``dynamic_gang_header`` disabled, with
  the 2.4 set and with the property ``off``) and making the pool bootable, then reboots and checks the verification
  step.

``runtime``: start-up and pool import with each runtime, without LUKS
  Two unencrypted pools hold the test boot environment as their ``bootfs``: ``tplain`` on one disk, exported by this
  host, and ``tforeign`` on another, left imported by a host with the ID ``deadbeef``. The tests check the runtime
  itself (Phase 5 and package A of Phase 6 of the port plan, ``docs/dev/history/port-roadmap.md``), with an image
  built with ``zfsbootmenu_runtime="rust"`` (``runtime-rust-*``). The ``runtime-legacy-*`` tests boot the legacy
  image with the same scenarios; they are not part of the suite, and run only when named.

  * ``runtime-setup``: creates the pools in the recovery shell of the legacy image, and a third, ``tkeys``, whose
    boot environment is encrypted with a key file kept in its key source ``tkeys/keystore``
    (``org.zfsbootmenu:keysource``), itself encrypted with a passphrase. ``tplain``'s boot environment alone gets an
    ``/etc/resolv.conf``: systemd-resolved's link ``../run/systemd/resolve/stub-resolv.conf``, into its empty
    ``/run``. ``tplain`` also gets ``tplain/crafted``, a filesystem that is no boot environment (mount point
    ``/crafted``, ``canmount=noauto``): the payload's static busybox as ``/bin/busybox``, ``/bin/sh`` linked to it,
    the directories ``/proc``, ``/sys`` and ``/etc``, and four links out of it, ``tmp -> /etc``,
    ``dev -> ../../../../../../../etc/zfs``, ``mnt -> /etc`` and ``kernels -> /tmp/crafted-kernels``; and its child
    ``tplain/crafted/mnt`` (``canmount=noauto``, no ``/boot``), whose name, in the legacy layout of ZFSBootMenu's
    state, puts its mount point and kernel list on those last two links. ``tplain/crafted`` also gets its own
    ``/etc/zfsbootmenu.conf``, holding ``crafted-own``, and a ``/boot`` whose kernels and initramfs images are
    empty files (ROADMAP.md SB20): ``vmlinuz-3`` and ``initramfs-3.img`` with
    ``vmlinuz-3.kcl -> /etc/zfsbootmenu.conf``; ``vmlinuz-4`` with ``initramfs-4.img -> /etc/hostid``, a file it
    does not have; ``vmlinuz-6`` and ``initramfs-6.img`` with a FIFO as ``vmlinuz-6.kcl``; and a kernel and its
    initramfs named ``vmlinuz-9``, a newline, then ``tplain``, ``x`` and ``y`` separated by tabs
    (``initramfs-9…y.img``), which sort last.
  * ``runtime-rust``: ``tplain`` boots after the countdown; process 1 is the runtime's
    start-up program (the Rust supervisor), and hooks see ``BOOTFS``.
  * ``-hostid``: ``tforeign`` alone: host ID matching imports it, and the boot environment gets ``spl_hostid``.
  * ``-strict``: ``tforeign`` alone with ``zbm.import_policy=strict``: no import, the retry prompt appears.
  * ``-force``: ``tforeign`` alone with ``zbm.import_policy=force``: imported at once.
  * ``-prefer``: both pools with ``zbm.prefer=tplain!!``: only ``tplain`` is imported and booted.
  * ``-late``: the disk of ``tplain`` is plugged in during the import retry loop.
  * ``-waitfor``: ``zbm.wait_for`` names that disk, which is plugged in while ZFSBootMenu waits.
  * ``-hooks``: ``zbm.hookroot`` adds a teardown hook from a FAT disk; ``zbm.skip_hooks`` disables a test hook.
  * ``-signals``: the signal dispositions (``SigBlk``, ``SigIgn``, ``SigCgt``) of an early-setup hook and of the
    recovery shell, on the console, recorded in ``signals.json``: both report them, and the shell does not ignore
    Ctrl-C (``SIGINT``), which the start-up program does. The legacy run records ``fzf``'s in the menu too. The Rust
    run then runs ``zfsbootmenu`` from the recovery shell, which the session serves the menu to (ROADMAP.md, PM10), and
    leaves it by its recovery shell: the menu said it was confined, with a seccomp filter, and the kernel logged no
    call it refused (SE11).
  * ``runtime-rust-keysource``: ``tkeys`` alone, booted from the countdown, which skips key sources: ZFSBootMenu
    asks for the boot environment's own passphrase. The boot environment itself is not followed, as its initramfs
    has no key file. ``runtime-legacy-keysource`` also boots it from the legacy menu (``zbm.show``), which asks for
    the key source's passphrase instead and copies the key file from it.

* ``runtime-rust-keyfile`` runs ``zluks open --key-file`` in the Rust image, from the recovery shell on the serial
  console, on a LUKS volume formatted in the VM: the unlocker with the key file alone, refused with a wrong key file
  and opened with the right one, with its JSON journal, which records the refused and the successful attempt and
  holds no key. It took over from ``runtime-rust-pilot`` and ``zluks --pilot open`` (ROADMAP.md, DM6).

* ``runtime-rust-autosize`` boots the Rust image, with the ``virtio_gpu`` driver added, on a virtio GPU with a
  3840×2400 display, and runs ``zbm console-autosize --console /dev/tty1`` from the recovery shell on the serial
  console. With the EDID, which QEMU gives 100 dpi, it must load the 20-pixel font (384×120); with ``edid=off``, the
  32-pixel font of the legacy rule (240×75); with ``zbm.autosize=48``, the 24-pixel font doubled (160×50). At boot
  the hook must leave the serial console alone. A second image, built with ``ConsoleFont: spleen`` in the
  ``generate-zbm`` configuration, must hold the four Spleen fonts and their licence and no Terminus font, load
  Spleen 8×16 with the EDID (480×150), and the native Spleen 32×64 with ``zbm.autosize=64`` (120×37).

* ``runtime-rust-colours`` checks that the console fonts of the Rust image leave the console its 16 colours
  (ROADMAP.md #20). The image adds the ``virtio_gpu`` driver and, as a control, the whole 512-glyph Terminus 8×14. For
  each font, the test draws a bar of the 16 foreground colours on ``/dev/tty1`` (the 8 normal ones, and the 8 bright
  ones bold gives, as the menu's theme draws them), takes a screenshot with the QEMU monitor's ``screendump``, kept as
  ``<boot>-<font>.ppm``, and counts the colours of the bar's line. On QEMU's standard VGA, the VGA text console, the
  image's 256-glyph font must show 16 colours and the whole font 8, which shows that the test sees the loss; on a
  virtio GPU, the framebuffer console, the image's font must show 16, and the count of the whole font is noted.

* ``runtime-rust-drm`` runs the menu prototype on the display without a terminal (ROADMAP.md #19, step 1), in a Rust
  image built with the ``menu-demo`` feature and the ``virtio_gpu`` and ``evdev`` drivers. It boots on a virtio GPU
  and on QEMU's standard VGA in a VESA mode (``vga=0x318``), which ``simpledrm`` drives. Each time, ``zbm debug
  menu-demo --wait --dump /tmp/menu.txt`` runs in the background from the serial console: card0's device must be
  driven by ``virtio-pci`` (the PCI function under ``virtio_gpu``) or ``simple-framebuffer``, the screen's text must
  show the main view (``BOOT ENVIRONMENTS``) with the workspace's tab bar (``[1 Boot]``), a QEMU screenshot
  (``<boot>-menu.ppm``) at least 6 colours, Down typed with ``sendkey`` must move the selection, Enter must boot and
  end the demo, and afterwards the kernel console must draw a 16-colour bar again (``<boot>-console.ppm``).

* ``runtime-rust-console`` runs the Rust runtime on the console on the display (``zbm.console=drm``, ROADMAP.md #19,
  step 2), in a Rust image with the ``virtio_gpu`` and ``evdev`` drivers. Both boots have ``tty1`` as the control
  terminal (``console=ttyS0 console=tty1``) and a second serial port, to which the console writes the text of its
  screen after each change (``zbm.console_mirror=/dev/ttyS1``), kept as ``mirror-<boot>.txt``. On a virtio GPU, the
  countdown must show on the console and a screenshot (``virtio-countdown.ppm``) at least 8 colours, as the TrueType
  font is anti-aliased, and the console's start must name a ``.ttf`` font; Escape typed with ``sendkey`` must open the
  menu, the workspace with its tab bar (``[1 Boot]``), and ``!`` and Enter the recovery shell on the console, and
  ``readlink /proc/self/fd/0`` typed there must name a pseudo-terminal (``/dev/pts/N``); keys are held 50 ms and sent
  200 ms apart, and a failed check notes the console's last screen. The console writes its start (card, display,
  cells, keyboard layout) to the mirror too. The image has the layouts ``us``, ``de``, ``fr``, ``gb``, ``ru`` and
  ``us(dvorak)``, in that order (``zfsbootmenu_keyboard_layouts``; ``menu-keys`` added the last four, and types on
  all six): the console must start with ``us``; ``/libexec/zbm console layout de`` typed in the shell must answer
  ``keyboard: de``; then, typed into ``cat`` (in the image's C locale the shell's line editor may take ``ê`` for
  Meta keys), the keys of ``y`` and ``z`` must type ``zy`` and the dead circumflex and ``e`` must add ``ê``, and
  the same keys after ``echo`` at the shell's prompt must show and print ``zyê``; the same command for ``us``,
  typed with the German layout, must switch back. Ctrl-C typed while ``od -v /dev/zero`` floods the console must
  stop it (the image has no ``yes``). After ``kill -9`` of the console, a screenshot is kept
  (``virtio-fallback.ppm``) and noted with the console's last screen; the start-up program ends with the console's
  terminal, and the supervisor starts the console again, then the recovery shell on it (``ROADMAP.md``, PM6), whose
  message must show on the console; the shell must take ``echo zbm-back-$(readlink /proc/self/fd/0) > /dev/ttyS0`` and
  print ``zbm-back-/dev/pts/N`` (the shell makes the line the test waits for, so keys that reached something else
  cannot pass for it), and ``dmesg | grep on.the.display > /dev/ttyS0`` must show the supervisor's messages that the
  console ended and started again; ``dmesg | grep draws.on.its.cells > /dev/ttyS0`` must show the console's message
  that the menu said hello on the client channel, so that the countdown was drawn on the console's cells
  (``ROADMAP.md``, UI6), not on its terminal. Then the console must be confined (``ROADMAP.md``, SE11, ADR 0012): its
  ``/proc/<pid>/status`` must say ``Uid: 60600``, its own user, ``NoNewPrivs: 1``, ``Seccomp: 2`` and ``CapEff:
  0000000004000000`` (``CAP_SYS_TTY_CONFIG`` alone), the kernel log must hold no seccomp record (audit type 1326)
  after the layouts, the fonts, the hand-back and the reattach ran confined, and both consoles, the first and the one
  started again, must have said they were confined. The shell on the kernel console, once the console is given up, is
  tested by the supervisor's own tests. On ``simpledrm`` (``vga=0x318``), with ``zbm.console_font=psf``, the console's
  start must name a ``.psf`` font; the countdown runs out, the console must write that it handed the display back, and
  the boot environment must boot.

* ``runtime-rust-console-start`` checks how the console on the display starts and what it shows
  (``ROADMAP.md``, M1), with the image of ``runtime-rust-console`` and the drivers of a USB keyboard
  (``xhci_pci``, ``usbhid``, ``hid_generic``). It boots on a virtio GPU without a keyboard (``i8042.nokbd`` leaves the
  machine's PS/2 keyboard out), the kernel console at 800x600, below the display's preferred mode
  (``video=Virtual-1:800x600``), with the mirror kept as ``mirror-start.txt``. The countdown must show, and the
  console's start must name an 800x600 display. A USB keyboard is then plugged in (``device_add usb-kbd``), and Escape
  typed on it must open the menu and the recovery shell, as in ``runtime-rust-console``; the shell must be brush
  (``echo zbm-brush-$BRUSH_VERSION`` prints a version). In the shell, a screenshot
  after ``printf '\e[H\e[2J\e[2 q'`` (a steady block) must have more pixels of the cursor's grey than one after the
  same with ``\e[6 q`` (a steady bar) (``cursor-block.ppm``, ``cursor-bar.ppm``); with Num Lock pressed, ``echo zbm-``
  and the keypad's 4 and 2 must print ``zbm-42``; ``echo zbm-$(echo console) > /dev/console`` must show
  ``zbm-console`` on the console; and after ``echo zbm-$(echo kept)``, ``zbm console release`` and ``zbm console
  reattach``, a screen after the hand-over must show ``zbm-kept`` again, without it being typed. Then what M2 made of
  the console: ``echo zbm-$TERM-$(tput colors)`` must print ``zbm-xterm-256color-256``; ``echo second``, Ctrl-Left
  and ``first-`` must print ``first-second``, the cursor moved back a word in brush's line editor; and a screenshot
  after a bar in colour 208 of the 256, in the true colour (1, 2, 3) and in colour 1 set by the Linux palette sequence
  ``\e]P1123456`` must have pixels of exactly (255, 135, 0), (1, 2, 3) and (0x12, 0x34, 0x56)
  (``colours-256.ppm``).

* ``runtime-rust-console-comfort`` checks the recovery shell of M3 of ``ROADMAP.md``, with the image
  of ``runtime-rust-console-start`` built with the ``secret-test`` feature, booted with ``zbm.console_status=on``.
  In the recovery shell, the status line must name the layout ``us`` and the time, and ``Caps`` while Caps Lock is on.
  ``echo zbm-first-$(stty size)``, Ctrl+Alt+= and the same again must show fewer columns; ``zbm console font`` must
  name them; after Ctrl+Alt+0, the first number of columns must be back. After 80 lines, Shift+PgUp must show a line
  that scrolled off, with the place in the history in brackets. Then a marker line, written by a command that holds
  it only in parts, is scrolled off, and ``zbm debug secrets --cells`` must find it in the console's memory, where
  the terminal's cells hold its characters a cell apart; this shows the search works. ``stty -echo`` opens a prompt
  without echo and a key is typed: the same search must then find nothing in the console's memory.

* ``runtime-rust-console-serial`` checks the serial console the console on the display serves too (ROADMAP.md UI9),
  with the image of ``runtime-rust-console`` booted with ``console=tty1 console=ttyS0``: the countdown and the menu
  must show on the serial console's screen; Escape, ``!`` and Enter typed there must open the menu, the workspace with
  its tab bar (``[1 Boot]``), and the recovery shell. ``echo zbm-serial-$(stty size)`` typed there must see 80 columns
  and 25 rows, with no wider line in the display's mirror; typed on QEMU's keyboard, more columns; typed on the serial
  console again, 80 again. Ctrl+L typed there must clear the serial console's screen and write it again. The other
  console scenarios boot with ``zbm.console_serial=off``, so that the serial console stays theirs.

* ``runtime-rust-console-lines`` checks the menu as lines and the console's text for a Braille display (ROADMAP.md
  UI8), with the image of ``runtime-rust-console`` and both pools: booted with ``TERM=dumb`` on the serial console,
  then with ``zbm.menu=lines``, then with ``zbm.menu=classic`` and ``TERM=dumb`` (the classic menu, which shows as
  lines by itself too), the menu must print its boot environments as a numbered list and say what can be typed, and
  the number of ``tforeign``'s, typed as a line, must boot it. Booted with ``zbm.console=drm``, the menu
  opens the recovery shell, where ``grep`` must find in ``/dev/vcs1`` a word only the shell's output spells: the
  console writes its text into ``/dev/vcsa1``, which ``brltty`` reads.

* ``integrity-setup``, ``integrity-unattended``, ``integrity-lockdown``, ``integrity-measured``,
  ``integrity-hookroot`` and ``integrity-locked`` check the boot's
  integrity in the Rust runtime (ROADMAP.md SE10). ``setup`` formats a LUKS2 volume on d0 on the host and enrols it
  with ``systemd-cryptenroll`` for TPM2 without a PIN, bound to PCR 9 as it is before ZFSBootMenu measures the boot
  (zeros, a software TPM; SeaBIOS leaves PCRs 8 and 9 alone), then creates, in the recovery shell, the
  pool ``tauto`` on it, ``tplain`` on d1 and ``tforeign`` on d2, left imported by the host ``deadbeef``, each with the
  test boot environment. ``unattended`` boots three times. With the TPM and ``zbm.prefer=tauto``, the volume unlocks
  itself with nothing asked, start-up says it holds to it, ``tforeign`` is not adopted (``hostid`` imports as
  ``strict``), and ``tauto``'s boot environment boots by itself. With the TPM and ``zbm.prefer=tplain``, the menu shows
  and nothing boots after the countdown, as ``tplain`` is on no volume that unlocked itself, which start-up says.
  Without the TPM, the passphrase is typed, and ``tplain``'s boot environment boots by itself. ``lockdown`` boots with
  ``lockdown=integrity`` and only d1: the boot environment's kernel, which is not signed, must not be loaded, and
  ZFSBootMenu must say that lockdown kept it to ``kexec_file_load``. It needs a ZFSBootMenu kernel with the lockdown
  LSM; with one that lacks it, or a signed boot environment kernel, the kernel boots and the check fails.
  ZFSBootMenu keeps its log off the serial console, so what start-up and the boot say is read from the kernel log:
  the one a boot that reaches its boot environment saves on a FAT disk (``zbm.save_logs``), or ``dmesg`` in the
  recovery shell, opened from the menu, after a boot that stays in it.
  ``measured`` boots ``tauto``'s boot environment with the TPM and only d0 (ADR 0008). The token must unseal (PCR 9
  is unchanged before the measurement); in the boot environment, whose initramfs has the host packages' dracut module
  ``zfsbootmenu-measured``, the event log must be in ``/run/log/zfsbootmenu`` and hold the starts of PCRs 8 and 9,
  the kernel, the initramfs, the command line and the separator; PCRs 8 and 9 (``/sys/class/tpm/tpm0/pcr-sha256``)
  must be what the log replays to; the kernel's and the initramfs's digests must be those of the payload's files, as
  ``zbm measure predict`` computes them; the command line measured must be the one the kernel got; and PCR 9 must
  have moved on from the value the token is bound to, so the booted system cannot unseal it.
  ``hookroot`` (ADR 0009) enrols ``auto0`` again on the host with two TPM2 tokens: one bound to PCR 9 as zeros, for
  the other scenarios, and one bound to PCR 9 after an ``early-setup.d`` hook, computed as ZFSBootMenu measures it.
  It boots ``tauto``'s boot environment twice with the TPM and ``zbm.hookroot`` on a FAT disk: with that hook, the
  hook must run, the volume must unlock with nothing asked, and the log the boot environment kept must replay to the
  value enrolled; with another hook of the same name, the hook runs but the passphrase must be asked.
  ``locked`` (ADR 0010) boots an integrity image locked with a PIN (``zfsbootmenu_lock_hash``) twice with the TPM. With
  ``zbm.prefer=tauto``, the default boot must ask nothing. With ``zbm.prefer=tplain``, which waits in the menu, the
  toolbar must mark the edit of the command line with the PIN (``Edit PIN``) before any PIN is typed, the
  recovery shell must ask for the PIN, refuse a wrong one, and open with the right one after a delay of a second at
  least; in it, ``zfs-chroot tplain/ROOT/be`` must ask for the PIN again (ADR 0018, point 8), then for a read-only
  chroot, whose shell must read the environment's ``/etc/os-release`` and be its ``/bin/sh`` (``/proc/$$/cmdline``,
  SB16), and end with 0 once that shell ended; once the recovery shell ended, booting ``tauto``'s environment, which
  is not the default, must ask for the PIN again, on the console, and boot once it is typed.

* ``secrets-setup``, ``secrets-passphrase`` and ``secrets-keyfile`` check that no secret outlives its use
  (ROADMAP.md #1). ``setup`` creates, in the recovery shell, a LUKS2 volume on disk s0 with two key slots, a long
  passphrase and a key file, both unlike anything else in memory, and the pool ``tsecret`` on it. The other two boot a
  Rust image built with the ``secret-test`` feature, with ``init_on_free=1`` and ``zbm.luks=UUID=``: ``passphrase``
  types the passphrase into the unlock dialog of the start-up view, which reads keys into buffers it wipes; ``keyfile``
  names the key file on a FAT USB stick (``zbm.luks_key``), and no prompt may appear. A teardown hook runs just before
  ``kexec``: ``zbm debug secrets`` searches the memory of every other process, their command lines and environments, and
  every file on the file systems in memory, for both secrets, given in hexadecimal. It must search and find nothing, and
  the kernel must say that it zeroes freed memory (``heap free:on``). The hook also reads the journal: the volume must
  have been opened by a keyholder (``zbm unlock serve``, ROADMAP.md SB10), the process whose ID its client logged as
  the one it started. The test notes how the image's kernel lets secrets be kept (``Secret`` with ``memfd_secret``,
  else ``Locked``).

* ``runtime-rust-recovery`` checks the recovery shell's tools, which are ``zbm``'s in Rust images (ROADMAP.md SB6,
  ADR 0018), in one boot of the Rust ``auto`` image on the group's machine, which boots from a BIOS, with d0
  (``tplain``) and a 64 MB FAT disk ``esp``, made fresh for each run, and ``zbm.import_policy=zbmtest`` on the command
  line, an import policy start-up does not know, so that the kernel log holds a warning. In order:

  * the menu's Recovery Tools (``!``) offer Chroot; the chroot of ``tplain``'s environment, on a pool imported
    read-only, asks first, and Enter keeps it read-only; its shell reads the environment's ``/etc/os-release``, and
    ``exit`` is back on the Recovery Tools;
  * the Recovery Tools list Reboot and Power Off but no Firmware Setup, which a BIOS cannot open; Enter opens the
    recovery shell;
  * ``firmware-setup`` says why it cannot and exits 1; ``reboot --help``, ``poweroff --help`` and ``shutdown --help``
    print the usages of ``zbm``'s ``reboot`` and ``poweroff``, not those of the host's programs that dracut installs
    too (none is run, as each would end the machine);
  * ``logs | cat`` exits 0 and prints start-up's warning about the import policy;
  * ``zbm help | cat`` exits 0 and lists ``zfs-chroot``; ``zbm --help`` prints ``zbm``'s usage, not the menu's;
    ``help | cat``, the shell's alias, lists ``zfs-chroot`` too; ``help`` on the terminal opens the pager on the
    commands, and ``q`` leaves it, ``help`` ending with 0;
  * ``zreport | cat`` exits 0 and lists the built-in step ``teardown.d/80-luks-close.sh``, to run;
  * ``zsnapshots tplain/ROOT/be`` opens the menu on the Snapshots tab of that environment, and its recovery shell
    (``!`` and Enter) ends it, ``zsnapshots`` ending with 0;
  * ``command -v fzf`` fails: Rust images have no ``fzf``;
  * the ``.bashrc``'s completion, called as Tab calls it after ``zsnapshots tplain/``, offers ``tplain/ROOT/be``
    alone;
  * ``zfs-chroot tplain/ROOT/be`` asks as the menu's chroot does, Enter keeps it read-only, its shell is the
    environment's ``/bin/sh`` (``/proc/$$/cmdline``; the link to ``/bin/busybox`` is followed inside the root, SB16)
    and reads ``/etc/os-release``, and ``exit`` ends it with 0;
  * ``zfs-chroot tplain/crafted`` (ROADMAP.md SB16), read-only after Enter: its notices say that ``/tmp`` and ``/dev``
    are not mounted, each a link, and not that ``/tmp`` is mounted; in its shell, the image's ``/proc/1/mountinfo``
    has nothing mounted on ``/etc`` or ``/etc/zfs``, ``/proc`` and ``/sys`` are mounted, and the shell is
    ``/bin/sh``; the shell then mounts a ``tmpfs`` over its own ``/``, and ``exit`` ends ``zfs-chroot`` with 0;
    after it, ``/proc/self/mounts`` has nothing below ``/zfsbootmenu/environments/tplain/crafted`` and nothing on
    ``/etc`` or ``/etc/zfs``, and the filesystem, mounted read-only on ``/tmp/c`` meanwhile, still has its links
    ``tmp`` and ``dev``. The notices, the shell's arguments and the mounts go into the test's notes;
  * the kernel searches of ``tplain/crafted/mnt`` while ``tplain/crafted`` is mounted (ROADMAP.md SB19):
    ``mount_zfs tplain/crafted`` prints ``/zfsbootmenu/environments/tplain/crafted/mnt``;
    ``find_be_kernels tplain/crafted/mnt`` (the library's, on the native ``be_location``) finds no kernel and ends
    with 1; ``zkexec tplain/crafted/mnt x x`` searches the child, mounts it for its boot and fails at ``x``, which
    the boot finds missing in the child since SB20: Enter answers the failed boot's prompt, and it ends with 1. Then
    ``/tmp/crafted-kernels`` does not exist, ``/zfsbootmenu/environments/tplain/crafted/+mnt`` is a directory,
    nothing is mounted on ``/etc``, and once ``tplain/crafted`` is unmounted nothing is left below its path in the
    state;
  * the kernel search and the boot of ``tplain/crafted``, whose ``/boot`` links out of it (ROADMAP.md SB20):
    ``zkexec tplain/crafted vmlinuz-4 initramfs-4.img`` searches it, which the FIFO does not hold up (300 s at
    most), mounts it for its boot and is refused at the initramfs, missing inside it: Enter answers the failed
    boot's prompt (``Unable to load kernel or initramfs into memory``), it ends with 1, and ``dmesg`` holds the
    reason, ``initramfs-4.img`` and ``is missing in the environment``. The prompt and the status alone would not
    tell this from a load that fails. Then, through ``cat -A``, every line of the kernel list
    ``/zfsbootmenu/environments/tplain/crafted/kernels`` starts with ``tplain/crafted`` and a tab, and the lines
    are those of ``vmlinuz-3`` and ``vmlinuz-6`` alone; the library's ``select_kernel tplain/crafted`` prints the
    line of ``vmlinuz-6``, not ``tplain``, ``x`` and ``y.img`` (the newline name's last piece); the cached
    ``kcl/boot:vmlinuz-3.kcl`` holds ``crafted-own``, the environment's own file, not the image's
    configuration, and no ``boot:vmlinuz-6.kcl`` is cached. Last, a guard that held before SB20 too: nothing is
    mounted on ``/zfsbootmenu/environments/tplain/mnt`` or below ``tplain/crafted``'s path in the state;
  * ``mount_esp /dev/disk/by-id/virtio-esp`` mounts the FAT disk read/write at ``/mnt/virtio-esp`` and prints that,
    and run again prints where it is mounted already;
  * last, ``zkexec tplain/ROOT/be vmlinuz-KVER initramfs-KVER.img`` boots the environment by its kernel's files,
    through the menu's boot, which the boot environment's report shows.

  The host needs ``mkfs.vfat``, as for ``runtime-rust-saved``. Not covered by a VM test: the completions but that one
  (unit tests), ``mount_esp`` without an argument (the FAT disk has no GPT), a hook's ``zfs_chroot``, a chroot of an
  encrypted environment or over SSH, and ``reboot``, ``poweroff`` and a reboot into the firmware's setup, which end
  the machine.

* ``runtime-rust-resolv`` checks that names resolve in a chroot with ZFSBootMenu's name servers (ROADMAP.md SB15). Its
  Rust image, ``auto-net``, is built with NetworkManager, installed by ``build-init.sh -p network-manager`` as
  :doc:`/general/container-building/example` tells users, and dracut's ``network-manager`` module; the machine has
  QEMU's user network and ``ip=dhcp rd.neednet=1`` on its command line, and d0 (``tplain``). In order:

  * before the countdown, an early-setup hook prints a ``ZBMTEST-NET`` line: the image's address must be in
    ``10.0.2.0/24`` (the network was up before start-up ran), NetworkManager must have finished, and the image's
    ``/etc/resolv.conf`` must name QEMU's name server ``10.0.2.3``; each is a check of its own;
  * ``zfs-chroot tplain/ROOT/be``, read-only: its notices say ``/run`` is in memory, read/write, then that
    ``/etc/resolv.conf -> /run/systemd/resolve/stub-resolv.conf`` is mounted read-only, before ``/tmp``; in the
    chroot, ``/etc/resolv.conf`` names ``10.0.2.3``, ``/proc/mounts`` shows the file mounted read-only, writing it
    fails on a read-only file system, and ``busybox nslookup example.org`` must get a reply from ``10.0.2.3``: an
    address, or an answer such as NXDOMAIN or SERVFAIL; no reply, or a reply from another server, fails. Its output
    goes into the test's notes; ``exit`` ends ``zfs-chroot`` with 0;
  * after the chroot, nothing it mounted is left in ``/proc/self/mounts``, and ``tplain``'s environment, mounted
    read-only meanwhile, still has its link and an empty ``/run``.

  The menu's chroot is the same code, which ``runtime-rust-recovery`` opens.

* ``runtime-rust-saved`` checks the saved boot logs and bug reports (ROADMAP.md #9). Besides d0, the machine has a
  FAT disk labelled ``ZBMLOGS``, made fresh for each run, and both boots have ``zbm.save_logs=LABEL=ZBMLOGS``. The
  first boot's countdown boots ``tplain``'s boot environment, which must boot. The machine then restarts with the same
  disks; in the recovery shell, ``/libexec/zbm debug saved`` must list one saved boot, with a journal that is not
  empty and the kernel log, and ``/libexec/zbm report`` must write a report. After the machine stops, the host reads
  the disk with ``mtype``: the saved journal must be the first boot's (it holds ``running init stage``) and must have
  been saved once the kernel was loaded and before the teardown hooks ran (it names ``kexec``, and
  ``teardown.d`` only in the system report that start-up logs, which lists the enabled hooks), the kernel must have been loaded by ``kexec_file_load`` (ROADMAP.md, SB4), and the report's ``report.txt`` must show the
  versions, the pool ``tplain`` and no LUKS volume, beside this boot's journal. In the same recovery shell, the
  reports of ``zbm-debug(8)`` must end with 0 and show this boot's start-up: ``config`` the option
  ``zbm.save_logs=LABEL=ZBMLOGS``, ``state`` the state directory without the journal, ``journal`` the init stages,
  ``commands`` the pool import and a summary, ``pools`` the pool ``tplain`` and ``luks`` no LUKS volume.

* ``runtime-rust-gpu`` checks that the image's graphics drivers load before anything is asked, for the GPUs
  ``zbm.gpu`` chooses (ROADMAP.md #17). The image takes ``virtio_gpu`` and ``bochs``, the drivers of QEMU's virtual
  GPUs, through ``zfsbootmenu_graphics_drivers``; the machine has QEMU's standard VGA and a virtio GPU at
  ``0000:00:09.0`` that is not a VGA (``virtio-gpu-pci``), since QEMU leaves its standard VGA out when another VGA
  is added. Each boot first shows the image's list of drivers and its ``modprobe.d`` file, which must keep udev
  from loading them, the drivers loaded and the display controllers. The log must name the virtio GPU as known to
  come back after ``kexec``. Without ``zbm.gpu``, both GPUs must have their driver, loaded before the start-up program and its
  countdown, as the order of the kernel log shows (``zfsbootmenu-preinit`` turns kernel messages on the console off
  first). With ``zbm.gpu=0000:00:09.0``, only the virtio GPU has a driver, and the standard VGA a driver
  override that no driver matches. With ``zbm.gpu=off``, neither GPU has a driver, which also shows that udev did not
  load them before ZFSBootMenu, and the log says why. A fourth boot lets the countdown boot the environment: before
  ``kexec``, the kernel log on the serial console (which a teardown hook of the image turns on again) must say that
  both GPUs were handed back, unbound from ``virtio-pci`` and ``bochs-drm``, and the environment's ``BE-DRM`` line
  must name a card for each, with ``virtio_gpu`` and ``bochs`` (the test boot environment's initramfs has both).
  That boot saves its logs on a FAT disk (``zbm.save_logs=LABEL=ZBMGPULOGS``), and the kernel log saved there must
  hold the hand-back, which comes after the save.

``menu``: the menu's tasks, through its keys
  The core tasks of the menu of the Rust runtime (ADR 0016, point 16), each driven through the menu's keys, on the
  serial console and on the display, on four disks of the group's own: d0 of 1 GB, d1 to d3 of 384 MB. ``menu-setup``
  runs first, and the others in the same month (UTC): the timeline folds the snapshots of an earlier month under its
  header, so a test then refuses to run and asks for ``menu-setup`` again. Each serial test boots the Rust ``auto``
  image, and ``menu-display`` and ``menu-keys`` the console's (below), on fresh copies of the disks the setup kept, with
  ``zbm.timeout=30 zbm.prefer=tmenu!!``, which imports ``tmenu`` alone at start-up and leaves the other pools to the
  menu, so a test that fails costs only itself and can run again alone. What the serial tests did to the disks is
  checked in the recovery shell, which the palette opens.

  * ``menu-setup``: makes the pools in the recovery shell of the legacy ``auto`` image, as ``runtime-setup`` does, with
    the payload disk, then keeps sparse copies of the four disks (``pristine-0.img`` to ``pristine-3.img``). ``tmenu``
    (d0) holds the test boot environment with a second kernel, ``0.0.1-zbmtest``, a copy of the first with its
    initramfs, and in ``/zbmtest`` three files owned by 1234:5678 with the mode 0640; its snapshots, oldest first, are
    ``one``, ``two`` (cloned as ``tmenu/two-clone``), ``held`` (held by ``zbmtest-hold``), ``three`` (with the bookmark
    ``#three``), then a file changed and one removed, ``four`` and ``five``. ``tother`` (d1) has a checkpoint, and
    ``tother/after`` made after it; ``tlocked`` (d3) is in a LUKS2 volume with a fixed UUID and the passphrase ``pw``;
    ``tforeign`` (d2) is left imported by the host ``deadbeef``.
  * ``menu-snapshots``: on the serial console, a rollback to ``four``; one to ``one`` refused, its review page naming
    the clone and the hold; a new snapshot; a clone; a duplicate; the differences since ``one`` and the restore of the
    changed and the removed file; the destroy of ``one`` and ``three``, marked; the destroy of ``held`` and of ``two``
    refused; one destroyed from the command line (``:``); and last the clone and promote of ``four``. The recovery
    shell, opened three times, checks that the space the snapshots hold fell by what ``zfs destroy -n -v -p`` said
    destroying them frees (ROADMAP.md #15), the datasets, snapshots and bookmark left, the restored files' contents,
    owner and mode, and the restore's safety snapshot ``be@before-restore-*`` (ROADMAP.md #21).
  * ``menu-pools``: on the serial console, ``tother`` imported read-only, read/write and read-only again, then rewound
    to its checkpoint after its review page; ``tforeign`` imported by force after its review page, which names the host
    ``deadbeef``, then exported from the command line, whose dry run must show ``zpool export tforeign`` before
    ``Enter`` runs it; the volume unlocked with ``pw`` and ``tlocked`` imported; last ``tforeign`` imported as
    its last host. The shell checks which pools are read-only, ``tother/after`` and the checkpoint gone, the host ID
    ``deadbeef`` and the volume's mapping.
  * ``menu-boot``, in three boots: with a FAT disk for ``zbm.save_logs``, the command line's entries, with none to give
    boot tries back or to re-seal, and none to reboot into the firmware's setup, which the machine's BIOS cannot open
    (ADR 0018, point 11; ``menu-display`` replays the same steps); the command line of ``tmenu/ROOT/be`` saved for every
    boot with ``zbmtest.saved=1`` added (``BOOT_SAVED``): ``Set the Command Line of tmenu/ROOT/be`` on ``:`` opens the
    editor for every boot, its dry run must show ``org.zfsbootmenu:commandline=`` and the note on PCR 8, and once it
    runs the inspector must say the line is set here; the second kernel booted with ``zbmtest.edited=1`` added to that
    line for this boot, both of which the boot environment's ``BE-CMDLINE`` must show, and the boot's ``boot.json``
    record the kernel; then a clone of ``five`` booted from the command line, whose dry run must show ``zfs clone``
    before ``Enter`` runs it and whose ``BE-ROOT`` must be ``tmenu/ROOT/booted``; then the command line's Power Off.
  * ``menu-display``, in five boots: the tasks of the three on the console on the display, with the image of
    ``runtime-rust-console`` (``zbm.console=drm zbm.console_serial=off``), the keys typed with ``sendkey`` and the
    screens read from the console's mirror on the second serial port (``zbm.console_mirror=/dev/ttyS1``). Each boot
    answers the start-up view's LUKS dialog empty when it shows, which leaves the volume to the menu, then does one
    part: the snapshots and the pools, the export after its dry run, each ending with Power Off; the kernel and the
    edited command line, with a FAT disk; the clone, after its dry run; and the command line's Reboot, which resets the
    machine: QEMU ends, after ``sysrq: Resetting`` or with no line, since the kernel may reset before its console
    prints one, but not after a line of another ending (a reboot, a power-off or a panic). It opens no recovery shell, which runs on the console's pseudo-terminal: it checks
    what the menu shows after each step, and leaves the disks to the serial tests.
  * ``menu-keys``, in one boot: the menu's keys on the six layouts of ADR 0007's check (UI15), ``us``, ``de``, ``fr``,
    ``gb``, ``ru`` and ``us(dvorak)``, on the console on the display, with the image and the command line of
    ``menu-display`` and the console's status line (``zbm.console_status=on``). With the countdown stopped, it plays
    eight rounds in the image's order of layouts: ``us``, ``de``, ``fr``, ``fr`` with Caps Lock, ``gb``, ``ru``, ``ru``
    with Caps Lock and ``us(dvorak)``. A round on a new layout presses Super+Space (QEMU's ``meta_l-spc``) and waits
    for the status line to name the layout, and a Caps Lock round for it to say ``Caps``. Keys are pressed by their
    place (QEMU's key names), and the mirror must show what rule 3 of the key map gives: on ``de``, Shift with the
    ``/`` key types ``_``, which counts as ``?``; on ``fr``, ``é`` and ``&`` (the ``2`` and ``1`` keys) count as ``2``
    and ``1``, ``!`` opens the recovery tools and ``§`` counts as ``?``; on ``ru``, ``д`` counts as ``l`` (the kernels),
    ``с`` as ``c`` (the clone's name) and Shift with the ``/`` key types ``,``, which counts as ``?``; on
    ``us(dvorak)``, ``l`` and ``n`` count as typed, and Shift with the ``[`` key types ``?``; with Caps Lock, ``É`` and
    ``Д`` count as their letters. Each expected screen differs from the one before it, so a screen left over cannot
    pass. If Super+Space does not reach the console under QEMU, ``SUPER_SPACE = false`` in
    ``crates/zbm-vmtest/src/scenarios/menu/keys.rs`` boots once for each layout instead, with
    ``zbm.keyboard_layout``.

Results
-------

Latest run of every test with the legacy runtime: 20 October 2026, with software emulation (TCG); with the Rust
runtime, see below. The build container image was Ubuntu 26.10 with
Linux 7.3.0-9-generic, OpenZFS 2.4.4 (``zfs-2.4.4-1ubuntu4``), cryptsetup 2.8.7, systemd 261 and dracut 112. The
``oldzfs`` tests used a ZFSBootMenu image built on Ubuntu 24.04 with OpenZFS 2.2.2 and Linux 6.8. The image's
systemd 261 token plugin does not know systemd 262's Argon2id PINs; the Rust runtime unseals those itself, whatever
plugin the image has.

Device suites
~~~~~~~~~~~~~

The device suites run the 252 checks of the Bash suites they were ported from, against the Rust runtime (``unlock``
52, ``tokens`` 55, ``edge`` 81 and ``config`` 64), 254 where the kernel reads the GPT of a loop device: ``config``'s
two ``PARTUUID=`` cases then run too (66). The three checks of the Bash suites that reached inside the legacy code are
unit tests. Beside them run the two checks of the salted, encrypted TPM session, the check of the PIN's hardening in
``tokens`` (58 in all), the two checks of the key devices' directory in ``unlock`` (54 in all, SB18), and
``tpm2_tokens``'s 8 checks, 12 where ``systemd-cryptenroll`` hardens PINs with Argon2id: 265 checks in a container
with systemd 255 whose kernel has no GPT support, and 271 on a host with systemd 262 whose kernel reads the GPT, such
as Fedora 45. Before SB18 they were 263 and 269; the 263 all passed in such a container on 15 November 2026, also
with ``fido2-tools`` and ``ykpers`` removed, a LUKS volume of the host's own on a loop device and a ``hidraw`` device
of its own. ``cargo xtask test devices`` runs them on the host and in the build container.

Virtual-machine tests
~~~~~~~~~~~~~~~~~~~~~

The images were built by the build container from this source tree. When a test found a problem, the problem was
fixed and the tests that exercise the changed code ran again on rebuilt images; the table lists the last run of each
test. Durations are with software emulation and up to three virtual machines at a time.

==========================  ======  ======  ========
Test                        Passed  Failed  Duration
==========================  ======  ======  ========
``layouts-main``            44      0       16 min
``layouts-parity``          37      0       21 min
``layouts-parity-oldzfs``   16      0       8 min
``complex-setup``           19      0       7 min
``complex-healthy``         37      0       16 min
``complex-crypttab``        36      0       15 min
``complex-degraded``        30      0       16 min
``complex-hotplug``         36      0       14 min
``complex-hotplug-auto``    36      0       16 min
``complex-badkey``          4       0       12 min
``complex-skip-recover``    40      0       16 min
``complex-oldzfs``          4       0       3 min
``keys-setup``              9       0       3 min
``keys-plugin``             13      0       6 min
``keys-native``             13      0       8 min
``keys-lockout``            13      0       8 min
``keys-notpm``              13      0       8 min
``firmware-setup``          3       0       2 min
``firmware-boot``           14      0       3 min
``firmware-usbkey``         14      0       3 min
``firmware-usblate``        14      0       4 min
``firmware-nostick``        14      0       4 min
``procedures``              78      0       47 min
``runtime-setup``           3       0       1 min
``runtime-legacy``          15      0       4 min
``runtime-rust``            15      0       4 min
``runtime-legacy-hostid``   15      0       5 min
``runtime-rust-hostid``     15      0       4 min
``runtime-legacy-strict``   2       0       1 min
``runtime-rust-strict``     2       0       1 min
``runtime-legacy-force``    3       0       1 min
``runtime-rust-force``      3       0       1 min
``runtime-legacy-prefer``   16      0       5 min
``runtime-rust-prefer``     16      0       4 min
``runtime-legacy-late``     15      0       3 min
``runtime-rust-late``       15      0       5 min
``runtime-legacy-waitfor``  15      0       3 min
``runtime-rust-waitfor``    15      0       4 min
``runtime-legacy-hooks``    13      0       3 min
``runtime-rust-hooks``      13      0       3 min
``runtime-legacy-signals``  3       0       1 min
``runtime-rust-signals``    9       0       1 min
Total                       740     0
==========================  ======  ======  ========

Virtual-machine tests with the Rust runtime
~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~

The same tests, with images built with ``zfsbootmenu_runtime="rust"``, the default of the harness since 27 October
2026, with KVM (``ZBMTEST_ACCEL=kvm``), in four lanes at a time. Earlier full runs passed on 27 October 2026, at the
commits from ``632e0c85`` to ``c1cd05c2``, and on 28 October 2026 at ``ec817dde``. The table is of the run of 1 to 3
November 2026, after the image plan in Rust (SB8), the host tools as one crate (DM10) and the EFI image without
``objcopy`` (CD12): the groups ``layouts``, ``complex``, ``keys``, ``firmware``, ``procedures``, ``secrets`` and
``integrity`` passed at ``4c601d77``, on images rebuilt for that run, whose durations include building them; the
``runtime`` group passed at ``8f349b72``, on images built at ``745674cf`` (the commits between change only the
harness), whose durations do not. The run found the problems listed below as of November 2026, each fixed before its
test's last run. The build container image was the same as above. The ``oldzfs`` tests did not run (no older image in
the work directory); their rows are of the run of 27 October, with an image that ``tests/luks/vm/old-image.sh`` built
on Ubuntu 24.04 (Linux 6.8.0-147, OpenZFS 2.2.2). Durations are with KVM, which is several times faster than the
software emulation of the table above.

The last full run, on 15 November 2026 at ``18a4ef01``, on a Fedora 45 host (systemd 262) with KVM and rebuilt images,
passed every test: 1,388 checks, none failed, the two ``oldzfs`` tests skipped; the device suites passed their 269
checks on that host, and the legacy runtime's ``keys`` tests their 52. After SB20 every test ran again on that host:
its own lanes at ``953201f9`` (298 checks) and all the others at ``14b37f50`` (1,161 checks, the legacy ``keys``
tests among them), none failed. The table below is of the run of 1 to 3 November.

================================  ======  ======  ========
Test                              Passed  Failed  Duration
================================  ======  ======  ========
``layouts-main-rust``             44      0       8 min
``layouts-parity-rust``           37      0       8 min
``layouts-parity-oldzfs-rust``    16      0       2 min
``complex-setup-rust``            19      0       4 min
``complex-healthy-rust``          37      0       4 min
``complex-crypttab-rust``         36      0       6 min
``complex-degraded-rust``         30      0       4 min
``complex-hotplug-rust``          36      0       4 min
``complex-hotplug-auto-rust``     36      0       4 min
``complex-badkey-rust``           4       0       3 min
``complex-skip-recover-rust``     40      0       4 min
``complex-oldzfs-rust``           4       0       4 min
``keys-setup-rust``               9       0       3 min
``keys-plugin-rust``              13      0       3 min
``keys-native-rust``              13      0       3 min
``keys-lockout-rust``             13      0       3 min
``keys-notpm-rust``               13      0       3 min
``firmware-setup-rust``           3       0       4 min
``firmware-boot-rust``            14      0       3 min
``firmware-usbkey-rust``          14      0       3 min
``firmware-usblate-rust``         14      0       3 min
``firmware-nostick-rust``         14      0       3 min
``procedures-rust``               78      0       15 min
``runtime-setup``                 4       0       1 min
``runtime-rust``                  15      0       3 min
``runtime-rust-hostid``           15      0       1 min
``runtime-rust-strict``           2       0       1 min
``runtime-rust-force``            3       0       1 min
``runtime-rust-prefer``           16      0       1 min
``runtime-rust-late``             15      0       1 min
``runtime-rust-waitfor``          15      0       1 min
``runtime-rust-hooks``            13      0       1 min
``runtime-rust-signals``          6       0       1 min
``runtime-rust-keysource``        4       0       1 min
``runtime-rust-keyfile``          7       0       1 min
``runtime-rust-crash``            7       0       2 min
``runtime-rust-autosize``         9       0       5 min
``runtime-rust-colours``          5       0       3 min
``runtime-rust-drm``              12      0       3 min
``runtime-rust-console``          27      0       17 min
``runtime-rust-console-start``    16      0       12 min
``runtime-rust-console-comfort``  12      0       18 min
``runtime-rust-console-serial``   10      0       1 min
``runtime-rust-console-lines``    10      0       1 min
``runtime-rust-saved``            37      0       1 min
``runtime-rust-gpu``              25      0       4 min
``secrets-setup-rust``            2       0       4 min
``secrets-passphrase-rust``       5       0       3 min
``secrets-keyfile-rust``          5       0       3 min
``integrity-setup-rust``          4       0       3 min
``integrity-unattended-rust``     22      0       9 min
``integrity-lockdown-rust``       2       0       3 min
``integrity-measured-rust``       14      0       3 min
``integrity-hookroot-rust``       22      0       6 min
``integrity-locked-rust``         22      0       4 min
Total                             920     0
================================  ======  ======  ========

The ``menu`` group (UI10e, ADR 0016 point 16, and ``menu-keys`` of UI15) has not run yet, so the table has no rows for
it. With KVM, and without building its images (the Rust ``auto`` image, the legacy one for ``menu-setup``, and
``runtime-rust-console``'s for ``menu-display`` and ``menu-keys``, which the ``runtime`` group builds too),
``menu-setup``, ``menu-pools`` and ``menu-boot`` are expected to take about 3 minutes each, ``menu-snapshots`` about
4.5, ``menu-display`` 9 to 11 and ``menu-keys`` about 4 (a boot of about 2 minutes and eight rounds of about 15 s;
about 12 with one boot for each layout), about 27 in all. UI14's steps add about a minute: ``menu-pools``' dry run
about 10 s, ``menu-boot``'s saved command line about 40 s and its clone's dry run about 10 s, and ``menu-display``'s
two dry runs about 20 s.

SB6 (ADR 0018) adds a test and four steps, none run yet. With KVM, ``runtime-rust-recovery`` is expected to take
about 7 minutes without building its image (an estimate from its steps: the boot and the escaped countdown, two
chroots, ``zsnapshots``'s menu and ``zkexec``'s boot, a minute or so each, and a few seconds for each other
command). ``integrity-locked``'s second PIN and chroot add about a minute, ``firmware-boot``'s 30-second countdown and
power sheet about a minute with the Rust runtime, and the command line's firmware entry about 10 s to ``menu-boot``
and to ``menu-display`` each.

SB15 adds ``runtime-rust-resolv``, not run yet. With KVM, it is expected to take about 3 minutes without building its
image (a minute to the countdown, 5 to 15 s of DHCP, about a minute for the chroot and its checks); building
``auto-net-rust`` adds the installation of NetworkManager to the usual build.

SB16 adds a step to ``runtime-rust-recovery``, not run yet: the chroot of ``tplain/crafted`` and its checks, about a
minute more, so about 8 minutes in all, and the shell's ``/proc/$$/cmdline`` in the chroot of ``tplain/ROOT/be``, a
few seconds, there and in ``integrity-locked``. ``runtime-setup`` makes ``tplain/crafted``, a few seconds more, and
must run again before the ``runtime`` group.

SB19 adds a step to ``runtime-rust-recovery``: the kernel searches of ``tplain/crafted/mnt``, about a
minute and a half more (``zkexec``'s search, its boot's mount, two failed loads and the prompt, answered at once), so
about 9.5 minutes in all. ``runtime-setup`` makes ``tplain/crafted/mnt`` and two more links, a few seconds more, and
must run again before the ``runtime`` group. Every mount of a dataset by the Rust runtime goes through one path check
since SB19, so the ``menu`` group's ``menu-snapshots`` (the diff and the restore of snapshots) and ``menu-boot`` (the
boot of a clone) run with the ``runtime`` and ``integrity`` groups after it. These three lanes passed twice on 14
November 2026, with KVM on a Fedora host: ``runtime`` 119 checks (``runtime-rust-recovery`` 61, the new step among
them), ``integrity`` 33 and ``menu`` 121, none failed. The ``keys``, ``secrets`` and ``firmware`` tests did not run
then: their images could not be built, as the compiler crashed at random on that host's faulty memory.

SB20 adds a step to ``runtime-rust-recovery``: the search and the refused boot of ``tplain/crafted``, 10 checks
more, 71 in all. With KVM it took 70 seconds. ``runtime-setup`` gives ``tplain/crafted`` its
``/boot`` and its own ``/etc/zfsbootmenu.conf``, a few seconds more, and must run again before the ``runtime``
group. The kernel search runs on the menu's snapshots and the boot resolves its files since SB20, so the ``menu``
group's ``menu-snapshots`` and ``menu-boot`` run with the ``runtime`` and ``integrity`` groups after it again. They
passed on 16 November 2026 at ``953201f9``, on a Fedora 45 host with KVM and rebuilt images, 298 checks, none failed:
``runtime-setup``, ``runtime-rust-recovery`` (71), ``runtime-rust``, ``-keysource``, ``-hooks`` and ``-saved`` (157 in
all); ``integrity-setup``, ``-measured`` (14) and ``-lockdown`` (20 in all); ``menu-setup``, ``-snapshots`` (77) and
``-boot`` (43), 121, as on 14 November.

Every test of the table but the ``oldzfs`` ones and the ``menu`` group passed again on 3 November 2026, after DM7c of
ADR 0015 (``zbm-boot`` without the console: ZFSBootMenu asks for a ZFS key, three times at most, and gives it to
``zfs load-key`` on its standard input; the boot line and the prompts of a failed boot through the front end's
``Interaction``), on images rebuilt for that run, in four lanes with KVM: 900 checks, each test with the count of the
table.

They passed again on 3 November 2026 after the rest of DM7 (``zbm-bootenv`` split out of ``zbm-boot``, the root
argument through ``boot_root``, the narrow public API of both crates), on images rebuilt for that run, in the same four
lanes: 900 checks, each test with the count of the table.

Problems found and fixed
~~~~~~~~~~~~~~~~~~~~~~~~

Each fix of ZFSBootMenu's code has a regression test that fails without it.

* With cryptsetup 2.8 and systemd 261's token plugins, ``cryptsetup luksDump`` prints the sections of all tokens
  after the first to standard error, so ZFSBootMenu saw only the first token of a volume. Tokens are now read from the
  JSON metadata (``edge.sh``).
* A clevis token behind another token, such as a TPM2 token with a PIN, did not unlock its volume in images with
  systemd's token plugins: ``clevis luks pass`` finds the token in the ``luksDump`` text, which lacks it there.
  ZFSBootMenu asked for the TPM2 PIN and then the passphrase. clevis tokens are now decrypted from the token JSON,
  which also works with detached headers (``keys-plugin``, ``edge.sh``).
* Boot-time race in the import retry loop: each retry imported first and unlocked LUKS volumes on late disks only
  when the import failed. When unencrypted devices of another pool arrived together with the late LUKS disks, that
  pool imported, the loop ended, and the LUKS volumes, including those of the boot pool, were never unlocked:
  ZFSBootMenu found no boot environment. Each retry now unlocks late volumes before it imports
  (``complex-hotplug-auto``, ``edge.sh``).
* After ``zluks unlock`` in the emergency shell that ZFSBootMenu opens when it finds no boot environment (here
  because only pools with unencrypted devices could be imported), leaving the shell did not import the pools that had
  become importable, so ZFSBootMenu found no boot environment again, although **zluks**\ (8) says that it retries the
  import. ``zfsbootmenu-init`` now imports them, read-only as at start-up, before it shows the menu again
  (``complex-skip-recover``).
* On a Fedora 45 host (systemd 262, clevis 24), ``keys-native-rust`` failed on every run. systemd 262's
  ``--tpm2-with-pin=yes`` hardens the PIN with Argon2id and derives the passphrase with HKDF, which neither the native
  code nor the image's systemd 261 plugin knew: the TPM refused the right PIN, and each try counted towards its lockout.
  The Rust runtime now derives such PINs itself, within bounds of memory and work, and never hands such a token to a
  plugin. The third volume's clevis binding did not open either: Fedora's ``clevis-pin-tpm2``, which clevis's ``tpm2``
  pin scripts run in their place, reads the TPM from ``TCTI``, not ``TPM2TOOLS_TCTI``, so ``keys-setup`` had sealed the
  binding to the host's own TPM. ``keys-setup``, the device suites and ZFSBootMenu's ``clevis decrypt`` now set both
  variables, and each binding is checked against the software TPM right after ``clevis luks bind``. The serial log
  said nothing of either failure; the teardown hook ``15-journal.sh`` now prints the runtime's journal there.
* On the same host, ``integrity-measured-rust`` found no event log in the boot environment, so none of its replays
  could be checked. ZFSBootMenu appended the log's cpio archive to the boot environment's initramfs, and the kernel
  of the Ubuntu 26.10 test boot environment, 7.3, said *Initramfs unpacking failed: invalid magic at start of
  compressed archive* and dropped it. The archive now goes in front of the initramfs, the layout of early microcode,
  which every kernel unpacks whatever the initramfs's compression (``integrity-measured``, ``measured::tests``).
* Two sessions unlocking at the same time, such as the console and an SSH session, could record one volume
  twice, so ``zluks status`` listed it twice (15 of 200 rounds of the race test). Recording is now serialized
  (``edge.sh``).
* A mapping was not recorded when its name, read as a pattern, matched one recorded earlier: ``a.b`` after ``axb``.
  The teardown hook closes only recorded mappings, so such a volume stayed open, with its key in memory, when the boot
  environment started. Names are now compared as text (``edge.sh``; found while porting the code to Rust).
* With ``zbm.luks_token_wait=08`` or ``09``, ZFSBootMenu did not wait for the key device (a shell arithmetic
  error), and ``010`` waited 8 seconds instead of 10. The value is now read as a decimal number of up to six digits
  (``config.sh``).
* The unit suites closed device-mapper devices and loop devices of the host when cleaning up. Each suite now runs in a
  private mount namespace with its own ``/dev/mapper`` and detaches only its own loop devices.
* Documentation: Example 1 of :doc:`vdev-configurations` named an NVMe device although the conventions and the
  other examples use *ata-DISK1*. Example 12 makes switching the SSDs to 4 KiB sectors optional, but on an SSD that
  keeps 512-byte sectors, ``luksFormat --sector-size 4096`` fails on a partition running to the end of the disk, whose
  size is not a multiple of 4 KiB; the example now says to give the partition a size in MiB. Example 7 said that
  ``zpool add`` needs ``-f`` for a special mirror on a RAIDZ pool; OpenZFS 2.4 accepts a mirror whose redundancy
  matches the parity level without it.

* November 2026, with the Rust runtime: on the build container's Ubuntu 26.10, whose coreutils are uutils' (one
  program, with a hard link for each command), the image plan planned the multi-call program again for each command,
  after the links already made to it; the dracut and mkinitcpio shims ignored the links they could not make, and the
  image had only the last command planned: ``zfs create`` failed in ``layouts-main`` for want of ``head``. The plan
  now gives the program once, before its first link, and a link the shims cannot make stops the build.
* ``zluks open --journal`` wrote nothing to its journal: the keyholder's kernel log took the events of its thread,
  which no longer reached the program's journal (``runtime-rust-keyfile``). The kernel log now keeps the program's
  journal and standard error; with two journals under one subscriber, a span's fields are recorded once for both.
* ``TERM=dumb`` on the kernel command line did not show the menu as lines (UI8): the image's ``/etc/profile``
  exported ``TERM=linux`` before the start-up program read it (``runtime-rust-console-lines``). The Rust runtime's
  profile now leaves a dumb terminal as it is.
* The console on the display, run as its own user, was refused ``getgroups`` by its seccomp filter, once each time it
  started: it reads its credentials for the peers of its control socket (``runtime-rust-console``). The call is now
  one of its own.
* The harness's own checks: ``runtime-rust-console-lines`` now imports the pool of another host with
  ``zbm.import_policy=force`` and checks the boot environment ZFSBootMenu boots, and its marker of a failed check is
  no longer in the line it types; ``runtime-rust-signals`` waits for the shell's prompt after the menu that the
  session serves, which dropped the keys typed before it ended.
* On a Fedora 45 host the device suites failed 18 checks that passed in the build container. Without ``fido2-tools``
  and ``ykpers`` on the host, ZFSBootMenu found no ``fido2-assert`` or ``ykchalresp`` to run, so the stand-ins that
  answer for them were never asked (every YubiKey case and the native FIDO2 cases of ``tokens.rs``, the FIDO2 cases of
  ``edge.rs``); the host's own ``hidraw`` devices stood for a FIDO2 key where the cases had removed the lab's (the
  missing key not logged, no wait for the key); and the discovery found the host's own LUKS volume, and asked for its
  passphrase too (``unlock.rs``). This was a fault of the suites' harness, not of ZFSBootMenu's code: the stand-ins
  are now on the cases' ``PATH``, and the cases see neither the host's ``hidraw`` devices, TPMs nor LUKS volumes. The
  harness's own tests (``harness::host``, ``harness::runner``) check what the cases see; the build container and CI
  have none of these devices, so the suites alone would pass there without the fix.

Observations
~~~~~~~~~~~~

* Forcing gang blocks for every block larger than 8 KiB (``metaslab_force_ganging=8192``, a ZFS debugging
  parameter) while writing to a dataset with ``dedup=on``, ``compression=zstd`` and ``checksum=blake3`` on the complex
  pool did not finish within 15 minutes under emulation. ``complex-setup`` forces gang blocks only for 128 KiB records in
  a dataset without deduplication and compression.
* With a disk missing, the boot environment's dracut initramfs waited for the volume named with ``rd.luks.uuid=``
  and dropped to its emergency shell, after ZFSBootMenu had imported the degraded pools. :doc:`administration`
  describes booting with a failed disk.
* Boot-time race: when the late disks were plugged in one by one while the retry loop ran every 4 seconds,
  ZFSBootMenu unlocked the volumes present at one retry, imported all three pools ``DEGRADED`` and booted; the volumes
  of the disks that arrived seconds later stayed locked. The loop is designed to end once a pool imports;
  :doc:`/general/luks` and **zfsbootmenu-luks**\ (7) now explain how to wait for slow disks (``zbm.wait_for``).
  Pools imported only through unencrypted devices stay imported read-only at ``kexec``, as in ZFSBootMenu without
  LUKS, which only exports pools it imported read-write.
* Once, the emulator hung while the guest kernel started its second processor, before ZFSBootMenu ran
  (``layouts-main``, in its final run); the test passed when run again.
* An image with another host ID than the booted system does not import the booted system's root pool as long as it
  can import other pools; see the note in :doc:`zfs-versions`. The ``oldzfs`` tests therefore pass the host ID with
  ``spl_hostid=``.

Benchmarks
----------

The benchmarks of ``ROADMAP.md`` (*Benchmarks*) are recorded here, each with the machine, the commit and how it ran.

B5, many snapshots, in process
~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~

``cargo run --release -p zbm-tui --example snapshots -- --runs 20`` gives the demo machine 100, 1,000 and 10,000
snapshots on its default environment and draws the menu in memory at 120×40 and 80×24, in each key map, and in the
workspace once more locked (``DemoOptions::menu_locked``), its entries marked. Each run opens the snapshots, scrolls
ten pages, sorts, folds and unfolds (the workspace's ``z``), types a filter of six keys, opens the command line and
types seven keys in it. In the workspace it then opens a dry run: ``:``, ``export`` and ``Enter`` once, then ``:`` and
``Enter`` on that entry, now the first of the history; the time from ``:`` to the plan drawn is the second's, two keys
and their frames, and the demo machine counts the plans it made, so the run stops if no plan was drawn. Last, ``:`` and
``Ctrl-R`` show the history alone, the query empty, and ``Ctrl-R`` hides it: the history holds the export in the
workspace, and the run stops if it shows another count. Every time includes the frame the key draws.
Without ``--runs`` it makes five runs. The VM half of B5, a pool of 10,000 snapshots built by a VM test, is VE6's.

Measured on 11 November 2026 on a cloud machine (Intel Xeon Processor at 2.3 GHz, four processors), with UI14's
command line (UI14-8, on ``76088926``) and before UI14-3, at ``09302339`` (UI14-3a, which moved the palette's code and
changed nothing else). At 10,000 snapshots, median and worst of 20 runs, in milliseconds, with UI14:

===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========
Menu, size           Snapshots open  Filter key   Page down    Sort         Fold         Palette opened  Palette key
===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========
Workspace, 120×40    3.32 / 5.46     0.85 / 2.79  0.26 / 0.50  0.52 / 0.83  0.48 / 0.80  3.44 / 5.98     0.96 / 3.55
Workspace, 80×24     3.12 / 5.11     0.71 / 2.61  0.14 / 0.27  0.38 / 0.73  0.32 / 0.62  3.28 / 5.37     0.84 / 3.00
Locked, 120×40       3.44 / 5.80     0.89 / 3.05  0.26 / 0.54  0.55 / 0.89  0.50 / 0.91  3.62 / 7.50     1.01 / 3.20
Locked, 80×24        3.30 / 5.74     0.75 / 2.97  0.14 / 0.28  0.39 / 0.59  0.36 / 0.58  3.60 / 5.80     0.96 / 3.06
Classic, 120×40      3.17 / 7.23     1.05 / 2.74  0.25 / 0.57  0.58 / 1.16  --           3.86 / 6.14     1.09 / 3.04
Classic, 80×24       2.67 / 2.83     0.73 / 1.57  0.11 / 0.27  0.36 / 0.39  --           3.37 / 6.25     0.83 / 1.88
===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========

and before UI14-3:

===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========
Menu, size           Snapshots open  Filter key   Page down    Sort         Fold         Palette opened  Palette key
===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========
Workspace, 120×40    3.46 / 6.01     0.95 / 3.34  0.26 / 0.58  0.57 / 0.90  0.52 / 0.84  3.39 / 6.53     1.05 / 3.53
Workspace, 80×24     3.04 / 3.19     0.70 / 2.29  0.14 / 0.19  0.36 / 0.43  0.34 / 0.45  3.06 / 4.57     0.81 / 2.40
Classic, 120×40      2.72 / 6.81     0.92 / 2.80  0.24 / 0.53  0.52 / 0.77  --           3.17 / 5.12     0.84 / 2.77
Classic, 80×24       2.57 / 4.19     0.75 / 2.49  0.11 / 0.23  0.33 / 0.54  --           3.39 / 5.10     0.78 / 2.73
===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========

The new measures, with UI14 (the classic map has no dry run, and its history is empty). The ``Ctrl-R`` column is of a
later run, made once the history it shows held the export (until then it showed the history filtered by a query that
matched nothing); the other columns' keys were unchanged:

===================  ===========  ==============
Menu, size           Ctrl-R       Dry run opened
===================  ===========  ==============
Workspace, 120×40    0.44 / 0.56  4.45 / 7.33
Workspace, 80×24     0.33 / 0.43  4.18 / 6.19
Locked, 120×40       0.43 / 0.59  4.56 / 9.09
Locked, 80×24        0.35 / 0.73  4.55 / 6.94
Classic, 120×40      0.38 / 0.48  --
Classic, 80×24       0.30 / 0.55  --
===================  ===========  ==============

No key is near a frame: the worst is 7.50 ms, the locked command line opening at 120×40, and the dry run, two keys and
their frames, takes 9.09 ms at worst. No column is worse than before UI14-3 beyond what the machine varies: a second
pair of runs moved the medians by up to 0.8 ms and the worst by up to 3.5 ms either way, and the largest rise above, the
classic command line opening at 120×40 (3.17 to 3.86 ms median), was 3.34 to 3.26 ms in the second pair. The locked
command line, its entries marked, opened 0.1 to 1 ms later than the unlocked one in the two pairs. Five later runs of
the same code, made for the ``Ctrl-R`` column, put the median of each command line opening between 3.1 and 4.9 ms; their
worst key took 7.92 ms and their worst dry run 9.34 ms. The peak memory was 20 to 22 MB, against 20 MB before; each run
now also opens the dry run and the history.

Measured on 8 November 2026 on a cloud machine (Intel Xeon Processor at 2.1 GHz, four processors), at ``fcd6db51``
with UI10e-4's change, which makes a palette entry's name dialog only once the entry is chosen. At 10,000 snapshots,
median and worst of 20 runs, in milliseconds; the peak memory was 19 MB in each:

===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========
Map, size            Snapshots open  Filter key   Page down    Sort         Fold         Palette opened  Palette key
===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========
Workspace, 120×40    4.23 / 6.50     1.10 / 4.17  0.34 / 1.19  0.63 / 0.70  0.59 / 0.65  3.99 / 6.44     1.08 / 3.64
Workspace, 80×24     4.03 / 4.59     0.91 / 2.08  0.18 / 0.26  0.45 / 0.52  0.42 / 0.52  3.86 / 4.13     0.94 / 2.26
Classic, 120×40      3.81 / 5.04     1.18 / 2.71  0.34 / 0.47  0.64 / 0.86  --           4.30 / 4.93     1.08 / 2.53
Classic, 80×24       3.55 / 6.55     0.97 / 3.42  0.15 / 0.28  0.41 / 0.53  --           3.91 / 4.90     0.93 / 2.57
===================  ==============  ===========  ===========  ===========  ===========  ==============  ===========

Every key is within a frame (16 ms, B4) at 10,000. Before the change, at ``fcd6db51``, opening the palette took
11.29/14.81 ms (median/worst) in the workspace at 120×40 and 10.85/11.29 ms at 80×24, and in the classic menu
11.11/16.32 and 11.18/18.09 ms (20 runs), and the peak memory was 22 MB; an earlier run of five, at ``d6b16d8d``, gave
16.31/24.32 ms in the workspace at 80×24. A profile of the opening (``valgrind --tool=callgrind``, as the machine has no
``perf``) put two thirds of its instructions in the name dialogs of the 10,000 "Boot a clone" entries, two Fluent texts
and a name each; with them gone the opening runs 62 % fewer instructions, most of them the entries' labels. The matcher
(``nucleo-matcher``, one thread) is what the filter and palette keys time.

B9, the console on the display, in process
~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~

``cargo run --release -p zbm-console --example render`` feeds the console's terminal a ``cat`` of 10 MB of text and a
flood of 5 MB in eight colours, in reads of 64 KiB as the console reads a burst before it draws, and presents each frame
into a buffer of 1920×1080 pixels as the display's would be, with the image's console font and with its TrueType
font; each time is the fastest of three runs. The time to the first frame includes making the console. The kernel
console and the VM part of B9 (the console on ``virtio-gpu`` and ``simpledrm``, against the kernel console) are not
measured yet.

Measured on 30 October 2026 on a cloud machine (Intel Xeon at 2.1 GHz, four processors), before UI4 at ``502c6834``
and with UI4's cell renderer (C71), damage areas (C73) and lean drawing (C76):

=========================  ==================  ===========  ==========  ===========
Font                       Run                 Before UI4   UI4         Per frame
=========================  ==================  ===========  ==========  ===========
``ter-v32b.psf``, 120×33   first frame         14 ms        6 ms
``ter-v32b.psf``, 120×33   ``cat`` of 10 MB    5.6 MB/s     29.2 MB/s   11.0 → 2.1 ms
``ter-v32b.psf``, 120×33   coloured flood      5.8 MB/s     27.8 MB/s   10.7 → 2.2 ms
DejaVu Sans Mono 24 px     first frame         15 ms        8 ms
DejaVu Sans Mono 24 px     ``cat`` of 10 MB    5.6 MB/s     24.6 MB/s   11.1 → 2.5 ms
DejaVu Sans Mono 24 px     coloured flood      5.3 MB/s     20.0 MB/s   11.7 → 3.1 ms
=========================  ==================  ===========  ==========  ===========

The machine's other work makes single runs vary by a third; the fastest of three is steadier. Keeping the dumb buffer
mapped (C72) and presenting at the display's refresh rate at most (C75) save more on a display, which the benchmark
does not have: it copies into memory.

Not Covered
-----------

* Real YubiKey, Nitrokey and other FIDO2 or OpenPGP devices: the tests use stand-ins for them. The Rust runtime's
  YubiKey protocol (``hidraw``) is tested against a fake key in the unit tests; on a real key, ``zbm debug yubikey``
  lists it with its serial number, and ``zbm debug yubikey SLOT CHALLENGE`` compares the slot's response with
  ``ykchalresp``'s.
* Images built with mkinitcpio: the build container has no mkinitcpio, so no VM test builds one. One check by hand
  covered their hook order: lane 1 of ROADMAP's SB17, on the maintainer's Fedora 45 host at ``3335d62d``, built images
  with Arch's mkinitcpio, the ``net`` hook of mkinitcpio-nfs-utils, ahesford's ``rclocal`` and ``dropbear`` hooks, the
  ``zfsbootmenu`` install and run hooks and a stand-in for ``zbm``, and booted them under QEMU. In the images built
  with ``generate-zbm``'s ``-A zfsbootmenu`` and the new install hook, the run hooks of ``HOOKS`` ran before
  ZFSBootMenu (where a DHCP server answered), and an SSH login to ``dropbear`` worked. A complete ZFSBootMenu image
  built with mkinitcpio has not been booted.
* Secure Boot.
* Clevis tang policies, which need a network server.
* Boot environments whose initramfs is not built by dracut (for example mkinitcpio or initramfs-tools).
* KVM: the latest run used software emulation only, which changes timing but not the code paths.
