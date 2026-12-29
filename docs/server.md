# The server

`spo2` is one Rust program, built from `engine/`. It holds everything but the window and the menu bar: reading the machine, keeping its history, the recorder, and every command. `spo2 serve` is the **server**. The app is a **client** of it. It runs on macOS and on x86-64 Linux; `engine/src/machine.rs` lists what each system answers for itself. The words are defined in the [glossary](../GLOSSARY.md).

## Who writes what

Everything lives in one folder: `~/Library/Application Support/SpO2` on macOS, `~/.local/share/spo2` on Linux. Home is taken from `HOME`.

| File | Only writer | Notes |
| --- | --- | --- |
| `config.json` | the app, `spo2 servers add` and `remove`, or `spo2 history on` and `off` on Linux | The server reads `interval_secs`, `save_history` and `history_hours`, and ignores the rest. The app and CLI share `servers` here, so both lock `config.lock` while they read, change and write it. No remote server's readings are saved on a client. |
| `history.jsonl`, `events.json` | the server | Mode 0600. Commands read them. |
| `connections.jsonl` | the server | Mode 0600. See [Connections](#connections). |
| `paired.json` | the server and `spo2 pair` | Mode 0600. This server's key, the code under way, who paired and the Live Activity each of them asked for. Both lock `config.lock` to change it. |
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
| `{"type":"reload"}` | `config.json` or `paired.json` changed. With `save_history` now off, the server stops saving but keeps the files. |
| `{"type":"connections","since":1800000000}` | Send the connections from the hour that `since` falls in up to now, to this client only. |
| `{"type":"forget"}` | The user switched history off, so delete the saved files. Sent after `reload`, and ignored while `save_history` is on. |
| `{"type":"quit"}` | Exit now. An app uses it to replace a server from another build. |

The server sends `hello`, `minutes` and `record` when a client connects, then `recent` and the latest `sample` if it has them. After that it sends what each tick changed, with `sample` always last.

| Message | Fields |
| --- | --- |
| `hello` | `protocol` (1), `exe` (its own path, links resolved), `built` (that file's modification time when the server started, seconds since 1970), `version`, `interval_secs`, `history` (whether it saves any), `history_hours`, `follows` (it can keep a Live Activity up to date), `alerts` (it can send alerts), and on Linux `power_step`, the command that lets it read the power. Sent again after `reload`. |
| `minutes` | `minutes`: every saved minute, oldest first, each as in `history.jsonl`. Sent again when `reload` changes them. |
| `minute` | `minute`: the one that just ended. The client drops what is older than `history_hours`. |
| `connections` | `since`, as asked; `connections`: the rows described under [Connections](#connections). Sent only when asked for. |
| `record` | `incidents`, `runs` as in `events.json`, newest first, each incident with `ongoing`; `run`: the one under way, or null. Sent when any of it changed. |
| `recent` | `samples`: up to 119 samples from before the `sample` that follows, oldest first, so that a live graph is full at once. A client puts them in place of those it has. Left out when there are none. Sent only when a client connects. |
| `sample` | See below. |

The server keeps its last 120 samples in memory and never saves them. A graph takes them to be evenly spaced, so the server drops them when `interval_secs` changes, and after a gap of more than three intervals and more than ten seconds, such as time asleep.

A `sample` has the fields of `Snapshot` in `engine/src/snapshot.rs`, by the same names. Among them:

- `cores` is a list of `{"kind":"P","usage":12.5,"mhz":3200}`.
- `fans` is a list of rpm.
- `temps` is a list of `{"name":"P cores","celsius":44.2}`, one for each kind of temperature the computer reports, in the order below. A kind with several sensors gives their mean, as `cpu_temp` does. A kind with no working sensor is left out.
- `interfaces` is a list of `{"name":"en0","addresses":["192.168.1.5"],"down":1200.0,"up":80.0}`, sorted by name: every interface that is up and has an address that isn't link-local, but not the loopback. `addresses` leaves out the link-local ones, and IPv4 comes first. `down` and `up` are bytes per second, and `null` in the first sample.
- `memory_pressure_percent` is numeric memory pressure on a 0–100 scale, or `null` when the system doesn't report it. On macOS it is `100 - kern.memorystatus_level` (clamped to 0–100), where `kern.memorystatus_level` is the percent of memory available without compressing. On Linux it is `avg10` from the `some` line of `/proc/pressure/memory`. `memory_pressure` keeps the coarse level (1 normal, 2 warning, 4 critical, 0 unknown).
- `task_memory` is the sum of `memory` across all processes read in that sample, or 0 when processes weren't read. A sample that didn't rank processes repeats the last `task_memory`.
- `top_cpu`, `top_memory`, `top_gpu`, `top_disk` and `top_network` are lists of `{"pid","cpu","gpu","memory","disk_read","disk_write","net_down","net_up","name"}`, twelve at most. The four rates are bytes per second, and `null` for a process first seen in this sample or one the system doesn't count. `top_disk` ranks by `disk_read` plus `disk_write`, and `top_network` by `net_down` plus `net_up`. A process without a name is called `pid N`. A sample that didn't rank processes repeats the last ranking.
- `gpu` is the percent of the time that the GPU spent on a process since processes were last read, or `null` when it wasn't measured: in the first sample, on Linux, and for a process that isn't connected to the GPU driver. macOS forgets the time of a command queue once it closes, so a process that keeps opening new ones reads low. `top_gpu` ranks by it and leaves out processes that used nothing. The driver also counts other users' processes, such as `WindowServer`. Those appear only in `top_gpu`, with a `null` `cpu` and a `memory` of 0.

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

A client that stops reading is dropped once 64 MB wait for it. It never holds up a sample.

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

A client reaches another server by running the system's `ssh` with `BatchMode=yes` and `StrictHostKeyChecking=yes` (keys and SSH agents only, never passwords). See [ADR-0001](adr/0001-ssh-is-the-only-connection.md).

`spo2 stream [--interval SECS] [--once]` samples the server directly without requiring `spo2 serve` or root and writes one JSON line per message to stdout:

1. `{"type":"hello","protocol":1,"version":"0.1.0","os":"linux","arch":"x86_64"}` (plus `"power_step"` on Linux when processor power readings need the optional one-time `sudo` udev rule).
2. `{"type":"sample", ...}` with the same `Snapshot` fields as `server.sock`, after a 500 ms priming delay and then every `interval` seconds (clamped to 1..=60).

`spo2 stream --history` passes on all that `server.sock` says instead, so the client gets the saved minutes each time it connects, and readings at the server's own pace. It starts `spo2 serve` if none runs. That one exits with its last client unless history is on. The app asks for this first, and falls back to readings only on a `spo2` that is too old or can't start its server, which exits with 2.

`spo2 stream` exits with 0 when stdout closes, and without `--history` also on `SIGTERM`, `SIGINT`, or `SIGHUP`. If a server and client speak different `protocol` or JSON `schema` versions, the client stops with an error stating which side to update.

The app keeps one `ssh` connection per server that has menu bar items or that a visible window or popover shows, and shares it across them. Other servers connect only when tested. If a login is declined or times out, automatic reconnect stops until the Mac wakes, is unlocked or changes networks, or the user clicks **Reconnect**. On sleep, network drop, server reboot, or a stalled stream, live samples clear immediately so no old reading appears as live.

Installing `spo2` on a server, with history if asked, uses one `ssh` connection. The app stops it after two minutes, or when the server is tested or removed or the app quits. A copy that is cut off, from the app or the CLI, leaves the `spo2` already there in place.

## Direct connections

`spo2 pair` prints a code: `spo2-pair/KEY/SECRET/PORT/ADDRESSES/NAME`, with the server's public key and a secret in hex. It works once, for ten minutes. `spo2 pair list` and `spo2 pair remove NAME` manage who paired. A second client with the same name gets a number after it. The server listens on TCP port 47762 only while a computer is paired or a code can still be used. When another program has that port, `spo2 pair` says so and gives no code. See [ADR-0004](adr/0004-paired-clients-connect-directly.md).

In a terminal wide enough, `spo2 pair` also draws the code as a QR code, as the Mac app does. It holds the link `spo2-pair://KEY/…`, which an iPhone's camera opens in the iPhone app.

Both sides speak `Noise_XK_25519_ChaChaPoly_BLAKE2s` with the prologue `spo2 direct 1`, each message after its length in two bytes, big-endian. The third message carries `{"name": …, "secret": …}`, where only a client that isn't paired yet needs the secret. The iPhone app may add `follow` or `alerts`, described under [Live Activities](#live-activities) and [Alerts](#alerts). From then on the server sends all that `server.sock` says, and reads nothing.

On the client, `spo2 servers add CODE` pairs and saves the server in `config.json` with `direct`: this computer's private key for it, the server's public key, the port and the addresses. `spo2 stream --from NAME [--once]` connects and prints what the server says. The Mac app runs both, and never uses SSH for such a server. The iPhone app, which can't run programs, does the same itself while it is on screen. Its widgets connect on their own. They hang up after `minutes`, whose last one is their reading, as iOS allows them too little memory for `recent`. Only without saved history do they wait for the first `sample`.

On the watched Mac, the app's Servers page runs the same commands with `--json`. `spo2 pair --json` prints `{"code": …, "expires": …}`. `spo2 pair list --json` prints `{"clients": […], "expires": …}`, with the latest client last and the time at which the last code expires or did, in seconds since 1970, or `null` once a client has used it. While a code can be used, the app looks once a second whether `paired.json` changed, and asks again only then and when the code expires. It keeps the code in memory only.

## Live Activities

iOS stops the iPhone app soon after the user leaves it, so a server keeps the app's Live Activity up to date itself. See [ADR-0007](adr/0007-a-relay-for-live-activities.md).

The app connects and sends `"follow": {"token": …, "key": …, "graph": …, "look": …}` in its third message. `token` is the address that Apple gave the activity, and `key` is 32 random bytes that the app made for it, both in hex. `graph` is what the graph shows: `cpu`, `gpu`, `memory` or `temperature`. `look` is the theme and the readings that the user chose, which the server sends back as they are. The server saves them with the client in `paired.json`, for eight hours, in place of earlier ones. The app sends it again every five minutes while it is open. When the user removes the activity in the app, it sends the same with `"ended": true`, and the server forgets the token. Only a server whose `hello` has `follows` does this.

About every 15 seconds the server posts `{"token": …, "sealed": …}` to the relay in `relay/`, with the system's `curl`. `sealed` is `{"reading": …, "look": …, "live": true}` under ChaCha20-Poly1305 with that key: a 12-byte nonce, the text and its tag, in hex. A `reading` has all that the user can choose, and the points of the graph. Without `curl` or a network nothing is sent.

The relay hands it to Apple and answers with 200. 410 means that the activity has ended, so the server forgets the token. The server tries again after any other answer. `spo2 pair remove` forgets it too. After two minutes without a new reading, the activity says how old its last one is.

## Alerts

An iPhone gets a notification when a reading is past a limit. See [ADR-0008](adr/0008-alerts-are-opened-on-the-iphone.md).

The app sends `"alerts": {"token": …, "key": …, "rules": [{"metric": …, "limit": …}]}` in its third message, when the user changes a limit and each time the app starts. `token` is the app's own address at Apple. `key` is the HMAC-SHA256 of `spo2 alerts` with the client's private key. The names of the readings are those in `config.json`, and limits are in percent, degrees, watts, rpm or bytes per second. The server saves them with the client in `paired.json`, in place of earlier ones. Without rules it forgets them. Only a server whose `hello` has `alerts` does this.

About every 15 seconds the server compares the average of the last 30 seconds with each limit. Once it is past one, the server posts `{"token": …, "sealed": …, "alert": true}` to the relay. `sealed` is `{"metric": …, "value": …, "limit": …}`, sealed as above. If the relay can't be reached, the server tries again while the reading is still past the limit. It sends the next alert for that reading once the average of the last 60 seconds was back, and no sooner than ten minutes after the last. A server that restarts forgets what it sent.

Apple holds an alert for up to an hour for an iPhone that is out of reach. 410 means that the app was removed, so the server forgets the rules.

`SPO2_RELAY` in the server's environment names another relay.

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
- `gpu_usage` is there for AMD only, and `top_gpu` is empty. Clocks and the battery aren't read.
- `temps` has one entry for each temperature under `/sys/class/hwmon`, named by its label, or by its chip when it has none.
- A process's disk rates come from `/proc/PID/io`, which only the user's own processes show. Its network rates are always `null`, and `top_network` is empty. It follows no connections: `apps` is left out and `connections` is empty.
- `memory_pressure` comes from `/proc/pressure/memory`: 2 when some work waited for memory in 10% of the last ten seconds, and 4 when all of it did. `memory_pressure_percent` is `avg10` from the `some` line of the same file.
