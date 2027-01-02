use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;
use vibedigger::check::{self, Verdict};
use vibedigger::config::Config;
use vibedigger::connections::Connections;
use vibedigger::db::Db;
use vibedigger::jobs::{
    DiscographyJob, DiscoveryJob, DownloadJob, ImportJob, LyricsJob, NoticeJob, Patience, ScanJob,
    TidyJob, back_up_daily,
};
use vibedigger::library::moves::{self, Folders};
use vibedigger::library::scan::{self, Progress};
use vibedigger::providers::Providers;
use vibedigger::web::Covers;
use vibedigger::web::{self, App};
use vibedigger::{APP_NAME, APP_VERSION};

const HELP: &str = "\
Usage: vibedigger [COMMAND]

  serve      Run the app (default)
  preview    Report album and song matches and consistency without changing anything\n             (--no-tags opens no music file and leaves out what rests on tags)\n  scan       Compare the music folder with the library once (--verify checks indexed audio)
  check      Check the settings, folders, database and outside services
             (--offline leaves out the services)
  version    Print the version

Settings come from the file named in VIBEDIGGER_CONFIG and from the
environment. See README.md.";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        None | Some("serve") => serve(),
        Some("scan") => run_scan(),
        Some("preview") => run_preview(),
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
    let config = load_config()?;
    let mut findings = check::run(&config);
    findings.push(runtime()?.block_on(check::run_ffmpeg()));
    if std::env::args().nth(2).as_deref() != Some("--offline") {
        findings.extend(runtime()?.block_on(check::run_online(&config)));
    }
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

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    // Tokio allows 512 blocking threads by default. In an early test of this
    // app they took more memory than everything else together.
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .enable_all()
        .build()
}

fn start_logging() {
    let filter = EnvFilter::try_from_env("VIBEDIGGER_LOG").unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
}

fn run_preview() -> anyhow::Result<ExitCode> {
    let mut every_tag = true;
    for option in std::env::args().skip(2) {
        if option != "--no-tags" {
            // Reading every file takes long: a typing mistake must not start it.
            eprintln!("unknown option for preview: {option}\n\n{HELP}");
            return Ok(ExitCode::from(2));
        }
        every_tag = false;
    }
    let config = load_config()?;
    let music = config.library.music_dir.canonicalize()?;
    vibedigger::library::preview::report(
        &config.database_file(),
        &music,
        every_tag,
        |_, path| {
            let path = vibedigger::contracts::LibraryPath::new(path).ok()?;
            let file = music.join(path.as_str()).canonicalize().ok()?;
            if !file.starts_with(&music) {
                return None;
            }
            vibedigger::library::tags::read(&file)
                .ok()
                .map(|(_, tags)| tags)
        },
        std::io::BufWriter::new(std::io::stdout().lock()),
    )?;
    Ok(ExitCode::SUCCESS)
}

fn run_scan() -> anyhow::Result<ExitCode> {
    start_logging();
    let config = load_config()?;
    let db = Db::open(&config.database_file())?;
    let verify = std::env::args().skip(2).any(|arg| arg == "--verify");
    let providers = verify.then(|| Providers::new(&config)).transpose()?;
    let report = runtime()?.block_on(async move {
        let scan_db = db.clone();
        let music_dir = config.library.music_dir.clone();
        let task = move || scan::scan(&scan_db, &music_dir, false, &Progress::default());
        let report = tokio::task::spawn_blocking(task).await??;
        if let Some(providers) = providers {
            DownloadJob::verify_library(&db, &providers, &config.library.music_dir).await?;
        }
        Ok::<_, anyhow::Error>(report)
    })?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(ExitCode::SUCCESS)
}

fn serve() -> anyhow::Result<ExitCode> {
    start_logging();
    let config = load_config()?;
    let db = Db::open(&config.database_file())?;
    runtime()?.block_on(async {
        let listener = TcpListener::bind(config.listen)
            .await
            .with_context(|| format!("cannot listen on {}", config.listen))?;
        tracing::info!(
            version = APP_VERSION,
            "listening on http://{}",
            listener.local_addr()?
        );
        if config.is_open_to_others() {
            tracing::warn!(
                "there is no password: anyone who can reach this address can use the app"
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
        let providers = Providers::new(&config)?;
        let connections = Arc::new(Connections::new(&config, db.clone(), &providers));
        connections.start().await?;
        let covers = Covers::new(config.data_dir.join("covers"), providers.pictures.clone());
        let folders = Folders {
            music: config.library.music_dir.clone(),
            downloads: config.library.downloads_dir.clone(),
            import: config.library.import_dir.clone(),
        };
        // Before anything else looks at the files.
        let recovery = (db.clone(), folders.clone());
        tokio::task::spawn_blocking(move || moves::recover(&recovery.0, &recovery.1)).await??;
        if let Some(server) = providers.media_server.clone() {
            tokio::spawn(vibedigger::jobs::playlists::run(db.clone(), server));
        }
        let notices = NoticeJob::new(db.clone(), providers.media_server.clone());
        tokio::spawn(Arc::clone(&notices).run());
        let patience = Patience::default();
        let downloads = DownloadJob::new(
            db.clone(),
            folders.clone(),
            providers.clone(),
            Arc::clone(&notices),
            patience,
        );
        tokio::spawn(Arc::clone(&downloads).run());
        tokio::spawn(Arc::clone(&downloads).watch_wanted());
        let scan = ScanJob::new(db.clone(), config.library.music_dir.clone());
        tokio::spawn(Arc::clone(&scan).run_hourly());
        let discovery = DiscoveryJob::new(db.clone(), providers.clone());
        tokio::spawn(Arc::clone(&discovery).run_daily());
        let lyrics = LyricsJob::new(
            db.clone(),
            folders.clone(),
            providers.clone(),
            Arc::clone(&notices),
        );
        tokio::spawn(lyrics.run());
        let imports = ImportJob::new(db.clone(), providers.clone(), Arc::clone(&downloads));
        let discography = DiscographyJob::new(db.clone(), providers);
        tokio::spawn(Arc::clone(&discography).watch_followed());
        let tidy = TidyJob::new(db.clone(), folders, Arc::clone(&discography), notices);
        tidy.recover().await?;
        tokio::spawn(Arc::clone(&tidy).run_after(Arc::clone(&scan)));
        tokio::spawn(Arc::clone(&tidy).clean_daily());
        tokio::spawn(back_up_daily(db.clone(), config.data_dir.clone()));
        let app = App {
            password: config.password.clone(),
            db,
            scan,
            discography,
            discovery,
            downloads,
            imports,
            tidy,
            connections,
            covers,
        };
        axum::serve(listener, web::router(app))
            .with_graceful_shutdown(stop)
            .await?;
        // The jobs save their work in small steps, so they can be dropped here.
        std::process::exit(0)
    })
}
