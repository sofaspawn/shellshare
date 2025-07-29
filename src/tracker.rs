use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

type FileIndex = Arc<Mutex<HashMap<String, Vec<String>>>>;

fn handle_client(mut stream: TcpStream, index: FileIndex) {
    let mut buffer = [0; 512];
    if let Ok(size) = stream.read(&mut buffer) {
        let msg = String::from_utf8_lossy(&buffer[..size]);
        let parts: Vec<&str> = msg.trim().split('|').collect();

        if parts[0] == "REGISTER" {
            let peer = parts[1].to_string();
            let files = parts[2].split(',').map(|s| s.trim().to_string());

            let mut idx = index.lock().unwrap();
            for file in files {
                idx.entry(file).or_default().push(peer.clone());
            }
            stream.write_all(b"OK").unwrap();
        } else if parts[0] == "QUERY" {
            let filename = parts[1].trim();
            let idx = index.lock().unwrap();
            if let Some(peers) = idx.get(filename) {
                let response = peers.join(",");
                stream.write_all(response.as_bytes()).unwrap();
            } else {
                stream.write_all(b"NOT_FOUND").unwrap();
            }
        }
    }
}

pub fn start_tracker(port: &str) {
    let listener = TcpListener::bind(format!("127.0.0.1:{}", port)).unwrap();
    println!("Tracker running on port {}", port);

    let index: FileIndex = Arc::new(Mutex::new(HashMap::new()));

    for stream in listener.incoming() {
        if let Ok(stream) = stream {
            let idx = Arc::clone(&index);
            thread::spawn(move || handle_client(stream, idx));
        }
    }
}
