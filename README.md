<p align="center">
<a href="https://dscvit.com">
	<img width="400" src="https://user-images.githubusercontent.com/56252312/159312411-58410727-3933-4224-b43e-4e9b627838a3.png#gh-light-mode-only" alt="GDSC VIT"/>
</a>
	<h2 align="center"> shellshare </h2>
	<h4 align="center"> Share files over a p2p network blazingly fast. <h4>
</p>

---
[![Join Us](https://img.shields.io/badge/Join%20Us-Developer%20Student%20Clubs-red)](https://dsc.community.dev/vellore-institute-of-technology/)
[![Discord Chat](https://img.shields.io/discord/760928671698649098.svg)](https://discord.gg/498KVdSKWR)

[![DOCS](https://img.shields.io/badge/Documentation-see%20docs-green?style=flat-square&logo=appveyor)](INSERT_LINK_FOR_DOCS_HERE) 
[![UI ](https://img.shields.io/badge/User%20Interface-Link%20to%20UI-orange?style=flat-square&logo=appveyor)](INSERT_UI_LINK_HERE)


## Features
- [x] Tracker-based peer discovery
- [x] Seamless peer-to-peer file sharing
- [x] CLI interface with multiple commands and flags
- [x] Support for uploading and downloading files
- [x] Search functionality for available files in the network
- [x] Robust error handling and graceful peer disconnection

<br>

## Dependencies
 - Rust (>= 1.70)
 - Cargo
 - tokio
 - clap
 - serde / serde_json

<br>

## Running

**Clone the repo**
```bash
git clone https://github.com/sofaspawn/p2p-file-sharing.git
cd p2p-file-sharing
```

**Build the project**
```bash
cargo build --release
```

**Download binary locally** 
```bash
cargo install --path .
```  

**Run the tracker**
```bash
shellshare tracker --port 8080
```

**Run a peer**
```bash
shellshare peer --tracker 127.0.0.1:8080 --port 9001
```

**Commands**
- Upload a file  
```bash
shellshare peer --tracker 127.0.0.1:8080 --port 9001 upload <file_path>
```  

- Download a file  
```bash
shellshare peer --tracker 127.0.0.1:8080 --port 9001 download <file_name>
```  

- List available files  
```bash
shellshare peer --tracker 127.0.0.1:8080 --port 9001 list
```  

<video src="shellshare_demo.mp4" controls width="600">
  Your browser does not support the video tag.
</video>

<br>

## Contributors

<table>
	<tr align="center">
		<td>
		sofaspawn
		<p align="center">
			<img src = "https://avatars.githubusercontent.com/u/174669430?v=4" width="150" height="150" alt="hardik">
		</p>
			<p align="center">
				<a href = "https://github.com/sofaspawn">
					<img src = "http://www.iconninja.com/files/241/825/211/round-collaboration-social-github-code-circle-network-icon.svg" width="36" height = "36" alt="GitHub"/>
				</a>
				<a href = "https://www.linkedin.com/in/person1">
					<img src = "http://www.iconninja.com/files/863/607/751/network-linkedin-social-connection-circular-circle-media-icon.svg" width="36" height="36" alt="LinkedIn"/>
				</a>
			</p>
		</td>
	</tr>
</table>

<p align="center">
	Made with ❤ by <a href="https://dscvit.com">GDSC-VIT</a>
</p>
