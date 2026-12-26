use std::{collections::HashSet, env, fs, net::IpAddr, path::PathBuf};

use anyhow::{Context, ensure};
use sqlx::postgres::PgConnectOptions;
use url::Url;

pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub web_dir: Option<PathBuf>,
    pub public: PublicAddress,
    /// Hosts in a private network that HTTP steps may reach.
    pub allowed_private_hosts: String,
    /// Finished runs are deleted after this time.
    pub keep_runs_days: u32,
    pub master_key_file: PathBuf,
}

/// The address typed into the browser. It decides which Host and Origin values are accepted.
#[derive(Clone)]
pub struct PublicAddress {
    pub url: String,
    pub secure: bool,
    pub origins: HashSet<String>,
    pub hosts: HashSet<String>,
}

fn var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

pub fn port() -> anyhow::Result<u16> {
    var("PORT")
        .map_or(Ok(8600), |p| p.parse())
        .context("PORT is not a port number")
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            host: var("HOST")
                .as_deref()
                .unwrap_or("127.0.0.1")
                .parse()
                .context("HOST is not an IP address")?,
            port: port()?,
            web_dir: var("WEB_DIR").map(PathBuf::from),
            allowed_private_hosts: var("ALLOWED_PRIVATE_HOSTS").unwrap_or_default(),
            master_key_file: var("MASTER_KEY_FILE")
                .context("MASTER_KEY_FILE is missing. It names a file with 64 random hexadecimal digits")?
                .into(),
            keep_runs_days: var("KEEP_RUNS_DAYS")
                .map_or(Ok(90), |d| d.parse())
                .context("KEEP_RUNS_DAYS is not a number of days")?,
            public: PublicAddress::parse(var("PUBLIC_URL").as_deref().unwrap_or("http://localhost:8600"))?,
        })
    }
}

pub fn database_options() -> anyhow::Result<PgConnectOptions> {
    if let Some(url) = var("DATABASE_URL") {
        return url.parse().context("DATABASE_URL is not valid");
    }
    let mut options = PgConnectOptions::new_without_pgpass()
        .host(var("DATABASE_HOST").as_deref().unwrap_or("localhost"))
        .port(
            var("DATABASE_PORT")
                .map_or(Ok(5432), |p| p.parse())
                .context("DATABASE_PORT is not a port number")?,
        )
        .database(var("DATABASE_NAME").as_deref().unwrap_or("squidfeet"))
        .username(var("DATABASE_USER").as_deref().unwrap_or("squidfeet"));
    if let Some(path) = var("DATABASE_PASSWORD_FILE") {
        let password = fs::read_to_string(&path).with_context(|| format!("cannot read {path}"))?;
        options = options.password(password.trim());
    }
    Ok(options)
}

impl PublicAddress {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let url = Url::parse(text).context("PUBLIC_URL is not an address")?;
        ensure!(
            matches!(url.scheme(), "http" | "https"),
            "PUBLIC_URL must start with http:// or https://"
        );
        let mut urls = vec![url.clone()];
        // Both names mean the same machine, so a local install accepts both.
        if matches!(url.host_str(), Some("localhost" | "127.0.0.1")) {
            for name in ["localhost", "127.0.0.1"] {
                let mut twin = url.clone();
                twin.set_host(Some(name))?;
                urls.push(twin);
            }
        }
        let origins: HashSet<_> = urls.iter().map(|u| u.origin().ascii_serialization()).collect();
        let hosts = origins
            .iter()
            .filter_map(|o| o.split_once("://"))
            .map(|(_, h)| h.to_owned())
            .collect();
        Ok(Self {
            url: url.origin().ascii_serialization(),
            secure: url.scheme() == "https",
            origins,
            hosts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::PublicAddress;

    #[test]
    fn local_addresses_accept_both_names() {
        let a = PublicAddress::parse("http://localhost:8600").unwrap();
        assert!(!a.secure);
        assert!(a.hosts.contains("localhost:8600") && a.hosts.contains("127.0.0.1:8600"));
    }

    #[test]
    fn a_public_address_accepts_only_itself() {
        let a = PublicAddress::parse("https://flow.example.org/").unwrap();
        assert!(a.secure);
        assert_eq!(a.hosts.into_iter().collect::<Vec<_>>(), ["flow.example.org"]);
        assert!(PublicAddress::parse("ftp://flow.example.org").is_err());
    }
}
