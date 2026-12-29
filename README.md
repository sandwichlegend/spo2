# SpO2

An open-source system monitor for the Mac with menu bar and desktop apps. Built in Rust with [Rune](https://github.com/anomalyco/rune) UI components.

## Key features

- Customize your menu bar layout and choose from three themes.
- Save activity history to investigate slowdowns and spot patterns over time.
- Use the [CLI](#command-line-and-coding-agents) to check live readings and review saved history.
- Monitor Macs and [Linux machines](#on-linux) from one menu bar. Use the CLI to check live readings across your fleet and review each machine's history.

The app requires a Mac with Apple silicon. Testing so far covers one M6 desktop running macOS 27.3. The [command line](#command-line-and-coding-agents) also runs on [x86-64 Linux](#on-linux).

[Install SpO2](#install) · [Build from source](#build) · [Use the app](#use)

## Themes

**Instrument** shows your readings on a dark display inside a Mac window that follows light and dark mode. Switch between your Mac and your servers at the top. **Aqua** has the same layout in the brushed metal of Mac OS X 10.4 Tiger, with a pale display like the one in iTunes. **Classic** has it again in Mac OS 8, with memory and GPU as bars like the ones in About This Computer.

In every theme, the Memory page can show a map of all your memory, blocks of color or a tile for each big process. Pick one in **General**. Its graphs plot memory pressure or memory used. The popover and overview can show either one too. Pick it in **Menu bar**.

![SpO2 in the Instrument theme](docs/instrument.png)

| Aqua | Classic |
| --- | --- |
| ![SpO2 in the Aqua theme](docs/aqua.png) | ![SpO2 in the Classic theme](docs/classic.png) |

| Popover | Each app's connections |
| --- | --- |
| ![The menu bar popover](docs/popover.png) | ![The Network page with an app's servers open](docs/network.png) |

![The Menu Bar page, where you put components in order and pick how each looks](docs/menu-bar.png)

SpO2 drew these screenshots from sample data.

## Install

Download [SpO2.zip from the latest release](https://github.com/sandwichlegend/spo2/releases/latest/download/SpO2.zip), unzip it, and move **SpO2** to **Applications**.

You can also install and open the signed app with the [GitHub CLI](https://cli.github.com).

```sh
gh release download --repo sandwichlegend/spo2 --pattern SpO2.zip
ditto -x -k SpO2.zip /Applications
open /Applications/SpO2.app
```

## Build

Install Xcode's command line tools and [Rust](https://rustup.rs). Run these commands from the repository root.

```sh
cargo run --manifest-path bundle/Cargo.toml -- mac --install
open /Applications/SpO2.app
```

To include the Linux helper for remote setup, follow the [Linux build instructions](#on-linux) before building the Mac app.

Rerun the Mac build command to update. Without `--install`, the app stays in `dist/`.

The build adds the icon from `design/SpO2.icon`, places the `spo2` helper in `Contents/Helpers/`, and signs both the helper and the app for your Mac. To distribute the app to other Macs, follow the [release instructions](#release).

The icon's dark, tinted and clear looks need the full Xcode. With only the command line tools, the app gets the standard look.

## Use

Click the menu bar item to open the popover on the computer whose readings you clicked. Right-click for the menu. You can open the main window from either one or by launching SpO2 again.

SpO2 tracks CPU use per core, GPU use, memory, clock speeds, temperatures, power, fan speeds, network and disk activity, and battery status.

In **Menu bar**, drag components into order and preview each style. Choose a Mac or Linux machine for each component. SpO2 groups readings from the same machine behind a marker. You can choose which parts of the marker to show. If you give it a color, that machine's readings sit on a pill of that color.

**Named by** sets what tells a component from its neighbors: an icon, a small caption or nothing. **Use for all** gives every component the same. Styles that already spell out the name, such as **Label**, don't have it.

Quiet components stay hidden until a reading crosses a threshold. Select a quiet component to change its threshold. When a server goes offline, its readings dim and show a dash. Quiet components also appear unless you enable **Hide quiet menu bar items when offline** for that server.

### Monitor other computers

Open **Servers** to add, test, and remove Macs and Linux servers over SSH. SpO2 suggests aliases from `~/.ssh/config` without adding any automatically, and shares the server list with the CLI in `config.json`.

- To connect without SSH, pair the two computers. On the Mac you want to watch, open **Servers** and click **Make a code** under **Let another computer watch this Mac**. On Linux, run `spo2 pair`. Paste the code under **Watch another computer** in **Servers** on the other computer within ten minutes. It works once. The first time, macOS may ask whether SpO2 may find devices on your local network. That attempt fails, so click **Allow** and paste the same code again. The app then reads the server over your local network or tailnet, with nothing to log in to. The server needs history on.
- To pair the iPhone app, point the iPhone's camera at the QR code beside the pairing code. It shows live readings while it is open. Swipe to go from one computer to the next, or from the left edge to go back. Its widgets read your computers again about every 15 minutes, or when you tap their refresh button. If a computer doesn't answer, they show its last reading, dimmed. Hold the **Computers** widget and tap **Edit Widget** to choose its computers and readings. The app's icon can match any of the three themes. Pick it in the app's settings. The phone button at the top of a computer's page starts a Live Activity. Several computers can have one at once, up to the limit that iOS sets. The app's settings show what they look like. Tap a reading there to change it. Each updates about every 15 seconds for up to eight hours, also after you leave the app or your network. While the iPhone sleeps, iOS waits and catches up when you wake it. Those readings go through SpO2's relay on Cloudflare and through Apple. They are encrypted, and only your iPhone can read them. Cloudflare does see the computer's IP address. If a computer has an older `spo2`, or no `curl`, its Live Activity stops soon after you leave the app, and then says how old its reading is.
- The iPhone app can send a notification when a computer's temperature, memory pressure or another reading is past a limit. Tap **Add alert** at the end of the computer's page. A bell marks the computers that have alerts. It also works while the app is closed. Alerts are encrypted like Live Activities, and go the same way. The computer needs `curl` and this version of `spo2`.
- **Servers** also lists the computers that can watch your Mac. Click **Remove** to end a computer's access. On Linux, use `spo2 pair list` and `spo2 pair remove NAME`.
- For a paired server, updating `spo2` there and commands such as `spo2 run --on` still need SSH.
- Each server has a marker with a label, an icon, and an optional color.
- SpO2 runs the system `ssh` with keys and agents only, never passwords. On first contact, it displays the server's host key fingerprint and asks whether to trust it.
- If `spo2` is missing or out of date on a server, SpO2 offers to copy the binary over SSH into `~/.local/bin/spo2` and, on Linux, optionally turn on 24-hour history recording. Nothing is installed without your confirmation.
- A server with menu bar items keeps one shared SSH connection and reconnects after sleep, a network change, or a server reboot without showing stale numbers. If login is declined or times out, reconnection pauses until the Mac wakes, is unlocked or changes networks, or you click **Reconnect**.
- When history is on at a server, its pages show all of it as soon as you connect.
- Client machines never write another server's readings or history to disk.

### Find out what slowed down your Mac

Hover over a graph to see all readings at that moment, including the process list.

**Recorder** shows the last 24 hours by default. It logs high CPU use, high temperatures, and memory pressure that last at least 10 seconds. To get an alert when an incident starts, turn on **Notify me of trouble** in **General**.

To compare two builds or exports, click **Measure** before each one and stop recording when it finishes. **Recorder** compares elapsed time, CPU use, temperature, and energy across the two runs.

### Check network and disk activity

**Network** and **Disk** rank processes by traffic. **Network** also lists each interface and its addresses.

On Mac, open **Network** → **Apps** to see how much each app sent and received and which servers it contacted. SpO2 lists servers by IP address. Connections shorter than two seconds may appear under **Other traffic**.

### Manage saved history

SpO2 asks whether to save history on first launch. You can change your choice and the retention period in **General**.

With history on, the server starts at login and keeps recording after you quit the app, including each app's connections. **Turning history off deletes the saved history.**

SpO2 keeps your data on your Mac unless you let another computer read it. Only your account can read the history files in `~/Library/Application Support/SpO2/`.

| File | Contents |
| --- | --- |
| `config.json` | Settings that SpO2 reads at launch, your servers, and the private keys for paired ones. Don't share this file. |
| `history.jsonl` | One record per minute with average readings, peak CPU use, and the busiest process |
| `events.json` | The 30 most recent runs and incidents |
| `connections.jsonl` | Each app's connections by hour, including server addresses, ports, times, and byte counts |

In `history.jsonl`, percentages range from 0 to 100, temperatures use Celsius, and traffic uses bytes per second. The `at` field counts seconds since 1970.

For a retention period outside the presets in **General**, set `history_hours` in `config.json` to a value from 1 to 720. Reopen SpO2 to apply the change.

## Command line and coding agents

The `spo2` helper runs both the server and the command line. You can use it without root access or the app running.

On Mac, run this command to link `spo2` into `~/.local/bin`. Make sure that directory is on your `PATH`.

```sh
/Applications/SpO2.app/Contents/Helpers/spo2 install
```

| Command | What it shows |
| --- | --- |
| `spo2 servers` | Lists added servers (`--json` for agents) |
| `spo2 servers add NAME`, `remove NAME` | Adds or removes an SSH alias or `user@address` in the shared server list |
| `spo2 now` | Busy processes, free CPU cores, and available memory |
| `spo2 now --pid 4218 --for 30s` | Activity for process 4218 and its children over 30 seconds |
| `spo2 now --on NAME` | Live readings from an added server (also supports `--pid`) |
| `spo2 now --all` | Live readings from this computer and every added server in parallel |
| `spo2 run -- cargo build` | Elapsed time, CPU use, memory, and energy for a build |
| `spo2 run --on NAME [--dir DIR] -- COMMAND` | Runs on an added server and saves `--report` output on the client |
| `spo2 history --since 30m` | The last 30 minutes of saved history, if enabled |
| `spo2 history --on NAME --since 30m` | Saved history read from an added server without saving locally |

`spo2 run` preserves the command's output and exit code and writes its report to stderr. CPU time is exact for processes the command waits for. Memory and energy samples can miss short-lived processes. The report flags missed samples. A remote `run` starts in the server's home directory unless `--dir` is given, copies no files, and stops the command and its children on Ctrl-C or a lost connection. A background process that outlasts the command is stopped too, unless its output is redirected.

To compare a change, pick a command you can safely repeat. Run it before and after the change under the same conditions.

```sh
spo2 run --warmup 1 --runs 5 --report before.json -- make test
# Make your change.
spo2 run --warmup 1 --runs 5 --report after.json -- make test
spo2 compare before.json after.json
```

`spo2 compare` needs at least three runs in each report to give a verdict. Reports name their server, and `spo2 compare` notes when two reports ran on different servers.

Only `spo2 servers add NAME` prompts, and only in a terminal. Non-interactive runs never ask questions and return an error on untrusted host keys or missing `spo2`.

For coding agents, run `spo2 skill` to read the [skill](skill/spo2/SKILL.md). Use `spo2 skill install` to install it in your home directory or `spo2 skill install --project` for the current project.

### On Linux

Download the standalone x86-64 binary with the GitHub CLI. The installer links it into `~/.local/bin`, which must be on your `PATH`.

```sh
gh release download --repo sandwichlegend/spo2 --pattern spo2-linux-x86_64 --output spo2
chmod +x spo2
./spo2 install

```

To keep seven days of history, run `spo2 history on --keep 7d`. Without `--keep`, SpO2 keeps 24 hours. The server runs as a systemd user service, starts at boot, and keeps recording after logout. `spo2 history off` stops the service and deletes saved history from `~/.local/share/spo2`.

Linux reports temperatures and fan speeds when the hardware provides them. GPU use is available only on AMD GPUs. Power covers the processor alone. Except on AMD chips with integrated graphics, reading the energy counter requires root access. Follow the one-time `sudo` step printed by `spo2 history on` if prompted. Linux cannot report energy for an individual command. See [Linux measurement details](docs/server.md#what-linux-reads-differently).

To build the static binary on a Mac, run these commands from the repository root. Copy `dist/spo2-linux-x86_64` to the Linux machine as `spo2`.

```sh
rustup target add x86_64-unknown-linux-musl
cargo run --manifest-path bundle/Cargo.toml -- linux
```

## What the numbers mean on Mac

- **Clock speed** is the requested frequency. macOS reports the speed a core was asked to run at while awake. With every core busy, an M6 runs about 7% slower than that. An idle core can show a high clock.
- **GPU use is the time the GPU is switched on.** Activity Monitor uses a different counter and often shows a higher figure.
- **Temperatures are averages** of the sensors on the CPU or GPU cores.
- **CPU power is hidden** on chips that don't report it, such as the M6. The whole-machine figure is still there.
- **Process figures** cover processes your account can inspect. CPU is a percentage of one core, so it can pass 100%.
- **The GPU page lists processes on Mac only.** On Linux it shows just the total.

## How it works

SpO2 is written in Rust. The Mac interface uses [Rune](https://github.com/anomalyco/rune).

| Directory | Role |
| --- | --- |
| [`engine/`](engine/) | Collects readings, records history and runs, serves the app, and handles CLI commands |
| [`app/`](app/) | Draws the menu bar, popover, and window and saves settings to `config.json` |
| [`bundle/`](bundle/) | Builds the Mac app and the Linux binary |

The app connects to `spo2 serve` through a Unix socket at `~/Library/Application Support/SpO2/server.sock`. If the server doesn't respond, the app starts it. See the [server protocol](docs/server.md).

On Mac, the engine reads temperatures, clock speeds, power, and GPU use through undocumented Apple interfaces. They require no extra permissions, but a macOS update can break them. Their use also rules out App Store distribution. On Linux, the engine uses `/proc`, `/sys`, and system calls.

## Develop

Run each example from the repository root. First, test both crates and build the helper.

```sh
(cd engine && cargo test && cargo clippy --all-targets && cargo build --release)
(cd app && cargo test && cargo clippy --all-targets)
```

Set `SPO2_HELPER` to run the app with the local helper.

```sh
(cd app && SPO2_HELPER=../engine/target/release/spo2 cargo run)
```

To render the Classic theme to `app/out.png` without opening a window, run the snapshot build.

```sh
(cd app && cargo run --features snapshots -- --snap out.png --scene classic)
```

Add `--panel` for the popover or use `--list-scenes` to see the available scenes.

### Release

See [docs/releasing.md](docs/releasing.md).

## License

[MIT](LICENSE)

The Classic theme uses ChicagoFLF, which its author put in the public domain.

The icons in `app/assets/lunicons/` and `site/icons.js` are from [LunIcons](https://lunicons.app) and are not covered by this project's license. You may use them as part of this project and its forks. To use them anywhere else, get a license at https://lunicons.app/license.
