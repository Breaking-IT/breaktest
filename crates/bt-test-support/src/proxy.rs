use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A minimal forward proxy on a free loopback port: with `CONNECT` it opens a tunnel, with an
/// absolute-form request it passes the request on unchanged. It counts what it served and runs
/// until the test process ends.
pub struct ForwardProxy {
    port: u16,
    served: Arc<AtomicUsize>,
}

#[derive(Clone, Default)]
struct Settings {
    basic_authorization: Option<String>,
    stall: Option<String>,
}

impl ForwardProxy {
    /// A proxy that serves everyone.
    pub fn start() -> Self {
        Self::spawn(Settings::default())
    }

    /// A proxy with conditions. It answers `407` unless the request carries
    /// `Proxy-Authorization: Basic <token>` (`token` is the Base64 of `user:password`; compared
    /// ignoring case). It never answers a `CONNECT` to the `stall` authority (for example
    /// `stall.invalid:443`) until the client gives up, for at most four seconds.
    pub fn start_with(basic_authorization: Option<&str>, stall: Option<&str>) -> Self {
        Self::spawn(Settings {
            basic_authorization: basic_authorization.map(str::to_owned),
            stall: stall.map(str::to_owned),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:port`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// How many requests (tunnels included) were passed on so far.
    pub fn served(&self) -> usize {
        self.served.load(Ordering::Relaxed)
    }

    fn spawn(settings: Settings) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = Arc::new(AtomicUsize::new(0));
        let counter = served.clone();
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let (settings, counter) = (settings.clone(), counter.clone());
                std::thread::spawn(move || handle(client, &settings, &counter));
            }
        });
        Self { port, served }
    }
}

fn handle(mut client: TcpStream, settings: &Settings, counter: &AtomicUsize) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    if let Some(token) = &settings.basic_authorization
        && !text.to_ascii_lowercase().contains(&format!(
            "proxy-authorization: basic {}",
            token.to_ascii_lowercase()
        ))
    {
        let _ = client
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\ncontent-length: 0\r\n\r\n");
        return;
    }
    let first = text.lines().next().unwrap_or("");
    let target = first.split(' ').nth(1).unwrap_or("");
    let tunnel = first.starts_with("CONNECT ");
    if tunnel && settings.stall.as_deref() == Some(target) {
        counter.fetch_add(1, Ordering::Relaxed);
        client
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let _ = client.read(&mut byte);
        return;
    }
    let authority = if tunnel {
        target.to_owned()
    } else {
        target
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("")
            .to_owned()
    };
    // The proxy resolves the name itself, as a real one does.
    let Ok(mut server) = TcpStream::connect(authority.replace("localhost", "127.0.0.1")) else {
        return;
    };
    counter.fetch_add(1, Ordering::Relaxed);
    if tunnel {
        let _ = client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
    } else {
        let _ = server.write_all(&head);
    }
    let (mut client_read, mut server_write) =
        (client.try_clone().unwrap(), server.try_clone().unwrap());
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut client_read, &mut server_write);
    });
    let _ = std::io::copy(&mut server, &mut client);
}
