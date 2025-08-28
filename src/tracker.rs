// tracker.rs
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

type FileIndex = Arc<Mutex<HashMap<String, Vec<String>>>>;

fn handle_client(mut stream: TcpStream, index: FileIndex) {
    let mut buffer = [0; 1024];
    if let Ok(size) = stream.read(&mut buffer) {
        let msg = String::from_utf8_lossy(&buffer[..size]);
        let parts: Vec<&str> = msg.trim().split('|').collect();

        match parts[0] {
            "REGISTER" => {
                if parts.len() < 3 {
                    let _ = stream.write_all(b"INVALID_REGISTER");
                    return;
                }
                let peer = parts[1].to_string();
                let files: Vec<String> = parts[2]
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(|s| s.trim().to_string())
                    .collect();

                let mut idx = index.lock().unwrap();

                // Clean old peer entries before adding fresh ones
                for peers in idx.values_mut() {
                    peers.retain(|p| p != &peer);
                }

                // Insert updated files
                for file in files {
                    let entry = idx.entry(file).or_default();
                    if !entry.contains(&peer) {
                        entry.push(peer.clone());
                    }
                }

                let _ = stream.write_all(b"OK");
            }

            "QUERY" => {
                if parts.len() < 2 {
                    let _ = stream.write_all(b"INVALID_QUERY");
                    return;
                }
                let filename = parts[1].trim();
                let idx = index.lock().unwrap();
                if let Some(peers) = idx.get(filename) {
                    let response = peers.join(",");
                    let _ = stream.write_all(response.as_bytes());
                } else {
                    let _ = stream.write_all(b"NOT_FOUND");
                }
            }

            "LIST" => {
                let idx = index.lock().unwrap();
                if idx.is_empty() {
                    let _ = stream.write_all(b"");
                } else {
                    let files: Vec<String> = idx.keys().cloned().collect();
                    let response = files.join("\n");
                    let _ = stream.write_all(response.as_bytes());
                }
            }

            _ => {
                let _ = stream.write_all(b"UNKNOWN_COMMAND");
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
