# The server

`spo2` is one Rust program, built from `engine/`. It holds everything but the window and the menu bar: reading the machine, keeping its history, the recorder, and every command. `spo2 serve` is the **server**. The app is a **client** of it. It runs on macOS and on x86-64 Linux; `engine/src/machine.rs` lists what each system answers for itself. The words are defined in the [glossary](../GLOSSARY.md).

## Who writes what

Everything lives in one folder: `~/Library/Application Support/SpO2` on macOS, `~/.local/share/spo2` on Linux. Home is taken from `HOME`.

| File | Only writer | Notes |
| --- | --- | --- |
| `config.json` | the app, or `spo2 history on` and `off` on Linux | The server reads `interval_secs`, `save_history` and `history_hours`, and ignores the rest. |
| `history.jsonl`, `events.json` | the server | Mode 0600. Commands read them. |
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
| `{"type":"forget"}` | The user switched history off, so delete the saved files. Sent after `reload`, and ignored while `save_history` is on. |
| `{"type":"quit"}` | Exit now. An app uses it to replace a server from another build. |

The server sends `hello`, `minutes` and `record` when a client connects, then the latest `sample` if it has one. After that it sends what each tick changed, with `sample` always last.

| Message | Fields |
| --- | --- |
| `hello` | `protocol` (1), `exe` (its own path, links resolved), `built` (that file's modification time when the server started, seconds since 1970) |
| `minutes` | `minutes`: every saved minute, oldest first, each as in `history.jsonl`. Sent again when `reload` changes them. |
| `minute` | `minute`: the one that just ended. The client drops what is older than `history_hours`. |
| `record` | `incidents`, `runs` as in `events.json`, newest first, each incident with `ongoing`; `run`: the one under way, or null. Sent when any of it changed. |
| `sample` | See below. |

A `sample` has the fields of `Snapshot` in `engine/src/snapshot.rs`, by the same names. Among them:

- `cores` is a list of `{"kind":"P","usage":12.5,"mhz":3200}`.
- `fans` is a list of rpm.
- `temps` is a list of `{"name":"P cores","celsius":44.2}`, one for each kind of temperature the computer reports, in the order below. A kind with several sensors gives their mean, as `cpu_temp` does. A kind with no working sensor is left out.
- `interfaces` is a list of `{"name":"en0","addresses":["192.168.1.5"],"down":1200.0,"up":80.0}`, sorted by name: every interface that is up and has an address that isn't link-local, but not the loopback. `addresses` leaves out the link-local ones, and IPv4 comes first. `down` and `up` are bytes per second, and `null` in the first sample.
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

A process's network rates on macOS come from `/usr/bin/nettop -P -L 1 -n -x -J bytes_in,bytes_out`, run once for each sample that ranks processes. It counts the bytes of the connections a process has open, so a rate never goes below 0 when one closes. Without that program every network rate is `null` and `top_network` is empty.

A client that stops reading is dropped once 16 MB wait for it. It never holds up a sample.

## What Linux reads differently

- `system_watts` is the processor's power, as few computers report their own. It comes from the energy counter, which only root may read until the user runs the step that `spo2 history on` prints, or from the graphics driver of an AMD chip with built-in graphics.
- A process's memory leaves out what it shares, so a group of them adds up.
- There is no energy for a single process.
- `gpu_usage` is there for AMD only. Clocks and the battery aren't read.
- `temps` has one entry for each temperature under `/sys/class/hwmon`, named by its label, or by its chip when it has none.
- A process's disk rates come from `/proc/PID/io`, which only the user's own processes show. Its network rates are always `null`, and `top_network` is empty.
- `memory_pressure` comes from `/proc/pressure/memory`: 2 when some work waited for memory in 10% of the last ten seconds, and 4 when all of it did.
