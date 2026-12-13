//! Run in isolation with `cargo test -p bt-engine --lib udp::stress -- --ignored --nocapture`.
//! Set BT_UDP_SECONDS for duration and BT_UDP_PER_MS for rate (zero runs unpaced).
//! BT_UDP_BUFFER sets the number of unread datagrams. Omit it to test the default.
//! The PID and endpoint allow independent RSS and kernel queue sampling.
use super::*;

#[tokio::test(flavor = "local")]
#[ignore = "sustained loopback traffic, run separately for memory measurements"]
async fn continuous_stream_without_receives() {
    let seconds: u64 = std::env::var("BT_UDP_SECONDS").map_or(60, |v| v.parse().unwrap());
    let per_ms: u64 = std::env::var("BT_UDP_PER_MS").map_or(20, |v| v.parse().unwrap());
    let capacity = std::env::var("BT_UDP_BUFFER")
        .ok()
        .map(|value| value.parse::<usize>().unwrap());
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut op: Operation = serde_json::from_value(serde_json::json!({
        "socketId": "stream", "host": "127.0.0.1", "port": peer.local_addr().unwrap().port(),
        "waitForResponse": false, "receiveBufferSize": capacity
    }))
    .unwrap();
    op.payload = Some(b"open".to_vec());
    let capacity = capacity.unwrap_or(1);
    let sockets = Sockets::default();
    sockets
        .exchange(&op, &mut Transfer::default(), false)
        .await
        .unwrap();
    let (_, client) = peer.recv_from(&mut [0; 4]).unwrap();
    peer.connect(client).unwrap();
    let slot = sockets.0.borrow()["stream"].clone();
    let reader = slot.listening.borrow().as_ref().unwrap().dispatch.clone();
    println!(
        "pid={} client={client} peer={} seconds={seconds} per_ms={per_ms} capacity={capacity}",
        std::process::id(),
        peer.local_addr().unwrap()
    );

    // Pace independently of the reader so a stalled worker cannot slow down the sender.
    let sender = std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let mut packet = [0u8; 1024];
        let mut sent = 0u64;
        while start.elapsed() < Duration::from_secs(seconds) {
            sent += 1;
            packet[..8].copy_from_slice(&sent.to_be_bytes());
            assert_eq!(peer.send(&packet).unwrap(), packet.len());
            if per_ms > 0 && sent.is_multiple_of(per_ms) {
                std::thread::sleep(
                    Duration::from_millis(sent / per_ms).saturating_sub(start.elapsed()),
                );
            }
        }
        sent
    });

    let mut previous = 0;
    for second in 1..=seconds {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let count = reader.received();
        let last = reader.latest().unwrap();
        let sequence = u64::from_be_bytes(last[..8].try_into().unwrap());
        let buffered = reader.buffered();
        assert_eq!(buffered, capacity.min(count as usize));
        println!("second={second} drained={count} latest={sequence} buffered={buffered}");
        assert!(!reader.is_closed());
        assert!(count > previous, "reader stopped draining");
        previous = count;
    }
    let sent = sender.join().unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let drained = reader.received();
    let buffered = reader.buffered();
    assert_eq!(buffered, capacity.min(drained as usize));
    println!(
        "sent={sent} drained={drained} lost={} buffered={buffered}",
        sent - drained
    );
    let connection = slot.connected.borrow().clone().unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(20), connection.socket.peek(&mut [0]))
            .await
            .is_err(),
        "kernel receive queue did not drain"
    );
}
