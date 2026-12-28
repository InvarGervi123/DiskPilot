#[cfg(feature = "gui")]
mod ui;

use anyhow::{Result, bail, ensure};
use diskpilot::{model::Category, providers, storage};

fn main() -> std::process::ExitCode {
    diskpilot::init_logging();
    match run() {
        Ok(code) => std::process::ExitCode::from(code),
        Err(error) => {
            eprintln!("DiskPilot: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<u8> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [arg] if arg == "--help" || arg == "-h" => {
            println!(
                "DiskPilot — review and reclaim disk space\n\n  diskpilot                 Open DiskPilot\n  diskpilot --dry-run       Print volumes and reviewed candidates as JSON\n  diskpilot --autostart     Apply graphical login preferences\n  diskpilot --version       Print version"
            );
            return Ok(0);
        }
        [arg] if arg == "--version" => {
            println!("DiskPilot {}", env!("CARGO_PKG_VERSION"));
            return Ok(0);
        }
        _ => {}
    }
    ensure!(
        !rustix::process::geteuid().is_root(),
        "Run DiskPilot as your desktop user"
    );
    if args.as_slice() == ["--dry-run"] {
        let categories: Vec<_> = Category::ALL.into_iter().map(providers::scan).collect();
        serde_json::to_writer_pretty(
            std::io::stdout().lock(),
            &serde_json::json!({
                "mode": "dry_run", "volumes": storage::volumes()?, "categories": categories
            }),
        )?;
        println!();
        return Ok(0);
    }
    if !args.is_empty() && args.as_slice() != ["--autostart"] {
        bail!("Unknown arguments. See diskpilot --help");
    }
    #[cfg(feature = "gui")]
    return Ok(ui::run(&args));
    #[cfg(not(feature = "gui"))]
    bail!("This build has no graphical interface. Use --dry-run.");
}
