mod tracker;

use std::net::{TcpListener, TcpStream};
use std::io::{Read, Write};
use std::thread;
use std::fs::File;
use std::env;

fn handle_client(mut stream: TcpStream) {
    let mut buffer = [0; 512];
    match stream.read(&mut buffer) {
        Ok(size) => {
            let request = String::from_utf8_lossy(&buffer[..size]);
            println!("Received: {}", request);

            if request.starts_with("GET ") {
                let filename = request.trim_start_matches("GET ").trim();
                if let Ok(mut file) = File::open(filename) {
                    let mut file_buffer = Vec::new();
                    file.read_to_end(&mut file_buffer).unwrap();
                    stream.write_all(&file_buffer).unwrap();
                } else {
                    stream.write_all(b"File not found").unwrap();
                }
            }
        },
        Err(e) => eprintln!("Failed to read from stream: {}", e),
    }
}

fn start_server(port: &str) {
    let listener = TcpListener::bind(format!("127.0.0.1:{}", port)).unwrap();
    println!("Server listening on port {}", port);

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                thread::spawn(|| {
                    handle_client(stream);
                });
            },
            Err(e) => eprintln!("Connection failed: {}", e),
        }
    }
}

fn start_client(addr: &str, filename: &str) {
    match TcpStream::connect(addr) {
        Ok(mut stream) => {
            let request = format!("GET {}", filename);
            stream.write_all(request.as_bytes()).unwrap();

            let mut buffer = Vec::new();
            stream.read_to_end(&mut buffer).unwrap();

            let mut out_file = File::create(format!("downloaded_{}", filename)).unwrap();
            out_file.write_all(&buffer).unwrap();

            println!("File downloaded as downloaded_{}", filename);
        },
        Err(e) => eprintln!("Failed to connect: {}", e),
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() >= 2 && args[1] == "tracker" && args.len() == 3 {
        tracker::start_tracker(&args[2]);
    } else if args.len() >= 4 && args[1] == "peer" {
        let port = &args[2];
        let tracker_addr = &args[3];

        // Start peer logic here
        // e.g., run server, register, etc.
    } else {
        println!("Usage:");
        println!("Run tracker: cargo run -- tracker <port>");
        println!("Run peer: cargo run -- peer <port> <tracker_addr>");
    }
}

