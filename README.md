# Shellshare

Shellshare is a Rust terminal application for exchanging files on a trusted
network. A tracker keeps a short-lived catalog of filenames, sizes and peer
addresses. File data travels directly between peers over TCP.

**Use a trusted network.** Connections are plaintext and unauthenticated.
Anyone who can reach a peer can request supported files in its share directory,
including hidden files, even while the tracker is offline. Use a dedicated
directory and keep private files out of it. The default listeners use IPv4
loopback.

## Install

From a checkout with a current stable Rust toolchain and a C compiler:

```sh
cargo install --locked --path .
shellshare --help
```

For a local build, run `cargo build --release --locked` and use
`./target/release/shellshare` in place of `shellshare`. The interactive mode
needs a terminal with raw mode and alternate-screen support.

## Try a transfer

Run each block in a separate terminal on the same machine. Start in the same
working directory and use fresh directories for this example.

1. Start the tracker on `127.0.0.1:8080`.

   ```sh
   shellshare tracker
   ```

2. Create a file and keep the sender running.

   ```sh
   mkdir sender
   printf 'hello from shellshare\n' > sender/hello.txt
   shellshare peer --share sender serve
   ```

3. Open the receiver. Select `hello.txt` and press Enter. The destination is
   `received/hello.txt`.

   ```sh
   shellshare peer --share receiver --downloads received
   ```

For a scripted receiver, use these commands in place of step 3.

```sh
shellshare peer list
shellshare peer --downloads received download hello.txt
cmp sender/hello.txt received/hello.txt
```

Stop the sender and tracker with Ctrl+C. Quitting a sender interrupts any
transfers it is serving.

## Interactive controls

| Key | Action |
| --- | --- |
| ↑ / ↓ or k / j | Move the selection |
| Home / End | Jump to the first or last row |
| Tab | Switch between the network catalog and local share |
| / | Type a case-insensitive filename filter |
| Enter | Apply a filter, or download the selected network file |
| Esc | Clear the filter |
| r | Request a catalog refresh |
| x | Cancel the active download |
| q or Ctrl+C | Quit (Ctrl+C also works during filtering) |

Network rows show filename, size and source count. The network includes your
own listings. The header shows the listening address, tracker and cumulative
payload bytes sent. During a download, the progress bar shows bytes received
and average rate. There is one foreground download per TUI. Serving and catalog
refreshes continue in the background.

## Command-line use

- `shellshare tracker --bind 127.0.0.1 --port 8080` runs the discovery service.
- `shellshare peer` opens the TUI. Redirected input or output selects headless
  serving. Use `peer serve` for explicit headless operation.
- `shellshare peer --share public upload ./report.pdf` copies a regular file
  into `public` and keeps serving that directory. Existing destinations are
  preserved. If the source is already the shared file, no copy is needed.
- `shellshare peer list` prints tab-separated names, byte lengths and source
  counts. An empty catalog produces no rows.
- `shellshare peer download report.pdf --size 12345` selects a particular
  length when several sizes share a name. Omit `--size` for an unambiguous
  name. The one-shot commands `list` and `download` do not start a listener.

Place peer options before the action. Defaults are `--share files`,
`--downloads downloads`, `--tracker 127.0.0.1:8080` and `--port 0` (an
OS-assigned port). Keep downloads separate from the share unless you intend
to redistribute them.

### Across machines

For example, with a tracker at `192.168.1.10` and a sender at `192.168.1.20`:

```sh
# Tracker host
shellshare tracker --bind 192.168.1.10 --port 8080

# Sender host
shellshare peer --bind 192.168.1.20 --port 9001 --tracker 192.168.1.10:8080 --share public serve

# Receiver host
shellshare peer --tracker 192.168.1.10:8080 download report.pdf
```

For an interactive receiver, also set `--bind` to its LAN address. Allow TCP
connections from participating machines to the tracker and serving ports.
The tracker uses the IP it observes on the registration connection. Even on
the tracker host, use the LAN tracker address for LAN registrations. There
is no relay, port forwarding or NAT traversal. A successful listing does
not guarantee a route to every source.

## Design and limits

- **Discovery.** Each serving peer scans the top level of its share and
  replaces its entire listing on registration. It repeats after 10 seconds,
  including after failures. A listing expires after 35 seconds without renewal.
  Shutdown attempts to remove it immediately. The tracker is in memory and
  rebuilds from renewals after a restart. The TUI requests a catalog every
  five seconds and marks cached results stale when requests fail.
- **Files.** Entries must be regular files with a single UTF-8 name of at most
  255 bytes. Empty names, dot components, control characters, slashes,
  backslashes, colons and the reserved `.shellshare-` prefix are excluded.
  Symlinks are skipped. Keep the share directory under your control and
  avoid modifying files in place while serving them.
- **Transfers.** Files are grouped by name and size. Sources are attempted
  sequentially, restarting from byte zero on transfer failure. Equal names
  and sizes can represent different content. The sender supplies the digest,
  so it detects accidental corruption but cannot establish authorship or
  protect against a dishonest peer. Verify important files independently.
- **Storage.** The receiver writes a temporary file in the destination
  directory, checks the byte count and digest, syncs the file, then publishes
  it without overwriting an existing path. Failed and cancelled transfers
  drop the temporary file. A forced process kill may leave a
  `.shellshare-*` file. There is no resume or disk quota.
- **Resources.** Each listener handles up to 32 connections concurrently.
  Each transfer uses a 128 KiB application copy buffer. Connects and individual
  control frames have five-second deadlines. Payload reads and chunk writes
  have 20-second deadlines. A conservative catalog size budget keeps the
  full listing within one frame. A registration that would exceed it fails.

## Wire protocol

All participants must use the same protocol. Earlier delimiter-based builds
are incompatible. Each TCP connection carries one request and one response.
A control frame consists of the four ASCII bytes `SSH1`, a big-endian
unsigned 32-bit JSON byte length (maximum 1 MiB), and that many UTF-8 JSON
bytes. The following examples omit the frame prefix.

| Endpoint | Request | Successful response |
| --- | --- | --- |
| Tracker | `{"Register":{"port":9001,"files":[{"name":"a","size":3}]}}` | `"Ok"` |
| Tracker | `"List"` | `{"Catalog":[{"addr":"127.0.0.1:9001","files":[{"name":"a","size":3}]}]}` |
| Tracker | `{"Leave":{"port":9001}}` | `"Ok"` |
| Peer | `{"Get":"a"}` | `{"File":3}` followed by the payload and digest |

A file response carries exactly the declared number of raw bytes followed by
the 32-byte binary BLAKE3 digest of those bytes, including for empty files.
Sizes are unsigned 64-bit byte counts. An endpoint can return a framed
`{"Error":"file unavailable"}` before the payload. Malformed frames and
mid-transfer failures may instead close the connection.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The Tokio entry point and CLI live in `src/main.rs`. Framing and listener
limits live in `src/wire.rs`, discovery in `src/tracker.rs`, filesystem and
payload handling in `src/transfer.rs`, and Ratatui rendering and input in
`src/ui.rs`. Tests use temporary directories, in-memory streams, loopback TCP
and a terminal test backend. They require no external tracker.

## License

See [LICENSE](LICENSE) for the GNU General Public License, version 3.
