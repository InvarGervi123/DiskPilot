use anyhow::{Result, bail, ensure};
use diskpilot::{
    model::{Category, MAX_REQUEST, Target},
    providers,
};
use std::io::{Read, Write, stdout};

fn run() -> Result<()> {
    ensure!(
        rustix::process::geteuid().is_root(),
        "The helper requires Polkit authorization"
    );
    let caller = std::env::var("PKEXEC_UID")?.parse::<u32>()?;
    ensure!(caller != 0, "Expected a desktop user authorization");
    // pkexec provides a sanitized environment. Pin the remaining settings used
    // by libalpm and any administrator-configured transaction hooks.
    // The helper is single-threaded at this point.
    unsafe {
        std::env::set_var("PATH", "/usr/bin");
        std::env::set_var("LC_ALL", "C");
        std::env::set_var("HOME", "/root");
    }
    std::env::set_current_dir("/")?;
    match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [verb] if verb == "inspect" => {
            let scans: Vec<_> = Category::ALL
                .into_iter()
                .filter(|c| c.privileged())
                .map(providers::scan)
                .collect();
            serde_json::to_writer(stdout().lock(), &scans)?;
        }
        [verb] if verb == "clean" => {
            let mut data = Vec::new();
            std::io::stdin()
                .take(MAX_REQUEST as u64 + 1)
                .read_to_end(&mut data)?;
            ensure!(
                data.len() <= MAX_REQUEST,
                "Privileged request exceeds size limit"
            );
            let targets: Vec<Target> = serde_json::from_slice(&data)?;
            let mut out = stdout().lock();
            let mut output = Ok(());
            providers::execute(&targets, true, |outcome| {
                if output.is_ok() {
                    output = (|| -> Result<()> {
                        serde_json::to_writer(&mut out, outcome)?;
                        out.write_all(b"\n")?;
                        out.flush()?;
                        Ok(())
                    })();
                }
            })?;
            output?;
        }
        _ => bail!("Unsupported helper operation"),
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    diskpilot::init_logging();
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "Privileged request failed");
            std::process::ExitCode::FAILURE
        }
    }
}
