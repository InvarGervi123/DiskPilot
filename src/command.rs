use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{self, Read, Write},
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub fn system(tool: &str) -> Command {
    let mut cmd = Command::new(format!("/usr/bin/{tool}"));
    cmd.env_clear()
        .env("PATH", "/usr/bin")
        .env("LC_ALL", "C")
        .current_dir("/");
    cmd
}

pub fn installed(tool: &str) -> bool {
    std::path::Path::new("/usr/bin").join(tool).is_file()
}

fn read_pipe(mut pipe: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    (&mut pipe)
        .take(limit as u64 + 1)
        .read_to_end(&mut output)?;
    io::copy(&mut pipe, &mut io::sink())?;
    if output.len() > limit {
        return Err(io::Error::other("command output exceeded limit"));
    }
    Ok(output)
}

pub fn run(
    cmd: &mut Command,
    timeout: Option<Duration>,
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .process_group(0)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Start {program}"))?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let out = thread::spawn(move || read_pipe(stdout, 32 * 1024 * 1024));
    let err = thread::spawn(move || read_pipe(stderr, 64 * 1024));
    let writer = input.map(|input| {
        let mut stdin = child.stdin.take().unwrap();
        thread::spawn(move || stdin.write_all(&input))
    });
    let status = if let Some(timeout) = timeout {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                // The child is in its own process group.
                unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
                let _ = child.wait();
                bail!("{program} timed out");
            }
            thread::sleep(Duration::from_millis(25));
        }
    } else {
        child.wait()?
    };
    let stderr = err.join().expect("stderr reader")?;
    ensure!(
        status.success(),
        "{program} ({status}): {}",
        clip(&String::from_utf8_lossy(&stderr))
    );
    if let Some(writer) = writer {
        writer.join().expect("stdin writer")?;
    }
    Ok(out.join().expect("stdout reader")?)
}

pub fn read(cmd: &mut Command) -> Result<String> {
    Ok(String::from_utf8(run(
        cmd,
        Some(Duration::from_secs(15)),
        None,
    )?)?)
}

pub fn clip(text: &str) -> String {
    text.trim()
        .chars()
        .take(1000)
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}

pub fn env_path(key: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(key)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
        && value != "."
        && value != ".."
}

/// Stream a mutating operation to completion. A protocol error stops delivery
/// to the caller while the child is still reaped and its output drained.
pub fn request_lines(
    cmd: &mut Command,
    input: Vec<u8>,
    mut on_line: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    use std::io::{BufRead, BufReader};

    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let incoming = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let writer = thread::spawn(move || stdin.write_all(&input));
    let err = thread::spawn(move || read_pipe(stderr, 64 * 1024));

    let mut input = BufReader::new(incoming);
    let mut line = Vec::new();
    let protocol = (|| {
        loop {
            line.clear();
            let size = (&mut input).take(64 * 1024).read_until(b'\n', &mut line)?;
            if size == 0 {
                break;
            }
            ensure!(
                line.last() == Some(&b'\n'),
                "Incomplete or oversized privileged response"
            );
            on_line(&line)?;
        }
        Ok(())
    })();
    if protocol.is_err() {
        let _ = io::copy(&mut input, &mut io::sink());
    }
    let status = child.wait()?;
    let stderr = err.join().expect("stderr reader")?;
    ensure!(
        status.success(),
        "Privileged helper ({status}): {}",
        clip(&String::from_utf8_lossy(&stderr))
    );
    writer.join().expect("stdin writer")?;
    protocol
}
