/// bcrypt is CPU-bound; run it on the blocking pool so it never stalls the
/// async runtime.
pub async fn verify_password(plain: String, hashed: String) -> bool {
    tokio::task::spawn_blocking(move || bcrypt::verify(plain, &hashed).unwrap_or(false))
        .await
        .unwrap_or(false)
}

#[allow(dead_code)]
pub async fn hash_password(plain: String) -> anyhow::Result<String> {
    let hashed = tokio::task::spawn_blocking(move || bcrypt::hash(plain, bcrypt::DEFAULT_COST))
        .await??;
    Ok(hashed)
}
