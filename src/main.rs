mod tracker;

use std::net::{TcpListener, TcpStream};
use std::io::{Read, Write};
use std::thread;
use std::fs;
use std::time::Duration;
use clap::{Parser, Subcommand};

use colored::*;

#[derive(Parser)]
#[command(name = "ShellShare")]
#[command(about = "CLI application to share files peer-to-peer", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Tracker {
        #[arg(short, long)]
        port: String,
    },
    Peer {
        #[arg(short, long)]
        port: String,

        #[arg(short, long)]
        tracker: String,
    },
    Download {
        #[arg(short, long)]
        file: String,

        #[arg(short, long)]
        tracker: String,
    },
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

fn print_ascii_logo() {
    match fs::read_to_string("logo-ascii.txt") {
        Ok(logo) => {
            // Define a smoother gradient palette
            let palette = [
                "bright_red",
                "red",
                "magenta",
                "bright_magenta",
                "purple",
            ];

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
        Commands::Peer { port, tracker } => {
            let peer_addr = format!("127.0.0.1:{}", port);
            let port_clone = port.clone();

            thread::spawn(move || {
                start_file_server(&port_clone);
            });

            thread::sleep(Duration::from_millis(500));
            register_with_tracker(&peer_addr, &tracker);
            println!("Peer running. Listening on {} and connected to tracker {}", port, tracker);
            loop {
                thread::sleep(Duration::from_secs(60));
            }
        }
        Commands::Download { file, tracker } => {
            query_tracker_and_download(&file, &tracker);
        }
    }
}
