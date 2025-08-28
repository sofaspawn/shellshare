mod tracker;

use std::net::{TcpListener, TcpStream};
use std::io::{Read, Write};
use std::thread;
use std::fs;
use std::time::Duration;
use clap::{Parser, Subcommand};
use std::path::Path;

use colored::*;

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
    Upload {
        file_path: String,
    },
    /// Download a file from the network
    Download {
        file_name: String,
    },
    /// List available files
    List,
}

fn start_file_server(port: &str) {
    let listener = TcpListener::bind(format!("127.0.0.1:{}", port)).unwrap();
    println!("Peer file server listening on {}", port);

    for stream in listener.incoming() {
        if let Ok(mut stream) = stream {
            thread::spawn(move || {
                let mut buffer: [u8; 512] = [0; 512];
                if let Ok(size) = stream.read(&mut buffer) {
                    let msg = String::from_utf8_lossy(&buffer[..size]);
                    let parts: Vec<&str> = msg.trim().split('|').collect();
                    if parts[0] == "GET" {
                        let filename = parts[1];
                        let path = format!("files/{}", filename);
                        match fs::read(&path) {
                            Ok(data) => {
                                let _ = stream.write_all(&data);
                            }
                            Err(_) => {
                                let _ = stream.write_all(b"ERROR");
                            }
                        }
                    }
                }
            });
        }
    }
}

fn register_with_tracker(peer_addr: &str, tracker_addr: &str) {
    let files = fs::read_dir("files").unwrap_or_else(|_| {
        fs::create_dir_all("files").unwrap();
        fs::read_dir("files").unwrap()
    });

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
        let _ = stream.write_all(msg.as_bytes());
        let mut buf = [0; 512];
        let _ = stream.read(&mut buf);
        println!("Registered with tracker");
    } else {
        println!("Failed to connect to tracker");
    }
}

fn list_files_from_tracker(tracker_addr: &str) {
    let query = "LIST".to_string();

    if let Ok(mut tracker_stream) = TcpStream::connect(tracker_addr) {
        if tracker_stream.write_all(query.as_bytes()).is_err() {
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

                fs::create_dir_all("downloads").unwrap();
                fs::write(format!("downloads/{}", filename), &file_buf).unwrap();
                println!("Downloaded {} from {}", filename, peer);
                return;
            }
        }

        println!("Failed to download from all peers.");
    }
}

fn upload_file(file_path: &str, tracker_addr: &str, peer_addr: &str) {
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
    register_with_tracker(peer_addr, tracker_addr);
}

fn print_ascii_logo() {
    match fs::read_to_string("logo-ascii.txt") {
        Ok(logo) => {
            let palette = ["bright_red", "red", "magenta", "bright_magenta", "purple"];
            for (i, line) in logo.lines().enumerate() {
                let color = match i % palette.len() {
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
        Commands::Peer { port, tracker, action } => {
            let peer_addr = format!("127.0.0.1:{}", port);

            match action {
                Some(PeerAction::List) => {
                    list_files_from_tracker(&tracker);
                }
                Some(PeerAction::Download { file_name }) => {
                    query_tracker_and_download(&file_name, &tracker);
                }
                Some(PeerAction::Upload { file_path }) => {
                    upload_file(&file_path, &tracker, &peer_addr);
                }
                None => {
                    let port_clone = port.clone();

                    thread::spawn(move || {
                        start_file_server(&port_clone);
                    });

                    thread::sleep(Duration::from_millis(500));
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
