use std::{env, net::SocketAddr, sync::Arc, time::Duration, time::Instant};

use anyhow::{Context, bail, ensure};
use sqlx::{PgPool, postgres::PgPoolOptions};
use squidfeet::{
    app::{App, router},
    auth,
    config::{self, Config},
    http::Http,
    sessions, system,
    vault::Vault,
    worker::{self, Worker},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    signal::unix::{SignalKind, signal},
    sync::Notify,
};
use tracing_subscriber::EnvFilter;

/// How many steps can run at the same time. The database pool must stay larger.
const WORKERS: usize = 16;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match env::args().nth(1).as_deref() {
        None | Some("serve") => serve().await,
        Some("reset-password") => auth::reset_password(&connect().await?).await,
        Some("show-master-key") => show_master_key(),
        Some("healthcheck") => healthcheck().await,
        Some(other) => {
            bail!("Unknown command: {other}. Use serve, reset-password, show-master-key or healthcheck.")
        }
    }
}

async fn connect() -> anyhow::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(24)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(config::database_options()?)
        .await
        .context("cannot connect to the database")
}

async fn serve() -> anyhow::Result<()> {
    let level = env::var("LOG_LEVEL")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "info".into());
    let filter = EnvFilter::try_new(level).context("LOG_LEVEL is not valid")?;
    tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_env_filter(filter)
        .init();

    let config = Config::from_env()?;
    let db = connect().await?;
    system::MIGRATIONS
        .run(&db)
        .await
        .context("cannot update the database schema")?;

    let cleanup = db.clone();
    tokio::spawn(async move {
        let mut hourly = tokio::time::interval(Duration::from_secs(3600));
        loop {
            hourly.tick().await;
            if let Err(err) = sessions::delete_expired(&cleanup).await {
                tracing::warn!(%err, "session cleanup failed");
            }
            if let Err(err) = worker::delete_old_runs(&cleanup, config.keep_runs_days).await {
                tracing::warn!(%err, "run cleanup failed");
            }
        }
    });

    let wake = Arc::<Notify>::default();
    let http = Http::new(&config.allowed_private_hosts)?;
    let vault = Vault::from_file(&config.master_key_file)?;
    let worker = Worker::new(db.clone(), wake.clone(), http.clone(), vault.clone());
    tokio::spawn(worker.clone().keep_forever());
    for _ in 0..WORKERS {
        tokio::spawn(worker.clone().run_forever());
    }

    let setup_code = auth::create_setup_code();
    let has_owner: bool = sqlx::query_scalar("SELECT EXISTS (SELECT FROM app_user)")
        .fetch_one(&db)
        .await?;
    let listener = TcpListener::bind((config.host, config.port))
        .await
        .context("cannot open the port")?;
    tracing::info!(address = %listener.local_addr()?, "listening");
    if !has_owner {
        println!(
            "\n  Create the owner account at {}\n  Setup code: {setup_code}\n",
            config.public.url
        );
    }

    let app = App {
        db: db.clone(),
        public: Arc::new(config.public),
        setup_code: setup_code.into(),
        web_dir: config.web_dir.map(Arc::new),
        started: Instant::now(),
        wake,
        vault,
        http,
        mcp_limiter: Arc::default(),
    };
    let (mut terminate, mut interrupt) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    axum::serve(
        listener,
        router(app).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        tokio::select! { _ = terminate.recv() => {}, _ = interrupt.recv() => {} }
    })
    .await?;
    db.close().await;
    Ok(())
}

/// Backups do not contain this key, so that a stolen backup reveals no secret.
fn show_master_key() -> anyhow::Result<()> {
    let path = Config::from_env()?.master_key_file;
    Vault::from_file(&path)?;
    println!("{}", std::fs::read_to_string(path)?.trim());
    Ok(())
}

/// The image contains no shell or HTTP client, so the program probes itself.
async fn healthcheck() -> anyhow::Result<()> {
    let probe = async {
        let mut stream = TcpStream::connect(("127.0.0.1", config::port()?)).await?;
        stream
            .write_all(b"GET /api/health/ready HTTP/1.0\r\nHost: localhost\r\n\r\n")
            .await?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await?;
        ensure!(answer.split(' ').nth(1) == Some("200"), "not ready");
        Ok(())
    };
    tokio::time::timeout(Duration::from_secs(4), probe)
        .await
        .context("no answer")?
}
