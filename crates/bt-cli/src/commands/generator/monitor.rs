//! One short-lived, authenticated, controller-initiated assignment per poll.
//! No credentials, worker packages or session state are cached across assignments.
use super::*;
use crate::commands::monitoring::{Credentials, Target, collect, poll_local};
pub(crate) fn monitor_poll<T: serde::de::DeserializeOwned>(
    peer: &Value,
    id: &str,
    t: &Target,
    c: &Credentials,
    discover: bool,
) -> std::result::Result<T, &'static str> {
    let url = peer["url"]
        .as_str()
        .filter(|s| s.starts_with("wss://"))
        .ok_or("Collector requires verified WSS")?;
    let token = peer["token"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("Missing collector token")?;
    let network = Network {
        monitoring_ca: peer["caPem"].as_str().map(str::to_owned),
        url: url.into(),
        token: token.into(),
        ..Network::default()
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Collector runtime unavailable")?;
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(14), async {
            let (bus, mut rx) = mpsc::channel(8);
            let _connection = transport::connect(network, bus, "monitor".into());
            let mut link = None;
            let request = secret();
            while let Some(event) = rx.recv().await {
                match event {
                    Event::Online(_, tx, ..) => link = Some(tx),
                    Event::Message(_, p) if p.kind() == "hello" => {
                        if p.meta["id"] != id || p.meta["monitoring"] != 1 {
                            return Err("Collector identity or capability mismatch");
                        }
                        let tx = link.take().ok_or("Unexpected collector handshake")?;
                        tx.send(Packet {
                            meta: json!({"type":"monitorPoll","request":request,"discover":discover}),
                            data: serde_json::to_vec(&(t, c))
                                .map_err(|_| "Invalid monitoring assignment")?
                                .into(),
                        })
                        .await
                        .map_err(|_| "Collector disconnected")?;
                        // Keep the command channel open until the reply arrives.
                        while let Some(message) = rx.recv().await {
                            match message {
                                Event::Message(_, reply)
                                    if reply.kind() == "monitorResult"
                                        && reply.meta["request"] == request =>
                                {
                                    if reply.data.len() > 8 * 1024 * 1024 {
                                        return Err("Oversized monitoring response");
                                    }
                                    return serde_json::from_slice::<T>(&reply.data)
                                        .map_err(|_| "Remote collection failed");
                                }
                                Event::NetworkError(..) | Event::Offline(_) => break,
                                _ => {}
                            }
                        }
                        break;
                    }
                    Event::NetworkError(..) | Event::Offline(_) => break,
                    _ => {}
                }
            }
            Err("Monitoring agent unavailable")
        })
        .await
        .map_err(|_| "Monitoring agent timed out")?
    })
}

pub(super) fn handle(tx: Link, p: Packet, limit: Arc<tokio::sync::Semaphore>) {
    let Ok(permit) = limit.try_acquire_owned() else {
        return;
    };
    if p.data.len() > 131072 {
        return;
    }
    let Ok((target, auth)) = serde_json::from_slice::<(Target, Credentials)>(&p.data) else {
        return;
    };
    let request = p.meta["request"].clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let rows = if p.meta["discover"] == true {
            collect::discover(&target, &auth)
                .ok()
                .and_then(|v| serde_json::to_vec(&v).ok())
        } else {
            poll_local(&target, &auth)
                .ok()
                .and_then(|v| serde_json::to_vec(&v).ok())
        }
        .unwrap_or_default();
        let _ = tx.try_send(Packet {
            meta: json!({"type":"monitorResult","request":request}),
            data: rows.into(),
        });
    });
}
