//! In-process HTTPS fixtures. These public test certificates are never loaded by production.
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::cell::Cell;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use ureq::tls::{Certificate, RootCerts};

thread_local! {
    static TRUST_FIXTURE: Cell<bool> = const { Cell::new(false) };
}

pub(crate) struct TrustFixture {
    previous: bool,
    _thread_bound: std::marker::PhantomData<std::rc::Rc<()>>,
}

pub(crate) fn trust_loopback_fixture() -> TrustFixture {
    TrustFixture {
        previous: TRUST_FIXTURE.replace(true),
        _thread_bound: std::marker::PhantomData,
    }
}

impl Drop for TrustFixture {
    fn drop(&mut self) {
        TRUST_FIXTURE.set(self.previous);
    }
}

pub(super) fn test_roots() -> Option<RootCerts> {
    TRUST_FIXTURE.get().then(|| {
        RootCerts::new_with_certs(&[Certificate::from_der(include_bytes!(
            "fixture-loopback-ca.der"
        ))])
    })
}

fn server_config() -> Arc<ServerConfig> {
    static CONFIG: OnceLock<Arc<ServerConfig>> = OnceLock::new();
    Arc::clone(CONFIG.get_or_init(|| {
        let cert = CertificateDer::from(include_bytes!("fixture-loopback-cert.der").to_vec());
        let key =
            PrivatePkcs8KeyDer::from(include_bytes!("fixture-loopback-test-key.der").to_vec());
        let config = ServerConfig::builder_with_provider(Arc::new(super::ring_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key.into())
            .unwrap();
        Arc::new(config)
    }))
}

pub(crate) fn fixture_response(status: u16, extra_headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} Fixture\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

pub(crate) fn serve_https(responses: Vec<String>) -> (SocketAddr, JoinHandle<Vec<Vec<u8>>>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let handle = thread::spawn(move || {
        responses
            .into_iter()
            .map(|response| {
                let deadline = Instant::now() + Duration::from_secs(5);
                let socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(cause)
                            if cause.kind() == ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(cause) => panic!("HTTPS fixture accept: {cause}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let session = ServerConnection::new(server_config()).unwrap();
                let mut stream = StreamOwned::new(session, socket);
                let request = read_request(&mut stream);
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
                request
            })
            .collect()
    });
    (address, handle)
}

fn read_request(stream: &mut impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        assert_ne!(read, 0, "fixture client closed before the complete request");
        bytes.extend_from_slice(&buffer[..read]);
        assert!(
            bytes.len() <= 2 * 1024 * 1024,
            "fixture request exceeds its bound"
        );
        let Some(header_end) = bytes.windows(4).position(|line| line == b"\r\n\r\n") else {
            continue;
        };
        let headers = std::str::from_utf8(&bytes[..header_end]).unwrap();
        let body_len: usize = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .unwrap()
            .1
            .trim()
            .parse()
            .unwrap();
        if bytes.len() >= header_end + 4 + body_len {
            return bytes;
        }
    }
}
