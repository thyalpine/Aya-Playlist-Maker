use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub type Clients = Arc<Mutex<Vec<TcpStream>>>;

/// Starts a tiny HTTP server on localhost. Anyone who connects gets the live stream.
pub fn start(port: u16) -> Result<Clients, String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| {
        format!("Could not open port {port} (is another APM stream already running?): {e}")
    })?;
    let clients: Clients = Arc::new(Mutex::new(Vec::new()));
    let list = clients.clone();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let mut s = match conn {
                Ok(s) => s,
                Err(_) => continue,
            };
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf); // ignore the request contents
            let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
            let head = "HTTP/1.0 200 OK\r\nContent-Type: video/mp2t\r\nCache-Control: no-cache\r\n\r\n";
            if s.write_all(head.as_bytes()).is_ok() {
                list.lock().unwrap().push(s);
            }
        }
    });
    Ok(clients)
}

/// Sends a chunk of the stream to every connected player, dropping any that left.
pub fn broadcast(clients: &Clients, data: &[u8]) {
    let mut list = clients.lock().unwrap();
    list.retain_mut(|c| c.write_all(data).is_ok());
}
