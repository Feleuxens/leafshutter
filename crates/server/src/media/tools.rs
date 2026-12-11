//! Running `vips`, `exiftool`, `ffprobe` and `ffmpeg` on untrusted files, always through the
//! sandbox subcommand and with a time limit.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Limits for every tool run. Infrastructure settings: they depend on the
/// machine, so they come from environment variables.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Wall-clock time per tool run.
    pub timeout: Duration,
    /// Address space per tool run, in MiB.
    pub memory_mib: u64,
    /// Largest image accepted, in pixels, checked before decoding.
    pub max_pixels: u64,
    /// CPU time per tool run, when it differs from `timeout`: encoders use
    /// several cores, so they spend more CPU time than wall-clock time.
    pub cpu_seconds: Option<u64>,
    /// The `leafshutter` binary, which provides the `sandbox` subcommand.
    pub sandbox: PathBuf,
    /// The video encoder and its device (#50).
    pub video: super::hardware::Hardware,
    /// Whether ffmpeg's `libplacebo` filter works in the sandbox, for PQ
    /// videos (see [`super::video`]). The worker checks at start.
    pub libplacebo: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // The settings' defaults; the worker replaces them at start.
            timeout: Duration::from_secs(u64::from(
                (crate::settings::TOOL_TIMEOUT_SECONDS.default)()
            )),
            memory_mib: u64::from((crate::settings::TOOL_MEMORY_MIB.default)()),
            max_pixels: u64::from((crate::settings::MAX_MEGAPIXELS.default)()) * 1_000_000,
            cpu_seconds: None,
            sandbox: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("leafshutter")),
            video: super::hardware::Hardware::default(),
            libplacebo: false,
        }
    }
}

/// The limits as they are now, shared between the jobs and the worker's
/// settings refresh, so a changed setting applies to the next tool run.
#[derive(Debug, Clone)]
pub struct LiveLimits(std::sync::Arc<std::sync::RwLock<Limits>>);

impl LiveLimits {
    pub fn new(limits: Limits) -> Self {
        Self(std::sync::Arc::new(std::sync::RwLock::new(limits)))
    }

    /// A copy of the current limits, for one job.
    pub fn get(&self) -> Limits {
        self.0.read().expect("limits lock").clone()
    }

    pub fn set(&self, limits: Limits) {
        *self.0.write().expect("limits lock") = limits;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("{tool} took longer than {seconds} seconds and was stopped")]
    TimedOut { tool: String, seconds: u64 },
    #[error(
        "{tool} was stopped by signal {signal}, probably because it reached its memory or CPU limit"
    )]
    Killed { tool: String, signal: i32 },
    #[error("{tool} failed: {message}")]
    Failed { tool: String, message: String },
    #[error("the image has {pixels} pixels, more than the limit of {limit}")]
    TooManyPixels { pixels: u64, limit: u64 },
    #[error("cannot run {tool}: {source}")]
    Start {
        tool: String,
        source: std::io::Error,
    },
}

/// One tool run.
pub struct Run<'a> {
    pub program: &'a str,
    pub args: Vec<String>,
    /// Files the tool may read.
    pub read: Vec<PathBuf>,
    /// The directory the tool may write to; also its temporary directory.
    pub write: &'a Path,
}

/// The most output kept from a tool, so a misbehaving tool can't fill memory.
const MAX_OUTPUT: u64 = 64 * 1024 * 1024;

/// Runs a tool in the sandbox and returns its standard output.
pub async fn run(limits: &Limits, run: Run<'_>) -> Result<Vec<u8>, ToolError> {
    execute(limits, run, None).await
}

/// Runs a tool in the sandbox and sends each line of its standard output as
/// it comes, for tools that report progress (`ffmpeg -progress pipe:1`).
pub async fn run_streaming(
    limits: &Limits,
    run: Run<'_>,
    lines: tokio::sync::mpsc::UnboundedSender<String>,
) -> Result<(), ToolError> {
    execute(limits, run, Some(lines)).await.map(|_| ())
}

/// The sandbox command for one tool run. With `devices` (a hardware video
/// encoder, #50), the tool may open them and has no address-space limit.
fn sandbox_command(limits: &Limits, run: &Run<'_>, devices: &[PathBuf]) -> Command {
    let mut command = Command::new(&limits.sandbox);
    command.arg("sandbox");
    for file in &run.read {
        command.arg("--read").arg(file);
    }
    for device in devices {
        command.arg("--device").arg(device);
    }
    let memory_mib = if devices.is_empty() {
        limits.memory_mib
    } else {
        0
    };
    command
        .arg("--write")
        .arg(run.write)
        .arg("--memory-mib")
        .arg(memory_mib.to_string())
        .arg("--cpu-seconds")
        .arg(
            limits
                .cpu_seconds
                .unwrap_or(limits.timeout.as_secs())
                .max(1)
                .to_string(),
        )
        .arg("--")
        .arg(run.program)
        .args(&run.args)
        // A clean environment: nothing from the worker leaks into the tool.
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        // vips never uses loaders it marks as unsafe for untrusted input
        // (ImageMagick, SVG and others).
        .env("VIPS_BLOCK_UNTRUSTED", "1")
        .env("HOME", run.write)
        .env("TMPDIR", run.write)
        // glibc reserves address space for a malloc arena per thread; with
        // many threads that alone can exceed the memory limit.
        .env("MALLOC_ARENA_MAX", "2")
        // Mesa's Vulkan driver (libplacebo, for PQ videos) would keep a
        // shader cache in HOME, the work directory: nothing to reuse there.
        .env("MESA_SHADER_CACHE_DISABLE", "true")
        .current_dir(run.write)
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // The operator may name the VAAPI driver, when libva picks the wrong one.
    if !devices.is_empty()
        && let Some(driver) = std::env::var_os("LIBVA_DRIVER_NAME")
    {
        command.env("LIBVA_DRIVER_NAME", driver);
    }
    command
}

async fn execute(
    limits: &Limits,
    run: Run<'_>,
    lines: Option<tokio::sync::mpsc::UnboundedSender<String>>,
) -> Result<Vec<u8>, ToolError> {
    let mut command = sandbox_command(limits, &run, &[]);
    command.stdin(Stdio::null()).stdout(Stdio::piped());

    let tool = run.program.to_owned();
    let mut child = command.spawn().map_err(|source| ToolError::Start {
        tool: tool.clone(),
        source,
    })?;
    let mut stdout = child.stdout.take().expect("piped").take(MAX_OUTPUT);
    let mut stderr = child.stderr.take().expect("piped").take(64 * 1024);

    let work = async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let read_out = async {
            match &lines {
                None => stdout.read_to_end(&mut out).await.map(|_| ()),
                Some(sender) => {
                    let mut reader = tokio::io::BufReader::new(&mut stdout);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut line).await? == 0
                        {
                            break Ok(());
                        }
                        // The receiver may have stopped listening; the tool goes on.
                        let _ = sender.send(line.trim_end().to_owned());
                    }
                }
            }
        };
        let (a, b) = tokio::join!(read_out, stderr.read_to_end(&mut err));
        a.and(b.map(|_| ()))?;
        let status = child.wait().await?;
        Ok::<_, std::io::Error>((status, out, err))
    };
    let (status, out, err) = match tokio::time::timeout(limits.timeout, work).await {
        Err(_) => {
            return Err(ToolError::TimedOut {
                tool,
                seconds: limits.timeout.as_secs(),
            });
        }
        Ok(result) => result.map_err(|source| ToolError::Start {
            tool: tool.clone(),
            source,
        })?,
    };

    outcome(tool, status, &err).map(|()| out)
}

/// A finished tool's exit status as a result, with the end of what it
/// wrote to its error output (see [`error_summary`]).
fn outcome(tool: String, status: std::process::ExitStatus, err: &[u8]) -> Result<(), ToolError> {
    if status.success() {
        return Ok(());
    }
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return Err(ToolError::Killed { tool, signal });
    }
    Err(ToolError::Failed {
        tool,
        message: error_summary(err),
    })
}

/// Lines of error output a failure message keeps, at most.
const ERROR_LINES: usize = 4;
/// Characters a failure message keeps, at most.
const ERROR_CHARS: usize = 600;

/// The last lines of a tool's error output, joined with ` · `. The last
/// line alone often only says that something failed (ffmpeg: "Error
/// parsing global options"); the lines before it say what. ffmpeg's memory
/// addresses (`[QSV @ 0x55…]`) and repetition notes are left out.
pub(crate) fn error_summary(err: &[u8]) -> String {
    let text = String::from_utf8_lossy(err);
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with("Last message repeated") {
            continue;
        }
        let line = without_addresses(line);
        if lines.last() != Some(&line) {
            lines.push(line);
        }
    }
    let start = lines.len().saturating_sub(ERROR_LINES);
    let message = lines[start..].join(" · ");
    if message.is_empty() {
        return "no error message".to_owned();
    }
    match message.char_indices().nth(ERROR_CHARS) {
        // The end says most: keep it.
        Some(_) => {
            let skip = message.chars().count() - ERROR_CHARS;
            format!("…{}", message.chars().skip(skip).collect::<String>())
        }
        None => message,
    }
}

/// `[hevc_vaapi @ 0x5640233696c0] No usable …` as `[hevc_vaapi] No usable …`.
fn without_addresses(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(" @ 0x") {
        let after = &rest[at + 5..];
        let hex = after
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(after.len());
        if hex == 0 {
            out.push_str(&rest[..at + 5]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at]);
        rest = &after[hex..];
    }
    out.push_str(rest);
    out
}

/// SIGPIPE: a process whose reader went away.
const SIGPIPE: i32 = 13;

/// Runs two tools at once, `first`'s standard output feeding `second`'s
/// standard input, both in the sandbox with `limits` (#50). `second` may
/// open `devices` and has no address-space limit, so it must never read an
/// uploaded file: `first` reads that, under the limits. Each line `second`
/// writes to its standard output goes to `lines`.
///
/// When `first` fails on its own, that is the error; when `second` fails
/// (`first` then stops on a broken pipe), `second`'s error is.
pub async fn run_piped(
    limits: &Limits,
    first: Run<'_>,
    second: Run<'_>,
    devices: &[PathBuf],
    lines: tokio::sync::mpsc::UnboundedSender<String>,
) -> Result<(), ToolError> {
    let first_tool = format!("{} (decoding)", first.program);
    let second_tool = format!("{} (hardware encoding)", second.program);
    let start = |tool: &str| {
        let tool = tool.to_owned();
        move |source| ToolError::Start { tool, source }
    };
    let mut command = sandbox_command(limits, &first, &[]);
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let mut decoder = command.spawn().map_err(start(&first_tool))?;
    let frames: Stdio = decoder
        .stdout
        .take()
        .expect("piped")
        .try_into()
        .map_err(start(&first_tool))?;
    let mut command = sandbox_command(limits, &second, devices);
    command.stdin(frames).stdout(Stdio::piped());
    let mut encoder = command.spawn().map_err(start(&second_tool))?;
    // The command still holds the pipe's reading end: without dropping it,
    // the decoder would never notice an encoder that stopped, and wait.
    drop(command);

    let mut decoder_err = decoder.stderr.take().expect("piped").take(64 * 1024);
    let mut encoder_err = encoder.stderr.take().expect("piped").take(64 * 1024);
    let encoder_out = encoder.stdout.take().expect("piped").take(MAX_OUTPUT);
    let work = async {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let read_lines = async {
            let mut reader = tokio::io::BufReader::new(encoder_out);
            let mut line = String::new();
            loop {
                line.clear();
                if tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut line).await? == 0 {
                    break Ok::<_, std::io::Error>(());
                }
                // The receiver may have stopped listening; the tools go on.
                let _ = lines.send(line.trim_end().to_owned());
            }
        };
        let (x, y, z) = tokio::join!(
            read_lines,
            decoder_err.read_to_end(&mut a),
            encoder_err.read_to_end(&mut b)
        );
        x?;
        y?;
        z?;
        let (first_status, second_status) = tokio::join!(decoder.wait(), encoder.wait());
        Ok::<_, std::io::Error>((first_status?, second_status?, a, b))
    };
    let (first_status, second_status, first_err, second_err) =
        match tokio::time::timeout(limits.timeout, work).await {
            Err(_) => {
                return Err(ToolError::TimedOut {
                    tool: second_tool,
                    seconds: limits.timeout.as_secs(),
                });
            }
            Ok(result) => result.map_err(start(&second_tool))?,
        };
    // The decoder stops on a broken pipe when the encoder went away: by
    // the signal, or (ffmpeg) with an error saying so.
    let broken_pipe = std::os::unix::process::ExitStatusExt::signal(&first_status) == Some(SIGPIPE)
        || String::from_utf8_lossy(&first_err).contains("Broken pipe");
    if !first_status.success() && !broken_pipe {
        return outcome(first_tool, first_status, &first_err);
    }
    outcome(second_tool, second_status, &second_err)?;
    outcome(first_tool, first_status, &first_err)
}

/// Runs `program` with `args` in the sandbox: it may read `input` and
/// anything in `workdir`, and write only to `workdir`.
pub async fn tool(
    limits: &Limits,
    program: &str,
    args: &[&str],
    input: &Path,
    workdir: &Path,
) -> Result<Vec<u8>, ToolError> {
    run(
        limits,
        Run {
            program,
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            read: vec![input.to_owned()],
            write: workdir,
        },
    )
    .await
}

/// [`tool`] for `vips`.
pub async fn vips(
    limits: &Limits,
    args: &[&str],
    input: &Path,
    workdir: &Path,
) -> Result<Vec<u8>, ToolError> {
    tool(limits, "vips", args, input, workdir).await
}

/// A path as a tool argument.
pub fn arg(path: &Path) -> String {
    path.display().to_string()
}

/// Width and height from the image header, without decoding the pixels.
pub async fn dimensions(
    limits: &Limits,
    input: &Path,
    workdir: &Path,
) -> Result<(u64, u64), ToolError> {
    let out = run(
        limits,
        Run {
            program: "vipsheader",
            args: vec![arg(input)],
            read: vec![input.to_owned()],
            write: workdir,
        },
    )
    .await?;
    // "file.jpg: 6000x4000 uchar, 3 bands, srgb, jpegload"
    let text = String::from_utf8_lossy(&out);
    let size = text
        .rsplit(": ")
        .next()
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|size| size.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    size.ok_or_else(|| ToolError::Failed {
        tool: "vipsheader".into(),
        message: format!("unexpected output {text:?}"),
    })
}

/// Rejects images above the pixel limit, before anything decodes them.
pub async fn check_pixels(
    limits: &Limits,
    input: &Path,
    workdir: &Path,
) -> Result<(u64, u64), ToolError> {
    let (width, height) = dimensions(limits, input, workdir).await?;
    let pixels = width.saturating_mul(height);
    if pixels > limits.max_pixels {
        return Err(ToolError::TooManyPixels {
            pixels,
            limit: limits.max_pixels,
        });
    }
    Ok((width, height))
}

/// Decodes the whole image once and fails on any damage, such as a truncated
/// file. Only run after [`check_pixels`].
pub async fn check_decodes(limits: &Limits, input: &Path, workdir: &Path) -> Result<(), ToolError> {
    run(
        limits,
        Run {
            program: "vips",
            // Damaged or truncated data is an error, not a warning.
            args: vec![
                "avg".into(),
                format!("{}[fail_on=truncated]", input.display()),
            ],
            read: vec![input.to_owned()],
            write: workdir,
        },
    )
    .await
    .map(|_| ())
}

#[cfg(test)]
pub(crate) mod tests;
