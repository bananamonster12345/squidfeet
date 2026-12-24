use std::sync::LazyLock;

use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use tokio::{sync::Semaphore, task::spawn_blocking};

use crate::error::{AppError, Result};

/// Each hash uses 19 MiB and a full core for some milliseconds. The limit keeps a flood of
/// sign-ins from exhausting the machine.
static SLOTS: Semaphore = Semaphore::const_new(4);

/// The OWASP minimum for Argon2id.
static ARGON2: LazyLock<Argon2<'static>> = LazyLock::new(|| {
    let params = Params::new(19456, 2, 1, None).expect("the parameters are valid constants");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
});

/// Verified when the user does not exist, so both cases take similar time.
static DECOY: LazyLock<String> = LazyLock::new(|| {
    let hash = ARGON2
        .hash_password(&rand::random::<[u8; 16]>())
        .expect("hashing a fixed-size input works");
    hash.to_string()
});

async fn run<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    let _slot = SLOTS.acquire().await.map_err(AppError::internal)?;
    // Hashing would otherwise block the threads that serve other requests.
    spawn_blocking(work).await.map_err(AppError::internal)
}

pub async fn hash(password: String) -> Result<String> {
    run(move || ARGON2.hash_password(password.as_bytes()).map(|h| h.to_string()))
        .await?
        .map_err(AppError::internal)
}

pub async fn verify(stored: Option<String>, password: String) -> Result<bool> {
    run(move || {
        let known = stored.is_some();
        let stored = stored.unwrap_or_else(|| DECOY.clone());
        let matches = PasswordHash::new(&stored)
            .is_ok_and(|hash| ARGON2.verify_password(password.as_bytes(), &hash).is_ok());
        known && matches
    })
    .await
}
