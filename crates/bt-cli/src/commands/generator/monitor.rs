//! One short-lived, authenticated, controller-initiated assignment per poll.
//! No credentials, worker packages or session state are cached across assignments.
use super::*;
use crate::commands::monitoring::{
    Credentials, Failure, NO_REASON, NO_RESULT, Target, collect, poll_local,
};
use std::sync::atomic::{AtomicBool, Ordering};

// Show the collector's reason on one short line.
fn reason(reply: &Packet) -> Option<Failure> {
    let text: String = reply.meta["error"]
        .as_str()?
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(200)
        .collect();
    (!text.trim().is_empty()).then(|| text.into())
}

pub(crate) fn monitor_poll<T: serde::de::DeserializeOwned>(
    peer: &Value,
    id: &str,
    t: &Target,
    c: &Credentials,
    discover: bool,
) -> std::result::Result<T, Failure> {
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
    // Until the assignment is sent, no credential has been used.
    let sent = AtomicBool::new(false);
    let lost = |before: &'static str| {
        Failure::from(if sent.load(Ordering::Relaxed) {
            NO_RESULT
        } else {
            before
        })
    };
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
                            return Err("Collector identity or capability mismatch".into());
                        }
                        let tx = link.take().ok_or("Unexpected collector handshake")?;
                        sent.store(true, Ordering::Relaxed);
                        tx.send(Packet {
                            meta: json!({"type":"monitorPoll","request":request,"discover":discover}),
                            data: serde_json::to_vec(&(t, c))
                                .map_err(|_| "Invalid monitoring assignment")?
                                .into(),
                        })
                        .await
                        .map_err(|_| NO_RESULT)?;
                        // Keep the command channel open until the reply arrives.
                        while let Some(message) = rx.recv().await {
                            match message {
                                Event::Message(_, reply)
                                    if reply.kind() == "monitorResult"
                                        && reply.meta["request"] == request =>
                                {
                                    if reply.data.len() > 8 * 1024 * 1024 {
                                        return Err("Oversized monitoring response".into());
                                    }
                                    if let Some(reason) = reason(&reply) {
                                        return Err(reason);
                                    }
                                    return serde_json::from_slice::<T>(&reply.data)
                                        .map_err(|_| NO_REASON.into());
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
            Err(lost("Monitoring agent unavailable"))
        })
        .await
        .map_err(|_| lost("Monitoring agent timed out"))?
    })
}

pub(super) fn handle(tx: Link, p: Packet, limit: Arc<tokio::sync::Semaphore>) {
    let request = p.meta["request"].clone();
    let reply = move |result: std::result::Result<Vec<u8>, &'static str>| {
        let mut meta = json!({"type":"monitorResult","request":request});
        let data = result.unwrap_or_else(|reason| {
            meta["error"] = json!(reason);
            Vec::new()
        });
        let _ = tx.try_send(Packet {
            meta,
            data: data.into(),
        });
    };
    let Ok(permit) = limit.try_acquire_owned() else {
        return reply(Err("Collector is busy with other polls"));
    };
    if p.data.len() > 131072 {
        return reply(Err("Oversized monitoring assignment"));
    }
    let Ok((target, auth)) = serde_json::from_slice::<(Target, Credentials)>(&p.data) else {
        return reply(Err("Invalid monitoring assignment"));
    };
    let discover = p.meta["discover"] == true;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let encode = |e: serde_json::Result<Vec<u8>>| e.map_err(|_| "Invalid monitoring result");
        reply(if discover {
            collect::discover(&target, &auth).and_then(|v| encode(serde_json::to_vec(&v)))
        } else {
            poll_local(&target, &auth, &AtomicBool::new(false))
                .and_then(|v| encode(serde_json::to_vec(&v)))
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn collector_failures_carry_their_reason() {
        let (tx, mut rx) = mpsc::channel(8);
        let send = |data: Vec<u8>, permits: usize| {
            handle(
                tx.clone(),
                Packet {
                    meta: json!({"type":"monitorPoll","request":"r"}),
                    data: data.into(),
                },
                Arc::new(tokio::sync::Semaphore::new(permits)),
            )
        };
        let target = json!([{"id":"a","source":"ssh","address":"host"},{}]);
        let target = serde_json::to_vec(&target).unwrap();
        for (data, permits, expected) in [
            (target.clone(), 1, "Missing SSH user"),
            (target, 0, "Collector is busy with other polls"),
            (b"{}".to_vec(), 1, "Invalid monitoring assignment"),
        ] {
            send(data, permits);
            let reply = rx.recv().await.unwrap();
            assert_eq!(reply.meta["request"], "r");
            assert_eq!(reason(&reply).unwrap(), expected);
        }
        let old = Packet::from(json!({"type":"monitorResult"}));
        assert!(reason(&old).is_none());
        let noisy = Packet::from(json!({"error":format!("a\n{}", "b".repeat(500))}));
        assert_eq!(reason(&noisy).unwrap().len(), 200);
        assert!(!reason(&noisy).unwrap().contains('\n'));
    }
}
