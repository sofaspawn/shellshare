mod tracker;

use std::net::{TcpListener, TcpStream};
use std::io::{self, Read, Write};
use std::thread;
use std::fs::{self, File};
use std::env;
//use std::thread;

fn start_file_server(port: &str) {
    let listener = TcpListener::bind(format!("127.0.0.1:{}", port)).unwrap();
    println!("Peer file server listening on {}", port);

    for stream in listener.incoming() {
        if let Ok(mut stream) = stream {
            thread::spawn(move || {
                let mut buffer = [0; 512];
                if let Ok(size) = stream.read(&mut buffer) {
                    let msg = String::from_utf8_lossy(&buffer[..size]);
                    let parts: Vec<&str> = msg.trim().split('|').collect();
                    if parts[0] == "GET" {
                        let filename = parts[1];
                        let path = format!("files/{}", filename);
                        match fs::read(&path) {
                            Ok(data) => {
                                stream.write_all(&data).unwrap();
                            }
                            Err(_) => {
                                stream.write_all(b"ERROR").unwrap();
                            }
                        }
                    }
                }
            });
        }
    }
}

fn register_with_tracker(peer_addr: &str, tracker_addr: &str) {
    let files = fs::read_dir("files").unwrap();
    let mut file_list = Vec::new();

    for entry in files {
        if let Ok(entry) = entry {
            if let Some(name) = entry.file_name().to_str() {
                file_list.push(name.to_string());
            }
        }
    }

    let msg = format!("REGISTER|{}|{}", peer_addr, file_list.join(","));
    if let Ok(mut stream) = TcpStream::connect(tracker_addr) {
        stream.write_all(msg.as_bytes()).unwrap();
        let mut buf = [0; 512];
        stream.read(&mut buf).unwrap();
        println!("Registered with tracker");
    } else {
        println!("Failed to connect to tracker");
    }
}

fn query_tracker_and_download(filename: &str, tracker_addr: &str) {
    let query = format!("QUERY|{}", filename);
    if let Ok(mut tracker_stream) = TcpStream::connect(tracker_addr) {
        tracker_stream.write_all(query.as_bytes()).unwrap();

        let mut buf = [0; 512];
        let size = tracker_stream.read(&mut buf).unwrap();
        let response = String::from_utf8_lossy(&buf[..size]);

        if response == "NOT_FOUND" {
            println!("File not found in network.");
            return;
        }

        let peers: Vec<&str> = response.split(',').collect();
        for peer in peers {
            if let Ok(mut peer_stream) = TcpStream::connect(peer) {
                let request = format!("GET|{}", filename);
                peer_stream.write_all(request.as_bytes()).unwrap();

                let mut file_buf = Vec::new();
                peer_stream.read_to_end(&mut file_buf).unwrap();

                if file_buf == b"ERROR" {
                    println!("Peer failed to send file.");
                    continue;
                }

                fs::write(format!("downloads/{}", filename), &file_buf).unwrap();
                println!("Downloaded {} from {}", filename, peer);
                return;
            }
        }

        println!("Failed to download from all peers.");
    }
}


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
    enable_raw_mode().unwrap();
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).unwrap();

    println!("\x1b[2J\x1b[1;1H"); // Clear screen
    println!("📡 Welcome to P2P File Sharing");
    println!("-----------------------------");
    println!("1. Start Tracker");
    println!("2. Start Peer");
    println!("q. Quit");

    let mut mode = None;

    loop {
        if event::poll(std::time::Duration::from_millis(100)).unwrap() {
            if let Event::Key(key) = event::read().unwrap() {
                match key.code {
                    KeyCode::Char('1') => {
                        mode = Some("tracker");
                        break;
                    }
                    KeyCode::Char('2') => {
                        mode = Some("peer");
                        break;
                    }
                    KeyCode::Char('q') => {
                        disable_raw_mode().unwrap();
                        execute!(stdout, LeaveAlternateScreen).unwrap();
                        return;
                    }
                    _ => {}
                }
            }
        }
    }

    disable_raw_mode().unwrap();
    execute!(stdout, LeaveAlternateScreen).unwrap();

    match mode {
        Some("tracker") => {
            print!("Enter port to start tracker on: ");
            io::stdout().flush().unwrap();
            let mut port = String::new();
            io::stdin().read_line(&mut port).unwrap();
            let port = port.trim().to_string();

            tracker::start_tracker(&port);
        }
        Some("peer") => {
            print!("Enter port for this peer: ");
            io::stdout().flush().unwrap();
            let mut port = String::new();
            io::stdin().read_line(&mut port).unwrap();
            let port = port.trim().to_string();

            print!("Enter tracker address (e.g. 127.0.0.1:9000): ");
            io::stdout().flush().unwrap();
            let mut tracker_addr = String::new();
            io::stdin().read_line(&mut tracker_addr).unwrap();
            let tracker_addr = tracker_addr.trim().to_string();

            let peer_addr = format!("127.0.0.1:{}", port);

            // Start peer server in background
            let port_clone = port.clone();
            thread::spawn(move || {
                start_file_server(&port_clone);
            });

            // wait a bit so file server is ready
            thread::sleep(std::time::Duration::from_millis(500));

            // register with tracker
            register_with_tracker(&peer_addr, &tracker_addr);

            // now run TUI for peer interaction
            tui_peer(&tracker_addr);
        }
        _ => {}
    }
}


use crossterm::{
    event::{self, Event, KeyCode},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};

fn tui_peer(tracker_addr: &str) {
    enable_raw_mode().unwrap();
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).unwrap();

    println!("\x1b[2J\x1b[1;1H"); // Clear screen
    println!("📡 P2P File Sharing (TUI Mode)");
    println!();
    println!("Press 'd' to download a file");
    println!("Press 'q' to quit");

    loop {
        if event::poll(std::time::Duration::from_millis(100)).unwrap() {
            if let Event::Key(key) = event::read().unwrap() {
                match key.code {
                    KeyCode::Char('q') => break,
                    KeyCode::Char('d') => {
                        disable_raw_mode().unwrap();
                        execute!(stdout, LeaveAlternateScreen).unwrap();
                        println!();
                        print!("Enter filename to download: ");
                        io::stdout().flush().unwrap();
                        let mut input = String::new();
                        io::stdin().read_line(&mut input).unwrap();
                        let filename = input.trim();
                        query_tracker_and_download(filename, tracker_addr);

                        // Re-enable TUI
                        enable_raw_mode().unwrap();
                        execute!(stdout, EnterAlternateScreen).unwrap();
                        println!("\x1b[2J\x1b[1;1H");
                        println!("📡 P2P File Sharing (TUI Mode)");
                        println!();
                        println!("Press 'd' to download a file");
                        println!("Press 'q' to quit");
                    }
                    _ => {}
                }
            }
        }
    }

    disable_raw_mode().unwrap();
    execute!(stdout, LeaveAlternateScreen).unwrap();
}


