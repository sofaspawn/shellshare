//main.rs
mod tracker;

use clap::{Parser, Subcommand};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use colored::*;

// Global flag to track if file server is running
static FILE_SERVER_RUNNING: Mutex<bool> = Mutex::new(false);

/// CLI root
#[derive(Parser)]
#[command(name = "shellshare")]
#[command(about = "CLI application to share files peer-to-peer", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the tracker
    Tracker {
        #[arg(short, long)]
        port: String,
    },

    /// Start or interact with a peer
    Peer {
        #[arg(short, long)]
        port: String,

        #[arg(short, long)]
        tracker: String,

        #[command(subcommand)]
        action: Option<PeerAction>,
    },
}

#[derive(Subcommand)]
enum PeerAction {
    /// Upload a file to the network
    Upload { file_path: String },
    /// Download a file from the network
    Download { file_name: String },
    /// List available files
    List,
}

/// Check if a port is already in use
fn is_port_in_use(port: &str) -> bool {
    TcpStream::connect(format!("127.0.0.1:{}", port)).is_ok()
}

/// Starts the peer file server
fn start_file_server(port: &str) {
    // Check if already running
    {
        let mut running = FILE_SERVER_RUNNING.lock().unwrap();
        if *running {
            return;
        }
        *running = true;
    }

    let listener = match TcpListener::bind(format!("127.0.0.1:{}", port)) {
        Ok(listener) => listener,
        Err(e) => {
            println!("Failed to bind to port {}: {}", port, e);
            let mut running = FILE_SERVER_RUNNING.lock().unwrap();
            *running = false;
            return;
        }
    };
    
    println!("Peer file server listening on {}", port);

    for stream in listener.incoming() {
        if let Ok(stream) = stream {
            thread::spawn(move || {
                let mut stream = stream;
                let mut buffer = [0; 1024]; // Increased buffer size
                match stream.read(&mut buffer) {
                    Ok(size) if size > 0 => {
                        let msg = String::from_utf8_lossy(&buffer[..size]);
                        println!("Received request: '{}'", msg.trim());
                        
                        let parts: Vec<&str> = msg.trim().split('|').collect();
                        println!("Request parts: {:?}", parts);
                        
                        if parts.len() >= 2 && parts[0] == "GET" {
                            let filename = parts[1].trim();
                            let path = format!("files/{}", filename);
                            
                            println!("Attempting to serve file: {} from path: {}", filename, path);
                            
                            // Check if file exists first
                            if !Path::new(&path).exists() {
                                println!("File does not exist at path: {}", path);
                                
                                // List files in the directory for debugging
                                match fs::read_dir("files") {
                                    Ok(entries) => {
                                        println!("Available files in 'files' directory:");
                                        for entry in entries.flatten() {
                                            if let Some(name) = entry.file_name().to_str() {
                                                println!("  - {}", name);
                                            }
                                        }
                                    }
                                    Err(e) => println!("Could not read files directory: {}", e),
                                }
                                
                                let _ = stream.write_all(b"ERROR: File not found");
                                return;
                            }
                            
                            match fs::read(&path) {
                                Ok(data) => {
                                    println!("Successfully read file {} ({} bytes)", filename, data.len());
                                    match stream.write_all(&data) {
                                        Ok(_) => println!("File {} sent successfully ({} bytes)", filename, data.len()),
                                        Err(e) => println!("Error sending file {}: {}", filename, e),
                                    }
                                }
                                Err(e) => {
                                    println!("Error reading file {}: {}", filename, e);
                                    let _ = stream.write_all(b"ERROR: Could not read file");
                                }
                            }
                        } else {
                            println!("Invalid request format. Expected 'GET|filename', got: '{}'", msg.trim());
                            let _ = stream.write_all(b"ERROR: Invalid request format");
                        }
                    }
                    Ok(_) => {
                        println!("Received empty request");
                    }
                    Err(e) => {
                        println!("Error reading from stream: {}", e);
                    }
                }
            });
        }
    }
}

/// Ensure file server is running and wait for it to be ready
fn ensure_file_server_running(port: &str) {
    let running = {
        let guard = FILE_SERVER_RUNNING.lock().unwrap();
        *guard
    };

    if !running {
        let port_clone = port.to_string();
        thread::spawn(move || start_file_server(&port_clone));
        
        // Wait for server to be ready
        let mut attempts = 0;
        while !is_port_in_use(port) && attempts < 50 {
            thread::sleep(Duration::from_millis(100));
            attempts += 1;
        }
        
        if attempts >= 50 {
            println!("Warning: File server may not have started properly");
        } else {
            println!("File server is ready on port {}", port);
        }
    }
}

/// Registers this peer and its files with the tracker
fn register_with_tracker(peer_addr: &str, tracker_addr: &str) {
    fs::create_dir_all("files").unwrap();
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
    println!("Registering with tracker: {}", msg);
    
    if let Ok(mut stream) = TcpStream::connect(tracker_addr) {
        let _ = stream.write_all(msg.as_bytes());
        let mut buf = [0; 512];
        let _ = stream.read(&mut buf);
        println!("Registered with tracker successfully");
    } else {
        println!("Failed to connect to tracker at {}", tracker_addr);
    }
}

/// Asks tracker for list of files
fn list_files_from_tracker(tracker_addr: &str) {
    if let Ok(mut tracker_stream) = TcpStream::connect(tracker_addr) {
        if tracker_stream.write_all(b"LIST").is_err() {
            println!("Failed to send LIST command to tracker.");
            return;
        }

        let mut buf = [0; 4096];
        let size = tracker_stream.read(&mut buf).unwrap_or(0);
        let response = String::from_utf8_lossy(&buf[..size]);

        if response.trim().is_empty() {
            println!("No files available on the network.");
        } else {
            println!("Available files on network:\n{}", response);
        }
    } else {
        println!("Failed to connect to tracker.");
    }
}

/// Downloads file from tracker and peers
fn query_tracker_and_download(filename: &str, tracker_addr: &str) {
    let query = format!("QUERY|{}", filename);
    println!("Querying tracker for file: {}", filename);
    
    if let Ok(mut tracker_stream) = TcpStream::connect(tracker_addr) {
        let _ = tracker_stream.write_all(query.as_bytes());

        let mut buf = [0; 1024];
        let size = tracker_stream.read(&mut buf).unwrap_or(0);
        let response = String::from_utf8_lossy(&buf[..size]);

        println!("Tracker response: '{}'", response.trim());

        if response.trim() == "NOT_FOUND" {
            println!("File not found in network.");
            return;
        }

        let peers: Vec<&str> = response.trim().split(',').collect();
        println!("Found {} peer(s) with file: {:?}", peers.len(), peers);
        
        for peer in peers {
            println!("Trying to download from peer: {}", peer);
            
            match TcpStream::connect(peer) {
                Ok(mut peer_stream) => {
                    let request = format!("GET|{}", filename);
                    println!("Sending request: '{}'", request);
                    
                    match peer_stream.write_all(request.as_bytes()) {
                        Ok(_) => {
                            println!("Request sent successfully");
                            
                            let mut file_buf = Vec::new();
                            match peer_stream.read_to_end(&mut file_buf) {
                                Ok(bytes_read) => {
                                    println!("Received {} bytes from peer", bytes_read);
                                    
                                    // Check if response is an error message
                                    let response_str = String::from_utf8_lossy(&file_buf);
                                    if response_str.starts_with("ERROR") {
                                        println!("Peer returned error: {}", response_str);
                                        continue;
                                    }
                                    
                                    if bytes_read > 0 && file_buf != b"ERROR" {
                                        fs::create_dir_all("downloads").unwrap();
                                        match fs::write(format!("downloads/{}", filename), &file_buf) {
                                            Ok(_) => {
                                                println!("Successfully downloaded {} ({} bytes) from {}", 
                                                    filename, bytes_read, peer);
                                                return;
                                            }
                                            Err(e) => {
                                                println!("Error writing file: {}", e);
                                            }
                                        }
                                    } else {
                                        println!("Peer {} returned empty response", peer);
                                    }
                                }
                                Err(e) => {
                                    println!("Error reading from peer {}: {}", peer, e);
                                }
                            }
                        }
                        Err(e) => {
                            println!("Error sending request to peer {}: {}", peer, e);
                        }
                    }
                }
                Err(e) => {
                    println!("Failed to connect to peer {}: {}", peer, e);
                }
            }
        }

        println!("Failed to download from all peers.");
    } else {
        println!("Failed to connect to tracker at {}", tracker_addr);
    }
}

/// Upload file locally then register with tracker
fn upload_file(file_path: &str, tracker_addr: &str, peer_addr: &str, port: &str) {
    let path = Path::new(file_path);
    if !path.exists() {
        println!("File {} does not exist!", file_path);
        return;
    }

    fs::create_dir_all("files").unwrap();
    let filename = path.file_name().unwrap().to_string_lossy().to_string();
    let dest = format!("files/{}", filename);

    if let Err(e) = fs::copy(file_path, &dest) {
        println!("Failed to copy file: {}", e);
        return;
    }

    println!("Uploaded {} to local peer storage.", filename);

    // Ensure file server is running and ready
    ensure_file_server_running(port);
    
    // Register with tracker
    register_with_tracker(peer_addr, tracker_addr);
}

fn print_ascii_logo() {
    match fs::read_to_string("logo-ascii.txt") {
        Ok(logo) => {
            for (i, line) in logo.lines().enumerate() {
                let color = match i % 5 {
                    0 => line.bright_red(),
                    1 => line.red(),
                    2 => line.magenta(),
                    3 => line.bright_magenta(),
                    _ => line.purple(),
                };
                println!("{}", color.bold());
            }
        }
        Err(_) => {
            println!(
                "{}",
                "ShellShare - Peer-to-Peer File Sharing"
                    .bright_magenta()
                    .bold()
            );
        }
    }
}

fn main() {
    print_ascii_logo();
    let cli = Cli::parse();

    match cli.command {
        Commands::Tracker { port } => {
            tracker::start_tracker(&port);
        }
        Commands::Peer {
            port,
            tracker,
            action,
        } => {
            let peer_addr = format!("127.0.0.1:{}", port);

            match action {
                Some(PeerAction::List) => list_files_from_tracker(&tracker),
                Some(PeerAction::Download { file_name }) => {
                    query_tracker_and_download(&file_name, &tracker)
                }
                Some(PeerAction::Upload { file_path }) => {
                    upload_file(&file_path, &tracker, &peer_addr, &port);
                    
                    // Keep server running after upload for demo purposes
                    println!("Upload complete. Keeping server running for file sharing...");
                    println!("Press Ctrl+C to stop the server.");
                    loop {
                        thread::sleep(Duration::from_secs(60));
                    }
                }
                None => {
                    // Start file server and register with tracker
                    ensure_file_server_running(&port);
                    register_with_tracker(&peer_addr, &tracker);
                    
                    println!(
                        "Peer running. Listening on {} and connected to tracker {}",
                        port, tracker
                    );
                    loop {
                        thread::sleep(Duration::from_secs(60));
                    }
                }
            }
        }
    }
}