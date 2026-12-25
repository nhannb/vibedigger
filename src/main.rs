use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;
use vibedigger::check::{self, Verdict};
use vibedigger::config::Config;
use vibedigger::db::Db;
use vibedigger::{APP_NAME, APP_VERSION, web};

const HELP: &str = "\
Usage: vibedigger [COMMAND]

  serve      Run the app (default)
  check      Check the settings, folders and database
  version    Print the version

Settings come from the file named in VIBEDIGGER_CONFIG and from the
environment. See README.md.";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        None | Some("serve") => serve(),
        Some("check") => run_check(),
        Some("version" | "--version") => {
            println!("{APP_NAME} {APP_VERSION}");
            Ok(ExitCode::SUCCESS)
        }
        Some("help" | "--help" | "-h") => {
            println!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        Some(other) => {
            eprintln!("unknown command: {other}\n\n{HELP}");
            Ok(ExitCode::from(2))
        }
    };
    result.unwrap_or_else(|error| {
        eprintln!("{APP_NAME}: {error:#}");
        ExitCode::FAILURE
    })
}

fn load_config() -> anyhow::Result<Config> {
    let file = std::env::var_os("VIBEDIGGER_CONFIG").map(PathBuf::from);
    Config::load(file.as_deref())
}

fn run_check() -> anyhow::Result<ExitCode> {
    let findings = check::run(&load_config()?);
    for finding in &findings {
        println!("{finding}");
    }
    let failed = findings.iter().any(|f| f.verdict == Verdict::Bad);
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn serve() -> anyhow::Result<ExitCode> {
    let filter = EnvFilter::try_from_env("VIBEDIGGER_LOG").unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let config = load_config()?;
    let db = Db::open(&config.database_file())?;
    // Tokio allows 512 blocking threads by default. In an early test of this
    // app they took more memory than everything else together.
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .enable_all()
        .build()?
        .block_on(async {
            let listener = TcpListener::bind(config.listen)
                .await
                .with_context(|| format!("cannot listen on {}", config.listen))?;
            tracing::info!(
                version = APP_VERSION,
                "listening on http://{}",
                listener.local_addr()?
            );
            if !config.listen.ip().is_loopback() {
                tracing::warn!(
                    "there is no login yet: anyone who can reach this address can use the app"
                );
            }
            let mut terminate = signal(SignalKind::terminate())?;
            let stop = async move {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
                tracing::info!("stopping");
            };
            axum::serve(listener, web::router(db))
                .with_graceful_shutdown(stop)
                .await?;
            Ok(ExitCode::SUCCESS)
        })
}
