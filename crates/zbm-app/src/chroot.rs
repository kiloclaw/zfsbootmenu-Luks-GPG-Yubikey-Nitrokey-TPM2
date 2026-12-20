//! A shell in a chroot of a filesystem (ADR 0018, points 6 and 7), as the
//! legacy `zfs-chroot` opened one: on a pool imported read-only, the
//! question whether to import it read/write; the key of the filesystem's
//! encryption root; the filesystem with this system's name servers
//! (SB15) and the kernel's file systems mounted below it, never on a path
//! that passes through a symbolic link of the filesystem, the root itself
//! on a path that passes through none and through no other mount (SB16);
//! and the first shell that runs there, which the shell's gate opens
//! (ADR 0010).
//!
//! The mounts are made in a mount namespace of the calling thread's own,
//! whose mounts reach no other namespace and receive none (SB18), after
//! the copies of ZFSBootMenu's mounts that pin a filesystem are detached
//! from it (`copies`). The chroot's `proc`, its probes and its shell run in
//! a process ID namespace of their own, whose process 1 is ZFSBootMenu's
//! (`zbm chroot-init`), in an empty root of its own. Nothing is unmounted
//! by a path: after the shell, the process 1 is killed, which ends every
//! process the shell left; the thread goes back to ZFSBootMenu's
//! namespace; and the chroot's namespace ends, with every mount in it
//! whatever the shell did to its paths.
//!
//! A read-only chroot, or a snapshot's, also gives up the capabilities
//! that reach past its files ([`CapabilityPolicy::ReadOnly`]), and its
//! `/proc/sys` and `sysfs` are read-only. A read/write chroot keeps every
//! capability, to repair and install.

use std::io;
use std::path::{Path, PathBuf};

use zbm_boot::BootSettings;
use zbm_bootenv::{BootEnvError, Noise};
use zbm_platform::console::{Console, Screen};
use zbm_platform::interaction::{Interaction, PromptRequest, Subject};
use zbm_platform::process::ChrootNamespace;
use zbm_platform::process::PidSpace;
use zbm_platform::{Context, Files, System};
use zbm_pool::writable;
use zbm_state::State;
use zbm_tools::console::{ConsoleInteraction, colorize};
use zbm_tools::mount::inside::InRoot;
use zbm_tools::mount::{HostEfivars, Mount};
use zbm_tools::programs::{self, CapabilityPolicy, Chroot};
use zbm_types::{Answer, FilesystemName, Printable, RetryDelay};

use crate::auth::{self, Authority};

mod copies;
mod kernel;
mod resolv;

/// How long the question waits, in seconds, before the chroot stays
/// read-only.
const QUESTION: u64 = 10;

/// Why no shell opened in a chroot.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ChrootError {
    /// The image is locked, and no one proved themselves: nothing was
    /// imported or mounted.
    #[error("this ZFSBootMenu is locked")]
    Refused,
    /// The key of the filesystem's encryption root was not loaded: the
    /// person gave none, or a wrong one.
    #[error(transparent)]
    Key(#[from] BootEnvError),
    /// The chroot's mount namespace, or its process ID namespace, could
    /// not be made. When the check before the question fails, nothing was
    /// asked, imported or mounted.
    #[error("unable to make the namespaces of the chroot")]
    Namespace(#[source] io::Error),
    /// The filesystem could not be mounted.
    #[error("failed to mount {0}")]
    Mount(FilesystemName),
    /// No shell runs in the filesystem.
    #[error("unable to test execute a shell in {0}")]
    NoShell(FilesystemName),
    /// The chroot could not be entered, or its shell could not start.
    #[error("unable to start a shell in the chroot")]
    Start(#[from] io::Error),
}

/// What a chroot holds until it is dropped, in the order dropped: the
/// namespaces its mounts and its programs are in, whose end kills the
/// process 1, and with it every process of the chroot, then moves the
/// thread back to ZFSBootMenu's namespace, the mounts going with the
/// namespace; then the host's `efivarfs`, set back to read-only there.
/// Every mount is left as soon as it is made: none is unmounted by its
/// path.
///
/// The process 1 also gets `SIGKILL` when the thread that started it
/// ends: zfs-chroot's main thread, the local menu's front-end thread, or
/// the thread that serves a menu over SSH. Each holds this until the
/// chroot ends, and outlives it.
struct Mounts<'a> {
    /// The namespaces of the chroot's mounts and programs, which end
    /// first.
    _namespace: Box<dyn ChrootNamespace + 'a>,
    /// The process ID namespace of the chroot's programs.
    pids: PidSpace,
    /// The capabilities the chroot's programs keep.
    policy: CapabilityPolicy,
    /// The host's `efivarfs`, in the chroot's mode until dropped, after
    /// the namespace ended.
    host: Option<HostEfivars<'a>>,
    /// Where the filesystem is mounted.
    at: PathBuf,
    /// What is mounted how, or why it is not, for the person.
    notices: Vec<String>,
    /// Where the paths below the root are looked at.
    files: &'a dyn Files,
    /// Whether this system's `/tmp` is mounted below the root.
    tmp: bool,
}

/// Why nothing is to be mounted on `path` in the chroot whose root is
/// mounted at `at`: it is not below `at`, or has `..`, or a name on its
/// way below `at` is a symbolic link, or could not be read
/// ([`InRoot::first_link`]). `None` when nothing is in the way: a missing
/// name, or one that is no directory, makes the mount fail by itself.
fn obstacle(files: &dyn Files, at: &Path, path: &Path) -> Option<String> {
    let Some(names) = path.strip_prefix(at).ok().and_then(InRoot::new) else {
        return Some(format!("{} is not below the root", path.display()));
    };
    match names.first_link(files, at) {
        Ok(None) => None,
        Ok(Some((link, target))) if link == names => {
            Some(format!("it is a link to {}", target.display()))
        }
        Ok(Some((link, target))) => Some(format!(
            "{} is a link to {}",
            link.in_chroot().display(),
            target.display()
        )),
        Err(error) => Some(error.to_string()),
    }
}

/// A chroot made ready: its shell, and its mount namespace, which
/// dropping it ends.
pub(crate) struct Prepared<'a> {
    /// The chroot and the shell that runs there.
    chroot: Chroot,
    /// Its namespace and the host's `efivarfs`, held until it is dropped.
    _mounts: Mounts<'a>,
}

impl AsRef<Chroot> for Prepared<'_> {
    fn as_ref(&self) -> &Chroot {
        &self.chroot
    }
}

/// Opens a shell in a chroot of `fs` on the console of `system`, as the
/// menu's Chroot does: when `authority` authorises it now, as a person who
/// opened a volume of `state` is, prepares the chroot, in the order of the
/// legacy `zfs-chroot`, asking on the console whether to import a
/// read-only pool read/write and for a locked key, with the key hooks and
/// the import policy of `settings`; then runs its shell
/// through the shell's gate until it ends. The namespaces of its mounts
/// and programs end and the proof is forgotten after. The shell's exit
/// status.
///
/// # Errors
///
/// [`ChrootError::Refused`] without authority, and
/// [`ChrootError::Namespace`] when the check that the namespaces can be
/// made fails, both before anything is asked, imported or mounted; the
/// other [`ChrootError`]s, and [`ChrootError::Namespace`] when a
/// namespace itself cannot be made after the question, when no shell
/// started: the pool may be imported read/write then, and the namespaces
/// have ended.
pub fn open(
    system: &System<'_>,
    state: &State<'_>,
    authority: &Authority,
    settings: &BootSettings,
    fs: &FilesystemName,
) -> Result<i32, ChrootError> {
    let context = Context::new(*system);
    let now = system.clock.now();
    let prepare = || prepare(system, &context, state, settings, fs);
    auth::chroot(authority, state, system.runner, now, prepare)
        .unwrap_or(Err(ChrootError::Refused))
        .map(|ran| ran.status.shell_code())
}

/// Prepares a chroot of `fs` on the machine of `system`, whose ports
/// `context` holds, in the order of the legacy `zfs-chroot`: a check that
/// the calling thread can make a mount namespace and a process ID
/// namespace; the question and the key ([`ask_and_unlock`]), asked on the
/// console, never answered by a default, in ZFSBootMenu's own namespace,
/// whose mounts a read/write import of the pool must see; a clear screen
/// with the cursor on; the thread's own mount namespace, from which the
/// copies that pin a filesystem are detached ([`copies::detach`]); the
/// process ID namespace, its process 1 started there
/// ([`programs::chroot_init`]); the mounts ([`mount`]); and the shell
/// ([`find_shell`]).
///
/// # Errors
///
/// Why no shell can run there; the namespace has ended then.
pub(crate) fn prepare<'c>(
    system: &System<'_>,
    context: &'c Context<'_>,
    state: &State<'_>,
    settings: &BootSettings,
    fs: &FilesystemName,
) -> Result<Prepared<'c>, ChrootError> {
    let processes = context.processes();
    processes
        .probe_namespaces(true)
        .map_err(ChrootError::Namespace)?;
    let interaction = ConsoleInteraction::new(*system);
    let writable = ask_and_unlock(context, &interaction, state, settings, fs)?;
    system.console.screen(Screen::Clear);
    system.console.screen(Screen::ShowCursor);
    let mut namespace = processes
        .mount_namespace()
        .map_err(ChrootError::Namespace)?;
    copies::detach(context.files());
    let pids = namespace
        .pid_namespace(&programs::chroot_init())
        .map_err(ChrootError::Namespace)?;
    let mounts = mount(context, state, fs, writable, namespace, pids)?;
    find_shell(context, system.console, mounts, fs)
}

/// For a filesystem that is no snapshot, on a pool imported read-only,
/// asks through `interaction` whether to import the pool read/write:
/// ESCAPE does, RETURN and the time running out keep it read-only. A pool
/// that cannot be imported read/write stays read-only, as `zfs-chroot`
/// left it. Then loads the key of the filesystem's encryption root if it
/// is locked, as a boot chosen in the menu loads it, with the key hooks
/// of `settings`. Whether the filesystem is mounted read/write: it is no
/// snapshot, and its pool is imported read/write.
///
/// # Errors
///
/// [`ChrootError::Key`] when the key stays unloaded.
fn ask_and_unlock(
    context: &Context<'_>,
    interaction: &ConsoleInteraction<'_>,
    state: &State<'_>,
    settings: &BootSettings,
    fs: &FilesystemName,
) -> Result<bool, ChrootError> {
    let pool = fs.pool();
    let runner = context.runner();
    if !fs.is_snapshot() && !writable::is_writable(runner, &pool) {
        let question = PromptRequest {
            subject: Subject::Chroot {
                filesystem: fs.clone(),
            },
            delay: RetryDelay::new(QUESTION),
            message: String::new(),
            on_return: "Enter r/o chroot".to_owned(),
            on_escape: "Enter r/w chroot".to_owned(),
        };
        let policy = settings.import_policy;
        if interaction.ask(&question) == Answer::Escape
            && let Err(error) = writable::set_rw_pool(context, interaction, state, &pool, policy)
        {
            tracing::warn!(%pool, %error, "the pool stays read-only");
        }
    }
    crate::boot::load_menu_key(context, interaction, state, settings, fs.dataset())?;
    Ok(!fs.is_snapshot() && writable::is_writable(runner, &pool))
}

/// Mounts, in `namespace`, `fs` on its mount point in the state directory,
/// read/write when `writable`, where that path passes through no link and
/// no other mount and holds no other filesystem, as
/// `zbm_bootenv::mount_zfs` checks, in the namespace's table, for every
/// mount of a filesystem; this system's `/etc/resolv.conf`, read-only,
/// over the filesystem's, before anything else is mounted below it
/// ([`resolv::name_servers`]); then, as `zfs-chroot` did, the kernel's
/// file systems ([`kernel::mount`]): `/tmp` bound below it, a `proc` of
/// the process ID namespace `pids`, a `sysfs` and `/dev` bound
/// below it, the `proc`'s `sys` and the `sysfs` read-only unless
/// `writable`; on EFI, one `efivarfs` on the
/// chroot's `sysfs`, with this system's remounted in the chroot's mode
/// where it is mounted; and a `devpts` where the bound `/dev` has `pts`. A
/// mount point that is a symbolic link, or passes through one, is not
/// mounted, with a notice; a mount below the filesystem that fails is
/// left out, as `zfs-chroot` left it. Each mount is left as it is made.
///
/// # Errors
///
/// [`ChrootError::Mount`] when the filesystem could not be mounted, or its
/// mount point is refused, with an error line that says why; nothing is
/// created or mounted then, and the namespace ends. [`ChrootError::Start`]
/// when the `proc` of a read-only chroot, whose `sys` stays writable,
/// cannot be detached ([`kernel::mount`]).
fn mount<'c>(
    context: &'c Context<'_>,
    state: &State<'_>,
    fs: &FilesystemName,
    writable: bool,
    namespace: Box<dyn ChrootNamespace + 'c>,
    pids: PidSpace,
) -> Result<Mounts<'c>, ChrootError> {
    let files = context.files();
    let root = if writable {
        zbm_bootenv::mount_zfs_writable(context, state, fs.dataset(), Noise::Shown)
    } else {
        zbm_bootenv::mount_zfs(context, state, fs, Noise::Shown)
    };
    let at = root.ok_or_else(|| ChrootError::Mount(fs.clone()))?.leave();
    let mount = Mount::new(context.runner(), files);
    let mut mounts = Mounts {
        _namespace: namespace,
        pids,
        policy: CapabilityPolicy::of_mode(writable),
        host: None,
        notices: vec![notice(&fs.to_string(), writable)],
        at,
        files,
        tmp: false,
    };
    let at = mounts.at.clone();
    mounts
        .notices
        .extend(resolv::name_servers(mount, files, &at));
    kernel::mount(mount, &at, writable, &mut mounts).map_err(ChrootError::Start)?;
    Ok(mounts)
}

/// Finds the shell that runs in the chroot of `mounts`, as `zfs-chroot`
/// did ([`Chroot::find`]), in its process ID namespace and with the
/// capabilities of its mode, then says on `console` what is mounted how, or
/// why it is not, and `/tmp`, which is this system's, last, where it is
/// mounted.
///
/// # Errors
///
/// [`ChrootError::NoShell`] when none runs there, and
/// [`ChrootError::Start`] when the chroot cannot be entered: no other
/// shell is tried then.
fn find_shell<'c>(
    context: &Context<'_>,
    console: &dyn Console,
    mounts: Mounts<'c>,
    fs: &FilesystemName,
) -> Result<Prepared<'c>, ChrootError> {
    let (runner, files) = (context.runner(), context.files());
    let chroot = Chroot::find(runner, files, &mounts.at, fs, &mounts.pids, mounts.policy)
        .map_err(ChrootError::Start)?
        .ok_or_else(|| ChrootError::NoShell(fs.clone()))?;
    let mut said = mounts.notices.join("\n");
    said.push('\n');
    if mounts.tmp {
        said.push_str(&notice("/tmp", true));
        said.push('\n');
    }
    said.push('\n');
    let _ = console.write(said.as_bytes());
    Ok(Prepared {
        chroot,
        _mounts: mounts,
    })
}

/// The notice that `what` is mounted read/write, or read-only, in the
/// colours of `zfs-chroot`.
fn notice(what: &str, writable: bool) -> String {
    let mode = if writable {
        colorize("red", "read/write")
    } else {
        colorize("green", "read-only")
    };
    let what = Printable(what).to_string();
    format!(
        "{} {} is mounted {mode}",
        colorize("white", "*"),
        colorize("orange", &what)
    )
}

/// The notice that `what` is not mounted, and `why`, both escaped.
fn not_mounted(what: &str, why: &str) -> String {
    let what = Printable(what).to_string();
    format!(
        "{} {} is not mounted: {}",
        colorize("white", "*"),
        colorize("orange", &what),
        Printable(why)
    )
}

#[cfg(test)]
mod tests;
