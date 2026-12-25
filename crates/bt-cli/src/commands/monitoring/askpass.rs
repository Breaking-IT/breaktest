//! OpenSSH invokes bt as its askpass helper. Only a one-use capability is
//! inherited by ssh. The password stays out of argv, environment and files.
use super::{Arc, AtomicBool, Duration, Ordering, Result};
use std::io::{Read, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CHANNEL: &str = "BT_MONITOR_ASKPASS";
const HOST: std::net::Ipv4Addr = std::net::Ipv4Addr::LOCALHOST;

pub(crate) fn helper() -> Option<std::process::ExitCode> {
    let channel = std::env::var_os(CHANNEL)?;
    let exchange = || -> Option<()> {
        let (port, nonce) = channel.to_str()?.split_once(':')?;
        let timeout = Duration::from_secs(3);
        let mut stream = std::net::TcpStream::connect_timeout(
            &(HOST, port.parse::<u16>().ok()?).into(),
            timeout,
        )
        .ok()?;
        stream.set_read_timeout(Some(timeout)).ok()?;
        stream.write_all(nonce.as_bytes()).ok()?;
        let mut response = Vec::new();
        stream.take(65537).read_to_end(&mut response).ok()?;
        if response.is_empty() || response.len() > 65536 {
            return None;
        }
        std::io::stdout().write_all(&response).ok()
    };
    Some(if exchange().is_some() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    })
}

/// Sets `sent` once ssh asks for the password, so a failure before that point
/// is known not to count as a login attempt.
pub(super) async fn prepare(
    cmd: &mut tokio::process::Command,
    password: &str,
    sent: Arc<AtomicBool>,
) -> Result<()> {
    if password.is_empty() || password.len() > 65536 || password.contains(['\n', '\r', '\0']) {
        return Err("Invalid SSH password");
    }
    let failure = "Cannot initialize SSH password helper";
    let listener = tokio::net::TcpListener::bind((HOST, 0))
        .await
        .map_err(|_| failure)?;
    let port = listener.local_addr().map_err(|_| failure)?.port();
    let mut random = [0; 32];
    getrandom::fill(&mut random).map_err(|_| failure)?;
    let nonce = hex::encode(random);
    cmd.env("SSH_ASKPASS", std::env::current_exe().map_err(|_| failure)?)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env(CHANNEL, format!("{port}:{nonce}"));
    // The per-poll runtime drops the listener on timeout or early SSH failure.
    let password = password.to_owned();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut proof = [0; 64];
            if stream.read_exact(&mut proof).await.is_ok() && proof == nonce.as_bytes() {
                sent.store(true, Ordering::Release);
                let _ = stream.write_all(password.as_bytes()).await;
            }
        }
    });
    Ok(())
}
