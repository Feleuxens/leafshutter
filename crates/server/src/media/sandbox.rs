//! `leafshutter sandbox`: restricts itself, then becomes the tool.
//!
//! The worker never runs `vips` or `exiftool` directly. It runs this hidden
//! subcommand, which sets resource limits, restricts file and network access
//! (Linux, through Landlock), and then replaces itself with the tool. The
//! tool inherits every restriction, and a crash or exploit stays inside it.
//!
//! On systems without Landlock (macOS, old kernels) only the resource limits
//! apply, and of those macOS enforces CPU time and file size, not memory.
//!
//! Hardware video encoding (#50) runs its encoder with `--device` for the
//! graphics devices and `--memory-mib 0`: GPU drivers reserve far more
//! address space than any memory limit allows. That process never sees an
//! uploaded file, only frames a limited process decoded (see
//! [`super::hardware`]).

use std::os::unix::process::CommandExt;
use std::path::PathBuf;

use clap::Args;

#[derive(Args, Debug)]
pub struct SandboxArgs {
    /// A file the tool may read.
    #[arg(long = "read")]
    pub read: Vec<PathBuf>,
    /// The one directory the tool may write to.
    #[arg(long = "write")]
    pub write: Option<PathBuf>,
    /// Address-space limit in MiB; 0 for none (hardware encoders only).
    #[arg(long)]
    pub memory_mib: u64,
    /// A device the tool may read and write, such as `/dev/dri`. With one,
    /// the tool may also read `/sys`, where drivers look up their devices.
    #[arg(long = "device")]
    pub device: Vec<PathBuf>,
    /// CPU time limit in seconds.
    #[arg(long)]
    pub cpu_seconds: u64,
    /// The largest file the tool may write, in MiB.
    #[arg(long, default_value_t = 4096)]
    pub file_mib: u64,
    /// The tool and its arguments.
    #[arg(last = true, required = true)]
    pub command: Vec<String>,
}

/// Directories every tool needs to read: binaries, libraries, Perl modules
/// for exiftool, shared data and configuration.
#[cfg(target_os = "linux")]
const SYSTEM_READ: &[&str] = &[
    "/usr",
    "/lib",
    "/lib64",
    "/bin",
    "/sbin",
    "/etc",
    "/opt/homebrew",
    "/nix",
    "/proc",
    "/dev/urandom",
    "/dev/zero",
];

/// Devices tools may also write to.
#[cfg(target_os = "linux")]
const SYSTEM_WRITE: &[&str] = &["/dev/null"];

pub fn run(args: &SandboxArgs) -> anyhow::Result<()> {
    use rlimit::{Resource, setrlimit};
    const MIB: u64 = 1024 * 1024;

    setrlimit(Resource::CPU, args.cpu_seconds, args.cpu_seconds)?;
    setrlimit(Resource::FSIZE, args.file_mib * MIB, args.file_mib * MIB)?;
    // macOS rejects or ignores address-space limits; Linux enforces them.
    if args.memory_mib > 0
        && let Err(e) = setrlimit(Resource::AS, args.memory_mib * MIB, args.memory_mib * MIB)
        && cfg!(target_os = "linux")
    {
        return Err(e.into());
    }
    restrict_files(args)?;

    let (program, rest) = args.command.split_first().expect("clap requires a command");
    // Only returns on failure.
    let error = std::process::Command::new(program).args(rest).exec();
    anyhow::bail!("cannot start {program}: {error}")
}

#[cfg(target_os = "linux")]
fn restrict_files(args: &SandboxArgs) -> anyhow::Result<()> {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr,
        RulesetCreatedAttr, RulesetStatus, path_beneath_rules,
    };
    let abi = ABI::V4;
    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(AccessFs::from_all(abi))?
        // No TCP connections or listening sockets, where the kernel supports it.
        .handle_access(AccessNet::BindTcp | AccessNet::ConnectTcp)?
        .create()?
        .add_rules(path_beneath_rules(SYSTEM_READ, AccessFs::from_read(abi)))?
        .add_rules(path_beneath_rules(SYSTEM_WRITE, AccessFs::from_all(abi)))?
        .add_rules(path_beneath_rules(&args.read, AccessFs::from_read(abi)))?;
    if !args.device.is_empty() {
        ruleset = ruleset
            .add_rules(path_beneath_rules(&args.device, AccessFs::from_all(abi)))?
            .add_rules(path_beneath_rules(["/sys"], AccessFs::from_read(abi)))?;
    }
    if let Some(dir) = &args.write {
        ruleset = ruleset.add_rules(path_beneath_rules([dir], AccessFs::from_all(abi)))?;
    }
    let status = ruleset.restrict_self()?;
    if status.ruleset == RulesetStatus::NotEnforced {
        // An old kernel: limits still apply, file access isn't restricted.
        eprintln!("leafshutter sandbox: Landlock is not available; file access is not restricted");
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn restrict_files(_args: &SandboxArgs) -> anyhow::Result<()> {
    Ok(())
}
