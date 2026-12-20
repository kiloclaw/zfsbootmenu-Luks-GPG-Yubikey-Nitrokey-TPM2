//! A shell in a chroot of a filesystem, in the chroot's process ID
//! namespace, with the capabilities its mode allows.

use std::io;
use std::path::{Path, PathBuf};

use zbm_platform::process::PidSpace;
use zbm_platform::{Command, Files, Input, Runner, Stream};
use zbm_types::{FilesystemName, Printable};

use crate::mount::inside;

/// The shells a chroot tries, in order, as `zfs-chroot` tried them: the
/// program, the arguments it is tried with before `-c "exit 0"`, and those
/// it runs with.
const SHELLS: [(&str, &[&str], &[&str]); 3] = [
    ("/bin/bash", &[], &["--norc"]),
    ("/bin/sh", &[], &[]),
    ("/bin/busybox", &["sh"], &["sh"]),
];

/// The capabilities that reach past a chroot's files, by their numbers:
/// `CAP_DAC_READ_SEARCH` (2, files by handle), `CAP_SYS_MODULE` (16),
/// `CAP_SYS_RAWIO` (17), `CAP_SYS_CHROOT` (18), `CAP_SYS_PTRACE` (19),
/// `CAP_SYS_ADMIN` (21, mounts among the rest), `CAP_SYS_BOOT` (22),
/// `CAP_PERFMON` (38) and `CAP_BPF` (39).
const BEYOND_THE_CHROOT: [u32; 9] = [2, 16, 17, 18, 19, 21, 22, 38, 39];

/// The capabilities a chroot's programs keep, by the chroot's mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapabilityPolicy {
    /// Every one: a read/write chroot, whose programs repair and install,
    /// mount, and change the firmware's variables.
    All,
    /// Every one but those that reach past the chroot's files: no mount,
    /// module, `reboot(2)`, `chroot`, BPF, files by handle, `/dev/mem` or
    /// port I/O, and no `ptrace` of a process that holds more capabilities.
    /// For a read-only chroot and a snapshot's. Its programs may still
    /// write this system's devices below the bound `/dev`, and
    /// `/proc/sysrq-trigger`, which reboots too.
    ReadOnly,
}

impl CapabilityPolicy {
    /// The policy of a chroot mounted read/write when `writable` holds,
    /// read-only otherwise.
    pub fn of_mode(writable: bool) -> CapabilityPolicy {
        if writable {
            CapabilityPolicy::All
        } else {
            CapabilityPolicy::ReadOnly
        }
    }

    /// The capabilities given up, as the mask of their numbers' bits that
    /// [`Command::drop_capabilities`] takes.
    pub fn dropped(self) -> u64 {
        match self {
            CapabilityPolicy::All => 0,
            CapabilityPolicy::ReadOnly => BEYOND_THE_CHROOT
                .iter()
                .fold(0, |mask, number| mask | (1 << number)),
        }
    }
}

/// A chroot of a filesystem, mounted and ready, and the shell that runs in
/// it: the program that ran in it already, with the arguments it takes
/// there (`/bin/bash --norc`, `/bin/sh`, or `/bin/busybox sh`), in the
/// chroot's process ID namespace and with the capabilities of its mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chroot {
    /// Where the filesystem is mounted, with the kernel's file systems
    /// below it: the shell's root.
    pub root: PathBuf,
    /// The shell, as a path in the chroot.
    pub shell: PathBuf,
    /// The shell's arguments.
    pub args: Vec<String>,
    /// The filesystem, which the shell's prompt names.
    pub name: FilesystemName,
    /// The process ID namespace the shell runs in, whose end ends every
    /// process the shell leaves.
    pub pids: PidSpace,
    /// The capabilities the shell keeps.
    pub capabilities: CapabilityPolicy,
}

impl Chroot {
    /// The chroot of `name` mounted on `root`, whose programs run in the
    /// process ID namespace `pids` with the capabilities of `policy`, with
    /// the first shell that runs there, as `zfs-chroot` found it:
    /// `/bin/bash`, `/bin/sh`, then `/bin/busybox sh`, each where it is
    /// executable in the chroot and where it ends well with `-c "exit 0"`
    /// run in the chroot as its shell would run, quietly; `None` when none
    /// does. A shell's links are followed inside `root`
    /// ([`inside::resolve`]), never through this system's files, so a shell
    /// that only this system has, or that is reached through `/tmp` or
    /// `/dev`, is not tried. The shell keeps its name: the chroot's kernel
    /// resolves it to the file found.
    ///
    /// # Errors
    ///
    /// The error that kept a shell from starting in the chroot, such as a
    /// root that cannot be entered: no other shell is tried then.
    pub fn find(
        runner: &dyn Runner,
        files: &dyn Files,
        root: &Path,
        name: &FilesystemName,
        pids: &PidSpace,
        policy: CapabilityPolicy,
    ) -> io::Result<Option<Chroot>> {
        for (shell, tried, args) in SHELLS {
            if !is_executable_inside(files, root, shell) {
                continue;
            }
            let probe = Command::new(shell)
                .args(tried.iter().copied())
                .args(["-c", "exit 0"])
                .root(root)
                .pid_namespace(pids.clone())
                .drop_capabilities(policy.dropped())
                .stdin(Input::Null)
                .stdout(Stream::Null)
                .stderr(Stream::Null);
            if runner.run(&probe)?.status.is_success() {
                return Ok(Some(Chroot {
                    root: root.to_path_buf(),
                    shell: PathBuf::from(shell),
                    args: args.iter().map(|&arg| arg.to_owned()).collect(),
                    name: name.clone(),
                    pids: pids.clone(),
                    capabilities: policy,
                }));
            }
        }
        Ok(None)
    }

    /// The command of the chroot's shell: in its root, its process ID
    /// namespace and with its capabilities, with a prompt that names the
    /// filesystem in yellow and the directory, as `zfs-chroot`'s did, and
    /// without `PROMPT_COMMAND`, which would name a program the chroot may
    /// not have.
    pub(super) fn command(&self) -> Command {
        let ps1 = format!("\\[\\033[0;33m\\]{}\\[\\033[0m\\] \\w > ", self.name);
        Command::new(&self.shell)
            .args(&self.args)
            .root(&self.root)
            .pid_namespace(self.pids.clone())
            .drop_capabilities(self.capabilities.dropped())
            .env("PS1", ps1)
            .env_remove("PROMPT_COMMAND")
    }
}

/// Whether `shell` is executable in the chroot whose root is mounted at
/// `root`: its links followed inside the root, and the file they lead to
/// looked at there, below the root, with no link left to follow. A shell
/// that leads nowhere inside the root is logged, with why, escaped.
fn is_executable_inside(files: &dyn Files, root: &Path, shell: &str) -> bool {
    match inside::resolve(files, root, Path::new(shell)) {
        Ok(found) => files
            .metadata(&found.path.under(root))
            .is_ok_and(|metadata| metadata.is_executable()),
        Err(unresolved) => {
            let why = unresolved.to_string();
            zbm_trace::debug!(
                "{shell} is not tried in the chroot: {why}"; shell, why = %Printable(&why)
            );
            false
        }
    }
}

#[cfg(test)]
mod tests;
