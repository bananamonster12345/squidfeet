//! Sends the requests of HTTP steps.
//!
//! The server usually runs inside a private network, next to a router, a NAS and its own database. A
//! workflow must not reach those by accident or through a hostile address (SSRF). Every address is checked
//! after the name was looked up, at the moment of connecting, so a name that changes in between does not
//! help an attacker. `ALLOWED_PRIVATE_HOSTS` names exceptions.

use std::{
    error::Error,
    fmt,
    net::{IpAddr, SocketAddr},
    sync::{Arc, LazyLock},
    time::Duration,
};

use engine::{
    definition::Method,
    step::{MAX_OUTPUT_BYTES, Request, check_storable},
};
use ipnet::IpNet;
use reqwest::{
    Client, Response, StatusCode, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, LOCATION, RETRY_AFTER, SET_COOKIE},
    redirect,
};
use serde_json::{Map, Value, json};

use crate::{credentials::Login, vault::Redactor};

const MAX_REDIRECTS: usize = 5;

/// Not reachable over the public internet, from the IANA special-purpose registries.
static BLOCKED: LazyLock<Vec<IpNet>> = LazyLock::new(|| {
    let list = "0.0.0.0/8 10.0.0.0/8 100.64.0.0/10 127.0.0.0/8 169.254.0.0/16 172.16.0.0/12 192.0.0.0/24 \
                192.0.2.0/24 192.88.99.0/24 192.168.0.0/16 198.18.0.0/15 198.51.100.0/24 203.0.113.0/24 \
                224.0.0.0/4 240.0.0.0/4 2001::/23 2001:db8::/32 2002::/16 3fff::/20";
    list.split_whitespace()
        .map(|n| n.parse().expect("a valid network"))
        .collect()
});
static PUBLIC_V6: LazyLock<IpNet> = LazyLock::new(|| "2000::/3".parse().expect("a valid network"));

pub fn is_public(ip: IpAddr) -> bool {
    // An IPv4 address can be written as IPv6, such as ::ffff:127.0.0.1.
    let ip = ip.to_canonical();
    (ip.is_ipv4() || PUBLIC_V6.contains(&ip)) && !BLOCKED.iter().any(|net| net.contains(&ip))
}

#[derive(Debug)]
struct Blocked(String);

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "“{}” is in a private network, so the request was not sent. To allow it, add it to ALLOWED_PRIVATE_HOSTS",
            self.0
        )
    }
}

impl Error for Blocked {}

/// The hosts that may have a private address.
#[derive(Clone, Default)]
struct Allowed(Arc<[String]>);

impl Allowed {
    fn contains(&self, host: &str) -> bool {
        self.0
            .iter()
            .any(|h| h.eq_ignore_ascii_case(host.trim_matches(['[', ']'])))
    }
}

impl Resolve for Allowed {
    fn resolve(&self, name: Name) -> Resolving {
        let allowed = self.contains(name.as_str());
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let usable: Vec<SocketAddr> = found.filter(|a| allowed || is_public(a.ip())).collect();
            if usable.is_empty() {
                return Err(Blocked(name.as_str().to_owned()).into());
            }
            Ok(Box::new(usable.into_iter()) as Addrs)
        })
    }
}

/// Whether the other side may have acted on a request that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    NotSent,
    Unknown,
    Answered(StatusCode),
}

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub delivery: Delivery,
    /// The same request would fail again.
    pub permanent: bool,
    pub retry_after: Option<u64>,
    /// The answer, if there was one.
    pub response: Value,
}

impl Failure {
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            delivery: Delivery::NotSent,
            permanent: true,
            retry_after: None,
            response: Value::Null,
        }
    }

    pub fn redacted(self, redactor: &Redactor) -> Self {
        Self {
            message: redactor.text(&self.message),
            response: redactor.value(self.response),
            ..self
        }
    }

    /// Whether sending the request again is safe and can help.
    pub fn can_retry(&self, repeatable: bool) -> bool {
        match self.delivery {
            _ if self.permanent => false,
            Delivery::NotSent => true,
            Delivery::Unknown => repeatable,
            // These two say that the request was turned away.
            Delivery::Answered(StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE) => true,
            Delivery::Answered(status) => {
                repeatable
                    && (status.is_server_error()
                        || status.is_success()
                        || status == StatusCode::REQUEST_TIMEOUT)
            }
        }
    }
}

#[derive(Clone)]
pub struct Http {
    allowed: Allowed,
    following: Client,
    plain: Client,
}

impl Http {
    /// `allowed` is a list of host names or addresses, separated by commas.
    pub fn new(allowed: &str) -> anyhow::Result<Self> {
        let hosts = allowed.split(',').map(str::trim).filter(|h| !h.is_empty());
        let allowed = Allowed(hosts.map(str::to_owned).collect());
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(rustls::RootCertStore::from_iter(
            webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
        ))
        .with_no_client_auth();
        let build = |policy| {
            Client::builder()
                .tls_backend_preconfigured(tls.clone())
                .dns_resolver(allowed.clone())
                .no_proxy()
                .redirect(policy)
                .referer(false)
                .connect_timeout(Duration::from_secs(10))
                .user_agent(concat!("Squidfeet/", env!("CARGO_PKG_VERSION")))
                .build()
        };
        // Headers may hold keys. They go only to the host that the person entered, and never from an
        // encrypted to an unencrypted address.
        let same_host = redirect::Policy::custom(|attempt| {
            let from = attempt.previous().last().expect("a redirect has a source");
            let to = attempt.url();
            let safe = from.host() == to.host() && (from.scheme() == to.scheme() || to.scheme() == "https");
            if safe && attempt.previous().len() <= MAX_REDIRECTS {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });
        Ok(Self {
            following: build(same_host)?,
            plain: build(redirect::Policy::none())?,
            allowed,
        })
    }

    /// Sends the request once. `key` lets a service recognise a repetition.
    pub async fn send(
        &self,
        request: &Request,
        login: Option<&Login>,
        key: &str,
        limit: Duration,
    ) -> Result<Value, Failure> {
        let result = self.send_open(request, login, key, limit).await;
        let Some(login) = login else {
            return result;
        };
        // Some services repeat what they receive.
        let redactor = login.redactor();
        result
            .map(|answer| redactor.value(answer))
            .map_err(|failure| failure.redacted(&redactor))
    }

    async fn send_open(
        &self,
        request: &Request,
        login: Option<&Login>,
        key: &str,
        limit: Duration,
    ) -> Result<Value, Failure> {
        let mut headers = headers(&request.headers)?;
        let body = match &request.body {
            None => None,
            Some(body) => {
                let (text, kind) = match body {
                    Value::String(text) if serde_json::from_str::<Value>(text).is_ok() => {
                        (text.clone(), "application/json")
                    }
                    Value::String(text) => (text.clone(), "text/plain; charset=utf-8"),
                    other => (other.to_string(), "application/json"),
                };
                headers
                    .entry(CONTENT_TYPE)
                    .or_insert(HeaderValue::from_static(kind));
                Some(text)
            }
        };
        if !request.method.is_idempotent() {
            let value =
                HeaderValue::from_str(key).map_err(|_| Failure::permanent("The step ID is not valid."))?;
            headers
                .entry(HeaderName::from_static("idempotency-key"))
                .or_insert(value);
        }
        let response = self
            .open(request.method, &request.url, login, headers, body, limit)
            .await?;
        receive(response, limit).await
    }

    /// Sends a request with all checks and returns as soon as the answer begins. The answer can repeat the
    /// secret of the login, so the caller must redact it.
    pub async fn open(
        &self,
        method: Method,
        address: &str,
        login: Option<&Login>,
        mut headers: HeaderMap,
        body: Option<String>,
        limit: Duration,
    ) -> Result<Response, Failure> {
        let mut url = self.check_address(address)?;
        if let Some(login) = login {
            if url.scheme() == "http" && !self.allowed.contains(url.host_str().unwrap_or_default()) {
                let message = "A credential is only sent to an address with https, so that nobody on the way can read it.";
                return Err(Failure::permanent(message));
            }
            login.apply(&mut url, &mut headers)?;
        }
        let client = match method {
            // A redirect could carry the secret to another port or service of the host.
            Method::Get | Method::Head if login.is_none() => &self.following,
            _ => &self.plain,
        };
        let method = method.name().parse().expect("a known method");
        let mut call = client.request(method, url).headers(headers).timeout(limit);
        if let Some(body) = body {
            call = call.body(body);
        }
        call.send()
            .await
            .map_err(|err| failure(&err, Delivery::Unknown, limit))
    }

    pub fn check_address(&self, text: &str) -> Result<Url, Failure> {
        let url =
            Url::parse(text).map_err(|e| Failure::permanent(format!("The address is not valid: {e}.")))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Failure::permanent(
                "The address must start with http:// or https://.",
            ));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Failure::permanent(
                "The address must not contain a user name or password.",
            ));
        }
        let host = url.host_str().unwrap_or_default();
        // Names are checked in the resolver, after the lookup.
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
        if ip.is_ok_and(|ip| !is_public(ip)) && !self.allowed.contains(host) {
            return Err(Failure::permanent(format!("{}.", Blocked(host.to_owned()))));
        }
        Ok(url)
    }
}

fn headers(list: &[(String, String)]) -> Result<HeaderMap, Failure> {
    let mut headers = HeaderMap::new();
    for (name, value) in list {
        let bad = |why: &str| Failure::permanent(format!("The header “{name}” {why}."));
        let key: HeaderName = name.parse().map_err(|_| bad("has a name that is not valid"))?;
        if matches!(
            key.as_str(),
            "host" | "content-length" | "transfer-encoding" | "connection"
        ) {
            return Err(bad("is set by Squidfeet and cannot be changed"));
        }
        // Line breaks are refused here, so a value cannot add further headers.
        let value = value
            .trim()
            .parse()
            .map_err(|_| bad("has a value that is not valid"))?;
        headers.append(key, value);
    }
    Ok(headers)
}

/// Describes the failure without the address, whose query may hold a key.
pub fn failure(err: &reqwest::Error, sent: Delivery, limit: Duration) -> Failure {
    let mut cause: &dyn Error = err;
    while let Some(next) = cause.source() {
        cause = next;
        if cause.is::<Blocked>() {
            return Failure::permanent(format!("{cause}."));
        }
    }
    let (message, delivery) = if err.is_connect() {
        (format!("Cannot connect: {cause}."), Delivery::NotSent)
    } else if err.is_timeout() {
        (
            format!("No complete answer within {} seconds.", limit.as_secs()),
            sent,
        )
    } else {
        (format!("The connection failed: {cause}."), sent)
    };
    Failure {
        delivery,
        permanent: false,
        ..Failure::permanent(message)
    }
}

/// The seconds that the service asks to wait.
pub fn retry_after(headers: &HeaderMap) -> Option<u64> {
    headers.get(RETRY_AFTER)?.to_str().ok()?.trim().parse().ok()
}

async fn receive(mut response: Response, limit: Duration) -> Result<Value, Failure> {
    let status = response.status();
    let answered = Delivery::Answered(status);
    let retry_after = retry_after(response.headers());
    let location = response
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let kind = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mut headers = Map::new();
    for (name, value) in response.headers() {
        // A cookie is a login. It has no place in the stored data of a run.
        if let (Ok(value), true) = (value.to_str(), name != SET_COOKIE) {
            headers.insert(name.to_string(), value.into());
        }
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| failure(&err, answered, limit))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_OUTPUT_BYTES {
            let message = format!("The answer is larger than {} MB.", MAX_OUTPUT_BYTES / 1_000_000);
            return Err(Failure {
                delivery: answered,
                ..Failure::permanent(message)
            });
        }
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(Failure {
            delivery: answered,
            ..Failure::permanent("The answer is not text.")
        });
    };
    let media = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let body: Value = if media == "application/json" || media.ends_with("+json") {
        serde_json::from_str(&text).unwrap_or_else(|_| text.clone().into())
    } else {
        text.clone().into()
    };
    let answer = json!({ "status": status.as_u16(), "headers": headers, "body": body });
    if status.is_success() {
        if let Err(problem) = check_storable(&answer) {
            return Err(Failure {
                delivery: answered,
                ..Failure::permanent(problem)
            });
        }
        return Ok(answer);
    }
    let mut message = format!("The server answered {status}");
    if status.is_redirection() {
        let target = location
            .as_deref()
            .and_then(|l| l.split('?').next())
            .unwrap_or("another address");
        message += &format!(" and points to {target}. Enter that address if you trust it");
    } else if !text.trim().is_empty() {
        message += &format!(": {}", text.trim().chars().take(300).collect::<String>());
    }
    Err(Failure {
        message,
        delivery: answered,
        permanent: false,
        retry_after,
        response: answer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(url: &str) -> Request {
        Request {
            method: Method::Get,
            url: url.into(),
            headers: vec![],
            body: None,
            repeatable: true,
            credential: None,
        }
    }

    /// Uses the internet, so it runs only with `--include-ignored`, as on GitHub.
    #[tokio::test]
    #[ignore = "uses the internet"]
    async fn a_real_certificate_is_accepted() {
        let http = Http::new("").unwrap();
        let answer = http
            .send(
                &request("https://example.com/"),
                None,
                "key",
                Duration::from_secs(20),
            )
            .await
            .unwrap();
        assert_eq!(answer["status"], 200);
    }

    #[tokio::test]
    async fn private_addresses_are_refused() {
        let http = Http::new("").unwrap();
        for url in [
            "http://127.0.0.1/",
            "http://localhost/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://0177.0.0.1/",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:a9fe:a9fe]/",
            "http://0.0.0.0/",
            "http://10.1.2.3/",
            "http://172.31.0.1/",
            "http://192.168.1.1/",
            "http://100.64.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[fd00::1]/",
            "http://[fe80::1]/",
            "http://[64:ff9b::7f00:1]/",
            "http://[2002:7f00:1::]/",
            "http://255.255.255.255/",
        ] {
            let failure = http
                .send(&request(url), None, "key", Duration::from_secs(2))
                .await
                .unwrap_err();
            assert!(
                failure.message.contains("private network"),
                "{url}: {}",
                failure.message
            );
            assert!(!failure.can_retry(true));
        }
        for url in [
            "file:///etc/passwd",
            "ftp://example.com/",
            "http://user:pass@example.com/",
            "example.com",
            "",
        ] {
            let failure = http
                .send(&request(url), None, "key", Duration::from_secs(2))
                .await
                .unwrap_err();
            assert_eq!(failure.delivery, Delivery::NotSent, "{url}");
        }
        assert!(is_public("1.1.1.1".parse().unwrap()) && is_public("2606:4700::1111".parse().unwrap()));
    }

    #[test]
    fn a_request_is_only_repeated_when_that_is_safe() {
        let failed = |delivery| Failure {
            delivery,
            permanent: false,
            ..Failure::permanent("")
        };
        for (delivery, repeatable, once) in [
            (Delivery::NotSent, true, true),
            (Delivery::Unknown, true, false),
            (Delivery::Answered(StatusCode::TOO_MANY_REQUESTS), true, true),
            (Delivery::Answered(StatusCode::SERVICE_UNAVAILABLE), true, true),
            (Delivery::Answered(StatusCode::INTERNAL_SERVER_ERROR), true, false),
            (Delivery::Answered(StatusCode::NOT_FOUND), false, false),
        ] {
            assert_eq!(failed(delivery).can_retry(true), repeatable, "{delivery:?}");
            assert_eq!(failed(delivery).can_retry(false), once, "{delivery:?}");
        }
    }
}
