//! Landlock for files, seccomp for sockets.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use landlock::{
    path_beneath_rules, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr,
    RulesetCreatedAttr, RulesetStatus, Scope, ABI,
};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, SeccompRule};

use crate::{Policy, SandboxError};

/// Version 3 (Linux 6.2) is the first that also stops truncating files.
const NEEDED_ABI: ABI = ABI::V3;
const NEEDED_VERSION: i64 = 3;

/// Folders with programs, libraries and settings of the system. Not all of
/// `/proc`: it shows the environment of every process of the user, Sky's own
/// included, and Landlock alone does not prevent that (seen on Linux 6.18).
const SYSTEM: [&str; 11] = [
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/etc",
    "/opt",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/stat",
    "/proc/sys",
];
const DEVICES: [&str; 5] = [
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
];

fn setup(e: impl std::fmt::Display) -> SandboxError {
    SandboxError::Setup(e.to_string())
}

pub fn support() -> Result<(), SandboxError> {
    const VERSION_FLAG: libc::c_uint = 1;
    // SAFETY: with this flag the kernel takes no attributes and only returns
    // the version of its interface or an error.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            VERSION_FLAG,
        )
    };
    if version < 0 {
        return Err(SandboxError::Unsupported(
            "the kernel has no Landlock, or it is turned off".into(),
        ));
    }
    if version < NEEDED_VERSION {
        return Err(SandboxError::Unsupported(format!(
            "the kernel has Landlock {version}, Sky needs {NEEDED_VERSION} (Linux 6.2 or newer)"
        )));
    }
    socket_filter().map(|_| ())
}

/// Restricts this process and turns it into the command.
pub fn exec(
    policy: &Policy,
    program: &OsStr,
    args: impl Iterator<Item = OsString>,
) -> SandboxError {
    let filter = match support().and_then(|()| socket_filter()) {
        Ok(f) => f,
        Err(e) => return e,
    };
    if let Err(e) = restrict_files(policy) {
        return e;
    }
    if let Err(e) = seccompiler::apply_filter(&filter) {
        return setup(e);
    }
    SandboxError::Start(Command::new(program).args(args).exec())
}

fn restrict_files(policy: &Policy) -> Result<(), SandboxError> {
    let all = AccessFs::from_all(NEEDED_ABI);
    let read = AccessFs::from_read(NEEDED_ABI);
    let readable = SYSTEM
        .iter()
        .map(Path::new)
        .chain(policy.readable.iter().map(|p| p.as_path()));
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(all)
        .map_err(setup)?
        // Newer kernels also keep signals and abstract sockets inside.
        .set_compatibility(CompatLevel::BestEffort)
        .scope(Scope::from_all(ABI::V6))
        .map_err(setup)?
        .create()
        .map_err(setup)?
        // Missing system folders are left out; the caller's own folders were
        // checked before, and a rule that is missing only forbids more.
        .add_rules(path_beneath_rules(readable, read))
        .map_err(setup)?
        .add_rules(path_beneath_rules(
            DEVICES,
            AccessFs::ReadFile | AccessFs::WriteFile,
        ))
        .map_err(setup)?
        .add_rules(path_beneath_rules([&policy.folder, &policy.temp], all))
        .map_err(setup)?
        .restrict_self()
        .map_err(setup)?;
    if status.ruleset == RulesetStatus::NotEnforced || !status.no_new_privs {
        return Err(setup("the kernel did not enforce the file rules"));
    }
    Ok(())
}

/// No sockets of any kind: no network, no D-Bus, no SSH agent, no display.
/// `io_uring` could open sockets past this filter, and the kernel keyring
/// can hold secrets of the session. The last group reaches into other
/// processes.
fn socket_filter() -> Result<BpfProgram, SandboxError> {
    let denied = [
        libc::SYS_socket,
        libc::SYS_io_uring_setup,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
    ];
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    for call in denied {
        rules.insert(call, Vec::new());
        // The same calls through the 32-bit pointer interface.
        #[cfg(target_arch = "x86_64")]
        rules.insert(call | 0x4000_0000, Vec::new());
    }
    let arch = std::env::consts::ARCH.try_into().map_err(setup)?;
    #[allow(clippy::cast_sign_loss)]
    SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EACCES as u32),
        arch,
    )
    .and_then(TryInto::try_into)
    .map_err(setup)
}
