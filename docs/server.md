# The server

`spo2` is one Blood program, built from `engine/`. It holds everything but the window and the menu bar: reading the machine, keeping its history, the recorder, and every command. `spo2 serve` is the **server**. The app is a **client** of it. The words are defined in the [glossary](../GLOSSARY.md).

## Who writes what

Everything lives in `~/Library/Application Support/SpO2`, with home taken from `HOME`.

| File | Only writer | Notes |
| --- | --- | --- |
| `config.json` | the app | The server reads `interval_secs`, `save_history` and `history_hours`, and ignores the rest. |
| `history.jsonl`, `events.json` | the server | Mode 0600. Commands read them. |
| `server.sock` | the server | Mode 0600. |
| `server.lock` | the server | Held for its whole life, so there is one server per user. |

## Life of the server

- The app connects to `server.sock`. If nobody answers, it starts `spo2 serve` in a session of its own and tries again.
- A second `spo2 serve` finds the lock taken and exits with 0.
- With `save_history` on, it keeps running when the last client leaves. Otherwise it exits then, or when nobody connects within ten seconds of its start.
- With `save_history` on, it also keeps `~/Library/LaunchAgents/dev.spo2.server.plist`, which starts it at login and after a crash. It rewrites the file when it names another program, and removes it when `save_history` goes off. It never calls `launchctl`: the file only matters at the next login.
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

A `sample` has the fields of `Snapshot` in `engine/types.blood`, by the same names, except:

- `cores` is a list of `{"kind":"P","usage":12.5,"mhz":3200}`, and replaces `core_count`.
- `fans` is a list of rpm, and replaces `fan_count` and `fan_rpm`.
- `top_cpu` and `top_memory` are lists of `{"pid","cpu","memory","name"}`, and replace the counts. A process without a name is called `pid N`. A sample that didn't rank processes repeats the last ranking.

A client that stops reading is dropped once 16 MB wait for it. It never holds up a sample.
