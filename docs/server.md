# The server

`spo2` is one Rust program, built from `engine/`. It holds everything but the window and the menu bar: reading the machine, keeping its history, the recorder, and every command. `spo2 serve` is the **server**. The app is a **client** of it. It runs on macOS and on x86-64 Linux; `engine/src/machine.rs` lists what each system answers for itself. The words are defined in the [glossary](../GLOSSARY.md).

## Who writes what

Everything lives in one folder: `~/Library/Application Support/SpO2` on macOS, `~/.local/share/spo2` on Linux. Home is taken from `HOME`.

| File | Only writer | Notes |
| --- | --- | --- |
| `config.json` | the app, `spo2 servers add` and `remove`, or `spo2 history on` and `off` on Linux | The server reads `interval_secs`, `save_history` and `history_hours`, and ignores the rest. The app and CLI share `servers` here, so both lock `config.lock` while they read, change and write it. No remote server's readings are saved on a client. |
| `history.jsonl`, `events.json` | the server | Mode 0600. Commands read them. |
| `connections.jsonl` | the server | Mode 0600. See [Connections](#connections). |
| `identity.key` | the server | Mode 0600. This computer's X25519 private key, 32 bytes, made when it first pairs. See [Direct connections](#direct-connections). |
| `paired.json` | the server | Mode 0600. `port`, `lan`, and `clients`, a list of `{"name","key","paired_at"}`. `spo2 pair list` reads it. |
| `server.sock` | the server | Mode 0600. |
| `server.lock` | the server | Held for its whole life, so there is one server per user. |

## Life of the server

- The app connects to `server.sock`. If nobody answers, it starts `spo2 serve` in a session of its own and tries again.
- A second `spo2 serve` finds the lock taken and exits with 0.
- With `save_history` on, it keeps running when the last client leaves. Otherwise it exits then, or when nobody connects within ten seconds of its start.
- With `save_history` on, it also keeps `~/Library/LaunchAgents/dev.spo2.server.plist`, which starts it at login and after a crash. It rewrites the file when it names another program, and removes it when `save_history` goes off. It never calls `launchctl`: the file only matters at the next login.
- On Linux there is no app to start it. `spo2 history on` writes a systemd user service that does, with history on. `spo2 history off` stops and removes that, then deletes the saved files itself.
- It ends cleanly on SIGTERM and SIGINT, and removes its socket.

## The socket

Each message is one line of JSON with a `type`. Both sides ignore a `type` they don't know, and fields they don't know. A missing reading is `null`, never 0.

The client sends:

| Message | Meaning |
| --- | --- |
| `{"type":"watch","on":true}` | Something is on screen, so rank processes in every sample. Off until said, and forgotten when the client leaves. |
| `{"type":"measure","on":true}` | Start a run, or stop it with `false`. The server samples at once, which ends the stretch before the change. |
| `{"type":"reload"}` | `config.json` changed. With `save_history` now off, the server stops saving but keeps the files. |
| `{"type":"connections","since":1800000000}` | Send the connections from the hour that `since` falls in up to now, to this client only. |
| `{"type":"forget"}` | The user switched history off, so delete the saved files. Sent after `reload`, and ignored while `save_history` is on. |
| `{"type":"quit"}` | Exit now. An app uses it to replace a server from another build. |
| `{"type":"pair","for":KEY,"lan":true}` | Make a [pairing code](#pairing), in place of any earlier one. `for` and `lan` are optional. The answer is `code` or `refused`. |
| `{"type":"unpair","name":"Laptop"}` | Forget a paired client and end its connections. The answer is `unpaired` or `refused`. |

The server sends `hello`, `minutes` and `record` when a client connects, then the latest `sample` if it has one. After that it sends what each tick changed, with `sample` always last.

| Message | Fields |
| --- | --- |
| `hello` | `protocol` (1), `exe` (its own path, links resolved), `built` (that file's modification time when the server started, seconds since 1970), `history_id` (random in-memory id, rotated at start, on `history_hours` change or minute replacement, and when the clock goes back), `pair` (whether it would make a pairing code now, which needs `save_history`; a server too old to pair leaves it out), and while it listens for direct connections `port`, `addresses` and `local_name` |
| `minutes` | `since`: only for a direct client that resumes, see [below](#after-the-handshake). `minutes`: every saved minute, oldest first, each as in `history.jsonl`. Sent again when `reload` changes them. |
| `minute` | `minute`: the one that just ended. The client drops what is older than `history_hours`. |
| `connections` | `since`, as asked; `connections`: the rows described under [Connections](#connections). Sent only when asked for. |
| `record` | `incidents`, `runs` as in `events.json`, newest first, each incident with `ongoing`; `run`: the one under way, or null. Sent when any of it changed. |
| `sample` | See below. |
| `code` | `code`: the line to paste. `expires`: when it stops working, seconds since 1970. To the client that asked. |
| `refused` | `why`, in words: there is no code, or nobody was removed. To the client that asked. |
| `paired` | `name`: who just used the code, as the server saved it. To every client on `server.sock`. |
| `expired` | A code ended unused, as its time was up, another took its place or history went off. To every client on `server.sock`. |
| `unpaired` | `name`: who was removed. To every client on `server.sock`. |

A `sample` has the fields of `Snapshot` in `engine/src/snapshot.rs`, by the same names. Among them:

- `cores` is a list of `{"kind":"P","usage":12.5,"mhz":3200}`.
- `fans` is a list of rpm.
- `temps` is a list of `{"name":"P cores","celsius":44.2}`, one for each kind of temperature the computer reports, in the order below. A kind with several sensors gives their mean, as `cpu_temp` does. A kind with no working sensor is left out.
- `interfaces` is a list of `{"name":"en0","addresses":["192.168.1.5"],"down":1200.0,"up":80.0}`, sorted by name: every interface that is up and has an address that isn't link-local, but not the loopback. `addresses` leaves out the link-local ones, and IPv4 comes first. `down` and `up` are bytes per second, and `null` in the first sample.
- `memory_pressure_percent` is numeric memory pressure on a 0–100 scale, or `null` when the system doesn't report it. On macOS it is `100 - kern.memorystatus_level` (clamped to 0–100), where `kern.memorystatus_level` is the percent of memory available without compressing. On Linux it is `avg10` from the `some` line of `/proc/pressure/memory`. `memory_pressure` keeps the coarse level (1 normal, 2 warning, 4 critical, 0 unknown).
- `task_memory` is the sum of `memory` across all processes read in that sample, or 0 when processes weren't read. A sample that didn't rank processes repeats the last `task_memory`.
- `top_cpu`, `top_memory`, `top_disk` and `top_network` are lists of `{"pid","cpu","memory","disk_read","disk_write","net_down","net_up","name"}`, twelve at most. The four rates are bytes per second, and `null` for a process first seen in this sample or one the system doesn't count. `top_disk` ranks by `disk_read` plus `disk_write`, and `top_network` by `net_down` plus `net_up`. A process without a name is called `pid N`. A sample that didn't rank processes repeats the last ranking.

The names in `temps` on macOS, each from the SMC keys that begin with the letters given:

| Name | Keys |
| --- | --- |
| `P cores` | `Tp` |
| `E cores` | `Te` |
| `GPU` | `Tg` |
| `SSD` | `TH` |
| `Battery` | `TB` |
| `Wi-Fi` | `TW` |

`cpu_temp` stays the mean of `Tp` and `Te` together.

A process's network rates on macOS come from the counts described under [Connections](#connections). They leave out the loopback, and include connections that opened and closed between two samples. A process that moved nothing has rates of 0.

A client that stops reading is dropped once 64 MB wait for it. It never holds up a sample. The server answers a client's `connections` requests at most once a second: the latest one, and none while an earlier answer is still unsent.

## Connections

On macOS one `nettop` runs for as long as the server does, whether or not anything is on screen, and reports every two seconds. The server reads it for network rates, `apps` and connections, and starts it again when it stops. It is the only source that sees everything: macOS shows connections made through its own networking libraries, which most apps use, only to tools with a permission Apple keeps to itself. Without `nettop` there are no network rates, no `apps` and no connections. Loopback connections, and sockets that only listen, don't count. What had moved before the server started doesn't either.

`nettop` gives totals for each process, which include connections that opened and closed between two reports, and for each connection open at the time of a report. Bytes a process moved that no open connection explains go to its row with `remote` `""`, port 0 and protocol `""`. So no bytes are lost, but a server an app spoke to for less than two seconds may not be named.

An app's name is that of the outermost `.app` its program is in, without the ending: a browser's helpers count as the browser. What is under an app's `Contents/Developer`, such as Xcode's `git`, goes by its own name. WebKit's processes count as the app they work for. Any other process goes by its own name. `top_network` still ranks processes.

Each `minute` in `history.jsonl` and in `minutes`/`minute` messages also holds `pressure` (the time-weighted mean of `memory_pressure_percent`, rounded to one decimal) and `pressure_level` (the worst `memory_pressure` level seen in that minute, or `null` when it was 0/unknown all minute). Old lines without them still load with both as `null`.

Each `minute` has `apps`: a list of `{"name":"Dropbox","down":1200.0,"up":80.0}`, the five that moved the most in that minute, most first. The rates are bytes per second over the whole minute, rounded to a tenth. One that moved less than 1 KB is left out. The field is left out when the list is empty, and a reader takes a missing one as empty.

A row of `connections` adds up what one app exchanged with one server in one hour:

```json
{"at":1800000000,"app":"Dropbox","remote":"162.125.6.1","port":443,"protocol":"tcp","count":3,"down":18230,"up":4200,"first":1800000012,"last":1800003011}
```

- `at` is when the hour began, a multiple of 3600. `first` and `last` are when the app was first and last seen to connect to it or exchange bytes with it in that hour. A connection that stays open and quiet does not move `last`. All are seconds since 1970.
- `count` is how many connections were first seen in that hour. One still open from the hour before adds bytes but no count, so `count` may be 0. It is always 0 for bytes that no open connection explains.
- `down` and `up` are bytes, whole numbers.
- `protocol` is `tcp`, `udp`, `quic`, or `""` where it is not known.
- `remote` is an IP address, never a name: the server looks nothing up. It is `""`, with port 0, for traffic that has no single other end, such as an unconnected UDP socket, or whose other end was not seen. Those rows are left out while they have moved no bytes.
- An app keeps 200 rows in an hour. Past that, what is new goes to one row with `remote` `""` and port 0 for each protocol.
- Rows are sorted by `at`, then `app`, `remote`, `port` and `protocol`.

They are kept for `history_hours`, and at most 50,000 rows, dropping whole hours from the oldest. With `save_history` on, every five minutes and on a clean exit the server appends to `connections.jsonl` what each row gained since the last time. Rows with the same `at`, `app`, `remote`, `port` and `protocol` are therefore parts of one: a reader adds up `count`, `down` and `up`, and takes the earliest `first` and latest `last`. The server writes the file afresh, with whole rows and without what is too old, when it starts and once an hour. `forget` deletes it.

## Streaming over SSH

A client reaches another server by running the system's `ssh` with `BatchMode=yes` and `StrictHostKeyChecking=yes` (keys and SSH agents only, never passwords). See [ADR-0004](adr/0004-paired-clients-connect-directly.md).

`spo2 stream [--interval SECS] [--once] [--history [--since UNIX --history-id ID]]` writes one JSON line per message to stdout:

- Without `--history`, it samples the server directly without requiring `spo2 serve` or root:
  1. `{"type":"hello","protocol":1,"version":"0.2.2","os":"linux","arch":"x86_64"}` (plus `"power_step"` on Linux when processor power readings need the optional one-time `sudo` udev rule).
  2. `{"type":"sample", ...}` with the same `Snapshot` fields as `server.sock`, after a 500 ms priming delay and then every `interval` seconds (clamped to 1..=60).
- With `--history`, it relays `server.sock` if a server says hello within 2 seconds, or samples directly with `"history":false` until one does, then sends that server's `hello` and all its minutes on the same stream. Its remote `hello` carries `protocol`, `version`, `os`, `arch`, optional `power_step`, `interval_secs`, `history`, `history_hours`, optional `history_id`, and `port`, `addresses` and `local_name` if the server listened for [direct connections](#direct-connections) when the stream began (never `exe` or `built`), and is sent again when the server's settings change. It relays `minutes`, `minute`, `record`, `connections`, and `sample`. When `--since` and `--history-id` match the server's `history_id`, the first `minutes` holds only those at or after `since` and carries `"since"`; otherwise it sends all minutes without `"since"`. Stdin accepts only `watch` and `connections` lines, and EOF on stdin ends the program.

`spo2 stream` exits with 0 when stdout closes, when stdin closes under `--history`, or on `SIGTERM`, `SIGINT`, or `SIGHUP`. If a server and client speak different `protocol` or JSON `schema` versions, the client stops with an error stating which side to update. If an older server rejects `--history`, the client falls back to a plain stream and offers an update.

The app keeps one `ssh` connection per server that has menu bar items or that a visible window or popover shows, and shares it across them. Other servers connect only when tested. It sends `watch` only while that server is on show, so a server feeding only the menu bar does not rank processes for it. Live samples clear immediately on sleep, network drop, server reboot, or a stalled stream (timed by the server's own `interval_secs`), while minutes and recorder events stay in memory across disconnects so reconnects fetch only the gap. Nothing from an added server is written to disk. If a login is refused or times out, automatic reconnect pauses so a login prompt never loops, and tries once again on the next wake or screen unlock, or when you click **Reconnect**. A login still under way when the screen is unlocked gets that try if it fails.

Installing `spo2` on a server, with history if asked, uses one `ssh` connection. The app stops it after two minutes, or when the server is tested or removed or the app quits. A copy that is cut off, from the app or the CLI, leaves the `spo2` already there in place. Where `spo2 history on` set up a systemd service that is running, the install restarts it, so that the new version is the one in use.

## Direct connections

A client can also connect straight to a server, over the local network or a tailnet, once the two are [paired](#pairing). See [ADR-0004](adr/0004-paired-clients-connect-directly.md). `engine/src/direct.rs` is the server's side.

### Listening

- The server listens only with `save_history` on, and only while a client is paired or a code is pending. Turning history off ends every direct connection.
- It has one socket for each allowed address, at most 16, and looks at the addresses again every 10 seconds. Allowed are:
  1. Tailscale's: `100.64.0.0/10` and `fd7a:115c:a1e0::/48`, on an interface that has an address in the latter or a name that starts with `tailscale`.
  2. Private ones: `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16` and `fc00::/7`. On a Linux virtual machine, which is one whose processor has the `hypervisor` flag, these count only after `spo2 pair --lan`. That is remembered in `paired.json` until the last client is removed.
- It never listens on `0.0.0.0`, `::`, the loopback, or a public or link-local address.
- The port is 47762, or any free one if that is taken. It is picked once and kept in `paired.json`.
- `local_name` is the name the computer has on the local network, such as `build-01.local`. On Linux that needs a multicast DNS service such as Avahi. It may be missing, and may lead to the wrong computer, which the handshake finds out.

### Pairing

`spo2 pair` asks for a code over `server.sock`. The code is `spo2-pair:` and then, in base64url without padding, this JSON:

```json
{"version":1,"key":"…","secret":"…","name":"Adas-Mac-Studio","label":"Ada's Mac Studio","port":47762,"addresses":["100.101.1.2","192.168.1.5"],"local_name":"Adas-Mac-Studio.local"}
```

| Field | Meaning |
| --- | --- |
| `version` | 1. A client that doesn't know the version asks the user to update it. |
| `key` | The server's X25519 public key, 32 bytes as base64url without padding, as every key here. |
| `secret` | 32 random bytes in the same form. Never shown or saved anywhere but in the code. |
| `name` | A name for the server's entry, which `check_name` in `engine/src/server_list.rs` accepts. |
| `label` | What the computer calls itself, spaces and all. At most 64 characters. |
| `port`, `addresses`, `local_name` | Where it listens. `local_name` is optional. |

A code works once, for ten minutes, for whoever has it. One made with `for` works only for the client with that public key. There is one code at a time, only in the server's memory, and it ends if the server does. A handshake that fails doesn't use it up. A client that pairs again replaces its earlier entry. Try a code on one address at a time, as the first to get through uses it up.

| Command | What it does |
| --- | --- |
| `spo2 pair` | Prints the code on a line of its own. In a terminal it then waits, and says who paired (exit code 0) or that nobody did (1). |
| `spo2 pair --json` | Prints `{"schema":1,"code":"spo2-pair:…","expires":1800000600}` and ends. |
| `spo2 pair --for KEY` | Makes a code that only the client with this public key can use. |
| `spo2 pair --lan` | Also listens on the private network of a virtual machine. |
| `spo2 pair list [--json]` | Lists paired clients. As JSON: `{"schema":1,"clients":[{"name":"Laptop","paired_at":1800000000}]}`. |
| `spo2 pair remove NAME` | Forgets a client, and ends its connections at once. |

They exit with 1 and one line on stderr if history is off, no server runs, or the one that runs is older and can't pair.

### Handshake

The protocol is [Noise](https://noiseprotocol.org/noise.html) revision 34 over TCP. The client is the initiator. Its first byte says who it is:

| First byte | Who | Noise protocol | Pre-shared key |
| --- | --- | --- | --- |
| `0x01` | A paired client | `Noise_XK_25519_ChaChaPoly_BLAKE2s` | |
| `0x02` | One that has a code | `Noise_XKpsk0_25519_ChaChaPoly_BLAKE2s` | the code's `secret`, at position 0 |

The prologue is the 12 bytes `spo2 direct ` (with the space at the end) and then that first byte. A later version of this protocol gets other first bytes.

After the first byte, everything in both directions is a frame: a two-byte big-endian length, then that many bytes. The three handshake messages are a frame each, with empty payloads, so of 48, 48 and 64 bytes. The server takes at most 256.

1. The client sends the first byte and message 1, which already needs the server's public key, and with `0x02` the secret.
2. The server answers with message 2.
3. The client sends message 3, with its own public key inside. The server checks that key against `paired.json`, or for a code against `for`.

Whatever is wrong, the server closes the connection and says nothing. A client that knows the server's public key still gets message 2 before its own key is refused, which proves only that the server has the private key.

### After the handshake

Each frame then holds one Noise transport message, of at most 65,519 bytes of plaintext and 16 more for its tag. The plaintext of all frames in one direction makes one stream of lines of JSON. A line can span frames, and a frame can hold many lines, so decrypt first and look for line ends after.

The client speaks first, and its first line has to come whole in one frame:

```json
{"type":"open","name":"Laptop","since":1800000000,"history_id":"…"}
```

- `name` is what the client calls itself. The server keeps it when the client pairs, without control characters, cut to 64 characters, and with a number after it if another client has that name. At other times it is ignored.
- `since` and `history_id` are optional and mean what they do for `spo2 stream --history`. If `history_id` is still the server's, the first `minutes` holds only those at or after `since` and carries `since`. Otherwise it holds all of them, and replaces what the client has.

A pairing counts only once `open` arrives: the server then saves the client, and the code is spent. **A connection works once the server's `hello` decrypts**, and not before.

The server answers with `hello`, `minutes`, `record` and the latest `sample`, and goes on with the same messages as on `server.sock`. `hello` is the one of `spo2 stream --history`:

```json
{"type":"hello","protocol":1,"version":"0.2.2","os":"macos","arch":"aarch64","interval_secs":2,"history":true,"history_hours":24,"history_id":"…","port":47762,"addresses":["100.101.1.2","192.168.1.5"],"local_name":"Adas-Mac-Studio.local"}
```

It comes again before a sample when the settings, the port, the addresses or the name have changed. A client keeps the newest. A repeated `hello` has the `history_id` of the first one, as that is still the history the client has.

After `open`, a client may send only `watch` and `connections`. Anything else is ignored.

### Limits

| What | Limit |
| --- | --- |
| Connections that haven't said `open` | 8, and 2 from one address. Past 8 the oldest gives way. A third from one address is closed. |
| Time to say `open` | 10 seconds |
| Direct clients at once | 16. The next is closed. |
| A line from a client | 64 KB |
| What waits for a client | 64 MB, as on `server.sock` |
| A client that takes nothing, or whose computer stops answering | dropped after 30 seconds |

## Running over SSH

`spo2 run --on NAME` starts `spo2 run --stdio-v1 --report-tag TAG [...] -- COMMAND` on the server. The private `--stdio-v1` flag lets older servers reject an incompatible client before starting the command.

The client sends three kinds of frames over SSH stdin.

| Bytes | Meaning |
| --- | --- |
| `.` | Heartbeat, sent immediately and every 5 seconds |
| `+`, a two-byte big-endian length, then the payload | Input shared by all runs of the command |
| `-` | End of command input. Heartbeats continue. |

After writing a payload to the command's input pipe, the server acknowledges it with `TAG+` and a newline on stderr. The client allows up to 32 unacknowledged payloads, about 2 MB. At that limit it pauses input but keeps sending heartbeats. This lets the server detect a lost connection even when the command stops reading.

The server writes each acknowledgment in one operation. It can follow a partial line of command output. The client strips only the acknowledgment and its newline.

If the SSH connection closes or no frame arrives for 30 seconds, the server stops the command and its children and cancels any remaining runs.

After the last run, the server writes `TAG:` followed by the JSON report to stderr. The client uses the report to distinguish a command that exited with status 255 from an SSH failure.

Background processes that keep SSH output open get 2 seconds to finish. The server then sends SIGTERM and, after another 2 seconds, SIGKILL. Processes that redirected both output streams can continue.

## What Linux reads differently

- `system_watts` is the processor's power, as few computers report their own. It comes from the energy counter, which only root may read until the user runs the step that `spo2 history on` prints, or from the graphics driver of an AMD chip with built-in graphics.
- A process's memory leaves out what it shares, so a group of them adds up.
- There is no energy for a single process.
- `gpu_usage` is there for AMD only. Clocks and the battery aren't read.
- `temps` has one entry for each temperature under `/sys/class/hwmon`, named by its label, or by its chip when it has none.
- A process's disk rates come from `/proc/PID/io`, which only the user's own processes show. Its network rates are always `null`, and `top_network` is empty. It follows no connections: `apps` is left out and `connections` is empty.
- `memory_pressure` comes from `/proc/pressure/memory`: 2 when some work waited for memory in 10% of the last ten seconds, and 4 when all of it did. `memory_pressure_percent` is `avg10` from the `some` line of the same file.
